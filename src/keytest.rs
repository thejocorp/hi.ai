//! POST /setup/key-test (S105): one small real call to a provider with a pasted key. When it answers, the key is kept
//! through the key store and the model is added as an agent (the same writes as POST /setup/model-server); when it does
//! not, nothing is saved and the answer names the cause as a token the page puts in words. Provider text is never
//! echoed (some providers repeat the key in an error), and the key is never in the answer.

use crate::{setup, App};
use axum::{extract::State, http::StatusCode, response::IntoResponse, response::Response, Json};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{sync::Arc, time::Duration, time::Instant};

#[derive(Deserialize)]
pub struct Req {
    name: String,
    base: String,
    model: String,
    #[serde(default)]
    key: String,
    /// the one provider whose address holds ACCOUNT_ID needs the person's account id besides the key
    #[serde(default)]
    account_id: String,
    #[serde(default)]
    file_ok: bool,
    /// optional extra request headers, one "Name: value" per line; they can be secrets, so they are kept like a key
    #[serde(default)]
    headers: String,
}

/// why a call failed: 401 or 403 key, 402 or 429 quota, 404 address, no answer network
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Cause {
    Key,
    Quota,
    Address,
    Network,
    Other,
}

/// the answer of POST /setup/key-test
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Tested {
    pub ok: bool,
    pub cause: Option<Cause>,
    /// the provider's HTTP status when it answered
    pub status: Option<u16>,
    pub ms: Option<u64>,
    /// the model's own short answer
    pub answer: Option<String>,
    /// the agent key ("name/model") once the key and the model are kept
    pub added: Option<String>,
    /// where the key is kept (`keys::Kept::note`)
    pub key_note: Option<String>,
}

fn cause_of(status: u16) -> Cause {
    match status {
        401 | 403 => Cause::Key,
        402 | 429 => Cause::Quota,
        404 | 300..=399 => Cause::Address,
        _ => Cause::Other,
    }
}

fn failed(cause: Cause, status: Option<u16>, ms: u64) -> Tested {
    Tested { ok: false, cause: Some(cause), status, ms: Some(ms), answer: None, added: None, key_note: None }
}

const MAX_HEADERS: usize = 8;

/// "Name: value" lines into request headers; Err names the bad line number, never its text (a value can be a secret)
pub(crate) fn parse_headers(text: &str) -> Result<reqwest::header::HeaderMap, String> {
    let mut map = reqwest::header::HeaderMap::new();
    for (n, line) in text.lines().map(str::trim).filter(|l| !l.is_empty()).enumerate() {
        let bad = || format!("Header line {} must look like Name: value.", n + 1);
        let (name, value) = line.split_once(':').ok_or_else(bad)?;
        let name = reqwest::header::HeaderName::from_bytes(name.trim().as_bytes()).map_err(|_| bad())?;
        if n >= MAX_HEADERS || ["host", "content-length", "content-type", "transfer-encoding"].contains(&name.as_str()) {
            return Err(format!("Header line {} is not allowed: at most {MAX_HEADERS} headers, and not Host, Content-Length, Content-Type or Transfer-Encoding.", n + 1));
        }
        let mut value = reqwest::header::HeaderValue::from_str(value.trim()).map_err(|_| bad())?;
        value.set_sensitive(true);
        map.append(name, value);
    }
    Ok(map)
}

/// the headers a saved model server asks for: `--headers-in <keyring:name | file>` in its command; none when it has none
pub(crate) fn headers_of_command(command: &[String]) -> Result<reqwest::header::HeaderMap, String> {
    match command.iter().position(|c| c == "--headers-in").and_then(|i| command.get(i + 1)) {
        Some(at) => parse_headers(&crate::keys::read(at)?),
        None => Ok(reqwest::header::HeaderMap::new()),
    }
}

/// the address with the person's account id in place of ACCOUNT_ID; Err when it is still needed or is not a plain id
fn with_account(base: &str, account_id: &str) -> Result<String, String> {
    if !base.contains("ACCOUNT_ID") {
        return Ok(base.to_string());
    }
    let id = account_id.trim();
    if id.is_empty() || id.len() > 64 || !id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
        return Err("This provider needs your account id: letters, digits and dashes only.".into());
    }
    Ok(base.replace("ACCOUNT_ID", id))
}

/// GET {base}/models; Some only when it already names the cause. shortcut: a 404 or any other status here is not
/// conclusive (some servers have no list), so the chat call decides; upgrade if a provider needs the list to check the model id.
async fn list_models(http: &reqwest::Client, base: &str, key: &str) -> Option<Tested> {
    let mut req = http.get(format!("{base}/models"));
    if !key.is_empty() {
        req = req.bearer_auth(key);
    }
    let started = Instant::now();
    let sent = req.send().await;
    let ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
    match sent {
        Err(e) if e.is_timeout() || e.is_connect() => Some(failed(Cause::Network, None, ms)),
        Ok(r) if matches!(cause_of(r.status().as_u16()), Cause::Key | Cause::Quota) => Some(failed(cause_of(r.status().as_u16()), Some(r.status().as_u16()), ms)),
        _ => None,
    }
}

/// one chat call with a few tokens; the key goes in the header only
async fn call(base: &str, model: &str, key: &str, headers: reqwest::header::HeaderMap) -> Tested {
    let mut builder = reqwest::Client::builder().default_headers(headers).timeout(Duration::from_secs(30)).redirect(reqwest::redirect::Policy::none());
    if crate::term::is_local_http(base) {
        builder = builder.no_proxy();
    }
    let Ok(http) = builder.build() else { return failed(Cause::Other, None, 0) };
    // the list first: it tells a wrong key, a spent quota or no network without a chat call
    if let Some(stop) = list_models(&http, base, key).await {
        return stop;
    }
    let mut req = http.post(format!("{base}/chat/completions")).json(&json!({"model": model, "messages": [{"role": "user", "content": "Reply with the single word ok."}], "max_tokens": 16}));
    if !key.is_empty() {
        req = req.bearer_auth(key);
    }
    let started = Instant::now();
    let sent = req.send().await;
    let ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
    let resp = match sent {
        Ok(r) => r,
        Err(e) => return failed(if e.is_timeout() || e.is_connect() { Cause::Network } else { Cause::Other }, None, ms),
    };
    let status = resp.status();
    if !status.is_success() {
        return failed(cause_of(status.as_u16()), Some(status.as_u16()), ms);
    }
    let v: Value = resp.json().await.unwrap_or_default();
    match v["choices"][0]["message"]["content"].as_str() {
        Some(t) => Tested { ok: true, cause: None, status: Some(status.as_u16()), ms: Some(ms), answer: Some(crate::strip_think(t).chars().take(120).collect()), added: None, key_note: None },
        // a 200 that is not a chat answer: the address is not an OpenAI compatible server
        None => failed(Cause::Address, Some(status.as_u16()), ms),
    }
}

enum Done {
    Tested(Tested),
    /// no keyring and no yes yet: the page asks, and sends the form again with file_ok
    Ask(String),
}

async fn run(config: &std::path::Path, r: Req) -> Result<Done, String> {
    let (name, model, key) = (setup::short_name(&r.name, 24), r.model.trim().to_string(), r.key.trim().to_string());
    let base = with_account(r.base.trim().trim_end_matches('/'), &r.account_id)?;
    let local = crate::term::is_local_http(&base);
    if name.is_empty() || model.is_empty() || model.len() > 200 || !(base.starts_with("https://") || local) {
        return Err("Give a name, the server address (https, or http on this computer) and a model.".into());
    }
    let headers = parse_headers(&r.headers)?;
    let mut tested = call(&base, &model, &key, headers).await;
    if !tested.ok {
        return Ok(Done::Tested(tested));
    }
    let mut kept = None;
    if !key.is_empty() {
        match crate::keys::keep(&name, &key, r.file_ok) {
            Ok(k) => kept = Some(k),
            Err(crate::keys::Fail::NoKeyring(why)) => return Ok(Done::Ask(why)),
            Err(crate::keys::Fail::Other(e)) => return Err(e),
        }
    }
    let (added, _) = setup::add_model_server(config, &name, &base, &model, &model, kept.as_ref().map(|k| k.at()).as_deref())?;
    if !r.headers.trim().is_empty() {
        match crate::keys::keep(&format!("{name}-headers"), r.headers.trim(), r.file_ok) {
            Ok(k) => setup::set_headers_arg(config, &name, &k.at())?,
            Err(crate::keys::Fail::NoKeyring(why)) => return Ok(Done::Ask(why)),
            Err(crate::keys::Fail::Other(e)) => return Err(e),
        }
    }
    tested.added = Some(added);
    tested.key_note = kept.map(|k| k.note());
    Ok(Done::Tested(tested))
}

pub async fn post(State(app): State<Arc<App>>, Json(r): Json<Req>) -> Response {
    match run(&app.files.config, r).await {
        Ok(Done::Tested(t)) => Json(t).into_response(),
        Ok(Done::Ask(why)) => Json(crate::keys::Ask::new(&why)).into_response(),
        Err(e) => (StatusCode::BAD_REQUEST, Json(json!({"error": e}))).into_response(),
    }
}

/// this module's routes; main.rs merges them into the listener, behind its doors
pub(crate) fn routes() -> axum::Router<std::sync::Arc<crate::App>> {
    use axum::routing::post;
    axum::Router::new().route("/setup/key-test", post(self::post))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};

    /// a fake provider on loopback: `status` for every request unless the bearer is "good"; heads are kept
    fn fake(good_answer: &'static str) -> (String, Arc<std::sync::Mutex<Vec<String>>>) {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}/v1", l.local_addr().unwrap());
        let seen = Arc::new(std::sync::Mutex::new(vec![]));
        let s2 = seen.clone();
        std::thread::spawn(move || {
            for mut c in l.incoming().flatten() {
                let mut buf = vec![0u8; 65536];
                let n = c.read(&mut buf).unwrap_or(0);
                let head = String::from_utf8_lossy(&buf[..n]).to_string();
                s2.lock().unwrap().push(head.clone());
                let h = head.to_lowercase();
                let (status, body) = if head.starts_with("GET /v1/models") {
                    if h.contains("bearer good") || !h.contains("bearer") {
                        ("200 OK", json!({"data": [{"id": "model-a"}]}))
                    } else if h.contains("bearer spent") {
                        ("429 Too Many Requests", json!({}))
                    } else {
                        ("401 Unauthorized", json!({}))
                    }
                } else if !head.starts_with("POST /v1/") {
                    ("404 Not Found", json!({}))
                } else if h.contains("bearer good") {
                    ("200 OK", json!({"choices": [{"message": {"content": good_answer}}]}))
                } else if h.contains("bearer spent") {
                    ("429 Too Many Requests", json!({"error": "quota, key bearer spent"}))
                } else if head.starts_with("POST /v1/chat/completions") && !h.contains("bearer") {
                    ("200 OK", json!({"choices": [{"message": {"content": good_answer}}]}))
                } else if head.starts_with("POST /v1/chat/completions") {
                    ("401 Unauthorized", json!({"error": "bad key"}))
                } else {
                    ("404 Not Found", json!({}))
                };
                let b = body.to_string();
                let _ = write!(c, "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{b}", b.len());
            }
        });
        (base, seen)
    }

    #[test]
    fn the_fixture_fits_the_shape() {
        let t: Tested = crate::fixture::round_trip("contracts/setup/key-test.json");
        assert_eq!((t.ok, t.cause), (false, Some(Cause::Key)));
    }

    #[test]
    fn statuses_map_to_causes_and_the_account_id_is_checked() {
        assert_eq!([401, 403, 402, 429, 404, 301, 500, 400].map(cause_of), [Cause::Key, Cause::Key, Cause::Quota, Cause::Quota, Cause::Address, Cause::Address, Cause::Other, Cause::Other]);
        assert_eq!(with_account("https://x.example/a/ACCOUNT_ID/v1", " ab-12 ").unwrap(), "https://x.example/a/ab-12/v1");
        assert!(with_account("https://x.example/a/ACCOUNT_ID/v1", "").is_err());
        assert!(with_account("https://x.example/a/ACCOUNT_ID/v1", "a/../b").is_err());
        assert_eq!(with_account("https://x.example/v1", "").unwrap(), "https://x.example/v1", "no placeholder, no id needed");
    }

    #[tokio::test]
    async fn a_working_key_is_tested_with_one_call_and_never_comes_back() {
        let (base, seen) = fake("<think>hm</think>ok");
        let t = call(&base, "model-a", "good", Default::default()).await;
        assert!(t.ok && t.answer.as_deref() == Some("ok") && t.ms.is_some(), "{t:?}");
        let heads = seen.lock().unwrap().clone();
        assert!(heads.len() == 2 && heads[0].starts_with("GET /v1/models") && heads[1].starts_with("POST /v1/chat/completions"), "the list, then one chat call");
        assert!(heads.iter().all(|h| h.to_lowercase().contains("authorization: bearer good")));
        assert!(!serde_json::to_string(&t).unwrap().contains("good\""), "no key in the answer");
        let before = seen.lock().unwrap().len();
        assert_eq!(call(&base, "model-a", "wrong", Default::default()).await.cause, Some(Cause::Key));
        assert_eq!(seen.lock().unwrap().len(), before + 1, "a wrong key stops at the list, no chat call");
        let spent = call(&base, "model-a", "spent", Default::default()).await;
        assert_eq!((spent.cause, spent.status), (Some(Cause::Quota), Some(429)));
        assert!(!serde_json::to_string(&spent).unwrap().contains("spent\""), "the provider's text is not echoed");
        assert_eq!(call(&base.replace("/v1", "/nope"), "model-a", "good", Default::default()).await.cause, Some(Cause::Address));
        assert_eq!(call("http://127.0.0.1:9/v1", "model-a", "good", Default::default()).await.cause, Some(Cause::Network));
    }

    #[tokio::test]
    async fn only_a_working_call_adds_the_model_and_a_keyless_server_needs_no_keyring() {
        let (base, _) = fake("ok");
        let d = crate::agent::tests::tmp("keytest");
        let config = d.join("agents.json");
        let req = |key: &str| Req { name: "Provider A".into(), base: base.clone(), model: "model-a".into(), key: key.into(), account_id: String::new(), file_ok: false, headers: String::new() };
        let Done::Tested(bad) = run(&config, req("wrong")).await.unwrap() else { panic!("a failed call is an answer") };
        assert!(!bad.ok && !config.exists(), "a failed test saves nothing");
        let Done::Tested(good) = run(&config, req("")).await.unwrap() else { panic!("no key, no keyring needed") };
        assert!(good.ok && good.added.as_deref() == Some("provider-a/model-a") && good.key_note.is_none(), "{good:?}");
        assert!(std::fs::read_to_string(&config).unwrap().contains("provider-a"));
        assert!(run(&config, Req { base: "http://provider.example/v1".into(), ..req("") }).await.is_err(), "http only to this computer");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn headers_parse_by_line_and_a_bad_line_never_echoes_its_text() {
        let h = parse_headers("X-One: a\n\n  X-Two :b c ").unwrap();
        assert_eq!((h["x-one"].to_str().unwrap(), h["x-two"].to_str().unwrap(), h["x-one"].is_sensitive()), ("a", "b c", true));
        let e = parse_headers("X-One: a\nsecret-without-colon").unwrap_err();
        assert!(e.contains("line 2") && !e.contains("secret"), "{e}");
        assert!(parse_headers("Host: x").is_err() && parse_headers(&"X-A: 1\n".repeat(9)).is_err());
        assert!(headers_of_command(&["hi-ai".into(), "ask".into()]).unwrap().is_empty());
    }

    #[tokio::test]
    async fn headers_ride_on_both_calls() {
        let (base, seen) = fake("ok");
        let t = call(&base, "model-a", "good", parse_headers("X-Gateway: g-1").unwrap()).await;
        assert!(t.ok);
        let heads = seen.lock().unwrap().clone();
        assert!(heads.len() == 2 && heads.iter().all(|h| h.to_lowercase().contains("x-gateway: g-1")), "{heads:?}");
    }
}
