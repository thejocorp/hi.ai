//! Keys another agent already keeps (S128). Hermes keeps provider keys in its env file. hi.ai lists their names, never
//! a value, next to the catalog offer each one opens (a pay as you go row with `key_env`). On the person's yes it adds
//! that offer as a model server through Setup's own "add an API", so the key goes into the keyring the same way.

use crate::App;
use axum::{
    extract::State,
    http::StatusCode,
    response::{IntoResponse, Response},
    Json,
};
use serde::{Deserialize, Serialize};
use std::{path::PathBuf, sync::Arc};

/// agents that keep keys in an env file, and where
// shortcut: only Hermes's file is known (<HERMES_HOME>/.env, one of Hermes Agent 0.23's own files), add others when their docs name one
pub(crate) fn env_files() -> Vec<(&'static str, PathBuf)> {
    vec![("hermes", crate::session::hermes_root().join(".env"))]
}

/// a catalog offer a key opens
#[derive(Deserialize, Clone)]
pub(crate) struct Offer {
    id: String,
    name: String,
    #[serde(default)]
    key_env: Option<String>,
    #[serde(default)]
    base_url: Option<String>,
    #[serde(default)]
    model: Option<String>,
}

pub(crate) fn offers() -> Vec<Offer> {
    serde_json::from_value(crate::local::catalog()["cloud"]["pay_as_you_go"].clone()).unwrap_or_default()
}

/// `NAME=value` lines of an env file with a value, as Hermes and most dotenv readers take them
fn entries(text: &str) -> impl Iterator<Item = (&str, &str)> {
    text.lines().filter_map(|l| {
        let (k, v) = l.trim().trim_start_matches("export ").split_once('=')?;
        let v = v.trim();
        // an unquoted value ends where a comment starts
        let v = if v.starts_with(['"', '\'']) { v } else { v.split(" #").next().unwrap_or(v).trim_end() };
        let v = v.trim_matches(|c| c == '"' || c == '\'');
        (!k.trim().starts_with('#') && !v.is_empty()).then_some((k.trim(), v))
    })
}

#[derive(Serialize, Debug, PartialEq)]
pub struct Found {
    pub agent: &'static str,
    /// the env file, with ~ for the home folder
    pub file: String,
    /// the variable's name; its value never leaves this module
    pub name: String,
    pub offer: String,
    pub offer_name: String,
    pub base: String,
    pub model: String,
}

pub(crate) fn found_in(files: &[(&'static str, PathBuf)], offers: &[Offer]) -> Vec<Found> {
    let mut out = vec![];
    for (agent, file) in files {
        let Ok(text) = std::fs::read_to_string(file) else { continue };
        for (k, _) in entries(&text) {
            let Some(o) = offers.iter().find(|o| o.key_env.as_deref() == Some(k)) else { continue };
            let (Some(base), Some(model)) = (o.base_url.clone(), o.model.clone()) else { continue };
            out.push(Found { agent, file: crate::setup::tilde(file), name: k.into(), offer: o.id.clone(), offer_name: o.name.clone(), base, model });
        }
    }
    out
}

/// the `agent` of a key that hi.ai's own environment holds
const ENVIRONMENT: &str = "environment";

/// keys in the env files, then the ones hi.ai's own environment holds for an offer no file opened
pub(crate) fn found_with(files: &[(&'static str, PathBuf)], get: impl Fn(&str) -> Option<String>) -> Vec<Found> {
    let offers = offers();
    let mut out = found_in(files, &offers);
    let opened: Vec<String> = out.iter().map(|f| f.offer.clone()).collect();
    for o in offers.iter().filter(|o| !opened.contains(&o.id)) {
        let (Some(name), Some(base), Some(model)) = (o.key_env.clone(), o.base_url.clone(), o.model.clone()) else { continue };
        if get(&name).is_some_and(|v| !v.trim().is_empty()) {
            out.push(Found { agent: ENVIRONMENT, file: "the environment".into(), name, offer: o.id.clone(), offer_name: o.name.clone(), base, model });
        }
    }
    out
}

pub(crate) fn found_here() -> Vec<Found> {
    found_with(&env_files(), |k| std::env::var(k).ok())
}

/// GET /setup/agent-keys.json: the keys other agents keep that open a catalog offer, by name
async fn list_route() -> Response {
    Json(serde_json::json!({"found": found_here()})).into_response()
}

#[derive(Deserialize)]
pub(crate) struct ImportReq {
    pub(crate) agent: String,
    pub(crate) name: String,
    #[serde(default)]
    pub(crate) file_ok: bool,
}

/// POST /setup/agent-key {"agent", "name", "file_ok"}: adds the offer that key opens, as "add an API" would with the key typed in
pub(crate) async fn import_route(State(app): State<Arc<App>>, Json(r): Json<ImportReq>) -> Response {
    let files = env_files();
    let Some(f) = found_here().into_iter().find(|f| f.agent == r.agent && f.name == r.name) else {
        return (StatusCode::NOT_FOUND, Json(serde_json::json!({"error": format!("{} keeps no key named {} that hi.ai can use.", r.agent, r.name)}))).into_response();
    };
    let key = if f.agent == ENVIRONMENT {
        std::env::var(&f.name).unwrap_or_default()
    } else {
        let text = files.iter().find(|(a, _)| *a == f.agent).and_then(|(_, p)| std::fs::read_to_string(p).ok()).unwrap_or_default();
        let key = entries(&text).find(|(k, _)| *k == f.name).map(|(_, v)| v.to_string()).unwrap_or_default();
        key
    };
    if key.is_empty() {
        // the file changed since the list was read: add nothing rather than a server with no key
        return (StatusCode::CONFLICT, Json(serde_json::json!({"error": "The key is gone from where it was found. Look again on the Setup page."}))).into_response();
    }
    let name = f.offer.trim_end_matches("-api").to_string();
    crate::setup::add_server(State(app), Json(crate::setup::ServerReq { name, base: f.base, model: f.model, key, file_ok: r.file_ok })).await
}

/// this module's routes; main.rs merges them into the listener, behind its doors
pub(crate) fn routes() -> axum::Router<Arc<App>> {
    use axum::routing::{get, post};
    axum::Router::new().route("/setup/agent-keys.json", get(list_route)).route("/setup/agent-key", post(import_route))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_key_name_that_opens_an_offer_is_listed_without_its_value() {
        let d = std::env::temp_dir().join(format!("hi-ai-agentkeys-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let env = d.join(".env");
        std::fs::write(&env, "# keys\nMINIMAX_API_KEY=\"sk-secret-1\"\nexport OTHER_API_KEY=sk-2 # old\nEMPTY_API_KEY=\n").unwrap();
        let offer = |id: &str, env: &str| Offer { id: id.into(), name: id.into(), key_env: Some(env.into()), base_url: Some("https://api.example/v1".into()), model: Some("m".into()) };
        let found = found_in(&[("hermes", env.clone()), ("hermes", d.join("missing"))], &[offer("minimax-api", "MINIMAX_API_KEY"), offer("empty", "EMPTY_API_KEY")]);
        assert_eq!(found.len(), 1, "an empty value and a key no offer names are left out");
        assert_eq!((found[0].name.as_str(), found[0].offer.as_str()), ("MINIMAX_API_KEY", "minimax-api"));
        assert!(!serde_json::to_string(&found).unwrap().contains("sk-secret"), "the value never reaches the answer");
        assert_eq!(entries(&std::fs::read_to_string(&env).unwrap()).find(|(k, _)| *k == "MINIMAX_API_KEY").map(|e| e.1), Some("sk-secret-1"));
        assert_eq!(entries("A=sk-2 # old").next(), Some(("A", "sk-2")), "a comment after an unquoted value is not the key");
        assert_eq!(entries("A=\"sk #3\"").next(), Some(("A", "sk #3")), "inside quotes it is");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_key_in_the_environment_counts_only_when_no_env_file_opened_its_offer() {
        let d = std::env::temp_dir().join(format!("hi-ai-agentkeys-env-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let env = d.join(".env");
        let set = |k: &str| (k == "MINIMAX_API_KEY").then(|| "sk-env".to_string());
        let from_env = found_with(&[("hermes", d.join("missing"))], set);
        assert_eq!(from_env.iter().map(|f| (f.agent, f.name.as_str())).collect::<Vec<_>>(), [(ENVIRONMENT, "MINIMAX_API_KEY")]);
        assert!(!serde_json::to_string(&from_env).unwrap().contains("sk-env"), "the value never reaches the answer");
        std::fs::write(&env, "MINIMAX_API_KEY=sk-file\n").unwrap();
        assert_eq!(found_with(&[("hermes", env.clone())], set).iter().map(|f| f.agent).collect::<Vec<_>>(), ["hermes"], "one offer, one key");
        assert!(found_with(&[], |_| Some(" ".into())).is_empty(), "an empty variable is no key");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn the_catalog_offer_for_minimax_names_its_key_address_and_model() {
        let o = offers().into_iter().find(|o| o.id == "minimax-api").unwrap();
        assert_eq!((o.key_env.as_deref(), o.base_url.as_deref(), o.model.as_deref()), (Some("MINIMAX_API_KEY"), Some("https://api.minimax.io/v1"), Some("MiniMax-M3.1-Flash")));
    }
}
