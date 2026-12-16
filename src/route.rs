//! Which model does which job (glass box S127, 21 Nov 2026). data/routing.json lists per job the models to try, best
//! first, each with an effort; agents.json "routes" replaces a job's list with the person's own "agent/model@effort".
//! A pick is the first candidate that an agent in agents.json carries, whose program is installed and not signed out, whose local
//! server answers and whose usage has not said stop; the answer names why it was chosen and why each other was not.

use crate::agent::{AgentCfg, Config};
use axum::{
    extract::{Query, State},
    http::StatusCode,
    response::{IntoResponse, Response},
    Json,
};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::{collections::HashMap, sync::Arc};

/// a candidate that stands for any model on a server on this computer
const LOCAL: &str = "local";

#[derive(Deserialize, Clone, Debug)]
pub struct Job {
    pub job: String,
    pub name: String,
    pub why: String,
    #[serde(default)]
    pub local_only: bool,
    #[serde(rename = "try")]
    pub candidates: Vec<String>,
    #[serde(default)]
    pub off: Vec<String>,
}

#[derive(Deserialize)]
struct Preset {
    jobs: Vec<Job>,
}

/// the shipped job table
pub fn preset() -> Vec<Job> {
    serde_json::from_str::<Preset>(include_str!("../data/routing.json")).map(|p| p.jobs).unwrap_or_default()
}

/// "gemini-4-argon@high" is the model and its effort
pub(crate) fn split_effort(candidate: &str) -> (&str, Option<&str>) {
    match candidate.split_once('@') {
        Some((m, e)) => (m, Some(e).filter(|e| !e.is_empty())),
        None => (candidate, None),
    }
}

/// a model id to the catalog's name for it and the effort its id carries ("gemini-4-argon-high" is Gemini 4 Argon, high)
type Lookup<'a> = &'a dyn Fn(&str) -> Option<(String, Option<String>)>;

fn catalog_lookup() -> impl Fn(&str) -> Option<(String, Option<String>)> {
    let catalog = crate::names::catalog();
    move |id| crate::names::known(&catalog, id).map(|(m, effort)| (m["name"].as_str().unwrap_or_default().to_string(), effort))
}

/// the effort an agent's model gives a candidate, or None when that model is not the candidate: a catalog model
/// matches its ids and aliases, and an id that carries an effort only that effort
fn effort_if_same(known: Lookup, want: &str, effort: Option<&str>, id: &str) -> Option<Option<String>> {
    match (known(want), known(id)) {
        (Some((w, _)), Some((m, suffix))) if m == w => match (suffix, effort) {
            (Some(s), Some(e)) if s != e => None,
            (Some(s), _) => Some(Some(s)),
            (None, e) => Some(e.map(String::from)),
        },
        _ => id.eq_ignore_ascii_case(want).then(|| effort.map(String::from)),
    }
}

/// every agent/model in agents.json one candidate stands for, with the effort it would run at
fn expand<'a>(cfg: &'a Config, known: Lookup, candidate: &str) -> Vec<(&'a AgentCfg, String, Option<String>)> {
    let (want, effort) = split_effort(candidate);
    let mut out = vec![];
    if let Some((agent, model)) = want.split_once('/') {
        if let Some(a) = cfg.agent(agent).filter(|a| a.models.iter().any(|m| m.name == model)) {
            out.push((a, model.to_string(), effort.map(String::from)));
        }
        return out;
    }
    for a in &cfg.agents {
        for m in &a.models {
            let hit = if want == LOCAL { (crate::setup::place_of(a) == "local").then(|| effort.map(String::from)) } else { m.id.as_deref().and_then(|id| effort_if_same(known, want, effort, id)) };
            if let Some(e) = hit {
                out.push((a, m.name.clone(), e));
            }
        }
    }
    out
}

#[derive(Serialize, Debug)]
pub struct Pick {
    #[serde(rename = "try")]
    pub candidate: String,
    pub key: String,
    pub agent: String,
    pub model: String,
    pub effort: Option<String>,
}

#[derive(Serialize, Debug)]
pub struct Skip {
    #[serde(rename = "try")]
    pub candidate: String,
    pub key: Option<String>,
    pub reason: String,
}

#[derive(Serialize, Debug)]
pub struct Choice {
    pub job: String,
    pub name: String,
    pub why: String,
    /// "preset" or "agents.json"
    pub from: &'static str,
    pub pick: Option<Pick>,
    pub skipped: Vec<Skip>,
    /// candidates that wait until the person names them in agents.json
    pub off: Vec<String>,
}

/// the pick for one job: `blocked` holds, per agent name, why it cannot work now (not installed, server down, usage)
pub fn choose(job: &Job, cfg: &Config, known: Lookup, blocked: &HashMap<String, String>) -> Choice {
    // the idea box and the report checker have their own keys in agents.json, and their callers read those keys
    let role = |k: &String| (!k.is_empty()).then(|| vec![k.clone()]);
    let own = match job.job.as_str() {
        "idea" => role(&cfg.idea),
        "judge" => role(&cfg.judge).or_else(|| role(&cfg.idea)),
        _ => cfg.routes.get(&job.job).filter(|r| !r.is_empty()).cloned(),
    };
    let list = own.as_ref().unwrap_or(&job.candidates);
    let mut skipped = vec![];
    let mut pick = None;
    for candidate in list {
        let found = expand(cfg, known, candidate);
        if found.is_empty() {
            skipped.push(Skip { candidate: candidate.clone(), key: None, reason: "No agent in agents.json has this model.".into() });
            continue;
        }
        for (a, model, effort) in found {
            let key = format!("{}/{model}", a.name);
            let reason =
                if job.local_only && crate::setup::place_of(a) != "local" { Some("It runs in the cloud, and this job stays on this computer.".to_string()) } else { blocked.get(&a.name).cloned() };
            match reason {
                Some(reason) => skipped.push(Skip { candidate: candidate.clone(), key: Some(key), reason }),
                None if pick.is_none() => pick = Some(Pick { candidate: candidate.clone(), key, agent: a.name.clone(), model, effort }),
                None => {}
            }
        }
        if pick.is_some() {
            break;
        }
    }
    let off = job.off.iter().filter(|o| !list.contains(o)).cloned().collect();
    Choice { job: job.job.clone(), name: job.name.clone(), why: job.why.clone(), from: if own.is_some() { "agents.json" } else { "preset" }, pick, skipped, off }
}

/// why each agent in agents.json cannot work now; an agent missing here may work
async fn blocked_now(cfg: &Config) -> HashMap<String, String> {
    let path = std::env::var_os("PATH").unwrap_or_default();
    let env = crate::usage::Env::here();
    let p = path.clone();
    let signed_out = tokio::task::spawn_blocking(move || crate::setup::signed_out(&p)).await.unwrap_or_default();
    let program = |a: &AgentCfg| a.command.first().and_then(|c| std::path::Path::new(c).file_name()).and_then(|n| n.to_str()).unwrap_or_default().to_string();
    let mut out = HashMap::new();
    for a in &cfg.agents {
        let reason = if a.command.first().is_none_or(|c| !crate::verify::available(c, &path)) {
            Some("Its program is not installed.".to_string())
        } else if signed_out.contains(&program(a)) {
            Some("It is signed out. Sign in on the Setup page.".to_string())
        } else if let Some(base) = crate::setup::flag_of(&json!(a.command), "--endpoint").filter(|_| crate::setup::place_of(a) == "local") {
            crate::setup::models_at(&base, None).await.err().map(|_| format!("The server at {base} does not answer."))
        } else {
            crate::usage::may_work_at(&crate::usage::WATCH, &env, a, false, crate::usage::now()).await.err().map(|(why, _)| format!("Usage: {why}"))
        };
        if let Some(r) = reason {
            out.insert(a.name.clone(), r);
        }
    }
    out
}

/// every job with its pick, for the pages
pub async fn all(cfg: &Config) -> Vec<Choice> {
    let known = catalog_lookup();
    let blocked = blocked_now(cfg).await;
    preset().iter().map(|j| choose(j, cfg, &known, &blocked)).collect()
}

/// one job's pick now
pub async fn choice_now(cfg: &Config, job: &str) -> Option<Choice> {
    let job = preset().into_iter().find(|j| j.job == job)?;
    let blocked = blocked_now(cfg).await;
    Some(choose(&job, cfg, &catalog_lookup(), &blocked))
}

/// the pick, ready to start, at the effort the job asks for
pub fn spec_of(cfg: &Config, pick: &Pick) -> Result<crate::agent::Spec, String> {
    let mut cfg = cfg.clone();
    if let Some(m) = cfg.agents.iter_mut().filter(|a| a.name == pick.agent).flat_map(|a| a.models.iter_mut()).find(|m| m.name == pick.model) {
        if pick.effort.is_some() {
            m.effort = pick.effort.clone();
        }
    }
    cfg.resolve(&pick.key)
}

#[derive(Deserialize)]
struct One {
    job: String,
}

async fn one_route(State(app): State<Arc<crate::App>>, Query(q): Query<One>) -> Response {
    let cfg = Config::load(&app.files.config).unwrap_or_default();
    match choice_now(&cfg, &q.job).await {
        Some(c) => Json(c).into_response(),
        None => (StatusCode::NOT_FOUND, Json(json!({"error": format!("No job named '{}'.", q.job)}))).into_response(),
    }
}

async fn all_route(State(app): State<Arc<crate::App>>) -> Response {
    let cfg = Config::load(&app.files.config).unwrap_or_default();
    Json(json!({"jobs": all(&cfg).await})).into_response()
}

/// this module's routes; main.rs merges them into the listener, behind its doors
pub(crate) fn routes() -> axum::Router<Arc<crate::App>> {
    use axum::routing::get;
    axum::Router::new().route("/route.json", get(one_route)).route("/route/all.json", get(all_route))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn job(name: &str) -> Job {
        preset().into_iter().find(|j| j.job == name).unwrap()
    }

    fn agents() -> Config {
        serde_json::from_str(
            r#"{"agents": [
            {"name": "claude", "command": ["claude", "-p"], "model_flag": "--model", "models": [{"name": "small", "id": "haiku"}, {"name": "mid", "id": "sonnet"}]},
            {"name": "agy", "command": ["agy", "-p"], "model_flag": "--model", "models": [{"name": "argon-high", "id": "gemini-4-argon-high"}, {"name": "hydrogen", "id": "gemini-4-hydrogen-low"}]},
            {"name": "box", "command": ["hi-ai", "ask", "--endpoint", "http://127.0.0.1:8080/v1"], "models": [{"name": "qwen", "id": "qwen"}]}
        ]}"#,
        )
        .unwrap()
    }

    fn key(c: &Choice) -> &str {
        c.pick.as_ref().map_or("", |p| p.key.as_str())
    }

    #[test]
    fn the_preset_parses_and_every_cloud_candidate_is_a_catalog_model() {
        let jobs = preset();
        assert!(jobs.len() >= 6, "{jobs:?}");
        let known = catalog_lookup();
        for j in &jobs {
            for c in j.candidates.iter().chain(&j.off) {
                let (m, e) = split_effort(c);
                if m != LOCAL {
                    assert!(known(m).is_some(), "{} names {m}, which the catalog lacks", j.job);
                }
                assert!(e.is_none_or(|e| ["low", "medium", "high", "xhigh", "max"].contains(&e)), "{c}");
            }
        }
    }

    #[test]
    fn the_first_available_candidate_wins_with_its_effort_and_a_stopped_agent_is_skipped_with_why() {
        let (known, c) = (catalog_lookup(), agents());
        let free = choose(&job("triage"), &c, &known, &HashMap::new());
        assert_eq!((key(&free), free.pick.as_ref().and_then(|p| p.effort.as_deref())), ("claude/small", Some("low")));
        let stop = HashMap::from([("claude".to_string(), "Usage: stop".to_string())]);
        let next = choose(&job("triage"), &c, &known, &stop);
        assert_eq!(key(&next), "agy/hydrogen");
        assert_eq!(next.skipped[0].reason, "Usage: stop");
        // agy's id carries its effort, so only the candidate with that effort matches it
        let feature = choose(&job("feature"), &c, &known, &stop);
        assert_eq!((key(&feature), feature.pick.as_ref().and_then(|p| p.effort.as_deref())), ("agy/argon-high", Some("high")));
    }

    #[test]
    fn private_work_never_picks_a_cloud_model() {
        let (known, mut c) = (catalog_lookup(), agents());
        assert_eq!(key(&choose(&job("private"), &c, &known, &HashMap::new())), "box/qwen");
        c.routes.insert("private".into(), vec!["claude/mid".into()]);
        let own = choose(&job("private"), &c, &known, &HashMap::new());
        assert!(own.pick.is_none(), "{own:?}");
        assert_eq!(own.from, "agents.json");
        assert!(own.skipped[0].reason.contains("cloud"));
    }

    #[test]
    fn a_model_nobody_set_up_and_a_switched_off_one_are_named() {
        let d = choose(&job("deep"), &agents(), &catalog_lookup(), &HashMap::new());
        assert!(d.pick.is_none());
        assert_eq!(d.skipped[0].reason, "No agent in agents.json has this model.");
        assert_eq!(d.off, ["gemini-4-carbon@high"]);
    }

    #[test]
    fn the_idea_box_and_the_report_checker_come_from_their_own_keys() {
        let (known, mut c) = (catalog_lookup(), agents());
        assert!(choose(&job("idea"), &c, &known, &HashMap::new()).pick.is_none(), "not set means no pick");
        c.idea = "claude/small".into();
        assert_eq!(key(&choose(&job("judge"), &c, &known, &HashMap::new())), "claude/small", "an unset checker follows the idea box");
        c.judge = "agy/hydrogen".into();
        let judge = choose(&job("judge"), &c, &known, &HashMap::new());
        assert_eq!((key(&judge), judge.from), ("agy/hydrogen", "agents.json"));
    }

    #[test]
    fn an_agents_file_without_routes_reads_as_before() {
        let c: Config = serde_json::from_str(r#"{"idea": "claude/small", "agents": []}"#).unwrap();
        assert!(c.routes.is_empty());
        assert_eq!(c.idea, "claude/small");
    }
}
