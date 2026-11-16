//! Pictures of a card's live preview at desktop (1440x900) and phone (390x844) widths (step S87).

use super::*;
use std::process::Stdio;

pub const SHOT_TIMEOUT: Duration = Duration::from_secs(30);
const SHOTS: [(u32, u32); 2] = [(1440, 900), (390, 844)];
static NEXT_PROFILE: AtomicU64 = AtomicU64::new(1);
static RUNNING: std::sync::OnceLock<Mutex<HashSet<(usize, String)>>> = std::sync::OnceLock::new();

fn valid_id(id: &str) -> bool {
    !id.is_empty() && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

fn pictures_dir(app: &App) -> PathBuf {
    files_dir(app).join("pictures")
}

fn picture_path(app: &App, id: &str, width: u32) -> PathBuf {
    pictures_dir(app).join(format!("{id}-{width}.png"))
}

pub(super) fn widths(app: &App, id: &str) -> Vec<u32> {
    if !valid_id(id) {
        return vec![];
    }
    SHOTS.iter().map(|(w, _)| *w).filter(|&w| picture_path(app, id, w).is_file()).collect()
}

// S87 fix: the browser profile lives in hi.ai's own pictures folder (next to the picture), not in /tmp: a full or odd /tmp made Chromium fail to write it.
fn fresh_profile_dir(out: &FsPath) -> PathBuf {
    let n = NEXT_PROFILE.fetch_add(1, Ordering::Relaxed);
    out.parent().unwrap_or_else(|| FsPath::new(".")).join(format!(".profile-{}-{n}", std::process::id()))
}

fn shot_command_in(prefix: &[String], url: &str, width: u32, height: u32, out: &FsPath, profile: &FsPath) -> Vec<String> {
    // shortcut: Chromium captures right after the page load event without waiting for async data; add a settle step if SPA previews appear blank
    let mut args = prefix.to_vec();
    args.extend([
        "--headless=new".to_string(),
        "--disable-gpu".to_string(),
        "--hide-scrollbars".to_string(),
        "--no-first-run".to_string(),
        "--no-default-browser-check".to_string(),
        format!("--user-data-dir={}", profile.display()),
        format!("--window-size={width},{height}"),
        format!("--screenshot={}", out.display()),
        url.to_string(),
    ]);
    args
}

fn shot_command(browser: &FsPath, url: &str, width: u32, height: u32, out: &FsPath) -> Vec<String> {
    shot_command_in(&[browser.display().to_string()], url, width, height, out, &fresh_profile_dir(out))
}

fn live_preview_url(board: &Board, id: &str) -> Option<String> {
    let pv = board.preview_view(id)?;
    if pv["state"] != "up" {
        return None;
    }
    let url = pv["url"].as_str()?;
    let port: u16 = url.strip_prefix("http://127.0.0.1:")?.strip_suffix('/')?.parse().ok().filter(|p| *p > 0)?;
    Some(format!("http://127.0.0.1:{port}/"))
}

fn pick_browser(picked: Result<crate::browsers::Browser, String>, usable: Vec<crate::browsers::Browser>) -> Result<Vec<String>, String> {
    match picked {
        Ok(b) if !b.argv.is_empty() => Ok(b.argv),
        _ => usable.into_iter().find(|b| !b.argv.is_empty()).map(|b| b.argv).ok_or_else(|| match picked {
            Err(e) => e,
            Ok(_) => "hi.ai found no Chromium based browser to use. The setup page shows how to install one.".into(),
        }),
    }
}

fn find_browser() -> Result<Vec<String>, String> {
    let (picked, usable) = crate::browsers::current();
    pick_browser(picked, usable)
}

struct RunGuard {
    key: (usize, String),
}

impl RunGuard {
    fn acquire(board: &Arc<Board>, id: &str) -> Option<Self> {
        let key = (Arc::as_ptr(board) as usize, id.to_string());
        // the lock ends with this statement: a guard made while it is held would deadlock in its own drop
        let fresh = RUNNING.get_or_init(|| Mutex::new(HashSet::new())).lock().unwrap().insert(key.clone());
        fresh.then(|| Self { key })
    }
}

impl Drop for RunGuard {
    fn drop(&mut self) {
        if let Some(set) = RUNNING.get() {
            set.lock().unwrap().remove(&self.key);
        }
    }
}

async fn take_one(browser_argv: &[String], url: &str, width: u32, height: u32, out: &FsPath, limit: Duration) -> Result<(), Reply> {
    let argv =
        if browser_argv.len() == 1 { shot_command(FsPath::new(&browser_argv[0]), url, width, height, out) } else { shot_command_in(browser_argv, url, width, height, out, &fresh_profile_dir(out)) };
    let profile = argv.iter().find_map(|a| a.strip_prefix("--user-data-dir=")).map(PathBuf::from);
    if let Some(ref p) = profile {
        let _ = fs::create_dir_all(p);
    }
    let res = run_shot(&argv, width, out, limit).await;
    if let Some(p) = profile {
        let _ = fs::remove_dir_all(p);
    }
    res
}

async fn run_shot(argv: &[String], width: u32, out: &FsPath, limit: Duration) -> Result<(), Reply> {
    let Some((prog, args)) = argv.split_first() else {
        return Err(fail(StatusCode::INTERNAL_SERVER_ERROR, format!("No browser command for the {width} picture.")));
    };
    let mut c = tokio::process::Command::new(prog);
    // the browser's own error goes to a file next to the picture, so a failure can name its cause
    let err_file = out.with_extension("err");
    let stderr = fs::File::create(&err_file).map_or_else(|_| Stdio::null(), Stdio::from);
    c.args(args).stdin(Stdio::null()).stdout(Stdio::null()).stderr(stderr);
    #[cfg(unix)]
    c.process_group(0);
    #[cfg(windows)]
    c.creation_flags(0x0000_0200);
    for (k, _) in std::env::vars_os() {
        if k.to_str().is_some_and(term::inherited_session) {
            c.env_remove(&k);
        }
    }
    let mut child = c.spawn().map_err(|e| fail(StatusCode::INTERNAL_SERVER_ERROR, format!("Cannot start the browser for the {width} picture: {e}")))?;
    let pid = child.id();
    #[cfg(not(unix))]
    let _ = pid;
    let timed_out;
    let status = tokio::select! {
        st = child.wait() => {
            timed_out = false;
            Some(st)
        }
        _ = tokio::time::sleep(limit) => {
            timed_out = true;
            #[cfg(unix)]
            if let Some(p) = pid {
                term::kill_child_group(p, &mut child).await;
            }
            #[cfg(not(unix))]
            {
                let _ = child.kill().await;
                let _ = child.wait().await;
            }
            None
        }
    };
    #[cfg(unix)]
    if let Some(p) = pid {
        term::kill_leftovers(p);
    }
    if timed_out {
        let _ = fs::remove_file(&err_file);
        let secs = limit.as_secs();
        let span = match secs {
            0 => format!("{} ms", limit.as_millis()),
            1 => "1 second".to_string(),
            n => format!("{n} seconds"),
        };
        return Err(fail(StatusCode::GATEWAY_TIMEOUT, format!("The {width} picture took longer than {span} and was stopped.")));
    }
    let cause = fs::read_to_string(&err_file).ok().and_then(|t| t.lines().rev().map(str::trim).find(|l| !l.is_empty()).map(|l| l.chars().take(200).collect::<String>()));
    let _ = fs::remove_file(&err_file);
    let cause = cause.map_or_else(String::new, |l| format!(": {l}"));
    match status.transpose() {
        Ok(Some(st)) if st.success() => {}
        Ok(Some(st)) => {
            let detail = st.code().map_or_else(String::new, |c| format!(" (code {c})"));
            return Err(fail(StatusCode::INTERNAL_SERVER_ERROR, format!("The {width} picture failed{detail}{cause}")));
        }
        Ok(None) => return Err(fail(StatusCode::INTERNAL_SERVER_ERROR, format!("The {width} picture failed{cause}"))),
        Err(e) => return Err(fail(StatusCode::INTERNAL_SERVER_ERROR, format!("The {width} picture failed: {e}"))),
    }
    if !fs::metadata(out).is_ok_and(|m| m.is_file() && m.len() > 0) {
        return Err(fail(StatusCode::INTERNAL_SERVER_ERROR, format!("The browser wrote no {width} picture{cause}")));
    }
    Ok(())
}

async fn take_with(app: &Arc<App>, id: &str, browser: Option<&FsPath>, limit: Duration) -> Result<Vec<PathBuf>, Reply> {
    if !valid_id(id) {
        return Err(fail(StatusCode::CONFLICT, "Start the preview first."));
    }
    let Some(url) = live_preview_url(&app.board, id) else {
        return Err(fail(StatusCode::CONFLICT, "Start the preview first."));
    };
    let _running = RunGuard::acquire(&app.board, id).ok_or_else(|| fail(StatusCode::CONFLICT, "Pictures are being taken."))?;
    let browser_argv = match browser {
        Some(p) => vec![p.display().to_string()],
        None => find_browser().map_err(|e| fail(StatusCode::CONFLICT, e))?,
    };
    let dir = pictures_dir(app);
    fs::create_dir_all(&dir).map_err(|e| fail(StatusCode::INTERNAL_SERVER_ERROR, format!("Cannot create pictures folder: {e}")))?;

    let tmps: Vec<(u32, u32, PathBuf, PathBuf)> = SHOTS.iter().map(|&(w, h)| (w, h, dir.join(format!(".tmp-{id}-{w}.png")), picture_path(app, id, w))).collect();
    let cleanup = || {
        for (_, _, tmp, _) in &tmps {
            let _ = fs::remove_file(tmp);
        }
    };
    for (w, h, tmp, _) in &tmps {
        let _ = fs::remove_file(tmp);
        if let Err(e) = take_one(&browser_argv, &url, *w, *h, tmp, limit).await {
            cleanup();
            return Err(e);
        }
    }
    let mut out = Vec::with_capacity(tmps.len());
    for (_, _, tmp, dst) in &tmps {
        if let Err(e) = fs::rename(tmp, dst) {
            cleanup();
            return Err(fail(StatusCode::INTERNAL_SERVER_ERROR, format!("Cannot save picture: {e}")));
        }
        out.push(dst.clone());
    }
    Ok(out)
}

pub(super) async fn take(app: &Arc<App>, id: &str) -> Result<Vec<PathBuf>, Reply> {
    take_detached(app, id, None, SHOT_TIMEOUT).await
}

/// a closed page drops its request; the pictures run on in their own task, so the time limit and the clean up still happen
async fn take_detached(app: &Arc<App>, id: &str, browser: Option<PathBuf>, limit: Duration) -> Result<Vec<PathBuf>, Reply> {
    let (app, id) = (Arc::clone(app), id.to_string());
    tokio::spawn(async move { take_with(&app, &id, browser.as_deref(), limit).await })
        .await
        .unwrap_or_else(|e| Err(fail(StatusCode::INTERNAL_SERVER_ERROR, format!("Taking the pictures stopped: {e}"))))
}

fn reply_json(id: &str) -> Value {
    let pics: Vec<Value> = SHOTS.iter().map(|(w, _)| json!({"width": w, "url": format!("/board/{id}/picture/{w}")})).collect();
    json!({"pictures": pics})
}

pub async fn take_card(State(app): State<Arc<App>>, Path(id): Path<String>, headers: HeaderMap) -> Response {
    if let Err(r) = guard(&app, &headers) {
        return r.into_response();
    }
    match take(&app, &id).await {
        Ok(_) => Json(reply_json(&id)).into_response(),
        Err(r) => r.into_response(),
    }
}

pub async fn picture_file(State(app): State<Arc<App>>, Path((id, width)): Path<(String, String)>, headers: HeaderMap) -> Response {
    if let Err(r) = guard_read(&app, &headers) {
        return r.into_response();
    }
    let w = match width.as_str() {
        "1440" => 1440,
        "390" => 390,
        _ => return fail(StatusCode::NOT_FOUND, "No such picture.").into_response(),
    };
    if !valid_id(&id) {
        return fail(StatusCode::NOT_FOUND, "No such picture.").into_response();
    }
    match tokio::fs::read(picture_path(&app, &id, w)).await {
        Ok(bytes) => ([(header::CONTENT_TYPE, "image/png"), (header::CACHE_CONTROL, "no-store")], bytes).into_response(),
        Err(_) => fail(StatusCode::NOT_FOUND, "No such picture.").into_response(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_app_in(dir: &FsPath) -> (Arc<App>, Arc<Board>, String) {
        fs::create_dir_all(dir).unwrap();
        let cfg = dir.join("agents.json");
        fs::write(&cfg, r#"{"agents":[]}"#).unwrap();
        let b = Arc::new(Board::load(dir.join("board.json"), "127.0.0.1:1"));
        b.set_config(cfg.clone());
        let c = b.add("Preview task", "shell/default", None, false);
        let app = Arc::new(App {
            graph: serde_json::from_str(crate::DEFAULT_GRAPH).unwrap(),
            brain: crate::Brain::Dry(Duration::ZERO),
            run: Default::default(),
            files: agent::Files { config: cfg, log: dir.join("calls.jsonl") },
            usage: Default::default(),
            board: b.clone(),
            phone: Default::default(),
        });
        (app, b, c.id)
    }

    #[cfg(unix)]
    fn set_live_preview(b: &Board, id: &str, port: u16) {
        let (stop, _) = tokio::sync::watch::channel(false);
        let (_, done) = tokio::sync::watch::channel(true);
        let state = Arc::new(PreviewState { port, up: AtomicBool::new(true), ended: Mutex::new(None) });
        b.previews.lock().unwrap().insert(id.into(), PreviewRun { state, stop, done });
    }

    fn own_origin() -> HeaderMap {
        let mut h = HeaderMap::new();
        h.insert(header::ORIGIN, "http://127.0.0.1:1".parse().unwrap());
        h
    }

    #[cfg(unix)]
    use crate::write_script;

    #[cfg(target_os = "linux")]
    fn gone(pid: &str) -> bool {
        fs::read_to_string(format!("/proc/{pid}/stat")).map_or(true, |t| t.rsplit(')').next().is_some_and(|r| r.trim_start().starts_with('Z')))
    }

    #[test]
    fn shot_command_puts_flags_before_url_and_url_last() {
        let a = shot_command(FsPath::new("/usr/bin/chromium"), "http://127.0.0.1:8123/", 1440, 900, FsPath::new("/tmp/shot.png"));
        assert_eq!(a[0], "/usr/bin/chromium");
        assert_eq!(a.last().map(String::as_str), Some("http://127.0.0.1:8123/"));
        let flags = &a[1..a.len() - 1];
        for need in ["--headless=new", "--disable-gpu", "--hide-scrollbars", "--no-first-run", "--no-default-browser-check", "--window-size=1440,900", "--screenshot=/tmp/shot.png"] {
            assert!(flags.contains(&need.to_string()), "missing {need} in {a:?}");
        }
        let dir_a = flags.iter().find(|s| s.starts_with("--user-data-dir=")).expect("user-data-dir flag");
        let b = shot_command(FsPath::new("/usr/bin/chromium"), "http://127.0.0.1:8123/", 390, 844, FsPath::new("/tmp/shot2.png"));
        let dir_b = b.iter().find(|s| s.starts_with("--user-data-dir=")).expect("user-data-dir flag");
        assert_ne!(dir_a, dir_b, "each shot must use a fresh temporary folder");
        assert!(b.contains(&"--window-size=390,844".to_string()));
    }

    #[test]
    fn no_browser_message_uses_browsers_rs_text() {
        let msg = crate::browsers::decide(None, &[], None).unwrap_err();
        assert_eq!(pick_browser(Err(msg.clone()), vec![]).unwrap_err(), msg);
        let fallback = crate::browsers::Browser { name: "chromium".into(), argv: vec!["/usr/bin/chromium".into()] };
        assert_eq!(pick_browser(Err("Your default browser is Firefox.".into()), vec![fallback]).unwrap(), vec!["/usr/bin/chromium"]);
    }

    #[tokio::test]
    async fn take_refuses_without_a_live_preview_and_routes_enforce_guard() {
        let dir = agent::tests::tmp("pics-no-pv");
        let (app, b, id) = test_app_in(&dir);

        let err = take(&app, &id).await.unwrap_err();
        assert_eq!(err.0, StatusCode::CONFLICT);
        assert_eq!(err.1["error"], "Start the preview first.");

        // starting or ended preview is also refused
        let (stop, _) = tokio::sync::watch::channel(false);
        let (_, done) = tokio::sync::watch::channel(true);
        let st = Arc::new(PreviewState { port: 8123, up: AtomicBool::new(false), ended: Mutex::new(None) });
        b.previews.lock().unwrap().insert(id.clone(), PreviewRun { state: st.clone(), stop, done });
        assert_eq!(take(&app, &id).await.unwrap_err().0, StatusCode::CONFLICT);
        *st.ended.lock().unwrap() = Some(("ended".into(), String::new()));
        st.up.store(true, Ordering::Relaxed);
        assert_eq!(take(&app, &id).await.unwrap_err().0, StatusCode::CONFLICT);

        // write guard on POST, read guard on GET
        let mut foreign = HeaderMap::new();
        foreign.insert(header::ORIGIN, "http://evil.example".parse().unwrap());
        let mut cross = HeaderMap::new();
        cross.insert("sec-fetch-site", "cross-site".parse().unwrap());
        for h in [HeaderMap::new(), foreign.clone()] {
            assert_eq!(take_card(State(app.clone()), Path(id.clone()), h).await.status(), StatusCode::FORBIDDEN);
        }
        for h in [foreign, cross] {
            assert_eq!(picture_file(State(app.clone()), Path((id.clone(), "1440".into())), h).await.status(), StatusCode::FORBIDDEN);
        }
        assert_eq!(take_card(State(app.clone()), Path(id), own_origin()).await.status(), StatusCode::CONFLICT);

        let _ = fs::remove_dir_all(dir);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn stand_in_browser_writes_both_widths_replaces_old_and_serves_png() {
        let dir = agent::tests::tmp("pics-ok");
        let (app, b, id) = test_app_in(&dir);
        set_live_preview(&b, &id, 8123);

        let script = dir.join("fake-browser.sh");
        write_script(
            &script,
            "#!/bin/sh\nout=\"\"\nw=\"\"\nfor a in \"$@\"; do\n  case \"$a\" in\n    --screenshot=*) out=\"${a#--screenshot=}\" ;;\n    --window-size=*) w=\"${a#--window-size=}\" ;;\n  esac\ndone\n[ -n \"$out\" ] && printf 'PNG1-%s' \"$w\" > \"$out\"\n",
        );

        let paths = take_with(&app, &id, Some(&script), Duration::from_secs(5)).await.unwrap();
        assert_eq!(paths, vec![picture_path(&app, &id, 1440), picture_path(&app, &id, 390)]);
        assert_eq!(fs::read(&paths[0]).unwrap(), b"PNG1-1440,900");
        assert_eq!(fs::read(&paths[1]).unwrap(), b"PNG1-390,844");
        assert_eq!(reply_json(&id), json!({"pictures": [{"width": 1440, "url": format!("/board/{id}/picture/1440")}, {"width": 390, "url": format!("/board/{id}/picture/390")}]}));

        // board.json lists both widths
        let state_res = crate::board::state(State(app.clone()), None).await;
        assert_eq!(state_res.status(), StatusCode::OK);
        let state_val: Value = serde_json::from_slice(&axum::body::to_bytes(state_res.into_body(), 1 << 16).await.unwrap()).unwrap();
        assert_eq!(state_val["cards"][0]["pictures"], json!([1440, 390]));

        // GET serves image/png for 1440 and 390, and 404 for other widths or bad ids
        for w in ["1440", "390"] {
            let res = picture_file(State(app.clone()), Path((id.clone(), w.into())), HeaderMap::new()).await;
            assert_eq!(res.status(), StatusCode::OK);
            assert_eq!(res.headers().get(header::CONTENT_TYPE).and_then(|v| v.to_str().ok()), Some("image/png"));
            let body = axum::body::to_bytes(res.into_body(), 1 << 16).await.unwrap();
            assert!(body.starts_with(b"PNG1-"));
        }
        for bad_w in ["800", "1441", "nope"] {
            assert_eq!(picture_file(State(app.clone()), Path((id.clone(), bad_w.into())), HeaderMap::new()).await.status(), StatusCode::NOT_FOUND);
        }
        assert_eq!(picture_file(State(app.clone()), Path(("../evil".into(), "1440".into())), HeaderMap::new()).await.status(), StatusCode::NOT_FOUND);

        // running again replaces older files
        write_script(&script, "#!/bin/sh\nout=\"\"\nfor a in \"$@\"; do\n  case \"$a\" in --screenshot=*) out=\"${a#--screenshot=}\" ;; esac\ndone\n[ -n \"$out\" ] && printf 'PNG2' > \"$out\"\n");
        take_with(&app, &id, Some(&script), Duration::from_secs(5)).await.unwrap();
        assert_eq!(fs::read(&paths[0]).unwrap(), b"PNG2");
        assert_eq!(fs::read(&paths[1]).unwrap(), b"PNG2");

        let _ = fs::remove_dir_all(dir);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn take_refuses_while_another_run_for_the_card_is_going() {
        let dir = agent::tests::tmp("pics-busy");
        let (app, b, id) = test_app_in(&dir);
        set_live_preview(&b, &id, 8124);

        let started = dir.join("started");
        let go = dir.join("go");
        let script = dir.join("slow-gate.sh");
        write_script(
            &script,
            &format!(
                "#!/bin/sh\n: > \"{}\"\nwhile [ ! -f \"{}\" ]; do sleep 0.02; done\nout=\"\"\nfor a in \"$@\"; do\n  case \"$a\" in --screenshot=*) out=\"${{a#--screenshot=}}\" ;;\n  esac\ndone\n[ -n \"$out\" ] && printf 'PNG' > \"$out\"\n",
                started.display(),
                go.display()
            ),
        );

        let app1 = app.clone();
        let id1 = id.clone();
        let s1 = script.clone();
        let first = tokio::spawn(async move { take_with(&app1, &id1, Some(&s1), Duration::from_secs(5)).await });

        let deadline = Instant::now() + Duration::from_secs(5);
        while !started.exists() {
            assert!(Instant::now() < deadline, "first run never started");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }

        let busy = take_with(&app, &id, Some(&script), Duration::from_secs(5)).await.unwrap_err();
        assert_eq!(busy.0, StatusCode::CONFLICT);
        assert_eq!(busy.1["error"], "Pictures are being taken.");

        fs::write(&go, "1").unwrap();
        assert!(first.await.unwrap().is_ok());

        // lock is released once finished
        assert!(take_with(&app, &id, Some(&script), Duration::from_secs(5)).await.is_ok());

        let _ = fs::remove_dir_all(dir);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn sleeping_browser_is_killed_at_limit_names_width_and_leaves_no_picture() {
        let dir = agent::tests::tmp("pics-timeout");
        let (app, b, id) = test_app_in(&dir);
        set_live_preview(&b, &id, 8125);

        let pid_file = dir.join("pid");
        let script = dir.join("hang-390.sh");
        // succeed on 1440, hang on 390: verifies timeout kill, width name, and no partial 1440 picture left behind; the limit also
        // covers the fast 1440 run and the 390 pid write, so it must hold on a loaded machine
        write_script(
            &script,
            &format!(
                "#!/bin/sh\nout=\"\"\nw=\"\"\nfor a in \"$@\"; do\n  case \"$a\" in\n    --screenshot=*) out=\"${{a#--screenshot=}}\" ;;\n    --window-size=*) w=\"${{a#--window-size=}}\" ;;\n  esac\ndone\ncase \"$w\" in\n  390,*) echo $$ > \"{}\"; sleep 30 ;;\n  *) [ -n \"$out\" ] && printf 'PNG' > \"$out\" ;;\nesac\n",
                pid_file.display()
            ),
        );

        let err = take_with(&app, &id, Some(&script), Duration::from_secs(5)).await.unwrap_err();
        assert_eq!(err.0, StatusCode::GATEWAY_TIMEOUT);
        let msg = err.1["error"].as_str().unwrap_or("");
        assert!(msg.contains("390"), "timeout answer must name failing width: {msg}");
        assert!(widths(&app, &id).is_empty(), "card must get no picture when a width times out");
        assert!(!pictures_dir(&app).join(format!(".tmp-{id}-1440.png")).exists());
        assert!(!pictures_dir(&app).join(format!(".tmp-{id}-390.png")).exists());
        let left: Vec<_> = fs::read_dir(pictures_dir(&app)).unwrap().flatten().map(|e| e.file_name()).collect();
        assert!(left.is_empty(), "a stopped picture leaves no error file or profile: {left:?}");
        #[cfg(target_os = "linux")]
        {
            let pid = fs::read_to_string(&pid_file).unwrap().trim().to_string();
            assert!(gone(&pid), "browser pid {pid} must be killed after timeout");
        }

        let _ = fs::remove_dir_all(dir);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_closed_page_still_finishes_the_pictures_and_leaves_no_temporary_files() {
        let dir = agent::tests::tmp("pics-closed");
        let (app, b, id) = test_app_in(&dir);
        set_live_preview(&b, &id, 8127);
        let script = dir.join("slow-browser.sh");
        write_script(&script, "#!/bin/sh\nout=\"\"\nfor a in \"$@\"; do\n  case \"$a\" in\n    --screenshot=*) out=\"${a#--screenshot=}\" ;;\n  esac\ndone\nsleep 1\nprintf 'PNG' > \"$out\"\n");
        assert!(
            tokio::time::timeout(Duration::from_millis(300), take_detached(&app, &id, Some(script.clone()), Duration::from_secs(10))).await.is_err(),
            "the page closes before the pictures are done"
        );
        tokio::time::sleep(Duration::from_secs(4)).await;
        assert_eq!(widths(&app, &id).len(), SHOTS.len(), "the pictures are finished after the page closed");
        let left: Vec<_> = fs::read_dir(pictures_dir(&app)).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).filter(|n| n.starts_with('.')).collect();
        assert!(left.is_empty(), "no temporary file is left: {left:?}");
        let _ = fs::remove_dir_all(dir);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn failing_browser_answer_names_the_cause_and_profile_is_in_the_pictures_folder() {
        let dir = agent::tests::tmp("pics-cause");
        let (app, b, id) = test_app_in(&dir);
        set_live_preview(&b, &id, 8126);
        let seen = dir.join("profile-arg");
        let script = dir.join("broken-browser.sh");
        write_script(
            &script,
            &format!("#!/bin/sh\nfor a in \"$@\"; do case \"$a\" in --user-data-dir=*) echo \"${{a#--user-data-dir=}}\" > \"{}\" ;; esac; done\necho first line >&2\necho 'Failed to create the profile: No space left on device' >&2\nexit 1\n", seen.display()),
        );
        let err = take_with(&app, &id, Some(&script), Duration::from_secs(5)).await.unwrap_err();
        let msg = err.1["error"].as_str().unwrap_or("");
        assert!(msg.contains("1440") && msg.contains("No space left on device") && !msg.contains("first line"), "{msg}");
        let profile = fs::read_to_string(&seen).unwrap();
        assert!(FsPath::new(profile.trim()).starts_with(pictures_dir(&app)), "profile must sit in hi.ai's own folder: {profile}");
        assert!(!FsPath::new(profile.trim()).exists(), "profile folder must be removed again");
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn board_page_has_take_pictures_button_and_alt_texts() {
        let web = FsPath::new(env!("CARGO_MANIFEST_DIR")).join("web");
        let board = fs::read_to_string(web.join("board.html")).unwrap();
        for need in ["Take pictures", "/pictures", "/picture/", "The preview at 1440 wide", "The preview at 390 wide", "?t=", "160px", "78px"] {
            assert!(board.contains(need), "board.html lacks {need}");
        }
        for bad in ["confirm(", "alert(", "prompt("] {
            assert!(!board.contains(bad), "board.html must not call {bad}");
        }
        let has_hex = board.as_bytes().windows(4).any(|w| w[0] == b'#' && w[1..].iter().all(u8::is_ascii_hexdigit));
        assert!(!has_hex, "board.html must use CSS variables from ui.css, not hex colours");
    }
}
