//! Updates (S114, S119). The server learns and tells: it reads the release list (latest.json on the public releases
//! repo) at start, every hour and on POST /updates/check, and GET /updates.json answers Updates. The window installs:
//! the page's link to /app-update asks the window, which keeps the signed updater, checks again and reports each phase
//! to the page with `hiaiUpdateProgress(<Progress>)`. A browser or a phone shows the version only. `hi-ai update` uses
//! the same check. The shapes first; `cli` below is `hi-ai update`.

use serde::{Deserialize, Serialize};

/// GET /updates.json
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Updates {
    /// this build
    pub version: String,
    /// the newest release the last check found; null before a check answered
    pub newest: Option<String>,
    /// its release notes as plain text; a page shows them as text, never as HTML
    pub notes: Option<String>,
    /// when the last check ran (RFC 3339, UTC); null before the first
    pub checked: Option<String>,
    pub state: Check,
    /// why the last check failed, in plain words
    pub error: Option<String>,
    pub install: Install,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Check {
    NotChecked,
    Current,
    Waiting,
    Failed,
}

/// how this install updates: window (the app's signed updater), command (the server alone: `hi-ai update` runs the
/// install path in a terminal), none (a build hi.ai cannot update, such as one built from source)
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Install {
    Window,
    Command,
    None,
}

/// what the window reports to the page while it installs; every click on the link gets one of these at once
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Progress {
    pub phase: Phase,
    /// downloading only
    pub percent: Option<u8>,
    /// the release the phase is about; null while checking and when a failed check found none
    pub version: Option<String>,
    /// offer only: the release notes as plain text
    pub notes: Option<String>,
    /// failed only, in plain words
    pub error: Option<String>,
}

/// checking again, offer (a newer release is ready: the page asks yes or later), downloading, installing, restarting hi.ai,
/// already the newest (the window's own check found none), restart (an install from outside already put a newer version on
/// disk: the page offers to restart), done (the window that opened after an update says which version it is), failed
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Phase {
    Checking,
    Offer,
    Downloading,
    Installing,
    Restarting,
    Newest,
    Restart,
    Done,
    Failed,
}

impl Updates {
    /// the Setup flow's fact
    pub fn fact(&self) -> crate::steps::Update {
        use crate::steps::Update;
        match (self.state, &self.newest, &self.error) {
            (Check::Current, ..) => Update::Current,
            (Check::Waiting, Some(v), _) => Update::Waiting(v.clone()),
            (Check::Failed, _, Some(e)) => Update::Failed(e.clone()),
            (Check::Failed, _, None) => Update::Failed("The update check failed.".into()),
            _ => Update::NotChecked,
        }
    }
}

// ---------- the server's check ----------

/// the public release list; HI_AI_UPDATES_URL points a test at its own server, as HI_AI_CATALOG_URL does for the catalog
const LIST: &str = "https://github.com/thejocorp/hi.ai-releases/releases/latest/download/latest.json";

/// the last check's answer; None until the first one ran
static LAST: std::sync::Mutex<Option<Updates>> = std::sync::Mutex::new(None);

fn list_url() -> String {
    std::env::var("HI_AI_UPDATES_URL").ok().filter(|u| !u.is_empty()).unwrap_or_else(|| LIST.into())
}

/// how this install updates
fn install() -> Install {
    if updater().is_some() {
        Install::Window
    } else if cfg!(debug_assertions) {
        // shortcut: only a debug build counts as built from source; a release build from source is offered `hi-ai update`, upgrade when packages.yml marks its builds
        Install::None
    } else {
        Install::Command
    }
}

/// "v0.1.10" is newer than "0.1.9": the numbers compare one by one
fn newer(newest: &str, than: &str) -> bool {
    let parts = |v: &str| v.trim_start_matches('v').split('.').map(|p| p.parse::<u64>().unwrap_or(0)).collect::<Vec<u64>>();
    parts(newest) > parts(than)
}

#[derive(Deserialize)]
struct Release {
    version: String,
    #[serde(default)]
    notes: Option<String>,
}

/// the answer from the release list's text (or why it could not be read), for this build at `checked`
fn read_list(list: Result<String, String>, version: &str, checked: String, install: Install) -> Updates {
    let release = list.and_then(|t| serde_json::from_str::<Release>(&t).map_err(|_| "The release list is not in the form hi.ai reads.".to_string()));
    let mut u = Updates { version: version.into(), newest: None, notes: None, checked: Some(checked), state: Check::Failed, error: None, install };
    match release {
        Ok(r) if newer(&r.version, version) => (u.state, u.newest, u.notes) = (Check::Waiting, Some(r.version.trim_start_matches('v').into()), r.notes),
        Ok(r) => (u.state, u.newest) = (Check::Current, Some(r.version.trim_start_matches('v').into())),
        Err(e) => u.error = Some(e),
    }
    u
}

async fn fetch_list() -> Result<String, String> {
    let r = crate::local::http()?.get(list_url()).timeout(Duration::from_secs(20)).send().await.map_err(|_| "hi.ai could not reach the release list.".to_string())?;
    if !r.status().is_success() {
        return Err(format!("The release list answered {}.", r.status()));
    }
    r.text().await.map_err(|_| "The release list did not arrive whole.".to_string())
}

/// looks for a newer release now and keeps the answer
pub async fn check() -> Updates {
    let checked = format!("{}Z", crate::calls::iso(i64::try_from(crate::usage::now()).unwrap_or_default()));
    let u = read_list(fetch_list().await, env!("CARGO_PKG_VERSION"), checked, install());
    *LAST.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(u.clone());
    u
}

/// the last answer, or "not checked" with this build's version
pub fn last() -> Updates {
    let kept = LAST.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone();
    kept.unwrap_or_else(|| Updates { version: env!("CARGO_PKG_VERSION").into(), newest: None, notes: None, checked: None, state: Check::NotChecked, error: None, install: install() })
}

/// at start and then every hour
pub async fn follow() {
    loop {
        check().await;
        tokio::time::sleep(Duration::from_secs(3600)).await;
    }
}

async fn get_route() -> axum::Json<Updates> {
    axum::Json(last())
}

async fn check_route() -> axum::Json<Updates> {
    axum::Json(check().await)
}

/// this module's routes; main.rs merges them into the listener, behind its doors
pub(crate) fn routes() -> axum::Router<std::sync::Arc<crate::App>> {
    use axum::routing::{get, post};
    axum::Router::new().route("/updates.json", get(get_route)).route("/updates/check", post(check_route))
}

// ---------- hi-ai update ----------

use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// the install line for a server with no window, as install.sh and install.ps1 say it
const INSTALL_SH: &str = "curl -fsSL https://github.com/thejocorp/hi.ai-releases/releases/latest/download/install.sh | sh";
const INSTALL_PS1: &str = "irm https://github.com/thejocorp/hi.ai-releases/releases/latest/download/install.ps1 | iex";

#[derive(Debug, PartialEq, Eq, Default)]
struct Options {
    yes: bool,
    address: Option<String>,
}

fn options(args: &[String]) -> Result<Options, String> {
    let mut o = Options::default();
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--yes" | "-y" => o.yes = true,
            "--address" => o.address = Some(it.next().ok_or("--address needs the update list's address")?.clone()),
            other => return Err(format!("hi-ai update does not know {other}. Use: hi-ai update [--yes]")),
        }
    }
    Ok(o)
}

/// what `hi-ai-window --check` printed: {"current", "newest", "notes"}
#[derive(Debug, PartialEq, Eq, Deserialize)]
struct Found {
    current: String,
    newest: Option<String>,
    notes: Option<String>,
}

/// the program that installs: the app's own (HI_AI_UPDATER, which `hi-ai-window update` sets to itself or to the AppImage),
/// else the window program next to this one; none on a server-only install
fn updater() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("HI_AI_UPDATER").map(PathBuf::from).filter(|p| p.is_file()) {
        return Some(p);
    }
    let name = if cfg!(windows) { "hi-ai-window.exe" } else { "hi-ai-window" };
    crate::desktop::exe().ok().and_then(|e| Some(e.parent()?.join(name))).filter(|p| p.is_file())
}

/// the updater run with `args`; an AppImage with no FUSE extracts itself first
fn updater_command(program: &Path, args: &[&str], address: Option<&str>) -> Command {
    let mut c = Command::new(program);
    c.args(args).args(address);
    if program.extension().is_some_and(|e| e == "AppImage") && !Path::new("/dev/fuse").exists() {
        c.env("APPIMAGE_EXTRACT_AND_RUN", "1");
    }
    c
}

/// one request to the running server: the page first (it hands out the cookie), then the call with the page's own origin
fn call(addr: &str, path: &str) -> Option<String> {
    use std::io::Read;
    use std::net::{TcpStream, ToSocketAddrs};
    let target = addr.replace("0.0.0.0", "127.0.0.1");
    let send = |req: String| -> Option<String> {
        let mut s = TcpStream::connect_timeout(&target.to_socket_addrs().ok()?.next()?, Duration::from_secs(3)).ok()?;
        s.set_read_timeout(Some(Duration::from_secs(5))).ok()?;
        s.write_all(req.as_bytes()).ok()?;
        let mut out = String::new();
        let _ = s.read_to_string(&mut out);
        Some(out)
    };
    let page = send(format!("GET / HTTP/1.0\r\nHost: {target}\r\n\r\n"))?;
    let cookie = page.lines().find_map(|l| l.strip_prefix("set-cookie: ").or_else(|| l.strip_prefix("Set-Cookie: "))).and_then(|c| c.split(';').next()).unwrap_or("");
    send(format!("POST {path} HTTP/1.0\r\nHost: {target}\r\nOrigin: http://{target}\r\nCookie: {cookie}\r\nContent-Type: application/json\r\nContent-Length: 2\r\n\r\n{{}}"))
}

/// asks the running hi.ai to quit and waits until it is gone; false when it still answers after `limit`
fn stop_running(addr: &str, limit: Duration) -> bool {
    let _ = call(addr, "/quit");
    let end = Instant::now() + limit;
    while Instant::now() < end {
        if !crate::desktop::answers(addr) {
            return true;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    !crate::desktop::answers(addr)
}

/// hi.ai again, the way the person had it: the app (the AppImage itself, or `hi-ai open`) when a window program exists
fn start_again(updater: Option<&Path>) {
    let mut c = match updater {
        Some(u) if u.extension().is_some_and(|e| e == "AppImage") => Command::new(u),
        Some(u) => {
            let mut c = Command::new(u.with_file_name(if cfg!(windows) { "hi-ai.exe" } else { "hi-ai" }));
            c.arg("open");
            c
        }
        None => match crate::desktop::exe() {
            Ok(e) => {
                let mut c = Command::new(e);
                c.arg("--tray");
                c
            }
            Err(_) => return,
        },
    };
    c.stdout(Stdio::null()).stderr(Stdio::null());
    let _ = crate::desktop::detached(c).spawn();
}

/// `hi-ai update [--yes]`: says which version is installed and which is newest, and on a yes closes hi.ai when it runs,
/// installs through the signed updater, opens hi.ai again if it was running, and ends with the verification line. Plain lines,
/// exit 0 when the install is the newest or was updated, 1 on a failure, 2 when it needs a yes it cannot ask for.
pub fn cli(args: &[String]) -> i32 {
    let o = match options(args) {
        Ok(o) => o,
        Err(e) => {
            eprintln!("hi.ai: {e}");
            return 2;
        }
    };
    flow(&o, updater(), &crate::desktop::addr(), &mut std::io::stdout(), &mut std::io::stdin().lock(), std::io::IsTerminal::is_terminal(&std::io::stdin()))
}

fn flow(o: &Options, updater: Option<PathBuf>, addr: &str, out: &mut dyn Write, input: &mut dyn BufRead, can_ask: bool) -> i32 {
    macro_rules! say {
        ($($t:tt)*) => {{ let _ = writeln!(out, $($t)*); }};
    }
    let running = crate::desktop::answers(&addr.replace("0.0.0.0", "127.0.0.1"));
    let mut found = None;
    if let Some(up) = &updater {
        let checked = updater_command(up, &["--check"], o.address.as_deref()).stdin(Stdio::null()).stderr(Stdio::piped()).output();
        let parsed = match &checked {
            Ok(r) if r.status.success() => {
                String::from_utf8_lossy(&r.stdout).lines().last().and_then(|l| serde_json::from_str::<Found>(l).ok()).ok_or_else(|| "the updater answered in a way hi.ai does not read".to_string())
            }
            Ok(r) => Err(String::from_utf8_lossy(&r.stderr).trim().to_string()),
            Err(e) => Err(e.to_string()),
        };
        match parsed {
            Ok(f) => found = Some(f),
            Err(e) => {
                say!("hi.ai could not look for a newer release: {e}");
                return 1;
            }
        }
    }
    match &found {
        Some(f) => {
            say!("hi.ai {} is installed.", f.current);
            let Some(newest) = &f.newest else {
                say!("hi.ai {} is the newest release.", f.current);
                return 0;
            };
            say!("hi.ai {newest} is the newest release.");
            if let Some(n) = &f.notes {
                say!("{n}");
            }
        }
        None => {
            say!("This install has no window, so it updates with the install line: {}", if cfg!(windows) { INSTALL_PS1 } else { INSTALL_SH });
        }
    }
    if !o.yes {
        if !can_ask {
            say!("Run  hi.ai update --yes  to install it without a question.");
            return 2;
        }
        say!("{}", if running { "Update now? hi.ai closes first and opens again after. [y/N]" } else { "Update now? [y/N]" });
        let mut answer = String::new();
        let _ = input.read_line(&mut answer);
        if !matches!(answer.trim().to_lowercase().as_str(), "y" | "yes") {
            say!("Nothing was changed.");
            return 0;
        }
    }
    if running {
        say!("closing hi.ai");
        if !stop_running(&addr.replace("0.0.0.0", "127.0.0.1"), Duration::from_secs(20)) {
            say!("hi.ai did not close. Nothing was installed.");
            return 1;
        }
    }
    let installed = match &updater {
        Some(up) => updater_command(up, &["--update"], o.address.as_deref()).stdin(Stdio::null()).status().is_ok_and(|s| s.success()),
        None => Command::new(if cfg!(windows) { "powershell" } else { "sh" })
            .args(if cfg!(windows) { ["-NoProfile", "-Command", INSTALL_PS1] } else { ["-c", INSTALL_SH, ""] })
            .status()
            .is_ok_and(|s| s.success()),
    };
    if running {
        start_again(updater.as_deref());
        say!("hi.ai was opened again.");
    }
    if !installed {
        say!("The update did not install. hi.ai stays as it was.");
        return 1;
    }
    // what runs now is what the files say: the updater itself reports its version again (Windows finishes a moment later)
    let want = found.and_then(|f| f.newest);
    let ask = || {
        let up = updater.as_ref()?;
        let r = updater_command(up, &["--check"], o.address.as_deref()).stdin(Stdio::null()).stderr(Stdio::null()).output().ok()?;
        String::from_utf8_lossy(&r.stdout).lines().last().and_then(|l| serde_json::from_str::<Found>(l).ok()).map(|f| f.current)
    };
    let end = Instant::now() + Duration::from_secs(if cfg!(windows) { 90 } else { 1 });
    let mut now = ask();
    while want.is_some() && now != want && Instant::now() < end {
        std::thread::sleep(Duration::from_secs(2));
        now = ask();
    }
    match (&want, &now) {
        (Some(w), Some(n)) if w != n => {
            say!("The update ran, but hi.ai {n} is what is installed, not {w}.");
            1
        }
        (_, Some(n)) => {
            say!("hi.ai {n} is installed and verified.");
            0
        }
        _ => {
            say!("The update ran. The version was not checked: this install has no program that reports it.");
            0
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::steps::Update;

    #[test]
    fn the_command_reads_its_words() {
        let a = |v: &[&str]| options(&v.iter().map(|s| s.to_string()).collect::<Vec<_>>());
        assert_eq!(a(&[]), Ok(Options::default()));
        assert_eq!(a(&["--yes"]).map(|o| o.yes), Ok(true));
        assert_eq!(a(&["-y", "--address", "http://x/latest.json"]).map(|o| o.address), Ok(Some("http://x/latest.json".into())));
        assert!(a(&["--address"]).is_err() && a(&["--now"]).is_err());
    }

    #[test]
    fn the_check_line_is_read_with_or_without_a_newer_release() {
        let f: Found = serde_json::from_str(r#"{"current":"0.1.2","newest":"0.1.3","notes":null}"#).unwrap();
        assert_eq!((f.current.as_str(), f.newest.as_deref(), f.notes), ("0.1.2", Some("0.1.3"), None));
        let g: Found = serde_json::from_str(r#"{"current":"0.1.3","newest":null,"notes":null}"#).unwrap();
        assert_eq!(g.newest, None);
    }

    /// a fake app: a window program that checks and installs by a file, and a server that quits when asked
    #[cfg(unix)]
    struct Fake {
        dir: PathBuf,
    }

    #[cfg(unix)]
    impl Fake {
        fn new(name: &str, installs: bool) -> Fake {
            let dir = std::env::temp_dir().join(format!("hiai-update-{name}-{}", std::process::id()));
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(dir.join("version"), "0.1.2").unwrap();
            let script = |f: &str, body: &str| {
                let p = dir.join(f);
                std::fs::write(&p, format!("#!/bin/sh\n{body}\n")).unwrap();
                std::fs::set_permissions(&p, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
            };
            let d = dir.display();
            let install = if installs { format!("echo 0.1.3 > {d}/version") } else { "exit 1".into() };
            script(
                "hi-ai-window",
                &format!("case $1 in --check) echo \"{{\\\"current\\\":\\\"$(cat {d}/version)\\\",\\\"newest\\\":\\\"0.1.3\\\",\\\"notes\\\":null}}\" ;; --update) {install} ;; esac"),
            );
            script("hi-ai", &format!("touch {d}/opened"));
            Fake { dir }
        }
    }

    /// a server that answers until it is asked to quit; true in the flag when it was asked
    #[cfg(unix)]
    fn quitting_server() -> (String, std::sync::Arc<std::sync::atomic::AtomicBool>) {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = l.local_addr().unwrap().to_string();
        let asked = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let flag = asked.clone();
        std::thread::spawn(move || {
            while let Ok((mut s, _)) = l.accept() {
                use std::io::Read;
                let mut buf = [0u8; 1024];
                let n = s.read(&mut buf).unwrap_or(0);
                let first = String::from_utf8_lossy(&buf[..n]).to_string();
                let _ = s.write_all(b"HTTP/1.0 200 OK\r\nSet-Cookie: k=v; Path=/\r\n\r\n{}");
                if first.starts_with("POST /quit") {
                    flag.store(true, std::sync::atomic::Ordering::SeqCst);
                    return;
                }
            }
        });
        (addr, asked)
    }

    #[cfg(unix)]
    fn run_flow(o: &Options, f: &Fake, addr: &str, input: &str, can_ask: bool) -> (i32, String) {
        let mut out = Vec::new();
        let code = flow(o, Some(f.dir.join("hi-ai-window")), addr, &mut out, &mut input.as_bytes(), can_ask);
        (code, String::from_utf8(out).unwrap())
    }

    #[cfg(unix)]
    #[test]
    fn a_yes_closes_the_running_app_installs_opens_it_again_and_verifies() {
        let f = Fake::new("yes", true);
        let (addr, asked) = quitting_server();
        let (code, text) = run_flow(&Options::default(), &f, &addr, "y\n", true);
        assert_eq!(code, 0, "{text}");
        assert!(asked.load(std::sync::atomic::Ordering::SeqCst), "the running app was asked to quit first");
        for want in ["hi.ai 0.1.2 is installed.", "hi.ai 0.1.3 is the newest release.", "closing hi.ai", "hi.ai was opened again.", "hi.ai 0.1.3 is installed and verified."] {
            assert!(text.contains(want), "{want} in {text}");
        }
        for _ in 0..50 {
            if f.dir.join("opened").exists() {
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        assert!(f.dir.join("opened").exists(), "the app was started again");
        let _ = std::fs::remove_dir_all(&f.dir);
    }

    #[cfg(unix)]
    #[test]
    fn a_no_changes_nothing_and_a_missing_terminal_asks_for_yes() {
        let f = Fake::new("no", true);
        let none = "127.0.0.1:9";
        let (code, text) = run_flow(&Options::default(), &f, none, "n\n", true);
        assert_eq!((code, std::fs::read_to_string(f.dir.join("version")).unwrap().trim()), (0, "0.1.2"));
        assert!(text.contains("Nothing was changed."), "{text}");
        let (code, text) = run_flow(&Options::default(), &f, none, "", false);
        assert_eq!(code, 2, "{text}");
        assert!(text.contains("--yes") && std::fs::read_to_string(f.dir.join("version")).unwrap().trim() == "0.1.2");
        let _ = std::fs::remove_dir_all(&f.dir);
    }

    #[cfg(unix)]
    #[test]
    fn a_failed_install_says_so_and_exits_with_an_error() {
        let f = Fake::new("fail", false);
        let (code, text) = run_flow(&Options { yes: true, address: None }, &f, "127.0.0.1:9", "", false);
        assert_eq!(code, 1, "{text}");
        assert!(text.contains("The update did not install. hi.ai stays as it was."), "{text}");
        let _ = std::fs::remove_dir_all(&f.dir);
    }

    #[test]
    fn the_fixtures_fit_the_shape() {
        let u: Updates = crate::fixture::round_trip("contracts/updates.json");
        assert_eq!((u.state, u.install), (Check::Waiting, Install::Window));
        assert_eq!(u.fact(), Update::Waiting(u.newest.clone().unwrap()));
        let phases: Vec<Progress> = crate::fixture::round_trip("window/update-progress.json");
        assert_eq!(phases.first().map(|p| p.phase), Some(Phase::Checking), "a click answers at once");
        for p in &phases {
            assert_eq!(p.percent.is_some(), p.phase == Phase::Downloading);
            assert_eq!(p.error.is_some(), p.phase == Phase::Failed);
            assert_eq!(p.notes.is_some(), p.phase == Phase::Offer);
        }
    }

    #[test]
    fn the_flow_reads_the_check() {
        let at = |state, newest: Option<&str>, error: Option<&str>| {
            Updates { version: "0.1.3".into(), newest: newest.map(Into::into), notes: None, checked: None, state, error: error.map(Into::into), install: Install::Window }.fact()
        };
        assert_eq!(at(Check::NotChecked, None, None), Update::NotChecked);
        assert_eq!(at(Check::Current, Some("0.1.3"), None), Update::Current);
        assert_eq!(at(Check::Waiting, Some("0.1.4"), None), Update::Waiting("0.1.4".into()));
        assert_eq!(at(Check::Failed, None, Some("no network")), Update::Failed("no network".into()));
        assert!(matches!(at(Check::Failed, None, None), Update::Failed(e) if !e.is_empty()), "a failure always says something");
    }

    #[test]
    fn the_server_reads_the_release_list_newer_current_or_why_not() {
        let at = |list: Result<&str, &str>| read_list(list.map(String::from).map_err(String::from), "0.1.9", "2026-11-21T21:00:00Z".into(), Install::Command);
        let out = at(Ok(r#"{"version": "v0.1.10", "notes": "Fixes.", "platforms": {}}"#));
        assert_eq!((out.state, out.newest.as_deref(), out.notes.as_deref()), (Check::Waiting, Some("0.1.10"), Some("Fixes.")));
        assert_eq!(out.fact(), Update::Waiting("0.1.10".into()));
        assert_eq!(at(Ok(r#"{"version": "0.1.9"}"#)).state, Check::Current);
        assert_eq!(at(Ok(r#"{"version": "0.1.8"}"#)).state, Check::Current, "an older list is no update");
        let bad = at(Ok("<html>"));
        assert_eq!((bad.state, bad.error.is_some()), (Check::Failed, true));
        assert!(matches!(at(Err("hi.ai could not reach the release list.")).fact(), Update::Failed(e) if e.contains("reach")));
        assert_eq!(last().state, Check::NotChecked, "nothing is known before the first check");
    }
}
