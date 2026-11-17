//! The phone link. Off until switched on from this computer. Then hi.ai also listens on this computer's address
//! in a private mesh network (a mesh VPN, never the open internet), pairs a phone once through a one-time link
//! shown as a QR code, and switches itself off after 30 quiet minutes. A paired phone reaches the board, its
//! terminals and the file upload, nothing else.

use crate::{board, App};
use axum::{
    extract::{Request, State},
    http::{header, HeaderMap, HeaderValue, StatusCode},
    middleware::{self, Next},
    response::{Html, IntoResponse, Response},
    Json, Router,
};
use serde_json::{json, Value};
use std::{
    ffi::OsStr,
    fs,
    io::{Read, Write},
    net::{IpAddr, Ipv4Addr},
    path::Path,
    process::{Command, Stdio},
    sync::{mpsc, Arc, Mutex, OnceLock},
    time::{Duration, Instant},
};

pub const IDLE: Duration = Duration::from_secs(30 * 60);
const PAIR_FOR: Duration = Duration::from_secs(10 * 60);
const COOKIE: &str = "hiai_phone";

#[derive(Default)]
pub struct Phone {
    link: Mutex<Link>,
    /// the app's routes without the host check; the phone listener serves them behind its own gate
    pub routes: OnceLock<Router>,
}

#[derive(Default)]
struct Link {
    /// "100.x.y.z:8650" while the link is on
    addr: Option<String>,
    /// the one-time pairing secret and when it was made
    pair: Option<(String, Instant)>,
    /// shortcut: paired phones live in memory only, so after a restart of hi.ai the phone pairs again; keep them in a file if that gets annoying
    phones: Vec<String>,
    last: Option<Instant>,
    stop: Option<tokio::sync::oneshot::Sender<()>>,
    /// off: the phone only watches; typing into a terminal is access to the agent's whole computer
    control: bool,
}

/// marks a request from a phone that only watches; the terminal socket then refuses typed input and drops resizes
#[derive(Clone, Copy)]
pub struct WatchOnly;

/// marks a request or socket that entered through the phone listener
#[derive(Clone, Copy)]
pub struct PhoneConn;

impl Phone {
    pub fn can_type(&self) -> bool {
        let l = self.link.lock().unwrap();
        l.addr.is_some() && l.control
    }
}

fn fail(code: StatusCode, msg: impl Into<String>) -> Response {
    (code, Json(json!({"error": msg.into()}))).into_response()
}

/// the same length and every byte the same, in time that does not depend on where they differ
pub(crate) fn same(a: &str, b: &str) -> bool {
    a.len() == b.len() && a.bytes().zip(b.bytes()).fold(0u8, |x, (p, q)| x | (p ^ q)) == 0
}

/// the first IPv4 address in 100.64.0.0/10, the range mesh VPNs hand out
fn pick(ip_json: &Value) -> Option<String> {
    let all = ip_json.as_array()?.iter().flat_map(|i| i["addr_info"].as_array().into_iter().flatten());
    all.filter_map(|a| a["local"].as_str()).find(|ip| ip.parse::<Ipv4Addr>().is_ok_and(|ip| ip.octets()[0] == 100 && (64..128).contains(&ip.octets()[1]))).map(String::from)
}

pub(crate) fn mesh_ip() -> Result<String, String> {
    let out = std::process::Command::new("ip").args(["-j", "-4", "addr", "show"]).output().map_err(|e| format!("cannot run ip: {e}"))?;
    let v: Value = serde_json::from_slice(&out.stdout).map_err(|e| format!("cannot read the output of ip: {e}"))?;
    pick(&v).ok_or_else(|| "This computer has no address in a private mesh network (100.64.0.0/10). Start the mesh VPN here, then switch the phone link on.".into())
}

/// a mesh network named by its own tool; `device` is this computer's name in it
#[derive(Debug, PartialEq, serde::Serialize)]
pub struct Mesh {
    pub name: &'static str,
    pub connected: bool,
    pub device: Option<String>,
}

/// how long one mesh tool may take to answer; a slower one counts as not answering
const PROBE_WAIT: Duration = Duration::from_secs(3);

/// the tool's stdout, or None when it is not installed, fails or does not finish in time; run as this user, no sudo
fn probe_output(path: &OsStr, bin: &str, args: &[&str], wait: Duration) -> Option<String> {
    let exe = crate::setup::on_path(bin, path)?;
    let mut child = Command::new(exe).args(args).stdin(Stdio::null()).stderr(Stdio::null()).stdout(Stdio::piped()).spawn().ok()?;
    // read beside the wait, so a long answer never fills the pipe and stalls the tool
    let mut out = child.stdout.take()?;
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let mut text = String::new();
        let _ = out.read_to_string(&mut text);
        let _ = tx.send(text);
    });
    let deadline = Instant::now() + wait;
    loop {
        match child.try_wait() {
            Ok(Some(done)) if done.success() => return rx.recv_timeout(Duration::from_secs(1)).ok(),
            Ok(Some(_)) => return None,
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(20)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
}

/// tailscale status --json: BackendState Running is connected; Self.HostName is this computer
fn tailscale_mesh(json: &str) -> Option<Mesh> {
    let v: Value = serde_json::from_str(json).ok()?;
    let device = v["Self"]["HostName"].as_str().filter(|s| !s.is_empty()).map(String::from);
    Some(Mesh { name: "Tailscale", connected: v["BackendState"] == "Running", device })
}

/// zerotier-cli info: "200 info <node id> <version> ONLINE" when it runs; the node id names this computer
fn zerotier_mesh(text: &str) -> Option<Mesh> {
    let mut words = text.split_whitespace();
    if (words.next()?, words.next()?) != ("200", "info") {
        return None;
    }
    let device = words.next().map(String::from);
    let connected = words.nth(1) == Some("ONLINE");
    Some(Mesh { name: "ZeroTier", connected, device })
}

/// the first connected mesh among the three tools, else the first one that answers; None when none is installed
pub(crate) fn probe_tools(path: &OsStr, wait: Duration) -> Option<Mesh> {
    let mut all: Vec<Mesh> =
        [probe_output(path, "tailscale", &["status", "--json"], wait).and_then(|o| tailscale_mesh(&o)), probe_output(path, "zerotier-cli", &["info"], wait).and_then(|o| zerotier_mesh(&o))]
            .into_iter()
            .flatten()
            .collect();
    let pick = all.iter().position(|m| m.connected).unwrap_or(0);
    (!all.is_empty()).then(|| all.swap_remove(pick))
}

/// the tool's answer, else the private address this computer holds (the tool is then unknown)
pub(crate) fn current_mesh(path: &OsStr) -> Option<Mesh> {
    probe_tools(path, PROBE_WAIT).or_else(|| mesh_ip().ok().map(|_| Mesh { name: "a private network", connected: true, device: None }))
}

/// GET /setup/mesh.json: the mesh this computer is in, by its own tool; the address stays off the page
pub async fn mesh_state(State(app): State<Arc<App>>, headers: HeaderMap) -> Response {
    if let Err(r) = board::guard_read(&app, &headers) {
        return r.into_response();
    }
    let path = std::env::var_os("PATH").unwrap_or_default();
    let mesh = tokio::task::spawn_blocking(move || current_mesh(&path)).await.ok().flatten();
    Json(json!({"mesh": mesh})).into_response()
}

fn status(app: &App) -> Value {
    let l = app.phone.link.lock().unwrap();
    json!({"on": l.addr.is_some(), "addr": l.addr, "phones": l.phones.len(), "idle_minutes": IDLE.as_secs() / 60, "control": l.control})
}

/// the pairing link, only while a pairing is open; it is never in the status the pages poll
fn pairing_link(app: &App) -> Option<String> {
    let l = app.phone.link.lock().unwrap();
    match (&l.addr, &l.pair) {
        (Some(a), Some((t, made))) if made.elapsed() < PAIR_FOR => Some(format!("http://{a}/pair/{t}")),
        _ => None,
    }
}

/// how many phones are paired now (the Setup flow's phone fact)
pub(crate) fn phones(app: &App) -> usize {
    app.phone.link.lock().unwrap().phones.len()
}

pub async fn state(State(app): State<Arc<App>>, headers: HeaderMap) -> Response {
    if let Err(r) = board::guard_read(&app, &headers) {
        return r.into_response();
    }
    let mut v = status(&app);
    v["notice"] = notice_status(&crate::agent::config_dir());
    Json(v).into_response()
}

/// GET /phone/link.json: the pairing link while it is on; the page asks only when the person shows it
pub async fn link(State(app): State<Arc<App>>, headers: HeaderMap) -> Response {
    if let Err(r) = board::guard_read(&app, &headers) {
        return r.into_response();
    }
    Json(json!({"link": pairing_link(&app)})).into_response()
}

/// listens on `ip` with the server's own port (port 0 picks a free one, for the tests) and makes a new pairing link
pub async fn start(app: &Arc<App>, ip: &str) -> Result<(), String> {
    let on = app.phone.link.lock().unwrap().addr.is_some();
    if !on {
        let port = app.board.addr.rsplit_once(':').map_or("8650", |(_, p)| p);
        let listener = tokio::net::TcpListener::bind(format!("{ip}:{port}")).await.map_err(|e| format!("cannot listen on {ip}:{port}: {e}"))?;
        let addr = listener.local_addr().map_err(|e| e.to_string())?.to_string();
        let routes = app.phone.routes.get().cloned().ok_or("The server is still starting.")?;
        let gated = routes.layer(middleware::from_fn_with_state(app.clone(), gate));
        let (tx, rx) = tokio::sync::oneshot::channel::<()>();
        tokio::spawn(async move {
            let _ = axum::serve(listener, gated)
                .with_graceful_shutdown(async {
                    let _ = rx.await;
                })
                .await;
        });
        let mut l = app.phone.link.lock().unwrap();
        (l.addr, l.stop, l.last) = (Some(addr), Some(tx), Some(Instant::now()));
        tokio::spawn(idle_off(app.clone()));
    }
    let t = board::token()?;
    app.phone.link.lock().unwrap().pair = Some((t, Instant::now()));
    Ok(())
}

pub async fn on(State(app): State<Arc<App>>, headers: HeaderMap) -> Response {
    if let Err(r) = board::guard(&app, &headers) {
        return r.into_response();
    }
    match mesh_ip() {
        Ok(ip) => match start(&app, &ip).await {
            Ok(()) => Json(status(&app)).into_response(),
            Err(e) => fail(StatusCode::INTERNAL_SERVER_ERROR, e),
        },
        Err(e) => fail(StatusCode::CONFLICT, e),
    }
}

/// paired phones stay paired while hi.ai runs; switching on again only needs the board link
pub fn stop(app: &App) {
    let mut l = app.phone.link.lock().unwrap();
    if let Some(tx) = l.stop.take() {
        let _ = tx.send(());
    }
    (l.addr, l.pair, l.control) = (None, None, false);
}

#[derive(serde::Deserialize)]
pub struct Control {
    on: bool,
}

/// the switch on this computer that lets paired phones type, start and move cards; off again with the link
pub async fn control(State(app): State<Arc<App>>, headers: HeaderMap, Json(c): Json<Control>) -> Response {
    if let Err(r) = board::guard(&app, &headers) {
        return r.into_response();
    }
    app.phone.link.lock().unwrap().control = c.on;
    Json(status(&app)).into_response()
}

pub async fn off(State(app): State<Arc<App>>, headers: HeaderMap) -> Response {
    if let Err(r) = board::guard(&app, &headers) {
        return r.into_response();
    }
    stop(&app);
    Json(status(&app)).into_response()
}

async fn idle_off(app: Arc<App>) {
    loop {
        tokio::time::sleep(Duration::from_secs(60)).await;
        let (on, last) = {
            let l = app.phone.link.lock().unwrap();
            (l.addr.is_some(), l.last)
        };
        if !on {
            return;
        }
        if last.is_some_and(|t| t.elapsed() > IDLE) {
            stop(&app);
            return;
        }
    }
}

fn qr_svg(link: &str, c: &crate::look::Colours) -> Result<String, qrcode::types::QrError> {
    use qrcode::render::svg::Color as SvgPixel;
    let code = qrcode::QrCode::new(link.as_bytes())?;
    Ok(code.render::<SvgPixel>().min_dimensions(240, 240).dark_color(SvgPixel(&c.ground)).light_color(SvgPixel(&c.ink)).build())
}

fn paired_page(c: &crate::look::Colours) -> String {
    format!("<!doctype html><meta charset=utf-8><meta name=viewport content=\"width=device-width, initial-scale=1\"><meta http-equiv=refresh content=\"1;url=/board\"><title>hi.ai</title><body style=\"background:{};color:{};font:16px sans-serif;padding:24px\"><p>This phone is paired. <a style=\"color:{}\" href=/board>Open the board</a>.</p>", c.ground, c.ink, c.ink)
}

/// the pairing link as a QR code, modules in ground on the picked design's ink
pub async fn qr(State(app): State<Arc<App>>, headers: HeaderMap) -> Response {
    if let Err(r) = board::guard_read(&app, &headers) {
        return r.into_response();
    }
    let Some(link) = pairing_link(&app) else { return fail(StatusCode::NOT_FOUND, "There is no pairing link. Switch the phone link on.") };
    match qr_svg(&link, &crate::look::colours()) {
        Ok(svg) => ([(header::CONTENT_TYPE, "image/svg+xml"), (header::CACHE_CONTROL, "no-store")], svg).into_response(),
        Err(e) => fail(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

pub(crate) fn cookie(h: &HeaderMap, name: &str) -> Option<String> {
    let all = h.get_all(header::COOKIE).into_iter().filter_map(|v| v.to_str().ok()).flat_map(|v| v.split(';'));
    all.filter_map(|kv| kv.trim().strip_prefix(name)?.strip_prefix('=').map(String::from)).next()
}

/// what a paired phone may open: the board, its terminals, the upload, and what those pages load; the design list and
/// icons are read-only files, and a pick (POST /look) passes only while the phone may type (the gate's watch rule)
fn allowed(path: &str) -> bool {
    // voice: the phone records with its own recorder and the built-in engine here writes the text (S70); never
    // /voice/start or /voice/stop, which record with this computer's microphone
    matches!(
        path,
        "/board"
            | "/board.json"
            | "/files"
            | "/graph"
            | "/ui.css"
            | "/ui.js"
            | "/server-start"
            | "/icon-hi.svg"
            | "/icon-ai.svg"
            | "/voice.js"
            | "/voice.json"
            | "/voice/text"
            | "/designs.json"
            | "/lines.json"
            | "/look"
    ) || path.strip_prefix("/icon-ai-").and_then(|s| s.strip_suffix(".svg")).is_some_and(|id| crate::look::ICONS.iter().any(|(i, _)| *i == id))
        || path.strip_prefix("/logo-").and_then(|s| s.strip_suffix(".svg")).is_some_and(|id| crate::look::logo_svg(id).is_some())
        || ["/board/", "/term/", "/vendor/"].iter().any(|p| path.starts_with(p))
}

fn pair(app: &App, token: &str) -> Response {
    let mut l = app.phone.link.lock().unwrap();
    if !l.pair.as_ref().is_some_and(|(t, made)| made.elapsed() < PAIR_FOR && same(t, token)) {
        return fail(StatusCode::FORBIDDEN, "This pairing link is used or too old. Make a new one on the computer.");
    }
    let secret = match board::token() {
        Ok(s) => s,
        Err(e) => return fail(StatusCode::INTERNAL_SERVER_ERROR, e),
    };
    l.pair = None;
    l.phones.push(secret.clone());
    l.last = Some(Instant::now());
    // Lax, not Strict: a link from a chat app or the home screen still carries it; changes need the page's Origin anyway
    let set = format!("{COOKIE}={secret}; HttpOnly; SameSite=Lax; Path=/; Max-Age=2592000");
    let page = paired_page(&crate::look::colours());
    ([(header::SET_COOKIE, set), (header::CACHE_CONTROL, "no-store".into())], Html(page)).into_response()
}

/// The phone listener's only door: the right host name, a paired phone, an allowed page, the page's own Origin.
async fn gate(State(app): State<Arc<App>>, mut req: Request, next: Next) -> Response {
    let Some(addr) = app.phone.link.lock().unwrap().addr.clone() else { return fail(StatusCode::SERVICE_UNAVAILABLE, "The phone link is off.") };
    // a page on another name that points at this address (DNS rebinding) sends its own Host
    if req.headers().get(header::HOST).and_then(|v| v.to_str().ok()) != Some(addr.as_str()) {
        return fail(StatusCode::FORBIDDEN, "hi.ai does not answer to this host name.");
    }
    let path = req.uri().path().to_string();
    if let Some(t) = path.strip_prefix("/pair/") {
        return pair(&app, t);
    }
    let paired = cookie(req.headers(), COOKIE).is_some_and(|c| app.phone.link.lock().unwrap().phones.iter().any(|p| same(p, &c)));
    if !paired {
        return fail(StatusCode::FORBIDDEN, "This device is not paired. Switch the phone link on at the computer and scan its QR code.");
    }
    if !allowed(&path) {
        return fail(StatusCode::NOT_FOUND, "Only the board is open on the phone.");
    }
    let watch = !app.phone.link.lock().unwrap().control;
    if watch && !matches!(*req.method(), axum::http::Method::GET | axum::http::Method::HEAD) {
        return fail(StatusCode::FORBIDDEN, "The phone only watches. To type or start from it, switch on \"Phone may type\" at the computer.");
    }
    req.extensions_mut().insert(PhoneConn);
    if watch {
        req.extensions_mut().insert(WatchOnly);
    }
    let own = format!("http://{addr}");
    let origin = req.headers().get(header::ORIGIN).map(|v| v.to_str().unwrap_or("").to_string());
    if origin.as_deref().is_some_and(|o| o != own) {
        return fail(StatusCode::FORBIDDEN, "This request did not come from the hi.ai page.");
    }
    // past this door the phone counts as the page on this computer, so the board's own checks run unchanged
    if origin.is_some() {
        if let Ok(v) = HeaderValue::from_str(&format!("http://{}", app.board.addr)) {
            req.headers_mut().insert(header::ORIGIN, v);
        }
    }
    app.phone.link.lock().unwrap().last = Some(Instant::now());
    next.run(req).await
}

/// the phone notice: when the desktop notice fires, one POST to an address the person gave. Its own file in the settings
/// folder, owner only: a topic in the path works like a password, so only the host ever leaves the file.
const NOTICE_FILE: &str = "phone-notice.json";
const NOTICE_TIMEOUT: Duration = Duration::from_secs(5);
const NOTICE_REFUSED: &str = "Use an https:// address, or http:// only to this computer or a private network address.";

pub(crate) fn notice_address(dir: &Path) -> Option<String> {
    let v: Value = serde_json::from_slice(&fs::read(dir.join(NOTICE_FILE)).ok()?).ok()?;
    v["address"].as_str().filter(|a| !a.is_empty()).map(String::from)
}

fn notice_status(dir: &Path) -> Value {
    match notice_address(dir).and_then(|a| reqwest::Url::parse(&a).ok()) {
        Some(url) => json!({"set": true, "host": url.host_str()}),
        None => json!({"set": false, "host": null}),
    }
}

/// https, or http only to this computer or a private network address (the mesh range counts as private)
fn check_notice_address(address: &str) -> Result<(), String> {
    let url = reqwest::Url::parse(address).map_err(|_| NOTICE_REFUSED.to_string())?;
    let private = url.host_str().and_then(|h| h.trim_matches(['[', ']']).parse::<IpAddr>().ok()).is_some_and(|ip| !crate::report::public_ip(ip));
    let ok = match url.scheme() {
        "https" => true,
        "http" => board::on_this_computer(address) || private,
        _ => false,
    };
    if ok {
        Ok(())
    } else {
        Err(NOTICE_REFUSED.into())
    }
}

fn save_notice(dir: &Path, address: &str) -> Result<(), String> {
    if !address.is_empty() {
        check_notice_address(address)?;
    }
    let refused = |e: std::io::Error| format!("Cannot keep the phone notice: {e}");
    fs::create_dir_all(dir).map_err(refused)?;
    // written beside, then renamed, so a half written file never holds the topic
    let tmp = dir.join(format!("{NOTICE_FILE}.tmp"));
    let body = json!({"address": address}).to_string() + "\n";
    crate::owner_only_file(&tmp).and_then(|mut f| f.write_all(body.as_bytes())).and_then(|_| fs::rename(&tmp, dir.join(NOTICE_FILE))).map_err(refused)
}

#[derive(serde::Deserialize)]
pub struct NoticeReq {
    address: String,
}

/// POST /phone/notice: keeps the address; an empty one switches the notice off
pub async fn set_notice(State(app): State<Arc<App>>, headers: HeaderMap, Json(req): Json<NoticeReq>) -> Response {
    set_notice_at(&crate::agent::config_dir(), &app, &headers, &req.address)
}

fn set_notice_at(dir: &Path, app: &App, headers: &HeaderMap, address: &str) -> Response {
    if let Err(r) = board::guard(app, headers) {
        return r.into_response();
    }
    match save_notice(dir, address.trim()) {
        Ok(()) => Json(notice_status(dir)).into_response(),
        Err(e) => fail(StatusCode::BAD_REQUEST, e),
    }
}

/// what the test notice says: no agent, no project, nothing from a card
const TEST_NOTICE: &str = "This is a test notice from hi.ai";

/// POST /phone/notice/test: sends the test text to the saved address now and says whether it went through
pub async fn test_notice(State(app): State<Arc<App>>, headers: HeaderMap) -> Response {
    test_notice_at(&crate::agent::config_dir(), &app, &headers).await
}

async fn test_notice_at(dir: &Path, app: &App, headers: &HeaderMap) -> Response {
    if let Err(r) = board::guard(app, headers) {
        return r.into_response();
    }
    let Some(address) = notice_address(dir) else { return fail(StatusCode::BAD_REQUEST, "No notice address is saved yet.") };
    match post_notice(&address, TEST_NOTICE.into()).await {
        Ok(()) => Json(json!({"sent": true})).into_response(),
        Err(e) => fail(StatusCode::BAD_GATEWAY, format!("The test notice was not sent: {e}.")),
    }
}

/// the text of the phone notice: who waits, and the project when the card has one; a card's own text never goes out
pub(crate) fn notice_text(who: &str, project: Option<&str>) -> String {
    match project {
        Some(name) => format!("{who} waits for you in {name}"),
        None => format!("{who} waits for you"),
    }
}

/// one POST: the title in a header, the text as the body. Errors leave out the address, so the topic stays out of the log.
async fn post_notice(address: &str, text: String) -> Result<(), String> {
    let client = reqwest::Client::builder().no_proxy().redirect(reqwest::redirect::Policy::none()).timeout(NOTICE_TIMEOUT).build().map_err(|e| e.without_url().to_string())?;
    let sent = client.post(address).header("Title", "hi.ai").body(text).send().await.map_err(|e| e.without_url().to_string())?;
    if sent.status().is_success() {
        Ok(())
    } else {
        Err(format!("the server answered {}", sent.status()))
    }
}

/// sends on its own thread, so the board never waits for the network; a failure only goes to the log
pub(crate) fn send_notice_in_thread(address: String, text: String) {
    std::thread::spawn(move || {
        let sent = tokio::runtime::Builder::new_current_thread().enable_all().build().map_err(|e| e.to_string()).and_then(|rt| rt.block_on(post_notice(&address, text)));
        if let Err(e) = sent {
            eprintln!("hi.ai: the phone notice was not sent: {e}");
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::routing::post;
    use std::io::Read;

    #[tokio::test]
    async fn the_link_is_there_only_while_a_pairing_is_open() {
        let d = crate::agent::tests::tmp("phone-link");
        let app = Arc::new(crate::tests::test_app(serde_json::from_str(crate::DEFAULT_GRAPH).unwrap(), crate::agent::Files { config: d.join("agents.json"), log: d.join("log.jsonl") }));
        let body = |r: Response| async move { serde_json::from_slice::<Value>(&axum::body::to_bytes(r.into_body(), 1 << 14).await.unwrap()).unwrap() };
        let got = link(State(app.clone()), HeaderMap::new()).await;
        assert_eq!(got.status(), StatusCode::OK);
        assert_eq!(body(got).await, json!({"link": null}), "off: no link");
        {
            let mut l = app.phone.link.lock().unwrap();
            l.addr = Some("100.64.0.1:3000".into());
            l.pair = Some(("example-token".into(), Instant::now()));
        }
        assert_eq!(body(link(State(app.clone()), HeaderMap::new()).await).await, json!({"link": "http://100.64.0.1:3000/pair/example-token"}));
        let foreign = HeaderMap::from_iter([(header::ORIGIN, HeaderValue::from_static("http://evil.example"))]);
        assert_eq!(link(State(app.clone()), foreign).await.status(), StatusCode::FORBIDDEN, "another page cannot read it");
        let fixture: Value = serde_json::from_str(include_str!("../tests/fixtures/contracts/phone/link.json")).unwrap();
        assert_eq!(fixture.as_object().unwrap().keys().collect::<Vec<_>>(), ["link"], "the fixture has the contract's one field");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[tokio::test]
    async fn the_phone_status_never_holds_the_link() {
        let d = crate::agent::tests::tmp("phone-status");
        let app = Arc::new(crate::tests::test_app(serde_json::from_str(crate::DEFAULT_GRAPH).unwrap(), crate::agent::Files { config: d.join("agents.json"), log: d.join("log.jsonl") }));
        let body = |r: Response| async move { serde_json::from_slice::<Value>(&axum::body::to_bytes(r.into_body(), 1 << 14).await.unwrap()).unwrap() };
        assert!(body(state(State(app.clone()), HeaderMap::new()).await).await.get("link").is_none(), "off: no link field");
        {
            let mut l = app.phone.link.lock().unwrap();
            l.addr = Some("100.64.0.1:3000".into());
            l.pair = Some(("example-token".into(), Instant::now()));
        }
        let open = body(state(State(app.clone()), HeaderMap::new()).await).await;
        assert!(open.get("link").is_none() && open["on"] == json!(true), "open pairing: still no link field");
        assert_eq!(body(link(State(app.clone()), HeaderMap::new()).await).await["link"], "http://100.64.0.1:3000/pair/example-token");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn the_mesh_address_is_found_and_other_addresses_are_skipped() {
        let v = json!([
            {"ifname": "lo", "addr_info": [{"local": "127.0.0.1"}]},
            {"ifname": "nic0", "addr_info": [{"local": "192.168.1.10"}, {"local": "100.200.1.1"}]},
            {"ifname": "mesh0", "addr_info": [{"local": "100.100.7.9"}]}
        ]);
        assert_eq!(pick(&v).as_deref(), Some("100.100.7.9"));
        assert_eq!(pick(&json!([{"ifname": "lo", "addr_info": [{"local": "127.0.0.1"}]}])), None);
        assert!(same("abc", "abc") && !same("abc", "abd") && !same("abc", "ab"));
        assert!(allowed("/board") && allowed("/term/c1/ws") && allowed("/files"));
        assert!(allowed("/voice/text") && !allowed("/voice/start") && !allowed("/voice/choose"));
        assert!(!allowed("/phone/on") && !allowed("/phone/control") && !allowed("/quit") && !allowed("/setup") && !allowed("/") && !allowed("/brain"));
        for id in crate::look::ids() {
            assert!(allowed(&format!("/logo-{id}.svg")));
        }
        assert!(!allowed("/logo.svg") && !allowed("/logo-nope.svg"));
        assert!(allowed("/designs.json") && allowed("/lines.json") && allowed("/look") && allowed("/icon-ai-rust.svg") && !allowed("/icon-ai-nope.svg"));
        let mut h = HeaderMap::new();
        h.insert(header::COOKIE, "a=1; hiai_phone=xyz; hiai_phonex=no".parse().unwrap());
        assert_eq!(cookie(&h, COOKIE).as_deref(), Some("xyz"));
    }

    #[test]
    fn each_mesh_tool_is_read_by_its_own_answer() {
        assert_eq!(tailscale_mesh(r#"{"BackendState":"Running","Self":{"HostName":"device-a"}}"#), Some(Mesh { name: "Tailscale", connected: true, device: Some("device-a".into()) }));
        assert_eq!(tailscale_mesh(r#"{"BackendState":"Stopped","Self":{}}"#), Some(Mesh { name: "Tailscale", connected: false, device: None }));
        assert_eq!(zerotier_mesh("200 info 8056c2e21c 1.12.2 ONLINE\n"), Some(Mesh { name: "ZeroTier", connected: true, device: Some("8056c2e21c".into()) }));
        assert_eq!(zerotier_mesh("200 info 8056c2e21c 1.12.2 OFFLINE"), Some(Mesh { name: "ZeroTier", connected: false, device: Some("8056c2e21c".into()) }));
        assert_eq!(zerotier_mesh("500 nope"), None);
        assert_eq!(tailscale_mesh("not json"), None);
    }

    /// fake tools on a temp PATH: one answers, one sleeps past the wait, one is missing
    #[cfg(unix)]
    #[test]
    fn the_mesh_tools_are_probed_on_a_temp_path() {
        use std::os::unix::fs::PermissionsExt;
        let d = crate::agent::tests::tmp("phone-mesh");
        let bin = d.join("bin");
        fs::create_dir_all(&bin).unwrap();
        let fake = |name: &str, body: &str| {
            let p = bin.join(name);
            fs::write(&p, format!("#!/bin/sh\n{body}\n")).unwrap();
            fs::set_permissions(&p, fs::Permissions::from_mode(0o755)).unwrap();
        };
        let path = bin.as_os_str();
        assert_eq!(probe_tools(path, Duration::from_secs(1)), None, "no tool installed");
        fake("tailscale", r#"echo '{"BackendState":"Stopped"}'"#);
        fake("zerotier-cli", r#"echo "200 info 8056c2e21c 1.12.2 ONLINE""#);
        let got = probe_tools(path, Duration::from_secs(1)).unwrap();
        assert_eq!((got.name, got.connected), ("ZeroTier", true), "the connected tool wins over the installed one");
        fake("zerotier-cli", "sleep 5");
        assert!(probe_output(path, "zerotier-cli", &["info"], Duration::from_millis(300)).is_none(), "a slow tool counts as not answering");
        fake("tailscale", "exit 1");
        assert!(probe_tools(path, Duration::from_millis(300)).is_none(), "a failing tool and a slow tool leave no mesh");
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn phone_can_type_requires_active_link_and_control() {
        let p = Phone::default();
        assert!(!p.can_type());
        {
            p.link.lock().unwrap().control = true;
        }
        assert!(!p.can_type());
        {
            p.link.lock().unwrap().addr = Some("100.64.0.1:8650".into());
        }
        assert!(p.can_type());
        p.link.lock().unwrap().control = false;
        assert!(!p.can_type());
    }

    #[test]
    fn qr_and_paired_page_use_the_picked_design_colours() {
        let rust = crate::look::colours_for("rust");
        let svg = qr_svg("http://100.64.0.1:8650/pair/x", &rust).unwrap();
        assert!(svg.contains(&rust.ground) && svg.contains(&rust.ink));
        let page = paired_page(&rust);
        assert!(page.contains(&rust.ground) && page.contains(&rust.ink));
        let picked = crate::look::colours();
        let picked_svg = qr_svg("http://100.64.0.1:8650/pair/x", &picked).unwrap();
        assert!(picked_svg.contains(&picked.ground) && picked_svg.contains(&picked.ink));
    }

    #[test]
    fn the_notice_text_has_the_person_and_the_project_only() {
        assert_eq!(notice_text("model-a", None), "model-a waits for you");
        assert_eq!(notice_text("model-a", Some("shop")), "model-a waits for you in shop");
    }

    #[test]
    fn the_notice_address_is_https_or_http_to_this_computer_or_a_private_network() {
        for ok in ["https://push.example.org/topic-x", "http://127.0.0.1:8099/topic-x", "http://localhost:8099/x", "http://10.0.0.1/x", "http://[::1]:8099/x"] {
            assert!(check_notice_address(ok).is_ok(), "{ok}");
        }
        for bad in ["http://push.example.org/topic-x", "http://93.184.216.34/x", "ftp://push.example.org/x", "https//push.example.org"] {
            assert_eq!(check_notice_address(bad), Err(NOTICE_REFUSED.into()), "{bad}");
        }
    }

    #[test]
    fn the_notice_status_shows_only_the_host_and_an_empty_address_clears_it() {
        let d = crate::agent::tests::tmp("phone-notice");
        assert_eq!(notice_status(&d), json!({"set": false, "host": null}));
        save_notice(&d, "https://push.example.org/secret-topic-path").unwrap();
        assert_eq!(notice_status(&d), json!({"set": true, "host": "push.example.org"}));
        assert!(!notice_status(&d).to_string().contains("secret-topic-path"), "the topic never reaches a page");
        assert!(save_notice(&d, "http://93.184.216.34/secret").is_err());
        assert_eq!(notice_address(&d).as_deref(), Some("https://push.example.org/secret-topic-path"), "a refused address keeps the old one");
        save_notice(&d, "").unwrap();
        assert_eq!(notice_status(&d), json!({"set": false, "host": null}));
        let _ = std::fs::remove_dir_all(&d);
    }

    /// reads one request: the head, then as many bytes of body as its Content-Length says
    fn read_post(s: &mut std::net::TcpStream) -> String {
        let mut raw = Vec::new();
        let mut buf = [0u8; 1024];
        loop {
            let n = s.read(&mut buf).unwrap();
            raw.extend_from_slice(&buf[..n]);
            let text = String::from_utf8_lossy(&raw).to_string();
            if let Some((head, body)) = text.split_once("\r\n\r\n") {
                let len = head.lines().find_map(|l| l.to_ascii_lowercase().strip_prefix("content-length:").map(|v| v.trim().parse::<usize>().unwrap())).unwrap_or(0);
                if body.len() >= len {
                    return text;
                }
            }
            if n == 0 {
                return text;
            }
        }
    }

    #[tokio::test]
    async fn the_notice_posts_the_title_and_the_text_to_the_address() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = std::thread::spawn(move || {
            let (mut s, _) = listener.accept().unwrap();
            let got = read_post(&mut s);
            s.write_all(b"HTTP/1.1 204 No Content\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").unwrap();
            got
        });
        post_notice(&format!("http://127.0.0.1:{port}/topic-x"), notice_text("model-a", Some("shop"))).await.unwrap();
        let got = server.join().unwrap();
        assert!(got.starts_with("POST /topic-x "), "{got}");
        assert!(got.to_ascii_lowercase().contains("\r\ntitle: hi.ai\r\n"), "{got}");
        assert_eq!(got.split_once("\r\n\r\n").unwrap().1, "model-a waits for you in shop");
    }

    #[tokio::test]
    async fn a_silent_address_gives_up_after_the_timeout() {
        // the port takes the connection and never answers
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let started = Instant::now();
        assert!(post_notice(&format!("http://127.0.0.1:{}/x", listener.local_addr().unwrap().port()), "x".into()).await.is_err());
        assert!(started.elapsed() < NOTICE_TIMEOUT + Duration::from_secs(3));
    }

    #[tokio::test]
    async fn the_notice_is_saved_tested_and_removed_over_real_http() {
        let dir = crate::agent::tests::tmp("phone-notice-http");
        // the stand-in notice service: answers the first POST 204 and the second 503
        let service = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let service_addr = service.local_addr().unwrap().to_string();
        let seen = std::thread::spawn(move || {
            let mut got = Vec::new();
            for code in ["204 No Content", "503 Service Unavailable"] {
                let (mut s, _) = service.accept().unwrap();
                got.push(read_post(&mut s));
                s.write_all(format!("HTTP/1.1 {code}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").as_bytes()).unwrap();
            }
            got
        });
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap().to_string();
        let mut app = crate::tests::test_app(serde_json::from_str(crate::DEFAULT_GRAPH).unwrap(), crate::agent::Files { config: "/nonexistent/agents.json".into(), log: "/nonexistent/log".into() });
        app.board = Arc::new(board::Board::load(dir.join("board.json"), &addr));
        let app = Arc::new(app);
        let (d1, a1, d2, a2) = (dir.clone(), app.clone(), dir.clone(), app.clone());
        let router = Router::new()
            .route("/phone/notice", post(move |h: HeaderMap, Json(r): Json<NoticeReq>| async move { set_notice_at(&d1, &a1, &h, &r.address) }))
            .route("/phone/notice/test", post(move |h: HeaderMap| async move { test_notice_at(&d2, &a2, &h).await }));
        tokio::spawn(async move { axum::serve(listener, router).await });
        let client = reqwest::Client::builder().no_proxy().build().unwrap();
        let send = |path: &str, origin: Option<&str>, body: Value| {
            let mut r = client.post(format!("http://{addr}{path}")).json(&body);
            if let Some(o) = origin {
                r = r.header("Origin", o);
            }
            r.send()
        };
        let own = format!("http://{addr}");
        let save = |a: &str| send("/phone/notice", Some(&own), json!({"address": a}));

        assert_eq!(save("http://93.184.216.34/x").await.unwrap().status(), 400, "a public http address is refused");
        let refused: Value = save("ftp://example.org/x").await.unwrap().json().await.unwrap();
        assert_eq!(refused["error"], NOTICE_REFUSED);
        assert_eq!(send("/phone/notice", Some("http://evil.example"), json!({"address": "https://push.example.org/t"})).await.unwrap().status(), 403, "a page that is not hi.ai cannot save");
        assert_eq!(send("/phone/notice", None, json!({"address": "https://push.example.org/t"})).await.unwrap().status(), 403);
        assert!(notice_address(&dir).is_none(), "nothing was kept so far");
        assert_eq!(send("/phone/notice/test", Some(&own), json!({})).await.unwrap().status(), 400, "no address, no test");

        let kept: Value = save(&format!("http://{service_addr}/secret-topic")).await.unwrap().json().await.unwrap();
        assert_eq!(kept, json!({"set": true, "host": "127.0.0.1"}));
        assert_eq!(send("/phone/notice/test", Some("http://evil.example"), json!({})).await.unwrap().status(), 403);
        let ok: Value = send("/phone/notice/test", Some(&own), json!({})).await.unwrap().json().await.unwrap();
        assert_eq!(ok, json!({"sent": true}));
        let down = send("/phone/notice/test", Some(&own), json!({})).await.unwrap();
        assert_eq!(down.status(), 502);
        let msg = down.text().await.unwrap();
        assert!(msg.contains("503") && !msg.contains("secret-topic"), "{msg}");

        let seen = seen.join().unwrap();
        assert!(seen[0].starts_with("POST /secret-topic "), "{}", seen[0]);
        assert_eq!(seen[0].split_once("\r\n\r\n").unwrap().1, TEST_NOTICE);

        let gone: Value = save("").await.unwrap().json().await.unwrap();
        assert_eq!(gone, json!({"set": false, "host": null}));
        assert_eq!(send("/phone/notice/test", Some(&own), json!({})).await.unwrap().status(), 400);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
