//! The no-account path (S68): one click, and an open model runs on this computer's processor. Which models are
//! offered lives in data/catalog.json with each one's source; Setup shows a fast, a balanced and a quality pick for
//! this computer's memory (S73), and after the download hi.ai measures the pick here.
//! hi.ai fetches llama.cpp's own release build and a small open model, checks each against the sha256 its publisher
//! lists (GitHub for llama.cpp, Hugging Face for the model), starts llama-server on 127.0.0.1 only, and adds it to
//! agents.json; it becomes the idea writer when none is set. Nothing has to be installed before the click.

use crate::{board, setup, App};
use axum::{
    extract::State,
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use serde::Serialize;
use serde_json::{json, Value};
use std::{
    fs,
    future::Future,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::io::AsyncWriteExt;

/// the models hi.ai offers and where each fact comes from; the binary carries it, so it works offline
const CATALOG: &str = include_str!("../data/catalog.json");
/// Atomic Agent's ceiling for a first download: a first run should reach a working model soon, not the best one
const BALANCED_MAX_GB: f64 = 8.0;
/// S68 ran Qwen3 1.7B under this name; a local.json from then has no id
const OLD_NAME: &str = "qwen3-1.7b";
const PORT: u16 = 8093;
const AGENT: &str = "local";
const UA: &str = "hi.ai (model setup)";
const START_WAIT: Duration = Duration::from_secs(180);

#[derive(Default, Clone, Serialize)]
pub(crate) struct Progress {
    running: bool,
    pub(crate) step: String,
    pub(crate) done: u64,
    pub(crate) total: u64,
    error: Option<String>,
    said: Vec<String>,
}

/// a download-and-set-up job a page follows: the small model here, the speech model in voice.rs
pub(crate) struct Job(Mutex<Progress>);

impl Job {
    pub(crate) const fn new() -> Job {
        Job(Mutex::new(Progress { running: false, step: String::new(), done: 0, total: 0, error: None, said: Vec::new() }))
    }

    pub(crate) fn update(&self, f: impl FnOnce(&mut Progress)) {
        f(&mut self.0.lock().unwrap());
    }

    pub(crate) fn say(&self, s: impl Into<String>) {
        self.update(|p| p.said.push(s.into()));
    }

    pub(crate) fn snapshot(&self) -> Progress {
        self.0.lock().unwrap().clone()
    }

    /// runs `work` once; a press while it runs only reports where it is
    pub(crate) fn begin(&'static self, work: impl Future<Output = Result<(), String>> + Send + 'static) -> Progress {
        {
            let mut p = self.0.lock().unwrap();
            if p.running {
                return p.clone();
            }
            *p = Progress { running: true, ..Default::default() };
        }
        tokio::spawn(async move {
            let r = work.await;
            self.update(|p| (p.running, p.error, p.step) = (false, r.err(), String::new()));
        });
        self.snapshot()
    }
}

static SMALL: Job = Job::new();
static SERVER: Mutex<Option<Child>> = Mutex::new(None);

fn home() -> PathBuf {
    crate::desktop::data_home().join("hi.ai/local")
}

fn base() -> String {
    format!("http://127.0.0.1:{PORT}/v1")
}

/// the end of the name of llama.cpp's CPU build for this computer
/// shortcut: Windows builds are zip files with an .exe; they come with the window for every system (S65)
fn build_suffix(os: &str, arch: &str) -> Option<&'static str> {
    match (os, arch) {
        ("linux", "x86_64") => Some("-bin-ubuntu-x64.tar.gz"),
        ("linux", "aarch64") => Some("-bin-ubuntu-arm64.tar.gz"),
        ("macos", "aarch64") => Some("-bin-macos-arm64.tar.gz"),
        ("macos", "x86_64") => Some("-bin-macos-x64.tar.gz"),
        _ => None,
    }
}

/// the newest release with an asset named prefix...suffix: (file name, address, sha256 GitHub lists for it)
pub(crate) fn pick_asset(releases: &Value, prefix: &str, suffix: &str) -> Option<(String, String, String)> {
    releases.as_array()?.iter().find_map(|r| {
        let a = r["assets"].as_array()?.iter().find(|a| a["name"].as_str().is_some_and(|n| n.starts_with(prefix) && n.ends_with(suffix)))?;
        Some((a["name"].as_str()?.to_string(), a["browser_download_url"].as_str()?.to_string(), a["digest"].as_str()?.strip_prefix("sha256:")?.to_string()))
    })
}

/// the model file's sha256 from the repository's file list
fn pick_model(tree: &Value, file: &str) -> Option<String> {
    tree.as_array()?.iter().find(|f| f["path"] == file)?["lfs"]["oid"].as_str().map(String::from)
}

/// the catalog hi.ai uses: the one built in, or a fetched copy once its signature verified and it is newer (S73e)
pub(crate) fn catalog() -> Value {
    let built_in: Value = serde_json::from_str(CATALOG).unwrap_or_default();
    match fs::read(fetched_catalog()).ok().and_then(|b| serde_json::from_slice::<Value>(&b).ok()) {
        Some(f) if newer(&f, &built_in) => f,
        _ => built_in,
    }
}

fn fetched_catalog() -> PathBuf {
    crate::desktop::data_home().join("hi.ai/catalog.json")
}

/// the same shape and a later check date than `than`
fn newer(f: &Value, than: &Value) -> bool {
    let day = |v: &Value| v["checked"].as_str().unwrap_or_default().to_string();
    f["local_chat"]["models"].is_array() && f["cloud"]["subscriptions"].is_array() && f["cloud"]["pay_as_you_go"].is_array() && day(f) > day(than)
}

fn unhex(s: &str) -> Option<Vec<u8>> {
    let s = s.trim();
    if !s.len().is_multiple_of(2) {
        return None;
    }
    (0..s.len()).step_by(2).map(|i| s.get(i..i + 2).and_then(|h| u8::from_str_radix(h, 16).ok())).collect()
}

/// an ed25519 signature (hex) over the exact bytes, against the public key (hex)
fn verified(body: &[u8], sig_hex: &str, key_hex: &str) -> bool {
    let (Some(sig), Some(key)) = (unhex(sig_hex), unhex(key_hex)) else { return false };
    ring::signature::UnparsedPublicKey::new(&ring::signature::ED25519, key).verify(body, &sig).is_ok()
}

const CATALOG_MAX_BYTES: u64 = 1 << 20;

/// HI_AI_CATALOG_URL serves catalog.json and catalog.json.sig; HI_AI_CATALOG_KEY is the public key. Both unset
/// (the default until hi.ai is public), nothing is fetched. A copy is kept only when it verifies and is newer.
async fn fetch_catalog(url: &str, key: &str) -> Result<(), String> {
    let http = http()?;
    let get = |u: String| {
        let http = http.clone();
        async move {
            let r = http.get(&u).timeout(Duration::from_secs(30)).send().await.map_err(|e| format!("{u}: {e}"))?;
            if !r.status().is_success() || r.content_length().is_some_and(|n| n > CATALOG_MAX_BYTES) {
                return Err(format!("{u} answered {} with {:?} bytes", r.status(), r.content_length()));
            }
            let b = r.bytes().await.map_err(|e| format!("{u}: {e}"))?;
            if b.len() as u64 > CATALOG_MAX_BYTES {
                return Err(format!("{u} is larger than 1 MB"));
            }
            Ok(b)
        }
    };
    let body = get(url.to_string()).await?;
    let sig = get(format!("{url}.sig")).await?;
    if !verified(&body, &String::from_utf8_lossy(&sig), key) {
        return Err("the signature does not match the key".into());
    }
    let v: Value = serde_json::from_slice(&body).map_err(|e| format!("not JSON: {e}"))?;
    if !newer(&v, &serde_json::from_str(CATALOG).unwrap_or_default()) {
        return Err("it is not newer than the catalog built into hi.ai".into());
    }
    let path = fetched_catalog();
    let tmp = path.with_extension("json.part");
    fs::create_dir_all(path.parent().unwrap_or(Path::new("."))).map_err(|e| e.to_string())?;
    fs::write(&tmp, &body).and_then(|_| fs::rename(&tmp, &path)).map_err(|e| e.to_string())
}

/// once a day while hi.ai runs, and only when both variables are set
pub async fn refresh_catalog_daily() {
    let (Ok(url), Ok(key)) = (std::env::var("HI_AI_CATALOG_URL"), std::env::var("HI_AI_CATALOG_KEY")) else { return };
    loop {
        match fetch_catalog(&url, &key).await {
            Ok(()) => eprintln!("hi.ai: catalog from {url} verified and kept"),
            Err(e) => eprintln!("hi.ai: catalog from {url} not used: {e}"),
        }
        tokio::time::sleep(Duration::from_secs(86_400)).await;
    }
}

fn chat_models(cat: &Value) -> Vec<Value> {
    cat["local_chat"]["models"].as_array().cloned().unwrap_or_default()
}

/// Three picks for a computer with this much memory (whole decimal GB, Atomic Agent's measure): fast is the smallest
/// that runs comfortably, balanced the best ranked one up to an 8 GB download (Atomic Agent's first-run rule), quality
/// the biggest that runs comfortably. With nothing comfortable, the smallest that runs at all, for all three.
fn picks(models: &[Value], ram: f64) -> Option<[String; 3]> {
    let f = |m: &Value, k: &str| m[k].as_f64().unwrap_or(f64::MAX);
    let size = |a: &&Value, b: &&Value| f(a, "size_gb").total_cmp(&f(b, "size_gb"));
    let id = |m: &Value| m["id"].as_str().unwrap_or_default().to_string();
    let fits: Vec<&Value> = models.iter().filter(|m| f(m, "ram_gb") <= ram).collect();
    if fits.is_empty() {
        let m = models.iter().filter(|m| f(m, "min_ram_gb") <= ram).min_by(size)?;
        return Some([id(m), id(m), id(m)]);
    }
    let (fast, quality) = (fits.iter().copied().min_by(size)?, fits.iter().copied().max_by(size)?);
    let small = || fits.iter().copied().filter(|m| f(m, "size_gb") <= BALANCED_MAX_GB);
    let balanced = small().filter(|m| m["rank"].is_number()).min_by(|a, b| f(a, "rank").total_cmp(&f(b, "rank"))).or_else(|| small().max_by(size)).unwrap_or(fast);
    Some([id(fast), id(balanced), id(quality)])
}

fn fit(m: &Value, ram: f64) -> &'static str {
    let f = |k: &str| m[k].as_f64().unwrap_or(f64::MAX);
    if f("ram_gb") <= ram {
        "fits"
    } else if f("min_ram_gb") <= ram {
        "tight"
    } else {
        "over"
    }
}

/// what was set up before: the server, the model file, its id and what was measured here
fn saved() -> Value {
    fs::read(home().join("local.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_else(|| json!({}))
}

/// Setup's model cards: the three picks for this computer with their sources, which one runs, what was measured here
pub fn local_picks() -> Value {
    let cat = catalog();
    let models = chat_models(&cat);
    let ram = setup::memory_bytes().map(|b| (b / 1e9).floor());
    let s = saved();
    let in_use = s["id"].as_str().or(s["model"].as_str().map(|_| OLD_NAME));
    let p = ram.and_then(|r| picks(&models, r));
    let mut cards: Vec<Value> = vec![];
    for (role, id) in ["fast", "balanced", "quality"].iter().zip(p.iter().flatten()) {
        if let Some(c) = cards.iter_mut().find(|c| c["id"] == id.as_str()) {
            if let Some(r) = c["roles"].as_array_mut() {
                r.push(json!(role));
            }
            continue;
        }
        let Some(mut m) = models.iter().find(|m| m["id"] == id.as_str()).cloned() else { continue };
        m["roles"] = json!([role]);
        m["fit"] = json!(fit(&m, ram.unwrap_or(0.0)));
        m["here"] = s["here"][id.as_str()].clone();
        cards.push(m);
    }
    // the list's memory figures do not follow the file size, so the cards go from least to most memory
    let need = |m: &Value| (m["ram_gb"].as_f64().unwrap_or(f64::MAX), m["size_gb"].as_f64().unwrap_or(f64::MAX));
    cards.sort_by(|a, b| need(a).partial_cmp(&need(b)).unwrap_or(std::cmp::Ordering::Equal));
    json!({"ram_gb": ram, "checked": cat["checked"], "picked_from": cat["local_chat"]["picked_from"], "recommended": p.as_ref().map(|p| &p[1]),
        "in_use": in_use, "picks": cards})
}

pub async fn picks_route(State(app): State<Arc<App>>, headers: HeaderMap) -> Response {
    if let Err(r) = board::guard_read(&app, &headers) {
        return r.into_response();
    }
    Json(tokio::task::spawn_blocking(local_picks).await.unwrap_or_default()).into_response()
}

/// One short answer: tokens a second as llama-server times them, and the server's peak memory so far.
async fn measure() -> Result<Value, String> {
    let ask = json!({"messages": [{"role": "user", "content": "Write three short sentences about rivers."}], "max_tokens": 64});
    let r: Value =
        http()?.post(format!("{}/chat/completions", base())).json(&ask).timeout(Duration::from_secs(300)).send().await.map_err(|e| e.to_string())?.json().await.map_err(|e| e.to_string())?;
    let tok_s = r["timings"]["predicted_per_second"].as_f64().ok_or("the model server gave no timings")?;
    let pid = SERVER.lock().unwrap().as_ref().map(Child::id);
    let peak = pid.and_then(|p| fs::read_to_string(format!("/proc/{p}/status")).ok()).as_deref().and_then(crate::voice::hwm_kb);
    Ok(json!({"tok_s": (tok_s * 10.0).round() / 10.0, "ram_gb": peak.map(|k| (k as f64 / 1048576.0 * 100.0).round() / 100.0)}))
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

fn sha256_file(p: &Path) -> Result<String, String> {
    use std::io::Read;
    let mut f = fs::File::open(p).map_err(|e| e.to_string())?;
    let (mut ctx, mut buf) = (ring::digest::Context::new(&ring::digest::SHA256), vec![0u8; 1 << 20]);
    loop {
        let n = f.read(&mut buf).map_err(|e| e.to_string())?;
        if n == 0 {
            return Ok(hex(ctx.finish().as_ref()));
        }
        ctx.update(&buf[..n]);
    }
}

pub(crate) fn http() -> Result<reqwest::Client, String> {
    reqwest::Client::builder().user_agent(UA).connect_timeout(Duration::from_secs(20)).build().map_err(|e| e.to_string())
}

pub(crate) async fn get_json(http: &reqwest::Client, url: &str) -> Result<Value, String> {
    let r = http.get(url).send().await.map_err(|e| format!("{url} does not answer: {e}"))?;
    r.error_for_status().map_err(|e| e.to_string())?.json::<Value>().await.map_err(|e| e.to_string())
}

/// downloads into a .part file, checks the sha256, then renames; a file already there with the right sum is kept
pub(crate) async fn fetch(job: &Job, http: &reqwest::Client, url: &str, to: &Path, sha: &str, what: &str) -> Result<(), String> {
    let have = to.to_path_buf();
    if to.is_file() && tokio::task::spawn_blocking(move || sha256_file(&have)).await.map_err(|e| e.to_string())?? == sha {
        job.say(format!("{what}: already here and checked."));
        return Ok(());
    }
    let part = to.with_extension("part");
    let mut r = http.get(url).send().await.map_err(|e| format!("{what} could not be downloaded: {e}"))?;
    if !r.status().is_success() {
        return Err(format!("{what} could not be downloaded: {}", r.status()));
    }
    job.update(|p| (p.step, p.done, p.total) = (format!("Downloading {what}"), 0, r.content_length().unwrap_or(0)));
    let mut f = tokio::fs::File::create(&part).await.map_err(|e| e.to_string())?;
    let mut ctx = ring::digest::Context::new(&ring::digest::SHA256);
    while let Some(c) = r.chunk().await.map_err(|e| format!("{what}: the download broke off ({e}). Press the button again to start it over."))? {
        ctx.update(&c);
        f.write_all(&c).await.map_err(|e| e.to_string())?;
        job.update(|p| p.done += c.len() as u64);
    }
    f.flush().await.map_err(|e| e.to_string())?;
    drop(f);
    if hex(ctx.finish().as_ref()) != sha {
        let _ = fs::remove_file(&part);
        return Err(format!("{what} did not match its published checksum, so it was thrown away."));
    }
    fs::rename(&part, to).map_err(|e| e.to_string())?;
    job.say(format!("{what}: downloaded and checked."));
    Ok(())
}

/// unpacks a .tar.gz or .tar.bz2 (tar finds out which) into a folder
pub(crate) fn unpack(archive: &Path, into: &Path) -> Result<(), String> {
    fs::create_dir_all(into).map_err(|e| e.to_string())?;
    let ok = Command::new("tar").arg("-xf").arg(archive).arg("-C").arg(into).status().is_ok_and(|s| s.success());
    ok.then_some(()).ok_or_else(|| format!("{} could not be unpacked (tar; a .bz2 also needs bzip2).", archive.display()))
}

pub(crate) fn find_file(dir: &Path, name: &str, depth: u8) -> Option<PathBuf> {
    for e in fs::read_dir(dir).ok()?.flatten() {
        let p = e.path();
        if p.is_file() && p.file_name().is_some_and(|n| n == name) {
            return Some(p);
        }
        if p.is_dir() && depth > 0 {
            if let Some(s) = find_file(&p, name, depth - 1) {
                return Some(s);
            }
        }
    }
    None
}

async fn answers() -> bool {
    setup::models_at(&base(), None).await.is_ok()
}

/// starts llama-server on this computer only and waits until it answers; a server already answering is used
pub async fn start(server: &Path, model: &Path, name: &str) -> Result<(), String> {
    if answers().await {
        return Ok(());
    }
    let log = fs::File::create(home().join("server.log")).map_err(|e| e.to_string())?;
    let err = log.try_clone().map_err(|e| e.to_string())?;
    // its libraries sit next to it in the archive
    let libs = server.parent().unwrap_or(Path::new("."));
    // thinking off: on a processor Qwen 3.5 4B thought 400 tokens (22 s) without an answer, and Atomic Agent measured
    // up to 7,152 thinking tokens a step; without it the first answer took 0.7 s (14 Nov 2026)
    // shortcut: off for every model hi.ai runs itself; a budget per model is the upgrade once a graphics card runs them
    let child = Command::new(server)
        .args(["-m", &model.display().to_string(), "--alias", name, "--host", "127.0.0.1", "--port", &PORT.to_string(), "-c", "8192", "--reasoning-budget", "0"])
        .env("LD_LIBRARY_PATH", libs)
        .stdin(Stdio::null())
        .stdout(log)
        .stderr(err)
        .spawn()
        .map_err(|e| format!("the model server did not start: {e}"))?;
    *SERVER.lock().unwrap() = Some(child);
    let t = std::time::Instant::now();
    while t.elapsed() < START_WAIT {
        if answers().await {
            return Ok(());
        }
        if let Some(Ok(Some(s))) = SERVER.lock().unwrap().as_mut().map(Child::try_wait) {
            return Err(format!("the model server stopped ({s}); its log is {}", home().join("server.log").display()));
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
    Err("the model server did not answer within 3 minutes.".into())
}

/// with hi.ai: the server it started stops too
pub fn stop() {
    if let Some(mut c) = SERVER.lock().unwrap().take() {
        let _ = c.kill();
        let _ = c.wait();
    }
}

/// at hi.ai's start: the small model comes back when it was set up before
pub async fn start_if_set() {
    let v = saved();
    if let (Some(s), Some(m)) = (v["server"].as_str(), v["model"].as_str()) {
        if let Err(e) = start(Path::new(s), Path::new(m), v["id"].as_str().unwrap_or(OLD_NAME)).await {
            eprintln!("hi.ai: the small model did not start: {e}");
        }
    }
}

async fn set_up(config: PathBuf, id: String) -> Result<(), String> {
    let cat = catalog();
    let m = chat_models(&cat).into_iter().find(|m| m["id"] == id.as_str()).ok_or("That model is not in hi.ai's list.")?;
    let txt = |k: &str| m[k].as_str().unwrap_or_default().to_string();
    let (repo, file, label) = (txt("repo"), txt("file"), txt("name"));
    let suffix = build_suffix(std::env::consts::OS, std::env::consts::ARCH).ok_or("There is no ready build of the model server for this system yet.")?;
    let http = http()?;
    let dir = home();
    fs::create_dir_all(&dir).map_err(|e| format!("cannot make {}: {e}", dir.display()))?;

    SMALL.update(|p| p.step = "Looking up the newest llama.cpp build".into());
    let rel = get_json(&http, "https://api.github.com/repos/ggml-org/llama.cpp/releases?per_page=10").await?;
    let (name, url, sha) = pick_asset(&rel, "llama-", suffix).ok_or("No llama.cpp build for this system in its newest releases.")?;
    let tgz = dir.join(&name);
    fetch(&SMALL, &http, &url, &tgz, &sha, "the model server (llama.cpp)").await?;
    let unpacked = dir.join(name.trim_end_matches(".tar.gz"));
    if find_file(&unpacked, "llama-server", 3).is_none() {
        unpack(&tgz, &unpacked)?;
    }
    let server = find_file(&unpacked, "llama-server", 3).ok_or("The llama.cpp archive has no llama-server.")?;

    SMALL.update(|p| p.step = "Looking up the model".into());
    let tree = get_json(&http, &format!("https://huggingface.co/api/models/{repo}/tree/main")).await?;
    let msha = pick_model(&tree, &file).ok_or("The model is not listed in its repository any more.")?;
    let model = dir.join(&file);
    fetch(&SMALL, &http, &format!("https://huggingface.co/{repo}/resolve/main/{file}"), &model, &msha, &format!("the model ({label})")).await?;

    SMALL.update(|p| (p.step, p.done, p.total) = ("Starting the model".into(), 0, 0));
    let mut s = saved();
    // another model: the server hi.ai started stops first
    // shortcut: a server on this port that hi.ai did not start keeps its model; the earlier model file stays on disk
    if s["model"].as_str().is_some_and(|m| Path::new(m) != model) {
        stop();
    }
    (s["server"], s["model"], s["port"], s["id"]) = (json!(server), json!(model), json!(PORT), json!(id));
    let write = |s: &Value| fs::write(dir.join("local.json"), s.to_string()).map_err(|e| e.to_string());
    write(&s)?;
    start(&server, &model, &id).await?;
    SMALL.update(|p| p.step = "Measuring it on this computer".into());
    match measure().await {
        Ok(h) => {
            s["here"][id.as_str()] = h;
            write(&s)?;
        }
        Err(e) => SMALL.say(format!("Measuring did not work: {e}")),
    }
    let (added, writer) = setup::add_model_server(&config, AGENT, &base(), &id, &id, None)?;
    SMALL.say(format!("Ready: {added} runs on this computer{}.", if writer { " and writes your prompts" } else { "" }));
    Ok(())
}

/// the Setup button: starts the download and setup once; the page follows it on small-model.json
/// the body may name a model from the catalog; without one, the balanced pick for this computer
pub async fn begin(State(app): State<Arc<App>>, headers: HeaderMap, body: axum::body::Bytes) -> Response {
    if let Err(r) = board::guard(&app, &headers) {
        return r.into_response();
    }
    let asked = serde_json::from_slice::<Value>(&body).ok().and_then(|v| v["id"].as_str().map(String::from));
    let Some(id) = asked.or_else(|| local_picks()["recommended"].as_str().map(String::from)) else {
        return (StatusCode::BAD_REQUEST, Json(json!({"error": "This computer has too little memory for a local model. A cloud offer works instead."}))).into_response();
    };
    (StatusCode::ACCEPTED, Json(SMALL.begin(set_up(app.files.config.clone(), id)))).into_response()
}

pub async fn state(State(app): State<Arc<App>>, headers: HeaderMap) -> Response {
    if let Err(r) = board::guard_read(&app, &headers) {
        return r.into_response();
    }
    let mut v = serde_json::to_value(SMALL.snapshot()).unwrap_or_default();
    v["set_up"] = json!(home().join("local.json").is_file());
    v["answers"] = json!(answers().await);
    Json(v).into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_cpu_build_and_the_model_sum_are_picked_from_real_listings() {
        // shapes as GitHub and Hugging Face answered on 14 Nov 2026
        let rel = json!([
            {"tag_name": "v1.0.0", "assets": [{"name": "nightly-tag.txt", "browser_download_url": "u0", "digest": "sha256:00"}]},
            {"tag_name": "b12375", "assets": [
                {"name": "cudart-llama-b12375-bin-ubuntu-cuda-12.8-x64.tar.gz", "browser_download_url": "u1", "digest": "sha256:11"},
                {"name": "llama-b12375-bin-ubuntu-vulkan-x64.tar.gz", "browser_download_url": "u2", "digest": "sha256:22"},
                {"name": "llama-b12375-bin-ubuntu-x64.tar.gz", "browser_download_url": "u3", "digest": "sha256:33"}]}
        ]);
        assert_eq!(pick_asset(&rel, "llama-", build_suffix("linux", "x86_64").unwrap()), Some(("llama-b12375-bin-ubuntu-x64.tar.gz".into(), "u3".into(), "33".into())));
        assert_eq!(pick_asset(&rel, "llama-", build_suffix("macos", "aarch64").unwrap()), None);
        assert_eq!(build_suffix("windows", "x86_64"), None);
        let tree = json!([{"path": "README.md"}, {"path": "Qwen3.5-4B-Q4_K_M.gguf", "size": 2740937888u64, "lfs": {"oid": "061b54da"}}]);
        assert_eq!(pick_model(&tree, "Qwen3.5-4B-Q4_K_M.gguf").as_deref(), Some("061b54da"));
    }

    #[test]
    fn the_picks_follow_the_memory_and_every_model_names_its_source() {
        let cat = catalog();
        let models = chat_models(&cat);
        assert!(models.len() >= 5 && cat["checked"].is_string());
        for m in &models {
            for k in ["id", "name", "repo", "file", "licence", "source", "checked"] {
                assert!(m[k].as_str().is_some_and(|v| !v.is_empty()), "{k} missing in {m}");
            }
            assert!(m["size_gb"].is_number() && m["ram_gb"].is_number() && m["min_ram_gb"].is_number());
        }
        let p = |ram| picks(&models, ram).map(|p| p.map(|s| s.to_string()));
        // a 16 GB desktop and an 8 GB laptop get different picks; a 3 GB one gets none
        assert_eq!(p(16.0), Some(["qwen-3.5-2b".into(), "qwen-3.5-9b".into(), "gemma-4-12b".into()]));
        assert_eq!(p(8.0), Some(["qwen-3.5-2b".into(), "qwen-3.5-4b".into(), "gemma-4-e4b".into()]));
        assert_eq!(p(4.0), Some(["qwen-3.5-2b".into(), "qwen-3.5-2b".into(), "qwen-3.5-2b".into()]));
        assert_eq!(p(3.0), None);
        // a big machine: balanced stays under the 8 GB first download, quality is the biggest
        assert_eq!(p(64.0).map(|p| [p[1].clone(), p[2].clone()]), Some(["qwen-3.5-9b".into(), "qwen-3.6-35b-a3b".into()]));
        assert_eq!(fit(&models[0], 4.0), "tight");
    }

    #[test]
    fn a_file_sum_is_sha256() {
        let d = crate::agent::tests::tmp("local-sum");
        fs::write(d.join("a"), "abc").unwrap();
        assert_eq!(sha256_file(&d.join("a")).unwrap(), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
        let _ = fs::remove_dir_all(d);
    }

    #[test]
    fn a_fetched_catalog_needs_its_signature_and_a_later_date() {
        use ring::signature::{Ed25519KeyPair, KeyPair};
        let pk8 = Ed25519KeyPair::generate_pkcs8(&ring::rand::SystemRandom::new()).unwrap();
        let kp = Ed25519KeyPair::from_pkcs8(pk8.as_ref()).unwrap();
        let hex = |b: &[u8]| b.iter().map(|x| format!("{x:02x}")).collect::<String>();
        let key = hex(kp.public_key().as_ref());
        let body = br#"{"checked":"2099-01-01"}"#;
        let sig = hex(kp.sign(body).as_ref());
        assert!(verified(body, &sig, &key));
        assert!(!verified(br#"{"checked":"2099-01-02"}"#, &sig, &key), "changed bytes");
        assert!(!verified(body, &sig, &hex(&[7; 32])), "another key");
        assert!(!verified(body, "zz", &key) && unhex("abc").is_none());
        let built_in: Value = serde_json::from_str(CATALOG).unwrap();
        let mut f = built_in.clone();
        f["checked"] = json!("2099-01-01");
        assert!(newer(&f, &built_in) && !newer(&built_in, &built_in));
        f["cloud"] = json!(null);
        assert!(!newer(&f, &built_in), "a catalog without offers is not taken");
    }
}
