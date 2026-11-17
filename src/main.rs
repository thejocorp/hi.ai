//! hi.ai: runs a prompt graph (nodes are prompts, edges carry answers) and shows each step live.

use axum::{
    extract::{Query, Request, State},
    http::{header, HeaderMap, Method, StatusCode},
    middleware::{self, Next},
    response::{Html, IntoResponse, Response},
    routing::{any, get, post},
    Json, Router,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    io::IsTerminal,
    sync::{Arc, Mutex, OnceLock},
    time::{Duration, Instant},
};

mod agent;
mod agentedit;
mod agentsmd;
mod board;
mod brain;
#[cfg(test)]
mod brain_cases;
mod brainchoice;
mod browsers;
mod budget;
mod calls;
mod canvas;
mod catalog;
mod checker;
mod code;
mod conflicts;
mod deep;
mod desktop;
mod fixture;
mod forge;
mod gold;
// shapes of the v0.1.3 contract (docs/contracts.md)
mod hardware;
mod hwprobe;
mod hygiene;
mod idea;
mod keys;
mod keytest;
mod ledger;
mod local;
mod look;
mod names;
mod notemeta;
#[allow(dead_code)]
mod offers;
mod phone;
#[allow(dead_code)]
mod platform;
mod projects;
mod promptcheck;
mod proposal;
mod record;
mod report;
mod research;
mod rules;
mod session;
mod setup;
mod setupflow;
mod skills;
mod skillwatch;
#[allow(dead_code)]
mod steps;
mod stream;
mod term;
mod toolshed;
mod turn;
#[allow(dead_code)]
mod updates;
mod usage;
mod usagetap;
mod verify;
mod viking;
mod vikingsetup;
mod voice;
mod work;

const DEFAULT_GRAPH: &str = include_str!("../examples/graph.json");
const PAGE: &str = include_str!("../web/index.html");
const MENU: &str = include_str!("../web/menu.html");
const CANVAS_PAGE: &str = include_str!("../web/canvas.html");
const CHECKER_PAGE: &str = include_str!("../web/checker.html");
const BUDGET_PAGE: &str = include_str!("../web/budget.html");
const AGENTS_PAGE: &str = include_str!("../web/agents.html");
const REQUESTS_PAGE: &str = include_str!("../web/requests.html");
const CODE_PAGE: &str = include_str!("../web/code.html");
const BRAIN_PAGE: &str = include_str!("../web/brain.html");
const IDEA_PAGE: &str = include_str!("../web/idea.html");
const REPORTS_PAGE: &str = include_str!("../web/reports.html");
const RESEARCH_PAGE: &str = include_str!("../web/research.html");
const SETUP_PAGE: &str = include_str!("../web/setup.html");
const PROJECTS_PAGE: &str = include_str!("../web/projects.html");
const BOARD_PAGE: &str = include_str!("../web/board.html");
const TURN_PAGE: &str = include_str!("../web/turn.html");
const XTERM_JS: &str = include_str!("../web/vendor/xterm.js");
const XTERM_CSS: &str = include_str!("../web/vendor/xterm.css");
const FIT_JS: &str = include_str!("../web/vendor/addon-fit.js");
const SEARCH_JS: &str = include_str!("../web/vendor/addon-search.js");
/// Monaco's diff editor (MIT, monaco-editor 0.57.0): the six files its public `vs/editor` module and the diff worker
/// load, found by serving the package and watching the requests; no language bundles, so no syntax colours yet
const MONACO: &[(&str, &str, &[u8])] = &[
    ("vs/loader.js", "text/javascript", include_bytes!("../web/vendor/monaco/vs/loader.js")),
    ("vs/editor.js", "text/javascript", include_bytes!("../web/vendor/monaco/vs/editor.js")),
    ("vs/editor-BdtEMBbM.js", "text/javascript", include_bytes!("../web/vendor/monaco/vs/editor-BdtEMBbM.js")),
    ("vs/editorWorkerHost-B_VpI68A.js", "text/javascript", include_bytes!("../web/vendor/monaco/vs/editorWorkerHost-B_VpI68A.js")),
    ("vs/editor/editor.main.css", "text/css", include_bytes!("../web/vendor/monaco/vs/editor/editor.main.css")),
    ("vs/assets/editor.worker-_vAIFJDs.js", "text/javascript", include_bytes!("../web/vendor/monaco/vs/assets/editor.worker-_vAIFJDs.js")),
];

async fn monaco(axum::extract::Path(p): axum::extract::Path<String>) -> Response {
    match MONACO.iter().find(|(name, _, _)| *name == p) {
        Some((_, mime, body)) => ([(axum::http::header::CONTENT_TYPE, *mime), (axum::http::header::CACHE_CONTROL, "max-age=86400")], *body).into_response(),
        None => StatusCode::NOT_FOUND.into_response(),
    }
}
// the dragon switch pictures (tools/dragon-art.sh makes them from art/dragon) and the copy deck every page reads
const DECK_JSON: &str = include_str!("../web/deck.json");
const DRAGON: &[(&str, &str, &[u8])] = &[
    ("sleeping.webp", "image/webp", include_bytes!("../web/dragon/sleeping.webp")),
    ("sleeping-2x.webp", "image/webp", include_bytes!("../web/dragon/sleeping-2x.webp")),
    ("sleeping.png", "image/png", include_bytes!("../web/dragon/sleeping.png")),
    ("sleeping-2x.png", "image/png", include_bytes!("../web/dragon/sleeping-2x.png")),
    ("fire.webp", "image/webp", include_bytes!("../web/dragon/fire.webp")),
    ("fire-2x.webp", "image/webp", include_bytes!("../web/dragon/fire-2x.webp")),
    ("fire.png", "image/png", include_bytes!("../web/dragon/fire.png")),
    ("fire-2x.png", "image/png", include_bytes!("../web/dragon/fire-2x.png")),
];
async fn dragon(axum::extract::Path(p): axum::extract::Path<String>) -> Response {
    match DRAGON.iter().find(|(name, _, _)| *name == p) {
        Some((_, mime, body)) => ([(axum::http::header::CONTENT_TYPE, *mime), (axum::http::header::CACHE_CONTROL, "max-age=86400")], *body).into_response(),
        None => StatusCode::NOT_FOUND.into_response(),
    }
}
const HELP: &str = "hi.ai: a prompt graph you can watch

usage:
  hi-ai                           start it if needed and open the app window (without a screen: the server, below)
  hi-ai serve [--dry] [graph.json]  run the server here (HI_AI_ADDR, default 127.0.0.1:8650); a flag alone does the same
                                  --dry with HI_AI_FIXTURES=<folder>: the pages read every .json from that folder
                                  graphs/research.json: scope, three finders side by side, writer, checker
  hi-ai open                      the same as plain hi-ai, always opens the window
  hi-ai update [--yes]            look for a newer release; on a yes close hi.ai, install it and open hi.ai again
  hi-ai doctor [--json]           check what is installed and what is missing
  hi-ai catalog check             fetch the signed model list once, check its signature and print one line
  hi-ai desktop install|remove    add or remove the launcher and icons
  hi-ai brain ls|find|overview|read|raw|propose|help
  hi-ai code index|where|status
  hi-ai report check <file> [--max-claims N]
  hi-ai research add <file> --project <name>|list [--project <name>]
  hi-ai usage-tap                 Claude Code's status line data on stdin; saves its usage limits for hi.ai and passes the data on
  hi-ai --help                    this text
  hi-ai --version                 the version (also -V)

hi.ai does the same as hi-ai once `hi-ai desktop install` has run.

Pages: open the address in a browser. The README has every feature.
";
const UI_CSS: &str = concat!(include_str!("../web/designs.css"), include_str!("../web/ui.css"));
const UI_JS: &str = include_str!("../web/ui.js");
const DRAWER_JS: &str = include_str!("../web/drawer.js");
const GUIDE_JS: &str = include_str!("../web/guide.js");
const CATALOG_JS: &str = include_str!("../web/catalog.js");
const VOICE_JS: &str = include_str!("../web/voice.js");
const MAX_TASK_CHARS: usize = 4000;

#[derive(Deserialize, Serialize, Clone)]
struct Graph {
    start: String,
    max_steps: usize,
    nodes: Vec<Node>,
}

/// kind "llm": ask the model `prompt`, go to `next`.
/// kind "gate": read the SCORE in node `from`, go to `pass` or `fail`.
/// kind "out": fill `prompt` without the model, go to `next`.
/// kind "fan": run the llm nodes in `fan` side by side, each in its own context, then go to `next`.
#[derive(Deserialize, Serialize, Clone)]
struct Node {
    id: String,
    label: String,
    kind: String,
    x: f32,
    y: f32,
    #[serde(default)]
    prompt: String,
    /// "agent/model" from agents.json: an llm node with this runs that CLI agent instead of the idea box's writer
    #[serde(default)]
    agent: String,
    #[serde(default)]
    next: String,
    #[serde(default)]
    from: String,
    #[serde(default)]
    min: u32,
    #[serde(default)]
    pass: String,
    #[serde(default)]
    fail: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    fan: Vec<String>,
}

impl Graph {
    fn node(&self, id: &str) -> Option<&Node> {
        self.nodes.iter().find(|n| n.id == id)
    }

    /// Every edge must lead to a node or to "end", so a run can never get lost.
    fn check(&self) -> Result<(), String> {
        let ok = |id: &str| id == "end" || self.node(id).is_some();
        if !ok(&self.start) {
            return Err(format!("start node '{}' is missing", self.start));
        }
        for n in &self.nodes {
            let edges = match n.kind.as_str() {
                "llm" | "out" => vec![&n.next],
                "gate" if self.node(&n.from).is_none() => return Err(format!("gate '{}' reads missing node '{}'", n.id, n.from)),
                "gate" => vec![&n.pass, &n.fail],
                "fan" if n.fan.is_empty() => return Err(format!("fan '{}' runs no nodes", n.id)),
                "fan" => match n.fan.iter().find(|m| !self.node(m).is_some_and(|x| x.kind == "llm")) {
                    Some(bad) => return Err(format!("fan '{}' runs '{bad}', which is not an llm node", n.id)),
                    None => vec![&n.next],
                },
                k => return Err(format!("node '{}' has unknown kind '{k}'", n.id)),
            };
            if let Some(bad) = edges.into_iter().find(|e| !ok(e)) {
                return Err(format!("node '{}' points to missing node '{bad}'", n.id));
            }
        }
        Ok(())
    }
}

/// What answers a graph node that names no agent: the writer the person picked (Setup, Connections, Idea box), their own
/// agent or a model server, read anew for each answer; canned text when none is set, and always with --dry.
enum Brain {
    Dry(Duration),
    Writer,
}

const DRY_WAIT: Duration = Duration::from_millis(1500);

impl Brain {
    fn name(&self, files: &agent::Files) -> &'static str {
        // the page is shown on a public stream: no brand names there
        match self {
            Brain::Writer if idea::writer(files).is_some() => "live model",
            _ => "dry run",
        }
    }

    async fn ask(&self, files: &agent::Files, prompt: &str, round: usize) -> Result<stream::Digest, String> {
        if let (Brain::Writer, Some(spec)) = (self, idea::writer(files)) {
            return agent::run(&spec, prompt, "brain", NODE_AGENT_TIMEOUT, &files.log).await.map(|o| stream::digest(&o));
        }
        tokio::time::sleep(if let Brain::Dry(wait) = self { *wait } else { DRY_WAIT }).await;
        // shortcut: canned text that fails once then passes, so the loop shows; real answers need a writer
        let score = if round == 1 { 5 } else { 9 };
        let words = prompt.split_whitespace().count();
        Ok(stream::Digest { text: format!("Dry run, round {round}: read a prompt of {words} words.\nSCORE: {score}"), ..Default::default() })
    }
}

/// one call to any OpenAI compatible chat server (a local one such as Ollama or llama.cpp, or a paid API):
/// the answer without its thinking, and the server's usage block
async fn chat_at(http: &reqwest::Client, url: &str, model: &str, key: Option<&str>, messages: Value, extra: Value) -> Result<(String, Value), String> {
    let mut body = json!({"model": model, "messages": messages});
    if let (Some(b), Some(e)) = (body.as_object_mut(), extra.as_object()) {
        b.extend(e.clone());
    }
    let mut req = http.post(url).json(&body);
    if let Some(k) = key {
        req = req.bearer_auth(k);
    }
    let resp = req.send().await.map_err(|e| format!("the model did not answer: {e}"))?;
    let status = resp.status();
    let v: Value = resp.json().await.map_err(|e| format!("the model sent no JSON ({status}): {e}"))?;
    match v["choices"][0]["message"]["content"].as_str() {
        Some(t) if status.is_success() => Ok((strip_think(t), v["usage"].clone())),
        _ => Err(format!("the model said {status}: {}", short(&v.to_string()))),
    }
}

/// `hi-ai ask --endpoint <url> [--key-in keyring:<name> | <file>] [--model <id>] <prompt>`: one call to an OpenAI compatible server,
/// printed as {"result", "usage"} like a CLI agent's answer, so agents.json can use any local or paid model as an agent
async fn ask_cli(args: &[String]) -> i32 {
    let (mut base, mut key_file, mut model, mut extra, mut prompt) = (None, None, String::new(), None, None);
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--endpoint" => base = it.next().cloned(),
            // --key-file: agents.json written before S64
            "--key-in" | "--key-file" => key_file = it.next().cloned(),
            "--model" => model = it.next().cloned().unwrap_or_default(),
            "--extra" => extra = it.next().cloned(),
            "--headers-in" => _ = it.next(),
            _ => prompt = Some(a.clone()),
        }
    }
    let (Some(base), Some(prompt)) = (base, prompt) else {
        eprintln!("usage: hi-ai ask --endpoint http://127.0.0.1:11434/v1 [--key-in keyring:<name> | <file>] [--model <id>] [--extra <JSON>] \"<prompt>\"");
        return 2;
    };
    let extra = match extra_of(extra.as_deref()) {
        Ok(e) => e,
        Err(e) => {
            eprintln!("{e}");
            return 2;
        }
    };
    let key = match key_file.map(|at| keys::read(&at)) {
        Some(Err(e)) => {
            eprintln!("{e}");
            return 1;
        }
        k => k.map(|k| k.unwrap_or_default()),
    };
    // the caller (a graph) sets the real time limit; this only stops a server that never ends
    let headers = match keytest::headers_of_command(args) {
        Ok(h) => h,
        Err(e) => {
            eprintln!("{e}");
            return 1;
        }
    };
    let Ok(http) = reqwest::Client::builder().default_headers(headers).timeout(Duration::from_secs(1800)).build() else { return 1 };
    let url = format!("{}/chat/completions", base.trim_end_matches('/'));
    match chat_at(&http, &url, &model, key.as_deref(), json!([{"role": "user", "content": prompt}]), extra).await {
        Ok((text, u)) => {
            println!("{}", json!({"result": text, "usage": {"input_tokens": u["prompt_tokens"], "output_tokens": u["completion_tokens"]}}));
            0
        }
        Err(e) => {
            eprintln!("{e}");
            1
        }
    }
}

/// `--extra`: request fields a server wants beyond the model and the messages, such as {"reasoning_effort": "low"}
fn extra_of(arg: Option<&str>) -> Result<Value, String> {
    arg.map_or(Ok(json!({})), |e| serde_json::from_str::<Value>(e).ok().filter(Value::is_object).ok_or_else(|| format!("--extra must be a JSON object, not {e}")))
}

/// One call to a model server from Setup (an agent whose command is `hi-ai ask --endpoint`) with hi.ai's own instructions
/// as the system message; None when the agent is not one. The key comes from where its --key-in names, as for `hi-ai ask`.
/// the address of a model server from Setup (`hi-ai ask --endpoint <url>`); None for an agent
pub(crate) fn server_base(spec: &agent::Spec) -> Option<&str> {
    let i = spec.command.iter().position(|a| a == "--endpoint")?;
    spec.command.get(1).is_some_and(|a| a == "ask").then(|| spec.command.get(i + 1).map(String::as_str)).flatten()
}

#[cfg(test)]
pub(crate) async fn server_chat(spec: &agent::Spec, system: &str, prompt: &str) -> Option<Result<String, String>> {
    Some(server_chat_usage(spec, system, prompt).await?.map(|r| r.0))
}

/// like server_chat, with the server's usage block. A server on this computer is asked to keep the prompt it already read
/// (`cache_prompt`, the llama.cpp server's switch), so the fixed prefix of a helper request is not read again; a paid API is
/// sent nothing extra, because it may refuse a field it does not know.
pub(crate) async fn server_chat_usage(spec: &agent::Spec, system: &str, prompt: &str) -> Option<Result<(String, Value), String>> {
    let arg = |f: &str| spec.command.iter().position(|a| a == f).and_then(|i| spec.command.get(i + 1)).map(String::as_str);
    let base = server_base(spec)?;
    Some(
        async {
            let limit = Duration::from_secs(90);
            let t0 = Instant::now();
            local::ensure_for_endpoint_within(base, limit).await?;
            let left = limit.saturating_sub(t0.elapsed());
            if left.is_zero() {
                return Err("the model is starting, try again".into());
            }
            let key = arg("--key-in").or_else(|| arg("--key-file")).map(keys::read).transpose()?;
            let http = reqwest::Client::builder().default_headers(keytest::headers_of_command(&spec.command)?).timeout(left).build().map_err(|e| e.to_string())?;
            let messages = json!([{"role": "system", "content": system}, {"role": "user", "content": prompt}]);
            let url = format!("{}/chat/completions", base.trim_end_matches('/'));
            let mut extra = extra_of(arg("--extra"))?;
            if setup::is_local_url(base) {
                extra.as_object_mut().map(|o| o.entry("cache_prompt").or_insert(json!(true)));
            }
            chat_at(&http, &url, arg("--model").unwrap_or_default(), key.as_deref(), messages, extra).await
        }
        .await,
    )
}

/// Some models put their thinking in <think> tags inside the text.
fn strip_think(t: &str) -> String {
    t.rsplit("</think>").next().unwrap_or(t).trim().to_string()
}

fn short(s: &str) -> String {
    s.chars().take(300).collect()
}

/// The last "SCORE: n" in the text (also "**Score:** 8/10").
fn score(text: &str) -> Option<u32> {
    let up = text.to_uppercase();
    let after = &up[up.rfind("SCORE")? + "SCORE".len()..];
    let digits: String = after.trim_start_matches([':', '*', ' ', '=']).chars().take_while(|c| c.is_ascii_digit()).collect();
    digits.parse().ok()
}

/// One pass over the template, so text inside an answer is never filled again.
fn fill(template: &str, vars: &HashMap<String, String>) -> String {
    let mut out = String::new();
    let mut rest = template;
    while let Some(i) = rest.find('{') {
        out.push_str(&rest[..i]);
        match rest[i..].find('}').map(|j| (j, &rest[i + 1..i + j])) {
            Some((j, name)) if vars.contains_key(name) => {
                out.push_str(&vars[name]);
                rest = &rest[i + j + 1..];
            }
            _ => {
                out.push('{');
                rest = &rest[i + 1..];
            }
        }
    }
    out + rest
}

#[derive(Serialize, Default, Clone)]
struct Run {
    task: String,
    running: bool,
    active: String,
    steps: Vec<Step>,
    outcome: String,
    usage: Vec<UsageLine>,
}

#[derive(Serialize, Clone)]
struct UsageLine {
    agent: String,
    line: String,
    level: &'static str,
}

#[derive(Serialize, Clone)]
struct Step {
    node: String,
    round: usize,
    text: String,
    secs: f32,
    next: String,
    agent: String,
    #[serde(flatten)]
    used: stream::Used,
}

struct App {
    graph: Graph,
    brain: Brain,
    run: Mutex<Run>,
    files: agent::Files,
    /// the last usage line per agent, for the agents page
    usage: Mutex<HashMap<String, String>>,
    board: Arc<board::Board>,
    phone: phone::Phone,
}

const NODE_AGENT_TIMEOUT: Duration = Duration::from_secs(180);

/// The agent of every agent node, resolved against the config: an unknown name fails here, before anything runs.
fn node_specs(app: &App) -> Result<(HashMap<String, agent::Spec>, agent::Config), String> {
    let cfg = agent::Config::load(&app.files.config)?;
    let mut out = HashMap::new();
    for n in app.graph.nodes.iter().filter(|n| n.kind == "llm" && !n.agent.is_empty()) {
        out.insert(n.id.clone(), cfg.resolve(&n.agent).map_err(|e| format!("Node '{}': {e}", n.label))?);
    }
    Ok((out, cfg))
}

/// Reads the usage of each agent the graph uses, once. STOP refuses the run, SLOW DOWN only shows.
async fn check_usage(app: &App, specs: &HashMap<String, agent::Spec>, cfg: &agent::Config) -> Result<(), String> {
    let mut seen: Vec<&str> = vec![];
    for n in &app.graph.nodes {
        let Some(sp) = specs.get(&n.id) else { continue };
        if seen.contains(&sp.agent.as_str()) {
            continue;
        }
        seen.push(&sp.agent);
        let Some(a) = cfg.agent(&sp.agent) else { continue };
        let u = usage::read(&usage::WATCH, &usage::Env::here(), a, true).await;
        if u.state == usage::State::Unknown {
            continue;
        }
        let line = u.line.clone().unwrap_or_else(|| u.text(usage::now()));
        let stop = u.state >= usage::State::Stop;
        app.usage.lock().unwrap().insert(sp.agent.clone(), line.clone());
        app.run.lock().unwrap().usage.push(UsageLine { agent: sp.agent.clone(), line: line.clone(), level: if stop { "stop" } else { u.state.name() } });
        if stop {
            return Err(format!("Not started: the usage of agent '{}' says STOP ({line}). Wait, or pick another agent.", sp.agent));
        }
    }
    Ok(())
}

/// What one pass of the graph costs before it runs: model calls, how many are CLI agents and how many run side by side,
/// the prompt templates' own tokens, and what one Claude Code session loads at start here (Start load, with the switches)
async fn graph_cost(State(app): State<Arc<App>>) -> Json<Value> {
    let g = &app.graph;
    let llm: Vec<&Node> = g.nodes.iter().filter(|n| n.kind == "llm").collect();
    let est = |s: &str| (s.chars().count() as f64 / 3.5).ceil() as u64;
    let claude = llm.iter().filter(|n| n.agent.starts_with("claude") || n.agent == "cli/claude").count();
    let start = if claude > 0 { tokio::task::spawn_blocking(|| canvas::totals(&canvas::parts(&budget::scan_default()), &canvas::load_off()).0).await.ok() } else { None };
    Json(json!({
        "calls": llm.len(),
        "agents": llm.iter().filter(|n| !n.agent.is_empty()).count(),
        "claude": claude,
        "side_by_side": g.nodes.iter().map(|n| n.fan.len()).max().unwrap_or(0),
        "template_tokens": llm.iter().map(|n| est(&n.prompt)).sum::<u64>(),
        "loops": g.nodes.iter().any(|n| n.kind == "gate"),
        "max_steps": g.max_steps,
        "claude_start": start,
    }))
}

/// Walks the graph from `start` and returns the outcome: "done", "stopped ..." or an error.
async fn run_graph(app: &Arc<App>, task: &str) -> String {
    let g = &app.graph;
    let (specs, cfg) = match node_specs(app) {
        Ok(x) => x,
        Err(e) => return e,
    };
    if let Err(e) = check_usage(app, &specs, &cfg).await {
        return e;
    }
    let mut vars: HashMap<String, String> = g.nodes.iter().map(|n| (n.id.clone(), String::new())).collect();
    vars.insert("task".into(), task.into());
    let mut rounds: HashMap<String, usize> = HashMap::new();
    let mut cur = g.start.clone();
    for _ in 0..g.max_steps {
        if cur == "end" {
            break;
        }
        let node = g.node(&cur).expect("graph was checked").clone();
        let round = {
            let r = rounds.entry(cur.clone()).or_default();
            *r += 1;
            *r
        };
        app.run.lock().unwrap().active = cur.clone();
        let t0 = Instant::now();
        let mut used = stream::Used::default();
        let (text, next) = match node.kind.as_str() {
            "llm" => {
                let prompt = fill(&node.prompt, &vars);
                let asked = match specs.get(&node.id) {
                    Some(sp) => agent::run(sp, &prompt, &node.id, NODE_AGENT_TIMEOUT, &app.files.log).await.map(|o| stream::digest(&o)),
                    None => app.brain.ask(&app.files, &prompt, round).await,
                };
                match asked {
                    Ok(d) => {
                        used = d.used;
                        (d.text, node.next.clone())
                    }
                    Err(e) => return format!("{} failed: {e}", node.label),
                }
            }
            "out" => (fill(&node.prompt, &vars), node.next.clone()),
            "fan" => {
                // each member gets the same answers so far and its own fresh context; the next node reads all of them
                let mut set = tokio::task::JoinSet::new();
                for m in &node.fan {
                    let member = g.node(m).expect("graph was checked").clone();
                    let (a, sp, prompt) = (app.clone(), specs.get(m).cloned(), fill(&member.prompt, &vars));
                    set.spawn(async move {
                        let t0 = Instant::now();
                        let asked = match sp {
                            Some(sp) => agent::run(&sp, &prompt, &member.id, NODE_AGENT_TIMEOUT, &a.files.log).await.map(|o| stream::digest(&o)),
                            None => a.brain.ask(&a.files, &prompt, round).await,
                        };
                        (member, asked, t0.elapsed().as_secs_f32())
                    });
                }
                let mut done = vec![];
                while let Some(res) = set.join_next().await {
                    let (member, asked, secs) = match res {
                        Ok(x) => x,
                        Err(e) => return format!("{} failed: {e}", node.label),
                    };
                    let d = match asked {
                        Ok(d) => d,
                        Err(e) => {
                            set.abort_all();
                            return format!("{} failed: {e}", member.label);
                        }
                    };
                    vars.insert(member.id.clone(), d.text.clone());
                    app.run.lock().unwrap().steps.push(Step { node: member.id.clone(), round, text: d.text, secs, next: node.next.clone(), agent: member.agent.clone(), used: d.used });
                    done.push(member.label);
                }
                (format!("{} ran side by side: {}.", done.len(), done.join(", ")), node.next.clone())
            }
            _ => {
                let back = g.node(&node.fail).map_or("the end", |n| n.label.as_str());
                match vars.get(&node.from).and_then(|t| score(t)) {
                    Some(s) if s >= node.min => (format!("Score {s} of 10 reaches {}: pass.", node.min), node.pass.clone()),
                    Some(s) => (format!("Score {s} of 10 is below {}: back to the {back}.", node.min), node.fail.clone()),
                    None => (format!("No score found: back to the {back}."), node.fail.clone()),
                }
            }
        };
        vars.insert(cur.clone(), text.clone());
        let secs = t0.elapsed().as_secs_f32();
        let step = Step { node: cur.clone(), round, text, secs, next: next.clone(), agent: node.agent.clone(), used };
        app.run.lock().unwrap().steps.push(step);
        cur = next;
    }
    if cur == "end" {
        "done".into()
    } else {
        format!("stopped after {} steps", g.max_steps)
    }
}

#[derive(Deserialize)]
struct IdeaReq {
    idea: String,
    /// the current project's folder: its code graph joins the prompt when it is indexed
    #[serde(default)]
    folder: Option<String>,
}

#[derive(Deserialize)]
struct AnswerReq {
    id: String,
    yes: bool,
}

/// the app window's Quit: stops the server the same way the tray's Quit does (running agents end with it)
async fn quit(State(app): State<Arc<App>>, headers: HeaderMap) -> Response {
    if let Err(r) = board::guard(&app, &headers) {
        return r.into_response();
    }
    desktop::QUIT.notify_one();
    Json(json!({"ok": true})).into_response()
}

/// the newest agent session on this computer, the one the person works in right now, with its tokens per turn
async fn session_latest(State(app): State<Arc<App>>, headers: HeaderMap) -> Response {
    if let Err(e) = board::guard_read(&app, &headers) {
        return e.into_response();
    }
    match tokio::task::spawn_blocking(|| session::newest().map(|p| session::read(&p))).await {
        Ok(Some(Ok(s))) => Json(s).into_response(),
        Ok(Some(Err(e))) => (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({"error": e}))).into_response(),
        _ => Json(json!({"none": "No agent session was found on this computer."})).into_response(),
    }
}

#[derive(Deserialize)]
struct SwitchesReq {
    off: Vec<String>,
}

/// the Canvas switches; the next Claude Code terminal hi.ai opens starts with them
async fn switches_set(State(app): State<Arc<App>>, headers: HeaderMap, Json(r): Json<SwitchesReq>) -> Response {
    if let Err(e) = board::guard(&app, &headers) {
        return e.into_response();
    }
    if r.off.len() > 500 {
        return (StatusCode::BAD_REQUEST, Json(json!({"error": "Too many switches."}))).into_response();
    }
    match canvas::save_off(&r.off) {
        Ok(()) => Json(json!({"off": r.off})).into_response(),
        Err(e) => (StatusCode::BAD_REQUEST, Json(json!({"error": e}))).into_response(),
    }
}

/// a yes or no on a vault proposal: only the hi.ai page on this computer may answer
/// the Brain page's search box: OpenViking's meaning search when it is set up, else the vault's word search; the same
/// answer as `hi-ai brain find`, logged apart so the page never counts as an agent's read
async fn brain_find(State(app): State<Arc<App>>, headers: HeaderMap, Query(q): Query<HashMap<String, String>>) -> Response {
    if let Err(e) = board::guard_read(&app, &headers) {
        return e.into_response();
    }
    let q = q.get("q").map(|s| s.trim().to_string()).unwrap_or_default();
    if q.is_empty() || q.chars().count() > 300 {
        return (StatusCode::BAD_REQUEST, Json(json!({"error": "Type a few words, at most 300 characters."}))).into_response();
    }
    let (args, log) = (vec!["find".to_string(), q], agent::state_dir().join("brain-page-search.jsonl"));
    let (by, out) = match viking::from_env() {
        Some(v) => ("meaning", viking::run(&v, &args, &log).await),
        None => ("words", tokio::task::spawn_blocking(move || brain::run(&brain::Index::new(brain::vault_path()), &args, &log)).await.unwrap_or_else(|_| Err("The search failed.".into()))),
    };
    match out {
        Ok(text) => Json(json!({"by": by, "text": text})).into_response(),
        Err(e) => (StatusCode::BAD_GATEWAY, Json(json!({"error": e}))).into_response(),
    }
}

/// one note's L0, L1 and L2 text for the Brain page, loaded on demand and not counted in the agent reads log
async fn brain_note(State(app): State<Arc<App>>, headers: HeaderMap, Query(q): Query<HashMap<String, String>>) -> Response {
    if let Err(e) = board::guard_read(&app, &headers) {
        return e.into_response();
    }
    let path = q.get("path").cloned().unwrap_or_default();
    match tokio::task::spawn_blocking(move || brain::note_at(&path)).await {
        Ok(Ok(v)) => Json(v).into_response(),
        Ok(Err(e)) => (StatusCode::BAD_REQUEST, Json(json!({"error": e}))).into_response(),
        Err(_) => (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({"error": "The note could not be read."}))).into_response(),
    }
}

/// the person's action on the Brain page: ONE proposal that gives every note without a kind its fields, for one yes
async fn brain_backfill(State(app): State<Arc<App>>, headers: HeaderMap) -> Response {
    if let Err(r) = board::guard(&app, &headers) {
        return r.into_response();
    }
    match tokio::task::spawn_blocking(|| brain::backfill(&proposal::dir(), &brain::vault_path())).await {
        Ok(Ok((n, skipped))) => Json(json!({"count": n, "skipped": skipped.iter().map(|(path, why)| json!({"path": path, "why": why})).collect::<Vec<_>>()})).into_response(),
        Ok(Err(e)) => (StatusCode::BAD_REQUEST, Json(json!({"error": e}))).into_response(),
        Err(_) => (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({"error": "The proposal could not be made."}))).into_response(),
    }
}

async fn brain_answer(State(app): State<Arc<App>>, headers: HeaderMap, Json(r): Json<AnswerReq>) -> Response {
    if let Err(r) = board::guard(&app, &headers) {
        return r.into_response();
    }
    match tokio::task::spawn_blocking(move || proposal::answer(&proposal::dir(), &brain::vault_path(), &r.id, r.yes)).await {
        Ok(Ok(m)) => {
            // the vault took the change; OpenViking gets it next, only what changed
            let sent = match viking::from_env() {
                Some(v) => match viking::sync(&v, &brain::vault_path()).await {
                    Ok(s) => format!(" OpenViking: {}", s.trim()),
                    Err(e) => format!(" Not sent to OpenViking ({e}). Run hi-ai brain sync."),
                },
                None => String::new(),
            };
            Json(json!({"message": format!("{m}{sent}")})).into_response()
        }
        Ok(Err(e)) => (StatusCode::BAD_REQUEST, Json(json!({"error": e}))).into_response(),
        Err(_) => (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({"error": "The answer failed."}))).into_response(),
    }
}

#[derive(Deserialize)]
struct ReportReq {
    text: String,
    #[serde(default)]
    max_claims: Option<usize>,
}

/// starts a report check: only the hi.ai page on this computer may, because it makes hi.ai fetch the web and call the agent
async fn report_check(State(app): State<Arc<App>>, headers: HeaderMap, Json(r): Json<ReportReq>) -> Response {
    if !term::is_loopback(&app.board.addr) || !term::origin_ok(&headers, &app.board.addr) {
        return (StatusCode::FORBIDDEN, Json(json!({"error": "Reports are checked from the hi.ai page on this computer."}))).into_response();
    }
    if r.text.trim().is_empty() || r.text.chars().count() > report::MAX_REPORT_CHARS {
        return (StatusCode::BAD_REQUEST, Json(json!({"error": format!("The report must be 1 to {} characters.", report::MAX_REPORT_CHARS)}))).into_response();
    }
    match report::start(app.files.clone(), r.text, r.max_claims.unwrap_or(report::DEFAULT_MAX).clamp(1, 200)) {
        Ok(id) => Json(json!({"id": id})).into_response(),
        Err(e) => (StatusCode::CONFLICT, Json(json!({"error": e}))).into_response(),
    }
}

async fn report_state(State(app): State<Arc<App>>, headers: HeaderMap, axum::extract::Path(id): axum::extract::Path<String>) -> Response {
    if let Err(r) = board::guard_read(&app, &headers) {
        return r.into_response();
    }
    match report::valid_id(&id).then(|| report::state(&report::root(), &id)).flatten() {
        Some(v) => Json(v).into_response(),
        None => (StatusCode::NOT_FOUND, Json(json!({"error": "No such check."}))).into_response(),
    }
}

async fn report_list(State(app): State<Arc<App>>, headers: HeaderMap) -> Response {
    if let Err(r) = board::guard_read(&app, &headers) {
        return r.into_response();
    }
    Json(tokio::task::spawn_blocking(|| report::list(&report::root())).await.ok()).into_response()
}

/// a kept copy of a source, always as plain text so a saved page cannot run in the browser
async fn report_file(State(app): State<Arc<App>>, headers: HeaderMap, axum::extract::Path((id, file)): axum::extract::Path<(String, String)>) -> Response {
    if let Err(r) = board::guard_read(&app, &headers) {
        return r.into_response();
    }
    match report::copy_path(&report::root(), &id, &file).and_then(|p| std::fs::read(p).ok()) {
        Some(b) => ([("content-type", "text/plain; charset=utf-8"), ("x-content-type-options", "nosniff")], b).into_response(),
        None => StatusCode::NOT_FOUND.into_response(),
    }
}

#[derive(Deserialize)]
struct CodeReq {
    repo: String,
    #[serde(default)]
    name: String,
}

/// runs the code graph tool off the async threads; the answer or one plain error line
async fn code_job(f: impl FnOnce() -> Result<Value, String> + Send + 'static) -> Response {
    match tokio::task::spawn_blocking(f).await {
        Ok(Ok(v)) => Json(v).into_response(),
        Ok(Err(e)) => (if e == code::BUSY { StatusCode::CONFLICT } else { StatusCode::BAD_REQUEST }, Json(json!({"error": e, "missing": e == code::MISSING}))).into_response(),
        Err(_) => (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({"error": "The code graph job failed."}))).into_response(),
    }
}

async fn code_status(State(app): State<Arc<App>>, headers: HeaderMap, Query(q): Query<HashMap<String, String>>) -> Response {
    if let Err(r) = board::guard_read(&app, &headers) {
        return r.into_response();
    }
    let repo = q.get("repo").cloned().unwrap_or_default();
    code_job(move || {
        let t = code::tool();
        // a missing tool is a state of this computer, not a bad request: the page shows how to install it
        if let Err(e) = code::available(&t) {
            return Ok(json!({"indexed": false, "missing": e == code::MISSING, "error": e}));
        }
        if repo.trim().is_empty() {
            return Ok(code::status_json(&None));
        }
        Ok(code::status_json(&code::status(&t, &code::repo_path(&repo)?)?))
    })
    .await
}

async fn code_index(State(app): State<Arc<App>>, headers: HeaderMap, Json(r): Json<CodeReq>) -> Response {
    if let Err(r) = board::guard(&app, &headers) {
        return r.into_response();
    }
    code_job(move || Ok(code::status_json(&Some(code::index(&code::tool(), &code::repo_path(&r.repo)?)?)))).await
}

async fn code_where(State(app): State<Arc<App>>, headers: HeaderMap, Json(r): Json<CodeReq>) -> Response {
    if let Err(r) = board::guard(&app, &headers) {
        return r.into_response();
    }
    code_job(move || Ok(code::answer_json(&r.name, &code::where_used(&code::tool(), &code::repo_path(&r.repo)?, &r.name)?))).await
}

async fn voice_start(State(app): State<Arc<App>>, headers: HeaderMap) -> Response {
    if let Err(r) = board::guard(&app, &headers) {
        return r.into_response();
    }
    match voice::start().await {
        Ok(()) => Json(json!({"recording": true})).into_response(),
        Err(e) => (StatusCode::BAD_GATEWAY, Json(json!({"error": e}))).into_response(),
    }
}

async fn voice_stop(State(app): State<Arc<App>>, headers: HeaderMap) -> Response {
    if let Err(r) = board::guard(&app, &headers) {
        return r.into_response();
    }
    match voice::stop().await {
        Ok(text) => Json(json!({"text": text})).into_response(),
        Err(e) => (StatusCode::BAD_GATEWAY, Json(json!({"error": e}))).into_response(),
    }
}

async fn idea_json(State(app): State<Arc<App>>, headers: HeaderMap, Json(req): Json<IdeaReq>) -> Response {
    if let Err(r) = board::guard(&app, &headers) {
        return r.into_response();
    }
    let idea = req.idea.trim();
    if idea.is_empty() || idea.chars().count() > MAX_TASK_CHARS {
        return (StatusCode::BAD_REQUEST, Json(json!({"error": format!("The idea must be 1 to {MAX_TASK_CHARS} characters.")}))).into_response();
    }
    let folder = req.folder.as_deref().map(str::trim).filter(|f| !f.is_empty() && std::path::Path::new(f).is_dir());
    match idea::run(idea, folder, &app.files).await {
        Ok(v) => Json(v).into_response(),
        Err(e) => (StatusCode::BAD_GATEWAY, Json(json!({"error": e}))).into_response(),
    }
}

#[derive(Deserialize)]
struct EnhanceReq {
    area: String,
    text: String,
}

/// the longest text a field sends to the enhancer: the biggest field is the full prompt
const MAX_ENHANCE_CHARS: usize = 20_000;

/// whether the enhance buttons can work: a writer is set up, or this is a dry run
async fn enhance_state(State(app): State<Arc<App>>, headers: HeaderMap) -> Response {
    if let Err(r) = board::guard_read(&app, &headers) {
        return r.into_response();
    }
    Json(json!({"on": matches!(app.brain, Brain::Dry(_)) || idea::enhance_on(&app.files)})).into_response()
}

/// the improved text of a field's text; the text is not stored or logged here
async fn enhance_text(State(app): State<Arc<App>>, headers: HeaderMap, Json(req): Json<EnhanceReq>) -> Response {
    if let Err(r) = board::guard(&app, &headers) {
        return r.into_response();
    }
    let text = req.text.trim();
    if text.is_empty() || text.chars().count() > MAX_ENHANCE_CHARS {
        return (StatusCode::BAD_REQUEST, Json(json!({"error": format!("The text must be 1 to {MAX_ENHANCE_CHARS} characters.")}))).into_response();
    }
    if idea::enhance_system(&req.area).is_none() {
        return (StatusCode::BAD_REQUEST, Json(json!({"error": "This field has no enhancer."}))).into_response();
    }
    // shortcut: --dry answers with the text behind a fixed label so pictures and tests need no model; real answers need a writer
    if matches!(app.brain, Brain::Dry(_)) {
        return Json(json!({"text": format!("Improved: {text}")})).into_response();
    }
    match idea::enhance(&req.area, text, &app.files).await {
        Ok(Some(t)) => Json(json!({"text": t})).into_response(),
        Ok(None) => (StatusCode::CONFLICT, Json(json!({"error": "No writing model is set up. Set one up in Setup."}))).into_response(),
        Err(e) => (StatusCode::BAD_GATEWAY, Json(json!({"error": e}))).into_response(),
    }
}

#[derive(Deserialize)]
struct RunReq {
    task: String,
}

async fn start(State(app): State<Arc<App>>, headers: HeaderMap, Json(req): Json<RunReq>) -> Response {
    if let Err(r) = board::guard(&app, &headers) {
        return r.into_response();
    }
    match begin(&app, &req.task) {
        Ok(()) => StatusCode::ACCEPTED.into_response(),
        Err(e) => e.into_response(),
    }
}

/// Starts a run of the graph on `task`. The page and the terminal prompt both come here.
fn begin(app: &Arc<App>, task: &str) -> Result<(), (StatusCode, String)> {
    let task = task.trim().to_string();
    if task.is_empty() || task.chars().count() > MAX_TASK_CHARS {
        return Err((StatusCode::BAD_REQUEST, format!("The task must be 1 to {MAX_TASK_CHARS} characters.")));
    }
    node_specs(app).map_err(|e| (StatusCode::BAD_REQUEST, e))?;
    {
        let mut run = app.run.lock().unwrap();
        if run.running {
            return Err((StatusCode::CONFLICT, "A run is still going.".into()));
        }
        *run = Run { task: task.clone(), running: true, ..Default::default() };
    }
    let a = app.clone();
    tokio::spawn(async move {
        let outcome = run_graph(&a, &task).await;
        let mut run = a.run.lock().unwrap();
        run.running = false;
        run.active.clear();
        run.outcome = outcome;
    });
    Ok(())
}

/// every page and route of this computer's listener; `gated` puts the doors in front
pub(crate) fn routes(app: Arc<App>) -> Router {
    let router = Router::new()
        .route("/", get(|| async { page(PAGE, "/") }))
        .route("/graph", get(|State(a): State<Arc<App>>| async move { Json(json!({"graph": a.graph, "brain": a.brain.name(&a.files)})) }))
        .route("/state", get(|State(a): State<Arc<App>>| async move { Json(a.run.lock().unwrap().clone()) }))
        .route("/run", post(start))
        .route("/idea", get(|| async { page(IDEA_PAGE, "/idea") }))
        .route("/idea.json", post(idea_json))
        .route("/enhance.json", get(enhance_state).post(enhance_text))
        .route("/voice.json", get(|| async { Json(voice::status()) }))
        .route("/brain/options.json", get(brainchoice::options_route))
        .route("/brain/choose", post(brainchoice::choose))
        .route("/brain/viking.json", get(vikingsetup::state_route))
        .route("/brain/viking/install", post(vikingsetup::install_route))
        .route("/brain/viking/uninstall", post(vikingsetup::uninstall_route))
        .route("/brain/viking/writer", post(vikingsetup::writer_route))
        .route("/brain/backfill", post(brain_backfill))
        .route("/brain/connect.json", get(skills::brain_status))
        .route("/brain/connect", post(skills::brain_connect))
        .route("/voice/options.json", get(voice::options_route))
        .route("/voice/choose", post(voice::choose))
        .route("/voice/setup.json", get(voice::setup_state))
        .route("/voice/text", post(voice::text_route).layer(axum::extract::DefaultBodyLimit::max(voice::MAX_WAV)))
        .route("/voice/start", post(voice_start))
        .route("/voice/stop", post(voice_stop))
        .route("/agents", get(|| async { page(AGENTS_PAGE, "/agents") }))
        .route("/agents.json", get(agentedit::list))
        .route("/agents/verify.json", get(verify::get_route))
        .route("/agents/verify", post(verify::post_route))
        .route("/agents/models.json", get(agentedit::models_route))
        .route("/requests", get(|| async { page(REQUESTS_PAGE, "/requests") }))
        .route("/requests.json", get(requests_json))
        .route("/requests/clear", post(requests_clear))
        .route("/usage.json", get(usage::route))
        .route("/agents/change", post(agentedit::change_route))
        .route("/brain", get(|| async { page(BRAIN_PAGE, "/brain") }))
        .route(
            "/brain.json",
            get(|| async {
                let mut s = tokio::task::spawn_blocking(brain::state).await.ok();
                if let (Some(s), Some(v)) = (s.as_mut(), viking::from_env()) {
                    s["backend"] = json!({"name": "OpenViking", "up": v.healthy().await});
                }
                Json(s)
            }),
        )
        .route("/brain/answer", post(brain_answer))
        .route("/brain/find", get(brain_find))
        .route("/brain/note", get(brain_note))
        .route("/reports", get(|| async { page(REPORTS_PAGE, "/reports") }))
        .route("/reports.json", get(report_list))
        .route("/reports/check", post(report_check))
        .route("/reports/{id}/state.json", get(report_state))
        .route("/reports/{id}/files/{file}", get(report_file))
        .route("/research", get(|| async { page(RESEARCH_PAGE, "/research") }))
        .route("/research.json", get(research::list_route))
        .route("/research/read", get(research::read_route))
        .route("/research/add", post(research::add_route))
        .route("/research/move", post(research::move_route))
        .route("/research/remove", post(research::remove_route))
        .route("/research/deep.json", get(deep::state_route))
        .route("/research/deep/start", post(deep::start_route))
        .route("/research/deep/clear", post(deep::clear_route))
        .route("/code", get(|| async { page(CODE_PAGE, "/code") }))
        .route("/code/status.json", get(code_status))
        .route("/code/index", post(code_index))
        .route("/code/where", post(code_where))
        .route("/projects", get(|| async { page(PROJECTS_PAGE, "/projects") }).post(projects::add_route))
        .route("/projects.json", get(projects::list))
        .route("/projects/current", post(projects::current_route))
        .route("/projects/check", post(projects::check_route))
        .route("/projects/roles", post(projects::roles_route))
        .route("/projects/auto", post(projects::auto_route))
        .route("/projects/once", post(projects::once_route))
        .route("/projects/resume", post(projects::resume_route))
        .route("/projects/preview", post(projects::preview_route))
        .route("/projects/remove", post(projects::remove_route))
        .route("/setup", get(|| async { page(SETUP_PAGE, "/setup") }))
        .route("/setup.json", get(setup::state))
        .route("/first.json", get(|State(app): State<Arc<App>>| async move { Json(json!({"first": !app.files.config.exists()})) }))
        .route("/setup/connections.json", get(setup::connections))
        .route("/setup/connection", post(setup::connection_change))
        .route("/setup/local.json", get(setup::local))
        .route("/hardware.json", get(hardware::get))
        .route("/platform.json", get(platform::get))
        .route("/hardware/refresh", post(hardware::refresh))
        .route("/setup/model-server", post(setup::add_server))
        .route("/setup/key-test", post(keytest::post))
        .route("/setup/key-to-keyring", post(setup::key_to_keyring_route))
        .route("/setup/system", post(setup::set_system))
        .route("/setup/starter", post(setup::write_starter_route))
        .route("/setup/install/{id}", post(setup::install))
        .route("/setup/signin/{id}", post(setup::signin))
        .route("/setup/signin.json", get(setup::signin_state))
        .route("/setup/small-model", post(local::begin))
        .route("/setup/small-model.json", get(local::state))
        .route("/setup/small-model/term", post(local::follow_term))
        .route("/setup/local/code/begin", post(local::begin_code))
        .route("/setup/local/code.json", get(local::code_state))
        .route("/setup/local/embed/begin", post(local::begin_embed))
        .route("/setup/local/embed.json", get(local::embed_state))
        .route("/setup/local-picks.json", get(local::picks_route))
        .route("/setup/local/ensure", post(local::ensure_route))
        .route("/setup/cloud.json", get(setup::cloud))
        .route("/setup/first-answer", post(setup::first_answer))
        .route("/setup/offers.json", get(offers::get))
        .route("/setup/flow.json", get(setupflow::get))
        .route("/setup/skip", post(setupflow::skip))
        .route("/keys.json", get(keys::get))
        .route("/setup/git.json", get(setup::git_state))
        .route("/setup/git-host", post(setup::set_git_host))
        .route("/setup/git-identity", post(forge::git_identity))
        .route("/setup/forge-test", post(forge::forge_test))
        .route("/turn", get(|| async { page(TURN_PAGE, "/turn") }))
        .route("/turn.json", get(turn::route))
        .route("/board", get(|| async { page(BOARD_PAGE, "/board") }))
        .route("/board.json", get(board::state))
        .route("/board/tasks.json", get(board::tasks))
        .route("/board/costs", get(board::costs))
        .route("/testset", get(board::testset::show))
        .route("/testset/task", post(board::testset::task_add))
        .route("/testset/task/edit", post(board::testset::task_edit))
        .route("/testset/task/remove", post(board::testset::task_remove))
        .route("/testset/compare", get(board::testset::compare_route))
        .route("/testset/run", post(board::testset::run_start))
        .route("/testset/run/stop", post(board::testset::run_stop))
        .route("/board/new", post(board::new_card))
        .route("/relay/{tok}/{name}/{*rest}", any(board::relay))
        .route("/phone.json", get(phone::state))
        .route("/phone/link.json", get(phone::link))
        .route("/phone/on", post(phone::on))
        .route("/phone/off", post(phone::off))
        .route("/phone/control", post(phone::control))
        .route("/phone/notice", post(phone::set_notice))
        .route("/phone/notice/test", post(phone::test_notice))
        .route("/phone/qr.svg", get(phone::qr))
        .route("/setup/mesh.json", get(phone::mesh_state))
        .route("/files", post(board::upload).layer(axum::extract::DefaultBodyLimit::max(board::MAX_FILE_BYTES)))
        .route("/board/{id}/move", post(board::move_card))
        .route("/board/{id}/delete", post(board::delete_card))
        .route("/board/{id}/finding", post(board::add_finding))
        .route("/board/{id}/start", post(board::start_card))
        .route("/board/{id}/cancel-hold", post(board::cancel_hold))
        .route("/board/{id}/stop", post(board::stop_card))
        .route("/board/{id}/merge", post(board::merge_card))
        .route("/board/{id}/diff", get(board::diff))
        .route("/board/{id}/diff/file", get(board::diff_file))
        .route("/board/{id}/answer", post(board::answer))
        .route("/board/{id}/hook", post(board::hook))
        .route("/term/{id}/ws", get(board::ws))
        .route("/board/{id}/send", post(board::send))
        .route("/board/{id}/sent", post(board::sent))
        .route("/board/{id}/check", post(board::check_card))
        .route("/board/{id}/check/stop", post(board::stop_check_card))
        .route("/board/{id}/round", post(board::round_card))
        .route("/board/{id}/preview", post(board::preview_card))
        .route("/board/{id}/preview/stop", post(board::stop_preview_card))
        .route("/board/{id}/pictures", post(board::pictures::take_card))
        .route("/board/{id}/picture/{width}", get(board::pictures::picture_file))
        .route("/board/{id}/links", post(board::card_links))
        .route("/board/{id}/lesson", get(agentsmd::lesson).post(agentsmd::add))
        .route("/board/{id}/lesson/ask", post(agentsmd::ask))
        .route("/board/{id}/file", get(board::file_view))
        .route("/board/{id}/review", post(board::review))
        .route("/board/{id}/brief", post(board::save_brief))
        .route("/board/{id}/task", post(board::save_task))
        .route("/board/{id}/brief/write", post(board::write_brief))
        .route("/board/{id}/session.json", get(board::session_view))
        .route("/board/{id}/conversation", get(board::conversation))
        .route("/session.json", get(session_latest))
        .route("/switches.json", get(|| async { Json(json!({"off": canvas::load_off()})) }))
        .route("/catalog.json", get(|| async { Json(catalog::report(&std::env::var_os("PATH").unwrap_or_default(), setup::family())) }))
        .route("/ledger.json", get(ledger::get_rows))
        .route("/ledger", post(ledger::save))
        .route("/ledger/verify", post(ledger::verify))
        .route("/graph/cost.json", get(graph_cost))
        .route("/prompt/check", post(|Json(v): Json<Value>| async move { Json(json!({"findings": promptcheck::check(v["text"].as_str().unwrap_or_default()), "source": promptcheck::SOURCE})) }))
        .route("/hygiene.json", get(|| async { Json(tokio::task::spawn_blocking(hygiene::scan_default).await.unwrap_or_default()) }))
        .route("/switches", post(switches_set))
        .route("/vendor/xterm.js", get(|| async { ([(axum::http::header::CONTENT_TYPE, "text/javascript")], XTERM_JS) }))
        .route("/vendor/addon-fit.js", get(|| async { ([(axum::http::header::CONTENT_TYPE, "text/javascript")], FIT_JS) }))
        .route("/vendor/monaco/{*path}", get(monaco))
        .route("/dragon/{name}", get(dragon))
        .route("/deck.json", get(|| async { ([(axum::http::header::CONTENT_TYPE, "application/json"), (axum::http::header::CACHE_CONTROL, "no-cache")], DECK_JSON) }))
        .route("/vendor/addon-search.js", get(|| async { ([(axum::http::header::CONTENT_TYPE, "text/javascript")], SEARCH_JS) }))
        .route("/vendor/xterm.css", get(|| async { ([(axum::http::header::CONTENT_TYPE, "text/css")], XTERM_CSS) }))
        .route("/budget", get(|| async { page(BUDGET_PAGE, "/budget") }))
        .route("/checker", get(|| async { page(CHECKER_PAGE, "/checker") }))
        .route("/checker.json", get(checker::route))
        .route("/checker/judge", get(checker::judge_get).post(checker::judge_set))
        .route("/checker/ask", post(checker::ask_route))
        .route("/checker/answers", get(checker::answers_get).post(checker::answers_set))
        .route("/look", post(look::set))
        .route("/ui.css", get(|| async { ([(axum::http::header::CONTENT_TYPE, "text/css")], UI_CSS) }))
        .route("/guide.js", get(|| async { ([(axum::http::header::CONTENT_TYPE, "text/javascript")], GUIDE_JS) }))
        .route("/drawer.js", get(|| async { ([(axum::http::header::CONTENT_TYPE, "text/javascript")], DRAWER_JS) }))
        .route("/catalog.js", get(|| async { ([(axum::http::header::CONTENT_TYPE, "text/javascript")], CATALOG_JS) }))
        .route("/voice.js", get(|| async { ([(axum::http::header::CONTENT_TYPE, "text/javascript")], VOICE_JS) }))
        .route(
            "/ui.js",
            get(|| async {
                (
                    [(axum::http::header::CONTENT_TYPE, "text/javascript"), (axum::http::header::CACHE_CONTROL, "no-cache")],
                    UI_JS.replace("__VERSION__", env!("CARGO_PKG_VERSION")).replace("__SERVER_START__", &std::process::id().to_string()),
                )
            }),
        )
        // which start of the server this is: a page made by an earlier start (before an install) reloads (web/ui.js)
        .route("/server-start", get(|| async { std::process::id().to_string() }))
        // the app window asks this a few times a second and hides the moment a stop begins, not when it ends
        .route(
            "/stopping",
            get(|| async {
                if STOPPING.load(std::sync::atomic::Ordering::SeqCst) {
                    "1"
                } else {
                    "0"
                }
            }),
        )
        .route("/quit", post(quit))
        // {hi} greets on the desktop launcher; {ai} marks the running app (tab, taskbar, tray); both in the picked design
        .route("/icon-hi.svg", get(|| async { ([(axum::http::header::CONTENT_TYPE, "image/svg+xml")], look::icon(look::ICONS_HI, &look::design())) }))
        .route("/icon-ai.svg", get(|| async { ([(axum::http::header::CONTENT_TYPE, "image/svg+xml")], look::icon(look::ICONS, &look::design())) }))
        .route("/designs.json", get(|| async { ([(axum::http::header::CONTENT_TYPE, "application/json")], look::DESIGNS_JSON) }))
        .route("/lines.json", get(|| async { ([(axum::http::header::CONTENT_TYPE, "application/json")], look::LINES_JSON) }))
        .route("/budget.json", get(|| async { Json(tokio::task::spawn_blocking(budget::scan_default).await.ok()) }))
        .route("/canvas", get(|| async { page(CANVAS_PAGE, "/canvas") }))
        .route("/rules.json", get(rules::list))
        .route("/skills.json", get(skills::list))
        .route("/gold/index.json", get(gold::index_route))
        .route("/gold.json", get(gold::gold_route))
        .route("/gold/add", post(gold::add_route))
        .route("/gold/remove", post(gold::remove_route))
        .route("/gold/sources", post(gold::sources_route))
        .route("/gold/public", post(gold::public_route))
        .route("/agents-md.json", get(agentsmd::get))
        .route("/agents-md", post(agentsmd::put))
        .route("/agents-md/line", post(agentsmd::put_line))
        .route("/skills/link", post(skills::link_route))
        .route("/skills/unlink", post(skills::unlink_route))
        .route("/skills/switch", post(skills::switch_route))
        .route("/skills/watch.json", get(skillwatch::get))
        .route("/skills/watch", post(skillwatch::set))
        .route("/skills/trigger", post(skills::trigger))
        .route("/toolshed.json", get(toolshed::list))
        .route("/toolshed/add", post(toolshed::add))
        .route("/toolshed/install", post(toolshed::install))
        .route("/rules/preview", post(rules::preview))
        .route("/rules/write", post(rules::write))
        .route("/canvas-parts.json", get(|| async { Json(tokio::task::spawn_blocking(|| canvas::parts(&budget::scan_default())).await.ok()) }))
        .route(
            "/canvas.json",
            // ?off=plugin:a@m,tool:Bash : the switches that are off
            get(|Query(q): Query<HashMap<String, String>>| async move {
                let off: Vec<String> = q.get("off").map(|o| o.split(',').map(String::from).collect()).unwrap_or_default();
                Json(tokio::task::spawn_blocking(move || canvas::document(&canvas::parts(&budget::scan_default()), &off)).await.ok())
            }),
        )
        .route(
            "/calls.json",
            // ?days=30&until=2026-11-11T06:40:00Z ; both optional
            get(|Query(q): Query<HashMap<String, String>>| async move {
                let days = q.get("days").and_then(|d| d.parse().ok()).filter(|d| (1..=3650).contains(d)).unwrap_or(30);
                let until = q.get("until").cloned();
                if until.as_deref().is_some_and(|u| calls::secs(u).is_none()) {
                    return (StatusCode::BAD_REQUEST, "until must look like 2026-11-11T06:40:00Z").into_response();
                }
                Json(tokio::task::spawn_blocking(move || calls::scan(&budget::claude_home(), until.as_deref(), days)).await.ok()).into_response()
            }),
        )
        .route("/conflicts.json", get(|| async { Json(conflicts_cached().await) }))
        .with_state(app);
    let router = look::LOGOS.iter().fold(router, |r, &(id, svg)| r.route(&format!("/logo-{id}.svg"), get(move || async move { ([(axum::http::header::CONTENT_TYPE, "image/svg+xml")], svg) })));
    look::ICONS.iter().fold(router, |r, &(id, svg)| r.route(&format!("/icon-ai-{id}.svg"), get(move || async move { ([(axum::http::header::CONTENT_TYPE, "image/svg+xml")], svg) })))
}

/// the doors of this computer's listener: the host name first, then the page's own Origin and cookie for changes
pub(crate) fn gated(routes: Router, addr: &str) -> Router {
    let hosts = Arc::new(Hosts::from_env(addr));
    routes.layer(middleware::from_fn_with_state(hosts.clone(), write_gate)).layer(middleware::from_fn_with_state(hosts, host_gate))
}

/// the cookie a hi.ai page gets with its HTML; named after the port, so two servers on one computer keep theirs
fn session_cookie(addr: &str) -> String {
    format!("hiai_s_{}", addr.rsplit_once(':').map_or("", |(_, p)| p))
}

/// Kept in a file only this user reads, so a restart of hi.ai does not lock out pages that are already open.
/// shortcut: never rotated; rotate it when hi.ai serves more than this computer's own pages
fn session_key() -> &'static str {
    static KEY: OnceLock<String> = OnceLock::new();
    KEY.get_or_init(|| {
        let fresh = || board::token().unwrap_or_else(|e| die(e));
        if cfg!(test) {
            return fresh();
        }
        let f = agent::state_dir().join("session-key");
        if let Some(k) = std::fs::read_to_string(&f).ok().map(|k| k.trim().to_string()).filter(|k| k.len() == 32) {
            return k;
        }
        let k = fresh();
        let _ = std::fs::create_dir_all(agent::state_dir());
        let _ = owner_only_file(&f).and_then(|mut w| std::io::Write::write_all(&mut w, k.as_bytes()));
        k
    })
}

/// Localhost is not authorisation (MCP Inspector, CVE-2025-49596): a request that changes something or opens a
/// terminal socket needs the page's own Origin and the cookie its HTML brought. A site open in the browser has
/// neither: it cannot read our Set-Cookie, and the browser names its real Origin.
/// shortcut: any program of any user on this computer can fetch a page and so the cookie; hand the cookie out only
/// through a launch link with a one-time key before hi.ai runs on a computer that several people use
async fn write_gate(State(h): State<Arc<Hosts>>, req: Request, next: Next) -> Response {
    let name = session_cookie(&h.addr);
    let has = phone::cookie(req.headers(), &name).is_some_and(|c| phone::same(&c, session_key()));
    let reads = matches!(*req.method(), Method::GET | Method::HEAD | Method::OPTIONS) && !req.headers().contains_key(header::UPGRADE);
    let path = req.uri().path();
    // an agent's hook posts from its own process, and a pane on a model server talks through the relay; the secret in
    // the address stands in for both
    let hook = (path.starts_with("/board/") && path.ends_with("/hook")) || path.starts_with("/relay/");
    if !reads && !hook && !(has && term::origin_ok(req.headers(), &h.addr)) {
        return (StatusCode::FORBIDDEN, Json(json!({"error": "This request did not come from a hi.ai page on this computer, so it was refused. Reload the page and try again."}))).into_response();
    }
    let mut res = next.run(req).await;
    let html = res.headers().get(header::CONTENT_TYPE).and_then(|v| v.to_str().ok()).is_some_and(|v| v.starts_with("text/html"));
    if reads && html && !has {
        if let Ok(v) = header::HeaderValue::from_str(&format!("{name}={}; HttpOnly; SameSite=Strict; Path=/", session_key())) {
            res.headers_mut().append(header::SET_COOKIE, v);
        }
    }
    res
}

/// The menu's sections that hold more than one page; their pages show as tabs over the content (S72). Each old
/// address still opens its own page, so links and the guide keep working.
const TABS: &[(&str, &[(&str, &str)])] =
    &[("Research", &[("/research", "Research"), ("/reports", "Reports")]), ("Brain & Context", &[("/brain", "Brain"), ("/code", "Code"), ("/budget", "Start load"), ("/checker", "Checker")])];

/// a page with the one shared menu (web/menu.html): its own item marked, its section's tabs over the content, and `id`'s design
fn page_for(html: &str, path: &str, id: &str) -> String {
    let tabs = TABS.iter().find(|(_, t)| t.iter().any(|(p, _)| *p == path));
    let item = tabs.map_or(path, |(_, t)| t[0].0);
    let mut menu = MENU.trim_end().to_string();
    let href = format!("href=\"{item}\"");
    if let Some(i) = menu.find(&href) {
        // a section with tabs: the tab is the page, the menu item marks the section
        menu.insert_str(i + href.len(), if tabs.is_none() { " aria-current=\"page\"" } else { " aria-current=\"true\"" });
    }
    let strip = tabs.map_or_else(String::new, |(name, t)| {
        let links: String = t.iter().map(|(p, l)| format!("<a href=\"{p}\"{}>{l}</a>", if *p == path { " aria-current=\"page\"" } else { "" })).collect();
        format!("\n<nav class=\"tabs\" aria-label=\"{}\">{links}</nav>", name.replace('&', "&amp;"))
    });
    let dressed = look::dress(html.replacen("<!--menu-->", &menu, 1).replacen("<main>", &format!("<main>{strip}"), 1), id);
    look::fill_line(dressed, id, path)
}

/// the record of requests, newest first
async fn requests_json(State(app): State<Arc<App>>, headers: HeaderMap) -> Response {
    if let Err(e) = board::guard_read(&app, &headers) {
        return e.into_response();
    }
    Json(json!({"requests": record::list(&record::file_of(&app.files.log))})).into_response()
}

/// removes all saved request records on this computer
async fn requests_clear(State(app): State<Arc<App>>, headers: HeaderMap) -> Response {
    if let Err(e) = board::guard(&app, &headers) {
        return e.into_response();
    }
    Json(json!({"cleared": record::clear(&record::file_of(&app.files.log))})).into_response()
}

fn page(html: &str, path: &str) -> Html<String> {
    Html(page_for(html, path, &look::design()))
}

/// the names this server answers to
struct Hosts {
    addr: String,
    extra: Vec<String>,
}

impl Hosts {
    fn from_env(addr: &str) -> Hosts {
        Hosts { addr: addr.into(), extra: term::extra_hosts() }
    }

    fn ok(&self, host: &str) -> bool {
        let port = self.addr.rsplit_once(':').map_or("", |(_, p)| p);
        let local = [self.addr.clone(), format!("localhost:{port}"), format!("127.0.0.1:{port}"), format!("[::1]:{port}")];
        local.iter().chain(&self.extra).any(|h| h.eq_ignore_ascii_case(host))
    }
}

/// A page on another name that points at this computer (DNS rebinding) sends its own Host, so it is refused.
async fn host_gate(State(h): State<Arc<Hosts>>, req: Request, next: Next) -> Response {
    if req.headers().get(header::HOST).and_then(|v| v.to_str().ok()).is_some_and(|v| h.ok(v)) {
        return next.run(req).await;
    }
    (StatusCode::FORBIDDEN, "hi.ai does not answer to this host name. Open it as 127.0.0.1 or localhost, or list the name in HI_AI_HOSTS.").into_response()
}

/// A new file only this user may read: mode 0600 on Unix. On Windows a file under the user's profile already
/// inherits an access list for that user, the administrators and the system only.
pub(crate) fn owner_only_file(path: &std::path::Path) -> std::io::Result<std::fs::File> {
    let mut o = std::fs::OpenOptions::new();
    o.write(true).create(true).truncate(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut o, 0o600);
    o.open(path)
}

/// a stop has begun: the server still answers while its terminals end, and /stopping says so
static STOPPING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Ctrl-C or SIGTERM, then every terminal is stopped (TERM, then KILL) before the server exits.
async fn shutdown(app: Arc<App>) {
    #[cfg(unix)]
    let term = async {
        let mut s = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()).unwrap_or_else(|e| die(e));
        s.recv().await
    };
    // Windows has no SIGTERM; a stop arrives as Ctrl-C or Ctrl-Break, which ctrl_c covers
    #[cfg(not(unix))]
    let term = std::future::pending::<Option<()>>();
    tokio::select! { _ = tokio::signal::ctrl_c() => {}, _ = term => {}, _ = desktop::QUIT.notified() => {} }
    STOPPING.store(true, std::sync::atomic::Ordering::SeqCst);
    desktop::close_window();
    // open page sockets could hold a graceful stop forever
    tokio::spawn(async {
        tokio::time::sleep(Duration::from_secs(6)).await;
        std::process::exit(0)
    });
    // research, report checks and the idea box run agents outside the board's terminals
    tokio::join!(app.board.stop_all(), agent::stop_all());
    local::stop().await;
    vikingsetup::stop();
}

fn sgr(hex: &str, bold: bool) -> String {
    let (r, g, b) = look::channels(hex).expect("design hex");
    if bold {
        format!("1;{};2;{r};{g};{b}", 38)
    } else {
        format!("{};2;{r};{g};{b}", 38)
    }
}

/// The start screen: the name, what thinks, the measured start load of the last session, where to look.
fn banner_for(addr: &str, brain: &str, start: Option<u64>, color: bool, id: &str) -> String {
    // the logo colours as 24 bit terminal colours; plain text when the output is not a terminal
    let c = |rgb: &str, t: &str| if color { format!("\x1b[{rgb}m{t}\x1b[0m") } else { t.to_string() };
    let cols = look::colours_for(id);
    let (ink, sig) = (sgr(&cols.ink, false), sgr(&cols.signal, true));
    let (before, after) = look::logo_line(id).split_once("hi ai").expect("logo line holds hi ai");
    let load = match start {
        Some(n) => format!("your last agent session loaded {} tokens before you typed", budget::thousands(n)),
        None => "no agent session log yet: start one, then open the start load page".into(),
    };
    format!(
        "\n  {}{}{}\n  {}\n\n  {} {}\n  {} {}\n  {}\n",
        c(&ink, before),
        c(&sig, "hi ai"),
        c(&ink, after),
        c(&ink, &format!("hi.ai {}  a prompt graph you can watch", env!("CARGO_PKG_VERSION"))),
        c(&ink, "●"),
        c(&ink, &format!("brain: {brain}")),
        c(&ink, "●"),
        c(&ink, &load),
        c(&ink, &format!("→ http://{addr}   start load: http://{addr}/budget")),
    )
}

fn banner(addr: &str, brain: &str, start: Option<u64>, color: bool) -> String {
    banner_for(addr, brain, start, color, &look::design())
}

/// Type an idea in the terminal and it runs, like the Run button on the page.
fn idea_prompt(app: Arc<App>, addr: String, color: bool) {
    let rt = tokio::runtime::Handle::current();
    std::thread::spawn(move || {
        let _rt = rt.enter();
        let label = if color { "\x1b[1m  Idea:\x1b[0m " } else { "  Idea: " };
        let mut line = String::new();
        loop {
            print!("\n{label}");
            let _ = std::io::Write::flush(&mut std::io::stdout());
            line.clear();
            if std::io::stdin().read_line(&mut line).unwrap_or(0) == 0 {
                break;
            }
            if line.trim().is_empty() {
                continue;
            }
            let size = format!("{} characters, about {} tokens", line.trim().chars().count(), budget::estimate(line.trim()));
            match begin(&app, &line) {
                Ok(()) => println!("  {size}. Running: watch it on http://{addr}"),
                Err((_, why)) => println!("  {why}"),
            }
        }
    });
}

fn die(msg: impl std::fmt::Display) -> ! {
    eprintln!("hi.ai: {msg}");
    std::process::exit(1)
}

/// `hi-ai hook`: an agent's hook command. Passes the hook JSON from stdin to the board and always exits 0 quickly,
/// so a server that is down never blocks the agent.
async fn hook() {
    use std::io::Read;
    let (mut body, Ok(url)) = (String::new(), std::env::var("HI_AI_HOOK")) else { return };
    let _ = std::io::stdin().read_to_string(&mut body);
    if let Ok(http) = reqwest::Client::builder().timeout(Duration::from_secs(3)).build() {
        let _ = http.post(url).header("Content-Type", "application/json").body(body).send().await;
    }
}

// Shared with `run` so a subcommand cannot exist in one without the other; keeping the words in one const
// list and driving both `is_server_start` and the subcommand match from it is least fragile because adding
// a branch to `run` without updating `SUBCOMMANDS` stops it from running, and tests check both stay in sync.
const SUBCOMMANDS: &[&str] =
    &["--help", "-h", "help", "--version", "-V", "ask", "follow", "brain", "code", "report", "research", "doctor", "catalog", "open", "update", "desktop", "hook", "rule", "usage-tap"];

fn is_server_start(args: &[String]) -> bool {
    is_server_start_with(args, desktop::has_screen())
}

fn is_server_start_with(args: &[String], has_screen: bool) -> bool {
    match args.first().map(String::as_str) {
        None => !has_screen,
        Some(cmd) => !SUBCOMMANDS.contains(&cmd),
    }
}

/// the server takes only `--dry` and `--tray` (and a graph file); any other word starting with "-" is a typo, never a start
fn unknown_option(args: &[String]) -> Option<&str> {
    args.iter().map(String::as_str).find(|a| a.starts_with('-') && !matches!(*a, "--dry" | "--tray"))
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    desktop::add_local_bin();
    desktop::no_proxy_local();
    // the local day is learned here, before the runtime, so no async caller ever waits for it
    notemeta::init_local_offset();
    // the server only: subcommands run as hooks on every tool call and must stay fast
    if is_server_start(&args) {
        desktop::login_env();
        desktop::no_proxy_local();
    }
    tokio::runtime::Builder::new_multi_thread().enable_all().build().unwrap_or_else(|e| die(format!("cannot start runtime: {e}"))).block_on(run(args));
}

async fn run(mut args: Vec<String>) {
    match args.first().map(String::as_str) {
        Some(cmd) if SUBCOMMANDS.contains(&cmd) => match cmd {
            "--help" | "-h" | "help" => {
                print!("{HELP}");
                return;
            }
            "--version" | "-V" => {
                println!("hi.ai {}", env!("CARGO_PKG_VERSION"));
                return;
            }
            "ask" => std::process::exit(ask_cli(&args[1..]).await),
            "follow" => {
                let Some(url) = args.get(1) else { die("usage: hi-ai follow <url>") };
                std::process::exit(local::follow_cli(url).await);
            }
            "brain" => std::process::exit(viking::cli(&args[1..]).await),
            "code" => std::process::exit(code::cli(&args[1..])),
            "report" => std::process::exit(report::cli(&args[1..]).await),
            "research" => std::process::exit(research::cli(&args[1..]).await),
            "doctor" => std::process::exit(setup::cli(&args[1..]).await),
            "catalog" => std::process::exit(local::catalog_cli(&args[1..]).await),
            // plain `hi-ai` opens the app; with no screen it serves instead, so a terminal on a server still gets an answer
            "open" => std::process::exit(desktop::open_cli()),
            "update" => std::process::exit(updates::cli(&args[1..])),
            "desktop" => std::process::exit(desktop::cli(&args[1..])),
            "hook" => return hook().await,
            "rule" => std::process::exit(rules::cli(&args[1..])),
            "usage-tap" => std::process::exit(usagetap::cli()),
            _ => unreachable!("all SUBCOMMANDS entries are handled above"),
        },
        None if desktop::has_screen() => std::process::exit(desktop::open_cli()),
        None => {
            let addr = std::env::var("HI_AI_ADDR").unwrap_or_else(|_| "127.0.0.1:8650".into());
            eprintln!("hi.ai: this computer has no screen, so no window opens. Serving instead: open http://{addr}/idea in a browser.");
        }
        Some("serve") => {
            args.remove(0);
        }
        Some(_) => {}
    }
    if let Some(bad) = unknown_option(&args) {
        eprintln!("hi.ai: unknown option {bad}\n{HELP}");
        std::process::exit(2);
    }
    let src = match args.iter().find(|a| !a.starts_with("--")) {
        Some(p) => std::fs::read_to_string(p).unwrap_or_else(|e| die(format!("cannot read {p}: {e}"))),
        None => DEFAULT_GRAPH.to_string(),
    };
    let graph: Graph = serde_json::from_str(&src).unwrap_or_else(|e| die(format!("bad graph: {e}")));
    graph.check().unwrap_or_else(|e| die(format!("bad graph: {e}")));
    let brain = if args.iter().any(|a| a == "--dry") { Brain::Dry(DRY_WAIT) } else { Brain::Writer };
    let fixtures = fixture::folder(&args, std::env::var_os("HI_AI_FIXTURES")).unwrap_or_else(|e| die(e));
    let addr = std::env::var("HI_AI_ADDR").unwrap_or_else(|_| "127.0.0.1:8650".into());
    // bound before the board loads: a second server (a manual start while the tray one runs) stops here, before it commits in running cards' worktrees
    let listener = tokio::net::TcpListener::bind(&addr).await.unwrap_or_else(|e| die(format!("cannot listen on {addr}: {e}")));
    // warm the slow rule scan so the first Start load page does not wait for it
    tokio::spawn(conflicts_cached());
    // the same for the program check: asked one after another by a first page, the cold starts add up to seconds.
    // A plain thread, so a quit during the check does not wait for it
    if fixtures.is_none() {
        std::thread::spawn(verify::warm);
    }
    let app = Arc::new(App {
        graph,
        brain,
        run: Mutex::new(Run::default()),
        files: agent::Files::default_paths(),
        usage: Mutex::new(HashMap::new()),
        board: Arc::new(board::Board::load(agent::state_dir().join("board.json"), &addr)),
        phone: Default::default(),
    });
    tokio::spawn(board::watch_waits(app.board.clone()));
    app.board.set_config(app.files.config.clone());
    tokio::spawn(board::follow_usage_loop(app.clone()));
    // deep researches the providers already run go on after a restart
    tokio::task::spawn_blocking(deep::resume);
    let color = std::io::stdout().is_terminal() && std::env::var_os("NO_COLOR").is_none();
    let load = budget::scan_default().latest.map(|s| s.start);
    print!("{}", banner(&addr, app.brain.name(&app.files), load, color));
    if std::io::stdin().is_terminal() {
        idea_prompt(app.clone(), addr.clone(), color);
    }

    let mut routes = routes(app.clone());
    if let Some(dir) = fixtures {
        eprintln!("hi.ai: fixture mode: every .json answer comes from {}, nothing is saved", dir.display());
        routes = fixture::layer(routes, dir);
    }
    // the phone link serves the same routes behind its own gate
    let _ = app.phone.routes.set(routes.clone());
    let router = gated(routes, &addr);
    // the tray lives as long as the server; with no tray host it logs one line and the server goes on
    if args.iter().any(|a| a == "--tray") {
        desktop::tray().await;
    }
    if !args.iter().any(|a| a == "--dry") {
        tokio::spawn(viking::start_if_down());
        tokio::spawn(local::refresh_catalog_daily());
    }
    axum::serve(listener, router).with_graceful_shutdown(shutdown(app)).await.unwrap_or_else(|e| die(e));
}

/// the scan walks every checkout and asks systemd (about 2 s), so pages share one result for a minute
async fn conflicts_cached() -> Value {
    static LAST: std::sync::Mutex<Option<(std::time::Instant, Value)>> = std::sync::Mutex::new(None);
    if let Some((t, v)) = LAST.lock().unwrap().as_ref() {
        if t.elapsed() < Duration::from_secs(60) {
            return v.clone();
        }
    }
    let v = tokio::task::spawn_blocking(|| serde_json::to_value(conflicts::scan_default()).unwrap_or(Value::Null)).await.unwrap_or(Value::Null);
    *LAST.lock().unwrap() = Some((std::time::Instant::now(), v.clone()));
    v
}

/// writes an executable test script through `sh`, so this process never holds a write handle a parallel test's fork could inherit (exec would fail with "Text file busy")
#[cfg(all(test, unix))]
pub(crate) fn write_script(path: &std::path::Path, text: &str) {
    use std::io::Write;
    let mut c = std::process::Command::new("sh").args(["-c", "cat > \"$0\" && chmod 755 \"$0\""]).arg(path).stdin(std::process::Stdio::piped()).spawn().unwrap();
    c.stdin.take().unwrap().write_all(text.as_bytes()).unwrap();
    assert!(c.wait().unwrap().success());
}

#[cfg(test)]
mod tests {
    /// S69: the status line says "live model" only while a writer is set, and that writer answers graph nodes
    #[cfg(unix)]
    #[tokio::test]
    async fn the_brain_is_live_only_with_a_writer_and_asks_that_writer() {
        if std::env::var_os("HI_AI_AGENT").is_some() {
            return;
        }
        let d = std::env::temp_dir().join(format!("hiai-test-brain-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let files = super::agent::Files { config: d.join("agents.json"), log: d.join("log.jsonl") };
        let (live, dry) = (super::Brain::Writer, super::Brain::Dry(std::time::Duration::ZERO));
        assert_eq!(live.name(&files), "dry run", "no settings");
        std::fs::write(&files.config, r#"{"idea": "hosted", "agents": []}"#).unwrap();
        assert_eq!(live.name(&files), "dry run", "a writer that names no agent is none");
        std::fs::write(&files.config, r#"{"idea": "w/m", "agents": [{"name": "w", "command": ["echo"], "models": [{"name": "m"}]}]}"#).unwrap();
        assert_eq!((live.name(&files), dry.name(&files)), ("live model", "dry run"));
        assert_eq!(live.ask(&files, "hello there", 1).await.unwrap().text, "hello there", "the writer answers the node");
        assert!(dry.ask(&files, "hello there", 1).await.unwrap().text.starts_with("Dry run"));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn every_page_has_the_same_menu_with_its_own_place_marked() {
        let pages = [
            ("/", PAGE),
            ("/projects", PROJECTS_PAGE),
            ("/canvas", CANVAS_PAGE),
            ("/budget", BUDGET_PAGE),
            ("/checker", CHECKER_PAGE),
            ("/agents", AGENTS_PAGE),
            ("/requests", REQUESTS_PAGE),
            ("/code", CODE_PAGE),
            ("/brain", BRAIN_PAGE),
            ("/idea", IDEA_PAGE),
            ("/reports", REPORTS_PAGE),
            ("/research", RESEARCH_PAGE),
            ("/setup", SETUP_PAGE),
            ("/board", BOARD_PAGE),
            ("/turn", TURN_PAGE),
        ];
        let rail = |p: &str| p.split_once("<div class=\"rail\">").and_then(|(_, r)| r.split_once("</nav>\n<button")).map(|(m, _)| m.to_string()).expect("a page without the shared menu");
        let unmarked = |m: &str| m.replace(" aria-current=\"page\"", "").replace(" aria-current=\"true\"", "");
        let plain = unmarked(&rail(&page(PAGE, "/").0));
        let picked = look::design();
        let designs: Value = serde_json::from_str(include_str!("../web/designs.json")).unwrap();
        let ids: Vec<&str> = designs["languages"].as_array().unwrap().iter().map(|l| l["id"].as_str().unwrap()).collect();
        assert!(!ids.is_empty());
        for (path, src) in pages {
            assert!(src.contains("<!--menu-->") && !src.contains("aria-label=\"Pages\""), "{path} has its own menu");
            let html = page(src, path).0;
            assert_eq!(unmarked(&rail(&html)), plain, "{path}");
            // its own link is marked once (menu, switcher or tab), so every page is reachable from the menu
            assert_eq!(html.matches(&format!("href=\"{path}\" aria-current=\"page\"")).count(), 1, "{path} does not mark itself");
            // marks in the markup; a page's script or style may name the attribute (the setup steps do)
            assert!(html.matches("aria-current=\"").count() <= 2, "{path}");
            assert!(html.contains("<link rel=\"stylesheet\" href=\"/ui.css\">"), "{path}");
            assert_eq!(html.matches(&format!("data-design=\"{picked}\"")).count(), 1, "{path} does not carry design {picked}");
            assert!(html.contains(&format!("<html lang=\"en\" data-design=\"{picked}\"")), "{path} does not mark html with {picked}");
            for id in look::ids() {
                let dressed = page_for(src, path, id);
                assert!(dressed.contains(&format!("<html lang=\"en\" data-design=\"{id}\"")), "{path} {id} cannot carry design");
                assert!(dressed.contains(&format!("src=\"/logo-{id}.svg\"")) && !dressed.contains("src=\"/logo.svg\""), "{path} {id} wrong logo");
                let w = look::logo_width_for(id).expect("logo viewBox");
                assert!(dressed.contains(&format!("width=\"{w}\"")), "{path} {id} wrong logo width");
                assert!(!dressed.contains("<!--line-->") && !dressed.contains("<!--head:"), "{path} {id} left a placeholder");
                let line = look::line_html(id, path).unwrap();
                assert!(dressed.contains(&format!("<p class=\"sig\"><code>{line}</code></p>")), "{path} {id} lacks its code line");
                for m in ["work", "harness", "system"] {
                    assert!(dressed.contains(&format!("<span class=\"group\" data-head=\"{m}\">{}</span>", look::head_html(id, m))), "{path} {id} lacks head {m}");
                }
                let ground = &look::colours_for(id).ground;
                assert!(dressed.contains(&format!("href=\"/icon-ai-{id}.svg\"><meta name=\"theme-color\" content=\"{ground}\">")), "{path} {id} lacks its page icon or browser bar colour");
            }
            assert_eq!(html.matches("<header class=\"top\">").count(), 1, "{path}");
            assert!(html.contains("<p class=\"sig\"><code>") && html.contains("<script src=\"/ui.js\" defer></script>"), "{path} lacks its code line or the status bar");
        }
        assert!(page(REPORTS_PAGE, "/reports").0.contains("<a href=\"/research\" aria-current=\"true\""), "a tab marks its menu item as the section");
        assert_eq!(plain.matches(" href=\"").count(), 11, "the switcher's link and ten menu items");
    }

    fn check_main_rules(css: &str, name: &str) -> Result<(), String> {
        let mut clean = String::with_capacity(css.len());
        let mut rest = css;
        while let Some(i) = rest.find("/*") {
            clean.push_str(&rest[..i]);
            rest = match rest[i + 2..].find("*/") {
                Some(j) => &rest[i + 2 + j + 2..],
                None => "",
            };
        }
        clean.push_str(rest);

        let bytes = clean.as_bytes();
        let mut i = 0;
        let mut start = 0;
        while i < bytes.len() {
            match bytes[i] {
                b'{' => {
                    let sel = clean[start..i].trim();
                    if sel.starts_with('@') {
                        start = i + 1;
                        i += 1;
                        continue;
                    }
                    let mut depth = 1usize;
                    let body_start = i + 1;
                    i += 1;
                    while i < bytes.len() && depth > 0 {
                        if bytes[i] == b'{' {
                            depth += 1;
                        } else if bytes[i] == b'}' {
                            depth -= 1;
                        }
                        i += 1;
                    }
                    let body: String = clean[body_start..i.saturating_sub(1)].chars().filter(|c| !c.is_whitespace()).collect();
                    let targets_main = sel.split(',').any(|s| {
                        let s: String = s.chars().filter(|c| !c.is_whitespace()).collect();
                        s == "main" || s == "body>main"
                    });
                    if targets_main {
                        if body.contains("display:grid") || body.contains("grid-template-columns") || body.contains("grid-template-rows") {
                            return Err(format!("{name}: <main> is a layout grid ({sel} {{{body}}}); .firstrun would stretch in its first cell"));
                        }
                        if body.contains("display:flex") && !body.contains("flex-direction:column") {
                            return Err(format!("{name}: <main> is a row flex container ({sel} {{{body}}})"));
                        }
                    }
                    start = i;
                }
                b';' | b'}' => {
                    start = i + 1;
                    i += 1;
                }
                _ => i += 1,
            }
        }
        Ok(())
    }

    /// S75: the first-run notice is prepended to <main> on every page except /setup, so no page may make <main> itself
    /// the stretching layout grid (as index.html once did), and .firstrun must keep flex:none
    #[test]
    fn first_run_notice_never_sits_inside_a_layout_grid() {
        assert!(check_main_rules("main { display: grid; grid-template-columns: 1fr 1fr; }", "bad").is_err());
        assert!(check_main_rules("@media (max-width: 900px) { main { grid-template-rows: 56% 1fr; } }", "bad").is_err());
        assert!(check_main_rules("main { display: flex; }", "bad").is_err());
        assert!(check_main_rules("button.main { display: grid; }", "ok").is_ok());

        let web = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("web");
        let ui_js = std::fs::read_to_string(web.join("ui.js")).unwrap();
        assert!(ui_js.contains("className: 'firstrun'") && ui_js.contains("document.querySelector('main').prepend(p)"));
        let ui_css = std::fs::read_to_string(web.join("ui.css")).unwrap();
        assert!(ui_css.contains("main .firstrun{flex:none;"), "ui.css must keep .firstrun non-stretching");
        check_main_rules(&ui_css, "ui.css").unwrap();

        let mut html_count = 0usize;
        for entry in std::fs::read_dir(&web).unwrap().flatten() {
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()) != Some("html") {
                continue;
            }
            let name = path.file_name().unwrap().to_string_lossy().into_owned();
            if name == "menu.html" {
                continue;
            }
            html_count += 1;
            let src = std::fs::read_to_string(&path).unwrap();
            assert!(src.contains("<main>") && src.contains("</main>"), "{name} lacks <main>");
            let mut rest = src.as_str();
            while let Some(s) = rest.find("<style") {
                let after_open = &rest[s..];
                let Some(gt) = after_open.find('>') else { break };
                let inner = &after_open[gt + 1..];
                let Some(end) = inner.find("</style>") else { break };
                check_main_rules(&inner[..end], &name).unwrap();
                rest = &inner[end + "</style>".len()..];
            }
        }
        assert!(html_count >= 13, "expected all pages, saw {html_count}");

        let index = std::fs::read_to_string(web.join("index.html")).unwrap();
        assert!(index.contains("<main>\n  <div class=\"panes\">") && index.contains(".panes { flex: 1 1 0; display: grid;"));
        assert!(index.contains("main > p.firstrun { margin: 14px 20px 4px; }"));
    }

    /// S75: below 900 px the menu strip fades its right edge until scrolled to the end
    #[test]
    fn narrow_nav_fades_right_edge_until_at_end() {
        let web = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("web");
        let ui_css = std::fs::read_to_string(web.join("ui.css")).unwrap();
        assert!(ui_css.contains("mask-image:linear-gradient(to right"));
        assert!(ui_css.contains("nav.atend"));
        let ui_js = std::fs::read_to_string(web.join("ui.js")).unwrap();
        assert!(ui_js.contains("atend"));
    }

    /// S77: the CLI Agents menu badge reports programs found on PATH ("N found"), never "ready"
    #[test]
    fn agents_badge_says_found_not_ready() {
        let ui_js = std::fs::read_to_string(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("web/ui.js")).unwrap();
        assert!(ui_js.contains("n + ' found'") && !ui_js.contains("' ready'"), "ui.js should say N found, not N ready");
    }

    /// S77: the menu context badge matches Cockpit's paneContext: session.window first, 200k/1M fallback for claude only
    #[test]
    fn menu_context_badge_uses_session_window_or_claude_fallback() {
        let ui_js = std::fs::read_to_string(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("web/ui.js")).unwrap();
        assert!(ui_js.contains("s.window") && ui_js.contains("exe === 'claude'") && ui_js.contains("used && win"), "ui.js must follow paneContext window rule");
        assert!(ui_js.contains("shortcut: Claude Code keeps 200k tokens"), "ui.js should keep the shortcut comment");
    }

    use super::*;
    use std::path::PathBuf;

    pub(crate) fn test_app(graph: Graph, files: agent::Files) -> App {
        App {
            graph,
            brain: Brain::Dry(Duration::ZERO),
            run: Mutex::new(Run::default()),
            files,
            usage: Mutex::new(HashMap::new()),
            board: Arc::new(board::Board::load(std::env::temp_dir().join(format!("hiai-test-board-{}.json", std::process::id())), "127.0.0.1:1")),
            phone: Default::default(),
        }
    }

    #[test]
    fn only_our_own_host_names_get_an_answer() {
        let h = Hosts { addr: "127.0.0.1:8650".into(), extra: vec!["hi.lan:8650".into()] };
        for ok in ["127.0.0.1:8650", "localhost:8650", "LOCALHOST:8650", "[::1]:8650", "hi.lan:8650"] {
            assert!(h.ok(ok), "{ok}");
        }
        for bad in ["evil.example:8650", "127.0.0.1:9999", "127.0.0.1", "", "hi.lan:1"] {
            assert!(!h.ok(bad), "{bad}");
        }
    }

    #[test]
    fn score_reads_the_last_score() {
        assert_eq!(score("SCORE: 3\nlater **Score:** 8/10"), Some(8));
        assert_eq!(score("no number here"), None);
    }

    #[test]
    fn the_start_screen_shows_real_numbers() {
        use budget::thousands;
        assert_eq!((thousands(0), thousands(999), thousands(1000), thousands(75_170)), ("0".into(), "999".into(), "1,000".into(), "75,170".into()));
        for id in look::ids() {
            let line = look::logo_line(id);
            let (before, after) = line.split_once("hi ai").unwrap();
            let plain = banner_for("127.0.0.1:8650", "dry run", Some(75_170), false, id);
            assert!(plain.contains("hi.ai") && plain.contains("75,170 tokens") && plain.contains("http://127.0.0.1:8650/budget"), "{id}");
            assert!(!plain.contains('\x1b'), "{id}");
            assert!(plain.contains(line), "{id}");

            let cols = look::colours_for(id);
            let (ink, sig) = (sgr(&cols.ink, false), sgr(&cols.signal, true));
            let coloured = banner_for("a", "b", None, true, id);
            assert!(coloured.contains(&format!("\x1b[{ink}m{before}\x1b[0m")), "{id} ink before");
            assert!(coloured.contains(&format!("\x1b[{sig}mhi ai\x1b[0m")), "{id} signal hi ai");
            assert!(coloured.contains(&format!("\x1b[{ink}m{after}\x1b[0m")), "{id} ink after");
            assert!(coloured.contains(&format!("\x1b[{ink}m●\x1b[0m")), "{id} ink dot");
        }
        assert!(!banner("a", "b", None, false).contains('\x1b'));
    }

    #[test]
    fn fill_is_one_pass() {
        let vars: HashMap<String, String> = [("task", "{critic}"), ("critic", "x")].map(|(k, v)| (k.into(), v.into())).into();
        assert_eq!(fill("{task}|{critic}|{nope}", &vars), "{critic}|x|{nope}");
    }

    #[test]
    fn check_finds_a_lost_edge() {
        let mut g: Graph = serde_json::from_str(DEFAULT_GRAPH).unwrap();
        assert!(g.check().is_ok());
        g.nodes[0].next = "nowhere".into();
        assert!(g.check().unwrap_err().contains("nowhere"));
    }

    #[tokio::test]
    async fn a_fan_runs_its_agents_side_by_side_and_the_next_node_reads_them_all() {
        let dir = agent::tests::tmp("fan");
        let slow = agent::tests::fake(&dir, "slow.sh", &format!("sleep 1\n{}", agent::tests::REPLY));
        let files = agent::Files { config: dir.join("agents.json"), log: dir.join("log.jsonl") };
        std::fs::write(&files.config, json!({"agents": [{"name": "tool", "command": ["sh", slow], "models": [{"name": "small"}]}]}).to_string()).unwrap();
        let g: Graph = serde_json::from_value(json!({"start": "fan", "max_steps": 4, "nodes": [
            {"id": "fan", "label": "Find", "kind": "fan", "x": 0, "y": 0, "fan": ["a", "b", "c"], "next": "w"},
            {"id": "a", "label": "A", "kind": "llm", "x": 1, "y": 0, "prompt": "{task} 1", "agent": "tool/small", "next": "w"},
            {"id": "b", "label": "B", "kind": "llm", "x": 1, "y": 1, "prompt": "{task} 2", "agent": "tool/small", "next": "w"},
            {"id": "c", "label": "C", "kind": "llm", "x": 1, "y": 2, "prompt": "{task} 3", "agent": "tool/small", "next": "w"},
            {"id": "w", "label": "Writer", "kind": "out", "x": 2, "y": 0, "prompt": "{a}|{b}|{c}", "next": "end"}
        ]}))
        .unwrap();
        g.check().unwrap();
        let app = Arc::new(test_app(g, files));
        let t0 = Instant::now();
        assert_eq!(run_graph(&app, "t").await, "done");
        assert!(t0.elapsed() < Duration::from_millis(2500), "three 1 s agents took {:?}: not side by side", t0.elapsed());
        let run = app.run.lock().unwrap();
        let mut members: Vec<&str> = run.steps.iter().filter(|s| s.agent == "tool/small").map(|s| s.node.as_str()).collect();
        members.sort_unstable();
        assert_eq!(members, ["a", "b", "c"]);
        assert!(run.steps.iter().any(|s| s.node == "fan" && s.text.starts_with("3 ran side by side")));
        assert_eq!(run.steps.last().unwrap().text.matches("The answer.").count(), 3);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn the_example_research_graph_is_valid() {
        let g: Graph = serde_json::from_str(include_str!("../graphs/research.json")).unwrap();
        g.check().unwrap();
        assert_eq!(g.node("find").unwrap().fan.len(), 3);
    }

    #[test]
    fn a_fan_may_only_run_llm_nodes() {
        let g: Graph = serde_json::from_value(json!({"start": "f", "max_steps": 2, "nodes": [
            {"id": "f", "label": "F", "kind": "fan", "x": 0, "y": 0, "fan": ["o"], "next": "end"},
            {"id": "o", "label": "O", "kind": "out", "x": 1, "y": 0, "next": "end"}
        ]}))
        .unwrap();
        assert!(g.check().unwrap_err().contains("not an llm node"));
    }

    #[tokio::test]
    async fn dry_run_retries_once_then_passes() {
        let graph: Graph = serde_json::from_str(DEFAULT_GRAPH).unwrap();
        let app = Arc::new(test_app(graph, agent::Files { config: PathBuf::from("/nonexistent/agents.json"), log: PathBuf::from("/nonexistent/log") }));
        assert_eq!(run_graph(&app, "say hi").await, "done");
        let run = app.run.lock().unwrap();
        let path: Vec<&str> = run.steps.iter().map(|s| s.node.as_str()).collect();
        assert_eq!(path, ["builder", "critic", "gate", "builder", "critic", "gate", "answer"]);
        assert!(run.steps[6].text.contains("round 2"));
    }

    /// a two node graph: the first node on a chosen agent, the second on the dry brain
    fn agent_graph(key: &str) -> Graph {
        serde_json::from_value(json!({"start": "a", "max_steps": 4, "nodes": [
            {"id": "a", "label": "A", "kind": "llm", "x": 0, "y": 0, "prompt": "Do {task}", "agent": key, "next": "b"},
            {"id": "b", "label": "B", "kind": "llm", "x": 1, "y": 0, "prompt": "Check {a}", "next": "end"}
        ]}))
        .unwrap()
    }

    #[tokio::test]
    async fn an_unknown_agent_stops_before_the_run_starts() {
        let dir = agent::tests::tmp("unknown");
        let files = agent::Files { config: dir.join("agents.json"), log: dir.join("log.jsonl") };
        std::fs::write(&files.config, json!({"agents": [{"name": "tool", "command": ["sh"], "models": [{"name": "small"}]}]}).to_string()).unwrap();
        for key in ["ghost/small", "tool/huge"] {
            let app = Arc::new(test_app(agent_graph(key), files.clone()));
            let out = run_graph(&app, "t").await;
            assert!(out.contains("Node 'A'") && (out.contains("Unknown agent") || out.contains("no model")), "{out}");
            assert!(app.run.lock().unwrap().steps.is_empty());
            assert_eq!(begin(&app, "t").unwrap_err().0, StatusCode::BAD_REQUEST);
            assert!(!app.run.lock().unwrap().running);
        }
        assert!(!files.log.exists());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn a_node_runs_on_the_fake_agent_after_the_usage_check() {
        let dir = agent::tests::tmp("node");
        let script = agent::tests::fake(&dir, "fake.sh", agent::tests::REPLY);
        let files = agent::Files { config: dir.join("agents.json"), log: dir.join("log.jsonl") };
        let usage = |text: &str| agent::tests::fake(&dir, "usage.sh", &format!("echo '{text}'; echo more"));
        let cfg = |u: &str| json!({"agents": [{"name": "tool", "command": ["sh", script], "usage": ["sh", u], "models": [{"name": "small"}]}]}).to_string();
        // SLOW DOWN warns and runs
        std::fs::write(&files.config, cfg(&usage("SLOW DOWN: week 80%"))).unwrap();
        let app = Arc::new(test_app(agent_graph("tool/small"), files.clone()));
        assert_eq!(run_graph(&app, "t").await, "done");
        {
            let run = app.run.lock().unwrap();
            assert_eq!((run.usage[0].level, run.steps[0].agent.as_str(), run.steps[1].agent.as_str()), ("slow", "tool/small", ""));
            assert!(run.steps[0].text.starts_with("The answer."), "{}", run.steps[0].text);
        }
        assert_eq!(std::fs::read_to_string(&files.log).unwrap().lines().count(), 1);
        // STOP refuses before any call
        std::fs::write(&files.config, cfg(&usage("STOP: week 95%"))).unwrap();
        let app = Arc::new(test_app(agent_graph("tool/small"), files.clone()));
        let out = run_graph(&app, "t").await;
        assert!(out.starts_with("Not started") && out.contains("STOP"), "{out}");
        assert!(app.run.lock().unwrap().steps.is_empty());
        assert_eq!(std::fs::read_to_string(&files.log).unwrap().lines().count(), 1);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn the_keys_route_answers_the_fixture_shape() {
        let d = std::env::temp_dir().join(format!("hiai-test-keys-route-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let config = d.join("agents.json");
        std::fs::write(&config, json!({"agents": [{"name": "provider-a", "command": ["hi-ai", "ask", "--key-in", "keyring:provider-a"]}]}).to_string()).unwrap();
        let files = agent::Files { config, log: PathBuf::from("/nonexistent/log") };
        let app = Arc::new(test_app(serde_json::from_str(DEFAULT_GRAPH).unwrap(), files));
        let got = keys::get(State(app), HeaderMap::new()).await;
        assert_eq!(got.status(), StatusCode::OK);
        let body: Value = serde_json::from_slice(&axum::body::to_bytes(got.into_body(), 1 << 16).await.unwrap()).unwrap();
        let fixture: Value = serde_json::from_str(include_str!("../tests/fixtures/contracts/keys.json")).unwrap();
        let fields = |v: &Value| v.as_object().unwrap().keys().cloned().collect::<std::collections::BTreeSet<_>>();
        assert_eq!(fields(&body), fields(&fixture));
        assert_eq!(fields(&body["keys"][0]), fields(&fixture["keys"][0]), "every place has the fixture's fields");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[tokio::test]
    async fn the_offers_route_answers_the_fixture_shape() {
        let files = agent::Files { config: PathBuf::from("/nonexistent/agents.json"), log: PathBuf::from("/nonexistent/log") };
        let app = Arc::new(test_app(serde_json::from_str(DEFAULT_GRAPH).unwrap(), files));
        let got = offers::get(State(app), HeaderMap::new()).await;
        assert_eq!(got.status(), StatusCode::OK);
        let body: Value = serde_json::from_slice(&axum::body::to_bytes(got.into_body(), 1 << 22).await.unwrap()).unwrap();
        let fixture: Value = serde_json::from_str(include_str!("../tests/fixtures/contracts/setup/offers.json")).unwrap();
        let keys = |v: &Value| v.as_object().unwrap().keys().cloned().collect::<std::collections::BTreeSet<_>>();
        assert_eq!(keys(&body), keys(&fixture), "every section is present, unknown ones null");
    }

    #[tokio::test]
    async fn a_phone_needs_its_one_time_pairing_and_then_reaches_only_the_board() {
        let mut app = test_app(serde_json::from_str(DEFAULT_GRAPH).unwrap(), agent::Files { config: PathBuf::from("/nonexistent/agents.json"), log: PathBuf::from("/nonexistent/log") });
        app.board = Arc::new(board::Board::load(std::env::temp_dir().join(format!("hiai-test-board-phone-{}.json", std::process::id())), "127.0.0.1:0"));
        let app = Arc::new(app);
        // a stand-in for the real routes: /board/x answers whether the board's own origin check passes
        let check = |State(a): State<Arc<App>>, h: HeaderMap| async move { board::guard(&a, &h).is_ok().to_string() };
        let routes = Router::new()
            .route("/board.json", get(|| async { "cards" }))
            .route("/board/x", post(check))
            .route("/look", post(check))
            .route("/designs.json", get(|| async { "designs" }))
            .route("/phone.json", get(|| async { "secret" }))
            .with_state(app.clone());
        let _ = app.phone.routes.set(routes);
        phone::start(&app, "127.0.0.1").await.unwrap();
        let v: Value = serde_json::from_slice(&axum::body::to_bytes(phone::state(State(app.clone()), HeaderMap::new()).await.into_body(), 1 << 16).await.unwrap()).unwrap();
        let link = serde_json::from_slice::<Value>(&axum::body::to_bytes(phone::link(State(app.clone()), HeaderMap::new()).await.into_body(), 1 << 16).await.unwrap()).unwrap()["link"]
            .as_str()
            .unwrap()
            .to_string();
        let base = format!("http://{}", v["addr"].as_str().unwrap());
        let c = reqwest::Client::new();
        let get = |p: &str, cookie: &str| c.get(format!("{base}{p}")).header("cookie", cookie).send();
        assert_eq!(get("/board.json", "").await.unwrap().status(), 403);
        assert_eq!(get("/pair/0123", "").await.unwrap().status(), 403);
        let r = c.get(&link).send().await.unwrap();
        assert_eq!(r.status(), 200);
        let cookie = r.headers()["set-cookie"].to_str().unwrap().split(';').next().unwrap().to_string();
        assert_eq!(c.get(&link).send().await.unwrap().status(), 403, "the link works once");
        assert_eq!(get("/board.json", &cookie).await.unwrap().text().await.unwrap(), "cards");
        assert_eq!(get("/phone.json", &cookie).await.unwrap().status(), 404, "the phone cannot pair others");
        assert_eq!(get("/designs.json", &cookie).await.unwrap().text().await.unwrap(), "designs", "a paired phone reads the design list");
        assert_eq!(get("/designs.json", "").await.unwrap().status(), 403, "an unpaired device does not");
        assert_eq!(get("/board.json", "hiai_phone=00000000000000000000000000000000").await.unwrap().status(), 403);
        let send = |o: &str| c.post(format!("{base}/board/x")).header("cookie", &cookie).header("origin", o).send();
        assert_eq!(send("http://evil.example").await.unwrap().status(), 403);
        assert_eq!(send(&base).await.unwrap().status(), 403, "the phone only watches until the computer allows typing");
        let pick = c.post(format!("{base}/look")).header("cookie", &cookie).header("origin", &base);
        assert_eq!(pick.try_clone().unwrap().send().await.unwrap().status(), 403, "a watching phone cannot pick a design");
        let mut h = HeaderMap::new();
        h.insert(header::ORIGIN, "http://127.0.0.1:0".parse().unwrap());
        assert_eq!(phone::control(State(app.clone()), h, Json(serde_json::from_value(json!({"on": true})).unwrap())).await.status(), 200);
        assert_eq!(send(&base).await.unwrap().text().await.unwrap(), "true");
        assert_eq!(pick.send().await.unwrap().text().await.unwrap(), "true", "a phone that may type can pick a design");
        // a page on another name that points at this address is refused
        assert_eq!(c.get(format!("{base}/board.json")).header("cookie", &cookie).header("host", "evil.example").send().await.unwrap().status(), 403);
        phone::stop(&app);
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert!(get("/board.json", &cookie).await.map_or(true, |r| r.status() == 503), "off: nothing answers");
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_read_only_phone_sees_read_only_state_and_its_terminal_input_is_refused() {
        fn read_error(ws: &mut tungstenite::WebSocket<std::net::TcpStream>) -> Value {
            let deadline = Instant::now() + Duration::from_secs(3);
            for _ in 0..64 {
                assert!(Instant::now() < deadline, "timed out waiting for error frame");
                match ws.read().unwrap() {
                    tungstenite::Message::Text(t) => return serde_json::from_str::<Value>(t.as_str()).unwrap(),
                    tungstenite::Message::Binary(_) | tungstenite::Message::Ping(_) | tungstenite::Message::Pong(_) => continue,
                    other => panic!("expected error text frame, got {other:?}"),
                }
            }
            panic!("too many non-text frames before error");
        }

        let mut app = test_app(serde_json::from_str(DEFAULT_GRAPH).unwrap(), agent::Files { config: PathBuf::from("/nonexistent/agents.json"), log: PathBuf::from("/nonexistent/log") });
        let board_path = std::env::temp_dir().join(format!("hiai-test-board-ro-{}.json", std::process::id()));
        app.board = Arc::new(board::Board::load(board_path.clone(), "127.0.0.1:0"));
        let card = app.board.add("check", "shell", None, false);
        let cmd = ["sh", "-c", "while IFS= read -r line; do echo GOT:$line; done"].map(String::from).to_vec();
        let term = crate::term::Term::spawn(&cmd, None, crate::term::RING_CAP, |_| {}).unwrap();
        app.board.put_term(&card.id, term.clone());
        let app = Arc::new(app);
        let _ = app.phone.routes.set(routes(app.clone()));
        phone::start(&app, "127.0.0.1").await.unwrap();

        let run = tokio::time::timeout(Duration::from_secs(15), {
            let app = app.clone();
            let card_id = card.id.clone();
            let term = term.clone();
            tokio::spawn(async move {
                let st: Value = serde_json::from_slice(&axum::body::to_bytes(phone::state(State(app.clone()), HeaderMap::new()).await.into_body(), 1 << 16).await.unwrap()).unwrap();
                let addr = st["addr"].as_str().unwrap().to_string();
                let base = format!("http://{addr}");
                let link = serde_json::from_slice::<Value>(&axum::body::to_bytes(phone::link(State(app.clone()), HeaderMap::new()).await.into_body(), 1 << 16).await.unwrap()).unwrap()["link"]
                    .as_str()
                    .unwrap()
                    .to_string();
                let c = reqwest::Client::builder().timeout(Duration::from_secs(5)).build().unwrap();
                let pair_resp = c.get(&link).send().await.unwrap();
                assert_eq!(pair_resp.status(), 200);
                let cookie = pair_resp.headers()["set-cookie"].to_str().unwrap().split(';').next().unwrap().to_string();

                let board_v: Value = c.get(format!("{base}/board.json")).header("cookie", &cookie).send().await.unwrap().json().await.unwrap();
                assert_eq!(board_v["read_only"], json!(true));
                let post_ro = c.post(format!("{base}/board/{card_id}/send")).header("cookie", &cookie).header("origin", &base).json(&json!({"text": "nope"})).send().await.unwrap();
                assert_eq!(post_ro.status(), 403);

                let cid = card_id.clone();
                let cookie2 = cookie.clone();
                let base2 = base.clone();
                let mut ws = tokio::task::spawn_blocking(move || {
                    let stream = std::net::TcpStream::connect_timeout(&addr.parse().unwrap(), Duration::from_secs(3)).unwrap();
                    stream.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
                    stream.set_write_timeout(Some(Duration::from_secs(3))).unwrap();
                    let req = tungstenite::ClientRequestBuilder::new(format!("ws://{addr}/term/{cid}/ws").parse().unwrap()).with_header("Cookie", cookie2).with_header("Origin", base2);
                    let (mut ws, _) = tungstenite::client(req, stream).unwrap();
                    assert!(matches!(ws.read().unwrap(), tungstenite::Message::Binary(_)));
                    ws.send(tungstenite::Message::text(json!({"input": "blocked\r"}).to_string())).unwrap();
                    let err_msg = read_error(&mut ws);
                    assert!(err_msg["error"].as_str().is_some_and(|e| e.contains("only reads")), "{err_msg}");
                    ws
                })
                .await
                .unwrap();

                let mut h = HeaderMap::new();
                h.insert(header::ORIGIN, "http://127.0.0.1:0".parse().unwrap());
                assert_eq!(phone::control(State(app.clone()), h.clone(), Json(serde_json::from_value(json!({"on": true})).unwrap())).await.status(), 200);
                let board_on: Value = c.get(format!("{base}/board.json")).header("cookie", &cookie).send().await.unwrap().json().await.unwrap();
                assert_eq!(board_on["read_only"], json!(false));

                ws = tokio::task::spawn_blocking(move || {
                    ws.send(tungstenite::Message::text(json!({"input": "allowed\r"}).to_string())).unwrap();
                    let mut got = String::new();
                    let deadline = Instant::now() + Duration::from_secs(3);
                    for _ in 0..64 {
                        assert!(Instant::now() < deadline, "timed out waiting for terminal echo: {got:?}");
                        if let tungstenite::Message::Binary(b) = ws.read().unwrap() {
                            got.push_str(&String::from_utf8_lossy(&b));
                            if got.contains("GOT:allowed") {
                                break;
                            }
                        }
                    }
                    assert!(got.contains("GOT:allowed"), "{got:?}");
                    assert!(!got.contains("blocked"), "{got:?}");
                    ws
                })
                .await
                .unwrap();

                assert_eq!(phone::control(State(app.clone()), h, Json(serde_json::from_value(json!({"on": false})).unwrap())).await.status(), 200);
                tokio::task::spawn_blocking(move || {
                    ws.send(tungstenite::Message::text(json!({"input": "blocked2\r"}).to_string())).unwrap();
                    let v = read_error(&mut ws);
                    assert!(v["error"].as_str().is_some_and(|e| e.contains("only reads")), "{v}");
                    let _ = ws.close(None);
                })
                .await
                .unwrap();

                assert!(!String::from_utf8_lossy(&term.attach().0).contains("GOT:blocked2"));
            })
        })
        .await;

        term.stop().await;
        phone::stop(&app);
        let _ = std::fs::remove_file(&board_path);
        run.expect("test timed out").unwrap();
    }

    #[tokio::test]
    async fn a_page_knows_which_server_start_made_it() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap().to_string();
        let mut app = test_app(serde_json::from_str(DEFAULT_GRAPH).unwrap(), agent::Files { config: PathBuf::from("/nonexistent/agents.json"), log: PathBuf::from("/nonexistent/log") });
        app.board = Arc::new(board::Board::load(std::env::temp_dir().join(format!("hiai-test-board-start-{}.json", std::process::id())), &addr));
        let router = gated(routes(Arc::new(app)), &addr);
        tokio::spawn(async move { axum::serve(listener, router).await });
        let text = |p: &str| {
            let url = format!("http://{addr}{p}");
            async move { reqwest::get(url).await.unwrap().text().await.unwrap() }
        };
        let start = text("/server-start").await;
        assert_eq!(start, std::process::id().to_string());
        assert!(text("/ui.js").await.contains(&format!("const serverStart = '{start}'")), "ui.js carries the start that served it");
    }

    #[tokio::test]
    async fn the_brain_card_routes_refuse_a_foreign_page_and_a_missing_cookie_and_check_the_choice() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap().to_string();
        let mut app = test_app(serde_json::from_str(DEFAULT_GRAPH).unwrap(), agent::Files { config: PathBuf::from("/nonexistent/agents.json"), log: PathBuf::from("/nonexistent/log") });
        app.board = Arc::new(board::Board::load(std::env::temp_dir().join(format!("hiai-test-board-brain-{}.json", std::process::id())), &addr));
        let router = gated(routes(Arc::new(app)), &addr);
        tokio::spawn(async move { axum::serve(listener, router).await });
        let (base, c) = (format!("http://{addr}"), reqwest::Client::new());
        let r = c.get(format!("{base}/board")).send().await.unwrap();
        let cookie = r.headers()["set-cookie"].to_str().unwrap().split(';').next().unwrap().to_string();
        // a page of another origin cannot read the card either
        let r = c.get(format!("{base}/brain/options.json")).header("origin", "http://evil.example").send().await.unwrap();
        assert_eq!(r.status(), 403);
        let post = |path: &str, body: &str, ck: &str, origin: &str| {
            let mut rq = c.post(format!("{base}{path}")).header("content-type", "application/json").body(body.to_string());
            for (k, v) in [("cookie", ck), ("origin", origin)] {
                if !v.is_empty() {
                    rq = rq.header(k, v);
                }
            }
            rq.send()
        };
        for path in ["/brain/choose", "/brain/backfill"] {
            assert_eq!(post(path, r#"{"choice":"notes"}"#, "", &base).await.unwrap().status(), 403, "{path} without the cookie");
            assert_eq!(post(path, r#"{"choice":"notes"}"#, &cookie, "http://evil.example").await.unwrap().status(), 403, "{path} from a foreign page");
        }
        // with the page's cookie and origin, a choice that is not offered or not known is refused before anything is saved
        for body in [r#"{"choice":"other"}"#, r#"{"choice":"x"}"#, r#"{"choice":"../x"}"#] {
            assert_eq!(post("/brain/choose", body, &cookie, &base).await.unwrap().status(), 400, "{body}");
        }
    }

    #[tokio::test]
    async fn every_route_that_changes_something_needs_the_page_cookie_and_origin_and_host() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap().to_string();
        let mut app = test_app(serde_json::from_str(DEFAULT_GRAPH).unwrap(), agent::Files { config: PathBuf::from("/nonexistent/agents.json"), log: PathBuf::from("/nonexistent/log") });
        app.board = Arc::new(board::Board::load(std::env::temp_dir().join(format!("hiai-test-board-gate-{}.json", std::process::id())), &addr));
        let router = gated(routes(Arc::new(app)), &addr);
        tokio::spawn(async move { axum::serve(listener, router).await });
        let (base, c) = (format!("http://{addr}"), reqwest::Client::new());
        let r = c.get(format!("{base}/board")).send().await.unwrap();
        let cookie = r.headers()["set-cookie"].to_str().unwrap().split(';').next().unwrap().to_string();
        assert!(cookie.starts_with(&format!("{}=", session_cookie(&addr))), "the page brings the cookie: {cookie}");
        // read from the route table itself, so a new route cannot slip by
        let changes: Vec<String> = include_str!("main.rs")
            .lines()
            .map(str::trim)
            .filter(|l| l.starts_with(".route(\"") && l.contains("post("))
            .filter_map(|l| l.split('"').nth(1))
            .map(|p| p.replace("{id}", "c1").replace("{file}", "x").replace("{*path}", "x"))
            .collect();
        assert!(changes.len() > 40, "{changes:?}");
        // the hook brings its own secret in the address (board tests); the rest needs the page
        for p in changes.iter().filter(|p| !p.ends_with("/hook")) {
            for (ck, origin, host, why) in [
                ("", base.as_str(), "", "no cookie"),
                (cookie.as_str(), "http://evil.example", "", "a foreign page"),
                (cookie.as_str(), "", "", "no Origin"),
                (cookie.as_str(), base.as_str(), "evil.example", "another host name"),
            ] {
                let mut rq = c.post(format!("{base}{p}")).header("content-type", "application/json").body("{}");
                for (k, v) in [("cookie", ck), ("origin", origin), ("host", host)] {
                    if !v.is_empty() {
                        rq = rq.header(k, v);
                    }
                }
                let r = rq.send().await.unwrap();
                let (code, body) = (r.status(), r.text().await.unwrap_or_default());
                assert_eq!(code, 403, "{p} with {why}: {body}");
                assert!(body.contains("did not come from a hi.ai page") || body.contains("does not answer to this host name"), "{p} with {why} was refused by its handler, not the door: {body}");
            }
        }
        let ws = c
            .get(format!("{base}/term/c1/ws"))
            .header("origin", &base)
            .header("connection", "upgrade")
            .header("upgrade", "websocket")
            .header("sec-websocket-version", "13")
            .header("sec-websocket-key", "dGhlIHNhbXBsZSBub25jZQ==")
            .send()
            .await
            .unwrap();
        assert_eq!(ws.status(), 403, "a terminal socket without the cookie");
        let ok = c.post(format!("{base}/prompt/check")).header("cookie", &cookie).header("origin", &base).json(&json!({"text": "Summarise the file."})).send().await.unwrap();
        assert_eq!(ok.status(), 200, "the page itself passes");
    }

    #[tokio::test]
    async fn the_design_files_and_every_page_icon_are_served() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap().to_string();
        let mut app = test_app(serde_json::from_str(DEFAULT_GRAPH).unwrap(), agent::Files { config: PathBuf::from("/nonexistent/agents.json"), log: PathBuf::from("/nonexistent/log") });
        app.board = Arc::new(board::Board::load(std::env::temp_dir().join(format!("hiai-test-board-design-files-{}.json", std::process::id())), &addr));
        let router = gated(routes(Arc::new(app)), &addr);
        tokio::spawn(async move { axum::serve(listener, router).await });
        let (base, c) = (format!("http://{addr}"), reqwest::Client::new());
        let get = |p: String| {
            let c = c.clone();
            async move {
                let r = c.get(p).send().await.unwrap();
                let kind = r.headers().get("content-type").and_then(|v| v.to_str().ok()).unwrap_or_default().to_string();
                (r.status(), kind, r.text().await.unwrap_or_default())
            }
        };
        for (p, body) in [("/designs.json", look::DESIGNS_JSON), ("/lines.json", look::LINES_JSON)] {
            assert_eq!(get(format!("{base}{p}")).await, (StatusCode::OK, "application/json".to_string(), body.to_string()), "{p}");
        }
        for id in look::ids() {
            let (code, kind, body) = get(format!("{base}/icon-ai-{id}.svg")).await;
            assert_eq!((code, kind.as_str()), (StatusCode::OK, "image/svg+xml"), "{id}");
            assert!(body.contains(&look::colours_for(id).ground), "{id}");
        }
        assert_eq!(get(format!("{base}/icon-ai-nope.svg")).await.0, StatusCode::NOT_FOUND);
    }

    #[tokio::test]
    async fn a_picture_is_saved_under_a_safe_name_and_a_foreign_page_cannot_save_one() {
        let dir = agent::tests::tmp("upload");
        let app = Arc::new(test_app(serde_json::from_str(DEFAULT_GRAPH).unwrap(), agent::Files { config: dir.join("agents.json"), log: dir.join("log.jsonl") }));
        let from = |o: &str| {
            let mut h = HeaderMap::new();
            h.insert(header::ORIGIN, o.parse().unwrap());
            h
        };
        let q = |n: &str| Query(HashMap::from([("name".to_string(), n.to_string())]));
        let r = board::upload(State(app.clone()), from("http://127.0.0.1:1"), q("../../.bashrc shot 1.png"), axum::body::Bytes::from_static(b"png")).await;
        assert_eq!(r.status(), StatusCode::OK);
        let v: Value = serde_json::from_slice(&axum::body::to_bytes(r.into_body(), 1 << 16).await.unwrap()).unwrap();
        let path = PathBuf::from(v["path"].as_str().unwrap());
        assert_eq!(path.parent().unwrap(), dir.join("files"));
        assert!(path.file_name().unwrap().to_str().unwrap().ends_with("-bashrc-shot-1.png"), "{path:?}");
        assert_eq!(std::fs::read(&path).unwrap(), b"png");
        assert_eq!(board::upload(State(app.clone()), from("http://evil.example"), q("x.png"), axum::body::Bytes::from_static(b"png")).await.status(), StatusCode::FORBIDDEN);
        assert_eq!(board::upload(State(app.clone()), from("http://127.0.0.1:1"), q("x.png"), axum::body::Bytes::new()).await.status(), StatusCode::BAD_REQUEST);
    }

    #[tokio::test]
    async fn report_reads_refuse_a_foreign_page_and_a_listen_address_off_this_computer() {
        let files = agent::Files { config: PathBuf::from("/nonexistent/agents.json"), log: PathBuf::from("/nonexistent/log") };
        let local = Arc::new(test_app(serde_json::from_str(DEFAULT_GRAPH).unwrap(), files.clone()));
        let mut lan = test_app(serde_json::from_str(DEFAULT_GRAPH).unwrap(), files);
        lan.board = Arc::new(board::Board::load(std::env::temp_dir().join(format!("hiai-test-board-lan-{}.json", std::process::id())), "0.0.0.0:8650"));
        let lan = Arc::new(lan);
        let mut foreign = HeaderMap::new();
        foreign.insert(header::ORIGIN, "http://evil.example".parse().unwrap());
        let two = |a: &str, b: &str| axum::extract::Path((a.to_string(), b.to_string()));
        for (app, h) in [(local, foreign), (lan, HeaderMap::new())] {
            assert_eq!(report_file(State(app.clone()), h.clone(), two("1-0", "s01.txt")).await.status(), StatusCode::FORBIDDEN);
            assert_eq!(report_state(State(app.clone()), h.clone(), axum::extract::Path("1-0".into())).await.status(), StatusCode::FORBIDDEN);
            assert_eq!(report_list(State(app.clone()), h.clone()).await.status(), StatusCode::FORBIDDEN);
        }
    }

    #[tokio::test]
    async fn the_usage_route_is_read_only_behind_the_read_guard_and_lists_every_agent() {
        let dir = agent::tests::tmp("usage-route");
        let files = agent::Files { config: dir.join("agents.json"), log: dir.join("log.jsonl") };
        std::fs::write(&files.config, json!({"agents": [{"name": "tool", "command": ["sh"], "models": [{"name": "small"}]}]}).to_string()).unwrap();
        let app = Arc::new(test_app(serde_json::from_str(DEFAULT_GRAPH).unwrap(), files));
        let mut foreign = HeaderMap::new();
        foreign.insert(header::ORIGIN, "http://evil.example".parse().unwrap());
        assert_eq!(usage::route(State(app.clone()), foreign).await.status(), StatusCode::FORBIDDEN);
        let r = usage::route(State(app.clone()), HeaderMap::new()).await;
        assert_eq!(r.status(), StatusCode::OK);
        let body: Value = serde_json::from_slice(&axum::body::to_bytes(r.into_body(), 1 << 20).await.unwrap()).unwrap();
        assert_eq!((body["agents"][0]["agent"].as_str(), body["agents"][0]["state"].as_str(), body["agents"][0]["text"].as_str()), (Some("tool"), Some("unknown"), Some("Usage not known")));
    }

    #[test]
    fn the_pages_show_the_usage_line_from_the_read_route() {
        for page in [include_str!("../web/idea.html"), include_str!("../web/agents.html")] {
            assert!(page.contains("/usage.json"));
        }
    }

    #[test]
    fn the_research_page_shows_two_plain_ways_add_one_or_run_one_with_your_key_and_no_old_runner() {
        let html = std::fs::read_to_string(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("web/research.html")).unwrap();
        for want in [
            "Add a research you made",
            "Run a deep research with your own key",
            "/research/deep/start",
            "/research/deep.json",
            "hiaiAsk(j.ask",
            "/research/add",
            "/research/move",
            "/research/remove",
            "PDF and Word files are not read yet",
        ] {
            assert!(html.contains(want), "web/research.html must have {want}");
        }
        for bad in ["confirm(", "alert(", "prompt(", "innerHTML", "/research/start", "state.json"] {
            assert!(!html.contains(bad), "web/research.html must not use {bad}");
        }
    }

    #[tokio::test]
    async fn the_install_route_refuses_an_unknown_tool_a_foreign_origin_and_a_tool_without_a_command() {
        let app = Arc::new(test_app(serde_json::from_str(DEFAULT_GRAPH).unwrap(), agent::Files { config: PathBuf::from("/nonexistent/agents.json"), log: PathBuf::from("/nonexistent/log") }));
        let from = |o: Option<&str>| {
            let mut h = HeaderMap::new();
            if let Some(o) = o {
                h.insert(header::ORIGIN, o.parse().unwrap());
            }
            h
        };
        let code = |r: Response| r.status();
        let own = "http://127.0.0.1:1";
        let go = |id: &str, h: HeaderMap| setup::install(State(app.clone()), axum::extract::Path(id.to_string()), h);
        assert_eq!(code(go("not-a-tool", from(Some(own))).await), StatusCode::NOT_FOUND);
        // a command string in the id is just an unknown id
        assert_eq!(code(go("git; touch /tmp/x", from(Some(own))).await), StatusCode::NOT_FOUND);
        // the origin is checked before the id, so a foreign page learns nothing and starts nothing
        assert_eq!(code(go("git", from(Some("http://evil.example"))).await), StatusCode::FORBIDDEN);
        assert_eq!(code(go("git", from(None)).await), StatusCode::FORBIDDEN);
        // a known tool with no confirmed command refuses too
        assert_eq!(code(go("hex", from(Some(own))).await), StatusCode::BAD_REQUEST);
        let starter = |h: HeaderMap, yes: bool| setup::write_starter_route(State(app.clone()), h, Json(serde_json::from_value(json!({"yes": yes})).unwrap()));
        assert_eq!(code(starter(from(Some("http://evil.example")), true).await), StatusCode::FORBIDDEN);
        assert_eq!(code(starter(from(Some(own)), false).await), StatusCode::BAD_REQUEST);
        assert_eq!(code(setup::git_state(State(app.clone()), from(Some("http://evil.example"))).await), StatusCode::FORBIDDEN);
        assert_eq!(
            code(setup::set_git_host(State(app.clone()), from(Some("http://evil.example")), Json(serde_json::from_value(json!({"host": "git.example.com", "kind": "forgejo"})).unwrap())).await),
            StatusCode::FORBIDDEN
        );
        assert_eq!(
            code(setup::set_git_host(State(app.clone()), from(None), Json(serde_json::from_value(json!({"host": "git.example.com", "kind": "forgejo"})).unwrap())).await),
            StatusCode::FORBIDDEN
        );
    }

    #[tokio::test]
    async fn agent_changes_show_across_all_routes_without_restarting() {
        let dir = agent::tests::tmp("route-sync");
        let files = agent::Files { config: dir.join("agents.json"), log: dir.join("log.jsonl") };
        std::fs::write(
            &files.config,
            json!({"agents": [{"name": "coder", "command": ["claude", "-p"], "model_flag": "--model", "interactive": ["claude"], "models": [{"name": "default"}]}]}).to_string(),
        )
        .unwrap();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let mut app = test_app(serde_json::from_str(DEFAULT_GRAPH).unwrap(), files);
        app.brain = Brain::Writer;
        app.board = Arc::new(board::Board::load(dir.join("board.json"), &addr.to_string()));
        let app = Arc::new(app);
        let base = format!("http://{addr}");
        let router = gated(routes(app), &addr.to_string());
        tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        let c = reqwest::Client::new();
        let page_res = c.get(format!("{base}/agents")).send().await.unwrap();
        let cookie = page_res.headers().get(header::SET_COOKIE).unwrap().to_str().unwrap().split(';').next().unwrap().to_string();
        assert_eq!(c.post(format!("{base}/agents/change")).json(&json!({"op": "add_custom", "name": "x", "command": "echo"})).send().await.unwrap().status(), 403);
        let ch = c
            .post(format!("{base}/agents/change"))
            .header("cookie", &cookie)
            .header("origin", &base)
            .json(&json!({"op": "set_model", "agent": "coder", "model": "", "name": "fast", "id": "m-1"}))
            .send()
            .await
            .unwrap();
        assert_eq!(ch.status(), 200);
        let a: Value = c.get(format!("{base}/agents.json")).send().await.unwrap().json().await.unwrap();
        assert!(a["entries"][0]["models"].as_array().unwrap().iter().any(|m| m["runs"] == "m-1"));
        let b: Value = c.get(format!("{base}/board.json")).send().await.unwrap().json().await.unwrap();
        assert!(b["agents"].as_array().unwrap().iter().any(|x| x["key"] == "coder/fast"));
        let s: Value = c.get(format!("{base}/setup/connections.json")).send().await.unwrap().json().await.unwrap();
        assert!(s["choices"].as_array().unwrap().iter().any(|x| x == "coder/fast"));
        let g0: Value = c.get(format!("{base}/graph")).send().await.unwrap().json().await.unwrap();
        if std::env::var("HI_AI_AGENT").ok().filter(|v| !v.trim().is_empty()).is_none() {
            assert_eq!(g0["brain"], "dry run");
        }
        let sc = c.post(format!("{base}/setup/connection")).header("cookie", &cookie).header("origin", &base).json(&json!({"key": "idea", "value": "coder/fast"})).send().await.unwrap();
        assert_eq!(sc.status(), 200);
        let g1: Value = c.get(format!("{base}/graph")).send().await.unwrap().json().await.unwrap();
        assert_eq!(g1["brain"], "live model");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn is_server_start_matches_subcommand_dispatch() {
        let s = |a: &[&str]| a.iter().map(|x| (*x).to_string()).collect::<Vec<_>>();
        for cmd in super::SUBCOMMANDS {
            assert!(!super::is_server_start_with(&s(&[cmd]), false), "{cmd} must skip server prelude");
            assert!(!super::is_server_start_with(&s(&[cmd]), true), "{cmd} must skip server prelude");
        }
        assert!(!super::is_server_start_with(&s(&[]), true), "plain launch with screen opens window");
        assert!(super::is_server_start_with(&s(&[]), false), "plain launch without screen serves");
        assert!(super::is_server_start_with(&s(&["serve"]), true));
        assert!(super::is_server_start_with(&s(&["serve", "--dry"]), true));
        assert!(super::is_server_start_with(&s(&["--dry"]), true));
        assert!(super::is_server_start_with(&s(&["graph.json"]), true));
        assert_eq!(super::unknown_option(&s(&["--dry", "--tray", "g.json"])), None);
        assert_eq!(super::unknown_option(&s(&["--dry", "-x"])), Some("-x"));

        let src = include_str!("main.rs");
        let dispatch = src.split("async fn run(").nth(1).and_then(|s| s.split("_ => unreachable!").next()).expect("subcommand dispatch in run()");
        let mut arms = Vec::new();
        for line in dispatch.lines() {
            let trimmed = line.trim();
            if trimmed.starts_with('"') && trimmed.contains("=>") {
                let lhs = trimmed.split("=>").next().unwrap();
                for part in lhs.split('|') {
                    arms.push(part.trim().trim_matches('"'));
                }
            }
        }
        assert_eq!(arms.as_slice(), super::SUBCOMMANDS, "SUBCOMMANDS and run() dispatch must stay identical");
    }

    fn non_test_part(text: &str) -> &str {
        let mut offset = 0usize;
        let mut lines = text.split_inclusive('\n').peekable();
        let mut cut = text.len();
        while let Some(line) = lines.next() {
            if line.trim() == "#[cfg(test)]"
                && lines.peek().is_some_and(|next| {
                    let n = next.trim_start();
                    n.starts_with("mod ") || n.starts_with("pub mod ") || n.starts_with("pub(crate) mod ")
                })
            {
                cut = offset;
                break;
            }
            offset += line.len();
        }
        let head = &text[..cut];
        match head.find("\n#[cfg(all(test,") {
            Some(i) => &head[..i],
            None => head,
        }
    }

    #[test]
    fn non_test_part_cuts_at_test_module_not_test_helper_attribute() {
        let sample = "\
fn prod() {}
#[cfg(test)]
fn helper() {}
fn after_helper() {
    let keep = 1;
}
#[cfg(test)]
mod tests {
    fn test_only() {
        std::env::set_var(\"X\", \"1\");
    }
}
";
        let got = non_test_part(sample);
        assert!(got.contains("fn helper()"), "must keep #[cfg(test)] helper: {got}");
        assert!(got.contains("fn after_helper()"), "must keep code after helper: {got}");
        assert!(!got.contains("mod tests") && !got.contains("set_var"), "must cut test module: {got}");

        for vis in ["mod tests", "pub mod tests", "pub(crate) mod tests"] {
            let s = format!("fn a() {{}}\n#[cfg(test)]\n{vis} {{}}\n");
            assert_eq!(non_test_part(&s), "fn a() {}\n", "must cut at {vis}");
        }
        assert_eq!(non_test_part("fn a() {}\n#[cfg(all(test, unix))]\nmod tests {}\n"), "fn a() {}");
    }

    #[test]
    fn no_env_writes_exist_outside_desktop_prelude() {
        let src_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let allowed_desktop_fns = ["add_local_bin", "no_proxy_local", "login_env"];
        let env_writes = ["set_var(", "set_var (", "remove_var(", "remove_var ("];
        let mut checked = 0usize;
        for entry in std::fs::read_dir(&src_dir).unwrap() {
            let path = entry.unwrap().path();
            if path.extension().and_then(|e| e.to_str()) != Some("rs") {
                continue;
            }
            checked += 1;
            let name = path.file_name().unwrap().to_string_lossy().into_owned();
            let text = std::fs::read_to_string(&path).unwrap();
            let non_test = non_test_part(&text);
            // test code may write the environment only inside a child run of itself (its function holds "_SUBTEST"):
            // an in-process write races with every other test that reads the environment. This file's own text names the calls.
            if name != "main.rs" {
                let tests = &text[non_test.len()..];
                for bad in env_writes {
                    for (at, _) in tests.match_indices(bad) {
                        let start = tests[..at].rfind("\n    fn ").max(tests[..at].rfind("\n    async fn ")).unwrap_or(0);
                        let end = tests[at..].find("\n    }\n").map_or(tests.len(), |e| at + e);
                        assert!(tests[start..end].contains("_SUBTEST"), "{name}: a test writes the environment in this process: {bad}");
                    }
                }
            }
            if name != "desktop.rs" {
                for bad in env_writes {
                    assert!(!non_test.contains(bad), "{name} writes env outside desktop.rs: found {bad}");
                }
                continue;
            }
            let mut cur_fn = String::new();
            for (idx, line) in non_test.lines().enumerate() {
                let t = line.trim_start();
                if line == t {
                    if let Some(rest) = t
                        .strip_prefix("pub(crate) fn ")
                        .or_else(|| t.strip_prefix("pub fn "))
                        .or_else(|| t.strip_prefix("pub async fn "))
                        .or_else(|| t.strip_prefix("pub(crate) async fn "))
                        .or_else(|| t.strip_prefix("async fn "))
                        .or_else(|| t.strip_prefix("fn "))
                    {
                        cur_fn = rest.split('(').next().unwrap_or("").trim().to_string();
                    }
                }
                for bad in env_writes {
                    assert!(
                        !line.contains(bad) || allowed_desktop_fns.contains(&cur_fn.as_str()),
                        "desktop.rs line {} in `{cur_fn}` writes env via {bad} outside prelude functions {allowed_desktop_fns:?}",
                        idx + 1
                    );
                }
            }
        }
        assert!(checked >= 30, "expected to scan all src/*.rs files, only saw {checked}");
    }

    #[test]
    fn the_requests_page_exports_and_clears_without_native_dialogs() {
        for need in ["/requests/clear", "hiaiAsk(", "Export", "hi-ai-requests.json"] {
            assert!(REQUESTS_PAGE.contains(need), "web/requests.html must contain {need}");
        }
        for bad in ["confirm(", "alert(", "prompt("] {
            assert!(!REQUESTS_PAGE.contains(bad), "web/requests.html must not use {bad}");
        }
    }

    #[tokio::test]
    async fn requests_clear_checks_origin_and_clears_records() {
        let dir = agent::tests::tmp("requests-clear");
        let files = agent::Files { config: dir.join("agents.json"), log: dir.join("log.jsonl") };
        let rec = record::file_of(&files.log);
        record::sent(&rec, "idea", "claude/sonnet", None, "one");
        record::sent(&rec, "send c1", "claude/sonnet", None, "two");
        let app = Arc::new(test_app(serde_json::from_str(DEFAULT_GRAPH).unwrap(), files));

        let mut foreign = HeaderMap::new();
        foreign.insert(header::ORIGIN, "http://evil.example".parse().unwrap());
        assert_eq!(requests_clear(State(app.clone()), foreign).await.status(), StatusCode::FORBIDDEN);
        assert_eq!(requests_clear(State(app.clone()), HeaderMap::new()).await.status(), StatusCode::FORBIDDEN);
        assert_eq!(record::list(&rec).len(), 2);

        let mut own = HeaderMap::new();
        own.insert(header::ORIGIN, "http://127.0.0.1:1".parse().unwrap());
        let res = requests_clear(State(app), own).await;
        assert_eq!(res.status(), StatusCode::OK);
        let body: Value = serde_json::from_slice(&axum::body::to_bytes(res.into_body(), 1 << 16).await.unwrap()).unwrap();
        assert_eq!(body["cleared"], 2);
        assert!(record::list(&rec).is_empty());
        let _ = std::fs::remove_dir_all(dir);
    }
}
