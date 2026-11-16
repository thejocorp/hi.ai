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
    net::Ipv4Addr,
    sync::{Arc, Mutex, OnceLock},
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

fn status(app: &App) -> Value {
    let l = app.phone.link.lock().unwrap();
    let link = match (&l.addr, &l.pair) {
        (Some(a), Some((t, made))) if made.elapsed() < PAIR_FOR => Some(format!("http://{a}/pair/{t}")),
        _ => None,
    };
    json!({"on": l.addr.is_some(), "addr": l.addr, "link": link, "phones": l.phones.len(), "idle_minutes": IDLE.as_secs() / 60, "control": l.control})
}

pub async fn state(State(app): State<Arc<App>>, headers: HeaderMap) -> Response {
    if let Err(r) = board::guard_read(&app, &headers) {
        return r.into_response();
    }
    Json(status(&app)).into_response()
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
    let Some(link) = status(&app)["link"].as_str().map(String::from) else { return fail(StatusCode::NOT_FOUND, "There is no pairing link. Switch the phone link on.") };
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

#[cfg(test)]
mod tests {
    use super::*;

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
}
