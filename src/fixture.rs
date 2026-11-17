//! Fixture mode: the pages render from files before the engines exist, and pictures show computers we do not own.
//! A start with `--dry` and HI_AI_FIXTURES=<folder> answers every GET of a `.json` path from the file at the same
//! path under that folder (GET /setup/flow.json reads <folder>/setup/flow.json). A missing file is a 404, never the
//! real answer, so a picture never mixes this computer's data in; every other method is refused, so nothing is saved.
//! Pages, scripts, pictures and the app's own word and design files pass through. A start without `--dry` never reads
//! the variable.

use axum::{
    extract::{Request, State},
    http::{header, HeaderName, Method, StatusCode},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    Json, Router,
};
use serde_json::json;
use std::{
    ffi::OsString,
    path::{Path, PathBuf},
    sync::Arc,
};

/// the header on every answer read from a fixture file, so a test or a picture script can tell
pub const HEADER: &str = "x-hi-ai-fixture";

/// The fixture folder for this start. Only `--dry` reads the variable: the tray, the window and a plain `serve` never
/// start with `--dry`, so a variable left in a profile cannot put fixture data in front of a person.
pub fn folder(args: &[String], var: Option<OsString>) -> Result<Option<PathBuf>, String> {
    if !args.iter().any(|a| a == "--dry") {
        return Ok(None);
    }
    let Some(v) = var.filter(|v| !v.is_empty()) else { return Ok(None) };
    let dir = PathBuf::from(v);
    if dir.is_dir() {
        Ok(Some(dir))
    } else {
        Err(format!("HI_AI_FIXTURES names {}, which is not a folder", dir.display()))
    }
}

/// the routes with fixture mode in front of them
/// the app's own words and looks, the same on every computer: they pass through like pages do
const APP_FILES: [&str; 3] = ["/deck.json", "/designs.json", "/lines.json"];

pub fn layer(routes: Router, dir: PathBuf) -> Router {
    routes.layer(middleware::from_fn_with_state(Arc::new(dir), answer))
}

/// the file for a request path; plain segments only, so no request reads outside the folder
fn file_for(dir: &Path, path: &str) -> Option<PathBuf> {
    let rel = path.strip_prefix('/')?;
    let plain = |s: &str| !s.is_empty() && !s.starts_with('.') && s.chars().all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c));
    rel.split('/').all(plain).then(|| dir.join(rel))
}

async fn answer(State(dir): State<Arc<PathBuf>>, req: Request, next: Next) -> Response {
    if req.method() != Method::GET {
        return (StatusCode::FORBIDDEN, Json(json!({"error": "Fixture mode: nothing is saved."}))).into_response();
    }
    let path = req.uri().path().to_string();
    if !path.ends_with(".json") || APP_FILES.contains(&path.as_str()) {
        return next.run(req).await;
    }
    match file_for(&dir, &path).map(std::fs::read) {
        Some(Ok(body)) => ([(header::CONTENT_TYPE, "application/json"), (HeaderName::from_static(HEADER), "1")], body).into_response(),
        _ => (StatusCode::NOT_FOUND, Json(json!({"error": format!("Fixture mode: no file for {path}.")}))).into_response(),
    }
}

/// Reads tests/fixtures/<rel> into T and back: the file must fit the type and come back the same (numbers compare by
/// value, so 16 and 16.0 are equal). Every contract fixture passes through here.
#[cfg(test)]
pub(crate) fn round_trip<T: serde::de::DeserializeOwned + serde::Serialize>(rel: &str) -> T {
    let p = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures").join(rel);
    let text = std::fs::read_to_string(&p).unwrap_or_else(|e| panic!("{}: {e}", p.display()));
    let file: serde_json::Value = serde_json::from_str(&text).unwrap_or_else(|e| panic!("{rel} is not JSON: {e}"));
    let t: T = serde_json::from_value(file.clone()).unwrap_or_else(|e| panic!("{rel} does not fit its type: {e}"));
    let back = serde_json::to_value(&t).unwrap();
    if let Some(at) = differs(&file, &back, "") {
        panic!("{rel} changes at {at} on its way back through the type");
    }
    t
}

#[cfg(test)]
fn differs(a: &serde_json::Value, b: &serde_json::Value, at: &str) -> Option<String> {
    use serde_json::Value::{Array, Number, Object};
    match (a, b) {
        (Number(x), Number(y)) => (x.as_f64() != y.as_f64()).then(|| at.to_string()),
        (Object(x), Object(y)) => {
            let key = x.keys().chain(y.keys()).find(|k| !x.contains_key(*k) || !y.contains_key(*k));
            key.map(|k| format!("{at}.{k}")).or_else(|| x.iter().find_map(|(k, v)| differs(v, &y[k], &format!("{at}.{k}"))))
        }
        (Array(x), Array(y)) if x.len() == y.len() => x.iter().zip(y).enumerate().find_map(|(i, (v, w))| differs(v, w, &format!("{at}[{i}]"))),
        _ => (a != b).then(|| at.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::routing::get;

    fn s(a: &[&str]) -> Vec<String> {
        a.iter().map(|x| x.to_string()).collect()
    }

    #[test]
    fn only_a_dry_start_reads_the_variable() {
        let here = Some(OsString::from(env!("CARGO_MANIFEST_DIR")));
        for args in [&[][..], &["--tray"], &["serve"], &["serve", "graph.json"]] {
            assert_eq!(folder(&s(args), here.clone()), Ok(None), "{args:?} must never serve fixtures");
        }
        assert_eq!(folder(&s(&["serve", "--dry"]), here.clone()), Ok(Some(PathBuf::from(env!("CARGO_MANIFEST_DIR")))));
        assert_eq!(folder(&s(&["--dry"]), None), Ok(None));
        assert_eq!(folder(&s(&["--dry"]), Some(OsString::new())), Ok(None));
        assert!(folder(&s(&["--dry"]), Some(OsString::from("/no/such/folder"))).is_err(), "a wrong folder stops the start");
    }

    #[test]
    fn paths_stay_inside_the_folder() {
        let d = Path::new("/f");
        assert_eq!(file_for(d, "/setup/flow.json"), Some(PathBuf::from("/f/setup/flow.json")));
        for bad in ["/../x.json", "/setup/../../x.json", "/.hidden.json", "//x.json", "/a%2f..%2fx.json", "/a\\b.json", "x.json"] {
            assert_eq!(file_for(d, bad), None, "{bad}");
        }
    }

    #[tokio::test]
    async fn answers_from_files_and_saves_nothing() {
        let dir = std::env::temp_dir().join(format!("hiai-fixture-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("setup")).unwrap();
        std::fs::write(dir.join("setup/flow.json"), r#"{"from":"file"}"#).unwrap();
        std::fs::write(dir.join("platform.json"), "{}").unwrap();
        let real = Router::new()
            .route("/setup/flow.json", get(|| async { "real" }).post(|| async { "saved" }))
            .route("/voice.json", get(|| async { "real" }))
            .route("/deck.json", get(|| async { "words" }))
            .route("/setup", get(|| async { "page" }));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let app = layer(real, dir.clone());
        tokio::spawn(async move { axum::serve(listener, app).await });
        let client = reqwest::Client::builder().no_proxy().build().unwrap();
        let call = |m: reqwest::Method, path: &str| {
            let r = client.request(m, format!("{base}{path}"));
            async move {
                let r = r.send().await.unwrap();
                let (status, marked) = (r.status().as_u16(), r.headers().contains_key(HEADER));
                (status, marked, r.text().await.unwrap())
            }
        };
        assert_eq!(call(reqwest::Method::GET, "/setup/flow.json").await, (200, true, r#"{"from":"file"}"#.into()));
        let (st, marked, body) = call(reqwest::Method::GET, "/voice.json").await;
        assert_eq!((st, marked), (404, false), "a route without a file never answers with real data: {body}");
        assert_eq!(call(reqwest::Method::GET, "/platform.json").await, (200, true, "{}".into()), "a route the backend has not added yet");
        assert_eq!(call(reqwest::Method::POST, "/setup/flow.json").await.0, 403);
        assert_eq!(call(reqwest::Method::GET, "/setup").await, (200, false, "page".into()), "pages pass through");
        assert_eq!(call(reqwest::Method::GET, "/deck.json").await, (200, false, "words".into()), "the app's own words pass through");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn contract_fixtures_are_one_route_each() {
        // every file under tests/fixtures/contracts is the answer of the GET route at its path, so the folder works as HI_AI_FIXTURES
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/contracts");
        let mut stack = vec![root.clone()];
        let mut seen = 0;
        while let Some(d) = stack.pop() {
            for e in std::fs::read_dir(&d).unwrap().flatten() {
                let p = e.path();
                if p.is_dir() {
                    stack.push(p);
                    continue;
                }
                let rel = format!("/{}", p.strip_prefix(&root).unwrap().to_string_lossy());
                assert!(rel.ends_with(".json") && file_for(&root, &rel).is_some(), "{rel} is not a route path");
                serde_json::from_slice::<serde_json::Value>(&std::fs::read(&p).unwrap()).unwrap_or_else(|e| panic!("{rel}: {e}"));
                seen += 1;
            }
        }
        assert!(seen >= 6, "the contract fixtures are missing ({seen})");
    }
}
