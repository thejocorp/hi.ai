//! Express that configures (S129): what this computer already has, found in one go (agent CLIs, local model servers,
//! keys other agents keep or hi.ai's environment holds), and one yes that sets it all up: the agents with the models the job table names, the
//! servers, the keys into the keyring. The answer ends with the job table, so the person sees who does what.

use crate::{agentkeys, route, setup, App};
use axum::{
    extract::State,
    http::StatusCode,
    response::{IntoResponse, Response},
    Json,
};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::{ffi::OsStr, path::Path, sync::Arc};

/// which agent CLI runs which maker's models
// shortcut: known for Claude Code (its aliases) and agy (its `agy models` list, efforts in the id); add a row when another CLI's model list is checked
const RUNS: &[(&str, &str)] = &[("claude", "Anthropic"), ("agy", "Google")];

/// a model the job table names that this agent runs: its name in agents.json and the id the CLI takes
#[derive(Serialize, Debug, PartialEq)]
pub struct JobModel {
    pub name: String,
    pub id: String,
}

fn job_models(agent: &str) -> Vec<JobModel> {
    let Some(maker) = RUNS.iter().find(|r| r.0 == agent).map(|r| r.1) else { return vec![] };
    let catalog = crate::names::catalog();
    let mut out: Vec<JobModel> = vec![];
    for candidate in route::preset().iter().flat_map(|j| j.candidates.clone()) {
        let (model, effort) = route::split_effort(&candidate);
        let Some((m, _)) = crate::names::known(&catalog, model).filter(|(m, _)| m["maker"] == maker) else { continue };
        let first = m["ids"][0].as_str().unwrap_or(model);
        // Claude Code takes the effort as a flag, so one alias serves every effort; agy reads it from the id
        let id = match (agent, effort) {
            ("agy", Some(e)) => format!("{first}-{e}"),
            _ => first.to_string(),
        };
        if !out.iter().any(|o| o.id == id) {
            out.push(JobModel { name: setup::short_name(&id, 40), id });
        }
    }
    out
}

#[derive(Serialize, Debug)]
pub struct Agent {
    pub name: String,
    /// false: the agent is in agents.json already and only gets the models it lacks
    pub new: bool,
    pub models: Vec<JobModel>,
}

#[derive(Serialize, Debug)]
pub struct Report {
    pub agents: Vec<Agent>,
    pub servers: Vec<setup::FoundServer>,
    pub keys: Vec<agentkeys::Found>,
}

impl Report {
    fn is_empty(&self) -> bool {
        self.agents.is_empty() && self.servers.is_empty() && self.keys.is_empty()
    }
}

/// what Express would add: nothing that agents.json has already
pub async fn report(config: &Path, path: &OsStr, ports: &[u16], env_files: &[(&'static str, std::path::PathBuf)]) -> Report {
    let cfg = crate::agent::Config::load(config).ok();
    let used =
        |base: &str| cfg.as_ref().is_some_and(|c| c.agents.iter().any(|a| setup::flag_of(&json!(a.command), "--endpoint").is_some_and(|b| b.trim_end_matches('/') == base.trim_end_matches('/'))));
    let addable = setup::addable(cfg.as_ref(), path);
    let mut agents = vec![];
    for name in setup::found_clis(path) {
        let has = |id: &str| cfg.as_ref().and_then(|c| c.agent(&name)).is_some_and(|a| a.models.iter().any(|m| m.id.as_deref() == Some(id)));
        let models: Vec<JobModel> = job_models(&name).into_iter().filter(|m| !has(&m.id)).collect();
        let new = addable.contains(&name.as_str());
        if new || (!models.is_empty() && cfg.as_ref().and_then(|c| c.agent(&name)).is_some()) {
            agents.push(Agent { name, new, models });
        }
    }
    let servers = setup::probe_local_ports(ports, setup::PROBE_TIMEOUT).await.into_iter().filter(|s| !s.models.is_empty() && !used(&s.base)).collect();
    let keys = agentkeys::found_with(env_files, |k| std::env::var(k).ok()).into_iter().filter(|k| !used(&k.base)).collect();
    Report { agents, servers, keys }
}

/// adds a found CLI (when new) and the job table's models it lacks
fn add_agent(config: &Path, a: &Agent, path: &OsStr) -> Result<(), String> {
    if a.new {
        setup::add_agent(config, &a.name, path)?;
    }
    setup::edit_config(config, |o| {
        let list = o.get_mut("agents").and_then(|l| l.as_array_mut()).ok_or("\"agents\" is not a list.")?;
        let entry = list.iter_mut().find(|x| x["name"] == a.name.as_str()).ok_or("The agent is not in agents.json.")?;
        let models = entry.as_object_mut().ok_or("An agent is not an object.")?.entry("models").or_insert_with(|| json!([]));
        let models = models.as_array_mut().ok_or("\"models\" is not a list.")?;
        for m in &a.models {
            if !models.iter().any(|x| x["id"] == m.id.as_str()) {
                models.push(json!({"name": m.name, "id": m.id}));
            }
        }
        Ok(())
    })
}

/// the agents and servers of a report, written to agents.json; each step's outcome in plain words
fn apply_local(config: &Path, r: &Report, path: &OsStr) -> Vec<Step> {
    let mut steps = vec![];
    for a in &r.agents {
        steps.push(Step::of(format!("Agent {}", a.name), add_agent(config, a, path)));
    }
    for s in &r.servers {
        let name = format!("local-{}", s.port);
        // an embedding model answers no chat, so no job may pick it
        let added = s
            .models
            .iter()
            .filter(|m| !["embed", "rerank", "bge-"].iter().any(|w| m.to_lowercase().contains(w)))
            .try_for_each(|m| setup::add_model_server(config, &name, &s.base, m, m, None).map(|_| ()));
        steps.push(Step::of(format!("Model server {}", s.base), added));
    }
    steps
}

#[derive(Serialize, Debug)]
pub struct Step {
    pub what: String,
    pub ok: bool,
    pub error: Option<String>,
}

impl Step {
    fn of(what: String, r: Result<(), String>) -> Step {
        Step { what, ok: r.is_ok(), error: r.err() }
    }
}

fn here() -> std::ffi::OsString {
    std::env::var_os("PATH").unwrap_or_default()
}

/// GET /setup/discover.json: what Express would add, nothing written
async fn discover_route(State(app): State<Arc<App>>) -> Response {
    let r = report(&app.files.config, &here(), setup::LOCAL_PORTS, &agentkeys::env_files()).await;
    Json(json!({"empty": r.is_empty(), "found": r})).into_response()
}

#[derive(Deserialize)]
struct Yes {
    #[serde(default)]
    yes: bool,
    /// the page named only the agents (a local model is set up by its own row)
    #[serde(default)]
    agents_only: bool,
}

/// POST /setup/express {"yes": true}: adds what discover.json lists, the keys through Setup's own add an API
async fn express_route(State(app): State<Arc<App>>, Json(y): Json<Yes>) -> Response {
    if !y.yes {
        return (StatusCode::BAD_REQUEST, Json(json!({"error": "Express changes nothing without a yes."}))).into_response();
    }
    let path = here();
    let mut r = report(&app.files.config, &path, setup::LOCAL_PORTS, &agentkeys::env_files()).await;
    if y.agents_only {
        (r.servers, r.keys) = (vec![], vec![]);
    }
    let mut steps = apply_local(&app.files.config, &r, &path);
    for k in &r.keys {
        let answer = agentkeys::import_route(State(app.clone()), Json(agentkeys::ImportReq { agent: k.agent.to_string(), name: k.name.clone(), file_ok: false })).await;
        steps.push(Step::of(format!("{} key from {}", k.offer_name, k.agent), outcome(answer).await));
    }
    let cfg = crate::agent::Config::load(&app.files.config).unwrap_or_default();
    Json(json!({"steps": steps, "jobs": route::all(&cfg).await})).into_response()
}

#[derive(Deserialize)]
struct Failed {
    #[serde(default)]
    error: Option<String>,
    /// no keyring: Setup asks whether a file may keep the key, so nothing was stored
    #[serde(default)]
    ask: Option<String>,
}

async fn outcome(r: Response) -> Result<(), String> {
    let ok = r.status().is_success();
    let body = axum::body::to_bytes(r.into_body(), 64 * 1024).await.unwrap_or_default();
    let f = serde_json::from_slice::<Failed>(&body).unwrap_or(Failed { error: None, ask: None });
    match (ok, f.ask, f.error) {
        (true, None, _) => Ok(()),
        (_, Some(ask), _) => Err(format!("Not stored. {ask} Add it on the Setup page's Models step.")),
        (false, None, e) => Err(e.unwrap_or_else(|| "It did not finish.".into())),
    }
}

/// this module's routes; main.rs merges them into the listener, behind its doors
pub(crate) fn routes() -> axum::Router<Arc<App>> {
    use axum::routing::{get, post};
    axum::Router::new().route("/setup/discover.json", get(discover_route)).route("/setup/express", post(express_route))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_key_import_that_only_asks_is_not_a_success() {
        let answer = |code: StatusCode, body: &'static str| (code, body).into_response();
        assert_eq!(outcome(answer(StatusCode::OK, r#"{"saved": true}"#)).await, Ok(()));
        let asked = outcome(answer(StatusCode::OK, r#"{"ask": "No keyring.", "no_keyring": true}"#)).await;
        assert!(asked.is_err_and(|e| e.starts_with("Not stored. No keyring.")));
        assert_eq!(outcome(answer(StatusCode::NOT_FOUND, r#"{"error": "gone"}"#)).await, Err("gone".into()));
    }

    #[test]
    fn the_job_table_gives_claude_its_aliases_and_agy_an_id_per_effort() {
        let ids = |a| job_models(a).into_iter().map(|m| m.id).collect::<Vec<_>>();
        let claude = ids("claude");
        assert!(["haiku", "sonnet", "opus", "fable"].iter().all(|m| claude.contains(&m.to_string())), "{claude:?}");
        let agy = ids("agy");
        assert!(agy.contains(&"gemini-4-hydrogen-low".to_string()) && agy.contains(&"gemini-4-argon-high".to_string()), "{agy:?}");
        assert!(!agy.iter().any(|i| i.starts_with("gemini-4-carbon")), "Carbon waits until the person names it");
        assert!(job_models("codex").is_empty());
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_fresh_home_ends_with_agents_a_server_and_a_filled_job_table() {
        use std::io::{Read, Write};
        let d = std::env::temp_dir().join(format!("hi-ai-express-{}", std::process::id()));
        let (bin, config, env) = (d.join("bin"), d.join("config/agents.json"), d.join(".env"));
        std::fs::create_dir_all(&bin).unwrap();
        crate::write_script(&bin.join("claude"), &crate::verify::versioned("claude", "#!/bin/sh\nexit 0\n"));
        std::fs::write(&env, "MINIMAX_API_KEY=sk-test\n").unwrap();
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        std::thread::spawn(move || {
            for mut c in l.incoming().flatten() {
                let mut buf = [0u8; 2048];
                let _ = c.read(&mut buf);
                let body = r#"{"data":[{"id":"qwen-small"}]}"#;
                let _ = write!(c, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
            }
        });
        let path = std::ffi::OsString::from(bin.as_os_str());
        let files = [("hermes", env.clone())];
        let r = report(&config, &path, &[port], &files).await;
        assert_eq!(r.agents.iter().map(|a| (a.name.as_str(), a.new)).collect::<Vec<_>>(), [("claude", true)]);
        assert_eq!(r.servers.iter().map(|s| s.models.clone()).collect::<Vec<_>>(), [vec!["qwen-small".to_string()]]);
        assert_eq!(r.keys.iter().map(|k| k.name.as_str()).collect::<Vec<_>>(), ["MINIMAX_API_KEY"]);
        assert!(!serde_json::to_string(&r).unwrap().contains("sk-test"), "a key value never reaches the report");

        let steps = apply_local(&config, &r, &path);
        assert!(steps.iter().all(|s| s.ok), "{steps:?}");
        let cfg = crate::agent::Config::load(&config).unwrap();
        let known = |id: &str| crate::names::known(&crate::names::catalog(), id).map(|(m, e)| (m["name"].as_str().unwrap_or_default().to_string(), e));
        let none = std::collections::HashMap::new();
        let pick = |job: &str| route::preset().into_iter().find(|j| j.job == job).map(|j| route::choose(&j, &cfg, &known, &none)).and_then(|c| c.pick).map(|p| (p.key, p.effort));
        assert_eq!(pick("triage"), Some(("claude/haiku".into(), Some("low".into()))));
        assert_eq!(pick("deep"), Some(("claude/opus".into(), Some("high".into()))));
        assert_eq!(pick("private").map(|p| p.0), Some("local-".to_string() + &port.to_string() + "/qwen-small"));

        let again = report(&config, &path, &[port], &files).await;
        assert!(again.agents.is_empty() && again.servers.is_empty(), "a second run finds nothing new: {again:?}");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn the_helpers_off_stays_off_when_express_adds_an_agent() {
        let d = std::env::temp_dir().join(format!("hi-ai-express-off-{}", std::process::id()));
        let config = d.join("agents.json");
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(&config, r#"{"idea": "", "agents": []}"#).unwrap();
        setup::add_model_server(&config, "local-1", "http://127.0.0.1:1/v1", "m", "m", None).unwrap();
        assert_eq!(crate::agent::Config::load(&config).unwrap().idea, "");
        let _ = std::fs::remove_dir_all(&d);
    }
}
