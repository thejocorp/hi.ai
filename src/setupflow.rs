//! The Setup flow's facts (v0.1.3): what each engine reports right now, read without waiting. steps::flow turns them
//! into the nine steps. Nothing here starts a slow scan, measures the hardware or waits for a program's check: a fact
//! whose check has not run yet is not ready. The routes that serve the flow are added on top of these functions.

use crate::{
    agent::{self, Config},
    brainchoice, hardware, phone, platform, setup,
    steps::{self, Chosen, Facts, Step, Stored},
    verify, App,
};
use axum::{
    extract::State,
    http::StatusCode,
    response::{IntoResponse, Response},
    Json,
};
use serde::Deserialize;
use serde_json::{json, Value};
use std::{ffi::OsStr, path::PathBuf, sync::Arc};

/// the file the flow keeps, next to agents.json (config_dir() in a normal start)
fn steps_file(app: &App) -> PathBuf {
    app.files.config.with_file_name("setup-steps.json")
}

fn fail(code: StatusCode, msg: &str) -> Response {
    (code, Json(json!({"error": msg}))).into_response()
}

/// the flow as it is now; the facts are read on a blocking thread and nothing in them waits
async fn answer(app: Arc<App>) -> Response {
    let pick = brainchoice::pick();
    // meaning is ready only while OpenViking answers its health check (3 s at most)
    let viking_up = match (pick.as_deref(), crate::viking::configured()) {
        (Some("meaning"), Some(v)) => v.healthy().await,
        _ => false,
    };
    match tokio::task::spawn_blocking(move || {
        let stored = Stored::load(&steps_file(&app));
        steps::flow(&facts(&app, brain_fact(pick.as_deref(), viking_up)), &stored)
    })
    .await
    {
        Ok(f) => Json(f).into_response(),
        Err(_) => fail(StatusCode::INTERNAL_SERVER_ERROR, "The setup check stopped before it finished."),
    }
}

/// GET /setup/flow.json
pub async fn get(State(app): State<Arc<App>>) -> Response {
    answer(app).await
}

#[derive(Deserialize)]
pub struct SkipReq {
    step: String,
    skip: bool,
}

/// POST /setup/skip {"step", "skip"}: the step is skipped, or open again; the new flow comes back
pub async fn skip(State(app): State<Arc<App>>, Json(req): Json<SkipReq>) -> Response {
    let Ok(step) = serde_json::from_value::<Step>(Value::String(req.step)) else {
        return fail(StatusCode::BAD_REQUEST, "This build has no setup step with that name.");
    };
    let file = steps_file(&app);
    let saved = tokio::task::spawn_blocking(move || {
        let mut stored = Stored::load(&file);
        stored.set(step, req.skip).map_err(|e| (StatusCode::BAD_REQUEST, e))?;
        stored.save(&file).map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e))
    })
    .await;
    match saved {
        Ok(Ok(())) => answer(app).await,
        Ok(Err((code, msg))) => fail(code, &msg),
        Err(_) => fail(StatusCode::INTERNAL_SERVER_ERROR, "Saving the skipped steps stopped before it finished."),
    }
}

/// every fact, read from the engines as they are now (blocking: the caller runs it on a blocking thread)
fn facts(app: &App, brain: Chosen) -> Facts {
    let path = std::env::var_os("PATH").unwrap_or_default();
    let config = Config::load(&app.files.config).unwrap_or_default();
    let model_ready = model_ready(&config);
    Facts {
        computer_read: computer_read(),
        model_ready,
        brain,
        harness_ready: harness_ready(&config, &path),
        helper: helper_fact(model_ready, helper_chosen_off(&app.files.config)),
        voice: crate::voice::flow_choice(&path),
        git_installed: setup::on_path("git", &path).is_some(),
        git_identity: git_identity(),
        mesh: phone::mesh_ip().is_ok(),
        phones: phone::phones(app),
        update: crate::updates::last().fact(),
    }
}

/// the platform report has a system name and the hardware profile is already cached for this computer
fn computer_read() -> bool {
    !platform::answer().pretty_name.is_empty() && hardware::cached_profile().is_some()
}

/// the idea job's agent resolves in agents.json (or HI_AI_AGENT)
fn model_ready(config: &Config) -> bool {
    agent::idea_spec(config).is_ok_and(|s| s.is_some())
}

/// notes are ready at once; meaning while OpenViking answers
fn brain_fact(pick: Option<&str>, viking_up: bool) -> Chosen {
    match pick {
        None => Chosen::Nothing,
        Some("notes") => Chosen::Ready,
        Some(_) if viking_up => Chosen::Ready,
        Some(_) => Chosen::NotReady,
    }
}

/// the helper is chosen when the idea job has a model, or when the person pressed Off
fn helper_fact(model_ready: bool, chosen_off: bool) -> Chosen {
    if model_ready || chosen_off {
        Chosen::Ready
    } else {
        Chosen::Nothing
    }
}

#[derive(Deserialize)]
struct IdeaKey {
    idea: Option<String>,
}

/// Off writes "idea": "" into agents.json; a file that never had a helper has no "idea" key
fn helper_chosen_off(config: &std::path::Path) -> bool {
    std::fs::read_to_string(config).ok().and_then(|t| serde_json::from_str::<IdeaKey>(&t).ok()).and_then(|k| k.idea).is_some_and(|i| i.trim().is_empty())
}

/// an agent in agents.json whose program the verify module already checked as installed (never starts one)
fn harness_ready(config: &Config, path: &OsStr) -> bool {
    config.agents.iter().filter_map(|a| a.command.first()).any(|bin| verify::checked_installed(bin, path))
}

/// user.name and user.email are both set for this user
fn git_identity() -> bool {
    ["user.name", "user.email"].iter().all(|key| git_config_set(key))
}

fn git_config_set(key: &str) -> bool {
    let out = crate::notemeta::run_limited(std::process::Command::new("git").args(["config", "--global", key]), 3);
    has_value(out)
}

/// a `git config` answer that ran and printed a value
fn has_value(out: Option<(bool, String, String)>) -> bool {
    out.is_some_and(|(ok, text, _)| ok && !text.trim().is_empty())
}

/// this module's routes; main.rs merges them into the listener, behind its doors
pub(crate) fn routes() -> axum::Router<std::sync::Arc<crate::App>> {
    use axum::routing::{get, post};
    axum::Router::new().route("/setup/flow.json", get(self::get)).route("/setup/skip", post(skip))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixture::round_trip;
    use std::path::Path;

    fn app_in(dir: &Path) -> App {
        let files = agent::Files { config: dir.join("agents.json"), log: dir.join("log.jsonl") };
        crate::tests::test_app(serde_json::from_str(crate::DEFAULT_GRAPH).unwrap(), files)
    }

    async fn body_of(r: Response) -> Value {
        serde_json::from_slice(&axum::body::to_bytes(r.into_body(), 1 << 16).await.unwrap()).unwrap()
    }

    #[tokio::test]
    async fn the_flow_route_answers_the_fixture_shape_with_nine_steps_in_order() {
        let d = crate::agent::tests::tmp("flow-route");
        let app = Arc::new(app_in(&d));
        let got = get(State(app)).await;
        assert_eq!(got.status(), StatusCode::OK);
        let body = body_of(got).await;
        let fixture: Value = serde_json::to_value(round_trip::<steps::Flow>("contracts/setup/flow.json")).unwrap();
        let keys = |v: &Value| v.as_object().unwrap().keys().cloned().collect::<std::collections::BTreeSet<_>>();
        assert_eq!(keys(&body), keys(&fixture), "the same top-level fields");
        let tokens: Vec<&str> = body["steps"].as_array().unwrap().iter().map(|s| s["step"].as_str().unwrap()).collect();
        assert_eq!(tokens, ["computer", "models", "brain", "harness", "helper", "voice", "git", "phone", "updates"]);
        assert_eq!(keys(&body["steps"][0]), keys(&fixture["steps"][0]), "every step has the fixture's fields");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[tokio::test]
    async fn a_skip_is_kept_and_undone_and_the_new_flow_comes_back() {
        let d = crate::agent::tests::tmp("flow-skip");
        let app = Arc::new(app_in(&d));
        let req = |step: &str, skip: bool| SkipReq { step: step.into(), skip };
        let state_of = |body: &Value, step: &str| body["steps"].as_array().unwrap().iter().find(|s| s["step"] == step).unwrap()["state"].clone();
        let r = skip(State(app.clone()), Json(req("phone", true))).await;
        assert_eq!(r.status(), StatusCode::OK);
        assert_eq!(state_of(&body_of(r).await, "phone"), "skipped", "phone is never done here: no phone is paired");
        assert!(d.join("setup-steps.json").exists(), "the choice is saved next to agents.json");
        assert_eq!(Stored::load(&d.join("setup-steps.json")).skipped, ["phone"]);
        let r = skip(State(app.clone()), Json(req("phone", false))).await;
        assert_ne!(state_of(&body_of(r).await, "phone"), "skipped", "un-skipping opens the step again");
        let r = skip(State(app.clone()), Json(req("computer", true))).await;
        assert_eq!(r.status(), StatusCode::BAD_REQUEST, "This computer is never asked");
        let r = skip(State(app.clone()), Json(req("a-newer-step", true))).await;
        assert_eq!(r.status(), StatusCode::BAD_REQUEST, "an unknown step is refused");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn brain_reads_the_pick_and_notes_is_ready_at_once() {
        assert_eq!(brain_fact(None, true), Chosen::Nothing);
        assert_eq!(brain_fact(Some("notes"), false), Chosen::Ready);
        assert_eq!(brain_fact(Some("meaning"), false), Chosen::NotReady);
        assert_eq!(brain_fact(Some("meaning"), true), Chosen::Ready, "meaning is ready while OpenViking answers");
    }

    #[test]
    fn the_helper_is_on_with_a_model() {
        assert_eq!(helper_fact(true, false), Chosen::Ready);
        assert_eq!(helper_fact(false, false), Chosen::Nothing);
        assert_eq!(helper_fact(false, true), Chosen::Ready, "Off is a choice");
        let d = std::env::temp_dir().join(format!("hi-ai-helper-off-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let f = d.join("agents.json");
        assert!(!helper_chosen_off(&f), "no file");
        std::fs::write(&f, r#"{"agents": []}"#).unwrap();
        assert!(!helper_chosen_off(&f), "never chosen");
        std::fs::write(&f, r#"{"idea": "", "agents": []}"#).unwrap();
        assert!(helper_chosen_off(&f), "Off");
        std::fs::write(&f, r#"{"idea": "a/b", "agents": []}"#).unwrap();
        assert!(!helper_chosen_off(&f), "a model");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn git_reports_an_identity_only_when_it_printed_one() {
        assert!(has_value(Some((true, "Ana\n".into(), String::new()))));
        assert!(!has_value(Some((true, "  \n".into(), String::new()))), "an empty value is not set");
        assert!(!has_value(Some((false, String::new(), String::new()))));
        assert!(!has_value(None), "git did not run");
    }

    #[test]
    fn a_missing_agent_is_not_ready_and_a_checked_one_is() {
        let config: Config = serde_json::from_value(serde_json::json!({"agents": [{"name": "a", "command": ["hi-ai-no-such-program"]}]})).unwrap();
        assert!(!harness_ready(&config, OsStr::new("/nonexistent")));
        assert!(!model_ready(&Config::default()), "no idea model is not ready");
    }

    #[cfg(unix)]
    #[test]
    fn a_harness_counts_once_its_check_ran() {
        let d = crate::agent::tests::tmp("flow-harness");
        crate::write_script(&d.join("git"), &crate::verify::versioned("git", "#!/bin/sh\n"));
        let path = std::env::join_paths([d.as_path(), Path::new("/usr/bin"), Path::new("/bin")]).unwrap();
        let config: Config = serde_json::from_value(serde_json::json!({"agents": [{"name": "git", "command": ["git"]}]})).unwrap();
        assert!(!harness_ready(&config, &path), "no check has run yet");
        verify::check(&verify::offers(), &["git".to_string()], &path, false);
        assert!(harness_ready(&config, &path), "the check ran and the program answers");
        let _ = std::fs::remove_dir_all(&d);
    }
}
