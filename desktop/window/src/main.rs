//! The hi.ai app window: a Tauri window around the pages the hi-ai server serves on 127.0.0.1. The pages need nothing from
//! Tauri (no commands, no capabilities); the window only frames them, keeps one copy, asks before it quits and can start the
//! server itself and offers each new release (`updates`). This is what desktop/window.py does, for Linux, Windows and macOS. It
//! wears the design the person picked (web/designs.json, the pick in look.json) and follows a new pick within half a second: the
//! window ground, the start page, on Linux the GTK parts (the open list of a dropdown, the close question, a GTK title bar)
//! and on KDE with X11 the title bar.
//!
//!     hi-ai-window [URL]
//!     hi-ai-window --update [ADDRESS]
//!     hi-ai-window --check [ADDRESS]
//!     hi-ai-window update [--yes]
#![cfg_attr(windows, windows_subsystem = "windows")]

use std::{
    io::{Read, Write},
    net::{TcpStream, ToSocketAddrs},
    path::PathBuf,
    process::{Child, Command, Stdio},
    sync::{
        atomic::{AtomicBool, Ordering::SeqCst},
        Mutex,
    },
    time::{Duration, Instant},
};
use tauri::{
    webview::{NewWindowResponse, PermissionKind, PermissionResponse},
    AppHandle, Manager, RunEvent, Theme, Url, WebviewUrl, WebviewWindow, WebviewWindowBuilder, WindowEvent,
};
#[cfg(not(target_os = "linux"))]
use tauri_plugin_dialog::{DialogExt, MessageDialogButtons};
use tauri_plugin_opener::OpenerExt;
use tauri_plugin_updater::UpdaterExt;
use tauri_plugin_window_state::{AppHandleExt, StateFlags, WindowExt};

/// the Cockpit, the page `hi-ai open` and the tray open too
const DEFAULT_URL: &str = "http://127.0.0.1:8650/idea";
/// the server ends itself within 6 s of a quit; the window kills the one it started only after this
const SERVER_STOP_LIMIT: Duration = Duration::from_secs(8);
/// how often the window looks for a newer release after the first look, a little after it starts
const CHECK_EVERY: Duration = Duration::from_secs(3600);
const FLAGS: StateFlags = StateFlags::SIZE.union(StateFlags::POSITION).union(StateFlags::MAXIMIZED);
/// the six designs, the same file the server and the pages read
const DESIGNS: &str = include_str!("../../../web/designs.json");
/// KDE's title bar colours per design and the app icon per design, written by tools/designs.py from DESIGNS
const SCHEMES: &[(&str, &str)] = &[
    ("css", include_str!("../../hi-ai-css.colors")),
    ("html", include_str!("../../hi-ai-html.colors")),
    ("javascript", include_str!("../../hi-ai-javascript.colors")),
    ("python", include_str!("../../hi-ai-python.colors")),
    ("rust", include_str!("../../hi-ai-rust.colors")),
    ("shell", include_str!("../../hi-ai-shell.colors")),
];
#[cfg(target_os = "linux")]
/// per design: the `ai` icon (window open and shown) and the `hi` icon (closed or minimised), S120
const ICONS: &[(&str, &str, &str)] = &[
    ("css", include_str!("../../../web/icon-ai-css.svg"), include_str!("../../../web/icon-hi-css.svg")),
    ("html", include_str!("../../../web/icon-ai-html.svg"), include_str!("../../../web/icon-hi-html.svg")),
    ("javascript", include_str!("../../../web/icon-ai-javascript.svg"), include_str!("../../../web/icon-hi-javascript.svg")),
    ("python", include_str!("../../../web/icon-ai-python.svg"), include_str!("../../../web/icon-hi-python.svg")),
    ("rust", include_str!("../../../web/icon-ai-rust.svg"), include_str!("../../../web/icon-hi-rust.svg")),
    ("shell", include_str!("../../../web/icon-ai-shell.svg"), include_str!("../../../web/icon-hi-shell.svg")),
];

/// what the window knows besides the page: the server it started (and so stops), when it was last shown, and that a quit is under way
struct State {
    url: Url,
    /// the design the window wears now
    design: Mutex<String>,
    server: Mutex<Option<Child>>,
    shown_at: Mutex<Instant>,
    quitting: AtomicBool,
    /// an update installs: the server is gone on purpose, so the window stays
    updating: AtomicBool,
    /// the newer release the page offers (web/ui.js hiaiUpdate)
    ready: Mutex<Option<String>>,
    /// a click or an install is working; a second click is answered with what it shows now
    busy: AtomicBool,
    /// what the page was last told about the update (the sheet's words), so a click while it works shows it again
    last: Mutex<Option<serde_json::Value>>,
    /// a newer version is already installed on disk, and this window still runs the old one
    restart_to: Mutex<Option<String>>,
    /// set at start from the note an install leaves; the page is told once after it loads
    done: Mutex<Option<String>>,
}

fn main() {
    let context = tauri::generate_context!();
    match std::env::args().nth(1).as_deref() {
        Some("--update") => return update_alone(context, std::env::args().nth(2), false),
        Some("--check") => return update_alone(context, std::env::args().nth(2), true),
        // `hi.ai update` from the app's own program (the AppImage): the server program does the work, with this one as the installer
        Some("update") => return update_command(),
        _ => {}
    }
    // the close dialog and a select's list are GTK's own: dark, unless the person picked a theme
    #[cfg(target_os = "linux")]
    if std::env::var_os("GTK_THEME").is_none() {
        std::env::set_var("GTK_THEME", "Adwaita:dark");
    }
    let arg = |n| std::env::args().nth(n);
    let url = Url::parse(&arg(1).unwrap_or_else(|| DEFAULT_URL.into())).unwrap_or_else(|e| {
        eprintln!("hi-ai-window: that address is not a URL: {e}");
        std::process::exit(2)
    });
    gpu_workaround();
    let design = Mutex::new(picked(&config_dir().join("look.json")));
    let state = State {
        url,
        design,
        server: Mutex::new(None),
        shown_at: Mutex::new(Instant::now()),
        quitting: AtomicBool::new(false),
        updating: AtomicBool::new(false),
        ready: Mutex::new(None),
        busy: AtomicBool::new(false),
        last: Mutex::new(None),
        restart_to: Mutex::new(None),
        done: Mutex::new(None),
    };
    tauri::Builder::default()
        // first, so a second start hands over and exits before it opens anything; the open window shows itself
        .plugin(tauri_plugin_single_instance::init(|app, _, _| {
            if let Some(w) = app.get_webview_window("main") {
                bring(&w);
            }
        }))
        .plugin(tauri_plugin_window_state::Builder::default().with_state_flags(FLAGS).build())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .manage(state)
        .setup(|app| {
            // only a release build carries the updater's key and address (packages.yml adds them on a version tag); any other build never updates
            if app.config().plugins.0.contains_key("updater") {
                app.handle().plugin(tauri_plugin_updater::Builder::new().build())?;
            }
            open(app.handle())?;
            Ok(())
        })
        .build(context)
        .expect("the window could not start")
        .run(|app, event| {
            // the window hides instead of closing, so the last window closing never ends the program; only a quit does
            if let RunEvent::ExitRequested { api, code: None, .. } = event {
                if !app.state::<State>().quitting.load(SeqCst) {
                    api.prevent_exit();
                }
            }
        });
}

/// With the proprietary NVIDIA driver a WebKitGTK window can stay blank unless the DMA-BUF renderer is off; other drivers
/// keep it, and a value the person set stays.
fn gpu_workaround() {
    if cfg!(target_os = "linux") && std::env::var_os("WEBKIT_DISABLE_DMABUF_RENDERER").is_none() && std::path::Path::new("/proc/driver/nvidia/version").exists() {
        std::env::set_var("WEBKIT_DISABLE_DMABUF_RENDERER", "1");
    }
}

/// hi.ai's settings folder, as the server finds it (src/agent.rs config_dir): $XDG_CONFIG_HOME/hi.ai, else ~/.config/hi.ai
fn config_dir() -> PathBuf {
    let home = || PathBuf::from(std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")).unwrap_or_default()).join(".config");
    std::env::var_os("XDG_CONFIG_HOME").filter(|v| !v.is_empty()).map_or_else(home, PathBuf::from).join("hi.ai")
}

/// a design's ground, ink and signal ("#RRGGBB"), None for an id designs.json does not have
fn colours(id: &str) -> Option<[String; 3]> {
    let d: serde_json::Value = serde_json::from_str(DESIGNS).ok()?;
    let lang = d["languages"].as_array()?.iter().find(|l| l["id"] == id)?;
    let p = &d["palettes"][lang["palette"].as_str()?];
    Some(["ground", "ink", "signal"].map(|r| p[r]["hex"].as_str().unwrap_or_default().to_string()))
}

/// The pick the server keeps (src/look.rs read): {"design":"<id>"}; the looks before the designs, {"mode":"dark"} and
/// {"mode":"light"}, are HTML's and Python's; anything else is designs.json's default.
fn picked(file: &std::path::Path) -> String {
    let v = std::fs::read_to_string(file).ok().and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok()).unwrap_or_default();
    let id = match (v["design"].as_str(), v["mode"].as_str()) {
        (Some(id), _) => id,
        (None, Some("dark")) => "html",
        (None, Some("light")) => "python",
        _ => "",
    };
    if colours(id).is_some() {
        return id.to_string();
    }
    serde_json::from_str::<serde_json::Value>(DESIGNS).ok().and_then(|d| d["default"].as_str().map(String::from)).unwrap_or_default()
}

/// Runs in the page after each load and on a change: the window's start page takes the ground and ink, a hi.ai page
/// changes design the way its own design list does (web/ui.js), which does nothing when it already wears it.
/// "still": WebKitGTK without its DMA-BUF renderer never runs a view transition and the page stops (found 15 Nov), so no wipe.
fn page_js(id: &str, [ground, ink, _]: &[String; 3]) -> String {
    let still = std::env::var("WEBKIT_DISABLE_DMABUF_RENDERER").is_ok_and(|v| v != "0");
    let c = serde_json::json!({"ground": ground, "ink": ink, "id": id, "still": still});
    format!("if (document.documentElement) document.documentElement.classList.add('in-window'); window.hiaiStart = {c}; if (window.hiaiPaint) hiaiPaint(hiaiStart); else if (window.hiaiDesign && document.documentElement && document.documentElement.dataset.design !== hiaiStart.id) hiaiDesign(hiaiStart.id);")
}

fn host_port(url: &Url) -> (String, u16) {
    (url.host_str().unwrap_or("127.0.0.1").to_string(), url.port_or_known_default().unwrap_or(80))
}

fn answers(url: &Url) -> bool {
    host_port(url).to_socket_addrs().ok().and_then(|mut a| a.next()).is_some_and(|a| TcpStream::connect_timeout(&a, Duration::from_secs(1)).is_ok())
}

/// the `hi-ai` program next to this one, else the one on PATH
fn server_program() -> PathBuf {
    let name = if cfg!(windows) { "hi-ai.exe" } else { "hi-ai" };
    std::env::current_exe().ok().and_then(|e| Some(e.parent()?.join(name))).filter(|p| p.is_file()).unwrap_or_else(|| name.into())
}

/// hi.ai's own pages (and the window's own start page) stay in the window
fn stays(u: &Url, home: &Url) -> bool {
    u.origin() == home.origin() || matches!(u.scheme(), "data" | "blob" | "about" | "tauri") || u.host_str() == Some("tauri.localhost")
}

fn open(app: &AppHandle) -> tauri::Result<()> {
    let st = app.state::<State>();
    // read here, after the single-instance check: a second start that only hands over must not take the note
    if let Ok(mut done) = st.done.lock() {
        *done = updated_note();
    }
    let up = answers(&st.url);
    // without a server the window opens on its own page and takes the real one when the server answers
    let first = if up { WebviewUrl::External(st.url.clone()) } else { WebviewUrl::App("index.html".into()) };
    let home = st.url.clone();
    let id = st.design.lock().map(|d| d.clone()).unwrap_or_default();
    let cols = colours(&id).unwrap_or_default();
    let nav_app = app.clone();
    let mut b = WebviewWindowBuilder::new(app, "main", first)
        .title("hi.ai")
        .decorations(false)
        .inner_size(1280.0, 860.0)
        // opens finished: shown by the first page load, not before
        .visible(false)
        // the start page reads its colours before it draws (frontend/index.html)
        .initialization_script(page_js(&id, &cols))
        // a dark title bar wherever the system can draw one; KDE on X11 gets the app colours below
        .theme(Some(Theme::Dark))
        // hi.ai's own pages stay in the window; every other address opens in the person's default browser
        .on_navigation(move |u| {
            if !stays(u, &home) {
                let _ = nav_app.opener().open_url(u.to_string(), None::<&str>);
                return false;
            }
            // the page's "update to" link (web/ui.js): the window installs, the page stays as it is
            if u.path() == "/app-update" {
                let app = nav_app.clone();
                let what = u.query().unwrap_or_default().to_string();
                std::thread::spawn(move || update_request(&app, &what));
                return false;
            }
            // frameless header controls and resize handles (web/ui.js)
            if u.path() == "/app-win" {
                if let Some(cmd) = parse_win_cmd(u.query().unwrap_or_default()) {
                    handle_win_cmd(&nav_app, cmd);
                }
                return false;
            }
            true
        })
        // target=_blank and window.open: nothing opens in a new window, the address goes to the browser
        .on_new_window({
            let app = app.clone();
            move |u, _| {
                let _ = app.opener().open_url(u.to_string(), None::<&str>);
                NewWindowResponse::Deny
            }
        })
        // the Speak button records in the page: WebKitGTK, WebView2 and WKWebView each ask the host, so the host says yes to the microphone only
        .on_permission_request(|_, kind| if kind == PermissionKind::Microphone { PermissionResponse::Allow } else { PermissionResponse::Default })
        .on_page_load(|w, p| {
            if matches!(p.event(), tauri::webview::PageLoadEvent::Finished) {
                // a pick made while this page loaded
                let id = w.state::<State>().design.lock().map(|d| d.clone()).unwrap_or_default();
                if let Some(cols) = colours(&id) {
                    let _ = w.eval(page_js(&id, &cols));
                }
                if let Some(version) = w.state::<State>().ready.lock().ok().and_then(|r| r.clone()) {
                    let _ = w.eval(update_js(&version));
                }
                if let Some(version) = w.state::<State>().restart_to.lock().ok().and_then(|r| r.clone()) {
                    let _ = w.eval(restart_js(Some(&version).filter(|v| !v.is_empty()).map(String::as_str)));
                }
                // right after an update: the new version says so, once
                let running = w.app_handle().package_info().version.to_string();
                let on_server = p.url().origin() == w.state::<State>().url.origin();
                if let Some(to) = on_server.then(|| w.state::<State>().done.lock().ok().and_then(|mut d| d.take())).flatten().filter(|to| *to == running) {
                    let p = progress("done", None, Some(&to), None, None);
                    // a page may send the window on (first run goes to setup) and its script starts late: a moment later, on whatever page is there
                    let w = w.clone();
                    std::thread::spawn(move || {
                        std::thread::sleep(Duration::from_millis(1500));
                        let _ = w.eval(format!(
                            "(function f(n) {{ if (window.hiaiUpdateProgress && typeof hiaiDeck != 'undefined') hiaiUpdateProgress({p}); else if (n < 50) setTimeout(f, 200, n + 1); }})(0);"
                        ));
                    });
                }
                let _ = w.show();
                sync_icon(&w);
            }
        });
    if let Ok(ground) = cols[0].parse() {
        b = b.background_color(ground);
    }
    if let Some(icon) = app.default_window_icon() {
        b = b.icon(icon.clone())?;
    }
    let w = b.build()?;
    let _ = w.restore_state(FLAGS);
    #[cfg(target_os = "linux")]
    warm_icons();
    wear(&w, &id);
    let shown = w.clone();
    // a page that never finishes still gets its window
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(2500));
        let _ = shown.show();
        sync_icon(&shown);
    });
    let h = app.clone();
    w.on_window_event(move |e| window_event(&h, e));
    let h = app.clone();
    std::thread::spawn(move || watch(&h, up));
    let h = app.clone();
    std::thread::spawn(move || follow(&h));
    #[cfg(unix)]
    {
        let h = app.clone();
        std::thread::spawn(move || listen(&h));
    }
    #[cfg(unix)]
    on_stop_signals(app.clone());
    let h = app.clone();
    std::thread::spawn(move || watch_install(&h));
    if app.config().plugins.0.contains_key("updater") {
        let h = app.clone();
        std::thread::spawn(move || updates(&h));
    }
    Ok(())
}

/// Looks for a newer release a little after the start and then every hour (latest.json on the GitHub releases page; the
/// address and the public key come in with packages.yml on a version tag). A new one shows in the page's status line, and
/// the first time per start also as the update question in the page's sheet. It installs only after a yes. The updater
/// installs only what the release key signed. A newer version that an outside install already put on disk is not offered
/// again: the page offers the restart instead (`watch_install`).
fn updates(app: &AppHandle) {
    let mut wait = Duration::from_secs(20);
    let mut asked = String::new();
    loop {
        std::thread::sleep(wait);
        wait = CHECK_EVERY;
        if app.state::<State>().restart_to.lock().is_ok_and(|r| r.is_some()) {
            continue;
        }
        match newest(app, None) {
            Ok(Some(update)) => {
                offer_in_page(app, &update.version);
                if update.version != asked && !app.state::<State>().busy.load(SeqCst) {
                    say(app, offer_progress(&update));
                    asked = update.version;
                }
            }
            Ok(None) => {}
            Err(e) => eprintln!("hi-ai-window: the update check failed: {e}"),
        }
    }
}

/// the newer release than this one, from the configured update list or from `address`
fn newest(app: &AppHandle, address: Option<&str>) -> Result<Option<tauri_plugin_updater::Update>, String> {
    let mut list = app.updater_builder();
    if let Some(a) = address {
        list = list.endpoints(vec![Url::parse(a).map_err(|e| format!("{a} is not an address: {e}"))?]).map_err(|e| e.to_string())?;
    }
    let updater = list.build().map_err(|e| e.to_string())?;
    tauri::async_runtime::block_on(updater.check()).map_err(|e| e.to_string())
}

/// what the page runs to offer `version` in its status line (web/ui.js); a page without the status line ignores it
fn update_js(version: &str) -> String {
    format!("if (window.hiaiUpdate) hiaiUpdate({});", serde_json::Value::String(version.into()))
}

/// the status line says "restart to finish the update" instead of offering the same update again
fn restart_js(version: Option<&str>) -> String {
    format!("if (window.hiaiUpdate) hiaiUpdate({}, true);", serde_json::json!(version))
}

fn offer_in_page(app: &AppHandle, version: &str) {
    if let Ok(mut ready) = app.state::<State>().ready.lock() {
        *ready = Some(version.into());
    }
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.eval(update_js(version));
    }
}

/// what the sheet in the page shows (web/ui.js hiaiUpdateProgress, src/updates.rs Progress); every field is always there
fn progress(phase: &str, percent: Option<u8>, version: Option<&str>, notes: Option<&str>, error: Option<&str>) -> serde_json::Value {
    serde_json::json!({"phase": phase, "percent": percent, "version": version, "notes": notes, "error": error})
}

fn offer_progress(update: &tauri_plugin_updater::Update) -> serde_json::Value {
    progress("offer", None, Some(&update.version), update.body.as_deref().map(str::trim).filter(|n| !n.is_empty()), None)
}

/// tells the page, and keeps it for a click that comes while this still shows
fn say(app: &AppHandle, p: serde_json::Value) {
    if let Ok(mut last) = app.state::<State>().last.lock() {
        *last = Some(p.clone());
    }
    if let Some(w) = app.get_webview_window("main") {
        // the page's script may not have run yet: ask again for 10 seconds
        let _ = w.eval(format!("(function f(n) {{ if (window.hiaiUpdateProgress && typeof hiaiDeck != 'undefined') hiaiUpdateProgress({p}); else if (n < 50) setTimeout(f, 200, n + 1); }})(0);"));
    }
}

/// The page asks (web/ui.js): a plain click is "look for a newer release and show me", `?go` is the yes, `?restart` finishes an
/// install that happened outside. Every call is answered in the page at once, whatever is already going on.
fn update_request(app: &AppHandle, what: &str) {
    let st = app.state::<State>();
    if st.busy.swap(true, SeqCst) {
        // working already: show what it shows now
        let again = st.last.lock().ok().and_then(|l| l.clone()).unwrap_or_else(|| progress("checking", None, None, None, None));
        say(app, again);
        return;
    }
    match what {
        "restart" => {
            say(app, progress("restarting", None, None, None, None));
            st.updating.store(true, SeqCst);
            leave(app);
            app.restart();
        }
        "go" => {
            say(app, progress("checking", None, None, None, None));
            match newest(app, None) {
                Ok(Some(update)) => install(app, &update),
                Ok(None) => say(app, progress("newest", None, Some(&app.package_info().version.to_string()), None, None)),
                Err(e) => say(app, progress("failed", None, None, None, Some(&format!("hi.ai could not look for a newer release: {e}")))),
            }
        }
        _ => {
            say(app, progress("checking", None, None, None, None));
            match newest(app, None) {
                Ok(Some(update)) => {
                    offer_in_page(app, &update.version);
                    say(app, offer_progress(&update));
                }
                Ok(None) => say(app, progress("newest", None, Some(&app.package_info().version.to_string()), None, None)),
                Err(e) => say(app, progress("failed", None, None, None, Some(&format!("hi.ai could not look for a newer release: {e}")))),
            }
        }
    }
    // the install clears this itself while it works; after an answer the next click may ask again
    if !st.updating.load(SeqCst) {
        st.busy.store(false, SeqCst);
    }
}

/// `hi-ai-window --update [ADDRESS]`: installs the newest release with no window and no question, while hi.ai is closed, and
/// ends with 0 (installed, or this is the newest) or 1. ADDRESS replaces the update list's address: the release check points
/// it at the release it tests. Windows finishes the install a moment after this program ends.
/// `--check [ADDRESS]` installs nothing and prints one line of JSON: {"current","newest","notes"} (`hi-ai update` reads it).
fn update_alone(context: tauri::Context<tauri::Wry>, address: Option<String>, check_only: bool) {
    let app = tauri::Builder::default().build(context).expect("hi.ai could not start");
    if !app.config().plugins.0.contains_key("updater") {
        eprintln!("hi-ai-window: only a release build updates itself");
        std::process::exit(1);
    }
    let found = app.handle().plugin(tauri_plugin_updater::Builder::new().build()).map_err(|e| e.to_string()).and_then(|()| newest(app.handle(), address.as_deref()));
    let done = found.and_then(|found| {
        if check_only {
            let notes = found.as_ref().and_then(|u| u.body.as_deref()).map(str::trim).filter(|n| !n.is_empty());
            return Ok(serde_json::json!({"current": app.package_info().version.to_string(), "newest": found.as_ref().map(|u| &u.version), "notes": notes}).to_string());
        }
        let Some(update) = found else { return Ok(format!("hi.ai {} is the newest release", app.package_info().version)) };
        println!("installing hi.ai {} over {}", update.version, update.current_version);
        let installed = format!("installed hi.ai {}", update.version);
        tauri::async_runtime::block_on(update.restart_after_install(false).download_and_install(|_, _| {}, || {})).map(|()| installed).map_err(|e| e.to_string())
    });
    match done {
        Ok(text) => println!("{text}"),
        Err(e) => {
            eprintln!("hi-ai-window: the update failed: {e}");
            std::process::exit(1);
        }
    }
}

/// `hi-ai-window update`: the server program's `update` with this program as the installer
fn update_command() {
    let me = std::env::var_os("APPIMAGE").map(PathBuf::from).or_else(|| std::env::current_exe().ok());
    let mut cmd = Command::new(server_program());
    cmd.arg("update").args(std::env::args().skip(2));
    if let Some(me) = me {
        cmd.env("HI_AI_UPDATER", me);
    }
    std::process::exit(cmd.status().ok().and_then(|s| s.code()).unwrap_or(1));
}

/// The install: download (the updater checks the signature), install, close hi.ai, open it again. Every phase shows in the
/// page; a failure says so there and leaves the running version as it was. Windows closes hi.ai first, it cannot replace
/// hi-ai.exe while it runs.
fn install(app: &AppHandle, update: &tauri_plugin_updater::Update) {
    let st = app.state::<State>();
    st.updating.store(true, SeqCst);
    let version = update.version.clone();
    let mut got = 0u64;
    let mut shown = 101u8;
    say(app, progress("downloading", Some(0), Some(&version), None, None));
    let bytes = tauri::async_runtime::block_on(update.download(
        |n, total| {
            got += n as u64;
            let percent = total.filter(|t| *t > 0).map_or(0, |t| (got * 100 / t).min(100) as u8);
            if percent != shown {
                shown = percent;
                say(app, progress("downloading", Some(percent), Some(&version), None, None));
            }
        },
        || say(app, progress("installing", None, Some(&version), None, None)),
    ));
    let done = bytes.and_then(|b| {
        if cfg!(windows) {
            leave(app);
        }
        update.install(b)
    });
    match done {
        Ok(()) => {
            say(app, progress("restarting", None, Some(&version), None, None));
            note_updated(&version);
            leave(app);
            app.restart();
        }
        Err(e) => {
            say(app, progress("failed", None, Some(&version), None, Some(&format!("The update did not install: {e}. hi.ai stays as it was."))));
            if st.quitting.load(SeqCst) {
                // the server already stopped for the installer: opening again starts it
                app.restart();
            }
            st.updating.store(false, SeqCst);
            st.busy.store(false, SeqCst);
        }
    }
}

/// the note an install leaves for the window that starts after it: {"to": "<version>"}
fn updated_file() -> PathBuf {
    config_dir().join("updated.json")
}

fn note_updated(version: &str) {
    let _ = std::fs::create_dir_all(config_dir());
    let _ = std::fs::write(updated_file(), serde_json::json!({"to": version}).to_string());
}

/// the version an install said it made, when this window is that version; the note goes either way
fn updated_note() -> Option<String> {
    let file = updated_file();
    let to = std::fs::read_to_string(&file).ok().and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok()).and_then(|v| v["to"].as_str().map(String::from));
    let _ = std::fs::remove_file(&file);
    to
}

/// what tells that someone replaced the program files under this running window: size, time and (on Unix) the file's number
#[derive(Clone, PartialEq, Eq, Debug)]
struct Stamp(Option<(u64, std::time::SystemTime, u64)>);

fn stamp(file: &std::path::Path) -> Stamp {
    #[cfg(unix)]
    let number = |m: &std::fs::Metadata| std::os::unix::fs::MetadataExt::ino(m);
    #[cfg(not(unix))]
    let number = |_: &std::fs::Metadata| 0;
    Stamp(std::fs::metadata(file).ok().and_then(|m| Some((m.len(), m.modified().ok()?, number(&m)))))
}

/// the files a replaced install changes: the AppImage itself, else the server program next to this one
fn installed_files() -> PathBuf {
    std::env::var_os("APPIMAGE").map(PathBuf::from).unwrap_or_else(server_program)
}

/// An install from outside (`hi.ai update` in another terminal, a package manager, the install line) replaced the files while
/// this window keeps running the old code. Pure: it counts as finished when the files changed and name another version than this one.
/// A file that changed with no readable version still counts (an AppImage cannot be asked); the same version does not.
fn replaced(before: &Stamp, now: &Stamp, running: &str, on_disk: Option<&str>) -> bool {
    before != now && now.0.is_some() && on_disk.is_none_or(|v| v != running)
}

/// the version the program next to this one reports: "hi.ai 0.1.3"
fn version_on_disk() -> Option<String> {
    if std::env::var_os("APPIMAGE").is_some() {
        return None;
    }
    let out = Command::new(server_program()).arg("--version").stdin(Stdio::null()).stderr(Stdio::null()).output().ok()?;
    String::from_utf8(out.stdout).ok()?.trim().strip_prefix("hi.ai ").map(String::from)
}

/// every 15 seconds: did an outside install replace the program files? Then the page offers "restart to finish the update".
fn watch_install(app: &AppHandle) {
    let file = installed_files();
    let before = stamp(&file);
    let running = app.package_info().version.to_string();
    loop {
        std::thread::sleep(Duration::from_secs(15));
        let now = stamp(&file);
        if before == now || app.state::<State>().updating.load(SeqCst) {
            continue;
        }
        // the file may be half written: look again a little later
        std::thread::sleep(Duration::from_secs(3));
        let now = stamp(&file);
        let version = version_on_disk();
        if !replaced(&before, &now, &running, version.as_deref()) {
            continue;
        }
        let st = app.state::<State>();
        if let Ok(mut r) = st.restart_to.lock() {
            *r = Some(version.clone().unwrap_or_default());
        }
        if let Ok(mut r) = st.ready.lock() {
            *r = None;
        }
        if let Some(w) = app.get_webview_window("main") {
            let _ = w.eval(restart_js(version.as_deref()));
        }
        say(app, progress("restart", None, version.as_deref(), None, None));
        return;
    }
}

/// what Quit does before the program ends: the place saved, the server stopped
fn leave(app: &AppHandle) {
    app.state::<State>().quitting.store(true, SeqCst);
    save_place(app);
    stop_server(app);
}

/// Puts design `id` on the window: its ground behind the page, the GTK parts, the KDE title bar, the app icon. Main thread.
fn wear(w: &WebviewWindow, id: &str) {
    let Some(cols) = colours(id) else { return };
    if let Ok(ground) = cols[0].parse() {
        let _ = w.set_background_color(Some(ground));
    }
    gtk_colours(w, id, &cols);
}

/// Watches the saved pick twice a second (a stat, no read while it stays the same); a new design goes on the window and
/// into the page. The page that made the pick has changed already; a pick made in a browser tab reaches the window this way.
fn follow(app: &AppHandle) {
    let file = config_dir().join("look.json");
    let stamp = || std::fs::metadata(&file).and_then(|m| m.modified()).ok();
    let mut seen = stamp();
    loop {
        std::thread::sleep(Duration::from_millis(500));
        let now = stamp();
        if now == seen {
            continue;
        }
        seen = now;
        take(app, picked(&file));
    }
}

/// a new design on the window, its icon and the page, once; the poll and the server's push both end here
fn take(app: &AppHandle, id: String) {
    match app.state::<State>().design.lock() {
        Ok(mut cur) if *cur != id && colours(&id).is_some() => cur.clone_from(&id),
        _ => return,
    }
    let h = app.clone();
    let _ = app.run_on_main_thread(move || {
        if let Some(w) = h.get_webview_window("main") {
            wear(&w, &id);
            #[cfg(target_os = "linux")]
            set_icon_for(&w, &id);
            if let Some(cols) = colours(&id) {
                let _ = w.eval(page_js(&id, &cols));
            }
        }
    });
}

/// The server pushes "design <id> ..." here the moment a pick is kept (src/desktop.rs tell_window), so the title bar and icon
/// change with the page instead of up to half a second later.
#[cfg(unix)]
fn listen(app: &AppHandle) {
    use std::os::unix::net::UnixListener;
    // SAFETY: getuid only reads the calling process's user id
    let path = std::env::temp_dir().join(format!("hi-ai-window-{}", unsafe { libc::getuid() }));
    let _ = std::fs::remove_file(&path);
    let Ok(listener) = UnixListener::bind(&path) else { return };
    for mut stream in listener.incoming().flatten() {
        let mut text = String::new();
        // one client that never closes must not hold up the next pick
        let _ = stream.set_read_timeout(Some(Duration::from_secs(1)));
        if stream.read_to_string(&mut text).is_ok() {
            if let Some(id) = text.strip_prefix("design ").and_then(|t| t.split_whitespace().next()) {
                take(app, id.to_string());
            }
        }
    }
}

fn window_event(app: &AppHandle, e: &WindowEvent) {
    let st = app.state::<State>();
    match e {
        WindowEvent::CloseRequested { api, .. } if !st.quitting.load(SeqCst) => {
            api.prevent_close();
            ask_quit(app);
        }
        // minimise means: into the tray. Decide a moment later and only if it is still minimised: while a window comes back the
        // desktop can report "minimised" for a few milliseconds (found with the old window, 13 Nov 2026)
        // shortcut: only where the system reports a minimise to the app; Wayland compositors do not, so there the window stays, upgrade with the tray
        WindowEvent::Resized(_) | WindowEvent::Focused(false) if st.shown_at.lock().is_ok_and(|t| t.elapsed() > Duration::from_secs(1)) => {
            let app = app.clone();
            std::thread::spawn(move || {
                // the shown_at guard above already skips KWin's late "minimised" on a restore, so this only lets the state settle
                std::thread::sleep(Duration::from_millis(60));
                if let Some(w) = app.get_webview_window("main").filter(|w| w.is_minimized().unwrap_or(false)) {
                    save_place(&app);
                    sync_icon(&w);
                    let _ = w.hide();
                }
            });
        }
        _ => {}
    }
}

/// shows the window and brings it forward, also from minimised or hidden
fn bring(w: &WebviewWindow) {
    if let Ok(mut t) = w.state::<State>().shown_at.lock() {
        *t = Instant::now();
    }
    // leave "minimised" first, then show: one normal map, and a maximised window comes back maximised
    let _ = w.unminimize();
    let _ = w.show();
    sync_icon(w);
    let _ = w.set_focus();
}

/// Close asks first; Quit saves the place, tells the server to stop and ends the program. The server this window started is
/// stopped for sure, any other one is asked to quit the way the old window did (the question says "Quit hi.ai").
fn ask_quit(app: &AppHandle) {
    let app = app.clone();
    std::thread::spawn(move || {
        let busy = running(&app.state::<State>().url);
        let text = if busy > 0 {
            format!("{busy} task{} on the board {} still running and will stop. Their work so far stays in their worktrees.", if busy == 1 { "" } else { "s" }, if busy == 1 { "is" } else { "are" })
        } else {
            "Your board, notes and reports are saved. To keep hi.ai running in the tray, minimise the window instead.".into()
        };
        #[cfg(target_os = "linux")]
        quit_question(&app, text);
        #[cfg(not(target_os = "linux"))]
        let h = app.clone();
        #[cfg(not(target_os = "linux"))]
        app.dialog().message(text).title("Quit hi.ai?").buttons(MessageDialogButtons::OkCancelCustom("Quit".into(), "Cancel".into())).show(move |yes| {
            if yes {
                std::thread::spawn(move || quit(&h));
            }
        });
    });
}

/// The quit question as a GTK dialog of our own, so its KDE title bar wears the design like the window's (the dialog plugin's
/// window cannot be reached to name a colour scheme on it). Main thread.
#[cfg(target_os = "linux")]
fn quit_question(app: &AppHandle, text: String) {
    let h = app.clone();
    let _ = app.run_on_main_thread(move || {
        use gtk::prelude::{Cast, DialogExt, DialogExtManual, GtkWindowExt, WidgetExt};
        let parent = h.get_webview_window("main").and_then(|w| w.gtk_window().ok());
        let d = gtk::MessageDialog::new(parent.as_ref(), gtk::DialogFlags::MODAL | gtk::DialogFlags::DESTROY_WITH_PARENT, gtk::MessageType::Question, gtk::ButtonsType::None, &text);
        d.set_title("Quit hi.ai?");
        d.add_buttons(&[("Cancel", gtk::ResponseType::Cancel), ("Quit", gtk::ResponseType::Accept)]);
        d.set_default_response(gtk::ResponseType::Accept);
        if let Ok(id) = h.state::<State>().design.lock().map(|d| d.clone()) {
            kde_scheme(d.upcast_ref(), &id);
        }
        d.connect_response(move |d, answer| {
            d.close();
            if answer == gtk::ResponseType::Accept {
                let h = h.clone();
                std::thread::spawn(move || quit(&h));
            }
        });
        d.show_all();
    });
}

/// Quit: the window is gone at once, the server stops behind it
fn quit(app: &AppHandle) {
    hide_now(app);
    leave(app);
    app.exit(0);
}

/// TERM, HUP and INT end the window the way Quit does: hidden at once, the server asked to stop. The handler only writes a
/// byte to a pipe; a thread reads it and quits (a signal handler may not do more). Handled signals reset on exec, so the
/// server this window starts keeps its own.
#[cfg(unix)]
fn on_stop_signals(app: AppHandle) {
    use std::io::Read;
    use std::os::fd::FromRawFd;
    static PIPE: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(-1);
    extern "C" fn note(_: libc::c_int) {
        let fd = PIPE.load(SeqCst);
        if fd >= 0 {
            unsafe { libc::write(fd, b"x".as_ptr().cast(), 1) };
        }
    }
    let mut fds = [0; 2];
    if unsafe { libc::pipe(fds.as_mut_ptr()) } != 0 {
        return;
    }
    PIPE.store(fds[1], SeqCst);
    for sig in [libc::SIGTERM, libc::SIGHUP, libc::SIGINT] {
        unsafe { libc::signal(sig, note as extern "C" fn(libc::c_int) as libc::sighandler_t) };
    }
    std::thread::spawn(move || {
        let mut f = unsafe { std::fs::File::from_raw_fd(fds[0]) };
        if f.read(&mut [0u8; 1]).is_ok() {
            quit(&app);
        }
    });
}

/// the place saved, then the window off the screen
fn hide_now(app: &AppHandle) {
    app.state::<State>().quitting.store(true, SeqCst);
    save_place(app);
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.hide();
    }
}

/// Asks the server to quit and waits until it is gone: it ends its terminals and saves what they hold, which takes as long as
/// it takes (it ends itself after 6 s at most). Only after 8 s is the server this window started killed.
fn stop_server(app: &AppHandle) {
    let st = app.state::<State>();
    let _ = call(&st.url, "/quit", true);
    let end = Instant::now() + SERVER_STOP_LIMIT;
    let mut child = st.server.lock().ok().and_then(|mut s| s.take());
    while Instant::now() < end {
        let gone = match child.as_mut() {
            Some(c) => c.try_wait().ok().flatten().is_some(),
            None => !answers(&st.url),
        };
        if gone {
            return;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    if let Some(mut c) = child {
        let _ = c.kill();
        let _ = c.wait();
    }
}

/// Saves the window's place on the main thread, ahead of what this thread asks of it next (hide, exit). From any other thread
/// the window-state plugin holds its lock while it waits for the main thread, and the main thread waits for that lock as soon as a
/// move or resize comes in: Quit hung that way on sway.
fn save_place(app: &AppHandle) {
    let h = app.clone();
    let _ = app.run_on_main_thread(move || {
        let _ = h.save_window_state(FLAGS);
    });
}

/// Starts the server when none answers, then ends the window when the server goes away (tray Quit, Ctrl-C).
fn watch(app: &AppHandle, up: bool) {
    let st = app.state::<State>();
    let w = app.get_webview_window("main");
    if !up {
        let say = |text: String| {
            if let Some(w) = &w {
                let _ = w.eval(format!("document.getElementById('msg').textContent = {}", serde_json::Value::String(text)));
            }
        };
        let (host, port) = host_port(&st.url);
        let prog = server_program();
        let mut server = Command::new(&prog);
        server.arg("--tray").env("HI_AI_ADDR", format!("{host}:{port}")).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
        // CREATE_NO_WINDOW: the server is a console program; without it a console opens beside the window, and closing it ends hi.ai
        #[cfg(windows)]
        std::os::windows::process::CommandExt::creation_flags(&mut server, 0x0800_0000);
        let child = server.spawn();
        match child {
            Ok(c) => *st.server.lock().unwrap() = Some(c),
            Err(_) => return say(format!("hi.ai could not start its server. Run  {} --tray  in a terminal to see why.", prog.display())),
        }
        let end = Instant::now() + Duration::from_secs(15);
        while !answers(&st.url) {
            if Instant::now() > end {
                return say(format!("The hi.ai server did not answer within 15 seconds. Run  {} --tray  in a terminal to see why.", prog.display()));
            }
            std::thread::sleep(Duration::from_millis(200));
        }
        if let Some(w) = &w {
            let _ = w.navigate(st.url.clone());
        }
    }
    let mut misses = 0;
    loop {
        std::thread::sleep(Duration::from_millis(100));
        misses = match probe(&st.url) {
            Probe::Up => 0,
            Probe::Stopping => 2,
            Probe::Gone => misses + 1,
        };
        if misses >= 2 && !st.updating.load(SeqCst) {
            // the server goes (tray Quit, Ctrl-C, a stop signal): the window goes with it, at once
            hide_now(app);
            app.exit(0);
        }
    }
}

enum Probe {
    Up,
    /// the server answers but has begun to stop
    Stopping,
    Gone,
}

/// one plain request to /stopping; a server of an older version answers 404 there, which counts as up
fn probe(url: &Url) -> Probe {
    let (host, port) = host_port(url);
    let Some(addr) = (host.as_str(), port).to_socket_addrs().ok().and_then(|mut a| a.next()) else { return Probe::Gone };
    let Ok(mut s) = TcpStream::connect_timeout(&addr, Duration::from_millis(500)) else { return Probe::Gone };
    let _ = s.set_read_timeout(Some(Duration::from_secs(1)));
    let mut out = String::new();
    if s.write_all(format!("GET /stopping HTTP/1.0\r\nHost: {host}:{port}\r\n\r\n").as_bytes()).is_err() || s.read_to_string(&mut out).is_err() && out.is_empty() {
        return Probe::Gone;
    }
    let ok = out.split_whitespace().nth(1) == Some("200");
    if ok && out.split_once("\r\n\r\n").is_some_and(|(_, body)| body.trim() == "1") {
        Probe::Stopping
    } else {
        Probe::Up
    }
}

/// One small HTTP request to the server. A change needs the cookie a hi.ai page gets with its HTML and the page's own Origin,
/// so the page is fetched first. HTTP/1.0 keeps the answer whole (no chunks).
fn call(url: &Url, path: &str, post: bool) -> Option<String> {
    let (host, port) = host_port(url);
    let origin = url.origin().ascii_serialization();
    let send = |req: String| -> Option<String> {
        let mut s = TcpStream::connect_timeout(&(host.as_str(), port).to_socket_addrs().ok()?.next()?, Duration::from_secs(3)).ok()?;
        s.set_read_timeout(Some(Duration::from_secs(3))).ok()?;
        s.write_all(req.as_bytes()).ok()?;
        let mut out = String::new();
        s.read_to_string(&mut out).ok()?;
        Some(out)
    };
    let page = send(format!("GET / HTTP/1.0\r\nHost: {host}:{port}\r\n\r\n"))?;
    let cookie = page.lines().find_map(|l| l.strip_prefix("set-cookie: ").or_else(|| l.strip_prefix("Set-Cookie: "))).and_then(|c| c.split(';').next()).unwrap_or("");
    let (method, body) = if post { ("POST", "{}") } else { ("GET", "") };
    let req = format!("{method} {path} HTTP/1.0\r\nHost: {host}:{port}\r\nOrigin: {origin}\r\nCookie: {cookie}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}", body.len());
    send(req)?.split_once("\r\n\r\n").map(|(_, b)| b.to_string())
}

/// how many tasks on the board are running
fn running(url: &Url) -> usize {
    let cards = call(url, "/board.json", false).and_then(|b| serde_json::from_str::<serde_json::Value>(&b).ok());
    cards.and_then(|v| v["cards"].as_array().map(|a| a.iter().filter(|c| c["column"] == "running").count())).unwrap_or(0)
}

/// GTK's own parts in the design: the open list of a dropdown (WebKitGTK draws it as a tree view in a popup window, not a
/// menu), the right-click menu, the close question, tooltips and, where GTK draws it (Wayland), the title bar. Solid ground
/// with ink, a highlighted row ink with ground letters, as on the pages.
#[cfg(target_os = "linux")]
fn gtk_css(ground: &str, ink: &str) -> String {
    let (g, i) = (ground, ink);
    format!(
        "window, dialog, messagedialog, .background, popover, menu, .menu, .context-menu, tooltip, tooltip.background, scrolledwindow, viewport {{ background-color: {g}; background-image: none; color: {i}; }}\n\
         window.popup, menu, tooltip {{ border: 1px solid {i}; }}\n\
         headerbar, .titlebar, headerbar:backdrop, .titlebar:backdrop {{ background-color: {g}; background-image: none; color: {i}; border-color: {i}; box-shadow: none; }}\n\
         treeview.view, treeview.view:backdrop {{ background-color: {g}; color: {i}; }}\n\
         treeview.view:selected, treeview.view:selected:focus, treeview.view:selected:backdrop, treeview.view:hover, menuitem:hover, *:selected, selection {{ background-color: {i}; color: {g}; }}\n\
         button {{ background-color: {g}; background-image: none; color: {i}; border: 1px solid {i}; box-shadow: none; text-shadow: none; -gtk-icon-shadow: none; }}\n\
         button:hover, button:active, button:checked, button:focus {{ background-color: {i}; color: {g}; }}\n\
         headerbar button.titlebutton, .titlebar button.titlebutton {{ border: none; }}\n\
         entry {{ background-color: {g}; color: {i}; border-color: {i}; }}\n\
         scrollbar, scrollbar trough {{ background-color: {g}; border-color: {g}; }}\n\
         scrollbar slider {{ background-color: {i}; border-color: {g}; }}\n\
         separator {{ background-color: {i}; }}\n"
    )
}

#[cfg(target_os = "linux")]
thread_local! {
    /// one provider for the whole screen, so the popup windows of a dropdown get it too; loaded again on a change
    static GTK_CSS: std::cell::OnceCell<gtk::CssProvider> = const { std::cell::OnceCell::new() };
}

// The window icon of each design as a pixbuf, drawn from its SVG once and kept (main thread only: a pixbuf is not Send).
// `warm_icons` fills all six at start, so a design switch only clones a handle: no parsing, no disk, well under 5 ms.
#[cfg(target_os = "linux")]
thread_local! {
    static PIXBUFS: std::cell::RefCell<std::collections::HashMap<(&'static str, bool), gtk::gdk_pixbuf::Pixbuf>> = Default::default();
}

#[cfg(target_os = "linux")]
fn icon_pixbuf(id: &str, hi: bool) -> Option<gtk::gdk_pixbuf::Pixbuf> {
    use gtk::gdk_pixbuf::{Pixbuf, PixbufLoader};
    use gtk::prelude::PixbufLoaderExt;
    let (key, ai_svg, hi_svg) = ICONS.iter().find(|(k, _, _)| *k == id)?;
    let svg = if hi { hi_svg } else { ai_svg };
    PIXBUFS.with(|c| {
        if let Some(p) = c.borrow().get(&(*key, hi)) {
            return Some(p.clone());
        }
        let loader = PixbufLoader::new();
        loader.set_size(128, 128);
        loader.write(svg.as_bytes()).and_then(|_| loader.close()).ok()?;
        let px: Pixbuf = loader.pixbuf()?;
        c.borrow_mut().insert((*key, hi), px.clone());
        Some(px)
    })
}

#[cfg(target_os = "linux")]
fn warm_icons() {
    ICONS.iter().for_each(|(k, _, _)| [false, true].iter().for_each(|hi| drop(icon_pixbuf(k, *hi))));
}

/// `hi` while the window is hidden or minimised, `ai` while it is open and shown, in design `id`; from the cache, else the build's icon stays.
/// shortcut: Linux only; Windows and macOS need PNGs of the hi icons, upgrade with S120's other places
#[cfg(target_os = "linux")]
fn window_is_hi(w: &WebviewWindow) -> bool {
    !w.is_visible().unwrap_or(false) || w.is_minimized().unwrap_or(false)
}

#[cfg(target_os = "linux")]
fn set_icon_for(w: &WebviewWindow, id: &str) {
    use gtk::prelude::GtkWindowExt;
    let hi = window_is_hi(w);
    if let (Ok(gtk_window), Some(px)) = (w.gtk_window(), icon_pixbuf(id, hi)) {
        gtk_window.set_icon(Some(&px));
    }
}

/// the window's icon follows its state: call after every show, hide, minimise and restore, from any thread (it runs on the
/// main thread, queued after the show or hide that came before it)
fn sync_icon(w: &WebviewWindow) {
    #[cfg(target_os = "linux")]
    {
        let w2 = w.clone();
        let _ = w.run_on_main_thread(move || {
            if let Ok(id) = w2.state::<State>().design.lock().map(|d| d.clone()) {
                set_icon_for(&w2, &id);
            }
            // the server's tray and installed icon follow the same state (its guarded route, off the main thread)
            let (url, path) = (w2.state::<State>().url.clone(), if window_is_hi(&w2) { "/window/hi" } else { "/window/ai" });
            std::thread::spawn(move || call(&url, path, true));
        });
    }
    #[cfg(not(target_os = "linux"))]
    let _ = w;
}

/// The GTK parts, the KDE title bar and the window icon in design `id`.
///
/// KDE on X11 draws the title bar and its buttons from the colour scheme file named in the window property
/// _KDE_NET_WM_COLOR_SCHEME and reads it again when the property changes; each design has its own file
/// (hi.ai/hi-ai-<id>.colors in the data folder, written here when missing or old), so the name changes with the design.
/// The desktop's own scheme stays as it is. Wayland has no such property; there GTK draws the title bar from the CSS above.
#[cfg(target_os = "linux")]
fn gtk_colours(w: &WebviewWindow, id: &str, [ground, ink, _]: &[String; 3]) {
    use gtk::prelude::{Cast, CssProviderExt};
    GTK_CSS.with(|cell| {
        let p = cell.get_or_init(|| {
            let p = gtk::CssProvider::new();
            if let Some(screen) = gtk::gdk::Screen::default() {
                gtk::StyleContext::add_provider_for_screen(&screen, &p, gtk::STYLE_PROVIDER_PRIORITY_APPLICATION);
            }
            p
        });
        let _ = p.load_from_data(gtk_css(ground, ink).as_bytes());
    });
    if let Ok(gtk_window) = w.gtk_window() {
        kde_scheme(gtk_window.upcast_ref(), id);
    }
}

/// names design `id`'s colour scheme file on a GTK window, so KWin on X11 draws its title bar in that design
#[cfg(target_os = "linux")]
fn kde_scheme(gtk_window: &gtk::Window, id: &str) {
    use gtk::prelude::{Cast, WidgetExt};
    let data = std::env::var_os("XDG_DATA_HOME").filter(|d| !d.is_empty()).map(PathBuf::from).or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share")));
    let Some((dir, text)) = data.map(|d| d.join("hi.ai")).zip(SCHEMES.iter().find(|(k, _)| *k == id).map(|(_, t)| t)) else { return };
    let file = dir.join(format!("hi-ai-{id}.colors"));
    if std::fs::read_to_string(&file).ok().as_deref() != Some(text) && std::fs::create_dir_all(&dir).and_then(|_| std::fs::write(&file, text)).is_err() {
        return;
    }
    // the property must exist before the window is shown, so the native window is made now
    gtk_window.realize();
    if let Some(x) = gtk_window.window().and_then(|g| g.downcast::<gdkx11::X11Window>().ok()) {
        // type STRING, as Qt's KDE plugin writes it for the old window: KWin ignored the same path as UTF8_STRING (lead check, 14 Nov)
        // shortcut: the path goes as its UTF-8 bytes, untried with letters outside ASCII in it, where the title bar may keep KDE's colours
        use gtk::gdk::{property_change, Atom, ChangeData, PropMode};
        let path = file.to_string_lossy();
        property_change(x.upcast_ref(), &Atom::intern("_KDE_NET_WM_COLOR_SCHEME"), &Atom::intern("STRING"), 8, PropMode::Replace, ChangeData::UChars(path.as_bytes()));
    }
}

#[cfg(not(target_os = "linux"))]
fn gtk_colours(_: &WebviewWindow, _: &str, _: &[String; 3]) {
    let _ = SCHEMES;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ResizeEdge {
    North,
    South,
    East,
    West,
    NorthEast,
    NorthWest,
    SouthEast,
    SouthWest,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum WinCmd {
    Drag,
    Min,
    Max,
    Close,
    Resize(ResizeEdge),
}

/// Parses `/app-win?cmd=...` queries from the unified frameless web header.
fn parse_win_cmd(query: &str) -> Option<WinCmd> {
    let val = query.split('&').find_map(|p| p.strip_prefix("cmd="))?;
    let edge = match val {
        "drag" => return Some(WinCmd::Drag),
        "min" => return Some(WinCmd::Min),
        "max" => return Some(WinCmd::Max),
        "close" => return Some(WinCmd::Close),
        "resize-n" => ResizeEdge::North,
        "resize-s" => ResizeEdge::South,
        "resize-e" => ResizeEdge::East,
        "resize-w" => ResizeEdge::West,
        "resize-ne" => ResizeEdge::NorthEast,
        "resize-nw" => ResizeEdge::NorthWest,
        "resize-se" => ResizeEdge::SouthEast,
        "resize-sw" => ResizeEdge::SouthWest,
        _ => return None,
    };
    Some(WinCmd::Resize(edge))
}

#[cfg(target_os = "linux")]
fn gtk_edge(edge: ResizeEdge) -> gtk::gdk::WindowEdge {
    use gtk::gdk::WindowEdge;
    match edge {
        ResizeEdge::North => WindowEdge::North,
        ResizeEdge::South => WindowEdge::South,
        ResizeEdge::East => WindowEdge::East,
        ResizeEdge::West => WindowEdge::West,
        ResizeEdge::NorthEast => WindowEdge::NorthEast,
        ResizeEdge::NorthWest => WindowEdge::NorthWest,
        ResizeEdge::SouthEast => WindowEdge::SouthEast,
        ResizeEdge::SouthWest => WindowEdge::SouthWest,
    }
}

fn handle_win_cmd(app: &AppHandle, cmd: WinCmd) {
    if matches!(cmd, WinCmd::Close) {
        ask_quit(app);
        return;
    }
    let Some(w) = app.get_webview_window("main") else { return };
    match cmd {
        WinCmd::Drag => {
            let _ = w.start_dragging();
        }
        WinCmd::Min => {
            let _ = w.minimize();
        }
        WinCmd::Max => {
            if w.is_maximized().unwrap_or(false) {
                let _ = w.unmaximize();
            } else {
                let _ = w.maximize();
            }
        }
        WinCmd::Resize(edge) => {
            #[cfg(target_os = "linux")]
            {
                use gtk::prelude::{DeviceExt, GtkWindowExt, SeatExt, WidgetExt};
                if let Ok(gw) = w.gtk_window() {
                    if let Some(ptr) = gw.display().default_seat().and_then(|s| s.pointer()) {
                        let (_, x, y) = ptr.position();
                        gw.begin_resize_drag(gtk_edge(edge), 1, x, y, 0);
                    }
                }
            }
            #[cfg(not(target_os = "linux"))]
            let _ = edge;
        }
        WinCmd::Close => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_server_that_answers_is_seen_and_a_closed_port_is_not() {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let up = Url::parse(&format!("http://127.0.0.1:{}/", l.local_addr().unwrap().port())).unwrap();
        assert!(answers(&up));
        drop(l);
        assert!(!answers(&up));
    }

    #[test]
    fn the_probe_tells_a_server_that_is_stopping_from_one_that_is_up_or_gone() {
        let serve = |reply: &'static str| {
            let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            let url = Url::parse(&format!("http://127.0.0.1:{}/", l.local_addr().unwrap().port())).unwrap();
            std::thread::spawn(move || {
                let (mut s, _) = l.accept().unwrap();
                let mut buf = [0u8; 512];
                let _ = s.read(&mut buf);
                s.write_all(reply.as_bytes()).unwrap();
            });
            url
        };
        assert!(matches!(probe(&serve("HTTP/1.1 200 OK\r\ncontent-length: 1\r\n\r\n1")), Probe::Stopping));
        assert!(matches!(probe(&serve("HTTP/1.1 200 OK\r\ncontent-length: 1\r\n\r\n0")), Probe::Up));
        assert!(matches!(probe(&serve("HTTP/1.0 404 Not Found\r\n\r\n")), Probe::Up));
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = Url::parse(&format!("http://127.0.0.1:{}/", l.local_addr().unwrap().port())).unwrap();
        drop(l);
        assert!(matches!(probe(&url), Probe::Gone));
    }

    #[test]
    fn an_outside_install_is_noticed_only_when_the_files_changed_to_another_version() {
        let a = Stamp(Some((10, std::time::UNIX_EPOCH, 1)));
        let b = Stamp(Some((10, std::time::UNIX_EPOCH + Duration::from_secs(5), 2)));
        assert!(!replaced(&a, &a, "0.1.2", Some("0.1.3")), "nothing changed");
        assert!(replaced(&a, &b, "0.1.2", Some("0.1.3")), "a newer version on disk");
        assert!(replaced(&a, &b, "0.1.3", Some("0.1.2")), "an older one counts too: the files are not what runs");
        assert!(!replaced(&a, &b, "0.1.2", Some("0.1.2")), "the same version again is not an update");
        assert!(replaced(&a, &b, "0.1.2", None), "a changed file whose version cannot be read (an AppImage)");
        assert!(!replaced(&a, &Stamp(None), "0.1.2", Some("0.1.3")), "a file that is gone for a moment is not an install");
    }

    #[test]
    fn a_stamp_changes_when_the_file_is_replaced() {
        let d = std::env::temp_dir().join(format!("hiai-window-stamp-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let f = d.join("hi-ai");
        std::fs::write(&f, "old").unwrap();
        let before = stamp(&f);
        assert_eq!(before, stamp(&f));
        std::fs::write(d.join("new"), "newer file").unwrap();
        std::fs::rename(d.join("new"), &f).unwrap();
        assert_ne!(before, stamp(&f));
        assert_eq!(stamp(&d.join("none")), Stamp(None));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn the_sheet_gets_every_field_every_time() {
        let p = progress("offer", None, Some("0.1.3"), Some("notes"), None);
        for key in ["phase", "percent", "version", "notes", "error"] {
            assert!(p.get(key).is_some(), "{key}");
        }
        assert_eq!(p["percent"], serde_json::Value::Null);
        assert!(restart_js(None).contains("hiaiUpdate(null, true)") && restart_js(Some("0.1.3")).contains("\"0.1.3\""));
    }

    #[test]
    fn the_question_counts_only_running_cards() {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = Url::parse(&format!("http://127.0.0.1:{}/", l.local_addr().unwrap().port())).unwrap();
        std::thread::spawn(move || {
            for stream in l.incoming().take(2) {
                let mut s = stream.unwrap();
                let mut buf = [0u8; 2048];
                let n = s.read(&mut buf).unwrap();
                let first = String::from_utf8_lossy(&buf[..n]).to_string();
                let reply = if first.starts_with("GET / ") {
                    "HTTP/1.0 200 OK\r\nSet-Cookie: k=v; Path=/\r\n\r\n<html>".to_string()
                } else {
                    assert!(first.contains("Cookie: k=v") && first.contains("Origin: http://127.0.0.1:"));
                    "HTTP/1.0 200 OK\r\n\r\n{\"cards\":[{\"column\":\"running\"},{\"column\":\"done\"},{\"column\":\"running\"}]}".to_string()
                };
                s.write_all(reply.as_bytes()).unwrap();
            }
        });
        assert_eq!(running(&url), 2);
    }

    #[test]
    fn the_pick_is_read_like_the_server_reads_it() {
        let d = std::env::temp_dir().join(format!("hiai-window-pick-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let f = d.join("look.json");
        let def = picked(&d.join("none.json"));
        assert!(colours(&def).is_some(), "the default is a design");
        for (text, want) in [(r#"{"design":"rust"}"#, "rust"), (r#"{"mode":"dark"}"#, "html"), (r#"{"mode":"light"}"#, "python"), (r#"{"design":"nope"}"#, def.as_str()), ("not json", def.as_str())] {
            std::fs::write(&f, text).unwrap();
            assert_eq!(picked(&f), want, "{text}");
        }
        let _ = std::fs::remove_dir_all(&d);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_cached_icon_switch_takes_under_5_ms() {
        warm_icons();
        for (id, _, _) in ICONS {
            assert!(icon_pixbuf(id, false).is_some() && icon_pixbuf(id, true).is_some(), "{id} has its ai and hi icon pixbufs");
        }
        let t = Instant::now();
        for _ in 0..10 {
            ICONS.iter().for_each(|(id, _, _)| drop(icon_pixbuf(id, true)));
        }
        assert!(t.elapsed() / 10 < Duration::from_millis(5), "six switches took {:?} per round", t.elapsed() / 10);
    }

    #[test]
    fn every_design_has_its_three_colours_a_scheme_and_page_words() {
        let d: serde_json::Value = serde_json::from_str(DESIGNS).unwrap();
        let ids: Vec<&str> = d["languages"].as_array().unwrap().iter().map(|l| l["id"].as_str().unwrap()).collect();
        assert_eq!(ids.len(), SCHEMES.len());
        for id in ids {
            let c = colours(id).unwrap();
            assert!(c.iter().all(|h| h.len() == 7 && h.starts_with('#')), "{id}: {c:?}");
            assert!(SCHEMES.iter().any(|(k, t)| *k == id && t.contains("X-hi-ai=1")), "{id} has no scheme");
            let js = page_js(id, &c);
            assert!(js.contains(&c[0]) && js.contains(&c[1]) && js.contains(&format!("\"id\":\"{id}\"")) && js.contains("\"still\":") && !js.contains(&c[2]), "{js}");
        }
        assert!(colours("nope").is_none());
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn the_gtk_style_paints_the_open_list_in_two_of_the_three_colours_only() {
        let [g, i, signal] = colours("rust").unwrap();
        let css = gtk_css(&g, &i);
        for must in ["treeview.view, treeview.view:backdrop {", "treeview.view:selected", "headerbar", "window.popup", "messagedialog"] {
            assert!(css.contains(must), "lost {must}");
        }
        let row = format!("treeview.view:selected, treeview.view:selected:focus, treeview.view:selected:backdrop, treeview.view:hover, menuitem:hover, *:selected, selection {{ background-color: {i}; color: {g}; }}");
        assert!(css.contains(&row), "the highlighted row is ink with ground letters");
        let mut hexes: Vec<&str> = css.match_indices('#').map(|(n, _)| &css[n..n + 7]).collect();
        hexes.sort_unstable();
        hexes.dedup();
        let mut two = vec![g.as_str(), i.as_str()];
        two.sort_unstable();
        assert_eq!(hexes, two);
        assert!(!css.contains(&signal) && !css.contains("rgb") && !css.contains("alpha") && !css.contains("opacity"));
    }

    #[test]
    fn pages_of_the_own_server_stay_and_other_sites_leave() {
        let home = Url::parse("http://127.0.0.1:8650/").unwrap();
        let stays = |u: &str| stays(&Url::parse(u).unwrap(), &home);
        assert!(stays("http://127.0.0.1:8650/idea") && stays("tauri://localhost/") && stays("about:blank"));
        assert!(!stays("https://example.org/") && !stays("http://127.0.0.1:9999/") && !stays("http://localhost:8650/"));
    }

    #[test]
    fn frameless_window_commands_parse_all_directions() {
        assert_eq!(parse_win_cmd("cmd=drag"), Some(WinCmd::Drag));
        assert_eq!(parse_win_cmd("foo=1&cmd=min"), Some(WinCmd::Min));
        assert_eq!(parse_win_cmd("cmd=max"), Some(WinCmd::Max));
        assert_eq!(parse_win_cmd("cmd=close"), Some(WinCmd::Close));
        assert_eq!(parse_win_cmd("cmd=resize-nw&x=120&y=40"), Some(WinCmd::Resize(ResizeEdge::NorthWest)));
        assert_eq!(parse_win_cmd("cmd=resize-se"), Some(WinCmd::Resize(ResizeEdge::SouthEast)));
        assert_eq!(parse_win_cmd("cmd=bogus"), None);
        assert_eq!(parse_win_cmd(""), None);
    }
}
