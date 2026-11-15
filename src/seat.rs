//! The browser seat (step S20): one profile of the person's default browser (Chromium family) that the person signs into by hand. hi.ai types a prompt into a site's
//! box and never presses send, because fully automatic use of a consumer AI site can break its terms; the person does.
//! The finished answer goes to the report checker. hi.ai never reads, keeps or logs a password or cookie.
//! DevTools client: tungstenite's blocking client is already in the tree through axum's ws, so one browser socket with
//! flat sessions costs no new crate and no hand written handshake.

use crate::{
    agent::{state_dir, Files},
    board, calls, report, App,
};
use axum::{
    extract::State,
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    fs,
    net::{SocketAddr, TcpStream},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{Arc, Mutex, OnceLock},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use tungstenite::{Message, WebSocket};

const POLL: Duration = Duration::from_secs(1);
/// polls with the same answer and nothing busy before the answer counts as finished
const STABLE: u32 = 3;
pub const MAX_WAIT: Duration = Duration::from_secs(20 * 60);
const BOX_WAIT: Duration = Duration::from_secs(30);
pub const MAX_PROMPT_CHARS: usize = 20_000;
/// Chromium writes the port it picked and the browser socket path here, inside the profile
const PORT_FILE: &str = "DevToolsActivePort";

// shortcut: these selectors were not read from the live site, since that needs a sign in or automation its terms may forbid; the person fixes them in seat-sites.json, upgrade after the first real round trip
const SITES: &str = r##"[
  {"id": "perplexity", "name": "Perplexity", "url": "https://www.perplexity.ai/", "ask": "https://www.perplexity.ai/search?q={q}",
   "prompt": ["#ask-input", "textarea[placeholder]", "div[contenteditable='true'][role='textbox']", "div[contenteditable='true']", "textarea"],
   "answer": ["div[id^='markdown-content'] .prose", "div[id^='markdown-content']", ".prose"],
   "busy": ["button[aria-label*='Stop']", "button[data-testid*='stop']"],
   "sources": []},
  {"id": "page", "name": "Any page", "url": "", "prompt": [], "answer": ["main article", "article", "main", "body"], "busy": [], "sources": []}
]"##;

#[derive(Deserialize, Serialize, Clone, Debug, PartialEq)]
pub struct Site {
    pub id: String,
    pub name: String,
    /// the start page; empty for "any page", where the person goes wherever they like
    #[serde(default)]
    pub url: String,
    /// the site's own address that starts a question in any browser, with {q} for the prompt (its search link)
    #[serde(default)]
    pub ask: String,
    /// CSS selectors for the prompt box, tried in order; none means hi.ai does not fill on this site
    #[serde(default)]
    pub prompt: Vec<String>,
    /// selectors for answer blocks, tried in order; the last block on the page is the answer
    pub answer: Vec<String>,
    /// selectors that match only while the site is still writing, such as a stop button
    #[serde(default)]
    pub busy: Vec<String>,
    /// selectors for source links outside the answer block
    #[serde(default)]
    pub sources: Vec<String>,
}

fn check_sites(v: Vec<Site>) -> Result<Vec<Site>, String> {
    if v.is_empty() {
        return Err("the list is empty".into());
    }
    for (i, s) in v.iter().enumerate() {
        if s.id.is_empty() || !s.id.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-') {
            return Err(format!("site {} needs an id of letters, digits and - only", i + 1));
        }
        if v[..i].iter().any(|o| o.id == s.id) {
            return Err(format!("the id {} is there twice", s.id));
        }
        if !(s.url.is_empty() || s.url.starts_with("https://") || s.url.starts_with("http://")) {
            return Err(format!("{}: the url must start with https://", s.id));
        }
        if s.answer.is_empty() {
            return Err(format!("{}: answer needs at least one selector", s.id));
        }
        if !s.prompt.is_empty() && s.url.is_empty() {
            return Err(format!("{}: a site with a prompt box needs a url", s.id));
        }
    }
    Ok(v)
}

/// The person's seat-sites.json when it exists, else the built in list. A broken file falls back and says why.
pub fn load_sites(path: &Path) -> (Vec<Site>, Option<String>) {
    let builtin = || check_sites(serde_json::from_str(SITES).expect("the built in sites parse")).expect("the built in sites are valid");
    match fs::read_to_string(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => (builtin(), None),
        Err(e) => (builtin(), Some(format!("{} could not be read ({e}), so the built in list is used.", path.display()))),
        Ok(t) => match serde_json::from_str(&t).map_err(|e| e.to_string()).and_then(check_sites) {
            Ok(v) => (v, None),
            Err(e) => (builtin(), Some(format!("{} is not valid ({e}), so the built in list is used.", path.display()))),
        },
    }
}

pub fn sites_path(files: &Files) -> PathBuf {
    files.config.with_file_name("seat-sites.json")
}

/// the seat profile, apart from the app window's profile and the person's own browser
pub fn profile() -> PathBuf {
    crate::desktop::data_home().join("hi.ai/seat")
}

fn answers() -> PathBuf {
    state_dir().join("seat")
}

// ---------- DevTools ----------

fn port_file(text: &str) -> Option<(u16, String)> {
    let mut l = text.lines();
    let port: u16 = l.next()?.trim().parse().ok().filter(|p| *p > 0)?;
    let path = l.next()?.trim();
    let ok = path.starts_with("/devtools/browser/") && path.len() < 120 && path.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'/' || c == b'-');
    ok.then(|| (port, path.to_string()))
}

pub struct Cdp {
    ws: WebSocket<TcpStream>,
    id: u64,
}

impl Cdp {
    fn connect(port: u16, path: &str) -> Result<Cdp, String> {
        let s = TcpStream::connect_timeout(&SocketAddr::from(([127, 0, 0, 1], port)), Duration::from_secs(2)).map_err(|e| format!("The seat does not answer on its port: {e}"))?;
        // a page that never answers must not hang a request forever
        s.set_read_timeout(Some(Duration::from_secs(30))).map_err(|e| e.to_string())?;
        let (ws, _) = tungstenite::client(format!("ws://127.0.0.1:{port}{path}"), s).map_err(|e| format!("The seat refused the DevTools connection: {e}"))?;
        Ok(Cdp { ws, id: 0 })
    }

    /// one command and its result; events that arrive in between are skipped
    fn call(&mut self, session: Option<&str>, method: &str, params: Value) -> Result<Value, String> {
        self.id += 1;
        let mut msg = json!({"id": self.id, "method": method, "params": params});
        if let Some(s) = session {
            msg["sessionId"] = json!(s);
        }
        self.ws.send(Message::text(msg.to_string())).map_err(|e| format!("The seat stopped answering ({method}): {e}"))?;
        loop {
            let m = self.ws.read().map_err(|e| format!("The seat stopped answering ({method}): {e}"))?;
            let Message::Text(t) = m else { continue };
            let v: Value = serde_json::from_str(t.as_str()).unwrap_or_default();
            if v["id"] == self.id {
                return match v.get("error") {
                    Some(e) => Err(format!("{method}: {}", e["message"].as_str().unwrap_or("error"))),
                    None => Ok(v["result"].clone()),
                };
            }
        }
    }

    fn attach(&mut self, target: &str) -> Result<String, String> {
        let r = self.call(None, "Target.attachToTarget", json!({"targetId": target, "flatten": true}))?;
        r["sessionId"].as_str().map(String::from).ok_or_else(|| "The seat gave no session for the tab.".into())
    }

    fn eval(&mut self, session: &str, js: &str) -> Result<Value, String> {
        let r = self.call(Some(session), "Runtime.evaluate", json!({"expression": js, "returnByValue": true}))?;
        match r.get("exceptionDetails") {
            Some(e) => Err(format!("The page script failed: {}", e["exception"]["description"].as_str().or(e["text"].as_str()).unwrap_or("unknown error"))),
            None => Ok(r["result"]["value"].clone()),
        }
    }
}

fn host(url: &str) -> String {
    let h = url.split_once("://").map_or("", |(_, r)| r).split(['/', '?', '#']).next().unwrap_or("").to_ascii_lowercase();
    h.strip_prefix("www.").map(String::from).unwrap_or(h)
}

/// page tabs on a host; an empty host means any web page
fn pages(c: &mut Cdp, want: &str) -> Result<Vec<String>, String> {
    let r = c.call(None, "Target.getTargets", json!({}))?;
    let web = |u: &str| u.starts_with("http://") || u.starts_with("https://");
    Ok(r["targetInfos"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|t| t["type"] == "page")
        .filter(|t| t["url"].as_str().is_some_and(|u| if want.is_empty() { web(u) } else { host(u) == want }))
        .filter_map(|t| t["targetId"].as_str().map(String::from))
        .collect())
}

pub struct Seat {
    port: u16,
    path: String,
}

impl Seat {
    fn connect(&self) -> Result<Cdp, String> {
        Cdp::connect(self.port, &self.path)
    }
}

/// the seat that runs on this profile, when its port answers
pub fn running(dir: &Path) -> Option<Seat> {
    let (port, path) = port_file(&fs::read_to_string(dir.join(PORT_FILE)).ok()?)?;
    let seat = Seat { port, path };
    seat.connect().ok().map(|_| seat)
}

fn seat_cmd(browser: &[String], dir: &Path, url: &str) -> Command {
    let mut c = Command::new(&browser[0]);
    c.args(&browser[1..]);
    // port 0: Chromium picks a free port itself and writes it into the profile, so no other program can race for it
    c.arg(format!("--user-data-dir={}", dir.display())).args([
        "--remote-debugging-port=0",
        "--remote-debugging-address=127.0.0.1",
        "--class=hi-ai-seat",
        "--no-first-run",
        "--no-default-browser-check",
    ]);
    if !url.is_empty() {
        c.arg(url);
    }
    c
}

/// starts Chromium on the seat profile and returns its process id
fn launch(browser: &[String], dir: &Path, url: &str) -> Result<u32, String> {
    // only the owner may read the profile: it holds the sign ins and the DevTools port file. On Windows a folder under
    // the user's profile already inherits an access list for that user, the administrators and the system only.
    #[cfg(unix)]
    let made = {
        use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
        fs::DirBuilder::new().recursive(true).mode(0o700).create(dir).and_then(|_| fs::set_permissions(dir, fs::Permissions::from_mode(0o700)))
    };
    #[cfg(not(unix))]
    let made = fs::create_dir_all(dir);
    made.map_err(|e| format!("Cannot make the seat profile {}: {e}", dir.display()))?;
    // a port file left by a crash points at nothing
    let _ = fs::remove_file(dir.join(PORT_FILE));
    let mut child = crate::desktop::detached(seat_cmd(browser, dir, url)).stdout(Stdio::null()).stderr(Stdio::null()).spawn().map_err(|e| format!("Cannot start {}: {e}", browser[0]))?;
    let pid = child.id();
    // the seat outlives this request; a waiting thread keeps it from staying a zombie when it closes
    std::thread::spawn(move || child.wait());
    Ok(pid)
}

fn wait_open(dir: &Path, limit: Duration) -> Result<Seat, String> {
    let end = Instant::now() + limit;
    while Instant::now() < end {
        if let Some(s) = running(dir) {
            return Ok(s);
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    Err("The seat window did not open its DevTools port. Close every seat window, then press Open seat again.".into())
}

/// Raises the seat when it runs, with a tab on the site, else starts it.
pub fn open(dir: &Path, url: &str) -> Result<Seat, String> {
    if let Some(seat) = running(dir) {
        let mut c = seat.connect()?;
        let id = match pages(&mut c, &host(url))?.into_iter().next() {
            Some(id) => id,
            None if url.is_empty() => return Ok(seat),
            None => c.call(None, "Target.createTarget", json!({"url": url}))?["targetId"].as_str().unwrap_or_default().to_string(),
        };
        c.call(None, "Target.activateTarget", json!({"targetId": id}))?;
        return Ok(seat);
    }
    let b = crate::browsers::current().0?;
    launch(&b.argv, dir, url)?;
    wait_open(dir, Duration::from_secs(20))
}

// ---------- one round ----------

const FIND_BOX: &str = r#"(sels => {
  for (let i = 0; i < sels.length; i++) {
    let e;
    try { e = document.querySelector(sels[i]); } catch { throw new Error('The selector ' + sels[i] + ' is not valid CSS.'); }
    if (!e) continue;
    e.focus();
    if (e.isContentEditable) { const r = document.createRange(); r.selectNodeContents(e); const s = getSelection(); s.removeAllRanges(); s.addRange(r); }
    else if (e.select) e.select();
    return i;
  }
  return -1;
})"#;

const BOX_TEXT: &str = "(sel => { const e = document.querySelector(sel); return e ? String(e.value ?? e.innerText ?? '') : ''; })";

const SNAP: &str = r#"((answer, busy, sources) => {
  const all = s => { try { return Array.from(document.querySelectorAll(s)); } catch { throw new Error('The selector ' + s + ' is not valid CSS.'); } };
  let matched = -1, list = [];
  for (let i = 0; i < answer.length && matched < 0; i++) { list = all(answer[i]); if (list.length) matched = i; }
  const last = list[list.length - 1];
  let links = [];
  for (const s of sources) { links = all(s).filter(a => /^https?:/.test(a.href || '')).map(a => [a.href, (a.innerText || a.textContent || '').trim()]); if (links.length) break; }
  return { matched, count: list.length, html: last ? last.innerHTML : '', busy: busy.some(s => all(s).length > 0), sources: links, url: location.href };
})"#;

#[derive(Deserialize, Default, Debug, Clone)]
struct Snap {
    matched: i64,
    count: usize,
    html: String,
    busy: bool,
    sources: Vec<(String, String)>,
    url: String,
}

struct Tab {
    cdp: Cdp,
    session: String,
}

impl Tab {
    /// the seat's tab for a site, the visible one first; a new tab can take a moment to show its address
    fn find(seat: &Seat, site: &Site) -> Result<Tab, String> {
        let mut cdp = seat.connect()?;
        for _ in 0..6 {
            let mut first = None;
            for id in pages(&mut cdp, &host(&site.url))? {
                let session = cdp.attach(&id)?;
                if cdp.eval(&session, "document.visibilityState").is_ok_and(|v| v == "visible") {
                    first = Some((id, session));
                    break;
                }
                first.get_or_insert((id, session));
            }
            if let Some((id, session)) = first {
                cdp.call(None, "Target.activateTarget", json!({"targetId": id}))?;
                return Ok(Tab { cdp, session });
            }
            std::thread::sleep(Duration::from_millis(500));
        }
        Err(if site.url.is_empty() {
            "No web page is open in the seat. Open the page you want there, then press Take answer.".into()
        } else {
            format!("No {} tab is open in the seat. Press Open seat.", site.name)
        })
    }

    /// a page function called with JSON arguments, so no text from a site or the person is ever pasted into code
    fn run(&mut self, f: &str, args: Value) -> Result<Value, String> {
        self.cdp.eval(&self.session, &format!("({f})(...{args})"))
    }

    /// waits for the site's prompt box and types the prompt into it, then stops: hi.ai never presses send
    fn fill(&mut self, site: &Site, prompt: &str) -> Result<String, String> {
        let end = Instant::now() + BOX_WAIT;
        let i = loop {
            match self.run(FIND_BOX, json!([site.prompt])) {
                Ok(v) if v.as_u64().is_some() => break v.as_u64().unwrap_or(0) as usize,
                Err(e) if e.contains("not valid CSS") => return Err(e),
                // a page that is still loading has no box or no script context yet
                _ => {}
            }
            if Instant::now() > end {
                return Err(format!(
                    "No prompt box found on {}. hi.ai tried {}. Sign in first if the site asks, or fix \"prompt\" for {} in the sites file.",
                    site.name,
                    site.prompt.join(", "),
                    site.id
                ));
            }
            std::thread::sleep(Duration::from_millis(500));
        };
        self.cdp.call(Some(&self.session), "Input.insertText", json!({"text": prompt}))?;
        let shown = self.run(BOX_TEXT, json!([site.prompt[i]]))?;
        let squash = |s: &str| s.split_whitespace().collect::<Vec<_>>().join(" ");
        if !squash(shown.as_str().unwrap_or("")).contains(&squash(prompt)) {
            return Err(format!("The prompt box ({}) does not show the prompt after typing. The site may need another prompt selector in the sites file.", site.prompt[i]));
        }
        Ok(site.prompt[i].clone())
    }

    fn snap(&mut self, site: &Site) -> Result<Snap, String> {
        let v = self.run(SNAP, json!([site.answer, site.busy, site.sources]))?;
        serde_json::from_value(v).map_err(|e| format!("The page sent an odd answer: {e}"))
    }
}

#[derive(Default)]
struct Watch {
    before: (usize, String),
    last: String,
    same: u32,
}

impl Watch {
    fn new(s: &Snap) -> Watch {
        Watch { before: (s.count, s.html.clone()), ..Default::default() }
    }

    /// true once a new answer stands still for STABLE polls with nothing on the page saying busy
    fn finished(&mut self, s: &Snap) -> bool {
        let fresh = !s.html.trim().is_empty() && (s.count != self.before.0 || s.html != self.before.1);
        if !fresh || s.busy {
            self.same = 0;
            self.last.clear();
            return false;
        }
        if s.html == self.last {
            self.same += 1;
        } else {
            self.last = s.html.clone();
            self.same = 0;
        }
        self.same >= STABLE
    }
}

#[derive(PartialEq, Clone, Copy, Debug)]
pub enum Go {
    On,
    Take,
    Quit,
}

/// Fills the prompt when there is one, waits until the answer is finished or the person takes it, then reads it as
/// markdown with the number of its sources. None: a newer request replaced this one.
fn round(seat: &Seat, site: &Site, prompt: &str, wait: Duration, note: &dyn Fn(&'static str, String), poll: &dyn Fn() -> Go) -> Result<Option<(String, usize)>, String> {
    note(if prompt.is_empty() { "taking" } else { "filling" }, format!("Looking for the {} tab in the seat.", site.name));
    let mut tab = Tab::find(seat, site)?;
    if !prompt.is_empty() {
        let sel = tab.fill(site, prompt)?;
        note("waiting", format!("Filled the prompt box ({sel}). Press send in the seat window. hi.ai then waits for the finished answer."));
        let mut w = Watch::new(&tab.snap(site).unwrap_or_default());
        let end = Instant::now() + wait;
        loop {
            match poll() {
                Go::Quit => return Ok(None),
                Go::Take => {
                    note("taking", "Taking the answer now.".into());
                    break;
                }
                Go::On => {}
            }
            if Instant::now() > end {
                return Err(format!("No finished answer after {} minutes. Press Take answer when it is done.", wait.as_secs() / 60));
            }
            std::thread::sleep(POLL);
            // between two documents a page has no script context for a moment; the next poll reads it
            if tab.snap(site).is_ok_and(|s| w.finished(&s)) {
                note("taking", "The answer looks finished.".into());
                break;
            }
        }
    }
    let s = tab.snap(site)?;
    if s.matched < 0 {
        return Err(format!("No answer found on the page. hi.ai tried {}. Fix \"answer\" for {} in the sites file.", site.answer.join(", "), site.id));
    }
    if report::strip_html(&s.html).trim().is_empty() {
        return Err(format!("The answer block ({}) is empty.", site.answer[s.matched as usize]));
    }
    let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64);
    let (md, n) = to_markdown(&site.name, prompt, &s.url, &format!("{}Z", calls::iso(now)), &s.html, &s.sources);
    note(
        "taking",
        if n == 0 {
            "Took the answer, but it has no source links, so the checker can only list its claims as not checked.".into()
        } else {
            format!("Took the answer with {n} sources (answer selector {}).", site.answer[s.matched as usize])
        },
    );
    Ok(Some((md, n)))
}

// ---------- answer to markdown ----------

/// the value of one attribute in a start tag, quoted or not
fn attr(tag: &str, name: &str) -> Option<String> {
    let lower = tag.to_ascii_lowercase();
    let mut from = 0;
    while let Some(k) = lower[from..].find(name).map(|k| from + k) {
        from = k + name.len();
        let rest = lower[from..].trim_start();
        if !lower[..k].ends_with(|c: char| c.is_ascii_whitespace()) || !rest.starts_with('=') {
            continue;
        }
        let v = tag[tag.len() - rest.len() + 1..].trim_start();
        return Some(match v.chars().next() {
            Some(q @ ('"' | '\'')) => v[1..].split(q).next().unwrap_or("").to_string(),
            _ => v.split(|c: char| c.is_ascii_whitespace() || c == '>').next().unwrap_or("").to_string(),
        });
    }
    None
}

/// the last character a reader would see in some HTML, past closing tags
fn last_visible(h: &str) -> Option<char> {
    let mut s = h.trim_end();
    while s.ends_with('>') {
        match s.rfind('<') {
            Some(i) => s = s[..i].trim_end(),
            None => break,
        }
    }
    s.chars().last()
}

/// The answer as markdown: each web link becomes a numbered marker and its target a numbered source at the end, the
/// way the report checker reads citations. A short link right after a sentence is a citation chip, so only its number stays.
/// Relative links stay plain text: they point inside the site, not at a source.
pub fn to_markdown(site: &str, prompt: &str, page: &str, time: &str, html: &str, extra: &[(String, String)]) -> (String, usize) {
    // the checker cuts a URL at a bracket
    let clean = |u: &str| u.replace("&amp;", "&").replace('(', "%28").replace(')', "%29").replace(' ', "%20");
    let lower = html.to_ascii_lowercase();
    let mut srcs: Vec<(String, String)> = vec![];
    let (mut out, mut i) = (String::new(), 0);
    while let Some(s) = lower[i..].find("<a").map(|o| i + o) {
        if !lower[s + 2..].starts_with([' ', '\n', '\t', '>']) {
            out.push_str(&html[i..s + 2]);
            i = s + 2;
            continue;
        }
        let Some(gt) = lower[s..].find('>').map(|g| s + g) else { break };
        let Some(end) = lower[gt..].find("</a>").map(|c| gt + c) else { break };
        out.push_str(&html[i..s]);
        let inner = &html[gt + 1..end];
        match attr(&html[s..gt], "href").filter(|h| h.starts_with("http://") || h.starts_with("https://")) {
            Some(h) => {
                let (url, text) = (clean(&h), report::strip_html(inner).split_whitespace().collect::<Vec<_>>().join(" "));
                let n = match srcs.iter().position(|(u, _)| *u == url) {
                    Some(k) => k + 1,
                    None => {
                        srcs.push((url, text.clone()));
                        srcs.len()
                    }
                };
                let numeric = text.bytes().all(|c| c.is_ascii_digit() || c == b'[' || c == b']');
                let chip = text.split_whitespace().count() <= 3 && (numeric || last_visible(&out).is_some_and(|c| ".!?,;:)]".contains(c)));
                if chip {
                    out.push_str(&format!(" [{n}]"));
                } else {
                    out.push_str(&format!("{inner} [{n}]"));
                }
            }
            None => out.push_str(inner),
        }
        i = end + 4;
    }
    out.push_str(&html[i..]);
    for (u, t) in extra {
        let u = clean(u);
        if !srcs.iter().any(|(x, _)| *x == u) {
            srcs.push((u, t.clone()));
        }
    }
    let mut md = format!("# Seat answer\n\n```text\nsite: {site}\nprompt: {}\npage: {page}\ntaken: {time}\n```\n\n{}\n", prompt.replace("```", "'''"), report::strip_html(&out));
    if !srcs.is_empty() {
        md.push_str("\n## Sources\n\n");
        for (k, (u, t)) in srcs.iter().enumerate() {
            let t = if t.is_empty() { host(u) } else { t.replace(['[', ']'], "") };
            md.push_str(&format!("{}. [{t}]({u})\n", k + 1));
        }
    }
    (md, srcs.len())
}

fn save(dir: &Path, md: &str) -> Result<PathBuf, String> {
    let p = dir.join(format!("{}.md", report::new_id()));
    fs::create_dir_all(dir).and_then(|_| fs::write(&p, md)).map_err(|e| format!("Cannot save the answer to {}: {e}", p.display()))?;
    Ok(p)
}

// ---------- the page ----------

/// what the page shows of the current request; a newer request replaces it
#[derive(Serialize, Clone, Default)]
pub struct Job {
    gen: u64,
    site: String,
    /// filling, waiting, taking, done or failed
    phase: &'static str,
    lines: Vec<String>,
    error: Option<String>,
    answer: Option<String>,
    markdown: Option<String>,
    report: Option<String>,
    #[serde(skip)]
    take: bool,
}

fn job() -> &'static Mutex<Job> {
    static J: OnceLock<Mutex<Job>> = OnceLock::new();
    J.get_or_init(Default::default)
}

fn update(gen: u64, f: impl FnOnce(&mut Job)) {
    let mut j = job().lock().unwrap();
    if j.gen == gen {
        f(&mut j)
    }
}

#[derive(Deserialize)]
pub struct Req {
    #[serde(default)]
    site: String,
    #[serde(default)]
    prompt: String,
    /// the browser picked on the page, when the default cannot be used
    #[serde(default)]
    browser: String,
    /// a pasted answer
    #[serde(default)]
    text: String,
}

fn fail(code: StatusCode, e: impl Into<String>) -> Response {
    (code, Json(json!({"error": e.into()}))).into_response()
}

/// the site the page asked for; an empty id means the first one
fn site_of(files: &Files, id: &str) -> Result<Site, String> {
    let (sites, _) = load_sites(&sites_path(files));
    let found = if id.is_empty() { sites.first().cloned() } else { sites.into_iter().find(|s| s.id == id) };
    found.ok_or_else(|| format!("There is no site called {id}."))
}

// ---------- the way to research, and the sites of the browser way ----------

/// the three ways the Seat page offers; the page words them
pub const WAYS: [&str; 3] = ["browser", "key", "local"];

// shortcut: no site has a direct question address, since none could be confirmed at the site's own documentation, so hi.ai opens the start page and copies the question; the person writes {q} into an address, or a site gets one here once its own documentation shows the pattern
const WEB_SITES: &str = r#"[
  {"name": "Perplexity", "url": "https://www.perplexity.ai/"},
  {"name": "Gemini", "url": "https://gemini.google.com/"},
  {"name": "ChatGPT", "url": "https://chatgpt.com/"},
  {"name": "Claude", "url": "https://claude.ai/"}
]"#;

const MAX_WEB_SITES: usize = 12;
const MAX_NAME_CHARS: usize = 40;
const MAX_ADDRESS_CHARS: usize = 300;

/// a research site of the browser way: a name and an address. {q} in the address stands for the question.
#[derive(Deserialize, Serialize, Clone, Debug, PartialEq)]
pub struct WebSite {
    #[serde(default)]
    pub id: String,
    pub name: String,
    pub url: String,
}

pub fn way_path(files: &Files) -> PathBuf {
    files.config.with_file_name("research-way.json")
}

pub fn web_sites_path(files: &Files) -> PathBuf {
    files.config.with_file_name("research-sites.json")
}

/// the remembered way, when the file names one of the three
pub fn load_way(path: &Path) -> Option<String> {
    let v: Value = serde_json::from_slice(&fs::read(path).ok()?).ok()?;
    v["way"].as_str().filter(|w| WAYS.contains(w)).map(String::from)
}

/// writes a small JSON file through a temporary file, so a crash never leaves half of it
fn write_json(path: &Path, v: &Value) -> Result<(), String> {
    let tmp = path.with_extension("json.new");
    let put = || -> std::io::Result<()> {
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir)?;
        }
        fs::write(&tmp, format!("{}\n", serde_json::to_string_pretty(v).unwrap_or_default()))?;
        fs::rename(&tmp, path)
    };
    put().map_err(|e| {
        let _ = fs::remove_file(&tmp);
        format!("Cannot save {}: {e}", path.display())
    })
}

pub fn save_way(path: &Path, way: &str) -> Result<(), String> {
    if !WAYS.contains(&way) {
        return Err("Pick one of the three ways.".into());
    }
    write_json(path, &json!({"way": way}))
}

/// the id a name gets: lower case letters and digits joined by -
fn slug(name: &str) -> String {
    let s: String = name.to_lowercase().chars().map(|c| if c.is_alphanumeric() { c } else { '-' }).collect();
    let s = s.split('-').filter(|p| !p.is_empty()).collect::<Vec<_>>().join("-");
    if s.is_empty() {
        "site".into()
    } else {
        s
    }
}

/// the list a person saved, checked: names and addresses a page can use safely. Ids are made here, the page never sends them.
pub fn check_web_sites(list: Vec<WebSite>) -> Result<Vec<WebSite>, String> {
    if list.is_empty() || list.len() > MAX_WEB_SITES {
        return Err(format!("Keep 1 to {MAX_WEB_SITES} sites."));
    }
    let mut out: Vec<WebSite> = vec![];
    for (i, s) in list.into_iter().enumerate() {
        let (name, url) = (s.name.trim().to_string(), s.url.trim().to_string());
        let n = i + 1;
        if name.is_empty() || name.chars().count() > MAX_NAME_CHARS || name.chars().any(char::is_control) {
            return Err(format!("Site {n} needs a name of 1 to {MAX_NAME_CHARS} characters."));
        }
        if out.iter().any(|o| o.name.to_lowercase() == name.to_lowercase()) {
            return Err(format!("The name {name} is there twice."));
        }
        let rest = url.strip_prefix("https://").or_else(|| url.strip_prefix("http://"));
        let Some(rest) = rest else { return Err(format!("{name}: the address must start with https://")) };
        if url.chars().count() > MAX_ADDRESS_CHARS || url.chars().any(|c| c.is_whitespace() || c.is_control()) {
            return Err(format!("{name}: the address must be one line of at most {MAX_ADDRESS_CHARS} characters, with no spaces."));
        }
        // the question may ride in the path or the query, never in the host
        let host_end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
        let host = &rest[..host_end];
        if host.is_empty() || host.contains(['@', '{', '}']) {
            return Err(format!("{name}: the address needs a plain host name."));
        }
        if url.matches("{q}").count() > 1 || rest.replace("{q}", "").contains(['{', '}']) {
            return Err(format!("{name}: {{q}} may stand once in the address, and no other braces."));
        }
        let mut id = slug(&name);
        let base = id.clone();
        let mut k = 2;
        while out.iter().any(|o| o.id == id) {
            id = format!("{base}-{k}");
            k += 1;
        }
        out.push(WebSite { id, name, url });
    }
    Ok(out)
}

/// The person's research-sites.json when it is there and valid, else the built in list; a broken file falls back and says why.
pub fn load_web_sites(path: &Path) -> (Vec<WebSite>, Option<String>) {
    let builtin = || check_web_sites(serde_json::from_str(WEB_SITES).expect("the built in sites parse")).expect("the built in sites are valid");
    match fs::read_to_string(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => (builtin(), None),
        Err(e) => (builtin(), Some(format!("{} could not be read ({e}), so the built in list is used.", path.display()))),
        Ok(t) => match serde_json::from_str(&t).map_err(|e| e.to_string()).and_then(check_web_sites) {
            Ok(v) => (v, None),
            Err(e) => (builtin(), Some(format!("{} is not valid ({e}), so the built in list is used.", path.display()))),
        },
    }
}

/// "local" or "remote" for an agent that is a model server (`hi-ai ask --endpoint <address>`), None for any other agent
fn server_kind(a: &crate::agent::AgentCfg) -> Option<&'static str> {
    if a.command.get(1).map(String::as_str) != Some("ask") {
        return None;
    }
    let i = a.command.iter().position(|c| c == "--endpoint")?;
    let base = a.command.get(i + 1)?;
    Some(if board::on_this_computer(base) { "local" } else { "remote" })
}

/// what the two engine ways have to work with, as set up now: the model servers Setup added, the model that does the
/// stages and the web search, each by its real name. Nothing is guessed: an empty value means it is not set.
pub fn engine_view(cfg: Option<&crate::agent::Config>, searx: Option<String>) -> Value {
    let Some(c) = cfg else {
        return json!({"judge": "", "judge_kind": null, "search": searx.map(|u| format!("SearXNG at {u}")).unwrap_or_default(), "local": [], "remote": []});
    };
    let named = |kind: &str| c.agents.iter().filter(|a| server_kind(a) == Some(kind)).map(|a| a.name.clone()).collect::<Vec<_>>();
    let judge = if c.judge.is_empty() { c.idea.clone() } else { c.judge.clone() };
    let kind = c.agent(judge.split('/').next().unwrap_or("")).map(|a| server_kind(a).unwrap_or("agent"));
    let search = searx.map(|u| format!("SearXNG at {u}")).unwrap_or_else(|| c.search.clone());
    json!({"judge": judge, "judge_kind": kind, "search": search, "local": named("local"), "remote": named("remote")})
}

/// the site the paste names; no name means the person's own browser, an unknown name is refused
fn web_site_name(files: &Files, id: &str) -> Result<String, String> {
    if id.is_empty() {
        return Ok("my own browser".into());
    }
    let (sites, _) = load_web_sites(&web_sites_path(files));
    sites.into_iter().find(|s| s.id == id).map(|s| s.name).ok_or_else(|| format!("There is no site called {id}."))
}

#[derive(Deserialize)]
pub struct WayReq {
    #[serde(default)]
    way: String,
}

#[derive(Deserialize)]
pub struct SitesReq {
    #[serde(default)]
    sites: Vec<WebSite>,
}

pub async fn way_state(State(app): State<Arc<App>>, headers: HeaderMap) -> Response {
    if let Err(r) = board::guard_read(&app, &headers) {
        return r.into_response();
    }
    Json(json!({"way": load_way(&way_path(&app.files))})).into_response()
}

pub async fn way_route(State(app): State<Arc<App>>, headers: HeaderMap, Json(r): Json<WayReq>) -> Response {
    if let Err(r) = board::guard(&app, &headers) {
        return r.into_response();
    }
    match save_way(&way_path(&app.files), &r.way) {
        Ok(()) => Json(json!({"way": r.way})).into_response(),
        Err(e) => fail(StatusCode::BAD_REQUEST, e),
    }
}

/// saves the list of sites; an empty list removes the file, so the built in list is back
pub async fn web_sites_route(State(app): State<Arc<App>>, headers: HeaderMap, Json(r): Json<SitesReq>) -> Response {
    if let Err(r) = board::guard(&app, &headers) {
        return r.into_response();
    }
    let path = web_sites_path(&app.files);
    if r.sites.is_empty() {
        return match fs::remove_file(&path) {
            Ok(()) => Json(json!({"sites": load_web_sites(&path).0})).into_response(),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Json(json!({"sites": load_web_sites(&path).0})).into_response(),
            Err(e) => fail(StatusCode::INTERNAL_SERVER_ERROR, format!("Cannot remove {}: {e}", path.display())),
        };
    }
    let sites = match check_web_sites(r.sites) {
        Ok(v) => v,
        Err(e) => return fail(StatusCode::BAD_REQUEST, e),
    };
    match write_json(&path, &json!(sites.iter().map(|s| json!({"name": s.name, "url": s.url})).collect::<Vec<_>>())) {
        Ok(()) => Json(json!({"sites": sites})).into_response(),
        Err(e) => fail(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
}

/// the browser the seat would start, or why not, and the browsers the person may pick from
fn browser_json() -> Value {
    let (b, usable) = crate::browsers::current();
    json!({"ok": b.is_ok(), "name": b.as_ref().ok().map(|b| &b.name), "note": b.as_ref().err(), "choices": usable.iter().map(|b| &b.name).collect::<Vec<_>>()})
}

pub async fn state(State(app): State<Arc<App>>, headers: HeaderMap) -> Response {
    if let Err(r) = board::guard_read(&app, &headers) {
        return r.into_response();
    }
    let files = app.files.clone();
    let v = tokio::task::spawn_blocking(move || {
        let path = sites_path(&files);
        let (sites, note) = load_sites(&path);
        let (web, web_note) = load_web_sites(&web_sites_path(&files));
        let loaded = crate::agent::Config::load(&files.config);
        let cfg = loaded.as_ref().ok();
        json!({
            "way": load_way(&way_path(&files)),
            "web": web,
            "web_note": web_note,
            "engine": engine_view(cfg, crate::research::searx_url()),
            "config_error": loaded.as_ref().err(),
            "sites": sites,
            "file": path.display().to_string(),
            "note": note,
            "browser": browser_json(),
            "open": running(&profile()).is_some(),
            "job": job().lock().unwrap().clone(),
        })
    });
    match v.await {
        Ok(v) => Json(v).into_response(),
        Err(_) => fail(StatusCode::INTERNAL_SERVER_ERROR, "Reading the seat failed."),
    }
}

pub async fn open_route(State(app): State<Arc<App>>, headers: HeaderMap, Json(r): Json<Req>) -> Response {
    if let Err(r) = board::guard(&app, &headers) {
        return r.into_response();
    }
    let site = match site_of(&app.files, &r.site) {
        Ok(s) => s,
        Err(e) => return fail(StatusCode::BAD_REQUEST, e),
    };
    if !r.browser.is_empty() {
        crate::browsers::choose(&r.browser);
    }
    match tokio::task::spawn_blocking(move || open(&profile(), &site.url)).await {
        Ok(Ok(_)) => Json(json!({"message": "The seat is open. Sign in there once if the site asks."})).into_response(),
        Ok(Err(e)) => fail(StatusCode::BAD_GATEWAY, e),
        Err(_) => fail(StatusCode::INTERNAL_SERVER_ERROR, "Opening the seat failed."),
    }
}

pub async fn fill_route(State(app): State<Arc<App>>, headers: HeaderMap, Json(r): Json<Req>) -> Response {
    if let Err(r) = board::guard(&app, &headers) {
        return r.into_response();
    }
    let prompt = r.prompt.trim();
    if prompt.is_empty() || prompt.chars().count() > MAX_PROMPT_CHARS {
        return fail(StatusCode::BAD_REQUEST, format!("The prompt must be 1 to {MAX_PROMPT_CHARS} characters."));
    }
    let site = match site_of(&app.files, &r.site) {
        Ok(s) => s,
        Err(e) => return fail(StatusCode::BAD_REQUEST, e),
    };
    if site.prompt.is_empty() {
        return fail(StatusCode::BAD_REQUEST, format!("{} has no prompt box to fill. Open the page in the seat, then press Take answer.", site.name));
    }
    begin(app.files.clone(), site, prompt.to_string())
}

pub async fn take_route(State(app): State<Arc<App>>, headers: HeaderMap, Json(r): Json<Req>) -> Response {
    if let Err(r) = board::guard(&app, &headers) {
        return r.into_response();
    }
    {
        let mut j = job().lock().unwrap();
        match j.phase {
            "waiting" => {
                j.take = true;
                return Json(json!({"message": "Taking the answer."})).into_response();
            }
            "filling" | "taking" => return Json(json!({"message": "Wait a moment: the seat is busy."})).into_response(),
            _ => {}
        }
    }
    let site = match site_of(&app.files, &r.site) {
        Ok(s) => s,
        Err(e) => return fail(StatusCode::BAD_REQUEST, e),
    };
    begin(app.files.clone(), site, String::new())
}

fn begin(files: Files, site: Site, prompt: String) -> Response {
    let gen = {
        let mut j = job().lock().unwrap();
        let gen = j.gen + 1;
        *j = Job { gen, site: site.id.clone(), phase: if prompt.is_empty() { "taking" } else { "filling" }, ..Default::default() };
        gen
    };
    tokio::task::spawn_blocking(move || run(gen, files, site, prompt));
    Json(json!({"started": true})).into_response()
}

/// an answer the person copied from their own browser: saved and checked like a taken one
pub fn pasted_markdown(site: &str, prompt: &str, time: &str, text: &str) -> String {
    format!("# Seat answer\n\n```text\nsite: {site}\nprompt: {}\npage: your own browser\ntaken: {time}\n```\n\n{}\n", prompt.replace("```", "'''"), text.trim())
}

pub const MAX_ANSWER_CHARS: usize = 400_000;

pub async fn paste_route(State(app): State<Arc<App>>, headers: HeaderMap, Json(r): Json<Req>) -> Response {
    if let Err(r) = board::guard(&app, &headers) {
        return r.into_response();
    }
    let text = r.text.trim();
    if text.is_empty() || text.chars().count() > MAX_ANSWER_CHARS {
        return fail(StatusCode::BAD_REQUEST, format!("Paste the answer first (up to {MAX_ANSWER_CHARS} characters)."));
    }
    let site = match web_site_name(&app.files, &r.site) {
        Ok(s) => s,
        Err(e) => return fail(StatusCode::BAD_REQUEST, e),
    };
    let md = pasted_markdown(&site, r.prompt.trim(), &format!("{}Z", calls::iso(SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64))), text);
    let gen = {
        let mut j = job().lock().unwrap();
        let gen = j.gen + 1;
        *j = Job { gen, site: r.site.clone(), phase: "taking", lines: vec!["Saving the pasted answer.".into()], ..Default::default() };
        gen
    };
    let files = app.files.clone();
    tokio::task::spawn_blocking(move || hand_over(gen, files, md));
    Json(json!({"started": true})).into_response()
}

/// one request from the page: open, fill, wait, take, save, then hand the answer to the checker
fn run(gen: u64, files: Files, site: Site, prompt: String) {
    let note = |phase: &'static str, line: String| {
        update(gen, |j| {
            j.phase = phase;
            j.lines.push(line);
        })
    };
    let poll = || {
        let mut j = job().lock().unwrap();
        if j.gen != gen {
            Go::Quit
        } else if std::mem::take(&mut j.take) {
            Go::Take
        } else {
            Go::On
        }
    };
    let md = match open(&profile(), &site.url).and_then(|seat| round(&seat, &site, &prompt, MAX_WAIT, &note, &poll)) {
        Ok(Some((md, _))) => md,
        Ok(None) => return,
        Err(e) => {
            update(gen, |j| {
                j.phase = "failed";
                j.error = Some(e);
            });
            return;
        }
    };
    hand_over(gen, files, md);
}

/// saves the answer and hands it to the report checker; the page sees each step
fn hand_over(gen: u64, files: Files, md: String) {
    let checked = save(&answers(), &md).and_then(|p| {
        update(gen, |j| {
            j.answer = Some(p.display().to_string());
            j.markdown = Some(md.clone());
        });
        report::start(files, md, report::DEFAULT_MAX).map_err(|e| format!("The answer is saved, but the checker did not start: {e}"))
    });
    update(gen, |j| match checked {
        Ok(id) => {
            j.phase = "done";
            j.lines.push("Handed to the report checker.".into());
            j.report = Some(id);
        }
        Err(e) => {
            j.phase = "failed";
            j.error = Some(e);
        }
    });
}

// ---------- CLI ----------

pub async fn cli(args: &[String]) -> i32 {
    let files = Files::default_paths();
    let path = sites_path(&files);
    let (sites, note) = load_sites(&path);
    if let Some(n) = note {
        eprintln!("{n}");
    }
    let usage = || {
        let ids: Vec<&str> = sites.iter().map(|s| s.id.as_str()).collect();
        eprintln!("usage: hi-ai seat open [site] | hi-ai seat ask <site> \"<prompt>\"\nsites: {} (from {} when that file exists)", ids.join(", "), path.display());
        2
    };
    let site = |id: Option<&String>| match id {
        None => sites.first().cloned(),
        Some(i) => sites.iter().find(|s| &s.id == i).cloned(),
    };
    match args.first().map(String::as_str) {
        Some("open") if args.len() <= 2 => {
            let Some(s) = site(args.get(1)) else { return usage() };
            match tokio::task::spawn_blocking(move || open(&profile(), &s.url)).await.map_err(|e| e.to_string()).and_then(|r| r) {
                Ok(_) => {
                    println!("The seat is open. Sign in there once if the site asks. hi.ai never sees the password.");
                    0
                }
                Err(e) => {
                    eprintln!("{e}");
                    1
                }
            }
        }
        Some("ask") if args.len() == 3 => {
            let Some(s) = site(args.get(1)) else { return usage() };
            let prompt = args[2].trim().to_string();
            if prompt.is_empty() || prompt.chars().count() > MAX_PROMPT_CHARS || s.prompt.is_empty() {
                eprintln!("The prompt must be 1 to {MAX_PROMPT_CHARS} characters, on a site with a prompt box.");
                return 2;
            }
            let asked = tokio::task::spawn_blocking(move || open(&profile(), &s.url).and_then(|seat| round(&seat, &s, &prompt, MAX_WAIT, &|_, l| println!("{l}"), &|| Go::On)));
            let md = match asked.await.map_err(|e| e.to_string()).and_then(|r| r) {
                Ok(Some((md, _))) => md,
                Ok(None) => return 1,
                Err(e) => {
                    eprintln!("{e}");
                    return 1;
                }
            };
            let p = match save(&answers(), &md) {
                Ok(p) => p,
                Err(e) => {
                    eprintln!("{e}");
                    return 1;
                }
            };
            println!("Answer: {}", p.display());
            let ctx = report::Ctx { root: report::root(), allow_local: false, log: files.log.clone(), vault: Some(crate::brain::vault_path()) };
            let id = report::new_id();
            match report::check(&ctx, &id, &md, report::DEFAULT_MAX, report::agent_for(&files), &|s| println!("{s}")).await {
                Ok(_) => {
                    println!("Checker result id: {id}\nResult: {}", ctx.root.join(&id).join("result.json").display());
                    0
                }
                Err(e) => {
                    eprintln!("{e}");
                    1
                }
            }
        }
        _ => usage(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::header;

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("hiai-seat-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn the_seat_never_presses_send() {
        let code = include_str!("seat.rs");
        let code = &code[..code.find("#[cfg(test)]").unwrap()];
        for bad in ["dispatchKeyEvent", "dispatchMouseEvent", "dispatchTouchEvent", ".click(", "submit(", "requestSubmit", "KeyboardEvent", "Enter"] {
            assert!(!code.contains(bad), "the seat code must never send: found {bad}");
        }
    }

    #[test]
    fn sites_load_from_the_persons_file_or_fall_back_and_say_why() {
        let d = tmp("sites");
        let p = d.join("seat-sites.json");
        let (v, note) = load_sites(&p);
        assert!(note.is_none());
        assert_eq!(v.iter().map(|s| s.id.as_str()).collect::<Vec<_>>(), ["perplexity", "page"]);
        assert!(v[0].url.starts_with("https://www.perplexity.ai/") && !v[0].prompt.is_empty() && v[1].prompt.is_empty() && v[1].url.is_empty());
        fs::write(&p, r#"[{"id": "mine", "name": "Mine", "url": "https://chat.example/", "prompt": ["textarea"], "answer": [".a"]}]"#).unwrap();
        let (v, note) = load_sites(&p);
        assert!(note.is_none());
        assert_eq!((v.len(), v[0].id.as_str(), v[0].busy.len()), (1, "mine", 0));
        let bad = [
            "not json",
            "[]",
            r#"[{"id": "a b", "name": "x", "answer": ["a"]}]"#,
            r#"[{"id": "a", "name": "x", "url": "file:///etc/passwd", "answer": ["a"]}]"#,
            r#"[{"id": "a", "name": "x", "answer": []}]"#,
            r#"[{"id": "a", "name": "x", "prompt": ["textarea"], "answer": ["a"]}]"#,
            r#"[{"id": "a", "name": "x", "answer": ["a"]}, {"id": "a", "name": "y", "answer": ["b"]}]"#,
            r#"[{"id": "a", "name": "x"}]"#,
        ];
        for b in bad {
            fs::write(&p, b).unwrap();
            let (v, note) = load_sites(&p);
            assert_eq!(v[0].id, "perplexity", "{b}");
            assert!(note.is_some_and(|n| n.contains("built in list") && n.contains("seat-sites.json")), "{b}");
        }
        let _ = fs::remove_dir_all(d);
    }

    #[test]
    fn a_pasted_answer_keeps_its_text_and_cannot_break_the_header() {
        let md = pasted_markdown("Perplexity", "why ``` here", "2026-11-13T10:00:00Z", "  The answer [1].\n\n1. https://a.example/x  ");
        assert!(md.starts_with("# Seat answer\n\n```text\nsite: Perplexity\nprompt: why ''' here\npage: your own browser\n"), "{md}");
        assert!(md.ends_with("```\n\nThe answer [1].\n\n1. https://a.example/x\n"), "{md}");
        let sites: Vec<Site> = serde_json::from_str(SITES).unwrap();
        assert!(sites[0].ask.contains("{q}") && sites[1].ask.is_empty());
    }

    #[test]
    fn the_port_file_must_look_like_chromiums() {
        assert_eq!(port_file("39811\n/devtools/browser/0b1c-2d3e\n"), Some((39811, "/devtools/browser/0b1c-2d3e".into())));
        for bad in ["", "123", "0\n/devtools/browser/x", "70000\n/devtools/browser/x", "123\n/elsewhere/x", "123\n/devtools/browser/x?y=1", "x\n/devtools/browser/x"] {
            assert_eq!(port_file(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn an_answer_becomes_markdown_with_numbered_sources() {
        let html = r#"<p>Paris is the capital of France.<a class="citation" href="https://a.example/x?y=1&amp;z=2"><span>wiki</span><span>+1</span></a></p>
<ul><li>The tower is 330 metres tall, says the <a href='https://b.example/(t)'>tower guide</a>.</li><li>Paris again <a href="https://a.example/x?y=1&amp;z=2">1</a></li></ul>
<p>An <a href="/search/inside">inside link</a> and an <abbr>abbr</abbr> stay plain text here.</p>"#;
        let extra = [("https://c.example/".to_string(), String::new()), ("https://a.example/x?y=1&z=2".to_string(), "dup".to_string())];
        let (md, n) = to_markdown("Fake", "a ``` prompt", "https://site.example/s", "2026-11-13T10:00:00Z", html, &extra);
        assert_eq!(n, 3, "{md}");
        assert!(md.starts_with("# Seat answer\n\n```text\nsite: Fake\nprompt: a ''' prompt\npage: https://site.example/s\n"), "{md}");
        assert!(md.contains("Paris is the capital of France. [1]"), "{md}");
        assert!(md.contains("says the tower guide [2]."), "{md}");
        assert!(md.contains("Paris again [1]"), "{md}");
        assert!(md.contains("An inside link and an abbr stay plain text here."), "{md}");
        assert!(md.ends_with("## Sources\n\n1. [wiki+1](https://a.example/x?y=1&z=2)\n2. [tower guide](https://b.example/%28t%29)\n3. [c.example](https://c.example/)\n"), "{md}");
        // the checker reads it as cited claims, and never as a claim from the prompt
        let claims = report::split_claims(&md);
        assert!(claims.iter().any(|c| c.text == "Paris is the capital of France." && c.urls == ["https://a.example/x?y=1&z=2"]), "{claims:?}");
        assert!(claims.iter().any(|c| c.text.contains("330 metres") && c.urls == ["https://b.example/%28t%29"]), "{claims:?}");
        assert!(!claims.iter().any(|c| c.text.contains("prompt") || c.text.contains("site.example")), "{claims:?}");
        assert_eq!(to_markdown("F", "p", "u", "t", "<p>No links in this answer at all.</p>", &[]).1, 0);
    }

    #[test]
    fn an_answer_is_finished_when_it_stands_still_and_nothing_is_busy() {
        let snap = |count, html: &str, busy| Snap { matched: 0, count, html: html.into(), busy, ..Default::default() };
        let mut w = Watch::new(&snap(1, "old answer", false));
        assert!(!(0..5).any(|_| w.finished(&snap(1, "old answer", false))), "the answer from before is not the new one");
        assert!(!(0..5).any(|_| w.finished(&snap(2, "new", true))), "busy means still writing");
        assert!(!w.finished(&snap(2, "new", false)) && !w.finished(&snap(2, "new, longer", false)));
        assert!(!w.finished(&snap(2, "new, longer", false)) && !w.finished(&snap(2, "new, longer", false)));
        assert!(w.finished(&snap(2, "new, longer", false)));
        let mut w = Watch::new(&Snap::default());
        assert!(!(0..5).any(|_| w.finished(&snap(0, " ", false))), "an empty block is no answer");
    }

    #[test]
    fn the_seat_command_keeps_devtools_on_loopback_with_its_own_profile() {
        let c = seat_cmd(&["/b/chromium".to_string()], Path::new("/d/seat"), "https://x.example/");
        let a: Vec<_> = c.get_args().map(|a| a.to_string_lossy().into_owned()).collect();
        assert!(a.contains(&"--user-data-dir=/d/seat".into()) && a.contains(&"--remote-debugging-port=0".into()) && a.contains(&"--remote-debugging-address=127.0.0.1".into()));
        assert!(!a.iter().any(|x| x.contains("0.0.0.0") || x.contains("remote-allow-origins")), "{a:?}");
        assert_eq!(a.last().map(String::as_str), Some("https://x.example/"));
        assert_eq!(host("https://WWW.Perplexity.ai/search?q=1"), "perplexity.ai");
        assert_eq!(host("http://127.0.0.1:8/x"), "127.0.0.1:8");
    }

    fn test_app() -> Arc<App> {
        test_app_with(PathBuf::from("/nonexistent/agents.json"))
    }

    fn test_app_with(config: PathBuf) -> Arc<App> {
        let board = crate::board::Board::load(std::env::temp_dir().join(format!("hiai-seat-board-{}.json", std::process::id())), "127.0.0.1:1");
        Arc::new(App {
            graph: serde_json::from_str(crate::DEFAULT_GRAPH).unwrap(),
            brain: crate::Brain::Dry(Duration::ZERO),
            run: Default::default(),
            files: Files { config, log: PathBuf::from("/nonexistent/log") },
            usage: Default::default(),
            board: Arc::new(board),
            phone: Default::default(),
        })
    }

    #[tokio::test]
    async fn every_seat_route_refuses_a_foreign_page_and_bad_input_before_a_browser_starts() {
        let app = test_app();
        let from = |o: Option<&str>| {
            let mut h = HeaderMap::new();
            if let Some(o) = o {
                h.insert(header::ORIGIN, o.parse().unwrap());
            }
            h
        };
        let req = |site: &str, prompt: &str| Json(Req { site: site.into(), prompt: prompt.into(), text: "an answer".into(), browser: String::new() });
        for o in [Some("http://evil.example"), Some("http://127.0.0.1:2"), None] {
            assert_eq!(open_route(State(app.clone()), from(o), req("perplexity", "")).await.status(), StatusCode::FORBIDDEN, "{o:?}");
            assert_eq!(fill_route(State(app.clone()), from(o), req("perplexity", "hi")).await.status(), StatusCode::FORBIDDEN, "{o:?}");
            assert_eq!(take_route(State(app.clone()), from(o), req("perplexity", "")).await.status(), StatusCode::FORBIDDEN, "{o:?}");
            assert_eq!(paste_route(State(app.clone()), from(o), req("perplexity", "")).await.status(), StatusCode::FORBIDDEN, "{o:?}");
        }
        assert_eq!(state(State(app.clone()), from(Some("http://evil.example"))).await.status(), StatusCode::FORBIDDEN);
        let own = Some("http://127.0.0.1:1");
        assert_eq!(fill_route(State(app.clone()), from(own), req("perplexity", "   ")).await.status(), StatusCode::BAD_REQUEST);
        assert_eq!(fill_route(State(app.clone()), from(own), req("perplexity", &"x".repeat(MAX_PROMPT_CHARS + 1))).await.status(), StatusCode::BAD_REQUEST);
        assert_eq!(fill_route(State(app.clone()), from(own), req("nope", "hi")).await.status(), StatusCode::BAD_REQUEST);
        assert_eq!(fill_route(State(app.clone()), from(own), req("page", "hi")).await.status(), StatusCode::BAD_REQUEST, "any page has no box to fill");
        assert_eq!(open_route(State(app.clone()), from(own), req("nope", "")).await.status(), StatusCode::BAD_REQUEST);
        assert_eq!(take_route(State(app.clone()), from(own), req("nope", "")).await.status(), StatusCode::BAD_REQUEST);
        assert!(job().lock().unwrap().phase.is_empty(), "nothing started");
    }

    fn site(name: &str, url: &str) -> WebSite {
        WebSite { id: String::new(), name: name.into(), url: url.into() }
    }

    #[test]
    fn the_built_in_sites_open_a_start_page_because_no_question_address_is_confirmed() {
        let (v, note) = load_web_sites(Path::new("/nonexistent/research-sites.json"));
        assert!(note.is_none());
        assert_eq!(v.iter().map(|s| s.id.as_str()).collect::<Vec<_>>(), ["perplexity", "gemini", "chatgpt", "claude"]);
        assert!(v.iter().all(|s| s.url.starts_with("https://") && !s.url.contains("{q}")), "{v:?}");
    }

    #[test]
    fn a_saved_list_is_checked_and_gets_its_ids_from_the_names() {
        let twice = check_web_sites(vec![site("Mine", "https://a.example/"), site(" mine ", "https://b.example/")]).unwrap_err();
        assert!(twice.contains("twice"), "{twice}");
        let v = check_web_sites(vec![site(" My Site ", "https://a.example/search?q={q}"), site("my site 2", "http://b.example/"), site("---", "https://c.example")]).unwrap();
        assert_eq!(v.iter().map(|s| s.id.as_str()).collect::<Vec<_>>(), ["my-site", "my-site-2", "site"]);
        assert_eq!(v[0].name, "My Site");
        let bad = [
            site("", "https://a.example/"),
            site(&"n".repeat(MAX_NAME_CHARS + 1), "https://a.example/"),
            site("a", "ftp://a.example/"),
            site("a", "file:///etc/passwd"),
            site("a", "javascript:alert(1)"),
            site("a", "https://"),
            site("a", "https://a.example/ x"),
            site("a", &format!("https://a.example/{}", "x".repeat(MAX_ADDRESS_CHARS))),
            site("a", "https://{q}.example/"),
            site("a", "https://user@a.example/"),
            site("a", "https://a.example/?q={q}&r={q}"),
            site("a", "https://a.example/?q={x}"),
        ];
        for b in bad {
            assert!(check_web_sites(vec![b.clone()]).is_err(), "{b:?}");
        }
        assert!(check_web_sites(vec![]).is_err());
        assert!(check_web_sites((0..=MAX_WEB_SITES).map(|i| site(&format!("s{i}"), "https://a.example/")).collect()).is_err());
    }

    #[test]
    fn the_sites_file_is_used_when_valid_and_a_broken_one_falls_back_and_says_why() {
        let d = tmp("websites");
        let p = d.join("research-sites.json");
        fs::write(&p, r#"[{"name": "Mine", "url": "https://chat.example/new?q={q}"}]"#).unwrap();
        let (v, note) = load_web_sites(&p);
        assert!(note.is_none() && v.len() == 1 && v[0].id == "mine" && v[0].url.contains("{q}"));
        for b in ["not json", "[]", r#"[{"name": "x", "url": "file:///x"}]"#] {
            fs::write(&p, b).unwrap();
            let (v, note) = load_web_sites(&p);
            assert_eq!(v[0].id, "perplexity", "{b}");
            assert!(note.is_some_and(|n| n.contains("built in list") && n.contains("research-sites.json")), "{b}");
        }
        let _ = fs::remove_dir_all(d);
    }

    #[test]
    fn the_way_is_remembered_and_only_one_of_the_three() {
        let d = tmp("way");
        let p = d.join("sub/research-way.json");
        assert_eq!(load_way(&p), None);
        for w in WAYS {
            save_way(&p, w).unwrap();
            assert_eq!(load_way(&p).as_deref(), Some(w));
        }
        for bad in ["", "browsers", "KEY", "../x"] {
            assert!(save_way(&p, bad).is_err(), "{bad}");
        }
        assert_eq!(load_way(&p).as_deref(), Some("local"), "a refused way leaves the old one");
        fs::write(&p, r#"{"way": "somewhere"}"#).unwrap();
        assert_eq!(load_way(&p), None);
        fs::write(&p, "not json").unwrap();
        assert_eq!(load_way(&p), None);
        let _ = fs::remove_dir_all(d);
    }

    #[test]
    fn the_engine_view_names_what_is_set_up_and_tells_local_from_remote() {
        let cfg: crate::agent::Config = serde_json::from_str(
            r#"{"idea": "ollama/qwen", "search": "coder/default", "agents": [
              {"name": "ollama", "command": ["/x/hi-ai", "ask", "--endpoint", "http://127.0.0.1:11434/v1"], "models": [{"name": "qwen"}]},
              {"name": "lan", "command": ["/x/hi-ai", "ask", "--endpoint", "http://localhost.evil.example/v1"], "models": [{"name": "m"}]},
              {"name": "router", "command": ["/x/hi-ai", "ask", "--endpoint", "https://openrouter.ai/api/v1", "--key-in", "keyring:router"], "models": [{"name": "m"}]},
              {"name": "v6", "command": ["/x/hi-ai", "ask", "--endpoint", "http://[::1]:8080/v1"], "models": [{"name": "m"}]},
              {"name": "coder", "command": ["coder", "-p"], "models": [{"name": "default"}]}
            ]}"#,
        )
        .unwrap();
        let v = engine_view(Some(&cfg), None);
        assert_eq!(v["local"], json!(["ollama", "v6"]));
        assert_eq!(v["remote"], json!(["lan", "router"]));
        assert_eq!((v["judge"].as_str(), v["judge_kind"].as_str(), v["search"].as_str()), (Some("ollama/qwen"), Some("local"), Some("coder/default")));
        // a judge set on its own wins over the idea agent; SearXNG wins over the search agent; a command line agent is no server
        let cfg: crate::agent::Config =
            serde_json::from_str(r#"{"idea": "ollama/qwen", "judge": "coder/default", "agents": [{"name": "coder", "command": ["coder"], "models": [{"name": "default"}]}]}"#).unwrap();
        let v = engine_view(Some(&cfg), Some("http://127.0.0.1:8888".into()));
        assert_eq!((v["judge"].as_str(), v["judge_kind"].as_str(), v["search"].as_str()), (Some("coder/default"), Some("agent"), Some("SearXNG at http://127.0.0.1:8888")));
        assert_eq!(v["local"], json!([]));
        // nothing set up says so with empty values, never a guess
        let v = engine_view(None, None);
        assert_eq!((v["judge"].as_str(), v["search"].as_str(), v["judge_kind"].is_null()), (Some(""), Some(""), true));
    }

    #[tokio::test]
    async fn the_way_and_site_routes_keep_the_write_guard_and_save_only_what_is_valid() {
        let d = tmp("wayroutes");
        let app = test_app_with(d.join("agents.json"));
        let from = |o: Option<&str>| {
            let mut h = HeaderMap::new();
            if let Some(o) = o {
                h.insert(header::ORIGIN, o.parse().unwrap());
            }
            h
        };
        let way = |w: &str| Json(WayReq { way: w.into() });
        let sites = |l: Vec<WebSite>| Json(SitesReq { sites: l });
        for o in [Some("http://evil.example"), Some("http://127.0.0.1:2"), None] {
            assert_eq!(way_route(State(app.clone()), from(o), way("key")).await.status(), StatusCode::FORBIDDEN, "{o:?}");
            assert_eq!(web_sites_route(State(app.clone()), from(o), sites(vec![site("a", "https://a.example/")])).await.status(), StatusCode::FORBIDDEN, "{o:?}");
            assert_eq!(web_sites_route(State(app.clone()), from(o), sites(vec![])).await.status(), StatusCode::FORBIDDEN, "{o:?}");
        }
        assert_eq!(way_state(State(app.clone()), from(Some("http://evil.example"))).await.status(), StatusCode::FORBIDDEN);
        assert!(!d.join("research-way.json").exists() && !d.join("research-sites.json").exists(), "a refused request writes nothing");
        let own = Some("http://127.0.0.1:1");
        assert_eq!(way_route(State(app.clone()), from(own), way("nowhere")).await.status(), StatusCode::BAD_REQUEST);
        assert!(!d.join("research-way.json").exists());
        assert_eq!(way_route(State(app.clone()), from(own), way("local")).await.status(), StatusCode::OK);
        assert_eq!(load_way(&way_path(&app.files)).as_deref(), Some("local"));
        assert_eq!(web_sites_route(State(app.clone()), from(own), sites(vec![site("a", "gopher://a")])).await.status(), StatusCode::BAD_REQUEST);
        assert!(!d.join("research-sites.json").exists());
        assert_eq!(web_sites_route(State(app.clone()), from(own), sites(vec![site("Mine", "https://m.example/?q={q}")])).await.status(), StatusCode::OK);
        assert_eq!(load_web_sites(&web_sites_path(&app.files)).0[0].id, "mine");
        // an empty list gives the built in list back
        assert_eq!(web_sites_route(State(app.clone()), from(own), sites(vec![])).await.status(), StatusCode::OK);
        assert!(!d.join("research-sites.json").exists());
        assert_eq!(load_web_sites(&web_sites_path(&app.files)).0[0].id, "perplexity");
        // a pasted answer names one of the listed sites, or none, and never an unknown one
        assert_eq!(web_site_name(&app.files, "gemini").as_deref(), Ok("Gemini"));
        assert_eq!(web_site_name(&app.files, "").as_deref(), Ok("my own browser"));
        assert!(web_site_name(&app.files, "nope").is_err());
        let paste = |site: &str| Json(Req { site: site.into(), prompt: String::new(), text: "an answer".into(), browser: String::new() });
        assert_eq!(paste_route(State(app.clone()), from(own), paste("nope")).await.status(), StatusCode::BAD_REQUEST);
        assert!(job().lock().unwrap().phase.is_empty(), "nothing started");
        let _ = fs::remove_dir_all(d);
    }

    /// the owner asked for one simple choice: no table of sites with selectors, no wording built around one site
    #[test]
    fn the_seat_page_starts_with_the_three_ways_and_folds_the_automatic_seat_under_advanced() {
        let web = Path::new(env!("CARGO_MANIFEST_DIR")).join("web");
        let page = fs::read_to_string(web.join("seat.html")).unwrap();
        for w in ["In my own browser", "With my own key", "With a model on this computer"] {
            assert!(page.contains(w), "{w}");
        }
        for w in ["/setup#models", "/research", "/seat/way", "/seat/web-sites", "Needs"] {
            assert!(page.contains(w), "{w}");
        }
        for gone in ["<table", "<th>", "Prompt box", "selector", "Perplexity"] {
            assert!(!page.contains(gone), "the page still has {gone}");
        }
        let (before, after) = page.split_once("id=\"auto\"").expect("the automatic seat is there");
        assert!(after.contains("Advanced") && after.contains("/seat/open") && after.contains("/seat/fill") && after.contains("/seat/take"));
        assert!(page.contains("/seat/paste") && before.contains("id=\"answer\""), "the paste box belongs to the browser way, above Advanced");
        assert!(!page.contains("id=\"auto\" open"), "Advanced starts folded");
        let research = fs::read_to_string(web.join("research.html")).unwrap();
        assert!(!research.contains("Ask in the browser seat") && research.contains("/seat/way.json") && research.contains("Choose how to research"));
    }

    #[cfg(unix)]
    const FAKE_CHAT: &str = r#"<!doctype html><html><head><title>Fake chat</title></head><body>
<textarea id="q"></textarea><button id="send">Send</button><div id="out"></div>
<script>
document.getElementById('send').onclick = () => {
  const o = location.origin, stop = document.createElement('button'), d = document.createElement('div');
  stop.id = 'stop'; stop.textContent = 'Stop'; document.body.append(stop);
  d.className = 'answer'; d.innerHTML = '<p>Paris is the capital'; document.getElementById('out').append(d);
  setTimeout(() => { d.innerHTML = '<p>Paris is the capital of France.<a href="' + o + '/one"><span>one</span></a></p><p>The tower in Paris is 330 metres tall, as the <a href="' + o + '/two">tower guide</a> says.</p>'; }, 800);
  setTimeout(() => stop.remove(), 1600);
};
</script></body></html>"#;

    /// closes the test's browser and removes its profile, also when an assert fails
    #[cfg(unix)]
    struct Bye(u32, PathBuf);

    #[cfg(unix)]
    impl Drop for Bye {
        fn drop(&mut self) {
            let pid = self.0.to_string();
            let _ = Command::new("kill").arg(&pid).status();
            for _ in 0..50 {
                if !Command::new("kill").args(["-0", &pid]).stderr(Stdio::null()).status().is_ok_and(|s| s.success()) {
                    break;
                }
                std::thread::sleep(Duration::from_millis(100));
            }
            let _ = Command::new("kill").args(["-9", &pid]).stderr(Stdio::null()).status();
            let _ = fs::remove_dir_all(&self.1);
        }
    }

    /// The whole round trip on a fake chat site served by this test on 127.0.0.1: fill, the person's send (played by
    /// this test over its own DevTools connection, the seat never sends), wait, take, and the hand to the checker with
    /// loopback allowed. Needs Chromium and a display: `xvfb-run -a cargo test seat_round_trip -- --ignored`.
    #[cfg(unix)]
    #[test]
    #[ignore = "needs Chromium and a display: xvfb-run -a cargo test seat_round_trip -- --ignored"]
    fn seat_round_trip_on_a_local_fake_site() {
        let rt = tokio::runtime::Runtime::new().unwrap();
        let src = |t: &str| format!("<html><body><p>{t}</p></body></html>").into_bytes();
        let (port, hits) = rt.block_on(report::tests::serve_counted(vec![
            ("/", "text/html", 200, FAKE_CHAT.as_bytes().to_vec()),
            ("/one", "text/html", 200, src("Paris is the capital of France and by far its largest city.")),
            ("/two", "text/html", 200, src("The tower in Paris is 330 metres tall since a new antenna was added.")),
        ]));
        let dir = tmp("round");
        let browser = crate::browsers::current().0.expect("the round trip needs a Chromium based browser").argv;
        let site = Site {
            ask: String::new(),
            id: "fake".into(),
            name: "Fake chat".into(),
            url: format!("http://127.0.0.1:{port}/"),
            prompt: vec!["#missing".into(), "#q".into()],
            answer: vec![".answer".into()],
            busy: vec!["#stop".into()],
            sources: vec![],
        };
        let profile = dir.join("profile");
        let _bye = Bye(launch(&browser, &profile, &site.url).unwrap(), dir.clone());
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(fs::metadata(&profile).unwrap().permissions().mode() & 0o777, 0o700);
        let seat = wait_open(&profile, Duration::from_secs(30)).unwrap();
        let prompt = "What is the capital of France, and how tall is its tower?";
        let lines = Mutex::new(vec![]);
        let sent = Mutex::new(false);
        let person = || {
            let mut sent = sent.lock().unwrap();
            if !*sent {
                let mut c = seat.connect().unwrap();
                let id = pages(&mut c, &format!("127.0.0.1:{port}")).unwrap().remove(0);
                let s = c.attach(&id).unwrap();
                let v = c.eval(&s, "[document.querySelector('#q').value, !!document.querySelector('.answer')]").unwrap();
                assert_eq!(v, json!([prompt, false]), "the seat fills the box and never sends");
                c.eval(&s, "document.getElementById('send').click()").unwrap();
                *sent = true;
            }
            Go::On
        };
        let (md, n) = round(&seat, &site, prompt, Duration::from_secs(60), &|_, l| lines.lock().unwrap().push(l), &person).unwrap().unwrap();
        let lines = lines.into_inner().unwrap();
        assert!(lines.iter().any(|l| l.contains("Filled the prompt box (#q)")) && lines.iter().any(|l| l.contains("looks finished")), "{lines:?}");
        assert_eq!(n, 2, "{md}");
        assert!(md.contains("Paris is the capital of France. [1]") && md.contains("as the tower guide [2] says."), "{md}");
        assert!(md.contains(&format!("1. [one](http://127.0.0.1:{port}/one)\n2. [tower guide](http://127.0.0.1:{port}/two)")), "{md}");
        let path = save(&dir.join("answers"), &md).unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), md);
        // the hand to the checker; only a test may let it fetch from loopback
        let ctx = report::Ctx { root: dir.join("reports"), allow_local: true, log: dir.join("log.jsonl"), vault: None };
        let r = rt.block_on(report::check(&ctx, "1-0", &md, report::DEFAULT_MAX, Ok(None), &|_| {})).unwrap();
        assert!(r["sources"].as_array().unwrap().iter().all(|s| s["status"] == "ok") && r["sources"].as_array().unwrap().len() == 2, "{r}");
        let claims = r["claims"].as_array().unwrap();
        for start in ["Paris is the capital of France", "The tower in Paris is 330 metres tall"] {
            assert!(claims.iter().any(|c| c["text"].as_str().unwrap().starts_with(start) && !c["passage"].as_str().unwrap_or("").is_empty()), "{start}: {r}");
        }
        assert!(dir.join("reports/1-0/result.json").exists());
        assert!(["/one", "/two"].iter().all(|p| hits.lock().unwrap().iter().any(|h| h == p)));
    }
}
