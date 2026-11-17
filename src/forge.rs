//! Git identity and forge tokens (S112). POST /setup/git-identity sets git's user.name and user.email for this
//! person. POST /setup/forge-test makes one real call to the forge's own user endpoint with a pasted token; only a
//! token that works is kept, in the key store, and the answer never holds the token or the forge's own text.

use crate::{board, keys, App};
use axum::{extract::State, http::HeaderMap, http::StatusCode, response::IntoResponse, response::Response, Json};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{sync::Arc, time::Duration};

#[derive(Deserialize)]
pub struct ForgeReq {
    /// github, forgejo, gitea or gitlab
    kind: String,
    /// the forge's web address; empty only for github.com
    #[serde(default)]
    address: String,
    #[serde(default)]
    token: String,
    #[serde(default)]
    file_ok: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Cause {
    Token,
    Quota,
    Address,
    Network,
    Other,
}

/// the answer of POST /setup/forge-test
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Tested {
    pub ok: bool,
    pub cause: Option<Cause>,
    pub status: Option<u16>,
    /// the account the forge names for the token
    pub account: Option<String>,
    /// the scopes the forge reports; null when it reports none (Forgejo and Gitea do not, and a GitHub fine grained token does not)
    pub scopes: Option<Vec<String>>,
    /// where the token is kept (`keys::Kept::note`), once it works
    pub key_note: Option<String>,
}

fn failed(cause: Cause, status: Option<u16>) -> Tested {
    Tested { ok: false, cause: Some(cause), status, account: None, scopes: None, key_note: None }
}

fn cause_of(status: u16) -> Cause {
    match status {
        401 | 403 => Cause::Token,
        429 => Cause::Quota,
        404 | 300..=399 => Cause::Address,
        _ => Cause::Other,
    }
}

/// the forge address as `scheme://host[:port]`: https, or http only to this computer; no login, path or query
fn base_of(kind: &str, address: &str) -> Result<String, String> {
    let address = address.trim().trim_end_matches('/');
    if address.is_empty() && kind == "github" {
        return Ok("https://api.github.com".into());
    }
    let bad = || "Give the forge's address, like https://git.example.org (https only).".to_string();
    let url = reqwest::Url::parse(address).map_err(|_| bad())?;
    let ok_scheme = url.scheme() == "https" || crate::term::is_local_http(address);
    if !ok_scheme || url.host_str().is_none() || !url.username().is_empty() || url.query().is_some() || !matches!(url.path(), "" | "/") {
        return Err(bad());
    }
    Ok(url.as_str().trim_end_matches('/').to_string())
}

/// the user endpoint, the header that carries the token, and the field that names the account
fn endpoint(kind: &str, base: &str) -> Option<(String, &'static str, &'static str)> {
    match kind {
        // shortcut: GitHub Enterprise Server is reached at <address>/api/v3, github.com at api.github.com
        "github" if base == "https://api.github.com" => Some((format!("{base}/user"), "authorization", "login")),
        "github" => Some((format!("{base}/api/v3/user"), "authorization", "login")),
        "forgejo" | "gitea" => Some((format!("{base}/api/v1/user"), "authorization", "login")),
        "gitlab" => Some((format!("{base}/api/v4/user"), "private-token", "username")),
        _ => None,
    }
}

fn header_value(kind: &str, token: &str) -> String {
    match kind {
        "github" => format!("Bearer {token}"),
        "gitlab" => token.to_string(),
        _ => format!("token {token}"),
    }
}

fn client() -> Option<reqwest::Client> {
    // no redirect: a forge that sends the token's request elsewhere is an address problem, never followed
    reqwest::Client::builder().timeout(Duration::from_secs(15)).redirect(reqwest::redirect::Policy::none()).no_proxy().build().ok()
}

fn clean(text: &str) -> String {
    text.chars().filter(|c| !c.is_control()).take(80).collect()
}

async fn call(kind: &str, base: &str, token: &str) -> Tested {
    let (Some((url, header, field)), Some(http)) = (endpoint(kind, base), client()) else { return failed(Cause::Other, None) };
    let sent = http.get(&url).header(header, header_value(kind, token)).header("accept", "application/json").header("user-agent", "hi-ai").send().await;
    let resp = match sent {
        Ok(r) => r,
        Err(e) => return failed(if e.is_timeout() || e.is_connect() { Cause::Network } else { Cause::Other }, None),
    };
    let status = resp.status().as_u16();
    if !resp.status().is_success() {
        return failed(cause_of(status), Some(status));
    }
    let github_scopes = resp.headers().get("x-oauth-scopes").and_then(|v| v.to_str().ok()).map(split_scopes);
    let body: Value = resp.json().await.unwrap_or_default();
    // a 200 that is not a user record: the address is not this kind of forge
    let Some(account) = body[field].as_str().map(clean).filter(|a| !a.is_empty()) else { return failed(Cause::Address, Some(status)) };
    let scopes = if kind == "gitlab" { gitlab_scopes(&http, base, token).await } else { github_scopes };
    Tested { ok: true, cause: None, status: Some(status), account: Some(account), scopes, key_note: None }
}

fn split_scopes(list: &str) -> Vec<String> {
    list.split(',').map(|s| clean(s.trim())).filter(|s| !s.is_empty()).take(30).collect()
}

/// GitLab names a personal token's scopes at its own endpoint; a token of another kind answers 404 and shows none
async fn gitlab_scopes(http: &reqwest::Client, base: &str, token: &str) -> Option<Vec<String>> {
    let resp = http.get(format!("{base}/api/v4/personal_access_tokens/self")).header("private-token", token).header("user-agent", "hi-ai").send().await.ok()?;
    let body: Value = resp.error_for_status().ok()?.json().await.ok()?;
    Some(body["scopes"].as_array()?.iter().filter_map(|s| s.as_str().map(clean)).take(30).collect())
}

/// the key store name of a forge: one token per host
fn key_name(base: &str) -> String {
    let host = reqwest::Url::parse(base).ok().map(|u| format!("{}{}", u.host_str().unwrap_or(""), u.port().map(|p| format!("-{p}")).unwrap_or_default())).unwrap_or_default();
    let safe: String = host.to_ascii_lowercase().chars().map(|c| if c.is_ascii_alphanumeric() || c == '.' || c == '-' { c } else { '-' }).collect();
    format!("forge-{safe}")
}

enum Done {
    Tested(Tested),
    Ask(String),
}

async fn run(r: ForgeReq) -> Result<Done, String> {
    let token = r.token.trim().to_string();
    if token.is_empty() || token.len() > 500 || !token.chars().all(|c| c.is_ascii_graphic()) {
        return Err("Paste the token as one piece, with no spaces.".into());
    }
    if !matches!(r.kind.as_str(), "github" | "forgejo" | "gitea" | "gitlab") {
        return Err("Pick GitHub, Forgejo, Gitea or GitLab.".into());
    }
    let base = base_of(&r.kind, &r.address)?;
    let mut tested = call(&r.kind, &base, &token).await;
    if !tested.ok {
        return Ok(Done::Tested(tested));
    }
    match keys::keep(&key_name(&base), &token, r.file_ok) {
        Ok(k) => tested.key_note = Some(k.note()),
        Err(keys::Fail::NoKeyring(why)) => return Ok(Done::Ask(why)),
        Err(keys::Fail::Other(e)) => return Err(e),
    }
    Ok(Done::Tested(tested))
}

pub async fn forge_test(State(app): State<Arc<App>>, headers: HeaderMap, Json(r): Json<ForgeReq>) -> Response {
    if let Err(e) = board::guard(&app, &headers) {
        return e.into_response();
    }
    match run(r).await {
        Ok(Done::Tested(t)) => Json(t).into_response(),
        Ok(Done::Ask(why)) => Json(keys::Ask::new(&why)).into_response(),
        Err(e) => (StatusCode::BAD_REQUEST, Json(json!({"error": e}))).into_response(),
    }
}

#[derive(Deserialize)]
pub struct IdentityReq {
    #[serde(default)]
    name: String,
    #[serde(default)]
    email: String,
}

fn identity_ok(name: &str, email: &str) -> Result<(String, String), String> {
    let (name, email) = (name.trim().to_string(), email.trim().to_string());
    let plain = |s: &str| s.len() <= 200 && !s.chars().any(|c| c.is_control() || c == '<' || c == '>');
    if name.is_empty() || !plain(&name) {
        return Err("Give the name your commits should show.".into());
    }
    let at = email.find('@').unwrap_or(0);
    if at == 0 || !email[at + 1..].contains('.') || email.contains(char::is_whitespace) || !plain(&email) {
        return Err("Give an email address like name@example.org. A host's private noreply address works.".into());
    }
    Ok((name, email))
}

/// sets the global identity through git itself, so it lands in the file git reads
fn set_identity(name: &str, email: &str, file: Option<&std::path::Path>) -> Result<(), String> {
    for (key, value) in [("user.name", name), ("user.email", email)] {
        let mut git = std::process::Command::new("git");
        git.args(["config", "--global", key, value]);
        if let Some(file) = file {
            git.env("GIT_CONFIG_GLOBAL", file);
        }
        let out = git.output().map_err(|_| "git is not installed, so nothing was saved.".to_string())?;
        if !out.status.success() {
            return Err("git did not save the setting. Check that its config file can be written.".into());
        }
    }
    Ok(())
}

pub async fn git_identity(State(app): State<Arc<App>>, headers: HeaderMap, Json(r): Json<IdentityReq>) -> Response {
    if let Err(e) = board::guard(&app, &headers) {
        return e.into_response();
    }
    match identity_ok(&r.name, &r.email).and_then(|(n, e)| set_identity(&n, &e, None).map(|_| (n, e))) {
        Ok((name, email)) => Json(json!({"user_name": name, "user_email": email})).into_response(),
        Err(e) => (StatusCode::BAD_REQUEST, Json(json!({"error": e}))).into_response(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};

    /// a fake forge on loopback: the token "good" is the account `ann`; "spent" is rate limited; heads are kept
    fn fake() -> (String, Arc<std::sync::Mutex<Vec<String>>>) {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", l.local_addr().unwrap());
        let seen = Arc::new(std::sync::Mutex::new(vec![]));
        let kept = seen.clone();
        std::thread::spawn(move || {
            for mut c in l.incoming().flatten() {
                let mut buf = vec![0u8; 65536];
                let n = c.read(&mut buf).unwrap_or(0);
                let head = String::from_utf8_lossy(&buf[..n]).to_string();
                kept.lock().unwrap().push(head.clone());
                let h = head.to_lowercase();
                let first = head.lines().next().unwrap_or("").to_string();
                let (status, extra, body) = if h.contains("good") && (first.contains("/api/v3/user")) {
                    ("200 OK", "X-OAuth-Scopes: repo, read:org\r\n", json!({"login": "ann"}))
                } else if h.contains("good") && first.starts_with("GET /api/v1/user") {
                    ("200 OK", "", json!({"login": "ann"}))
                } else if h.contains("good") && first.contains("/api/v4/personal_access_tokens/self") {
                    ("200 OK", "", json!({"scopes": ["api", "read_user"]}))
                } else if h.contains("good") && first.contains("/api/v4/user") {
                    ("200 OK", "", json!({"username": "ann"}))
                } else if h.contains("good") && first.contains("/page") {
                    ("200 OK", "", json!({"title": "not a forge"}))
                } else if h.contains("spent") {
                    ("429 Too Many Requests", "", json!({"message": "token spent"}))
                } else if first.contains("/moved") {
                    ("302 Found", "Location: http://127.0.0.1:9/\r\n", json!({}))
                } else if first.starts_with("GET /api/") {
                    ("401 Unauthorized", "", json!({"message": "bad token"}))
                } else {
                    ("404 Not Found", "", json!({}))
                };
                let b = body.to_string();
                let _ = write!(c, "HTTP/1.1 {status}\r\n{extra}Content-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{b}", b.len());
            }
        });
        (base, seen)
    }

    #[test]
    fn the_fixture_fits_the_shape() {
        let t: Tested = crate::fixture::round_trip("contracts/setup/forge-test.json");
        assert_eq!((t.ok, t.account.as_deref()), (true, Some("ann")));
    }

    #[test]
    fn addresses_are_https_or_this_computer_and_plain() {
        assert_eq!(base_of("github", "").unwrap(), "https://api.github.com");
        assert_eq!(base_of("forgejo", " https://git.example.org/ ").unwrap(), "https://git.example.org");
        assert_eq!(base_of("gitea", "http://127.0.0.1:3000").unwrap(), "http://127.0.0.1:3000");
        for bad in ["", "http://git.example.org", "https://u:p@git.example.org", "https://git.example.org/a", "https://git.example.org/?x=1", "git.example.org"] {
            assert!(base_of("forgejo", bad).is_err(), "{bad}");
        }
        assert_eq!(key_name("https://Git.Example.org:8443"), "forge-git.example.org-8443");
    }

    #[tokio::test]
    async fn each_forge_is_asked_at_its_own_endpoint_and_the_answer_never_holds_the_token() {
        let (base, seen) = fake();
        let forgejo = call("forgejo", &base, "good").await;
        assert_eq!((forgejo.ok, forgejo.account.as_deref(), forgejo.scopes.clone()), (true, Some("ann"), None));
        assert!(seen.lock().unwrap()[0].starts_with("GET /api/v1/user") && seen.lock().unwrap()[0].to_lowercase().contains("authorization: token good"));
        let github = call("github", &base, "good").await;
        assert_eq!(github.scopes, Some(vec!["repo".to_string(), "read:org".to_string()]));
        let gitlab = call("gitlab", &base, "good").await;
        assert_eq!((gitlab.account.as_deref(), gitlab.scopes), (Some("ann"), Some(vec!["api".to_string(), "read_user".to_string()])));
        assert!(!serde_json::to_string(&forgejo).unwrap().contains("good"));
    }

    #[tokio::test]
    async fn failures_name_their_cause_and_never_echo_the_forge() {
        let (base, _) = fake();
        assert_eq!(call("gitea", &base, "wrong").await.cause, Some(Cause::Token));
        let spent = call("gitea", &base, "spent").await;
        assert_eq!((spent.cause, spent.status), (Some(Cause::Quota), Some(429)));
        assert!(!serde_json::to_string(&spent).unwrap().contains("token spent"));
        assert_eq!(call("gitea", &format!("{base}/nope"), "good").await.cause, Some(Cause::Address));
        assert_eq!(call("gitea", "http://127.0.0.1:9", "good").await.cause, Some(Cause::Network));
        assert_eq!(call("nothing", &base, "good").await.cause, Some(Cause::Other));
    }

    #[tokio::test]
    async fn a_failed_test_keeps_nothing_and_a_bad_form_is_refused() {
        let (base, _) = fake();
        let req = |token: &str, address: &str| ForgeReq { kind: "forgejo".into(), address: address.into(), token: token.into(), file_ok: true };
        let Done::Tested(bad) = run(req("wrong", &base)).await.unwrap() else { panic!("a failed call is an answer") };
        assert!(!bad.ok && bad.key_note.is_none());
        assert!(run(req("", &base)).await.is_err() && run(req("a b", &base)).await.is_err());
        assert!(run(req("good", "http://git.example.org")).await.is_err());
    }

    #[test]
    fn identity_needs_a_name_and_an_email_that_looks_like_one() {
        assert_eq!(identity_ok(" Ann ", " 123+ann@users.noreply.example.org ").unwrap().0, "Ann");
        for (n, e) in [("", "a@x.example"), ("Ann", ""), ("Ann", "no-at"), ("Ann", "a@x"), ("Ann", "a b@x.example"), ("A\nn", "a@x.example"), ("Ann", "<a@x.example>")] {
            assert!(identity_ok(n, e).is_err(), "{n} {e}");
        }
    }

    /// the global file named by GIT_CONFIG_GLOBAL gets the identity; the person's real file is never touched
    #[cfg(unix)]
    #[test]
    fn identity_is_written_through_git_into_the_global_file() {
        let d = crate::agent::tests::tmp("identity");
        let file = d.join("gitconfig");
        set_identity("Ann", "ann@example.org", Some(&file)).unwrap();
        let text = std::fs::read_to_string(&file).unwrap();
        assert!(text.contains("name = Ann") && text.contains("email = ann@example.org"), "{text}");
        let _ = std::fs::remove_dir_all(&d);
    }
}
