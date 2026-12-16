//! The desktop part: plain `hi-ai` and `hi-ai open`, the tray icon and `hi-ai desktop install|remove`. Linux only.
//! Two icons: `{hi}` marks the shortcut that starts the app, `{ai}` marks the running app (window and tray).
use crate::{agent::state_dir, budget::home_dir, look};
use std::{
    io::Write,
    net::{TcpStream, ToSocketAddrs},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::{Duration, Instant},
};

/// Every file hi.ai writes carries this text, so install never overwrites and remove never deletes a foreign file.
const MARK: &str = "X-hi-ai=1";
/// the Qt app window (needs python3 with PyQt6 WebEngine); without it the window is a Chromium app window
const WINDOW_PY: &str = include_str!("../desktop/window.py");
/// the title bar colours of each design for KDE, written by tools/designs.py; the window names the picked one
const SCHEMES: &[(&str, &str)] = &[
    ("css", include_str!("../desktop/hi-ai-css.colors")),
    ("html", include_str!("../desktop/hi-ai-html.colors")),
    ("javascript", include_str!("../desktop/hi-ai-javascript.colors")),
    ("python", include_str!("../desktop/hi-ai-python.colors")),
    ("rust", include_str!("../desktop/hi-ai-rust.colors")),
    ("shell", include_str!("../desktop/hi-ai-shell.colors")),
];
/// The tray's Quit asks the server to stop the same way Ctrl-C does.
pub static QUIT: tokio::sync::Notify = tokio::sync::Notify::const_new();

fn env_dir(name: &str, fallback: &str) -> PathBuf {
    match std::env::var(name) {
        Ok(v) if !v.is_empty() => PathBuf::from(v),
        _ => home_dir().join(fallback),
    }
}

/// this program's path; when an update replaced the file while it runs, Linux adds " (deleted)" and the new one sits at the old name
pub(crate) fn exe() -> std::io::Result<PathBuf> {
    let p = std::env::current_exe()?;
    Ok(p.to_str().and_then(|s| s.strip_suffix(" (deleted)")).map(PathBuf::from).unwrap_or(p))
}

/// Agents installed per person land in ~/.local/bin (Claude Code's own installer among them), and agent lines call them
/// by name; a start from the desktop menu may lack that folder on PATH. Called first thing, before any task runs.
pub(crate) fn add_local_bin() {
    let (Some(home), old) = (std::env::var_os("HOME"), std::env::var_os("PATH").unwrap_or_default()) else { return };
    let bin = PathBuf::from(home).join(".local/bin");
    let mut all: Vec<PathBuf> = std::env::split_paths(&old).collect();
    if !all.contains(&bin) {
        all.push(bin);
        if let Ok(p) = std::env::join_paths(all) {
            std::env::set_var("PATH", p);
        }
    }
}

const LOCAL_NO_PROXY: &str = "127.0.0.1,localhost,::1";

fn has_wildcard(items: &str) -> bool {
    items.split(',').map(str::trim).any(|s| s == "*")
}

fn push_unique(out: &mut Vec<String>, items: &str) {
    for item in items.split(',').map(str::trim).filter(|s| !s.is_empty()) {
        if !out.iter().any(|x| x.eq_ignore_ascii_case(item)) {
            out.push(item.to_string());
        }
    }
}

/// Merges comma-separated entries from `extra` onto `base` without duplicates, returning the joined value and
/// whether `extra` added any entry.
fn merge_csv(base: &str, extra: &str) -> (String, bool) {
    let mut out = Vec::new();
    push_unique(&mut out, base);
    let before = out.len();
    push_unique(&mut out, extra);
    (out.join(","), out.len() > before)
}

fn with_local_no_proxy(existing: &str) -> String {
    if has_wildcard(existing) {
        return "*".into();
    }
    merge_csv(existing, LOCAL_NO_PROXY).0
}

fn merge_no_proxy_vars(upper: Option<&str>, lower: Option<&str>) -> String {
    if upper.is_some_and(has_wildcard) || lower.is_some_and(has_wildcard) {
        return "*".into();
    }
    let base = upper.unwrap_or_default();
    let combined = match lower {
        Some(l) => merge_csv(base, l).0,
        None => base.to_string(),
    };
    with_local_no_proxy(&combined)
}

/// Loopback traffic (local model servers, the board relay, OpenViking, SearXNG) must bypass corporate proxies,
/// both in hi.ai's own reqwest clients and in the terminals it spawns. Called first thing in main before the runtime
/// starts, and again after `login_env`.
// shortcut: the system proxy of macOS and Windows is not read from these variables, so it is not covered; add it when someone on those systems reports it
pub(crate) fn no_proxy_local() {
    let merged = merge_no_proxy_vars(std::env::var("NO_PROXY").ok().as_deref(), std::env::var("no_proxy").ok().as_deref());
    // reqwest checks NO_PROXY first and curl checks no_proxy first, so keep both variables carrying every host;
    // on Windows env names are case-insensitive, so one write updates the single variable
    std::env::set_var("NO_PROXY", &merged);
    if cfg!(unix) {
        std::env::set_var("no_proxy", &merged);
    }
}

/// S64: a start from a launcher (or from Finder on macOS, PATH=/usr/bin:/bin) lacks what the login shell sets up, so
/// agents installed by Homebrew, nvm or a shell rc are not found. hi.ai reads `$SHELL -ilc env` once at the server's
/// start, before anything probes for agents, and fills in what is missing. HI_AI_LOGIN_ENV=0 skips it.
pub(crate) fn login_env() {
    if std::env::var_os("HI_AI_LOGIN_ENV").is_some_and(|v| v == "0") {
        return;
    }
    let Some(shell) = std::env::var_os("SHELL").filter(|s| !s.is_empty()) else { return };
    let Some(out) = login_shell(Path::new(&shell), None) else { return };
    let now: Vec<(String, String)> = std::env::vars().collect();
    for (k, v) in login_vars(&now, &out) {
        std::env::set_var(k, v);
    }
}

/// the login shell's environment as it prints it (after a marker, so an rc that echoes cannot mix in), or None when
/// the shell fails or takes longer than 5 seconds; `home` only for the test
fn login_shell(shell: &Path, home: Option<&Path>) -> Option<String> {
    const MARK: &str = "__HIAI_LOGIN_ENV__";
    let mut c = Command::new(shell);
    // env -0 keeps values with line breaks whole; an env without -0 prints lines
    c.args(["-ilc", &format!("printf '\\n{MARK}\\n'; env -0 2>/dev/null || env")]).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null());
    if let Some(h) = home {
        c.env_clear().env("HOME", h).env("PATH", "/usr/bin:/bin");
    }
    let mut child = c.spawn().ok()?;
    let mut out = child.stdout.take()?;
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut b = Vec::new();
        let _ = std::io::Read::read_to_end(&mut out, &mut b);
        let _ = tx.send(b);
    });
    // an rc that waits for input or hangs must not hold hi.ai's start
    let Ok(b) = rx.recv_timeout(Duration::from_secs(5)) else {
        let _ = child.kill();
        let _ = child.wait();
        return None;
    };
    let _ = child.wait();
    let text = String::from_utf8_lossy(&b).into_owned();
    text.split_once(&format!("\n{MARK}\n")).map(|(_, env)| env.to_string())
}

/// what to set from the login environment: PATH keeps its own order and gets the login folders it lacks; any other
/// variable only where it is unset; never the shell's own bookkeeping
fn login_vars(now: &[(String, String)], login: &str) -> Vec<(String, String)> {
    let sep = if login.contains('\0') { '\0' } else { '\n' };
    let has = |k: &str| now.iter().any(|(n, _)| n == k);
    let mut set = Vec::new();
    for (k, v) in login.split(sep).filter_map(|l| l.split_once('=')) {
        if k.is_empty() || k.contains(char::is_whitespace) || ["PWD", "OLDPWD", "SHLVL", "_"].contains(&k) || k.starts_with("BASH_FUNC_") {
            continue;
        }
        if k == "PATH" {
            let mine = now.iter().find(|(n, _)| n == "PATH").map(|(_, p)| p.as_str()).unwrap_or_default();
            let mut all: Vec<PathBuf> = std::env::split_paths(mine).collect();
            let before = all.len();
            all.extend(std::env::split_paths(v).filter(|p| !p.as_os_str().is_empty()).collect::<Vec<_>>());
            let mut seen = std::collections::HashSet::new();
            all.retain(|p| seen.insert(p.clone()));
            if all.len() > before {
                if let Some(p) = std::env::join_paths(all).ok().and_then(|p| p.into_string().ok()) {
                    set.push((k.to_string(), p));
                }
            }
        } else if k == "NO_PROXY" || k == "no_proxy" {
            let mine = now.iter().find(|(n, _)| n == k).map(|(_, p)| p.as_str()).unwrap_or_default();
            if has_wildcard(mine) {
                continue;
            }
            if has_wildcard(v) {
                set.push((k.to_string(), "*".to_string()));
                continue;
            }
            let (merged, added) = merge_csv(mine, v);
            if added {
                set.push((k.to_string(), merged));
            }
        } else if !has(k) {
            set.push((k.to_string(), v.to_string()));
        }
    }
    set
}

pub(crate) fn data_home() -> PathBuf {
    env_dir("XDG_DATA_HOME", ".local/share")
}

pub(crate) fn addr() -> String {
    std::env::var("HI_AI_ADDR").unwrap_or_else(|_| "127.0.0.1:8650".into())
}

/// the window opens on the board: the cards and their agents are where the day's work is
fn url(addr: &str) -> String {
    format!("http://{}/idea", addr.replace("0.0.0.0", "127.0.0.1"))
}

// ---------- open ----------

pub(crate) fn answers(addr: &str) -> bool {
    addr.to_socket_addrs().ok().and_then(|mut a| a.next()).is_some_and(|a| TcpStream::connect_timeout(&a, Duration::from_millis(300)).is_ok())
}

/// Starts the server only when nothing answers, then waits for it. Returns true when it had to start one.
fn ensure_server(addr: &str, up: impl Fn(&str) -> bool, start: impl FnOnce() -> std::io::Result<()>, wait: Duration) -> Result<bool, String> {
    if up(addr) {
        return Ok(false);
    }
    start().map_err(|e| format!("cannot start the server: {e}"))?;
    let end = Instant::now() + wait;
    while Instant::now() < end {
        if up(addr) {
            return Ok(true);
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    Err(format!("the server did not answer on {addr} within {} s, see the log in {}", wait.as_secs(), state_dir().display()))
}

/// detached: its own session when `setsid` exists, else at least its own process group; no terminal, no stdin
pub(crate) fn detached(cmd: Command) -> Command {
    let prog = cmd.get_program().to_owned();
    let args: Vec<_> = cmd.get_args().map(|a| a.to_owned()).collect();
    let mut c = if which("setsid").is_some() {
        let mut c = Command::new("setsid");
        c.arg(&prog).args(&args);
        c
    } else {
        let mut c = Command::new(&prog);
        c.args(&args);
        #[cfg(unix)]
        std::os::unix::process::CommandExt::process_group(&mut c, 0);
        // CREATE_NEW_PROCESS_GROUP | CREATE_NO_WINDOW: a hidden console its own console children share, so git and the
        // agents open no window of their own (DETACHED_PROCESS would leave none, and each child would get a new one)
        #[cfg(windows)]
        std::os::windows::process::CommandExt::creation_flags(&mut c, 0x0000_0200 | 0x0800_0000);
        c
    };
    c.stdin(Stdio::null());
    c
}

fn which(name: &str) -> Option<PathBuf> {
    std::env::split_paths(&std::env::var_os("PATH")?).map(|d| d.join(name)).find(|p| p.is_file())
}

fn start_server() -> std::io::Result<()> {
    let log_dir = state_dir();
    std::fs::create_dir_all(&log_dir)?;
    let log = std::fs::OpenOptions::new().create(true).append(true).open(log_dir.join("server.log"))?;
    let args = ["--tray"];
    let mut c = detached({
        let mut c = Command::new(exe()?);
        c.args(args);
        c
    });
    c.stdout(log.try_clone()?).stderr(log).spawn().map(|_| ())
}

/// The app window command: its own profile so the window class applies and the person's browser is never touched.
fn window_cmd(browser: &[String], url: &str, profile: &Path) -> Command {
    let mut c = Command::new(&browser[0]);
    c.args(&browser[1..]);
    c.arg(format!("--app={url}")).arg("--class=hi-ai").arg(format!("--user-data-dir={}", profile.display()));
    c
}

/// the Qt window when its file is installed and Qt WebEngine imports
fn qt_window(url: &str) -> Option<Command> {
    let py = data_home().join("hi.ai/window.py");
    let ok = py.is_file() && Command::new("python3").args(["-c", "import PyQt6.QtWebEngineWidgets"]).stdout(Stdio::null()).stderr(Stdio::null()).status().is_ok_and(|s| s.success());
    ok.then(|| {
        let (id, c) = (look::design(), look::colours());
        let mut cmd = Command::new("python3");
        cmd.arg(py).arg(url).args([&id, &c.ground, &c.ink, &c.signal]);
        cmd
    })
}

/// the Tauri window program (desktop/window), next to this program first, then on PATH
fn find_window(next_to: Option<&Path>, path: &[PathBuf]) -> Option<PathBuf> {
    let name = if cfg!(windows) { "hi-ai-window.exe" } else { "hi-ai-window" };
    next_to.into_iter().chain(path.iter().map(PathBuf::as_path)).map(|d| d.join(name)).find(|p| p.is_file())
}

/// How long a window program may take to fail. One that exits with a failure inside this time did not open a window.
/// shortcut: a fixed bound, so a window that dies later is not retried; upgrade with a ready line from the window
const WINDOW_START: Duration = Duration::from_millis(1500);

/// Starts a window program and watches it for WINDOW_START. Err names why it did not start: a failure exit with the
/// last line it wrote to `log`. A program still running after the bound counts as started; its pid comes back.
fn start_window(c: Command, log: &Path) -> Result<u32, String> {
    let name = Path::new(c.get_program()).file_name().map_or("the window".into(), |f| f.to_string_lossy().into_owned());
    let err = log.parent().map_or(Ok(()), std::fs::create_dir_all).and_then(|_| std::fs::File::create(log));
    let mut child = detached(c).stdout(Stdio::null()).stderr(err.map_or(Stdio::null(), Stdio::from)).spawn().map_err(|e| format!("{name} did not run: {e}"))?;
    let until = Instant::now() + WINDOW_START;
    loop {
        match child.try_wait().map_err(|e| format!("{name}: {e}"))? {
            Some(st) if st.success() => return Ok(child.id()),
            Some(st) => {
                let code = st.code().map_or("a signal".to_string(), |c| format!("code {c}"));
                let last = std::fs::read_to_string(log).ok().and_then(|t| t.lines().rev().find(|l| !l.trim().is_empty()).map(|l| l.trim().chars().take(200).collect::<String>()));
                return Err(match last {
                    Some(l) => format!("{name} exited at once with {code}: {l}"),
                    None => format!("{name} exited at once with {code}"),
                });
            }
            None if Instant::now() >= until => return Ok(child.id()),
            None => std::thread::sleep(Duration::from_millis(20)),
        }
    }
}

/// Starts app windows in turn, each made only when reached: a window that fails at once hands over to the next one.
/// Err names each failure; an empty Err means none of the windows is installed.
fn first_app_window(tries: &[&dyn Fn() -> Option<Command>], log: &Path) -> Result<u32, Vec<String>> {
    let mut why = Vec::new();
    for make in tries {
        let Some(c) = make() else { continue };
        match start_window(c, log) {
            Ok(pid) => return Ok(pid),
            Err(e) => why.push(e),
        }
    }
    Err(why)
}

fn open_window(url: &str) -> std::io::Result<()> {
    let exe_dir = exe().ok().and_then(|e| e.parent().map(Path::to_path_buf));
    let path: Vec<PathBuf> = std::env::var_os("PATH").map(|p| std::env::split_paths(&p).collect()).unwrap_or_default();
    let log = state_dir().join("window.log");
    // an app window carries its own name, so the taskbar shows {ai}; a Chromium app window is named after its host,
    // and another app's launcher that claims that name puts its icon on hi.ai. Both app windows also hide into the tray.
    let tauri = || {
        find_window(exe_dir.as_deref(), &path).map(|p| {
            let mut c = Command::new(p);
            c.arg(url);
            c
        })
    };
    let qt = || qt_window(url);
    match first_app_window(&[&tauri, &qt], &log) {
        Ok(_) => return Ok(()),
        Err(why) if !why.is_empty() => eprintln!("the app window did not start: {}; trying the next way to open hi.ai", why.join("; ")),
        Err(_) => {}
    }
    // the person's default browser when it is of the Chromium family, else the plain address in whatever opens links
    if let Ok(b) = crate::browsers::current().0 {
        // shortcut: raising an open window needs wmctrl on X11; on Wayland or without it a second window opens, upgrade with a portal call
        let raised = Command::new("wmctrl").args(["-x", "-a", "hi-ai"]).stdout(Stdio::null()).stderr(Stdio::null()).status();
        if raised.is_ok_and(|s| s.success()) {
            return Ok(());
        }
        let profile = data_home().join("hi.ai/window");
        std::fs::create_dir_all(&profile)?;
        match start_window(window_cmd(&b.argv, url, &profile), &log) {
            Ok(_) => return Ok(()),
            Err(e) => eprintln!("the browser window did not start: {e}; opening the address with xdg-open"),
        }
    }
    let mut c = Command::new("xdg-open");
    c.arg(url);
    detached(c).stdout(Stdio::null()).stderr(Stdio::null()).spawn().map(|_| ())
}

/// A screen to open a window on. Linux needs a display server; macOS and Windows have one for a person who is logged in.
pub fn has_screen() -> bool {
    screen(|k| std::env::var_os(k).is_some_and(|v| !v.is_empty()))
}

fn screen(set: impl Fn(&str) -> bool) -> bool {
    !cfg!(target_os = "linux") || set("DISPLAY") || set("WAYLAND_DISPLAY")
}

/// the `hi.ai` name next to this program
fn alias_path(exe: &Path) -> Option<PathBuf> {
    exe.parent().map(|d| d.join(if cfg!(windows) { "hi.ai.cmd" } else { "hi.ai" }))
}

/// Adds `hi.ai` next to `hi-ai`: a link on Linux and macOS, a one line script on Windows (a link needs a privilege there).
/// Returns the path when it exists afterwards; a file of another kind with that name stays and gives None.
fn add_alias(exe: &Path) -> Option<PathBuf> {
    let link = alias_path(exe)?;
    if alias_is_ours(&link, exe) {
        return Some(link);
    }
    if link.symlink_metadata().is_ok() {
        return None;
    }
    #[cfg(unix)]
    let made = std::os::unix::fs::symlink(exe.file_name()?, &link);
    #[cfg(not(unix))]
    let made = std::fs::write(&link, format!("@echo off\r\nREM {MARK}\r\n\"%~dp0{}\" %*\r\n", exe.file_name()?.to_string_lossy()));
    made.ok().map(|_| link)
}

fn alias_is_ours(link: &Path, exe: &Path) -> bool {
    #[cfg(unix)]
    return std::fs::read_link(link).is_ok_and(|t| Some(t.as_os_str()) == exe.file_name());
    #[cfg(not(unix))]
    return {
        let _ = exe;
        is_ours(link)
    };
}

fn remove_alias(exe: &Path) -> Option<PathBuf> {
    let link = alias_path(exe)?;
    (alias_is_ours(&link, exe) && std::fs::remove_file(&link).is_ok()).then_some(link)
}

pub fn open_cli() -> i32 {
    let a = addr();
    match ensure_server(&a, answers, start_server, Duration::from_secs(10)).and_then(|_| open_window(&url(&a)).map_err(|e| format!("cannot open the window: {e}"))) {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("hi.ai: {e}");
            1
        }
    }
}

// ---------- tray ----------

struct Tray;

/// What the app window last told the server: nothing yet, open and shown (`ai`) or closed, hidden or minimised (`hi`).
const WINDOW_UNKNOWN: u8 = 0;
const WINDOW_AI: u8 = 1;
const WINDOW_HI: u8 = 2;
static WINDOW: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(WINDOW_UNKNOWN);

fn window_state() -> u8 {
    WINDOW.load(std::sync::atomic::Ordering::Relaxed)
}

/// the tray's icon name: one per state and design, so a tray host that keeps icons by name shows the new one at once
fn tray_icon_name(hi: bool, id: &str) -> String {
    format!("hi-ai-{}{id}", if hi { "hi-" } else { "" })
}

fn tray_icon_root() -> PathBuf {
    data_home().join("hi.ai/icons")
}

impl ksni::Tray for Tray {
    fn id(&self) -> String {
        "hi-ai".into()
    }
    fn title(&self) -> String {
        "hi.ai".into()
    }
    fn icon_theme_path(&self) -> String {
        tray_icon_root().display().to_string()
    }
    /// one icon per design, so a tray host that keeps icons by name shows the new one at once
    fn icon_name(&self) -> String {
        tray_icon_name(window_state() != WINDOW_AI, &look::design())
    }
    fn tool_tip(&self) -> ksni::ToolTip {
        ksni::ToolTip { title: "hi.ai is running".into(), ..Default::default() }
    }
    fn activate(&mut self, _x: i32, _y: i32) {
        open_self();
    }
    fn menu(&self) -> Vec<ksni::MenuItem<Self>> {
        use ksni::menu::StandardItem;
        vec![
            StandardItem { label: "Open hi.ai".into(), activate: Box::new(|_| open_self()), ..Default::default() }.into(),
            StandardItem { label: "Quit hi.ai".into(), activate: Box::new(|_| QUIT.notify_one()), ..Default::default() }.into(),
        ]
    }
}

/// the server is already up, so `open` only opens the window
fn open_self() {
    if let Ok(exe) = exe() {
        let _ = spawn_reaped(detached({
            let mut c = Command::new(exe);
            c.arg("open");
            c
        }));
    }
}

/// starts a short helper from the long-running server and waits for it on a thread, so no zombie stays behind
fn spawn_reaped(mut c: Command) -> std::io::Result<u32> {
    let mut child = c.stdout(Stdio::null()).stderr(Stdio::null()).spawn()?;
    let pid = child.id();
    std::thread::spawn(move || child.wait());
    Ok(pid)
}

static TRAY: std::sync::OnceLock<ksni::Handle<Tray>> = std::sync::OnceLock::new();

/// Shows the tray icon. Without a D-Bus session or a tray host it logs one line and returns false; the server never stops for it.
pub async fn tray() -> bool {
    use ksni::TrayMethods;
    let dir = tray_icon_root().join("hicolor/scalable/apps");
    let write = || -> std::io::Result<()> {
        std::fs::create_dir_all(&dir)?;
        look::ICONS.iter().try_for_each(|(id, svg)| std::fs::write(dir.join(tray_icon_name(false, id) + ".svg"), svg))?;
        look::ICONS_HI.iter().try_for_each(|(id, svg)| std::fs::write(dir.join(tray_icon_name(true, id) + ".svg"), svg))
    };
    if let Err(e) = write() {
        eprintln!("hi.ai: no tray icon, cannot write the icon: {e}");
        return false;
    }
    // assume_sni_available: a host that starts later (panel still loading at login) picks the icon up
    match Tray.assume_sni_available(true).spawn().await {
        Ok(h) => TRAY.set(h).is_ok(),
        Err(e) => {
            eprintln!("hi.ai: no tray: {e}");
            false
        }
    }
}

/// After a new design is kept: the tray shows its icon, and the launcher and task manager icons that `hi-ai desktop
/// install` wrote take its colours (only files that carry our mark, so nothing else in the person's icons changes).
pub async fn follow_design(id: String) {
    // the window first: its title bar changes while the page's sweep still covers it
    let message = design_message(&id);
    let _ = tokio::task::spawn_blocking(move || tell_window(message.as_bytes())).await;
    if let Some(h) = TRAY.get() {
        h.update(|_| {}).await;
    }
    let data = data_home();
    let hi = window_state() == WINDOW_HI;
    let _ = tokio::task::spawn_blocking(move || {
        if repaint_icons(&data, &id, hi) {
            refresh_icons(&data);
            tell_window(b"icon");
        }
    })
    .await;
}

/// The app window says it is open and shown (`ai`) or not (`hi`): the tray and the installed `hi-ai` icon follow, in the design kept.
/// On Wayland a running app cannot set its taskbar icon; the compositor reads this file, so it is rewritten (only if install wrote it).
pub async fn follow_window(hi: bool) {
    WINDOW.store(if hi { WINDOW_HI } else { WINDOW_AI }, std::sync::atomic::Ordering::Relaxed);
    if let Some(h) = TRAY.get() {
        h.update(|_| {}).await;
    }
    let data = data_home();
    let id = look::design();
    let _ = tokio::task::spawn_blocking(move || {
        if repaint_icons(&data, &id, hi) {
            refresh_icons(&data);
        }
    })
    .await;
}

/// What the Qt window reads to take a new design at once: its id and the three colours (see `colours` in window.py)
fn design_message(id: &str) -> String {
    let c = look::colours_for(id);
    format!("design {id} {} {} {}", c.ground, c.ink, c.signal)
}

// ---------- install and remove ----------

fn quote_exec(p: &str) -> String {
    let p = p.replace('%', "%%");
    if !p.chars().any(|c| " \t\n\"'\\<>~|&;$*?#()`".contains(c)) {
        return p;
    }
    // quoted argument rules first, then the string level doubles every backslash
    let q: String = p.chars().flat_map(|c| if "\"`$\\".contains(c) { vec!['\\', c] } else { vec![c] }).collect();
    format!("\"{}\"", q.replace('\\', "\\\\"))
}

fn entry_text(exe: &Path) -> String {
    format!(
        "[Desktop Entry]\nType=Application\nVersion=1.0\nName=hi.ai\nComment=A prompt graph you can watch\nExec={} open\nIcon=hi-ai-start\nTerminal=false\nStartupNotify=false\nCategories=Development;\n{MARK}\n",
        quote_exec(&exe.display().to_string())
    )
}

fn window_entry_text() -> String {
    // The taskbar matches the running window (class hi-ai) to this entry, so it shows {ai} while the menu and desktop shortcut show {hi}.
    format!("[Desktop Entry]\nType=Application\nVersion=1.0\nName=hi.ai\nIcon=hi-ai\nNoDisplay=true\nStartupWMClass=hi-ai\n{MARK}\n")
}

fn svg(text: &str) -> String {
    format!("<!-- {MARK} -->\n{text}")
}

fn is_ours(p: &Path) -> bool {
    std::fs::read_to_string(p).is_ok_and(|t| t.contains(MARK))
}

/// The Qt window listens on its own socket in the temp folder (QLocalServer, "hi-ai-window-<uid>"): when hi.ai
/// stops, the window closes at once instead of noticing seconds later that the server is gone.
/// shortcut: only the Qt window has this socket; the Tauri window notices a stopped server by itself within about 6 seconds, upgrade with a message to it
pub fn close_window() {
    tell_window(b"quit");
}

/// Sends `msg` to the Qt window's socket; with no Qt window open nothing happens.
fn tell_window(msg: &[u8]) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if let Ok(uid) = std::fs::metadata("/proc/self").map(|m| m.uid()) {
            tell(&std::env::temp_dir().join(format!("hi-ai-window-{uid}")), msg);
        }
    }
    #[cfg(not(unix))]
    let _ = msg;
}

#[cfg(unix)]
fn tell(sock: &Path, msg: &[u8]) -> bool {
    use std::io::Write;
    std::os::unix::net::UnixStream::connect(sock).and_then(|mut s| s.write_all(msg)).is_ok()
}

/// the launcher and task manager icons in design `id`: `{ai}` for the running app (16 and 22 px without its tile), `{hi}`
/// for the shortcut that starts it
fn icon_files(data: &Path, id: &str, hi: bool) -> Vec<(PathBuf, String)> {
    let icons = data.join("icons/hicolor/scalable/apps");
    let small = |px: &str| data.join(format!("icons/hicolor/{px}/apps/hi-ai.svg"));
    vec![
        (icons.join("hi-ai.svg"), svg(look::icon(if hi { look::ICONS_HI } else { look::ICONS }, id))),
        (icons.join("hi-ai-start.svg"), svg(look::icon(look::ICONS_HI, id))),
        (small("16x16"), svg(look::icon(look::ICONS_SMALL, id))),
        (small("22x22"), svg(look::icon(look::ICONS_SMALL, id))),
    ]
}

/// every file install writes: path and text
fn files(data: &Path, exe: &Path, desktop_dir: Option<&Path>, id: &str) -> Vec<(PathBuf, String)> {
    let apps = data.join("applications");
    let mut v = icon_files(data, id, false);
    v.extend([(apps.join("hi-ai.desktop"), entry_text(exe)), (apps.join("hi-ai-window.desktop"), window_entry_text()), (data.join("hi.ai/window.py"), WINDOW_PY.to_string())]);
    v.extend(SCHEMES.iter().map(|(id, text)| (data.join(format!("hi.ai/hi-ai-{id}.colors")), text.to_string())));
    if let Some(d) = desktop_dir {
        v.push((d.join("hi-ai.desktop"), entry_text(exe)));
    }
    v
}

/// Rewrites the installed icons in design `id`; only files that exist and carry our mark, so a person who never ran
/// install (or replaced an icon) gets nothing new. True when a file changed.
fn repaint_icons(data: &Path, id: &str, hi: bool) -> bool {
    let mut changed = false;
    for (p, text) in icon_files(data, id, hi) {
        if is_ours(&p) && std::fs::read_to_string(&p).is_ok_and(|t| t != text) {
            changed |= crate::savefile::write(&p, &text).is_ok();
        }
    }
    changed
}

/// Writes the files, all or none: a file without our mark stops everything before the first write.
fn install(data: &Path, exe: &Path, desktop_dir: Option<&Path>) -> Result<Vec<PathBuf>, String> {
    let all = files(data, exe, desktop_dir, &look::design());
    if let Some((p, _)) = all.iter().find(|(p, _)| p.exists() && !is_ours(p)) {
        return Err(format!("{} exists and was not written by hi.ai, so it stays as it is", p.display()));
    }
    for (p, text) in &all {
        let w = p.parent().map_or(Ok(()), std::fs::create_dir_all).and_then(|_| std::fs::write(p, text));
        w.map_err(|e| format!("cannot write {}: {e}", p.display()))?;
    }
    // KDE launches a desktop file only with the exec bit
    #[cfg(unix)]
    if let Some(d) = desktop_dir {
        use std::os::unix::fs::PermissionsExt;
        let p = d.join("hi-ai.desktop");
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).map_err(|e| format!("cannot mark {} executable: {e}", p.display()))?;
    }
    Ok(all.into_iter().map(|(p, _)| p).collect())
}

/// removes only files that carry the mark, also the one title bar scheme of older installs
fn remove(data: &Path, desktop_dir: Option<&Path>) -> Vec<PathBuf> {
    let all = files(data, Path::new("hi-ai"), desktop_dir, "");
    let old = ["hi-ai.colors", "hi-ai-light.colors"].map(|n| data.join("hi.ai").join(n));
    all.into_iter().map(|(p, _)| p).chain(old).filter(|p| is_ours(p) && std::fs::remove_file(p).is_ok()).collect()
}

fn desktop_dir() -> Option<PathBuf> {
    let out = Command::new("xdg-user-dir").arg("DESKTOP").stderr(Stdio::null()).output().ok()?;
    let s = String::from_utf8(out.stdout).ok()?;
    let s = s.trim();
    (!s.is_empty()).then(|| PathBuf::from(s))
}

/// tools that refresh caches and trust; absent or failing is fine
fn quiet(prog: &str, args: &[&std::ffi::OsStr]) {
    if which(prog).is_some() {
        let _ = Command::new(prog).args(args).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status();
    }
}

fn refresh(data: &Path) {
    quiet("update-desktop-database", &[data.join("applications").as_os_str()]);
    refresh_icons(data);
}

fn refresh_icons(data: &Path) {
    let hicolor = data.join("icons/hicolor");
    // a theme folder whose time changed is read again
    let _ = std::fs::File::open(&hicolor).and_then(|f| f.set_modified(std::time::SystemTime::now()));
    quiet("gtk-update-icon-cache", &["-q".as_ref(), "-f".as_ref(), "-t".as_ref(), hicolor.as_os_str()]);
    let kde = ["kbuildsycoca6", "kbuildsycoca5"].into_iter().find(|t| which(t).is_some());
    if let Some(t) = kde {
        quiet(t, &["--noincremental".as_ref()]);
    }
    if std::env::var_os("DBUS_SESSION_BUS_ADDRESS").is_some() {
        quiet("dbus-send", &["--session", "--type=signal", "/KIconLoader", "org.kde.KIconLoader.iconChanged", "int32:0"].map(std::ffi::OsStr::new));
    }
}

pub fn cli(args: &[String]) -> i32 {
    let data = data_home();
    let want_icon = args.iter().any(|a| a == "--desktop-icon");
    let done = |msg: String| {
        println!("{msg}");
        let _ = std::io::stdout().flush();
        0
    };
    match args.first().map(String::as_str) {
        Some("install") => {
            let dd = if want_icon {
                match desktop_dir() {
                    Some(d) => Some(d),
                    None => {
                        eprintln!("hi.ai: no desktop folder found (xdg-user-dir DESKTOP)");
                        return 1;
                    }
                }
            } else {
                None
            };
            let exe = match exe() {
                Ok(e) => e,
                Err(e) => {
                    eprintln!("hi.ai: cannot find this program: {e}");
                    return 1;
                }
            };
            match install(&data, &exe, dd.as_deref()) {
                Ok(mut list) => {
                    refresh(&data);
                    list.extend(add_alias(&exe));
                    if let Some(d) = &dd {
                        // GNOME shows a desktop launcher only when it is marked trusted
                        quiet("gio", &["set".as_ref(), d.join("hi-ai.desktop").as_os_str(), "metadata::trusted".as_ref(), "true".as_ref()]);
                    }
                    done(format!("installed:\n{}", list.iter().map(|p| format!("  {}", p.display())).collect::<Vec<_>>().join("\n")))
                }
                Err(e) => {
                    eprintln!("hi.ai: {e}");
                    1
                }
            }
        }
        Some("remove") => {
            let mut gone = remove(&data, desktop_dir().as_deref());
            gone.extend(exe().ok().and_then(|e| remove_alias(&e)));
            refresh(&data);
            done(format!("removed {} files{}", gone.len(), gone.iter().map(|p| format!("\n  {}", p.display())).collect::<String>()))
        }
        // what a new design does to the installed icons, by hand: after an update, or to check it on a desktop
        Some("icons") => {
            let id = look::design();
            let changed = repaint_icons(&data, &id, false);
            refresh_icons(&data);
            done(format!("{} in design {id}", if changed { "icons repainted" } else { "icons already" }))
        }
        _ => {
            eprintln!("usage: hi-ai desktop install [--desktop-icon] | hi-ai desktop icons | hi-ai desktop remove");
            2
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn the_login_shell_fills_in_what_a_launcher_start_lacks() {
        let now = vec![("PATH".to_string(), "/usr/bin:/bin".to_string()), ("LANG".to_string(), "C.UTF-8".to_string())];
        let login = "PATH=/opt/homebrew/bin:/usr/bin:/bin\0LANG=de_DE.UTF-8\0NVM_DIR=/h/.nvm\0SHLVL=2\0PWD=/h\0BASH_FUNC_x%%=() { echo\n}\0";
        let set = login_vars(&now, login);
        assert_eq!(set, [("PATH".to_string(), "/usr/bin:/bin:/opt/homebrew/bin".to_string()), ("NVM_DIR".to_string(), "/h/.nvm".to_string())]);
        assert!(login_vars(&now, "PATH=/bin:/usr/bin\n").is_empty(), "nothing new: nothing set");
        // a real bash login in a throwaway home whose profile adds a folder and a variable
        #[cfg(unix)]
        if Path::new("/bin/bash").exists() {
            let d = tmp("login-env");
            std::fs::write(d.join(".bash_profile"), "echo noise from the profile\nexport PATH=\"$HOME/agents/bin:$PATH\"\nexport HIAI_LOGIN_TEST=yes\n").unwrap();
            let out = login_shell(Path::new("/bin/bash"), Some(&d)).expect("bash answers");
            let set = login_vars(&now, &out);
            let path = set.iter().find(|(k, _)| k == "PATH").map(|(_, v)| v.clone()).unwrap_or_default();
            assert!(path.starts_with("/usr/bin:/bin:") && path.contains("/agents/bin"), "{path}");
            assert!(set.iter().any(|(k, v)| k == "HIAI_LOGIN_TEST" && v == "yes") && !set.iter().any(|(k, _)| k.contains("noise")));
            let _ = std::fs::remove_dir_all(&d);
        }
    }

    #[cfg(unix)]
    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("hiai-desktop-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn entry_texts() {
        let t = entry_text(Path::new("/opt/my apps/hi-ai"));
        assert!(t.contains("Exec=\"/opt/my apps/hi-ai\" open\n"));
        assert!(t.contains("StartupNotify=false\n") && t.contains("Icon=hi-ai-start\n") && t.contains("Categories=Development;\n") && t.contains("Name=hi.ai\n"));
        assert!(entry_text(Path::new("/usr/bin/hi-ai")).contains("Exec=/usr/bin/hi-ai open\n"));
        assert_eq!(quote_exec("/a b/c$d"), "\"/a b/c\\\\$d\"");
        let w = window_entry_text();
        assert!(w.contains("NoDisplay=true\n") && w.contains("Icon=hi-ai\n") && w.contains("StartupWMClass=hi-ai\n"));
        assert!(t.contains(MARK) && w.contains(MARK));
    }

    #[cfg(unix)]
    #[test]
    fn install_marks_and_remove_keeps_foreign_files() {
        use std::os::unix::fs::PermissionsExt;
        let (d, desk, exe) = (tmp("inst"), tmp("desk"), Path::new("/x/hi-ai"));
        let list = install(&d, exe, Some(&desk)).unwrap();
        assert_eq!(list.len(), 14);
        assert!(!std::fs::read_to_string(d.join("icons/hicolor/16x16/apps/hi-ai.svg")).unwrap().contains("<rect"), "16 px has no tile");
        for p in &list {
            assert!(is_ours(p), "{}", p.display());
        }
        let icon = std::fs::read_to_string(d.join("icons/hicolor/scalable/apps/hi-ai.svg")).unwrap();
        assert!(icon.contains("<svg") && icon.contains("<rect") && look::ICONS.iter().any(|(_, i)| icon.ends_with(i)));
        assert!(look::ids().all(|id| d.join(format!("hi.ai/hi-ai-{id}.colors")).is_file()), "a title bar scheme per design");
        assert_ne!(icon, std::fs::read_to_string(d.join("icons/hicolor/scalable/apps/hi-ai-start.svg")).unwrap());
        assert_eq!(std::fs::metadata(desk.join("hi-ai.desktop")).unwrap().permissions().mode() & 0o111, 0o111);
        assert!(install(&d, exe, Some(&desk)).is_ok(), "own files are updated");
        // a foreign file stops everything, nothing else is written or deleted
        let foreign = d.join("applications/hi-ai-window.desktop");
        std::fs::write(&foreign, "[Desktop Entry]\nName=mine\n").unwrap();
        let e = install(&d, Path::new("/y/hi-ai"), None).unwrap_err();
        assert!(e.contains("hi-ai-window.desktop"));
        assert!(std::fs::read_to_string(d.join("applications/hi-ai.desktop")).unwrap().contains("/x/hi-ai"));
        let gone = remove(&d, Some(&desk));
        assert_eq!(gone.len(), 13);
        assert!(foreign.exists() && !desk.join("hi-ai.desktop").exists());
        assert_eq!(std::fs::read_to_string(&foreign).unwrap(), "[Desktop Entry]\nName=mine\n");
    }

    #[cfg(unix)]
    #[test]
    fn the_window_hears_quit_on_its_socket() {
        use std::io::Read;
        let sock = tmp("winsock").join("s");
        let l = std::os::unix::net::UnixListener::bind(&sock).unwrap();
        assert!(tell(&sock, b"quit"));
        let mut got = String::new();
        l.accept().unwrap().0.read_to_string(&mut got).unwrap();
        assert_eq!(got, "quit");
        assert!(!tell(&sock.with_file_name("none"), b"quit"), "no window: nothing to tell, no error");
    }

    #[test]
    fn a_screen_is_a_display_server_on_linux() {
        assert!(screen(|k| k == "DISPLAY") && screen(|k| k == "WAYLAND_DISPLAY"));
        assert_eq!(screen(|_| false), !cfg!(target_os = "linux"));
    }

    #[cfg(unix)]
    #[test]
    fn the_hi_ai_name_is_a_link_that_remove_takes_away_and_never_a_foreign_file() {
        let d = tmp("alias");
        let exe = d.join("hi-ai");
        std::fs::write(&exe, "x").unwrap();
        let link = add_alias(&exe).unwrap();
        assert_eq!(link, d.join("hi.ai"));
        assert_eq!(std::fs::read_link(&link).unwrap(), Path::new("hi-ai"));
        assert_eq!(add_alias(&exe), Some(link.clone()), "a second install changes nothing");
        assert_eq!(remove_alias(&exe), Some(link.clone()));
        assert!(!link.exists() && exe.exists());
        std::fs::write(&link, "someone else's").unwrap();
        assert_eq!(add_alias(&exe), None);
        assert_eq!(remove_alias(&exe), None);
        assert_eq!(std::fs::read_to_string(&link).unwrap(), "someone else's");
    }

    #[test]
    fn answers_sees_a_listener() {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        assert!(answers(&l.local_addr().unwrap().to_string()));
        assert!(!answers("127.0.0.1:1"));
    }

    #[test]
    fn open_starts_a_server_only_when_none_answers() {
        use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
        let up = AtomicBool::new(true);
        let probe = |_: &str| up.load(SeqCst);
        let r = ensure_server("x", probe, || panic!("a server answers, nothing may start"), Duration::from_secs(1));
        assert_eq!(r, Ok(false));
        up.store(false, SeqCst);
        let r = ensure_server(
            "x",
            probe,
            || {
                up.store(true, SeqCst);
                Ok(())
            },
            Duration::from_secs(3),
        );
        assert_eq!(r, Ok(true));
        up.store(false, SeqCst);
        let r = ensure_server("x", probe, || Ok(()), Duration::from_millis(300));
        assert!(r.unwrap_err().contains("did not answer"));
    }

    // zombie state ("Z") is read from /proc/<pid>/stat, which only Linux has
    #[cfg(target_os = "linux")]
    #[test]
    fn a_helper_started_from_the_server_leaves_no_zombie() {
        let state = |pid: u32| std::fs::read_to_string(format!("/proc/{pid}/stat")).ok().and_then(|s| s.rsplit(')').next()?.split_whitespace().next().map(String::from));
        // the way open_self started `hi-ai open` before: spawned and dropped
        let dropped = detached(Command::new("true")).spawn().unwrap().id();
        let reaped = spawn_reaped(detached(Command::new("true"))).unwrap();
        let mut seen = (None, Some(String::new()));
        for _ in 0..50 {
            seen = (state(dropped), state(reaped));
            if seen == (Some("Z".into()), None) {
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        assert_eq!(seen, (Some("Z".into()), None), "a dropped child stays a zombie, a reaped one is gone");
    }

    #[test]
    fn the_window_opens_on_the_board() {
        assert_eq!(url("0.0.0.0:8650"), "http://127.0.0.1:8650/idea");
    }

    #[cfg(unix)]
    #[test]
    fn a_new_design_repaints_only_installed_icons_of_ours() {
        let (d, exe) = (tmp("repaint"), Path::new("/x/hi-ai"));
        assert!(!repaint_icons(&d, "rust", false), "nothing installed, nothing written");
        assert!(!d.join("icons").exists());
        install(&d, exe, None).unwrap();
        let other = if look::design() == "rust" { "shell" } else { "rust" };
        assert!(repaint_icons(&d, other, false));
        let read = |p: &str| std::fs::read_to_string(d.join("icons/hicolor").join(p)).unwrap();
        assert_eq!(read("scalable/apps/hi-ai.svg"), svg(look::icon(look::ICONS, other)));
        assert_eq!(read("scalable/apps/hi-ai-start.svg"), svg(look::icon(look::ICONS_HI, other)));
        assert_eq!(read("22x22/apps/hi-ai.svg"), svg(look::icon(look::ICONS_SMALL, other)));
        assert!(!repaint_icons(&d, other, false), "the same design changes nothing");
        // an icon the person put there stays
        std::fs::write(d.join("icons/hicolor/16x16/apps/hi-ai.svg"), "<svg>mine</svg>").unwrap();
        repaint_icons(&d, "css", false);
        assert_eq!(read("16x16/apps/hi-ai.svg"), "<svg>mine</svg>");
        assert_eq!(read("scalable/apps/hi-ai.svg"), svg(look::icon(look::ICONS, "css")));
        // the window closed or minimised: the app icon becomes {hi}, the small ones stay; open again: {ai}
        assert!(repaint_icons(&d, "css", true));
        assert_eq!(read("scalable/apps/hi-ai.svg"), svg(look::icon(look::ICONS_HI, "css")));
        assert_eq!(read("22x22/apps/hi-ai.svg"), svg(look::icon(look::ICONS_SMALL, "css")));
        assert!(!repaint_icons(&d, "css", true) && repaint_icons(&d, "css", false));
    }

    #[test]
    fn the_tray_icon_is_named_by_state_and_design_and_both_are_written() {
        for (id, _) in look::ICONS {
            assert_eq!(tray_icon_name(false, id), format!("hi-ai-{id}"));
            assert_eq!(tray_icon_name(true, id), format!("hi-ai-hi-{id}"));
        }
        assert!(look::ICONS.len() == look::ICONS_HI.len());
    }

    #[test]
    fn the_window_title_bar_takes_the_design_colours_without_touching_the_desktop_scheme() {
        assert!(WINDOW_PY.contains("app.setProperty(\"KDE_COLOR_SCHEME_PATH\", scheme)"));
        assert_eq!(SCHEMES.len(), look::ids().count());
        for (id, text) in SCHEMES {
            assert!(text.contains(MARK), "the scheme carries our mark, so install and remove know it");
            let c = look::colours_for(id);
            let three: Vec<String> = [&c.ground, &c.ink, &c.signal].map(|h| look::channels(h).map(|(r, g, b)| format!("{r},{g},{b}")).unwrap()).to_vec();
            assert!(text.contains(&format!("activeBackground={}\n", three[0])), "{id}: title bar ground");
            assert!(text.contains(&format!("activeForeground={}\n", three[1])), "{id}: title bar ink");
            for line in text.lines().filter(|l| !l.starts_with('#') && l.contains('=') && l.chars().last().is_some_and(|c| c.is_ascii_digit())) {
                let v = line.split_once('=').unwrap().1;
                assert!(three.iter().any(|t| t == v), "{id}: {line} is not one of the design's three colours");
            }
        }
    }

    #[test]
    fn a_new_pick_sends_its_colours_to_the_open_window_as_the_window_reads_them() {
        let c = look::colours_for("shell");
        assert_eq!(design_message("shell"), format!("design shell {} {} {}", c.ground, c.ink, c.signal));
        assert!(WINDOW_PY.contains("msg.startswith(b\"design\")"), "the window takes the message at once");
    }

    #[test]
    fn the_qt_window_names_itself_so_the_taskbar_shows_our_icon_and_hides_into_the_tray() {
        // KDE takes the taskbar icon from the launcher whose StartupWMClass or desktop file name the window carries
        assert!(window_entry_text().contains("StartupWMClass=hi-ai\n"));
        for must in
            ["setApplicationName(\"hi-ai\")", "setDesktopFileName(\"hi-ai-window\")", "QApplication([\"hi-ai\"])", "def closeEvent", "self.isMinimized()", "self.hide()", "startswith(b\"icon\")", MARK]
        {
            assert!(WINDOW_PY.contains(must), "window.py lost {must}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn the_tauri_window_comes_first_then_the_qt_window() {
        let dir = tmp("find-window");
        let (a, b) = (dir.join("a"), dir.join("b"));
        std::fs::create_dir_all(&a).unwrap();
        std::fs::create_dir_all(&b).unwrap();
        let name = if cfg!(windows) { "hi-ai-window.exe" } else { "hi-ai-window" };
        assert_eq!(find_window(Some(&a), std::slice::from_ref(&b)), None);
        std::fs::write(b.join(name), "").unwrap();
        assert_eq!(find_window(Some(&a), std::slice::from_ref(&b)), Some(b.join(name)), "on PATH when not next to this program");
        std::fs::write(a.join(name), "").unwrap();
        assert_eq!(find_window(Some(&a), std::slice::from_ref(&b)), Some(a.join(name)), "next to this program wins");
        let log = dir.join("window.log");
        let tauri = || Some(sh("exit 0"));
        let tries: [&dyn Fn() -> Option<Command>; 2] = [&tauri, &|| panic!("the Tauri window started, Qt must not be tried")];
        assert!(first_app_window(&tries, &log).is_ok());
        let qt = || Some(sh("exit 0"));
        let tries: [&dyn Fn() -> Option<Command>; 2] = [&|| None, &qt];
        assert!(first_app_window(&tries, &log).is_ok(), "no Tauri window: the Qt one");
        let none: [&dyn Fn() -> Option<Command>; 1] = [&|| None];
        assert_eq!(first_app_window(&none, &log), Err(vec![]), "neither: the browser takes over");
    }

    /// a shell script as a window program, for the tests below
    #[cfg(unix)]
    fn sh(script: &str) -> Command {
        let mut c = Command::new("sh");
        c.args(["-c", script]);
        c
    }

    #[cfg(unix)]
    #[test]
    fn a_window_that_exits_127_at_once_hands_over_to_the_next_way() {
        let dir = tmp("exit-127");
        let log = dir.join("window.log");
        let script = "echo 'error while loading shared libraries: libwebkit2gtk-4.1.so.0: cannot open shared object file' >&2; exit 127";
        let why = start_window(sh(script), &log).unwrap_err();
        assert!(why.contains("exited at once with code 127") && why.contains("libwebkit2gtk"), "the reason names the failure: {why}");
        let tried = std::cell::Cell::new(false);
        let bad = || {
            tried.set(true);
            Some(sh(script))
        };
        let good = || Some(sh("exec sleep 30"));
        let tries: [&dyn Fn() -> Option<Command>; 2] = [&bad, &good];
        let pid = first_app_window(&tries, &log).expect("the second window starts");
        assert!(tried.get(), "the first window was tried");
        let _ = Command::new("kill").arg(pid.to_string()).status();
    }

    #[cfg(unix)]
    #[test]
    fn a_window_that_keeps_running_is_kept() {
        let log = tmp("keeps-running").join("window.log");
        let pid = start_window(sh("exec sleep 30"), &log).expect("still running after the bound counts as started");
        let alive = Command::new("kill").args(["-0", &pid.to_string()]).status().is_ok_and(|s| s.success());
        let _ = Command::new("kill").arg(pid.to_string()).status();
        assert!(alive, "the window is not stopped by the check");
    }

    #[test]
    fn window_command_has_class_and_own_profile() {
        let c = window_cmd(&["/b/chromium".to_string()], "http://127.0.0.1:1/", Path::new("/p/window"));
        let a: Vec<_> = c.get_args().map(|a| a.to_string_lossy().into_owned()).collect();
        assert_eq!(a, ["--app=http://127.0.0.1:1/", "--class=hi-ai", "--user-data-dir=/p/window"]);
    }

    #[test]
    fn no_proxy_local_appends_loopback_hosts_without_duplicating() {
        assert_eq!(with_local_no_proxy(""), "127.0.0.1,localhost,::1");
        assert_eq!(with_local_no_proxy("corp.local, 10.0.0.0/8"), "corp.local,10.0.0.0/8,127.0.0.1,localhost,::1");
        assert_eq!(with_local_no_proxy("localhost,corp.local"), "localhost,corp.local,127.0.0.1,::1");
        assert_eq!(with_local_no_proxy("LOCALHOST, 127.0.0.1, ::1"), "LOCALHOST,127.0.0.1,::1");
        assert_eq!(with_local_no_proxy("*"), "*");
        assert_eq!(merge_no_proxy_vars(None, None), "127.0.0.1,localhost,::1");
        assert_eq!(merge_no_proxy_vars(Some("corp.local"), None), "corp.local,127.0.0.1,localhost,::1");
        assert_eq!(merge_no_proxy_vars(None, Some("corp.local")), "corp.local,127.0.0.1,localhost,::1");
        assert_eq!(merge_no_proxy_vars(Some("a.local"), Some("b.local,localhost")), "a.local,b.local,localhost,127.0.0.1,::1");
        assert_eq!(merge_no_proxy_vars(Some("*"), None), "*");
        assert_eq!(merge_no_proxy_vars(None, Some("*")), "*");
        assert_eq!(merge_no_proxy_vars(Some("*"), Some("corp.local")), "*");
        assert_eq!(merge_no_proxy_vars(Some("corp.local"), Some("*")), "*");
    }

    #[test]
    fn login_vars_merges_no_proxy_variables() {
        let now = vec![("NO_PROXY".to_string(), "127.0.0.1,localhost,::1".to_string()), ("no_proxy".to_string(), "127.0.0.1,localhost,::1".to_string())];
        let login = "NO_PROXY=corp.local,localhost\0no_proxy=other.local\0";
        assert_eq!(login_vars(&now, login), [("NO_PROXY".to_string(), "127.0.0.1,localhost,::1,corp.local".to_string()), ("no_proxy".to_string(), "127.0.0.1,localhost,::1,other.local".to_string()),]);
        assert!(login_vars(&now, "NO_PROXY=localhost\n").is_empty());
        assert_eq!(login_vars(&now, "NO_PROXY=*\0"), [("NO_PROXY".to_string(), "*".to_string())]);
        let star = vec![("NO_PROXY".to_string(), "*".to_string()), ("no_proxy".to_string(), "*".to_string())];
        assert!(login_vars(&star, "NO_PROXY=corp.local\0no_proxy=other.local\0").is_empty());
    }

    type NoProxyCase<'a> = (&'a str, &'a [(&'a str, &'a str)], &'a str);

    fn run_no_proxy_cases(test_fn: &str, cases: &[NoProxyCase]) {
        if let Ok(case) = std::env::var("HIAI_NOPROXY_CASES_SUBTEST") {
            no_proxy_local();
            let (_, _, want) = cases.iter().find(|(n, _, _)| *n == case).unwrap_or_else(|| panic!("unexpected case: {case}"));
            assert_eq!(std::env::var("NO_PROXY").as_deref(), Ok(*want));
            assert_eq!(std::env::var("no_proxy").as_deref(), Ok(*want));
            return;
        }
        let exe = std::env::current_exe().unwrap();
        let name = format!("{}::{test_fn}", module_path!().split_once("::").map_or("", |x| x.1));
        for (case, vars, _) in cases {
            let mut cmd = Command::new(&exe);
            cmd.args(["--exact", &name, "--nocapture"]).env("HIAI_NOPROXY_CASES_SUBTEST", case).env_remove("NO_PROXY").env_remove("no_proxy");
            for (k, v) in *vars {
                cmd.env(k, v);
            }
            let out = cmd.output().unwrap();
            assert!(out.status.success(), "{case} failed:\n{}\n{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
        }
    }

    #[cfg(unix)]
    #[test]
    fn no_proxy_local_extends_both_vars_and_preserves_wildcard() {
        run_no_proxy_cases(
            "no_proxy_local_extends_both_vars_and_preserves_wildcard",
            &[
                ("both", &[("NO_PROXY", "corp.example"), ("no_proxy", "other.example,10.0.0.0/8")], "corp.example,other.example,10.0.0.0/8,127.0.0.1,localhost,::1"),
                ("star_upper", &[("NO_PROXY", "*")], "*"),
                ("star_lower", &[("no_proxy", "*")], "*"),
                ("star_mixed", &[("NO_PROXY", "*"), ("no_proxy", "corp.example")], "*"),
            ],
        );
    }

    #[cfg(windows)]
    #[test]
    fn no_proxy_local_extends_var_and_preserves_wildcard() {
        run_no_proxy_cases(
            "no_proxy_local_extends_var_and_preserves_wildcard",
            &[("one", &[("NO_PROXY", "corp.example,10.0.0.0/8")], "corp.example,10.0.0.0/8,127.0.0.1,localhost,::1"), ("star", &[("NO_PROXY", "*")], "*")],
        );
    }

    fn serve_200(listener: tokio::net::TcpListener) {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        tokio::spawn(async move {
            while let Ok((mut s, _)) = listener.accept().await {
                tokio::spawn(async move {
                    let mut buf = [0u8; 1024];
                    let _ = s.read(&mut buf).await;
                    let _ = s.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok").await;
                    let _ = s.shutdown().await;
                });
            }
        });
    }

    #[tokio::test]
    async fn local_requests_bypass_proxy_when_proxy_env_set() {
        if std::env::var_os("HIAI_PROXY_SUBTEST").is_none() {
            let exe = std::env::current_exe().unwrap();
            let name = format!("{}::local_requests_bypass_proxy_when_proxy_env_set", module_path!().split_once("::").map_or("", |x| x.1));
            let out = Command::new(exe).args(["--exact", &name, "--nocapture"]).env("HIAI_PROXY_SUBTEST", "1").env_remove("NO_PROXY").env_remove("no_proxy").output().unwrap();
            assert!(out.status.success(), "subtest failed:\n{}\n{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
            return;
        }
        let v4 = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = v4.local_addr().unwrap().port();
        serve_200(v4);
        let v6_port = match tokio::net::TcpListener::bind("[::1]:0").await {
            Ok(v6) => {
                let p = v6.local_addr().unwrap().port();
                serve_200(v6);
                Some(p)
            }
            Err(_) => None,
        };
        let closed = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        let proxy = format!("http://127.0.0.1:{closed}");
        for k in ["HTTP_PROXY", "http_proxy", "ALL_PROXY", "all_proxy"] {
            std::env::set_var(k, &proxy);
        }
        std::env::remove_var("NO_PROXY");
        std::env::remove_var("no_proxy");
        // Proves the test fails without no_proxy_local(): a client built beforehand hits the closed proxy and fails.
        assert!(reqwest::Client::new().get(format!("http://127.0.0.1:{port}/")).send().await.is_err());
        no_proxy_local();
        let client = reqwest::Client::new();
        assert_eq!(client.get(format!("http://127.0.0.1:{port}/")).send().await.unwrap().status(), 200);
        assert_eq!(client.get(format!("http://localhost:{port}/")).send().await.unwrap().status(), 200);
        if let Some(p) = v6_port {
            assert_eq!(client.get(format!("http://[::1]:{p}/")).send().await.unwrap().status(), 200);
        }
    }
}
