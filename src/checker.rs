//! S99 The Checker. Layer 1: code checks, always on, free. Each finding carries its proof (a file, a count, a log line)
//! and the person answers yes or no; the person is the default judge. Layer 2: an optional judge model, off by default
//! (the choice is stored here; a claim from a judge is shown only when it quotes a fact that is in the finding's proof).
//! The description overlap check borrows the idea of run-evals.js in addyosmani/agent-skills (MIT): warn at 0.5, error at 0.75.
//! The code here is written fresh.

use crate::{agent, budget, hygiene, session, setup, skills, App};
use axum::{
    extract::State,
    http::StatusCode,
    response::{IntoResponse, Response},
    Json,
};
use serde::Serialize;
use serde_json::{json, Value};
use std::{collections::HashSet, sync::Arc};

/// the agent shows a skill list up to 1 % of the context window; over that it drops descriptions (Claude Code docs)
pub const LISTING_SHARE: &str = "1 % of the context window";
/// a start load past this many tokens is flagged; 10 % of a 200,000 token window
pub const START_WARN: u64 = 20_000;
pub const OVERLAP_WARN: f64 = 0.5;
pub const OVERLAP_FAIL: f64 = 0.75;
/// most overlap findings listed; the summary says how many pairs there were
const OVERLAP_LIST: usize = 15;

#[derive(Serialize, Debug, Clone, PartialEq)]
pub struct Finding {
    /// stable for the same finding, so a yes or no sticks
    pub id: String,
    /// start, files, overlap, places or tools
    pub area: &'static str,
    /// ok, warn, fail or note
    pub level: &'static str,
    pub title: String,
    /// the file, count or log line that shows it
    pub proof: String,
}

fn fnv(s: &str) -> String {
    let mut h: u64 = 0xcbf29ce484222325;
    for b in s.bytes() {
        h = (h ^ b as u64).wrapping_mul(0x100000001b3);
    }
    format!("{h:016x}")
}

/// "1 skill", "2 skills"
fn plural(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

pub(crate) fn f(area: &'static str, level: &'static str, title: impl Into<String>, proof: impl Into<String>) -> Finding {
    let (title, proof) = (title.into(), proof.into());
    Finding { id: format!("{area}-{}", &fnv(&format!("{title}|{proof}"))[..10]), area, level, title, proof }
}

/// what the agent loads before the first word, from the measured session log
pub fn start_load(r: &budget::Report) -> Vec<Finding> {
    let Some(s) = &r.latest else {
        return vec![f("start", "note", format!("No {} session log yet for this project", r.agent), format!("project {}", r.project))];
    };
    let mut parts: Vec<&budget::Part> = r.parts.iter().collect();
    parts.sort_by_key(|p| std::cmp::Reverse(p.tokens));
    let top: Vec<String> = parts.iter().take(3).map(|p| format!("{} {}", p.name, budget::thousands(p.tokens))).collect();
    let loaded = s.start.saturating_sub(s.first_message);
    let mut out = vec![f(
        "start",
        if loaded > START_WARN { "warn" } else { "ok" },
        format!("{} loads {} tokens before your first word", r.agent, budget::thousands(loaded)),
        format!(
            "session {} of {} (source: {}): first call {} tokens, your first message {}; biggest parts: {}; flagged over {}",
            s.id,
            s.when,
            r.source,
            budget::thousands(s.start),
            budget::thousands(s.first_message),
            top.join(", "),
            budget::thousands(START_WARN)
        ),
    )];
    for p in r.parts.iter().filter(|p| p.skills.is_some_and(|k| k[1] > 0)) {
        let k = p.skills.unwrap_or_default();
        out.push(f(
            "start",
            "warn",
            format!("{} of {} skills in {} are listed by name only", k[1], k[0], p.name),
            format!("part {} ({}): the agent drops descriptions past {LISTING_SHARE}, so these skills are harder to find", p.name, p.from),
        ));
    }
    out.push(f(
        "start",
        "note",
        "Only one agent's start load is measured",
        format!("hi.ai reads the session log of {} only; the other agents' skill lists are estimated from their folders (4 characters to a token)", r.agent),
    ));
    out
}

/// the other agents: what their skill lists cost at start, estimated from the name and description in each skills folder
/// (shortcut: the agent's rules file is not added, since the catalog names it without its folder; measure it when a log reader exists)
pub fn agent_start(pl: &[skills::Place]) -> Vec<Finding> {
    let rows = skills::scan(pl);
    let mut out = vec![];
    for p in pl.iter().filter(|p| p.agent != "claude" && p.scope == "you" && p.dir.is_dir()) {
        let mine: Vec<&Value> = rows.iter().filter(|r| r["at"].get(p.key()).is_some()).collect();
        let tokens: u64 = mine.iter().map(|r| budget::estimate(&format!("{} {}", r["name"].as_str().unwrap_or_default(), r["description"].as_str().unwrap_or_default()))).sum();
        out.push(f(
            "start",
            if tokens > START_WARN { "warn" } else { "ok" },
            format!("{} lists about {} tokens of skills before your first word", p.agent, budget::thousands(tokens)),
            format!("estimate from {} ({}): {}; flagged over {}", p.dir.display(), plural(mine.len(), "skill", "skills"), "name and description of each", budget::thousands(START_WARN)),
        ));
    }
    out
}

/// what a session's context grew by: the biggest single outputs and the notes loaded at start, from the same log the start load reads
pub fn growth(r: &budget::Report, s: &session::Session) -> Vec<Finding> {
    let mut out = vec![];
    if s.turns.is_empty() {
        return out;
    }
    let top: Vec<String> = s.biggest.iter().take(3).map(|a| format!("{} {} ({} tokens)", a.what, a.detail, budget::thousands(a.tokens))).collect();
    let share = s.window.filter(|w| *w > 0).map(|w| s.context_now * 100 / w);
    out.push(f(
        "growth",
        if share.is_some_and(|p| p >= 80) { "warn" } else { "ok" },
        format!("The last session grew to {} tokens in {}", budget::thousands(s.context_now), plural(s.turns.len(), "answer", "answers")),
        format!(
            "{} (peak {}{}); biggest pieces: {}",
            s.path,
            budget::thousands(s.peak),
            share.map_or(String::new(), |p| format!(", {p} % of the window")),
            if top.is_empty() { "none".into() } else { top.join("; ") }
        ),
    ));
    if let Some((what, n)) = s.by_kind.iter().find(|k| k.0 != "start load" && k.0 != "after compaction") {
        out.push(f(
            "growth",
            "note",
            format!("Most of the growth came from {what}: {} tokens", budget::thousands(*n)),
            format!("{} summed over the session's answers, estimated from the log", s.path),
        ));
    }
    let notes: Vec<&budget::Part> = r.parts.iter().filter(|p| matches!(p.kind, "rules" | "memory")).collect();
    if !notes.is_empty() {
        let sum: u64 = notes.iter().map(|p| p.tokens).sum();
        out.push(f(
            "growth",
            if sum > 8_000 { "warn" } else { "ok" },
            format!("Notes and rules loaded at start: {} tokens", budget::thousands(sum)),
            notes.iter().map(|p| format!("{} {} ({})", p.name, budget::thousands(p.tokens), p.from)).collect::<Vec<_>>().join("; "),
        ));
    }
    out
}

/// rules files and skills: every problem hygiene finds, plus one count
pub fn files(checks: &[hygiene::Check]) -> Vec<Finding> {
    let mut out = vec![];
    for c in checks {
        for p in &c.problems {
            out.push(f(
                "files",
                "warn",
                format!("{} {}: {}", c.kind, c.name, p.split(". ").next().unwrap_or(p).trim_end_matches('.')),
                format!("{} ({} lines, from {}): {p}", c.path, c.lines, c.owner),
            ));
        }
    }
    let skills = checks.iter().filter(|c| c.kind == "skill").count();
    let bad = checks.iter().filter(|c| !c.problems.is_empty()).count();
    out.insert(
        0,
        f(
            "files",
            if bad > 0 { "warn" } else { "ok" },
            format!("{} and {} read, {bad} with a problem", plural(skills, "skill", "skills"), plural(checks.len() - skills, "rules file", "rules files")),
            format!("rules over {} lines, skills over {} lines, descriptions without a trigger or over {} characters", hygiene::RULES_MAX, hygiene::SKILL_MAX, hygiene::DESC_MAX),
        ),
    );
    out
}

const STOP: &[&str] = &[
    "the", "and", "for", "with", "use", "when", "this", "that", "you", "your", "are", "from", "into", "not", "any", "all", "can", "has", "have", "will", "also", "such", "its", "than", "then", "them",
    "they", "what", "which", "who", "how", "user", "asks", "ask", "skill", "also", "other", "about", "more", "most", "etc", "whenever", "before", "after", "need", "needs", "like",
];

fn words(desc: &str) -> HashSet<String> {
    desc.to_lowercase().split(|c: char| !c.is_alphanumeric()).filter(|w| w.chars().count() >= 3 && !STOP.contains(w)).map(String::from).collect()
}

/// Jaccard similarity of the description words of every pair of skills with different names; a copy under the same
/// name is a copy, not an overlap (the places check counts those)
pub fn overlap(checks: &[hygiene::Check]) -> Vec<Finding> {
    let sk: Vec<(&hygiene::Check, HashSet<String>)> = checks.iter().filter(|c| c.kind == "skill").map(|c| (c, words(&c.desc))).filter(|(_, w)| w.len() >= 5).collect();
    let mut pairs: Vec<(f64, usize, usize, usize)> = vec![];
    for i in 0..sk.len() {
        for j in i + 1..sk.len() {
            if sk[i].0.name == sk[j].0.name {
                continue;
            }
            let shared = sk[i].1.intersection(&sk[j].1).count();
            let sim = shared as f64 / (sk[i].1.len() + sk[j].1.len() - shared) as f64;
            if sim >= OVERLAP_WARN {
                pairs.push((sim, i, j, shared));
            }
        }
    }
    pairs.sort_by(|a, b| b.0.total_cmp(&a.0));
    let (hard, soft) = (pairs.iter().filter(|p| p.0 >= OVERLAP_FAIL).count(), pairs.iter().filter(|p| p.0 < OVERLAP_FAIL).count());
    let mut out = vec![f(
        "overlap",
        if hard > 0 {
            "fail"
        } else if soft > 0 {
            "warn"
        } else {
            "ok"
        },
        format!(
            "{} compared, {} almost the same, {} close",
            plural(sk.len(), "skill description", "skill descriptions"),
            plural(hard, "pair says", "pairs say"),
            if soft == 1 { "1 is".to_string() } else { format!("{soft} are") }
        ),
        format!("word overlap of two descriptions (shared words / all words): warn from {OVERLAP_WARN}, error from {OVERLAP_FAIL}; an agent that sees two alike skills may load the wrong one"),
    )];
    for (sim, i, j, shared) in pairs.into_iter().take(OVERLAP_LIST) {
        let (a, b) = (sk[i].0, sk[j].0);
        let mut common: Vec<&String> = sk[i].1.intersection(&sk[j].1).collect();
        common.sort();
        out.push(f(
            "overlap",
            if sim >= OVERLAP_FAIL { "fail" } else { "warn" },
            format!("{} and {} read alike", a.name, b.name),
            format!("{} ({}) and {} ({}): {shared} shared words, similarity {sim:.2}: {}", a.path, a.owner, b.path, b.owner, common.iter().take(8).map(|s| s.as_str()).collect::<Vec<_>>().join(", ")),
        ));
    }
    out
}

/// each agent's skills folder: there or not, how many skills, and the same skill name in more than one folder
pub fn places(pl: &[skills::Place]) -> Vec<Finding> {
    let rows = skills::scan(pl);
    let mut out = vec![];
    for p in pl {
        let n = rows.iter().filter(|r| r["at"].get(p.key()).is_some()).count();
        let here = p.dir.is_dir();
        out.push(f(
            "places",
            if here { "ok" } else { "note" },
            format!("{}: {}", p.key(), if here { plural(n, "skill", "skills") } else { "no skills folder".into() }),
            format!("{}", p.dir.display()),
        ));
    }
    let mut seen = HashSet::new();
    for r in rows.iter().filter(|r| r["copies"].as_u64().unwrap_or(0) > 0) {
        let name = r["name"].as_str().unwrap_or_default();
        if seen.insert(name.to_string()) {
            let at: Vec<&str> = rows.iter().filter(|o| o["name"] == name).filter_map(|o| o["real"].as_str()).collect();
            out.push(f("places", "warn", format!("skill {name} sits in {} folders as separate copies", at.len()), at.join("; ")));
        }
    }
    out
}

/// what doctor knows: tools, model servers and keys, as answers
pub fn tools(r: &setup::Report) -> Vec<Finding> {
    let mut out = vec![f("tools", if r.ok { "ok" } else { "fail" }, format!("Tools, model servers and keys: {}", r.summary), format!("hi-ai doctor on {} ({})", r.host, r.system))];
    for i in &r.items {
        let optional_missing = i.group == "optional" && !i.required && i.status == setup::Status::Missing;
        let level = match i.status {
            setup::Status::Ok => continue,
            _ if optional_missing => continue,
            setup::Status::Warn => "warn",
            setup::Status::Missing if i.required => "fail",
            setup::Status::Missing => "warn",
        };
        out.push(f(
            "tools",
            level,
            format!("{}{}", i.name, if i.required { " (required)" } else { "" }),
            format!("hi-ai doctor: {}{}", i.line, if i.without.is_empty() { String::new() } else { format!(" Without it: {}", i.without) }),
        ));
    }
    out
}

/// the findings and how many milliseconds each step took (the page shows them; they show where a slow check is)
pub async fn run_all() -> (Vec<Finding>, Vec<(&'static str, u64)>) {
    let (mut out, mut steps) = tokio::task::spawn_blocking(|| {
        let (mut o, mut steps) = (vec![], vec![]);
        let mut lap = |name: &'static str, t: std::time::Instant| steps.push((name, u64::try_from(t.elapsed().as_millis()).unwrap_or(u64::MAX)));
        let t = std::time::Instant::now();
        let (r, checks, pl) = (budget::scan_default(), hygiene::scan_default(), skills::places_default());
        lap("read files", t);
        let t = std::time::Instant::now();
        o.extend(start_load(&r));
        o.extend(agent_start(&pl));
        if let Some(Ok(s)) = r.latest.as_ref().map(|l| session::read(&l.path)) {
            o.extend(growth(&r, &s));
        }
        lap("start and growth", t);
        let t = std::time::Instant::now();
        o.extend(files(&checks));
        lap("rules and skills", t);
        let t = std::time::Instant::now();
        o.extend(overlap(&checks));
        lap("overlap", t);
        let t = std::time::Instant::now();
        o.extend(places(&pl));
        lap("places", t);
        (o, steps)
    })
    .await
    .unwrap_or_default();
    let t = std::time::Instant::now();
    out.extend(tools(&setup::report(&crate::agent::Files::default_paths(), false).await));
    steps.push(("tools", u64::try_from(t.elapsed().as_millis()).unwrap_or(u64::MAX)));
    (out, steps)
}

pub async fn route(State(app): State<Arc<App>>) -> Response {
    let t = std::time::Instant::now();
    let (mut findings, steps) = run_all().await;
    let a = app.clone();
    findings.extend(tokio::task::spawn_blocking(move || crate::board::testset::stale(&a, &crate::projects::path())).await.unwrap_or_default());
    Json(json!({"findings": findings, "ms": u64::try_from(t.elapsed().as_millis()).unwrap_or(u64::MAX), "steps": steps})).into_response()
}

// ---------- layer 2: the judge choice (off by default) ----------

fn judge_file() -> std::path::PathBuf {
    crate::agent::config_dir().join("judge.json")
}

/// the order the person is offered: a local model when it fits this computer, else one of their own agents, else any
/// OpenAI compatible endpoint. No hosted service is a default.
pub fn judge_options(local_fits: bool, agents: &[String]) -> Vec<Value> {
    let mut v = vec![];
    if local_fits {
        v.push(json!({"mode": "local", "label": "A local model that fits this computer"}));
    }
    for a in agents {
        v.push(json!({"mode": "agent", "agent": a, "label": format!("Your agent {a}")}));
    }
    v.push(json!({"mode": "endpoint", "label": "Any OpenAI compatible endpoint (address and model)"}));
    v
}

/// the stored choice; "off" when none
pub fn judge_load() -> Value {
    judge_read(&judge_file())
}

fn judge_read(path: &std::path::Path) -> Value {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|t| serde_json::from_str::<Value>(&t).ok())
        .filter(|v| matches!(v["mode"].as_str(), Some("local" | "agent" | "endpoint")))
        .unwrap_or_else(|| json!({"mode": "off"}))
}

/// the checks read Claude Code's logs, so Claude Code did the work being checked
const WORKER: &str = "claude";

/// an agents.json entry may judge unless its name or its program is the worker (a renamed entry still runs it)
fn may_judge(a: &agent::AgentCfg, worker: &str) -> bool {
    let program = a.command.first().and_then(|p| std::path::Path::new(p).file_name()).map(|f| f.to_string_lossy().to_lowercase()).unwrap_or_default();
    !a.name.to_lowercase().contains(&worker.to_lowercase()) && !program.contains(&worker.to_lowercase())
}

/// the checker is never the agent that did the work
pub fn judge_allowed(choice: &Value, worker: &str) -> bool {
    // "claude" is the worker when the judge is "Claude Code" or "claude"
    choice["mode"] != "agent" || !choice["agent"].as_str().is_some_and(|a| !worker.is_empty() && a.to_lowercase().contains(&worker.to_lowercase()))
}

/// a judge's claims, each with the quote of a code fact; a claim without a quote that is in the proof is dropped
pub fn keep_claims(claims: &[Value], proof: &str) -> Vec<Value> {
    claims
        .iter()
        .filter(|c| c["claim"].as_str().is_some_and(|s| !s.trim().is_empty()) && c["quote"].as_str().is_some_and(|q| q.trim().chars().count() >= 3 && proof.contains(q.trim())))
        .cloned()
        .collect()
}

async fn judge_get(State(app): State<Arc<App>>) -> Response {
    let fits = tokio::task::spawn_blocking(crate::local::local_picks).await.is_ok_and(|p| p["picks"].as_array().is_some_and(|a| a.iter().any(|m| m["fit"] == "fits")));
    let agents: Vec<String> = crate::agent::Config::load(&app.files.config).map(|c| c.agents.iter().filter(|a| may_judge(a, WORKER)).map(|a| a.name.clone()).collect()).unwrap_or_default();
    Json(json!({"choice": judge_load(), "options": judge_options(fits, &agents), "judge_runs": true})).into_response()
}

async fn judge_set(Json(v): Json<Value>) -> Response {
    let bad = |m: &str| (StatusCode::BAD_REQUEST, Json(json!({"error": m}))).into_response();
    let mode = v["mode"].as_str().unwrap_or_default();
    let choice = match mode {
        "off" => json!({"mode": "off"}),
        "local" => json!({"mode": "local"}),
        "agent" if v["agent"].as_str().is_some_and(|a| !a.is_empty() && a.len() < 80) => json!({"mode": "agent", "agent": v["agent"]}),
        "endpoint" if v["url"].as_str().is_some_and(|u| u.starts_with("http://") || u.starts_with("https://")) && v["model"].as_str().is_some_and(|m| !m.is_empty() && m.len() < 120) => {
            json!({"mode": "endpoint", "url": v["url"], "model": v["model"]})
        }
        "agent" | "endpoint" => return bad("Give the agent, or the address (http or https) and the model."),
        _ => return bad("Pick off, local, agent or endpoint."),
    };
    let path = judge_file();
    let _ = std::fs::create_dir_all(path.parent().unwrap_or(&path));
    match std::fs::write(&path, choice.to_string()) {
        Ok(()) => Json(json!({"choice": choice})).into_response(),
        Err(e) => bad(&format!("Could not save: {e}")),
    }
}

/// the question the judge gets; it must answer with a JSON list and quote the proof
pub fn judge_prompt(title: &str, proof: &str) -> String {
    format!(
        "You check one finding about an AI agent's setup. Finding: {title}\nProof (facts from the person's files):\n{proof}\n\nIn plain words, say why this matters or why it does not. \
         Answer with a JSON list only, at most 3 items, each {{\"claim\": \"one short sentence\", \"quote\": \"words copied exactly from the proof that support it\"}}. A claim without an exact quote is thrown away."
    )
}

/// the first JSON list in a judge's answer (models add words around it)
pub fn claims_in(text: &str) -> Vec<Value> {
    let (a, b) = (text.find('['), text.rfind(']'));
    match (a, b) {
        (Some(a), Some(b)) if a < b => serde_json::from_str::<Vec<Value>>(&text[a..=b]).unwrap_or_default(),
        _ => vec![],
    }
}

/// asks the chosen judge once; the answer is the claims that quote the proof, plus how many were dropped
async fn judge_ask(files: &agent::Files, choice: &Value, prompt: &str) -> Result<String, String> {
    let timeout = std::time::Duration::from_secs(180);
    let http = reqwest::Client::builder().timeout(timeout).build().map_err(|e| e.to_string())?;
    let messages = json!([{"role": "user", "content": prompt}]);
    match choice["mode"].as_str().unwrap_or("off") {
        "local" => {
            let base = crate::local::ensure("chat").await?;
            crate::chat_at(&http, &format!("{base}/chat/completions"), "local", None, messages, json!({})).await.map(|r| r.0)
        }
        // shortcut: no key is sent; an endpoint that needs one is used through an agent (hi-ai ask) instead
        "endpoint" => {
            let (url, model) = (choice["url"].as_str().unwrap_or_default().trim_end_matches('/'), choice["model"].as_str().unwrap_or_default());
            crate::chat_at(&http, &format!("{url}/chat/completions"), model, None, messages, json!({})).await.map(|r| r.0)
        }
        "agent" => {
            let cfg = agent::Config::load(&files.config)?;
            let name = choice["agent"].as_str().unwrap_or_default();
            let model = cfg.agent(name).and_then(|a| a.models.first()).map(|m| m.name.clone()).ok_or_else(|| format!("Agent {name} has no model in agents.json."))?;
            let spec = cfg.resolve(&format!("{name}/{model}"))?;
            agent::run(&spec, prompt, "checker-judge", timeout, &files.log).await.map(|t| agent::answer_text(&t))
        }
        _ => Err("No judge is chosen. Pick one in Setup.".into()),
    }
}

async fn ask_route(State(app): State<Arc<App>>, Json(v): Json<Value>) -> Response {
    let bad = |c: StatusCode, m: &str| (c, Json(json!({"error": m}))).into_response();
    let choice = judge_load();
    if choice["mode"] == "off" {
        return bad(StatusCode::CONFLICT, "No judge is chosen. Pick one in Setup, under Checker judge.");
    }
    let worker = v["worker"].as_str().unwrap_or(WORKER);
    let runs_worker = choice["agent"].as_str().and_then(|n| agent::Config::load(&app.files.config).ok()?.agent(n).map(|a| !may_judge(a, worker)));
    if !judge_allowed(&choice, worker) || runs_worker == Some(true) {
        return bad(StatusCode::CONFLICT, "The judge is the agent whose work is checked. Pick another judge in Setup.");
    }
    let (title, proof) = (v["title"].as_str().unwrap_or_default(), v["proof"].as_str().unwrap_or_default());
    if title.is_empty() || proof.is_empty() || proof.len() > 4000 {
        return bad(StatusCode::BAD_REQUEST, "Send the finding's title and proof.");
    }
    match judge_ask(&app.files, &choice, &judge_prompt(title, proof)).await {
        Ok(text) => {
            let all = claims_in(&text);
            let kept = keep_claims(&all, proof);
            Json(json!({"claims": kept, "dropped": all.len() - kept.len(), "by": choice["mode"]})).into_response()
        }
        Err(e) => bad(StatusCode::BAD_GATEWAY, &format!("The judge did not answer: {e}")),
    }
}

// ---------- the person's yes and no, kept on disk ----------

fn answers_file() -> std::path::PathBuf {
    crate::agent::config_dir().join("checker-answers.json")
}

async fn answers_get() -> Response {
    let v = std::fs::read_to_string(answers_file()).ok().and_then(|t| serde_json::from_str::<Value>(&t).ok()).filter(Value::is_object).unwrap_or_else(|| json!({}));
    Json(v).into_response()
}

/// {"id": ..., "answer": "yes" | "no" | null}
async fn answers_set(Json(v): Json<Value>) -> Response {
    let id = v["id"].as_str().unwrap_or_default();
    if id.is_empty() || id.len() > 80 {
        return (StatusCode::BAD_REQUEST, Json(json!({"error": "No finding id."}))).into_response();
    }
    // two quick clicks run at once; without the lock one read-modify-write drops the other's answer
    static SAVING: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _saving = SAVING.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let path = answers_file();
    let mut all = std::fs::read_to_string(&path).ok().and_then(|t| serde_json::from_str::<Value>(&t).ok()).filter(Value::is_object).unwrap_or_else(|| json!({}));
    match v["answer"].as_str() {
        Some(a @ ("yes" | "no")) => all[id] = json!(a),
        _ => {
            all.as_object_mut().map(|m| m.remove(id));
        }
    }
    let _ = std::fs::create_dir_all(path.parent().unwrap_or(&path));
    match std::fs::write(&path, all.to_string()) {
        Ok(()) => Json(all).into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({"error": format!("Could not save: {e}")}))).into_response(),
    }
}

/// this module's routes; main.rs merges them into the listener, behind its doors
pub(crate) fn routes() -> axum::Router<std::sync::Arc<crate::App>> {
    use axum::routing::{get, post};
    axum::Router::new()
        .route("/checker.json", get(route))
        .route("/checker/judge", get(judge_get).post(judge_set))
        .route("/checker/ask", post(ask_route))
        .route("/checker/answers", get(answers_get).post(answers_set))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn skill(name: &str, owner: &str, desc: &str) -> hygiene::Check {
        hygiene::Check { kind: "skill", name: name.into(), owner: owner.into(), path: format!("/x/{name}/SKILL.md"), lines: 10, problems: vec![], desc: desc.into() }
    }

    #[test]
    fn two_skills_with_almost_the_same_description_are_an_error_and_unrelated_ones_are_not_flagged() {
        let a = skill("deploy-app", "you", "Use when you deploy the web application to the production server and need to roll back a failed release");
        let b = skill("ship-app", "plug", "Use when you deploy the web application to the production server and need to roll back a failed release quickly");
        let c = skill("draw-chart", "you", "Draw a bar chart from a spreadsheet of monthly sales numbers with colours");
        let out = overlap(&[a, b, c]);
        assert_eq!(out[0].level, "fail", "{out:?}");
        assert!(out[1].title.contains("deploy-app and ship-app") && out[1].proof.contains("similarity 0.9"), "{out:?}");
        assert_eq!(out.len(), 2, "the chart skill must not pair with either: {out:?}");
    }

    #[test]
    fn a_copy_under_the_same_name_is_not_called_an_overlap() {
        let d = "Use when you deploy the web application to the production server and need to roll back";
        assert_eq!(overlap(&[skill("same", "you", d), skill("same", "plug", d)])[0].level, "ok");
    }

    #[test]
    fn a_rules_file_over_the_limit_is_a_finding_with_its_path_and_line_count() {
        let c = hygiene::Check {
            kind: "rules",
            name: "CLAUDE.md".into(),
            owner: "you".into(),
            path: "/home/x/CLAUDE.md".into(),
            lines: 160,
            problems: vec!["160 lines, read in full every session. Keep it under 150.".into()],
            desc: String::new(),
        };
        let out = files(&[c]);
        assert_eq!(out[0].level, "warn");
        assert!(out[1].proof.starts_with("/home/x/CLAUDE.md (160 lines"), "{out:?}");
    }

    #[test]
    fn every_agent_with_a_skills_folder_gets_a_start_estimate() {
        let d = std::env::temp_dir().join(format!("hiai-agstart-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let mut pl = vec![];
        for a in ["gemini", "codex", "claude"] {
            let s = d.join(a).join("s1");
            std::fs::create_dir_all(&s).unwrap();
            std::fs::write(s.join("SKILL.md"), format!("---\nname: s1\ndescription: Use when {a} needs it\n---\nbody\n")).unwrap();
            pl.push(skills::Place { agent: Box::leak(a.to_string().into_boxed_str()), scope: "you", dir: d.join(a) });
        }
        let out = agent_start(&pl);
        let _ = std::fs::remove_dir_all(&d);
        assert_eq!(out.len(), 2, "{out:?}");
        assert!(out.iter().all(|x| x.level == "ok" && x.area == "start") && out[0].title.starts_with("gemini lists about "), "{out:?}");
    }

    #[test]
    fn a_start_load_over_the_limit_is_flagged_and_skills_listed_by_name_only_are_counted() {
        let part = budget::Part {
            name: "Skills".into(),
            kind: "skills",
            tokens: 9000,
            min: 3000,
            items: 40,
            from: "plugins".into(),
            skills: Some([40, 12]),
            list: vec![],
            switch: None,
            source: String::new(),
        };
        let s = budget::Session { id: "abc".into(), project: "p".into(), when: "2026-11-16".into(), start: 30_000, first_message: 100, path: Default::default() };
        let r = budget::Report {
            agent: "Claude Code",
            project: "p".into(),
            parts: vec![part],
            source: "session log",
            chars_per_token: None,
            known: 9000,
            known_min: 3000,
            latest: Some(s),
            rest: Some(0),
            sessions: vec![],
        };
        let out = start_load(&r);
        assert_eq!(out[0].level, "warn");
        assert!(out[0].title.contains("29,900") && out[0].proof.contains("session abc"), "{out:?}");
        assert!(out[1].title.starts_with("12 of 40 skills"), "{out:?}");
    }

    #[test]
    fn a_judge_claim_without_a_quote_from_the_proof_is_not_shown() {
        let proof = "/x/SKILL.md (320 lines, from you): 320 lines. Keep SKILL.md under 300";
        let claims =
            [json!({"claim": "too long", "quote": "320 lines"}), json!({"claim": "looks bad", "quote": ""}), json!({"claim": "invented", "quote": "900 lines"}), json!({"quote": "320 lines"})];
        let kept = keep_claims(&claims, proof);
        assert_eq!(kept.len(), 1);
        assert_eq!(kept[0]["claim"], "too long");
    }

    #[test]
    fn one_pair_and_one_skill_are_not_plural_and_a_judge_answer_is_cut_to_the_claims_that_quote_the_proof() {
        let a = skill("a-one", "you", "Use when you deploy the web application to the production server and need to roll back");
        let b = skill("b-two", "you", "Use when you deploy the web application to the production server and need to roll back fast");
        assert!(overlap(&[a, b])[0].title.contains("1 pair says almost the same"), "grammar");
        assert!(files(&[])[0].title.starts_with("0 skills and 0 rules files"));
        let text = "Sure: [{\"claim\": \"too long\", \"quote\": \"320 lines\"}, {\"claim\": \"made up\", \"quote\": \"nine lines\"}] hope it helps";
        let all = claims_in(text);
        assert_eq!((all.len(), keep_claims(&all, "x (320 lines, from you)").len()), (2, 1));
        assert!(claims_in("no list here").is_empty());
        assert!(!judge_allowed(&json!({"mode": "agent", "agent": "Claude Code"}), "claude"));
    }

    #[tokio::test]
    async fn the_judge_call_works_through_an_endpoint_and_through_an_agent_and_off_is_refused() {
        use std::io::{Read, Write};
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/v1", l.local_addr().unwrap());
        std::thread::spawn(move || {
            for mut c in l.incoming().flatten() {
                let mut buf = vec![0u8; 65536];
                let _ = c.read(&mut buf);
                let b = json!({"choices": [{"message": {"content": "[{\"claim\": \"too long\", \"quote\": \"320 lines\"}]"}}]}).to_string();
                let _ = write!(c, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{b}", b.len());
            }
        });
        let dir = std::env::temp_dir().join(format!("hiai-judge-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let cfg = dir.join("agents.json");
        std::fs::write(&cfg, r#"{"agents": [{"name": "fake", "command": ["sh", "-c", "printf '%s' '[{\"claim\": \"c\", \"quote\": \"x\"}]'"], "models": [{"name": "m"}]}]}"#).unwrap();
        let files = agent::Files { config: cfg, log: dir.join("calls.jsonl") };
        let p = judge_prompt("T", "proof with 320 lines");
        assert!(p.contains("proof with 320 lines") && p.contains("quote"));
        let via_endpoint = judge_ask(&files, &json!({"mode": "endpoint", "url": url, "model": "m"}), &p).await.unwrap();
        assert_eq!(keep_claims(&claims_in(&via_endpoint), "proof with 320 lines").len(), 1);
        let via_agent = judge_ask(&files, &json!({"mode": "agent", "agent": "fake"}), &p).await.unwrap();
        assert_eq!(claims_in(&via_agent).len(), 1, "{via_agent}");
        assert!(judge_ask(&files, &json!({"mode": "off"}), &p).await.is_err());
        assert!(judge_ask(&files, &json!({"mode": "agent", "agent": "none"}), &p).await.is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn growth_names_the_biggest_pieces_and_the_notes_loaded_at_start() {
        let s = session::Session {
            path: "/l/s.jsonl".into(),
            turns: vec![session::Turn::default(), session::Turn::default()],
            context_now: 90_000,
            peak: 90_000,
            window: Some(100_000),
            biggest: vec![session::Added { what: "Bash".into(), detail: "cargo test".into(), tokens: 12_000 }],
            by_kind: vec![("Bash".into(), 12_000)],
            ..Default::default()
        };
        let part =
            budget::Part { name: "Your rules".into(), kind: "rules", tokens: 9000, min: 9000, items: 1, from: "/h/CLAUDE.md".into(), skills: None, list: vec![], switch: None, source: String::new() };
        let r = budget::Report {
            agent: "Claude Code",
            project: "p".into(),
            parts: vec![part],
            source: "session log",
            chars_per_token: None,
            known: 9000,
            known_min: 9000,
            latest: None,
            rest: None,
            sessions: vec![],
        };
        let out = growth(&r, &s);
        assert_eq!(out[0].level, "warn");
        assert!(out[0].proof.contains("Bash cargo test (12,000 tokens)") && out[0].proof.contains("90 % of the window"), "{out:?}");
        assert!(out[2].title.contains("9,000") && out[2].level == "warn", "{out:?}");
    }

    #[test]
    fn the_judge_is_off_by_default_is_never_the_worker_and_is_offered_local_first_and_no_hosted_default() {
        let o = judge_options(true, &["pi".into()]);
        assert_eq!((o[0]["mode"].as_str(), o[1]["mode"].as_str(), o[2]["mode"].as_str()), (Some("local"), Some("agent"), Some("endpoint")));
        assert_eq!(judge_options(false, &[])[0]["mode"], "endpoint");
        assert!(!o.iter().any(|x| x.to_string().to_lowercase().contains("minimax")));
        assert!(!judge_allowed(&json!({"mode": "agent", "agent": "pi"}), "pi") && judge_allowed(&json!({"mode": "agent", "agent": "pi"}), "claude") && judge_allowed(&json!({"mode": "local"}), "pi"));
        assert_eq!(judge_read(std::path::Path::new("/nonexistent/judge.json"))["mode"], "off");
        let entry = |name: &str, program: &str| serde_json::from_value::<agent::AgentCfg>(json!({"name": name, "command": [program, "-p"], "models": []})).unwrap();
        assert!(!may_judge(&entry("claude", "claude"), WORKER) && !may_judge(&entry("coder", "/usr/local/bin/claude"), WORKER), "a renamed entry that runs the worker is no judge");
        assert!(may_judge(&entry("pi", "pi"), WORKER));
    }

    #[test]
    fn a_checker_answer_can_be_changed_and_the_new_one_is_saved() {
        // Jo, 16 Nov: after a yes or no the finding was locked; Change brings both buttons back
        let page = include_str!("../web/checker.html");
        for need in ["data-change", "Your answer:", "editing.add(id)", "save(id, answers[id])"] {
            assert!(page.contains(need), "web/checker.html must contain {need}");
        }
        assert!(!page.contains("answers[id] === v ? undefined"), "a second click must not clear the answer");
    }
}
