//! The hi.ai app window: a Tauri window around the pages the hi-ai server serves on 127.0.0.1. The pages need nothing from
//! Tauri (no commands, no capabilities); the window only frames them, keeps one copy, asks before it quits and can start the
//! server itself and offers each new release (`updates`). This is what desktop/window.py does, for Linux, Windows and macOS. It
//! wears the design the person picked (web/designs.json, the pick in look.json) and follows a new pick within half a second: the
//! window ground, the start page, on Linux the GTK parts (the open list of a dropdown, the close question, a GTK title bar)
//! and on KDE with X11 the title bar.
//!
//!     hi-ai-window [URL]
//!     hi-ai-window --update [ADDRESS]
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
use tauri_plugin_dialog::{DialogExt, MessageDialogButtons};
use tauri_plugin_opener::OpenerExt;
use tauri_plugin_updater::UpdaterExt;
use tauri_plugin_window_state::{AppHandleExt, StateFlags, WindowExt};

/// the Cockpit, the page `hi-ai open` and the tray open too
const DEFAULT_URL: &str = "http://127.0.0.1:8650/idea";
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
const ICONS: &[(&str, &str)] = &[
    ("css", include_str!("../../../web/icon-ai-css.svg")),
    ("html", include_str!("../../../web/icon-ai-html.svg")),
    ("javascript", include_str!("../../../web/icon-ai-javascript.svg")),
    ("python", include_str!("../../../web/icon-ai-python.svg")),
    ("rust", include_str!("../../../web/icon-ai-rust.svg")),
    ("shell", include_str!("../../../web/icon-ai-shell.svg")),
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
    /// the update question is open, so a second one waits for it
    asking: AtomicBool,
}

fn main() {
    let context = tauri::generate_context!();
    if std::env::args().nth(1).as_deref() == Some("--update") {
        return update_alone(context, std::env::args().nth(2));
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
    let state = State { url, design, server: Mutex::new(None), shown_at: Mutex::new(Instant::now()), quitting: AtomicBool::new(false), updating: AtomicBool::new(false), ready: Mutex::new(None), asking: AtomicBool::new(false) };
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
    format!("window.hiaiStart = {c}; if (window.hiaiPaint) hiaiPaint(hiaiStart); else if (window.hiaiDesign && document.documentElement.dataset.design !== hiaiStart.id) hiaiDesign(hiaiStart.id);")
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
    let up = answers(&st.url);
    // without a server the window opens on its own page and takes the real one when the server answers
    let first = if up { WebviewUrl::External(st.url.clone()) } else { WebviewUrl::App("index.html".into()) };
    let home = st.url.clone();
    let id = st.design.lock().map(|d| d.clone()).unwrap_or_default();
    let cols = colours(&id).unwrap_or_default();
    let nav_app = app.clone();
    let mut b = WebviewWindowBuilder::new(app, "main", first)
        .title("hi.ai")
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
                std::thread::spawn(move || ask_update(&app));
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
                let _ = w.show();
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
    });
    let h = app.clone();
    w.on_window_event(move |e| window_event(&h, e));
    let h = app.clone();
    std::thread::spawn(move || watch(&h, up));
    let h = app.clone();
    std::thread::spawn(move || follow(&h));
    if app.config().plugins.0.contains_key("updater") {
        let h = app.clone();
        std::thread::spawn(move || updates(&h));
    }
    Ok(())
}

/// Looks for a newer release a little after the start and then every hour (latest.json on the GitHub releases page; the
/// address and the public key come in with packages.yml on a version tag). A new one is offered in a question and in the
/// page's status line, and installs only after a yes. Each version is asked about once per start, also when its install
/// failed; the status line keeps offering it. The updater installs only what the release key signed.
fn updates(app: &AppHandle) {
    let mut wait = Duration::from_secs(20);
    let mut declined = String::new();
    loop {
        std::thread::sleep(wait);
        wait = CHECK_EVERY;
        match newest(app, None) {
            Ok(Some(update)) => {
                offer_in_page(app, &update.version);
                if update.version != declined {
                    offer(app, &update);
                    declined = update.version;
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

fn offer_in_page(app: &AppHandle, version: &str) {
    if let Ok(mut ready) = app.state::<State>().ready.lock() {
        *ready = Some(version.into());
    }
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.eval(update_js(version));
    }
}

/// The page's "update to" link: the newest release once more (a newer one may have come out since), then the same question.
fn ask_update(app: &AppHandle) {
    let text = match newest(app, None) {
        Ok(Some(update)) => {
            offer_in_page(app, &update.version);
            offer(app, &update);
            return;
        }
        Ok(None) => format!("hi.ai {} is the newest release.", app.package_info().version),
        Err(e) => format!("hi.ai could not look for a newer release: {e}"),
    };
    let _ = app.dialog().message(text).title("hi.ai").blocking_show();
}

/// The question, then on a yes: download (the updater checks the signature), install, open again;
/// while another question is open this one is not asked.
fn offer(app: &AppHandle, update: &tauri_plugin_updater::Update) {
    let st = app.state::<State>();
    if st.asking.swap(true, SeqCst) {
        return;
    }
    let notes = update.body.as_deref().map(str::trim).filter(|n| !n.is_empty()).map(|n| format!("\n\n{n}")).unwrap_or_default();
    let text = format!(
        "hi.ai {} is ready. You have {}.{notes}\n\nUpdate now downloads it, closes hi.ai, installs it and opens it again. Tasks that run on the board stop; their work so far stays in their worktrees.",
        update.version, update.current_version
    );
    let yes = app.dialog().message(text).title("Update hi.ai?").buttons(MessageDialogButtons::OkCancelCustom("Update now".into(), "Later".into())).blocking_show();
    if yes {
        install(app, update);
    }
    st.asking.store(false, SeqCst);
}

/// `hi-ai-window --update [ADDRESS]`: installs the newest release with no window and no question, while hi.ai is closed, and
/// ends with 0 (installed, or this is the newest) or 1. ADDRESS replaces the update list's address: the release check points
/// it at the release it tests. Windows finishes the install a moment after this program ends.
fn update_alone(context: tauri::Context<tauri::Wry>, address: Option<String>) {
    let app = tauri::Builder::default().build(context).expect("hi.ai could not start");
    if !app.config().plugins.0.contains_key("updater") {
        eprintln!("hi-ai-window: only a release build updates itself");
        std::process::exit(1);
    }
    let found = app.handle().plugin(tauri_plugin_updater::Builder::new().build()).map_err(|e| e.to_string()).and_then(|()| newest(app.handle(), address.as_deref()));
    let done = found.and_then(|found| {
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

fn install(app: &AppHandle, update: &tauri_plugin_updater::Update) {
    let st = app.state::<State>();
    st.updating.store(true, SeqCst);
    let w = app.get_webview_window("main");
    let title = |t: &str| {
        if let Some(w) = &w {
            let _ = w.set_title(t);
        }
    };
    let mut got = 0u64;
    let bytes = tauri::async_runtime::block_on(update.download(
        |n, total| {
            got += n as u64;
            if let Some(total) = total.filter(|t| *t > 0) {
                title(&format!("hi.ai: downloading the update, {} %", got * 100 / total));
            }
        },
        || title("hi.ai: installing the update"),
    ));
    let done = bytes.and_then(|b| {
        // Windows: the installer replaces hi-ai.exe, which it cannot while the server runs, and then ends this program itself
        if cfg!(windows) {
            leave(app);
        }
        update.install(b)
    });
    match done {
        Ok(()) => {
            leave(app);
            app.restart();
        }
        Err(e) => {
            title("hi.ai");
            let _ = app.dialog().message(format!("The update did not install: {e}\n\nhi.ai stays as it was.")).title("hi.ai").blocking_show();
            if st.quitting.load(SeqCst) {
                // the server already stopped for the installer: opening again starts it
                app.restart();
            }
            st.updating.store(false, SeqCst);
        }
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
        let id = picked(&file);
        match app.state::<State>().design.lock() {
            Ok(mut cur) if *cur != id => cur.clone_from(&id),
            _ => continue,
        }
        let h = app.clone();
        let _ = app.run_on_main_thread(move || {
            if let Some(w) = h.get_webview_window("main") {
                wear(&w, &id);
                if let Some(cols) = colours(&id) {
                    let _ = w.eval(page_js(&id, &cols));
                }
            }
        });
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
                std::thread::sleep(Duration::from_millis(200));
                if let Some(w) = app.get_webview_window("main").filter(|w| w.is_minimized().unwrap_or(false)) {
                    save_place(&app);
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
        let h = app.clone();
        app.dialog().message(text).title("Quit hi.ai?").buttons(MessageDialogButtons::OkCancelCustom("Quit".into(), "Cancel".into())).show(move |yes| {
            if yes {
                std::thread::spawn(move || quit(&h));
            }
        });
    });
}

fn quit(app: &AppHandle) {
    leave(app);
    app.exit(0);
}

/// asks the server to quit; the one this window started is ended for sure
fn stop_server(app: &AppHandle) {
    let st = app.state::<State>();
    let _ = call(&st.url, "/quit", true);
    if let Some(mut child) = st.server.lock().ok().and_then(|mut s| s.take()) {
        let end = Instant::now() + Duration::from_secs(3);
        while child.try_wait().ok().flatten().is_none() && Instant::now() < end {
            std::thread::sleep(Duration::from_millis(100));
        }
        let _ = child.kill();
        let _ = child.wait();
    }
    // one started elsewhere (tray, `hi-ai open`) ends within 6 s: a window reopened after an update would find it still
    // answering and close when it goes, and the Windows installer needs hi-ai.exe free
    let end = Instant::now() + Duration::from_secs(8);
    while answers(&st.url) && Instant::now() < end {
        std::thread::sleep(Duration::from_millis(200));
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
        std::thread::sleep(Duration::from_secs(3));
        misses = if answers(&st.url) { 0 } else { misses + 1 };
        if misses >= 2 && !st.updating.load(SeqCst) {
            st.quitting.store(true, SeqCst);
            app.exit(0);
        }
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
    static PIXBUFS: std::cell::RefCell<std::collections::HashMap<&'static str, gtk::gdk_pixbuf::Pixbuf>> = Default::default();
}

#[cfg(target_os = "linux")]
fn icon_pixbuf(id: &str) -> Option<gtk::gdk_pixbuf::Pixbuf> {
    use gtk::gdk_pixbuf::{Pixbuf, PixbufLoader};
    use gtk::prelude::PixbufLoaderExt;
    let (key, svg) = ICONS.iter().find(|(k, _)| *k == id)?;
    PIXBUFS.with(|c| {
        if let Some(p) = c.borrow().get(key) {
            return Some(p.clone());
        }
        let loader = PixbufLoader::new();
        loader.set_size(128, 128);
        loader.write(svg.as_bytes()).and_then(|_| loader.close()).ok()?;
        let px: Pixbuf = loader.pixbuf()?;
        c.borrow_mut().insert(key, px.clone());
        Some(px)
    })
}

#[cfg(target_os = "linux")]
fn warm_icons() {
    ICONS.iter().for_each(|(k, _)| drop(icon_pixbuf(k)));
}

/// The GTK parts, the KDE title bar and the window icon in design `id`.
///
/// KDE on X11 draws the title bar and its buttons from the colour scheme file named in the window property
/// _KDE_NET_WM_COLOR_SCHEME and reads it again when the property changes; each design has its own file
/// (hi.ai/hi-ai-<id>.colors in the data folder, written here when missing or old), so the name changes with the design.
/// The desktop's own scheme stays as it is. Wayland has no such property; there GTK draws the title bar from the CSS above.
#[cfg(target_os = "linux")]
fn gtk_colours(w: &WebviewWindow, id: &str, [ground, ink, _]: &[String; 3]) {
    use gtk::prelude::{Cast, CssProviderExt, GtkWindowExt, WidgetExt};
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
    let Ok(gtk_window) = w.gtk_window() else { return };
    // the app icon in the design, from the cache (no parsing on a switch); else the icon of the build stays
    if let Some(px) = icon_pixbuf(id) {
        gtk_window.set_icon(Some(&px));
    }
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
        for (id, _) in ICONS {
            assert!(icon_pixbuf(id).is_some(), "{id} has an icon pixbuf");
        }
        let t = Instant::now();
        for _ in 0..10 {
            ICONS.iter().for_each(|(id, _)| drop(icon_pixbuf(id)));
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
}
