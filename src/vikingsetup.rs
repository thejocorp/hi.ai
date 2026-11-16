//! S73: OpenViking installed by hi.ai for a person who picked search by meaning. One click gets uv's own release
//! build, a Python that uv manages and OpenViking at the version data/catalog.json names, all inside hi.ai's own
//! folder: nothing system wide, no sudo. OpenViking (AGPL-3.0) runs unmodified on 127.0.0.1 while hi.ai runs, finds
//! notes with hi.ai's embedding job (127.0.0.1:8095) and gets its short lines (L0 and L1) from the writer picked here.
//! One click removes it again. A person's own OpenViking in viking.json is left as it is.

use crate::{agent, board, local, viking::Viking, App};
use axum::{
    extract::State,
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use reqwest::Method;
use serde_json::{json, Value};
use std::{
    fs,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

/// hi.ai's own OpenViking, beside its model servers on 8093 to 8095; a person's own one usually listens on 1933
const PORT: u16 = 8096;
/// what viking.json says when hi.ai installed OpenViking and runs it
const MANAGED: &str = "hi.ai";
/// the writer's key reaches OpenViking through its environment, never through ov.conf
const KEY_VAR: &str = "HIAI_WRITER_KEY";
const START_WAIT: Duration = Duration::from_secs(120);
const NONE: &str = "none";
const LOST: &str = "Without a writer, OpenViking keeps no short line or overview of your notes and folders, so search results come without them. Search by meaning still works on the note text, and hi-ai brain overview still shows a note's own line.";

static JOB: local::Job = local::Job::new();
static CHILD: Mutex<Option<Child>> = Mutex::new(None);

fn dir() -> PathBuf {
    crate::desktop::data_home().join("hi.ai/openviking")
}

fn url() -> String {
    format!("http://127.0.0.1:{PORT}")
}

fn viking_json() -> PathBuf {
    agent::config_dir().join("viking.json")
}

fn file() -> Value {
    fs::read(viking_json()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

/// whether the OpenViking in viking.json is the one hi.ai installed
pub fn managed() -> bool {
    file()["managed"] == MANAGED
}

fn catalog() -> Value {
    local::catalog()["brain_server"].clone()
}

/// a new file only this user may read, written whole
fn write_private(path: &Path, text: &str) -> Result<(), String> {
    use std::io::Write;
    crate::owner_only_file(path).and_then(|mut f| f.write_all(text.as_bytes())).map_err(|e| format!("cannot write {}: {e}", path.display()))
}

/// the end of the name of uv's own build for this computer (its release names, 16 Nov 2026); musl runs on old glibc too
fn uv_suffix(os: &str, arch: &str) -> Option<&'static str> {
    match (os, arch) {
        ("linux", "x86_64") => Some("x86_64-unknown-linux-musl.tar.gz"),
        ("linux", "aarch64") => Some("aarch64-unknown-linux-musl.tar.gz"),
        ("macos", "aarch64") => Some("aarch64-apple-darwin.tar.gz"),
        ("macos", "x86_64") => Some("x86_64-apple-darwin.tar.gz"),
        _ => None,
    }
}

/// a model server that can write the short lines: an agent from Setup's model servers, in agents.json
struct Writer {
    id: String,
    base: String,
    model: String,
    key_at: Option<String>,
}

fn writers(config: &Path) -> Vec<Writer> {
    let Ok(cfg) = agent::Config::load(config) else { return vec![] };
    let flag = |c: &[String], f: &str| c.iter().position(|x| x == f).and_then(|i| c.get(i + 1).cloned());
    let mut out = vec![];
    for a in cfg.agents.iter().filter(|a| a.command.get(1).is_some_and(|c| c == "ask")) {
        let Some(base) = flag(&a.command, "--endpoint") else { continue };
        let key_at = flag(&a.command, "--key-in").or_else(|| flag(&a.command, "--key-file"));
        for m in &a.models {
            out.push(Writer { id: format!("{}/{}", a.name, m.name), base: base.clone(), model: m.id.clone().unwrap_or_else(|| m.name.clone()), key_at: key_at.clone() });
        }
    }
    out
}

/// the local chat model's memory need, when it does not run yet
fn chat_fit() -> Result<(), String> {
    match local::job_need_gb("chat") {
        Some(need) if !local::job_runs("chat") => local::fits_now("The local model", need),
        _ => Ok(()),
    }
}

/// The writer choices: hi.ai's local model first when it fits, then the person's other model servers, then none.
/// (options, recommended id)
fn writer_options(ws: &[Writer], local_fits: &Result<(), String>) -> (Vec<Value>, String) {
    let ours = |w: &Writer| local::job_for_endpoint(&w.base) == Some("chat");
    let mut opts: Vec<Value> = ws
        .iter()
        .map(|w| {
            let host = reqwest::Url::parse(&w.base).ok().and_then(|u| u.host_str().map(String::from)).unwrap_or_default();
            let about = if ["127.0.0.1", "localhost", "::1", "[::1]"].contains(&host.as_str()) {
                "Runs on this computer; nothing leaves it.".to_string()
            } else {
                format!("Sends the text of your notes to {host}.")
            };
            let why = if ours(w) { local_fits.clone().err() } else { None };
            json!({"id": w.id, "name": w.id, "about": about, "fits": why.is_none(), "why": why})
        })
        .collect();
    let rec = ws.iter().find(|w| ours(w) && local_fits.is_ok()).or_else(|| ws.iter().find(|w| !ours(w))).map_or(NONE.to_string(), |w| w.id.clone());
    opts.push(json!({"id": NONE, "name": "None", "about": LOST, "fits": true, "why": null}));
    (opts, rec)
}

/// ov.conf for hi.ai's OpenViking: loopback only, its data in hi.ai's folder, hi.ai's embedding job, and the writer
fn conf(root_key: &str, data: &Path, embed: (&str, u64), writer: Option<(&str, &str)>) -> Value {
    let mut c = json!({
        "server": {"host": "127.0.0.1", "port": PORT, "root_api_key": root_key},
        "storage": {"workspace": data},
        "embedding": {"dense": {"provider": "openai", "api_base": local::embed_base(), "api_key": "local", "model": embed.0, "dimension": embed.1}},
    });
    if let Some((base, model)) = writer {
        c["vlm"] = json!({"provider": "openai", "api_base": base, "api_key": format!("${{{KEY_VAR}}}"), "model": model, "max_concurrent": 1});
    }
    c
}

/// writes ov.conf with this writer; the root key stays the one the file has, or a new random one
fn write_conf(config: &Path, writer: &str) -> Result<(), String> {
    let (id, dim) = local::embed_job().ok_or("Set up the embedding model first: OpenViking finds notes by meaning with it.")?;
    let path = dir().join("ov.conf");
    let old: Value = fs::read(&path).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
    let root = match old["server"]["root_api_key"].as_str() {
        Some(k) if !k.is_empty() => k.to_string(),
        _ => {
            let mut b = [0u8; 24];
            board::random(&mut b)?;
            b.iter().map(|x| format!("{x:02x}")).collect()
        }
    };
    let ws = writers(config);
    let w = ws.iter().find(|w| w.id == writer);
    if writer != NONE && w.is_none() {
        return Err("That writer is not one of your model servers.".into());
    }
    let c = conf(&root, &dir().join("data"), (&id, dim), w.map(|w| (w.base.as_str(), w.model.as_str())));
    let _ = fs::remove_file(&path);
    write_private(&path, &serde_json::to_string_pretty(&c).unwrap_or_default())
}

fn running() -> bool {
    CHILD.lock().unwrap().as_mut().is_some_and(|c| matches!(c.try_wait(), Ok(None)))
}

/// the process id of the OpenViking hi.ai runs, for the memory its jobs hold
pub(crate) fn pid() -> Option<u32> {
    let mut g = CHILD.lock().unwrap();
    let c = g.as_mut()?;
    matches!(c.try_wait(), Ok(None)).then(|| c.id())
}

/// OpenViking as hi.ai runs it, with the writer named in viking.json; returns once it answers
pub async fn start() -> Result<(), String> {
    let config = agent::config_dir().join("agents.json");
    let writer = file()["writer"].as_str().unwrap_or(NONE).to_string();
    run_server(&config, &writer).await
}

async fn run_server(config: &Path, writer: &str) -> Result<(), String> {
    // two starts at once (hi.ai's own start and a new writer) would both spawn, and the first child would be lost
    static STARTING: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
    let _one = STARTING.lock().await;
    if running() {
        return Ok(());
    }
    // OpenViking embeds its own folder notes when it starts, and the writer may be hi.ai's local model
    local::ensure("embed").await.map_err(|e| format!("The embedding model did not start: {e}"))?;
    let w = writers(config).into_iter().find(|w| w.id == writer);
    if let Some(w) = &w {
        local::ensure_for_endpoint(&w.base).await?;
    }
    let need = catalog()["ram_gb"].as_f64().unwrap_or(0.5);
    tokio::task::spawn_blocking(move || local::fits_now("OpenViking", need)).await.map_err(|e| e.to_string())??;
    let key = match w.and_then(|w| w.key_at) {
        Some(at) => tokio::task::spawn_blocking(move || crate::keys::read(&at)).await.map_err(|e| e.to_string())??,
        None => "local".into(),
    };
    let d = dir();
    let log_path = d.join("server.log");
    let log = fs::OpenOptions::new().create(true).append(true).open(&log_path).map_err(|e| e.to_string())?;
    let err = log.try_clone().map_err(|e| e.to_string())?;
    let no_proxy = ["127.0.0.1", "localhost", "::1"].into_iter().chain(std::env::var("NO_PROXY").ok().as_deref()).collect::<Vec<_>>().join(",");
    let child = Command::new(d.join("venv/bin/openviking-server"))
        .arg("--config")
        .arg(d.join("ov.conf"))
        .env(KEY_VAR, key)
        .env("NO_PROXY", &no_proxy)
        .env("no_proxy", &no_proxy)
        .stdin(Stdio::null())
        .stdout(log)
        .stderr(err)
        .spawn()
        .map_err(|e| format!("OpenViking did not start: {e}"))?;
    *CHILD.lock().unwrap() = Some(child);
    let probe = Viking::new(&url(), "").ok_or("no HTTP client")?;
    let until = Instant::now() + START_WAIT;
    while Instant::now() < until {
        if probe.healthy().await {
            return Ok(());
        }
        if !running() {
            return Err(format!("OpenViking stopped at its start; its log is {}", log_path.display()));
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
    stop();
    Err(format!("OpenViking did not answer within 2 minutes; its log is {}", log_path.display()))
}

/// with hi.ai: the OpenViking it runs stops too
pub fn stop() {
    if let Some(mut c) = CHILD.lock().unwrap().take() {
        let _ = c.kill();
        let _ = c.wait();
    }
}

/// the jobs a call to OpenViking may need: the embedding job, and hi.ai's local model when it writes the short lines
pub fn jobs_used() -> Vec<&'static str> {
    let mut jobs = vec![];
    if local::has_job("embed") {
        jobs.push("embed");
    }
    if managed() {
        let writer = file()["writer"].as_str().unwrap_or(NONE).to_string();
        if writers(&agent::config_dir().join("agents.json")).iter().any(|w| w.id == writer && local::job_for_endpoint(&w.base) == Some("chat")) {
            jobs.push("chat");
        }
    }
    jobs
}

/// the work OpenViking's queues still hold: Pending plus In Progress over every queue of GET /api/v1/observer/queue
fn queue_pending(table: &str) -> u64 {
    table
        .lines()
        .filter(|l| l.starts_with('|'))
        .map(|l| l.split('|').map(str::trim).collect::<Vec<_>>())
        .filter(|c| c.len() > 3 && !c[1].eq_ignore_ascii_case("total"))
        .map(|c| c[2].parse::<u64>().unwrap_or(0) + c[3].parse::<u64>().unwrap_or(0))
        .sum()
}

/// The jobs to keep running because OpenViking still works in the background: the idle watcher starts or keeps them
/// while its queues hold work, so the embedding job's idle stop never cuts that work off.
pub(crate) async fn busy_jobs() -> Vec<&'static str> {
    if !running() {
        return vec![];
    }
    let Some(v) = crate::viking::configured() else { return vec![] };
    match v.request(Method::GET, "/api/v1/observer/queue", &[], None).await {
        Ok(r) if queue_pending(r["status"].as_str().unwrap_or("")) > 0 => tokio::task::spawn_blocking(jobs_used).await.unwrap_or_default(),
        _ => vec![],
    }
}

fn uv_env(c: &mut Command, d: &Path) {
    c.env("UV_CACHE_DIR", d.join("cache")).env("UV_PYTHON_INSTALL_DIR", d.join("python")).env("UV_NO_CONFIG", "1").env("UV_PYTHON_DOWNLOADS", "automatic");
}

/// one uv step; its output goes to install.log
fn uv(bin: &Path, args: &[&str], what: &str) -> Result<(), String> {
    let d = dir();
    let log_path = d.join("install.log");
    let log = fs::OpenOptions::new().create(true).append(true).open(&log_path).map_err(|e| e.to_string())?;
    let err = log.try_clone().map_err(|e| e.to_string())?;
    let mut c = Command::new(bin);
    c.args(args).stdin(Stdio::null()).stdout(log).stderr(err);
    uv_env(&mut c, &d);
    match c.status() {
        Ok(s) if s.success() => Ok(()),
        Ok(s) => Err(format!("{what} failed ({s}); its log is {}", log_path.display())),
        Err(e) => Err(format!("{what} did not start: {e}")),
    }
}

async fn install(config: PathBuf) -> Result<(), String> {
    if crate::viking::configured().is_some() {
        return Err("OpenViking is set up here already (viking.json or HI_AI_VIKING); hi.ai leaves it as it is.".into());
    }
    if local::embed_job().is_none() {
        return Err("Set up the embedding model first: OpenViking finds notes by meaning with it.".into());
    }
    let c = catalog();
    let (version, python) = (c["version"].as_str().ok_or("hi.ai's list names no OpenViking version.")?.to_string(), c["python"].as_str().unwrap_or("3.12").to_string());
    let d = dir();
    let parent = d.parent().unwrap_or(&d).to_path_buf();
    let peak = (c["install_peak_mb"].as_u64().unwrap_or(2000) as f64 * 1e6) as u64;
    local::check_disk_fit(peak, local::free_disk_bytes(&parent), "OpenViking")?;
    let need = c["ram_gb"].as_f64().unwrap_or(0.5);
    tokio::task::spawn_blocking(move || local::fits_now("OpenViking", need)).await.map_err(|e| e.to_string())??;
    let suffix = uv_suffix(std::env::consts::OS, std::env::consts::ARCH).ok_or("There is no ready build of uv for this system yet.")?;
    // a folder without viking.json is left from a try that failed: start clean
    let d2 = d.clone();
    tokio::task::spawn_blocking(move || {
        let _ = fs::remove_dir_all(&d2);
        crate::keys::private_dir(&d2).map_err(|e| format!("cannot make {}: {e}", d2.display()))
    })
    .await
    .map_err(|e| e.to_string())??;

    JOB.update(|p| p.step = "Getting uv, the Python installer".into());
    let http = local::http()?;
    let rel = local::get_json(&http, "https://api.github.com/repos/astral-sh/uv/releases?per_page=5").await?;
    let (name, link, sha) = local::pick_asset(&rel, "uv-", suffix).ok_or("No uv build for this system in its newest releases.")?;
    let tgz = d.join(&name);
    local::fetch(&JOB, &http, &link, &tgz, &sha, "uv").await?;
    JOB.update(|p| (p.step, p.done, p.total) = (format!("Installing Python {python} and OpenViking {version}, about {} MB", c["download_mb"]), 0, 0));
    let (d3, version2) = (d.clone(), version.clone());
    tokio::task::spawn_blocking(move || -> Result<(), String> {
        local::unpack(&tgz, &d3.join("uv"))?;
        let bin = local::find_file(&d3.join("uv"), "uv", 2).ok_or("The uv archive has no uv.")?;
        let venv = d3.join("venv");
        uv(&bin, &["venv", "--managed-python", "--python", &python, "--no-project", &venv.to_string_lossy()], "Making OpenViking's Python")?;
        uv(&bin, &["pip", "install", "--python", &venv.join("bin/python").to_string_lossy(), &format!("openviking=={version2}")], "Installing OpenViking")?;
        // only what runs stays: uv's download cache and the archive go
        let _ = fs::remove_dir_all(d3.join("cache"));
        let _ = fs::remove_file(&tgz);
        Ok(())
    })
    .await
    .map_err(|e| e.to_string())??;

    JOB.update(|p| p.step = "Starting OpenViking".into());
    let local_fits = tokio::task::spawn_blocking(chat_fit).await.map_err(|e| e.to_string())?;
    let (_, writer) = writer_options(&writers(&config), &local_fits);
    write_conf(&config, &writer)?;
    run_server(&config, &writer).await?;

    JOB.update(|p| p.step = "Making hi.ai's account in OpenViking".into());
    let conf: Value = serde_json::from_slice(&fs::read(d.join("ov.conf")).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
    let root = Viking::new(&url(), conf["server"]["root_api_key"].as_str().unwrap_or("")).ok_or("no HTTP client")?;
    let acct = root.request(Method::POST, "/api/v1/admin/accounts", &[], Some(json!({"account_id": "hiai", "admin_user_id": "hiai"}))).await?;
    let user = acct["user_key"].as_str().ok_or("OpenViking made the account but gave no key.")?;
    let key_file = d.join("user.key");
    write_private(&key_file, user)?;
    let vj = json!({"url": url(), "key_file": key_file, "managed": MANAGED, "writer": writer, "version": version});
    let cd = agent::config_dir();
    fs::create_dir_all(&cd).map_err(|e| e.to_string())?;
    fs::write(viking_json(), serde_json::to_string_pretty(&vj).unwrap_or_default()).map_err(|e| e.to_string())?;

    JOB.update(|p| p.step = "Checking that it answers".into());
    let v = crate::viking::configured().ok_or("viking.json could not be read back.")?;
    v.request(Method::GET, "/api/v1/fs/ls", &[("uri", "viking://resources")], None).await.map_err(|e| format!("OpenViking does not answer with hi.ai's key: {e}"))?;
    tokio::task::spawn_blocking(|| crate::brainchoice::save(&agent::config_dir().join("brain.json"), "meaning")).await.map_err(|e| e.to_string())??;
    let vault = crate::brain::vault_path();
    let synced = if vault.is_dir() {
        JOB.update(|p| p.step = "Copying your notes into OpenViking".into());
        match crate::viking::sync(&v, &vault).await {
            Ok(s) => format!(" Your notes: {}", s.trim()),
            Err(e) => format!(" Your notes were not copied yet ({e}); hi-ai brain sync tries again."),
        }
    } else {
        String::new()
    };
    JOB.say(format!("Ready: OpenViking {version} runs at {} while hi.ai runs.{synced}", url()));
    Ok(())
}

fn uninstall() -> Result<String, String> {
    if JOB.snapshot().running {
        return Err("OpenViking is being installed; wait until that ends.".into());
    }
    if !managed() {
        return Err("hi.ai removes only the OpenViking it installed; this one was set up by hand.".into());
    }
    stop();
    fs::remove_file(viking_json()).map_err(|e| e.to_string())?;
    fs::remove_dir_all(dir()).map_err(|e| format!("cannot remove {}: {e}", dir().display()))?;
    Ok("OpenViking is removed: its folder, its index and viking.json. Your notes stay in the vault.".into())
}

async fn state(config: PathBuf) -> Value {
    let mut v = serde_json::to_value(JOB.snapshot()).unwrap_or_default();
    let c = catalog();
    let own = crate::viking::configured().is_some();
    let is_managed = tokio::task::spawn_blocking(managed).await.unwrap_or(false);
    v["state"] = json!(if is_managed {
        "managed"
    } else if own {
        "own"
    } else {
        "none"
    });
    let up = match Viking::new(&url(), "") {
        Some(p) if is_managed && running() => p.healthy().await,
        _ => false,
    };
    v["up"] = json!(up);
    v["url"] = json!(url());
    for k in ["name", "version", "licence", "code", "download_mb", "disk_mb", "ram_gb", "checked"] {
        v[k] = c[k].clone();
    }
    let blocking = tokio::task::spawn_blocking(move || {
        let parent = dir().parent().map(Path::to_path_buf).unwrap_or_default();
        let free = local::free_disk_bytes(&parent);
        let peak = (c["install_peak_mb"].as_u64().unwrap_or(2000) as f64 * 1e6) as u64;
        let local_fits = chat_fit();
        let ws = writers(&config);
        let (opts, rec) = writer_options(&ws, &local_fits);
        json!({
            "free_disk_gb": free.map(|b| (b as f64 / 1_073_741_824.0 * 10.0).round() / 10.0),
            "disk": local::check_disk_fit(peak, free, "OpenViking").err(),
            "fits": local::fits_now("OpenViking", c["ram_gb"].as_f64().unwrap_or(0.5)).err(),
            "embed_ready": local::embed_job().is_some(),
            "writer": {"choice": file()["writer"], "recommended": rec, "options": opts, "lost": LOST},
        })
    })
    .await
    .unwrap_or_default();
    for (k, x) in blocking.as_object().into_iter().flatten() {
        v[k] = x.clone();
    }
    v
}

pub async fn state_route(State(app): State<Arc<App>>, headers: HeaderMap) -> Response {
    if let Err(r) = board::guard_read(&app, &headers) {
        return r.into_response();
    }
    Json(state(app.files.config.clone()).await).into_response()
}

pub async fn install_route(State(app): State<Arc<App>>, headers: HeaderMap) -> Response {
    if let Err(r) = board::guard(&app, &headers) {
        return r.into_response();
    }
    let config = app.files.config.clone();
    // a failed install leaves no OpenViking running: a retry starts its own with a new key
    let run = async move { install(config).await.inspect_err(|_| stop()) };
    (StatusCode::ACCEPTED, Json(JOB.begin(run))).into_response()
}

pub async fn uninstall_route(State(app): State<Arc<App>>, headers: HeaderMap) -> Response {
    if let Err(r) = board::guard(&app, &headers) {
        return r.into_response();
    }
    match tokio::task::spawn_blocking(uninstall).await.unwrap_or_else(|e| Err(e.to_string())) {
        Ok(m) => {
            let mut s = state(app.files.config.clone()).await;
            s["message"] = json!(m);
            Json(s).into_response()
        }
        Err(e) => (StatusCode::BAD_REQUEST, Json(json!({"error": e}))).into_response(),
    }
}

#[derive(serde::Deserialize)]
pub struct WriterReq {
    writer: String,
}

/// another writer: ov.conf is written again and OpenViking restarts with it
pub async fn writer_route(State(app): State<Arc<App>>, headers: HeaderMap, Json(r): Json<WriterReq>) -> Response {
    if let Err(e) = board::guard(&app, &headers) {
        return e.into_response();
    }
    let config = app.files.config.clone();
    let bad = |e: String| (StatusCode::BAD_REQUEST, Json(json!({"error": e}))).into_response();
    if !managed() {
        return bad("Only the OpenViking hi.ai installed takes a writer from here.".into());
    }
    let (cfg2, w) = (config.clone(), r.writer.clone());
    let saved = tokio::task::spawn_blocking(move || -> Result<(), String> {
        let ws = writers(&cfg2);
        let (opts, _) = writer_options(&ws, &chat_fit());
        match opts.iter().find(|o| o["id"] == w.as_str()) {
            None => return Err("That writer is not one of your model servers.".into()),
            Some(o) if o["fits"] == false => return Err(o["why"].as_str().unwrap_or("It does not fit here now.").to_string()),
            _ => {}
        }
        write_conf(&cfg2, &w)?;
        let mut vj = file();
        vj["writer"] = json!(w);
        fs::write(viking_json(), serde_json::to_string_pretty(&vj).unwrap_or_default()).map_err(|e| e.to_string())
    })
    .await
    .unwrap_or_else(|e| Err(e.to_string()));
    if let Err(e) = saved {
        return bad(e);
    }
    stop();
    if let Err(e) = run_server(&config, &r.writer).await {
        return bad(format!("Saved, but OpenViking did not start again: {e}"));
    }
    Json(state(config).await).into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn w(id: &str, base: &str) -> Writer {
        Writer { id: id.into(), base: base.into(), model: "m".into(), key_at: None }
    }

    #[test]
    fn the_writer_is_the_local_model_when_it_fits_else_an_agent_else_none() {
        let ws = [w("router/m", "https://openrouter.ai/api/v1"), w("local/q", "http://127.0.0.1:8093/v1")];
        let (opts, rec) = writer_options(&ws, &Ok(()));
        assert_eq!(rec, "local/q", "the local model fits, so it writes");
        assert_eq!(opts.last().unwrap()["id"], NONE);
        assert!(opts[0]["about"].as_str().unwrap().contains("openrouter.ai"), "a cloud writer says where the notes go");
        let (opts, rec) = writer_options(&ws, &Err("The local model needs about 6 GB".into()));
        assert_eq!(rec, "router/m", "the local model does not fit: one of the person's agents");
        assert_eq!((opts[1]["fits"].clone(), opts[1]["why"].as_str().unwrap()), (json!(false), "The local model needs about 6 GB"));
        assert_eq!(writer_options(&[], &Ok(())).1, NONE, "no model server at all: none, and the page says what is lost");
    }

    #[test]
    fn ov_conf_keeps_openviking_on_loopback_with_hi_ais_embedding_job_and_no_writer_key_in_the_file() {
        let c = conf("r00t", Path::new("/d/data"), ("bge-small-en-v1.5", 384), Some(("https://openrouter.ai/api/v1", "m")));
        assert_eq!((c["server"]["host"].as_str(), c["server"]["port"].as_u64()), (Some("127.0.0.1"), Some(PORT as u64)));
        assert_eq!(c["embedding"]["dense"]["api_base"], "http://127.0.0.1:8095/v1");
        assert_eq!(c["embedding"]["dense"]["dimension"], 384);
        assert_eq!(c["vlm"]["api_key"], "${HIAI_WRITER_KEY}");
        assert!(conf("r", Path::new("/d"), ("e", 1), None).get("vlm").is_none(), "no writer: no vlm section");
    }

    #[test]
    fn background_work_counts_pending_and_in_progress_of_every_queue() {
        let idle = "+---+\n|     Queue      | Pending | In Progress | Processed | Requeued | Errors | Total |\n|   Embedding    |    0    |      0      |    57     |    0     |   0    |  57   |\n|    Semantic    |    0    |      0      |     3     |    0     |   0    |   3   |\n|     TOTAL      |    0    |      0      |    60     |    0     |   0    |  60   |";
        assert_eq!(queue_pending(idle), 0);
        let busy = idle.replace("|    Semantic    |    0    |      0      |", "|    Semantic    |    4    |      1      |");
        assert_eq!(queue_pending(&busy), 5, "the TOTAL row is not counted twice");
        assert_eq!(uv_suffix("linux", "x86_64"), Some("x86_64-unknown-linux-musl.tar.gz"));
        assert_eq!(uv_suffix("windows", "x86_64"), None);
    }
}
