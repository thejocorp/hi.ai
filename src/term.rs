//! The terminal supervisor (step S13): the hi.ai server owns every terminal, keeps its output,
//! and lets any number of page views attach, detach and reattach without restarting the agent.

use axum::http::{header, HeaderMap};
use portable_pty::{native_pty_system, CommandBuilder, MasterPty, PtySize};
use std::{
    collections::VecDeque,
    io::{Read, Write},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use tokio::sync::broadcast;

// shortcut: 2 MB of output per terminal, older bytes fall off; a log file per terminal when someone needs more
pub const RING_CAP: usize = 2 * 1024 * 1024;
const KILL_AFTER: Duration = Duration::from_secs(3);
/// how long a terminal gets to end on TERM before it also gets HUP
const HUP_AFTER: Duration = Duration::from_millis(250);
/// one page message holds at most this much; the rest of a flood goes in the next one
const BATCH_MAX: usize = 256 * 1024;
/// a chunk this big means output is pouring: wait one frame so more of it joins the message
const BUSY_CHUNK: usize = 4096;
const BATCH_WAIT: Duration = Duration::from_millis(16);

/// a panic elsewhere must not leave a terminal's reader thread dead on a poisoned lock
fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// `first` plus every chunk already waiting (a busy terminal waits one frame first), up to BATCH_MAX bytes, so a flood
/// reaches the page in a few big messages, not thousands of small ones. The bool is true when the output ended.
/// None: this viewer fell behind and bytes are gone, so it must be closed; the page reconnects and gets the whole buffer.
pub async fn coalesce(rx: &mut broadcast::Receiver<Chunk>, mut out: Vec<u8>) -> Option<(Vec<u8>, bool)> {
    if out.len() >= BUSY_CHUNK {
        tokio::time::sleep(BATCH_WAIT).await;
    }
    while out.len() < BATCH_MAX {
        match rx.try_recv() {
            Ok(Some(b)) => out.extend_from_slice(&b),
            Ok(None) | Err(broadcast::error::TryRecvError::Closed) => return Some((out, true)),
            Err(broadcast::error::TryRecvError::Lagged(_)) => return None,
            Err(broadcast::error::TryRecvError::Empty) => break,
        }
    }
    Some((out, false))
}

/// the newest `cap` bytes, in order
pub struct Ring {
    cap: usize,
    buf: VecDeque<u8>,
}

impl Ring {
    pub fn new(cap: usize) -> Ring {
        Ring { cap, buf: VecDeque::new() }
    }

    pub fn push(&mut self, bytes: &[u8]) {
        self.buf.extend(bytes);
        let extra = self.buf.len().saturating_sub(self.cap);
        self.buf.drain(..extra);
    }

    pub fn bytes(&self) -> Vec<u8> {
        self.buf.iter().copied().collect()
    }
}

/// the variables an agent session sets for its own children (and nothing a person configures, such as a model provider)
pub fn inherited_session(k: &str) -> bool {
    k == "CLAUDECODE"
        || k == "CLAUDE_PID"
        || k == "CLAUDE_EFFORT"
        || k.strip_prefix("CLAUDE_CODE_").is_some_and(|r| ["SESSION", "CHILD", "BRIDGE", "MESSAGING", "ENTRYPOINT", "EXECPATH"].iter().any(|w| r.starts_with(w)))
}

/// None means the process is gone
pub type Chunk = Option<Vec<u8>>;

/// When an agent waits for the person: its output ran for a while without being typed into, then stopped.
/// Measured 14 Nov 2026 on claude, hermes and agy: a working agent prints every second (its spinner), an idle one
/// nothing, so no screen text has to be understood and it works for every agent.
#[derive(Default)]
pub struct Activity {
    /// set by the first keystroke or a task given at start: a fresh agent drawing its start screen is not a turn
    armed: bool,
    /// the person typed since the last tick
    answered: bool,
    typed: Option<Instant>,
    /// first and last output of the current run
    run: Option<(Instant, Instant)>,
}

/// output this soon after a keystroke is its echo or the screen's answer to it
const ECHO: Duration = Duration::from_secs(1);
/// a pause this long ends a run
const QUIET: Duration = Duration::from_secs(3);
/// a run this long is work, not a redraw
const WORK: Duration = Duration::from_millis(1500);

impl Activity {
    pub fn typed(&mut self, now: Instant) {
        (self.armed, self.answered, self.typed, self.run) = (true, true, Some(now), None);
    }

    pub fn arm(&mut self) {
        self.armed = true;
    }

    pub fn output(&mut self, now: Instant) {
        if self.typed.is_some_and(|t| now.duration_since(t) < ECHO) {
            return;
        }
        self.run = match self.run {
            Some((start, last)) if now.duration_since(last) < QUIET => Some((start, now)),
            _ => Some((now, now)),
        };
    }

    /// Some(true) once when work has gone quiet, Some(false) when the person typed: only an answer ends a wait,
    /// so a hook that already said "waits" is not undone by the last output of the same turn
    pub fn tick(&mut self, now: Instant) -> Option<bool> {
        if std::mem::take(&mut self.answered) {
            return Some(false);
        }
        let (start, last) = self.run?;
        if !self.armed {
            self.run = None;
            return None;
        }
        if now.duration_since(last) < QUIET {
            return None;
        }
        self.run = None;
        (last.duration_since(start) >= WORK).then_some(true)
    }
}

pub struct Term {
    ring: Mutex<Ring>,
    tx: broadcast::Sender<Chunk>,
    writer: Mutex<Box<dyn Write + Send>>,
    master: Mutex<Box<dyn MasterPty + Send>>,
    pid: u32,
    exit: Mutex<Option<i32>>,
    done: tokio::sync::watch::Receiver<bool>,
    activity: Mutex<Activity>,
    /// the program's own name, for notices: "claude", "hermes"
    pub exe: String,
}

struct NotifyOnDrop(tokio::sync::watch::Sender<bool>);

impl Drop for NotifyOnDrop {
    fn drop(&mut self) {
        let _ = self.0.send(true);
    }
}

/// signal a whole process group; true when the group had a member to signal
#[cfg(unix)]
fn killpg(sig: &str, pid: u32) -> bool {
    // a terminal's shell leads a session; its jobs (own groups once job control is on) stay in it, and a shell that does not
    // pass HUP on (dash) would leave them running, so the session's members get the signal too
    let script = "r=1; kill -s \"$0\" -- \"-$1\" 2>/dev/null && r=0; \
        if [ \"$0\" = 0 ]; then pgrep -s \"$1\" >/dev/null 2>&1 && r=0; else pkill -\"$0\" -s \"$1\" 2>/dev/null && r=0; fi; exit $r";
    std::process::Command::new("sh").args(["-c", script, sig, &pid.to_string()]).status().is_ok_and(|s| s.success())
}

/// ends the process and its child tree on Windows; taskkill /T without /F asks first, /F forces it
#[cfg(not(unix))]
fn killpg(sig: &str, pid: u32) -> bool {
    use std::process::{Command, Stdio};
    if sig == "0" {
        return false;
    }
    let pid = pid.to_string();
    let run = |args: &[&str]| Command::new("taskkill").args(args).stdout(Stdio::null()).stderr(Stdio::null()).status().is_ok_and(|s| s.success());
    (sig != "KILL" && run(&["/T", "/PID", &pid])) || run(&["/F", "/T", "/PID", &pid])
}

/// KILL for whatever is left of a process group whose leader is gone
pub(crate) fn kill_leftovers(pid: u32) {
    killpg("KILL", pid);
}

/// TERM to a process group, KILL after up to 2 seconds; returns as soon as no member remains
pub async fn kill_group(pid: u32) {
    if killpg("TERM", pid) {
        for _ in 0..40 {
            tokio::time::sleep(Duration::from_millis(50)).await;
            if !killpg("0", pid) {
                return;
            }
        }
        killpg("KILL", pid);
    }
}

/// stops a tokio child process group and reaps the child leader so signal polling does not see a zombie
pub(crate) async fn kill_child_group(pid: u32, child: &mut tokio::process::Child) {
    if killpg("TERM", pid) {
        let mut gone = false;
        for _ in 0..40 {
            tokio::time::sleep(Duration::from_millis(50)).await;
            let _ = child.try_wait();
            if !killpg("0", pid) {
                gone = true;
                break;
            }
        }
        if !gone {
            killpg("KILL", pid);
        }
    }
    let _ = child.wait().await;
}

impl Term {
    #[cfg(all(test, unix))]
    pub fn spawn(cmd: &[String], cwd: Option<&str>, cap: usize, on_exit: impl FnOnce(i32) + Send + 'static) -> Result<Arc<Term>, String> {
        Term::spawn_env(cmd, cwd, &[], cap, on_exit)
    }

    /// Starts `cmd` in a pty. The child is a session leader, so its pid is also its process group.
    pub fn spawn_env(cmd: &[String], cwd: Option<&str>, env: &[(&str, String)], cap: usize, on_exit: impl FnOnce(i32) + Send + 'static) -> Result<Arc<Term>, String> {
        let pair = native_pty_system().openpty(PtySize { rows: 30, cols: 100, pixel_width: 0, pixel_height: 0 }).map_err(|e| format!("No terminal could be opened: {e}"))?;
        let mut b = CommandBuilder::new(cmd.first().ok_or("The command is empty.")?);
        b.args(&cmd[1..]);
        b.env("TERM", "xterm-256color");
        // hi.ai started from inside an agent session must not hand that session on: Claude Code then runs as its
        // child and keeps no transcript, so the session view stays empty
        for (k, _) in std::env::vars_os() {
            if k.to_str().is_some_and(inherited_session) {
                b.env_remove(&k);
            }
        }
        // an empty value takes the variable out (a pane on another model must not carry the person's own key)
        for (k, v) in env {
            if v.is_empty() {
                b.env_remove(k);
            } else {
                b.env(k, v);
            }
        }
        if let Some(d) = cwd {
            b.cwd(d);
        }
        let mut child = pair.slave.spawn_command(b).map_err(|e| format!("The command could not start: {e}. Check it in agents.json."))?;
        drop(pair.slave);
        let mut reader = pair.master.try_clone_reader().map_err(|e| e.to_string())?;
        let writer = pair.master.take_writer().map_err(|e| e.to_string())?;
        let (tx, _) = broadcast::channel(1024);
        let (done_tx, done_rx) = tokio::sync::watch::channel(false);
        let t = Arc::new(Term {
            ring: Mutex::new(Ring::new(cap)),
            tx,
            writer: Mutex::new(writer),
            master: Mutex::new(pair.master),
            pid: child.process_id().ok_or("The process has no id.")?,
            exit: Mutex::new(None),
            done: done_rx,
            activity: Mutex::default(),
            exe: cmd.first().map(|c| c.rsplit(['/', '\\']).next().unwrap_or(c).to_string()).unwrap_or_default(),
        });
        let r = t.clone();
        std::thread::spawn(move || {
            let mut buf = [0u8; 8192];
            let mut asked = false;
            while let Ok(n @ 1..) = reader.read(&mut buf) {
                let mut data = buf[..n].to_vec();
                // ConPTY holds the program until its terminal answers the cursor query it sends first; the page's own
                // terminal must not answer it a second time, so it is taken out of the output
                if cfg!(windows) && !asked {
                    if let Some(i) = data.windows(4).position(|w| w == b"\x1b[6n") {
                        asked = true;
                        data.drain(i..i + 4);
                        let mut w = lock(&r.writer);
                        let _ = w.write_all(b"\x1b[1;1R").and_then(|_| w.flush());
                        if data.is_empty() {
                            continue;
                        }
                    }
                }
                // push and send under one lock, so a viewer never misses or repeats a byte
                let mut ring = lock(&r.ring);
                ring.push(&data);
                let _ = r.tx.send(Some(data));
                lock(&r.activity).output(Instant::now());
            }
        });
        let w = t.clone();
        std::thread::spawn(move || {
            let _done = NotifyOnDrop(done_tx);
            let code = child.wait().map_or(-1, |s| s.exit_code().cast_signed());
            // let the reader drain what the process wrote last
            std::thread::sleep(Duration::from_millis(200));
            *lock(&w.exit) = Some(code);
            let _ = w.tx.send(None);
            on_exit(code);
        });
        Ok(t)
    }

    /// the whole buffer so far, and the live output after it
    pub fn attach(&self) -> (Vec<u8>, broadcast::Receiver<Chunk>) {
        let ring = lock(&self.ring);
        (ring.bytes(), self.tx.subscribe())
    }

    /// the terminal's device, such as /dev/pts/3: Hermes keys its per-terminal session record by it
    // shortcut: unix only; on Windows Hermes keys it by WT_SESSION, add that when hi.ai runs Hermes there
    pub fn tty(&self) -> Option<std::path::PathBuf> {
        #[cfg(unix)]
        return lock(&self.master).tty_name();
        #[cfg(not(unix))]
        None
    }

    /// a program other than the shell itself holds the terminal (the shell is its own group leader)
    // shortcut: unix only; on Windows a shell always counts as idle, add a process check when Close must ask there
    pub fn foreground_busy(&self) -> bool {
        #[cfg(unix)]
        return lock(&self.master).process_group_leader().is_some_and(|g| g.cast_unsigned() != self.pid);
        #[cfg(not(unix))]
        false
    }

    pub fn exit_code(&self) -> Option<i32> {
        *lock(&self.exit)
    }

    /// the agent got a task at start, so its first turn counts as work
    pub fn arm(&self) {
        lock(&self.activity).arm();
    }

    /// see Activity::tick
    pub fn waits(&self) -> Option<bool> {
        lock(&self.activity).tick(Instant::now())
    }

    pub fn input(&self, bytes: &[u8]) {
        lock(&self.activity).typed(Instant::now());
        let mut w = lock(&self.writer);
        let _ = w.write_all(bytes).and_then(|_| w.flush());
    }

    pub fn resize(&self, cols: u16, rows: u16) {
        if (2..=500).contains(&cols) && (2..=300).contains(&rows) {
            let _ = lock(&self.master).resize(PtySize { rows, cols, pixel_width: 0, pixel_height: 0 });
        }
    }

    /// TERM to the whole process group; a quarter of a second later HUP, which an interactive shell honours and
    /// passes on to its jobs (it ignores TERM); KILL after 3 seconds if anything is left. Agent programs keep their 3 s
    /// to save a session; a plain shell is gone within a second.
    pub async fn stop(&self) {
        // an exited child's pid may belong to someone else by now
        if self.exit_code().is_some() || !killpg("TERM", self.pid) {
            return;
        }
        let mut waited = Duration::ZERO;
        let mut hung_up = false;
        while waited < KILL_AFTER {
            tokio::time::sleep(Duration::from_millis(50)).await;
            waited += Duration::from_millis(50);
            if !self.group_alive() {
                return;
            }
            if !hung_up && waited >= HUP_AFTER {
                hung_up = true;
                killpg("HUP", self.pid);
            }
        }
        killpg("KILL", self.pid);
    }

    pub fn group_alive(&self) -> bool {
        killpg("0", self.pid)
    }

    /// waits until the child has exited and its exit handler has finished
    pub async fn wait_done(&self) {
        let mut rx = self.done.clone();
        while !*rx.borrow_and_update() {
            if rx.changed().await.is_err() {
                break;
            }
        }
    }
}

/// The page that talks to a terminal must be served by this very server. Another site in the same
/// browser sends its own Origin, so it is refused. A request with no Origin is refused too.
pub fn origin_ok(headers: &HeaderMap, addr: &str) -> bool {
    origin_ok_with(headers, addr, &extra_hosts())
}

fn origin_ok_with(headers: &HeaderMap, addr: &str, extra: &[String]) -> bool {
    let Some(origin) = headers.get(header::ORIGIN).and_then(|v| v.to_str().ok()) else { return false };
    let Some(host) = origin.strip_prefix("http://") else { return false };
    let port = addr.rsplit_once(':').map_or("", |(_, p)| p);
    let local = is_loopback(addr) && [format!("localhost:{port}"), format!("127.0.0.1:{port}"), format!("[::1]:{port}")].iter().any(|h| h == host);
    host == addr || local || extra.iter().any(|h| h.eq_ignore_ascii_case(host))
}

/// the other names the person lets reach hi.ai (HI_AI_HOSTS, comma separated): the Host check and the Origin check take the same
pub fn extra_hosts() -> Vec<String> {
    std::env::var("HI_AI_HOSTS").unwrap_or_default().split(',').map(|h| h.trim().to_string()).filter(|h| !h.is_empty()).collect()
}

pub fn is_loopback(addr: &str) -> bool {
    addr.parse::<std::net::SocketAddr>().is_ok_and(|a| a.ip().is_loopback())
}

/// a plain http address of a service on this computer; `http://localhost.example.com` is someone else's
pub fn is_local_http(base: &str) -> bool {
    reqwest::Url::parse(base).is_ok_and(|u| u.scheme() == "http" && matches!(u.host_str(), Some("127.0.0.1" | "localhost" | "[::1]")))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// a name let in with HI_AI_HOSTS may send changes too, not only read (ultra review, 16 Nov)
    #[test]
    fn a_page_under_an_extra_host_name_may_send_changes() {
        let from = |o: &str| {
            let mut h = HeaderMap::new();
            h.insert(header::ORIGIN, o.parse().unwrap());
            h
        };
        let extra = ["Hi.lan:8650".to_string()];
        assert!(origin_ok_with(&from("http://hi.lan:8650"), "127.0.0.1:8650", &extra));
        assert!(origin_ok_with(&from("http://[::1]:8650"), "127.0.0.1:8650", &[]));
        assert!(!origin_ok_with(&from("http://hi.lan:8650"), "127.0.0.1:8650", &[]));
        assert!(!origin_ok_with(&from("http://other.test:8650"), "127.0.0.1:8650", &extra));
    }

    /// a page that joins a running terminal gets its old output first; fed straight into xterm.js, the answers to the
    /// questions in it were typed into the agent on every page load (14 Nov: "]11;rgb:…" in the Hermes prompt)
    #[test]
    fn a_page_with_a_terminal_writes_the_old_output_without_answering_it() {
        let web = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("web");
        let text = |f: &std::path::Path| std::fs::read_to_string(f).unwrap_or_default();
        assert!(text(&web.join("menu.html")).contains("window.hiaiTermFeed ="));
        let with_terminal: Vec<_> = std::fs::read_dir(&web).unwrap().flatten().map(|f| f.path()).filter(|f| text(f).contains("new Terminal(")).collect();
        assert!(with_terminal.len() >= 3, "{with_terminal:?}");
        for f in with_terminal {
            let t = text(&f);
            assert!(t.contains("hiaiTermFeed(") && t.contains(".quiet &&") && !t.contains("erm.write(new Uint8Array"), "{f:?} feeds a terminal without the guard");
        }
    }

    /// S75: the app window lays a page out before it has a size of its own. A Cockpit terminal fitted and connected
    /// then was 2 columns by 1 row, and the old output its link replayed stayed in two letter rows (14 Nov, the stage)
    #[test]
    fn a_terminal_opened_before_the_window_has_a_size_waits_for_one_before_it_fits_and_connects() {
        let web = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("web");
        let text = |f: &str| std::fs::read_to_string(web.join(f)).unwrap_or_default();
        assert!(text("menu.html").contains("window.hiaiTermSized = (box, go) => { const ok = () => innerWidth > 0 && box.clientWidth > 0;"));
        let idea = text("idea.html");
        let show = idea.split("function paneShow(").nth(1).and_then(|s| s.split("\nfunction ").next()).unwrap_or_default();
        let (before, after) = show.split_once("hiaiTermSized(p.box, ").expect("paneShow waits for a size");
        assert!(!before.contains("fit.fit()") && !before.contains("paneConnect("), "paneShow fits or connects before the window has a size");
        assert!(after.contains("p.fit.fit(); paneConnect(p, id, mine)"));
    }

    /// S85: the GPU renderer left rows of a second Cockpit terminal empty (opencode beside opencode, 15 Nov clip) and a
    /// whole pane in the app window on the build machine, while the terminal itself held the text
    #[test]
    fn a_second_terminal_in_the_cockpit_is_drawn_by_the_plain_renderer_like_the_board_and_the_drawer() {
        let web = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("web");
        for f in ["idea.html", "board.html", "drawer.js"] {
            let t = std::fs::read_to_string(web.join(f)).unwrap_or_default();
            assert!(t.contains("new Terminal(") && !t.contains("Webgl") && !t.contains("addon-webgl"), "{f} loads the GPU renderer");
        }
    }

    /// S85: at 1440 two Cockpit terminals stacked and three never fit; with two or more the terminals take the whole width
    #[test]
    fn two_cockpit_terminals_stand_side_by_side_and_three_fit_at_1440() {
        let idea = std::fs::read_to_string(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("web/idea.html")).unwrap_or_default();
        assert!(idea.contains(".ws:has(.pane + .pane){grid-template-columns:minmax(0,1fr)}"));
        assert!(idea.contains(".panes{display:grid;grid-template-columns:repeat(auto-fit,minmax(min(100%,340px),1fr))"));
    }

    /// S76: every terminal page gets the Copy and Export icons and the Ctrl+Shift+C key from the one shared helper
    #[test]
    fn every_terminal_has_copy_and_export_and_keeps_ctrl_c_for_the_program() {
        let web = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("web");
        let text = |f: &str| std::fs::read_to_string(web.join(f)).unwrap_or_default();
        let menu = text("menu.html");
        assert!(menu.contains("window.hiaiTermTools =") && menu.contains("window.hiaiTermText =") && menu.contains("window.hiaiCopy ="));
        assert!(menu.contains("/conversation") && menu.contains("hiaiTermMarkdown(text, m, conv)"), "export asks the server for the conversation");
        assert!(menu.contains("e.code === 'KeyC'") && menu.contains("return false") && !menu.contains("KeyC' && !e.shiftKey"), "only Ctrl+Shift+C is taken");
        for f in ["idea.html", "board.html", "drawer.js"] {
            let t = text(f);
            assert!(t.contains("hiaiTermTools(") && t.contains("hiaiTermKeys("), "{f} lacks the icons or the keys");
        }
        assert!(text("drawer.js").contains("{ id, agent: 'shell', folder }"));
        for k in [
            "registerLinkProvider",
            "term.selectAll()",
            "term.clear()",
            "scrollToBottom()",
            "scrollToTop()",
            "e.code === 'KeyA'",
            "e.code === 'KeyK'",
            "hiaiTermFind",
            "e.code === 'KeyF'",
            "btn('Find'",
            "hiaiTermFont",
            "Digit0",
            "hi.ai.termfont",
        ] {
            assert!(menu.contains(k), "menu.html lacks terminal key {k}");
        }
        assert!(text("ui.css").contains(".termfind{") && !menu.contains("font:inherit"), "the find box wears the design colours, not the browser grey");
    }

    /// S76 rest: wrapped links, the right click menu, the bell (no sound) and find across a buffer switch come from the one shared helper
    #[test]
    fn every_terminal_has_wrapped_links_a_context_menu_a_silent_bell_and_find_on_the_alternate_screen() {
        let web = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("web");
        let text = |f: &str| std::fs::read_to_string(web.join(f)).unwrap_or_default();
        let menu = text("menu.html");
        for k in [
            "isWrapped",
            "window.hiaiTermMenu =",
            "role', 'menuitem'",
            "'ContextMenu'",
            "e.key === 'Escape'",
            "term.paste(",
            "window.hiaiTermBell =",
            "term.onBell(",
            "hiai-bell",
            "term.buffer.onBufferChange(",
        ] {
            assert!(menu.contains(k), "menu.html lacks {k}");
        }
        assert!(!menu.contains("new Audio") && !menu.contains("AudioContext"), "the bell makes no sound");
        let css = text("ui.css");
        assert!(css.contains(".termmenu{") && css.contains(".termbell{"));
        assert!(text("idea.html").contains("addEventListener('hiai-bell'"), "the Cockpit marks the tab of a terminal that rang out of view");
    }

    /// S76: on a phone, the board terminal fills the visual viewport above a thumb bar with keys, mic gating, and read-only enforcement
    #[test]
    fn the_board_page_has_the_phone_terminal_bar_keys_mic_and_read_only_rules() {
        let web = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("web");
        let text = |f: &str| std::fs::read_to_string(web.join(f)).unwrap_or_default();
        let board = text("board.html");
        for need in ["id=\"termbar\"", "id=\"termro\"", "id=\"reply\"", "id=\"replytext\"", "id=\"replysend\"", "id=\"replymic\"", "id=\"keys\""] {
            assert!(board.contains(need), "board.html lacks {need}");
        }
        for key in ["['Esc', '\\x1b']", "['Tab', '\\t']", "['Ctrl+C', '\\x03']", "['Up', '\\x1b[A']", "['Down', '\\x1b[B']", "['Enter', '\\r']"] {
            assert!(board.contains(key), "board.html lacks key {key}");
        }
        assert!(board.contains("visualViewport") && board.contains("fit.fit()"), "board.html does not refit on visualViewport changes");
        assert!(board.contains("data.read_only") && board.contains("disableStdin"), "board.html does not follow read_only");
        assert!(
            board.contains("hiVoice(document.getElementById('replymic'), document.getElementById('replytext'), document.getElementById('replymsg'), {readyOnly: true, icon: true})"),
            "board.html does not wire #replymic through hiVoice"
        );
        let voice = text("voice.js");
        assert!(voice.contains("canUse") && voice.contains("ui.readyOnly") && voice.contains("d.ready"), "voice.js does not gate the mic button on voice setup");
        let ui_css = text("ui.css");
        // a transform on main would move the fixed terminal with it, so main never animates
        assert!(!ui_css.contains("body>main{animation") && !ui_css.contains("@keyframes hi-in"), "ui.css animates main, which moves an open terminal");
        let head = board.split("</head>").next().unwrap_or("");
        assert!(head.contains("--vv-h") && head.contains("--vv-top"), "board.html does not set --vv-h and --vv-top before first paint");
    }

    /// E26: cockpit action buttons send compact_key per character and show Hermes prerequisites in button titles
    #[test]
    fn cockpit_page_uses_compact_key_and_hermes_button_hints() {
        let web = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("web");
        let idea = std::fs::read_to_string(web.join("idea.html")).unwrap_or_default();
        assert!(idea.contains("k.compact_key") && idea.contains("keysIn(c, k.compact_key)"), "idea.html does not send compact_key via keysIn");
        assert!(idea.contains("Presses ctrl+x c"), "idea.html lacks ctrl+x c Compact title");
        assert!(idea.contains("needs 4 messages") && idea.contains("needs a first answer"), "idea.html lacks Hermes Compact/Context notes");
        assert!(
            idea.contains("s.window") && idea.contains("tokens of ") && idea.contains("agy own count adds its skills and subagents") && idea.contains("window unknown"),
            "idea.html lacks E20 context bar and window titles"
        );
    }

    /// a flood of 50 000 lines in small chunks reaches the page in a few bounded messages, in order and whole
    #[tokio::test]
    async fn a_flood_is_coalesced_into_bounded_messages() {
        let (tx, mut rx) = broadcast::channel::<Chunk>(1024);
        let want: Vec<u8> = (0..50_000).flat_map(|i| format!("line {i}\n").into_bytes()).collect();
        let sender = tokio::spawn(async move {
            for i in 0..50_000 {
                let _ = tx.send(Some(format!("line {i}\n").into_bytes()));
                if i % 500 == 0 {
                    tokio::task::yield_now().await;
                }
            }
            let _ = tx.send(None);
        });
        let (mut got, mut messages) = (Vec::new(), 0);
        loop {
            match rx.recv().await {
                Ok(Some(b)) => {
                    let (m, ended) = coalesce(&mut rx, b).await.expect("no lag in this test");
                    assert!(m.len() < BATCH_MAX + 64, "a message stays bounded");
                    got.extend(m);
                    messages += 1;
                    if ended {
                        break;
                    }
                }
                Ok(None) => break,
                Err(e) => panic!("{e}"),
            }
        }
        sender.await.unwrap();
        assert!(messages < 500, "{messages} messages for 50 000 chunks");
        assert!(got == want, "every byte, in order");
    }

    /// a viewer that fell behind while a message was gathered is closed (it reconnects and replays the buffer), never
    /// handed a message with a hole in it
    #[tokio::test]
    async fn a_lagging_viewer_is_closed_not_given_a_gap() {
        let (tx, mut rx) = broadcast::channel::<Chunk>(4);
        for i in 0..10u8 {
            let _ = tx.send(Some(vec![i; BUSY_CHUNK]));
        }
        let first = match rx.recv().await {
            Err(broadcast::error::RecvError::Lagged(_)) => rx.recv().await.unwrap().unwrap(),
            other => panic!("{other:?}"),
        };
        assert!(coalesce(&mut rx, first).await.is_some(), "what is still held arrives whole");
        let first = vec![0; BUSY_CHUNK];
        for i in 0..10u8 {
            let _ = tx.send(Some(vec![i; 8]));
        }
        assert!(coalesce(&mut rx, first).await.is_none(), "a gap closes the viewer");
    }

    #[test]
    fn only_the_parent_session_is_left_out() {
        for k in ["CLAUDECODE", "CLAUDE_CODE_CHILD_SESSION", "CLAUDE_CODE_SESSION_ID", "CLAUDE_CODE_BRIDGE_SESSION_ID", "CLAUDE_CODE_MESSAGING_TOKEN", "CLAUDE_CODE_ENTRYPOINT"] {
            assert!(inherited_session(k), "{k}");
        }
        for k in ["CLAUDE_CODE_USE_BEDROCK", "CLAUDE_CONFIG_DIR", "ANTHROPIC_API_KEY", "PATH"] {
            assert!(!inherited_session(k), "{k}");
        }
    }

    #[cfg(unix)]
    fn sh(script: &str) -> Vec<String> {
        ["sh", "-c", script].map(String::from).to_vec()
    }

    #[cfg(unix)]
    async fn until(t: &Term, f: impl Fn(&str) -> bool) -> String {
        // 20 s: GitHub's macOS runner needed more than 5 s to echo 40 lines (16 Nov)
        for _ in 0..400 {
            let s = String::from_utf8_lossy(&t.attach().0).into_owned();
            if f(&s) {
                return s;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        panic!("not seen in time: {:?}", String::from_utf8_lossy(&t.attach().0));
    }

    #[test]
    fn the_ring_keeps_the_newest_bytes_in_order() {
        let mut r = Ring::new(10);
        r.push(b"abcdef");
        assert_eq!(r.bytes(), b"abcdef");
        r.push(b"ghijkl");
        assert_eq!(r.bytes(), b"cdefghijkl");
        r.push(&[b'x'; 25]);
        assert_eq!(r.bytes(), [b'x'; 10]);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn typed_input_reaches_the_process_and_the_replay_holds_it() {
        let t = Term::spawn(&sh("read a; echo got:$a"), None, 4096, |_| {}).unwrap();
        t.input(b"abc\n");
        until(&t, |s| s.contains("got:abc")).await;
        // a viewer that comes late gets the same bytes first
        let (old, _rx) = t.attach();
        assert!(String::from_utf8_lossy(&old).contains("got:abc"));
        for _ in 0..40 {
            if t.exit_code().is_some() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        assert_eq!(t.exit_code(), Some(0));
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_reconnect_replays_every_line_in_order() {
        let t = Term::spawn(&sh("for i in $(seq 1 400); do echo line $i; sleep 0.002; done"), None, RING_CAP, |_| {}).unwrap();
        let (first, mut rx) = t.attach();
        let mut seen = first;
        // read a part, then leave
        while seen.iter().filter(|b| **b == b'\n').count() < 100 {
            if let Ok(Some(c)) = rx.recv().await {
                seen.extend(c);
            }
        }
        drop(rx);
        let s = until(&t, |s| s.contains("line 400")).await;
        let lines: Vec<&str> = s.lines().collect();
        let want: Vec<String> = (1..=400).map(|i| format!("line {i}")).collect();
        assert_eq!(lines, want);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn stop_ends_the_whole_process_group() {
        let t = Term::spawn(&sh("sleep 300 & sleep 300 & wait"), None, 4096, |_| {}).unwrap();
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert!(t.group_alive());
        t.stop().await;
        for _ in 0..40 {
            if !t.group_alive() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        assert!(!t.group_alive());
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn stop_ends_an_interactive_shell_and_its_background_job_within_two_seconds() {
        for shell in [["bash", "--norc", "-i"], ["sh", "-i", ""]] {
            interactive_shell_stops(shell.iter().filter(|a| !a.is_empty()).map(|a| a.to_string()).collect()).await;
        }
    }

    #[cfg(unix)]
    async fn interactive_shell_stops(shell: Vec<String>) {
        let dir = std::env::temp_dir().join(format!("hiai-term-hup-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let pid_file = dir.join("job");
        let t = Term::spawn(&shell, None, 4096, |_| {}).unwrap();
        t.input(format!("sleep 300 & echo $! > '{}'\n", pid_file.display()).as_bytes());
        for _ in 0..250 {
            if std::fs::read_to_string(&pid_file).is_ok_and(|p| p.trim().parse::<u32>().is_ok()) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        let job: u32 = std::fs::read_to_string(&pid_file).unwrap().trim().parse().unwrap();
        let began = std::time::Instant::now();
        t.stop().await;
        t.wait_done().await;
        let took = began.elapsed();
        // the job has its own group (job control); the shell's HUP ended it
        let gone = |pid: u32| !std::process::Command::new("kill").args(["-0", &pid.to_string()]).stderr(std::process::Stdio::null()).status().unwrap().success();
        let mut job_gone = gone(job);
        for _ in 0..25 {
            if job_gone {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
            job_gone = gone(job);
        }
        println!("interactive {} stop took {took:?}", shell[0]);
        // 2 s, not 1: a busy machine slows the shell; the KILL that would end it by force comes at 3 s
        assert!(took < Duration::from_secs(2), "stop took {took:?}");
        assert!(job_gone, "the background job of {} lives", shell[0]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn stop_after_exit_signals_nothing() {
        // the shell ends at once but leaves a member in its group; a reused pid would look just like this
        let t = Term::spawn(&sh("trap '' HUP; sleep 300 & exit 0"), None, 4096, |_| {}).unwrap();
        until_exit(&t).await;
        t.stop().await;
        assert!(t.group_alive(), "stop must not signal a group after exit");
        killpg("KILL", t.pid);
    }

    #[cfg(unix)]
    async fn until_exit(t: &Term) {
        for _ in 0..100 {
            if t.exit_code().is_some() {
                return;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        panic!("no exit");
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn stop_kills_a_process_that_ignores_term() {
        // wait for the real events, not a fixed time: the trap is in place when the marker file exists, and the group
        // is gone when the killed child has been reaped (a zombie still answers kill -0)
        let dir = std::env::temp_dir().join(format!("hiai-term-trap-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let marker = dir.join("trapped");
        let script = format!("trap '' TERM; touch '{}'; while true; do sleep 1; done", marker.display());
        let t = Term::spawn(&sh(&script), None, 4096, |_| {}).unwrap();
        for _ in 0..500 {
            if marker.exists() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert!(marker.exists(), "the shell did not set its trap within 10 s");
        t.stop().await;
        for _ in 0..500 {
            if !t.group_alive() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert!(!t.group_alive(), "the group was still there 10 s after stop");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn only_our_own_page_may_drive_a_terminal() {
        let h = |o: Option<&str>| {
            let mut m = HeaderMap::new();
            if let Some(o) = o {
                m.insert(header::ORIGIN, o.parse().unwrap());
            }
            m
        };
        let a = "127.0.0.1:8650";
        assert!(origin_ok(&h(Some("http://127.0.0.1:8650")), a));
        assert!(origin_ok(&h(Some("http://localhost:8650")), a));
        assert!(!origin_ok(&h(Some("http://evil.example")), a));
        assert!(!origin_ok(&h(Some("http://127.0.0.1:9999")), a));
        assert!(!origin_ok(&h(Some("https://127.0.0.1:8650")), a));
        assert!(!origin_ok(&h(Some("null")), a));
        assert!(!origin_ok(&h(None), a));
        assert!(!origin_ok(&h(Some("http://localhost:8650")), "0.0.0.0:8650"));
        assert!(origin_ok(&h(Some("http://192.168.1.5:8650")), "192.168.1.5:8650"));
        assert!(is_loopback(a) && !is_loopback("0.0.0.0:8650") && !is_loopback("192.168.1.5:8650"));
        assert!(["http://localhost:8080/v1", "http://127.0.0.1:9", "http://[::1]:1/v1"].iter().all(|b| is_local_http(b)));
        assert!(!["http://localhost.example.com/v1", "http://127.0.0.1.example.com", "https://localhost", "localhost:80"].iter().any(|b| is_local_http(b)));
    }

    #[test]
    fn work_that_goes_quiet_waits_once_and_echoes_or_blips_never_do() {
        let t0 = Instant::now();
        let at = |ms: u64| t0 + Duration::from_millis(ms);
        let mut a = Activity::default();
        // a fresh agent draws its start screen for 2 s before anyone typed: not a turn
        a.output(at(0));
        a.output(at(2000));
        assert_eq!(a.tick(at(5500)), None);
        let t0 = t0 + Duration::from_secs(10);
        let at = |ms: u64| t0 + Duration::from_millis(ms);
        // the person types: echo, then a spinner for 4 s, then silence
        a.typed(at(0));
        assert_eq!(a.tick(at(100)), Some(false));
        a.output(at(50));
        for ms in (1200..5200).step_by(500) {
            a.output(at(ms));
        }
        assert_eq!(a.tick(at(5000)), None, "still working");
        assert_eq!(a.tick(at(7000)), None, "quiet for 2 s only");
        assert_eq!(a.tick(at(8200)), Some(true), "quiet for 3 s after work");
        assert_eq!(a.tick(at(9200)), None, "said once");
        // a status line blip or a redraw after a resize is not work
        a.output(at(20_000));
        a.output(at(20_300));
        assert_eq!(a.tick(at(24_000)), None);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn spawned_terminals_inherit_no_proxy_local_and_existing_hosts() {
        if std::env::var_os("HIAI_TERM_NOPROXY_SUBTEST").is_none() {
            let exe = std::env::current_exe().unwrap();
            let name = format!("{}::spawned_terminals_inherit_no_proxy_local_and_existing_hosts", module_path!().split_once("::").map_or("", |x| x.1));
            let out = std::process::Command::new(exe).args(["--exact", &name, "--nocapture"]).env("HIAI_TERM_NOPROXY_SUBTEST", "1").env_remove("NO_PROXY").env_remove("no_proxy").output().unwrap();
            assert!(out.status.success(), "subtest failed:\n{}\n{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
            return;
        }
        std::env::set_var("NO_PROXY", "corp.example");
        std::env::set_var("no_proxy", "other.example");
        crate::desktop::no_proxy_local();
        let t = Term::spawn_env(&sh("printf 'U=%s|\\nL=%s|END\\n' \"$NO_PROXY\" \"$no_proxy\""), None, &[], 4096, |_| {}).unwrap();
        let out = until(&t, |s| s.contains("|END")).await;
        let want = "corp.example,other.example,127.0.0.1,localhost,::1";
        assert!(out.contains(&format!("U={want}|")) && out.contains(&format!("L={want}|END")), "{out:?}");
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn wait_done_waits_for_the_exit_handler() {
        let ran = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let r2 = ran.clone();
        let t = Term::spawn(&sh("sleep 60"), None, 4096, move |_| {
            std::thread::sleep(Duration::from_millis(150));
            r2.store(true, std::sync::atomic::Ordering::SeqCst);
        })
        .unwrap();
        t.stop().await;
        tokio::time::timeout(Duration::from_secs(10), t.wait_done()).await.expect("wait_done timed out");
        assert!(ran.load(std::sync::atomic::Ordering::SeqCst));
    }
}

#[cfg(all(test, windows))]
mod windows_tests {
    use super::*;

    #[test]
    fn a_program_runs_in_the_windows_terminal_writes_a_file_and_ends() {
        let dir = std::env::temp_dir().join(format!("hiai-term-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let cmd: Vec<String> = ["sh", "-c", "echo hi > made.txt; echo out"].map(String::from).to_vec();
        let t = Term::spawn_env(&cmd, dir.to_str(), &[], 4096, |_| {}).unwrap();
        for _ in 0..100 {
            if t.exit_code().is_some() {
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        let out = String::from_utf8_lossy(&t.attach().0).into_owned();
        assert_eq!(t.exit_code(), Some(0), "{out:?}");
        assert!(out.contains("out") && !out.contains("\x1b[6n"), "{out:?}");
        assert!(dir.join("made.txt").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
