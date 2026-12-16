//! Idea box (feature F1, step S11): match an idea to the skills and repos on disk with plain word scoring,
//! then ask the person's own CLI agent to write the prompt and plan from the best candidates only.

use crate::agent::{self, Config, Files, Spec};
use crate::budget::{estimate, find, front, home_dir, is_skill, json};
use serde::Serialize;
use serde_json::{json, Value};
use std::{
    collections::{HashMap, HashSet},
    fs,
    path::{Path, PathBuf},
    time::Duration,
};

pub const MAX_SKILLS: usize = 6;
pub const MAX_REPOS: usize = 3;
const CAND_SKILLS: usize = 20;
const CAND_REPOS: usize = 10;
/// a local model needs about a minute to write and up to another to load after it was idle; a cloud agent takes seconds
const AGENT_TIMEOUT: Duration = Duration::from_secs(180);

/// what a model server that writes prompts is taught, the way a prompt lab teaches a model one job well
pub const WRITER: &str = "You are hi.ai's prompt writer. You turn a person's rough idea into a prompt for an AI \
coding agent (Claude Code, Codex, agy, Hermes or another) that then works on its own in the person's project. The person reads \
your prompt in an edit box, may change it, and sends it to the agent.

Write what works best with today's agents:
- Lead with the outcome and why it matters, in the person's own words where you can.
- Say what to look at first (files, notes, commands), so the agent explores before it changes anything.
- Small steps, each one with a check the agent can run.
- How the agent proves it is done (tests, a build, a screenshot, real command output) and what it reports back: what changed, \
what was proven, what is still open.
- Rules: stay in scope, no new dependency without a reason, never print or store keys, ask before anything that cannot be undone.
- Ask neutrally: never hint at the answer the person hopes for, or the agent agrees instead of judging.
- For a hard problem, tell the agent to think hard (not \"step by step\").
- For an app, game or tool: name the goal, the inputs and the outputs.
- Before files are moved, renamed or deleted, the agent proposes the plan and waits.
- For a review or a score: yes or no criteria, scored one by one and summed at the end.

Use these headings in this order: Goal, Why, Look first, Steps, Done when, Report back, Rules.
Do not give skills, repos or brain notes a section of their own: hi.ai adds a context block with them below your prompt. \
Name one in a step only where it matters for that step. Use the brain notes you are given as facts about the project.

Keep every fact the person gave. Add no feature they did not ask for. When the idea leaves a choice open, such as a name, \
a colour or a price, do not decide it: put a placeholder in square brackets, such as [APP NAME], so the person fills it in.

Keep it short: the agent reads the prompt again on every turn, so every line costs tokens. Plain, short English: no filler, \
no hype, no emojis. Answer only with the JSON the message asks for.";

#[derive(Clone, Debug)]
pub struct Cand {
    pub kind: &'static str,
    pub name: String,
    pub desc: String,
    /// what loading it costs: the size of its SKILL.md or README
    pub tokens: u64,
    /// the skill's file or the repo's folder; a repo's becomes a board card's folder
    pub path: String,
}

#[derive(Clone, Debug)]
pub struct Hit {
    pub cand: Cand,
    pub words: Vec<String>,
}

#[derive(Serialize)]
pub struct Node {
    pub kind: &'static str,
    pub name: String,
    pub desc: String,
    pub tokens: u64,
    pub why: Vec<String>,
    pub path: String,
}

fn one_line(s: &str, max: usize) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(max).collect()
}

/// skills of the person (`home`/skills) and of the enabled plugins, first name wins
pub fn skills(home: &Path) -> Vec<Cand> {
    let mut roots = vec![home.join("skills")];
    let enabled = json(&home.join("settings.json"))["enabledPlugins"].clone();
    let installed = json(&home.join("plugins/installed_plugins.json"));
    for (key, on) in enabled.as_object().into_iter().flatten() {
        if let (true, Some(p)) = (*on == true, installed["plugins"][key][0]["installPath"].as_str()) {
            // shortcut: every SKILL.md under the plugin's skills folder counts, a marketplace skill list is ignored; read it when plugins share one checkout
            roots.push(Path::new(p).join("skills"));
        }
    }
    let (mut seen, mut out) = (HashSet::new(), vec![]);
    for root in roots {
        let mut files = vec![];
        find(&root, 4, &is_skill, &mut files);
        files.sort();
        for f in files {
            let text = fs::read_to_string(&f).unwrap_or_default();
            let (n, d) = front(&text);
            let name = n.unwrap_or_else(|| f.parent().and_then(|p| p.file_name()).unwrap_or_default().to_string_lossy().into_owned());
            if seen.insert(name.clone()) {
                out.push(Cand { kind: "skill", name, desc: one_line(&d.unwrap_or_default(), 300), tokens: estimate(&text), path: f.display().to_string() });
            }
        }
    }
    out
}

/// git checkouts one or two levels under each folder; the description is the README's first lines
pub fn repos(roots: &[PathBuf]) -> Vec<Cand> {
    let mut out = vec![];
    let dirs = |p: &Path| fs::read_dir(p).map(|rd| rd.flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect()).unwrap_or_else(|_| vec![]);
    let mut add = |p: &Path| {
        let readme = ["README.md", "readme.md", "README", "README.rst"].iter().map(|n| p.join(n)).find(|f| f.is_file());
        let text = readme.and_then(|f| fs::read_to_string(f).ok()).unwrap_or_default();
        let head: String = text.lines().filter(|l| !l.trim().is_empty()).take(6).collect::<Vec<_>>().join(" ").replace(['#', '*', '`'], "");
        let name = p.file_name().unwrap_or_default().to_string_lossy().into_owned();
        out.push(Cand { kind: "repo", name, desc: one_line(&head, 300), tokens: estimate(&text), path: p.display().to_string() });
    };
    for root in roots {
        for d in dirs(root) {
            if d.join(".git").exists() {
                add(&d)
            } else {
                dirs(&d).iter().filter(|c| c.join(".git").exists()).for_each(|c| add(c))
            }
        }
    }
    out
}

const STOP: &[&str] = &[
    "the", "and", "for", "with", "from", "that", "this", "your", "you", "are", "use", "into", "my", "of", "to", "a", "in", "on", "it", "an", "is", "or", "me", "new", "make", "add", "as", "own",
    "last", "more", "some", "all", "can", "will", "have", "want", "need",
];

/// lower case words with a plain plural cut ("skills" and "skill" match)
pub fn words(s: &str) -> Vec<String> {
    s.to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| w.len() > 1 && !STOP.contains(w) && !w.chars().all(|c| c.is_ascii_digit()))
        .map(|w| match w {
            _ if w.len() > 4 && w.ends_with("ies") => format!("{}y", &w[..w.len() - 3]),
            _ if w.len() > 3 && w.ends_with('s') && !w.ends_with("ss") => w[..w.len() - 1].to_string(),
            _ => w.to_string(),
        })
        .collect()
}

/// BM25 over name (counted twice) and description; only candidates with a matched word, best first.
/// shortcut: no synonyms or stemming beyond plurals, so "film" will not find "video"; swap in embeddings if recall is too low.
pub fn rank(cands: &[Cand], idea: &str, keep: usize) -> Vec<Hit> {
    let docs: Vec<Vec<String>> = cands.iter().map(|c| words(&format!("{0} {0} {1}", c.name, c.desc))).collect();
    let avg = (docs.iter().map(Vec::len).sum::<usize>() as f64 / docs.len().max(1) as f64).max(1.0);
    let mut df: HashMap<&str, usize> = HashMap::new();
    for d in &docs {
        for w in d.iter().collect::<HashSet<_>>() {
            *df.entry(w).or_default() += 1;
        }
    }
    // stem -> the word as the person wrote it
    let mut query: Vec<(String, String)> = vec![];
    for raw in idea.to_lowercase().split(|c: char| !c.is_alphanumeric()) {
        for w in words(raw) {
            if !query.iter().any(|(s, _)| *s == w) {
                query.push((w, raw.to_string()))
            }
        }
    }
    let n = cands.len() as f64;
    let mut hits: Vec<(f64, Hit)> = vec![];
    for (c, d) in cands.iter().zip(&docs) {
        let (mut score, mut matched) = (0.0, vec![]);
        for (stem, raw) in &query {
            let tf = d.iter().filter(|w| *w == stem).count() as f64;
            if tf == 0.0 {
                continue;
            }
            let dfw = *df.get(stem.as_str()).unwrap_or(&0) as f64;
            let idf = ((n - dfw + 0.5) / (dfw + 0.5) + 1.0).ln();
            score += idf * tf * 2.2 / (tf + 1.2 * (0.25 + 0.75 * d.len() as f64 / avg));
            matched.push(raw.clone());
        }
        if score > 0.0 {
            hits.push((score, Hit { cand: c.clone(), words: matched }));
        }
    }
    hits.sort_by(|a, b| b.0.total_cmp(&a.0).then_with(|| a.1.cand.name.cmp(&b.1.cand.name)));
    hits.into_iter().take(keep).map(|h| h.1).collect()
}

/// the best skills and repos for an idea, on the person's own disk
pub fn candidates(idea: &str) -> (Vec<Hit>, Vec<Hit>) {
    let roots: Vec<PathBuf> = match std::env::var("HI_AI_REPOS") {
        Ok(v) if !v.is_empty() => std::env::split_paths(&v).collect(),
        _ => vec![home_dir().join("src")],
    };
    (rank(&skills(&crate::budget::claude_home()), idea, CAND_SKILLS), rank(&repos(&roots), idea, CAND_REPOS))
}

pub fn agent_prompt(idea: &str, skills: &[Hit], repos: &[Hit], notes: &[Node]) -> String {
    let list = |h: &[Hit]| h.iter().map(|h| format!("- {}: {}", h.cand.name, one_line(&h.cand.desc, 160))).collect::<Vec<_>>().join("\n");
    let facts = if notes.is_empty() {
        "(none found)".to_string()
    } else {
        notes
            .iter()
            .map(|n| format!("- {}: {}{}", n.name, n.why.iter().find(|l| l.trim_start().starts_with("Warning:")).map_or(String::new(), |w| format!("{} ", w.trim())), one_line(&n.desc, 600)))
            .collect::<Vec<_>>()
            .join("\n")
    };
    format!(
        "Turn this idea into a prompt for a coding agent.\n\nIdea:\n{idea}\n\nWhat the person's brain notes say (facts about the project):\n{facts}\n\n\
         Candidate skills:\n{}\n\nCandidate repos:\n{}\n\n\
         Answer with strict JSON only, no other text: {{\"prompt\": \"the full prompt for the agent\", \"plan\": [\"short step\", ...], \
         \"skills\": [\"name\", ...], \"repos\": [\"name\", ...]}}. Choose at most {MAX_SKILLS} skills and {MAX_REPOS} repos, only from the candidates above, \
         and only those that really help. An empty list is fine.",
        list(skills),
        list(repos)
    )
}

/// split like a shell line: spaces separate, single and double quotes group, backslash escapes
pub fn split_line(s: &str) -> Vec<String> {
    let (mut out, mut cur, mut quote, mut has) = (vec![], String::new(), None, false);
    let mut it = s.chars();
    while let Some(c) = it.next() {
        match (c, quote) {
            ('\'' | '"', None) => (quote, has) = (Some(c), true),
            (q, Some(o)) if q == o => quote = None,
            ('\\', Some('"') | None) => {
                if let Some(n) = it.next() {
                    cur.push(n);
                    has = true
                }
            }
            (c, None) if c.is_whitespace() => {
                if has {
                    out.push(std::mem::take(&mut cur));
                    has = false
                }
            }
            (c, _) => {
                cur.push(c);
                has = true
            }
        }
    }
    if has {
        out.push(cur)
    }
    out
}

/// the first `{...}` object in the text that parses, after an optional `response` or `result` wrapper
pub fn pull_json(out: &str) -> Option<Value> {
    if let Ok(v) = serde_json::from_str::<Value>(out.trim()) {
        if v["response"].is_null() && v["result"].is_null() && v["prompt"].is_string() {
            return Some(v);
        }
    }
    // the answer text, also from a stream of events, whose first event is not the answer
    let text = crate::stream::digest(out).text;
    let mut from = 0;
    while let Some(i) = text[from..].find('{') {
        let start = from + i;
        let mut de = serde_json::Deserializer::from_str(&text[start..]).into_iter::<Value>();
        if let Some(Ok(v)) = de.next() {
            if v.is_object() {
                return Some(v);
            }
        }
        from = start + 1;
    }
    None
}

#[derive(Debug, PartialEq)]
pub struct Plan {
    pub prompt: String,
    pub plan: Vec<String>,
    pub skills: Vec<String>,
    pub repos: Vec<String>,
}

/// keep only names that were candidates, within the limits
pub fn clean(v: &Value, skills: &[Hit], repos: &[Hit]) -> Result<Plan, String> {
    let prompt = v["prompt"].as_str().map(str::trim).filter(|p| !p.is_empty()).ok_or("the agent's JSON has no prompt")?.to_string();
    let strings = |k: &str| -> Vec<String> { v[k].as_array().into_iter().flatten().filter_map(Value::as_str).map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect() };
    let pick = |k: &str, pool: &[Hit], max: usize| -> Vec<String> {
        let mut out: Vec<String> = vec![];
        for n in strings(k) {
            if let Some(h) = pool.iter().find(|h| h.cand.name == n) {
                if !out.contains(&h.cand.name) && out.len() < max {
                    out.push(h.cand.name.clone())
                }
            }
        }
        out
    };
    Ok(Plan { prompt, plan: strings("plan").into_iter().take(12).collect(), skills: pick("skills", skills, MAX_SKILLS), repos: pick("repos", repos, MAX_REPOS) })
}

async fn ask_once(spec: &Spec, prompt: &str, who: &str, log: &Path) -> Result<Value, String> {
    let stdout = agent::run(spec, prompt, who, AGENT_TIMEOUT, log).await?;
    pull_json(&stdout).ok_or_else(|| format!("The agent did not answer with the JSON asked for: {}", one_line(&stdout, 200)))
}

/// one retry: an agent sometimes sends an empty answer on the first try
async fn ask_agent(spec: &Spec, prompt: &str, who: &str, log: &Path) -> Result<Value, String> {
    match ask_once(spec, prompt, who, log).await {
        Err(e) if e.contains("JSON asked for") => ask_once(spec, prompt, who, log).await,
        r => r,
    }
}

/// "path  one line" rows of a brain search: notes only, folders left out
fn note_rows(text: &str) -> Vec<(String, String)> {
    text.lines().filter_map(|l| l.split_once("  ")).map(|(p, rest)| (p.trim().to_string(), rest.split("  [").next().unwrap_or(rest).trim().to_string())).filter(|(p, _)| p.ends_with(".md")).collect()
}

pub const MAX_NOTES: usize = 4;

/// One brain note as a context node: carries L0 and L1 only; L2 stays in the vault for `hi-ai brain read <path>`.
pub fn note_node(path: &str, line: &str, overview: &str, warning: Option<&str>) -> Node {
    let line = one_line(line, 200);
    let overview = one_line(overview, 600);
    let mut why = vec![format!("- {path} (L0): {line}")];
    if let Some(w) = warning {
        why.push(format!("  {w}"));
    }
    if !overview.is_empty() {
        why.push(format!("  L1: {overview}"));
    }
    let desc = if overview.is_empty() { line } else { format!("{line} {overview}") };
    Node { kind: "note", name: path.to_string(), desc: one_line(&desc, 600), tokens: estimate(&why.join("\n")), why, path: path.to_string() }
}

/// the context nodes of a brain search answer: at most MAX_NOTES, each with its warning, guesses left out
fn nodes_from(idx: &crate::brain::Index, text: &str) -> Vec<Node> {
    let mut out = vec![];
    for (path, _) in note_rows(text) {
        if out.len() == MAX_NOTES {
            break;
        }
        if idx.superseded.contains_key(&path) {
            continue;
        }
        let (line, overview, warning) = match idx.notes.get(&path) {
            // a guess is not a fact: it stays out of the prompt and the context block
            Some(n) if n.meta.get("kind").is_some_and(|k| k == "guess") => continue,
            Some(n) => (n.line.clone(), n.overview.clone(), n.warning()),
            // a path the index returned but the vault does not have never enters a prompt
            None => continue,
        };
        out.push(note_node(&path, &line, &overview, warning.as_deref()));
    }
    out
}

/// The brain's notes for an idea (the retrieval in this prompt): OpenViking's meaning search when it is set up, else
/// the vault's word search. Each note carries L0 and L1 in the prompt; the agent reads L2 on demand with `hi-ai brain read`.
pub async fn notes_for(idea: &str) -> Vec<Node> {
    let log = crate::brain::log_path();
    let args = vec!["find".to_string(), one_line(idea, 300)];
    let text = match crate::viking::from_env() {
        Some(v) => crate::viking::run(&v, &args, &log).await.ok(),
        None => None,
    };
    let local = tokio::task::spawn_blocking(move || {
        let idx = crate::brain::Index::new(crate::brain::vault_path());
        let text = text.unwrap_or_else(|| crate::brain::run(&idx, &args, &log).unwrap_or_default());
        nodes_from(&idx, &text)
    });
    local.await.unwrap_or_default()
}

/// the project's code graph, when the folder is indexed: one line in the prompt tells the agent how to ask it
async fn code_node(folder: Option<&str>) -> Option<Node> {
    let folder = folder?.to_string();
    tokio::task::spawn_blocking(move || {
        let tool = crate::code::tool();
        let repo = crate::code::repo_path(&folder).ok()?;
        let s = crate::code::status(&tool, &repo).ok()??;
        let line = format!("hi-ai code where <name> --repo {folder}");
        Some(Node {
            kind: "code",
            name: "Code graph".into(),
            desc: format!("{} nodes and {} edges, indexed {}. The agent asks where a name is defined and used before it searches by hand.", s.nodes, s.edges, s.indexed_at),
            tokens: estimate(&line) + 25,
            why: vec![],
            path: folder,
        })
    })
    .await
    .ok()
    .flatten()
}

/// Graph prompting: the code the idea names, as typed edges (CALLS, IMPORTS, USAGE) and the callers a change must not break.
async fn graph_node(idea: &str, folder: Option<&str>) -> Option<Node> {
    let (idea, folder) = (idea.to_string(), folder?.to_string());
    tokio::task::spawn_blocking(move || {
        let (names, edges) = crate::code::subgraph(&crate::code::tool(), &crate::code::repo_path(&folder).ok()?, &idea).ok()?;
        let lines = crate::code::render_subgraph(&names, &edges);
        (!edges.is_empty()).then(|| Node {
            kind: "graph",
            name: "Dependency subgraph".into(),
            desc: format!("{} typed edges around {}: who calls them, what they call and import, the types they use.", edges.len(), names.join(", ")),
            tokens: estimate(&lines.join("\n")) + 12,
            why: lines,
            path: folder,
        })
    })
    .await
    .ok()
    .flatten()
}

/// the writer the person picked for the idea box (Setup, Connections): HI_AI_AGENT, their own agent or one of Setup's
/// model servers; None when none is set or it no longer resolves
pub fn writer(files: &Files) -> Option<agent::Spec> {
    Config::load(&files.config).ok().and_then(|c| agent::idea_spec(&c).ok().flatten())
}

/// a model server from Setup answers with hi.ai's own instructions as its system message, one more try when the answer
/// holds no JSON as for an agent; None when the writer is an agent
async fn server_json(spec: &agent::Spec, system: &str, prompt: &str, who: &str, log: &Path) -> Option<Result<Value, String>> {
    // an agent is asked elsewhere and recorded there; a request record here would show as a failed extra request
    crate::server_base(spec)?;
    let once = || async {
        let rec = crate::record::begin(&crate::record::file_of(log), who, &spec.agent, &spec.model, spec.cwd.as_deref(), prompt, "running");
        let r = crate::server_chat_usage(spec, system, prompt).await;
        match &r {
            Some(Ok((_, u))) => {
                let n = |v: &Value| v.as_u64();
                rec.end_cached(Ok(()), (n(&u["prompt_tokens"]), n(&u["completion_tokens"])), n(&u["prompt_tokens_details"]["cached_tokens"]))
            }
            Some(Err(e)) => rec.end(Err(e), (None, None)),
            None => rec.end(Err("not a model server"), (None, None)),
        }
        let r = r.map(|r| r.map(|o| o.0));
        r.map(|r| r.and_then(|o| pull_json(&o).ok_or_else(|| format!("The writer did not answer with the JSON asked for: {}", one_line(&o, 200)))))
    };
    match once().await? {
        Err(e) if e.contains("JSON asked for") => once().await,
        r => Some(r),
    }
}

/// one question to the writer the person picked for the idea box (Setup, Connections): their own agent, or a model
/// server added on Setup; the answer as JSON. None when no writer is set up.
pub async fn ask_json(system: &str, prompt: &str, who: &str, files: &Files) -> Result<Option<Value>, String> {
    let Some(c) = agent::idea_spec(&Config::load(&files.config)?)? else { return Ok(None) };
    ask_json_with(&c, system, prompt, who, files).await.map(Some)
}

/// one question to a given agent or model server, the answer in the shape asked for
pub async fn ask_json_with<T: serde::de::DeserializeOwned>(c: &agent::Spec, system: &str, prompt: &str, who: &str, files: &Files) -> Result<T, String> {
    let answer = match server_json(c, system, prompt, who, &files.log).await {
        Some(r) => r?,
        None => ask_agent(c, &format!("{system}\n\n{prompt}"), who, &files.log).await?,
    };
    serde_json::from_value(answer).map_err(|e| format!("The answer is not in the shape asked for: {e}"))
}

/// what each text field is for, by the area the page names; the writer is told this and the rules below, nothing else
const AREAS: [(&str, &str); 10] = [
    ("agent-task", "a task the person will give to a coding agent that works on its own in their project"),
    ("graph-task", "the task for a prompt graph: a chain of steps (builder, critic, gate) that each improve one prompt"),
    ("web-question", "a question the person will paste into a web AI site and read the answer of"),
    ("board-task", "a task for a card on a board; an agent in a terminal will take it up"),
    ("side-question", "a short side question put to a coding agent that is in the middle of other work"),
    ("slice-goal", "the goal of one small slice of a plan: one outcome that a command can check"),
    ("agent-reply", "a short reply typed to a coding agent that waits for the person in its terminal"),
    ("full-prompt", "a finished prompt for a coding agent, which the person edited and will send"),
    ("sample-tasks", "sample tasks, one per line, that test whether an agent would load a skill"),
    ("research-question", "the question of a deep research that a model provider runs for some minutes on the person's own key: what to find out and what the report should cover"),
];

/// the helper rules every area shares; the first bytes of every enhance request
const HELPER_GLOBAL: &str = include_str!("../data/helper/global.md");

/// the rule file of each kind of text, one per area family; they sit in data/helper so the rules improve without code changes
const HELPER_RULES: [(&str, &str); 4] = [
    ("plan", include_str!("../data/helper/plan.md")),
    ("board-task", include_str!("../data/helper/board-task.md")),
    ("terminal-prompt", include_str!("../data/helper/terminal-prompt.md")),
    ("idea-box", include_str!("../data/helper/idea-box.md")),
];

/// which rule file an area reads
fn rules_of(area: &str) -> &'static str {
    let file = match area {
        "slice-goal" | "graph-task" | "sample-tasks" => "plan",
        "board-task" => "board-task",
        "agent-reply" | "side-question" => "terminal-prompt",
        _ => "idea-box",
    };
    HELPER_RULES.iter().find(|r| r.0 == file).map_or("", |r| r.1)
}

/// the system message of the text enhancer for an area; None for an area that does not exist.
/// It is the same bytes for every request of one area (global rules, then the area's line), so a model server or a
/// provider that caches a prefix can reuse it: nothing that changes per request, per person or per time goes in here.
pub fn enhance_system(area: &str) -> Option<String> {
    let what = AREAS.iter().find(|(a, _)| *a == area)?.1;
    Some(format!("{}\n\n{}\n\nThe text is {what}.", HELPER_GLOBAL.trim_end(), rules_of(area).trim_end()))
}

/// the messages of one enhance request: the fixed prefix as the system message, the person's text last
pub fn enhance_request(area: &str, text: &str) -> Option<(String, String)> {
    Some((enhance_system(area)?, format!("The text to improve:\n{text}")))
}

/// The improved text, from the writer the person set up for the idea box. Nothing of the text is stored or logged here
/// (the agent call logs no prompt text). None when no writer is set.
pub async fn enhance(area: &str, text: &str, files: &Files) -> Result<Option<String>, String> {
    let (system, prompt) = enhance_request(area, text).ok_or("This field has no enhancer.")?;
    let Some(v) = ask_json(&system, &prompt, "enhance", files).await? else { return Ok(None) };
    match v["text"].as_str().map(str::trim) {
        Some(t) if !t.is_empty() => Ok(Some(t.to_string())),
        _ => Err("The writer did not send an improved text.".into()),
    }
}

/// whether the enhance button can work: a writer is set up
pub fn enhance_on(files: &Files) -> bool {
    writer(files).is_some()
}

/// the nodes of the result: prompt, plan, and the chosen skills and repos with their cost
// --dry stops only the paid brain of a graph run; the idea box always asks the person's own CLI agent
pub async fn run(idea: &str, folder: Option<&str>, files: &Files) -> Result<Value, String> {
    let text = idea.to_string();
    let (skills, repos) = tokio::task::spawn_blocking(move || candidates(&text)).await.map_err(|e| e.to_string())?;
    let notes = notes_for(idea).await;
    if skills.is_empty() && repos.is_empty() && notes.is_empty() {
        return Err("Nothing on this machine matches those words. Try more specific words.".into());
    }
    let cmd = agent::idea_spec(&Config::load(&files.config)?)?;
    let (plan, source) = match &cmd {
        // a model server gets hi.ai's own writer instructions with the work order; an agent gets the work order alone
        Some(c) => {
            let ask = agent_prompt(idea, &skills, &repos, &notes);
            let (v, source) = match server_json(c, WRITER, &ask, "idea", &files.log).await {
                Some(r) => (r?, "writer"),
                None => (ask_agent(c, &ask, "idea", &files.log).await?, "agent"),
            };
            (clean(&v, &skills, &repos)?, source)
        }
        // shortcut: canned answer from the top matches so the page works without an agent; the real prompt needs one
        None => {
            let names = |h: &[Hit], n: usize| h.iter().take(n).map(|h| h.cand.name.clone()).collect();
            let steps = ["Read the chosen skills and repos", "Do the work in small steps", "Check the result and report"];
            (Plan { prompt: idea.to_string(), plan: steps.map(String::from).to_vec(), skills: names(&skills, 3), repos: names(&repos, 1) }, "canned")
        }
    };
    let nodes: Vec<Node> = plan
        .skills
        .iter()
        .chain(&plan.repos)
        .filter_map(|n| skills.iter().chain(&repos).find(|h| h.cand.name == *n))
        .map(|h| Node { kind: h.cand.kind, name: h.cand.name.clone(), desc: h.cand.desc.clone(), tokens: h.cand.tokens, why: h.words.clone(), path: h.cand.path.clone() })
        .collect();
    let mut nodes = nodes;
    nodes.extend(notes);
    if let Some(n) = code_node(folder).await {
        nodes.push(n);
        nodes.extend(graph_node(idea, folder).await);
    }
    let load: u64 = nodes.iter().map(|n| n.tokens).sum();
    let prompt_tokens = estimate(&plan.prompt);
    Ok(json!({"source": source, "prompt": plan.prompt, "prompt_tokens": prompt_tokens, "plan": plan.plan,
        "nodes": nodes, "load": load, "total": load + prompt_tokens}))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn an_agent_writer_leaves_no_failed_model_server_request() {
        let log = std::env::temp_dir().join(format!("hiai-idea-agent-writer-{}/calls.jsonl", std::process::id()));
        let spec = agent::Spec { agent: "claude".into(), model: "m".into(), command: vec!["claude".into(), "-p".into()], cwd: None, task_arg: true, hooks: None };
        assert!(server_json(&spec, "s", "p", "idea", &log).await.is_none());
        assert!(!crate::record::file_of(&log).exists(), "an agent writer wrote a model server request");
        let server = agent::Spec { command: ["hi-ai", "ask", "--endpoint", "http://127.0.0.1:9"].map(String::from).into(), ..spec };
        assert_eq!(crate::server_base(&server), Some("http://127.0.0.1:9"));
    }

    /// the writer the person set up improves the text; with none set the answer is None, and the text is not kept anywhere
    #[cfg(unix)]
    #[tokio::test]
    async fn the_enhancer_asks_the_set_up_writer_and_is_none_without_one() {
        if std::env::var_os("HI_AI_AGENT").is_some() {
            return;
        }
        let d = tmp("enhance");
        fs::create_dir_all(&d).unwrap();
        let files = Files { config: d.join("agents.json"), log: d.join("log.jsonl") };
        assert_eq!(enhance("web-question", "why is the sky blue", &files).await.unwrap(), None);
        assert!(!enhance_on(&files));
        fs::write(&files.config, r#"{"idea": "w/m", "agents": [{"name": "w", "command": ["echo", "{\"text\": \"Why is the sky blue?\"}"], "models": [{"name": "m"}]}]}"#).unwrap();
        assert!(enhance_on(&files));
        assert_eq!(enhance("web-question", "why is the sky blue", &files).await.unwrap().as_deref(), Some("Why is the sky blue?"));
        assert!(enhance("a-folder", "x", &files).await.is_err());
        let log = fs::read_to_string(&files.log).unwrap_or_default();
        assert!(!log.contains("sky blue"), "the text is not logged");
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn requests_of_one_area_share_their_prefix_bytes_and_areas_differ() {
        let (a1, u1) = enhance_request("board-task", "fix the login").unwrap();
        let (a2, u2) = enhance_request("board-task", "a very different text, 12:00 on 3 Jan").unwrap();
        assert_eq!(a1.as_bytes(), a2.as_bytes());
        assert!(u1.ends_with("fix the login") && u2.ends_with("12:00 on 3 Jan") && !a1.contains("login"), "the text comes last");
        assert_ne!(a1, enhance_request("agent-reply", "x").unwrap().0);
        assert!(a1.starts_with(HELPER_GLOBAL.trim_end()) && a1.contains(HELPER_RULES[1].1.trim_end()));
        // every area reads a rule file of 150 to 300 words
        for (a, _) in AREAS {
            let n = rules_of(a).split_whitespace().count();
            assert!((150..=300).contains(&n), "{a}: {n} words");
        }
    }

    #[test]
    fn every_text_area_has_its_own_short_instruction_with_the_keep_rules() {
        let mut seen = HashSet::new();
        for (a, _) in AREAS {
            let s = enhance_system(a).unwrap();
            assert!(s.contains("Keep the person's meaning") && s.contains("Add nothing") && s.contains("{\"text\""), "{a}");
            assert!(seen.insert(s), "{a} repeats another area");
        }
        assert!(enhance_system("name-of-a-folder").is_none());
    }

    /// every field a page marks for the enhancer names an area the server knows
    #[test]
    fn the_pages_name_only_areas_the_server_knows() {
        let web = Path::new(env!("CARGO_MANIFEST_DIR")).join("web");
        let mut found = 0;
        for f in fs::read_dir(&web).unwrap().flatten().map(|f| f.path()).filter(|f| f.extension().is_some_and(|e| e == "html")) {
            let t = fs::read_to_string(&f).unwrap();
            let marks = t.split("data-enhance=\"").skip(1).map(|r| r.split('"').next().unwrap()).chain(t.split("hiaiEnhance(").skip(1).filter_map(|r| r.split(')').next()?.rsplit('\'').nth(1)));
            for a in marks {
                assert!(enhance_system(a).is_some(), "{f:?} uses the area {a}");
                found += 1;
            }
        }
        assert!(found >= 8, "{found}");
        assert!(fs::read_to_string(web.join("research.html")).unwrap().contains("data-enhance=\"research-question\""), "the research question has no enhance button");
    }

    fn skill(dir: &Path, name: &str, desc: &str) {
        fs::create_dir_all(dir.join("skills").join(name)).unwrap();
        fs::write(dir.join("skills").join(name).join("SKILL.md"), format!("---\nname: {name}\ndescription: {desc}\n---\nbody body body")).unwrap();
    }

    fn tmp(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("hiai-idea-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn the_obvious_skill_ranks_first() {
        let home = tmp("rank");
        skill(&home, "baking-bread", "Knead dough, proof it and bake a loaf in the oven");
        skill(&home, "tuning-guitars", "Tune a guitar string by string with a clip tuner");
        skill(&home, "growing-tomatoes", "Plant tomato seedlings, water them and prune the vines");
        let all = skills(&home);
        assert_eq!(all.len(), 3);
        let top = |idea: &str| rank(&all, idea, 20)[0].cand.name.clone();
        assert_eq!(top("bake a loaf of sourdough"), "baking-bread");
        assert_eq!(top("my guitar strings sound flat, tune them"), "tuning-guitars");
        let h = rank(&all, "prune my tomatoes", 20);
        assert_eq!((h[0].cand.name.as_str(), h[0].words.clone()), ("growing-tomatoes", vec!["prune".to_string(), "tomatoes".to_string()]));
        assert!(rank(&all, "quantum chromodynamics", 20).is_empty());
        let _ = fs::remove_dir_all(home);
    }

    #[test]
    fn repos_are_found_one_and_two_levels_down() {
        let root = tmp("repos");
        for (p, readme) in [("alpha", "# Alpha\nA tool to sort stamps."), ("group/beta", "# Beta\nA tool to grade coins.")] {
            fs::create_dir_all(root.join(p).join(".git")).unwrap();
            fs::write(root.join(p).join("README.md"), readme).unwrap();
        }
        fs::create_dir_all(root.join("plain/notgit")).unwrap();
        let all = repos(std::slice::from_ref(&root));
        assert_eq!(all.len(), 2);
        let beta = &rank(&all, "grade my coins", 10)[0].cand;
        // the folder goes to a board card, so it must be the checkout itself
        assert_eq!((beta.name.as_str(), beta.path.clone()), ("beta", root.join("group").join("beta").display().to_string()));
        let note = Node { kind: "note", name: "app/what.md".into(), desc: "The app sells coins.".into(), tokens: 9, why: vec![], path: "app/what.md".into() };
        let p = agent_prompt("x", &[], &[], &[note]);
        assert!(p.contains("- app/what.md: The app sells coins."), "the brain's facts reach the writer");
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn the_json_is_pulled_out_of_the_text() {
        let obj = r#"{"prompt":"p","plan":["a"],"skills":[],"repos":[]}"#;
        assert_eq!(pull_json(&format!("Sure! Here it is:\n```json\n{obj}\n```\nbye {{")).unwrap()["prompt"], "p");
        let wrapped = json!({"response": format!("text {obj}"), "stats": {"x": 1}}).to_string();
        assert_eq!(pull_json(&wrapped).unwrap()["plan"][0], "a");
        assert_eq!(pull_json(&json!({"result": obj}).to_string()).unwrap()["prompt"], "p");
        assert!(pull_json("no json here at all").is_none());
        assert!(pull_json("{broken json").is_none());
        assert!(pull_json(&json!({"response": "nothing useful"}).to_string()).is_none());
    }

    #[test]
    fn names_outside_the_candidates_are_dropped() {
        let hit = |kind, name: &str| Hit { cand: Cand { kind, name: name.into(), desc: String::new(), tokens: 1, path: String::new() }, words: vec![] };
        let (s, r) = (vec![hit("skill", "one"), hit("skill", "two")], vec![hit("repo", "repo-a")]);
        let v = json!({"prompt": " go ", "plan": ["x", ""], "skills": ["one", "made-up", "one", "two"], "repos": ["repo-a", "one"]});
        let p = clean(&v, &s, &r).unwrap();
        assert_eq!((p.prompt.as_str(), p.skills, p.repos, p.plan), ("go", vec!["one".to_string(), "two".into()], vec!["repo-a".to_string()], vec!["x".to_string()]));
        assert!(clean(&json!({"plan": []}), &s, &r).is_err());
    }

    #[test]
    fn the_command_is_split_like_a_shell_line() {
        assert_eq!(split_line(r#"sh -c 'cd /x && run "$0"' --flag "a b" c\ d"#), ["sh", "-c", r#"cd /x && run "$0""#, "--flag", "a b", "c d"]);
        assert!(split_line("   ").is_empty());
    }

    #[test]
    fn the_context_block_carries_l0_and_l1_and_the_read_command_without_l2_text() {
        let raw = "---\nline: SQLite runs in WAL mode\noverview: |\n  One file on disk with concurrent reads and a busy timeout.\n---\n# Storage\n\nThis L2 paragraph stays in the vault until the agent reads the note.\n";
        let parsed = crate::brain::parse("arch/storage.md", raw, (std::time::UNIX_EPOCH, 1));
        let node = note_node(&parsed.path, &parsed.line, &parsed.overview, None);
        let block = node.why.join("\n");
        assert!(block.contains("SQLite runs in WAL mode"), "{block}");
        assert!(block.contains("One file on disk with concurrent reads and a busy timeout."), "{block}");
        assert!(!block.contains("This L2 paragraph stays in the vault"), "{block}");
        assert!(!node.desc.contains("This L2 paragraph stays in the vault"));
        assert_eq!(node.tokens, estimate(&block));
        assert!(include_str!("../web/idea.html").contains("`hi-ai brain read <path>` prints a note's full text"));
    }

    #[test]
    fn a_backfilled_note_reaches_a_prompt_marked_not_checked() {
        let dir = crate::agent::tests::tmp("ctx-quiet");
        fs::write(dir.join("b.md"), "---\nline: Model is open\nkind: observation\nstatus: active\nscope: all\n---\nText.\n").unwrap();
        fs::write(dir.join("e.md"), "---\nline: Model price\nkind: external\nverified: 2026-11-15\ncheck_after: 2099-01-01\n---\nText.\n").unwrap();
        let idx = crate::brain::Index::new(dir.clone());
        let nodes = nodes_from(&idx, "b.md  x  [t]\ne.md  x  [t]\n");
        assert_eq!(nodes.len(), 2);
        let prompt = agent_prompt("x", &[], &[], &nodes);
        assert!(nodes[0].why.iter().any(|l| l.contains("Warning: not checked yet.")), "{:?}", nodes[0].why);
        assert!(nodes[1].why.iter().any(|l| l.contains("Warning: can change.")), "a claim from outside still says so");
        assert_eq!(prompt.matches("not checked yet").count(), 1, "{prompt}");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_context_block_warns_once_before_an_old_note_and_a_guess_in_any_spelling_never_enters_a_prompt() {
        let dir = crate::agent::tests::tmp("ctx-warn");
        fs::write(dir.join("old.md"), "---\nline: Model is subscription only\nkind: fact\nverified: 2026-01-01\ncheck_after: 2026-01-15\n---\nText.\n").unwrap();
        fs::write(dir.join("fresh.md"), "---\nline: Model is open\nkind: fact\nverified: 2026-11-01\ncheck_after: 2099-01-15\n---\nText.\n").unwrap();
        fs::write(dir.join("plain.md"), "# Plain note\n\nNo fields.\n").unwrap();
        for (i, k) in ["guess", "Guess", "GUESS", " guess "].iter().enumerate() {
            fs::write(dir.join(format!("g{i}.md")), format!("---\nline: Model maybe {i}\nkind: {k}\n---\nText.\n")).unwrap();
        }
        fs::write(dir.join("gone.md"), "---\nline: Model old\nstatus: superseded\nsuperseded_by: old.md\n---\nText.\n").unwrap();
        let idx = crate::brain::Index::new(dir.clone());
        let rows = "gone.md  x  [t]\ng0.md  x  [t]\ng1.md  x  [t]\ng2.md  x  [t]\ng3.md  x  [t]\nnot-in-vault.md  x  [t]\nold.md  x  [t]\nfresh.md  x  [t]\nplain.md  x  [t]\n";
        let nodes = nodes_from(&idx, rows);
        assert_eq!(nodes.iter().map(|n| n.name.as_str()).collect::<Vec<_>>(), ["old.md", "fresh.md", "plain.md"], "guesses, the superseded note and a path the vault lacks stay out");
        assert_eq!(nodes[0].why[1], "  Warning: old: checked 2026-01-01, due again 2026-01-15.");
        assert!(nodes[1].why.iter().all(|l| !l.contains("Warning")), "a fresh note gets no line");
        assert!(nodes[2].why.iter().any(|l| l.contains("Warning: not checked yet.")), "a note with no fields is marked not checked");
        assert!(!nodes[0].desc.contains("Warning"), "the line is in the block, not again in the description");
        let prompt = agent_prompt("x", &[], &[], &nodes);
        assert_eq!(prompt.matches("Warning: old: checked 2026-01-01").count(), 1, "{prompt}");
        assert!(!prompt.contains("Model maybe"));
        let _ = fs::remove_dir_all(&dir);
    }
}
