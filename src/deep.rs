//! Deep research with the person's own key (review C, 16 Nov 2026). The person picks a provider whose deep research
//! API they pay for, types a question, and hi.ai starts the job in the provider's background mode, asks for it every
//! few seconds and, once done, keeps the report as a research of the chosen project: the same note, folder and agent
//! index as one the person added (research::add). Jobs live in a file, so a page reload or a restart of hi.ai picks
//! them up again without a second start. Request and answer shapes come from each provider's own docs, read on
//! 16 Nov 2026 (links in PROVIDERS); nothing else is sent.

use crate::{agent, board, brain, keys, projects, research, App};
use axum::{
    extract::{Query, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

pub struct Provider {
    pub id: &'static str,
    pub name: &'static str,
    /// what runs, as the docs name it
    pub model: &'static str,
    base: &'static str,
    start: &'static str,
    /// the job's id goes after it
    poll: &'static str,
    /// what it costs, from the provider's own pages; "not stated" where they give no figure
    pub cost: &'static str,
    pub docs: &'static str,
    /// where the person makes a key
    pub keys: &'static str,
}

pub const PROVIDERS: &[Provider] = &[
    Provider {
        id: "openai",
        name: "OpenAI",
        model: "gpt-6-astra with web search, reasoning effort xhigh",
        base: "https://api.openai.com",
        start: "/v1/responses",
        poll: "/v1/responses/",
        cost: "$10 per million tokens in, $50 out, plus $10 per 1,000 web searches; the search results count as tokens in. OpenAI gives no price per research. Its older deep research models were shut down on 23 July 2026.",
        docs: "https://developers.openai.com/api/docs/guides/tools-web-search",
        keys: "https://platform.openai.com/api-keys",
    },
    Provider {
        id: "perplexity",
        name: "Perplexity",
        model: "Agent API, effort high (openai/gpt-6.1-terra, up to 40 steps)",
        base: "https://api.perplexity.ai",
        start: "/v1/agent",
        poll: "/v1/agent/",
        cost: "Tokens at the model's own rates, plus $0.0025 per web search and $0.0005 per page read. Perplexity gives no price per research.",
        docs: "https://docs.perplexity.ai/docs/agent-api/effort",
        keys: "https://www.perplexity.ai/account/api/keys",
    },
    Provider {
        id: "gemini",
        name: "Google Gemini",
        model: "Deep Research agent deep-research-preview-04-2026 (preview)",
        base: "https://generativelanguage.googleapis.com",
        start: "/v1beta/interactions",
        poll: "/v1beta/interactions/",
        cost: "Google estimates about $1 to $3 per research, at preview rates. At most 60 minutes; most finish within 20. No free tier.",
        docs: "https://aistudio.google.com/docs/deep-research",
        keys: "https://aistudio.google.com/apikey",
    },
];

pub fn provider(id: &str) -> Option<&'static Provider> {
    PROVIDERS.iter().find(|p| p.id == id)
}

/// the body each provider's docs show for a background job
fn body(p: &Provider, question: &str) -> Value {
    match p.id {
        "openai" => json!({"model": "gpt-6-astra", "reasoning": {"effort": "xhigh"}, "tools": [{"type": "web_search", "return_token_budget": "unlimited"}], "input": question, "background": true}),
        "perplexity" => json!({"effort": "high", "input": question, "background": true}),
        _ => json!({"input": question, "agent": "deep-research-preview-04-2026", "background": true}),
    }
}

fn authed(p: &Provider, r: reqwest::RequestBuilder, key: &str) -> reqwest::RequestBuilder {
    match p.id {
        "gemini" => r.header("x-goog-api-key", key).header("Api-Revision", "2026-05-20"),
        _ => r.bearer_auth(key),
    }
}

/// a stand-in server for the page check (HIAI_DEEP_RESEARCH_BASE); only one on this computer, so a key never leaves it by mistake
fn stand_in() -> Option<String> {
    std::env::var("HIAI_DEEP_RESEARCH_BASE").ok().filter(|b| b.starts_with("http://127.0.0.1:")).map(|b| b.trim_end_matches('/').to_string())
}

pub fn key_name(p: &Provider) -> String {
    format!("deep-research-{}", p.id)
}

/// the kept key: the keyring first, then hi.ai's own file (kept there only after the person's yes)
fn key_of(p: &Provider) -> Option<String> {
    keys::read(&format!("keyring:{}", key_name(p))).or_else(|_| keys::read(&keys::own_file(&key_name(p)).display().to_string())).ok()
}

/// the report: OpenAI and Perplexity put it in output[] message items as output_text, Gemini in steps[] model_output items as text
pub fn report(v: &Value) -> String {
    let parts = |items: &Value, item: &str, part: &str| -> Vec<String> {
        items
            .as_array()
            .into_iter()
            .flatten()
            .filter(|i| i["type"] == item)
            .map(|i| i["content"].as_array().into_iter().flatten().filter(|c| c["type"] == part).filter_map(|c| c["text"].as_str()).collect::<String>())
            .filter(|s| !s.trim().is_empty())
            .collect()
    };
    let mut all = parts(&v["output"], "message", "output_text");
    all.extend(parts(&v["steps"], "model_output", "text"));
    all.join("\n\n")
}

fn why(v: &Value) -> String {
    [&v["error"]["message"], &v["error"], &v["incomplete_details"]["reason"]].into_iter().find_map(|x| x.as_str().filter(|s| !s.is_empty())).unwrap_or("no reason given").chars().take(300).collect()
}

#[derive(Debug, PartialEq)]
pub enum Seen {
    Waiting(&'static str),
    Done(String),
    Failed(String),
}

pub fn seen(p: &Provider, v: &Value) -> Seen {
    match v["status"].as_str().unwrap_or_default() {
        "queued" => Seen::Waiting("waiting in the provider's queue"),
        "in_progress" | "cancelling" => Seen::Waiting("researching"),
        "completed" => match report(v) {
            t if t.trim().is_empty() => Seen::Failed(format!("{} says the research is done but sent no report text.", p.name)),
            t => Seen::Done(t),
        },
        "" => Seen::Failed(format!("{} sent an answer hi.ai cannot read (no status).", p.name)),
        s => Seen::Failed(format!("{} stopped the research ({s}): {}.", p.name, why(v).trim_end_matches('.'))),
    }
}

/// an answer that is not 2xx, in plain words; a key refused is said as such
fn http_fail(p: &Provider, code: u16, v: &Value) -> String {
    match code {
        401 | 403 => format!("{} refused the key (HTTP {code}). Make a new one at {} and type it again.", p.name, p.keys),
        402 | 429 => format!("{} says no credit is left or too many requests (HTTP {code}): {}.", p.name, why(v).trim_end_matches('.')),
        _ => format!("{} answered HTTP {code}: {}.", p.name, why(v).trim_end_matches('.')),
    }
}

// ---------- the jobs file ----------

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct Job {
    pub id: String,
    pub provider: String,
    pub title: String,
    pub question: String,
    pub project: String,
    /// the provider's id for the job, once it took it
    #[serde(default)]
    pub remote: Option<String>,
    /// running, done or failed
    pub state: String,
    #[serde(default)]
    pub note: String,
    #[serde(default)]
    pub error: String,
    /// the research in the vault, when done
    #[serde(default)]
    pub path: String,
    pub started: u64,
    #[serde(default)]
    pub updated: u64,
}

pub fn jobs_file() -> PathBuf {
    agent::state_dir().join("deep-research.json")
}

static FILE: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

pub fn load(f: &Path) -> Vec<Job> {
    fs::read(f).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

fn save(f: &Path, jobs: &[Job]) -> Result<(), String> {
    let tmp = f.with_extension("json.tmp");
    fs::create_dir_all(f.parent().unwrap_or(Path::new("."))).map_err(|e| e.to_string())?;
    fs::write(&tmp, serde_json::to_vec_pretty(jobs).unwrap_or_default()).and_then(|_| fs::rename(&tmp, f)).map_err(|e| format!("Cannot write {}: {e}", f.display()))
}

/// one change to one job, read and written under one lock; a lost line never stops the research
fn change(f: &Path, id: &str, set: impl FnOnce(&mut Job)) {
    let _g = FILE.lock().unwrap_or_else(|e| e.into_inner());
    let mut jobs = load(f);
    if let Some(j) = jobs.iter_mut().find(|j| j.id == id) {
        set(j);
        j.updated = now();
        let _ = save(f, &jobs);
    }
}

fn add_job(f: &Path, j: Job) -> Result<(), String> {
    let _g = FILE.lock().unwrap_or_else(|e| e.into_inner());
    let mut jobs = load(f);
    jobs.insert(0, j);
    // finished jobs beyond 30 go; their researches stay in the vault
    let mut done = 0;
    jobs.retain(|j| {
        j.state == "running" || {
            done += 1;
            done <= 30
        }
    });
    save(f, &jobs)
}

// ---------- the run ----------

pub struct Run {
    pub jobs: PathBuf,
    pub vault: PathBuf,
    pub store: projects::Store,
    pub every: Duration,
    pub give_up: Duration,
    /// a stand-in's address instead of the providers' own
    pub base: Option<String>,
}

impl Run {
    fn here() -> Run {
        let base = stand_in();
        Run {
            jobs: jobs_file(),
            vault: brain::vault_path(),
            store: projects::load(&projects::path()),
            every: Duration::from_secs(if base.is_some() { 1 } else { 15 }),
            give_up: Duration::from_secs(90 * 60),
            base,
        }
    }
}

async fn call(p: &Provider, r: reqwest::RequestBuilder, key: &str) -> Result<Value, (bool, String)> {
    let resp = authed(p, r, key).send().await.map_err(|e| (true, format!("{} does not answer: {e}", p.name)))?;
    let code = resp.status().as_u16();
    let v: Value = resp.json().await.unwrap_or(Value::Null);
    match code {
        200..=299 => Ok(v),
        // the provider's own trouble: ask again later
        500..=599 => Err((true, http_fail(p, code, &v))),
        _ => Err((false, http_fail(p, code, &v))),
    }
}

/// starts the job unless the provider has it already, asks until it ends, keeps the report; the research's path
pub async fn drive(r: &Run, id: &str, key: &str) -> Result<String, String> {
    let job = load(&r.jobs).into_iter().find(|j| j.id == id).ok_or("The job is not in the list.")?;
    let p = provider(&job.provider).ok_or("hi.ai does not know that provider.")?;
    let http = reqwest::Client::builder().connect_timeout(Duration::from_secs(20)).timeout(Duration::from_secs(120)).build().map_err(|e| e.to_string())?;
    let at = r.base.clone().unwrap_or_else(|| p.base.to_string());
    let remote = match job.remote {
        Some(x) => x,
        None => {
            let v = call(p, http.post(format!("{at}{}", p.start)).json(&body(p, &job.question)), key).await.map_err(|e| e.1)?;
            let x = v["id"].as_str().filter(|s| !s.is_empty()).ok_or_else(|| format!("{} took the request but sent no job id.", p.name))?.to_string();
            change(&r.jobs, id, |j| (j.remote, j.note) = (Some(x.clone()), format!("{} took it", p.name)));
            x
        }
    };
    let (began, mut misses) = (std::time::Instant::now(), 0);
    loop {
        tokio::time::sleep(r.every).await;
        match call(p, http.get(format!("{at}{}{remote}", p.poll)), key).await {
            Ok(v) => {
                misses = 0;
                match seen(p, &v) {
                    Seen::Waiting(w) => change(&r.jobs, id, |j| j.note = format!("{w}, {} min so far", began.elapsed().as_secs() / 60)),
                    Seen::Failed(e) => return Err(e),
                    Seen::Done(text) => {
                        let src = format!("{} deep research, {}", p.name, p.model);
                        let text = format!("{}\n\n## The question asked\n\n{}\n", text.trim(), job.question.trim());
                        let e = match research::add(&r.vault, &r.store, &research::New { title: &job.title, text: &text, source: &src, date: "", project: &job.project }) {
                            Ok(e) => e,
                            Err(e) => {
                                // the report is paid for: it waits beside the job list instead of being lost
                                let kept = r.jobs.with_file_name(format!("{id}.md"));
                                let saved = match fs::write(&kept, &text) {
                                    Ok(()) => format!("The report is kept at {}.", kept.display()),
                                    Err(w) => format!("The report could not be kept either ({w})."),
                                };
                                return Err(format!("{e} {saved} {}'s job id is {remote}.", p.name));
                            }
                        };
                        change(&r.jobs, id, |j| (j.state, j.path, j.note) = ("done".into(), e.path.clone(), "kept as a research".into()));
                        return Ok(e.path);
                    }
                }
            }
            Err((false, e)) => return Err(e),
            Err((true, e)) => {
                misses += 1;
                if misses >= 20 {
                    return Err(format!("{e} Gave up after 20 tries in a row; the research may still finish at {}.", p.name));
                }
                change(&r.jobs, id, |j| j.note = format!("{e} Trying again."));
            }
        }
        if began.elapsed() > r.give_up {
            return Err(format!("No report after {} minutes. It may still finish at {}; its job id is {remote}.", r.give_up.as_secs() / 60, p.name));
        }
    }
}

fn go(id: String, key: String) {
    tokio::spawn(async move {
        let r = Run::here();
        match drive(&r, &id, &key).await {
            Ok(path) => {
                research::after_change(r.vault.clone(), format!("Kept as {path}")).await;
            }
            Err(e) => change(&r.jobs, &id, |j| (j.state, j.error) = ("failed".into(), e)),
        }
    });
}

/// at the server's start: every job the provider already has goes on; one it never took is not sent twice
pub fn resume() {
    let f = jobs_file();
    for j in load(&f).into_iter().filter(|j| j.state == "running") {
        let Some(p) = provider(&j.provider) else { continue };
        match (&j.remote, key_of(p)) {
            (Some(_), Some(key)) => go(j.id, key),
            (Some(_), None) => change(&f, &j.id, |j| (j.state, j.error) = ("failed".into(), format!("The {} key is no longer kept. Type it again and start the research again.", p.name))),
            (None, _) => change(&f, &j.id, |j| (j.state, j.error) = ("failed".into(), format!("hi.ai stopped before {} took the research, so nothing was charged. Start it again.", p.name))),
        }
    }
}

// ---------- the page ----------

pub async fn state_route(State(app): State<Arc<App>>, headers: HeaderMap, Query(q): Query<HashMap<String, String>>) -> Response {
    if let Err(e) = board::guard_read(&app, &headers) {
        return e.into_response();
    }
    // the keyring is asked only when the page loads, not at every progress poll (a locked one could ask to be unlocked)
    let with_keys = q.contains_key("keys");
    let out = tokio::task::spawn_blocking(move || {
        let providers: Vec<Value> = PROVIDERS
            .iter()
            .map(|p| {
                let mut v = json!({"id": p.id, "name": p.name, "model": p.model, "cost": p.cost, "docs": p.docs, "keys": p.keys});
                if with_keys {
                    v["has_key"] = json!(key_of(p).is_some());
                }
                v
            })
            .collect();
        json!({"providers": providers, "jobs": load(&jobs_file())})
    })
    .await
    .unwrap_or_default();
    Json(out).into_response()
}

#[derive(Deserialize)]
pub struct StartReq {
    provider: String,
    #[serde(default)]
    key: String,
    #[serde(default)]
    file_ok: bool,
    question: String,
    #[serde(default)]
    title: String,
    #[serde(default)]
    project: String,
}

fn bad(e: &str) -> Response {
    (StatusCode::BAD_REQUEST, Json(json!({"error": e}))).into_response()
}

/// the title the research gets: the person's, else the question's start
fn title_for(title: &str, question: &str) -> String {
    let t = if title.trim().is_empty() { question } else { title };
    let one: String = t.split_whitespace().collect::<Vec<_>>().join(" ");
    if one.chars().count() <= 90 {
        one
    } else {
        format!("{}...", one.chars().take(90).collect::<String>().trim_end())
    }
}

pub async fn start_route(State(app): State<Arc<App>>, headers: HeaderMap, Json(r): Json<StartReq>) -> Response {
    if let Err(e) = board::guard(&app, &headers) {
        return e.into_response();
    }
    let Some(p) = provider(&r.provider) else { return bad("Pick a provider first.") };
    let question = r.question.trim().to_string();
    if question.is_empty() || question.chars().count() > 20_000 {
        return bad("Type the question first (up to 20,000 characters).");
    }
    let project = r.project.clone();
    if let Err(e) = research::resolve(&projects::load(&projects::path()), &project) {
        return bad(&e);
    }
    let (key, file_ok) = (r.key.trim().to_string(), r.file_ok);
    let kept = tokio::task::spawn_blocking(move || {
        if !key.is_empty() {
            match keys::keep(&key_name(p), &key, file_ok) {
                Ok(_) => {}
                Err(keys::Fail::NoKeyring(why)) => return Err(Ok(format!("{why} Keep the key in a file only you can read instead?"))),
                Err(keys::Fail::Other(e)) => return Err(Err(e)),
            }
        }
        key_of(p).ok_or(Err(format!("Type your {} key first. You make one at {}.", p.name, p.keys)))
    })
    .await
    .unwrap_or_else(|_| Err(Err("The system keyring failed.".into())));
    let key = match kept {
        Ok(k) => k,
        Err(Ok(ask)) => return Json(json!({"ask": ask, "no_keyring": true})).into_response(),
        Err(Err(e)) => return bad(&e),
    };
    let job = Job {
        id: format!("dr-{}-{}", now(), std::process::id() % 1000),
        provider: p.id.into(),
        title: title_for(&r.title, &question),
        question,
        project,
        state: "running".into(),
        note: format!("sending to {}", p.name),
        started: now(),
        ..Default::default()
    };
    if let Err(e) = add_job(&jobs_file(), job.clone()) {
        return bad(&e);
    }
    go(job.id.clone(), key);
    Json(json!({"job": job})).into_response()
}

/// takes finished jobs off the list; their researches stay in the vault
pub async fn clear_route(State(app): State<Arc<App>>, headers: HeaderMap) -> Response {
    if let Err(e) = board::guard(&app, &headers) {
        return e.into_response();
    }
    let f = jobs_file();
    let _g = FILE.lock().unwrap_or_else(|e| e.into_inner());
    let jobs: Vec<Job> = load(&f).into_iter().filter(|j| j.state == "running").collect();
    match save(&f, &jobs) {
        Ok(()) => Json(json!({"jobs": jobs})).into_response(),
        Err(e) => bad(&e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{extract::Path as UrlPath, routing::get, routing::post, Router};
    use std::sync::Mutex;

    /// a stand-in for the three providers, built from the request and answer shapes in their docs: the first ask of a
    /// job says it is still running, the next one sends the report. It keeps every request it saw.
    #[derive(Default)]
    struct Seen2 {
        posts: Mutex<Vec<(String, String, Value)>>,
        polls: Mutex<HashMap<String, u32>>,
    }

    fn auth_of(h: &HeaderMap) -> String {
        h.get("authorization").or_else(|| h.get("x-goog-api-key")).and_then(|v| v.to_str().ok()).unwrap_or_default().to_string()
    }

    async fn standin(fail: Option<&'static str>) -> (String, Arc<Seen2>) {
        let s = Arc::new(Seen2::default());
        let take = |kind: &'static str| {
            let s = s.clone();
            move |h: HeaderMap, Json(b): Json<Value>| {
                let s = s.clone();
                async move {
                    s.posts.lock().unwrap().push((kind.into(), auth_of(&h), b));
                    if fail == Some("key") {
                        return (StatusCode::UNAUTHORIZED, Json(json!({"error": {"message": "Incorrect API key provided"}}))).into_response();
                    }
                    let st = if kind == "gemini" { "in_progress" } else { "queued" };
                    Json(json!({"id": format!("{kind}-job-1"), "status": st})).into_response()
                }
            }
        };
        let ask = |kind: &'static str| {
            let s = s.clone();
            move |UrlPath(id): UrlPath<String>, h: HeaderMap| {
                let s = s.clone();
                async move {
                    let n = {
                        let mut m = s.polls.lock().unwrap();
                        let n = m.entry(id.clone()).or_insert(0);
                        *n += 1;
                        *n
                    };
                    if auth_of(&h).is_empty() {
                        return (StatusCode::UNAUTHORIZED, Json(json!({"error": {"message": "no key"}}))).into_response();
                    }
                    if n < 2 {
                        return Json(json!({"id": id, "status": "in_progress"})).into_response();
                    }
                    if fail == Some("job") {
                        return Json(json!({"id": id, "status": "failed", "error": {"code": "server_error", "message": "The research could not be completed"}})).into_response();
                    }
                    let text = format!("# Heat pumps in old houses\n\nHeat pumps work in old houses when the radiators are big enough ({kind}).\n\n## Sources\n- example.org");
                    Json(match kind {
                        "gemini" => json!({"id": id, "status": "completed", "steps": [{"type": "thought", "content": []}, {"type": "model_output", "content": [{"type": "text", "text": text}]}]}),
                        _ => json!({"id": id, "status": "completed", "output": [{"type": "web_search_call", "status": "completed"}, {"type": "message", "content": [{"type": "output_text", "text": text, "annotations": []}]}]}),
                    })
                    .into_response()
                }
            }
        };
        let app = Router::new()
            .route("/v1/responses", post(take("openai")))
            .route("/v1/responses/{id}", get(ask("openai")))
            .route("/v1/agent", post(take("perplexity")))
            .route("/v1/agent/{id}", get(ask("perplexity")))
            .route("/v1beta/interactions", post(take("gemini")))
            .route("/v1beta/interactions/{id}", get(ask("gemini")));
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let at = format!("http://{}", l.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
        (at, s)
    }

    fn rig(tag: &str) -> (PathBuf, Run) {
        let base = agent::tests::tmp(&format!("deep-{tag}"));
        let vault = base.join("vault");
        fs::create_dir_all(&vault).unwrap();
        let mut store = projects::Store::default();
        fs::create_dir_all(base.join("alpha")).unwrap();
        projects::add(&mut store, "Alpha", base.join("alpha").to_str().unwrap(), "").unwrap();
        let run = Run { jobs: base.join("jobs.json"), vault, store, every: Duration::from_millis(20), give_up: Duration::from_secs(20), base: None };
        (base, run)
    }

    fn job(r: &Run, provider: &str, remote: Option<&str>) -> String {
        let id = format!("dr-test-{provider}");
        add_job(
            &r.jobs,
            Job {
                id: id.clone(),
                provider: provider.into(),
                title: "Heat pumps".into(),
                question: "Do heat pumps work in old houses?".into(),
                project: "Alpha".into(),
                remote: remote.map(String::from),
                state: "running".into(),
                started: now(),
                ..Default::default()
            },
        )
        .unwrap();
        id
    }

    #[tokio::test]
    async fn a_deep_research_from_each_provider_is_kept_as_a_research_of_its_project_and_a_failure_says_why() {
        let (at, seen) = standin(None).await;
        let (dir, mut r) = rig("each");
        r.base = Some(at);
        for p in ["openai", "perplexity", "gemini"] {
            let id = job(&r, p, None);
            let path = drive(&r, &id, "sk-test").await.unwrap_or_else(|e| panic!("{p}: {e}"));
            assert!(path.starts_with("research/") && path.contains(&r.store.projects[0].id), "{p}: kept under the project's own folder, as an added one: {path}");
            let note = fs::read_to_string(r.vault.join(&path)).unwrap();
            assert!(note.contains(&format!("({p})")) && note.contains("The question asked") && note.contains("scope: Alpha"), "{p}: {note}");
            assert!(note.contains(&format!("source: {} deep research", provider(p).unwrap().name)), "{p}: the source names the provider");
            let j = load(&r.jobs).into_iter().find(|j| j.id == id).unwrap();
            assert_eq!((j.state.as_str(), j.path.as_str(), j.remote.as_deref()), ("done", path.as_str(), Some(format!("{p}-job-1").as_str())));
        }
        assert_eq!(research::list(&r.vault).len(), 3, "the same list the page shows for added researches");
        let posts = seen.posts.lock().unwrap().clone();
        let by = |k: &str| posts.iter().find(|p| p.0 == k).cloned().unwrap();
        assert_eq!(by("openai").1, "Bearer sk-test");
        assert_eq!((by("openai").2["model"].as_str(), by("openai").2["background"].as_bool(), by("openai").2["tools"][0]["type"].as_str()), (Some("gpt-6-astra"), Some(true), Some("web_search")));
        assert_eq!((by("perplexity").1.as_str(), by("perplexity").2["effort"].as_str(), by("perplexity").2["background"].as_bool()), ("Bearer sk-test", Some("high"), Some(true)));
        assert_eq!((by("gemini").1.as_str(), by("gemini").2["agent"].as_str(), by("gemini").2["background"].as_bool()), ("sk-test", Some("deep-research-preview-04-2026"), Some(true)));

        // a job the provider already has is asked for, never sent again (a restart of hi.ai)
        let before = posts.len();
        let id = job(&r, "openai", Some("openai-job-9"));
        drive(&r, &id, "sk-test").await.unwrap();
        assert_eq!(seen.posts.lock().unwrap().len(), before, "picked up again without a second start");

        // a refused key and a failed job end with plain words and write no research
        r.base = Some(standin(Some("key")).await.0);
        let id = job(&r, "perplexity", None);
        let e = drive(&r, &id, "wrong").await.unwrap_err();
        assert!(e.contains("Perplexity refused the key (HTTP 401)") && e.contains("type it again"), "{e}");
        r.base = Some(standin(Some("job")).await.0);
        let id = job(&r, "gemini", None);
        let e = drive(&r, &id, "sk-test").await.unwrap_err();
        assert_eq!(e, "Google Gemini stopped the research (failed): The research could not be completed.");
        assert_eq!(research::list(&r.vault).len(), 4, "only the restarted job added one");
        let _ = fs::remove_dir_all(dir);
    }

    /// a paid report that cannot become a research (its project went meanwhile) waits in a file, and the error names the provider's job
    #[tokio::test]
    async fn a_paid_report_that_cannot_be_kept_as_a_research_waits_in_a_file() {
        let (at, _) = standin(None).await;
        let (dir, mut r) = rig("lost");
        r.base = Some(at);
        let id = job(&r, "openai", None);
        change(&r.jobs, &id, |j| j.project = "Gone".into());
        let e = drive(&r, &id, "sk-test").await.unwrap_err();
        let kept = dir.join(format!("{id}.md"));
        assert!(e.contains(&kept.display().to_string()) && e.contains("openai-job-1"), "{e}");
        assert!(fs::read_to_string(&kept).unwrap().contains("Heat pumps work in old houses"));
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn a_done_job_with_no_report_text_or_no_status_is_a_failure_not_an_empty_research() {
        let p = provider("openai").unwrap();
        assert!(matches!(seen(p, &json!({"status": "completed", "output": [{"type": "web_search_call"}]})), Seen::Failed(e) if e.contains("no report text")));
        assert!(matches!(seen(p, &json!({"error": "boom"})), Seen::Failed(e) if e.contains("no status")));
        assert_eq!(
            seen(p, &json!({"status": "incomplete", "incomplete_details": {"reason": "max_output_tokens"}})),
            Seen::Failed("OpenAI stopped the research (incomplete): max_output_tokens.".into())
        );
        assert_eq!(seen(p, &json!({"status": "queued"})), Seen::Waiting("waiting in the provider's queue"));
        assert_eq!(
            report(&json!({"steps": [{"type": "model_output", "content": [{"type": "text", "text": "A"}, {"type": "text", "text": "B"}]}]})),
            "AB",
            "Gemini's parts join as its docs' filter does"
        );
    }

    #[test]
    fn every_provider_names_its_cost_and_its_docs_and_a_title_comes_from_the_question() {
        for p in PROVIDERS {
            assert!(p.docs.starts_with("https://") && p.keys.starts_with("https://") && p.cost.contains('$'), "{}", p.id);
        }
        assert_eq!(title_for("", "  Do heat\npumps   work? "), "Do heat pumps work?");
        assert!(title_for("", &"word ".repeat(40)).ends_with("..."));
    }
}
