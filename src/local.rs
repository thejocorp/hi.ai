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
    collections::HashMap,
    fs,
    future::Future,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{Arc, Mutex, OnceLock},
    time::{Duration, Instant},
};
use tokio::io::AsyncWriteExt;

/// the models hi.ai offers and where each fact comes from; the binary carries it, so it works offline
const CATALOG: &str = include_str!("../data/catalog.json");
/// Atomic Agent's ceiling for a first download: a first run should reach a working model soon, not the best one
const BALANCED_MAX_GB: f64 = 8.0;
/// S68 ran Qwen3 1.7B under this name; a local.json from then has no id
const OLD_NAME: &str = "qwen3-1.7b";
const CHAT_PORT: u16 = 8093;
const CODE_PORT: u16 = 8094;
const EMBED_PORT: u16 = 8095;
const AGENT: &str = "local";
const CODE_AGENT: &str = "local-code";
const CHAT_WINDOW: u64 = 8192;
/// Claude Code needs at least CLAUDE_MIN_WINDOW in src/board.rs; smaller windows compact before the first answer.
const CODE_WINDOW: u64 = board::CLAUDE_MIN_WINDOW;
const UA: &str = "hi.ai (model setup)";
pub(crate) const START_WAIT: Duration = Duration::from_secs(180);
const POLL_WAIT: Duration = if cfg!(test) { Duration::from_millis(20) } else { Duration::from_millis(500) };
const IDLE_TICK: Duration = if cfg!(test) { Duration::from_millis(30) } else { Duration::from_secs(30) };
const IDLE_STOP: Duration = if cfg!(test) { Duration::from_millis(150) } else { Duration::from_secs(600) };

/// Estimated extra RAM on top of the model file for KV cache and runtime: 2.0 GB at the 8,192-token chat window,
/// 6.0 GB at 32,768 (a 24B dense model at 32k needs about 5.4 GB for the window). Fails safe above measured figures.
/// shortcut: a flat allowance, upgrade if the catalog adds per-model window memory figures
const CHAT_CTX_GB: f64 = 2.0;
// a dense 24B model at 32k needs about 5.4 GB for the window by one estimate, plus buffers: 7.0 fails safe
const CODE_CTX_GB: f64 = 7.0;
const RAM_HEADROOM_GB: f64 = 1.0;
const DISK_HEADROOM_BYTES: u64 = 1_073_741_824;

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

struct Running {
    child: Child,
    port: u16,
    last_used: Instant,
}

#[derive(Default)]
struct Registry {
    servers: HashMap<String, Running>,
    /// terminals that were given a server's address directly: hi.ai never sees their requests, so the server stays
    /// up while one is open
    leases: HashMap<String, usize>,
}

/// held by an open terminal that got a server's address; dropping it starts the idle time
pub(crate) struct Lease {
    reg: Arc<Mutex<Registry>>,
    job: String,
}

impl Drop for Lease {
    fn drop(&mut self) {
        let mut g = self.reg.lock().unwrap();
        if let Some(n) = g.leases.get_mut(&self.job) {
            *n = n.saturating_sub(1);
            if *n == 0 {
                g.leases.remove(&self.job);
            }
        }
        if let Some(r) = g.servers.get_mut(&self.job) {
            r.last_used = r.last_used.max(Instant::now());
        }
    }
}

fn lease_in(reg: &Arc<Mutex<Registry>>, job: &str) -> Lease {
    *reg.lock().unwrap().leases.entry(job.to_string()).or_insert(0) += 1;
    Lease { reg: reg.clone(), job: job.to_string() }
}

/// a lease on hi.ai's own server at this address; None for any other address
pub(crate) fn lease_for_endpoint(base: &str) -> Option<Lease> {
    job_for_endpoint(base).map(|job| lease_in(registry(), job))
}

static SMALL: Job = Job::new();
static CODE: Job = Job::new();
static REGISTRY: OnceLock<Arc<Mutex<Registry>>> = OnceLock::new();
static ENSURE_LOCK: OnceLock<tokio::sync::Mutex<()>> = OnceLock::new();
static SETUP_LOCK: OnceLock<tokio::sync::Mutex<()>> = OnceLock::new();
static WATCHER: OnceLock<()> = OnceLock::new();

fn registry() -> &'static Arc<Mutex<Registry>> {
    REGISTRY.get_or_init(|| Arc::new(Mutex::new(Registry::default())))
}

fn ensure_lock() -> &'static tokio::sync::Mutex<()> {
    ENSURE_LOCK.get_or_init(|| tokio::sync::Mutex::new(()))
}

fn setup_lock() -> &'static tokio::sync::Mutex<()> {
    SETUP_LOCK.get_or_init(|| tokio::sync::Mutex::new(()))
}

fn home() -> PathBuf {
    crate::desktop::data_home().join("hi.ai/local")
}

fn job_state(job: &str) -> Result<&'static Job, String> {
    match job {
        "chat" => Ok(&SMALL),
        "code" => Ok(&CODE),
        _ => Err(format!("Unknown local model job '{job}'.")),
    }
}

fn job_agent(job: &str) -> Result<&'static str, String> {
    match job {
        "chat" => Ok(AGENT),
        "code" => Ok(CODE_AGENT),
        _ => Err(format!("Unknown local model job '{job}'.")),
    }
}

fn job_port(job: &str) -> Result<u16, String> {
    match job {
        "chat" => Ok(CHAT_PORT),
        "code" => Ok(CODE_PORT),
        "embed" => Ok(EMBED_PORT),
        _ => Err(format!("Unknown local model job '{job}'.")),
    }
}

fn root_for(port: u16) -> String {
    format!("http://127.0.0.1:{port}")
}

fn base_for(port: u16) -> String {
    format!("http://127.0.0.1:{port}/v1")
}

pub(crate) fn job_for_endpoint(base: &str) -> Option<&'static str> {
    let b = base.trim_end_matches('/');
    if b == base_for(CHAT_PORT) || b == root_for(CHAT_PORT) {
        Some("chat")
    } else if b == base_for(CODE_PORT) || b == root_for(CODE_PORT) {
        Some("code")
    } else if b == base_for(EMBED_PORT) || b == root_for(EMBED_PORT) {
        Some("embed")
    } else {
        None
    }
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

/// the newest release with an asset named prefix...suffix: (file name, address, sha256, optional size in bytes)
fn pick_asset_info(releases: &Value, prefix: &str, suffix: &str) -> Option<(String, String, String, Option<u64>)> {
    releases.as_array()?.iter().find_map(|r| {
        let a = r["assets"].as_array()?.iter().find(|a| a["name"].as_str().is_some_and(|n| n.starts_with(prefix) && n.ends_with(suffix)))?;
        Some((a["name"].as_str()?.to_string(), a["browser_download_url"].as_str()?.to_string(), a["digest"].as_str()?.strip_prefix("sha256:")?.to_string(), a["size"].as_u64()))
    })
}

/// the newest release with an asset named prefix...suffix: (file name, address, sha256 GitHub lists for it)
pub(crate) fn pick_asset(releases: &Value, prefix: &str, suffix: &str) -> Option<(String, String, String)> {
    pick_asset_info(releases, prefix, suffix).map(|(n, u, s, _)| (n, u, s))
}

/// the model file's (sha256, optional size in bytes) from the repository's file list
fn pick_model_info(tree: &Value, file: &str) -> Option<(String, Option<u64>)> {
    let entry = tree.as_array()?.iter().find(|f| f["path"] == file)?;
    let oid = entry["lfs"]["oid"].as_str()?.to_string();
    Some((oid, entry["size"].as_u64()))
}

/// the catalog hi.ai uses: the one built in, or a fetched copy once its signature verified and it is newer (S73e)
pub(crate) fn catalog() -> Value {
    catalog_at(&fetched_catalog())
}

fn catalog_at(fetched: &Path) -> Value {
    let built_in: Value = serde_json::from_str(CATALOG).unwrap_or_default();
    match fs::read(fetched).ok().and_then(|b| serde_json::from_slice::<Value>(&b).ok()) {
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
async fn fetch_catalog(url: &str, key: &str, path: &Path) -> Result<(), String> {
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
    let tmp = path.with_extension("json.part");
    fs::create_dir_all(path.parent().unwrap_or(Path::new("."))).map_err(|e| e.to_string())?;
    fs::write(&tmp, &body).and_then(|_| fs::rename(&tmp, path)).map_err(|e| e.to_string())
}

/// once a day while hi.ai runs, and only when both variables are set
pub async fn refresh_catalog_daily() {
    let (Ok(url), Ok(key)) = (std::env::var("HI_AI_CATALOG_URL"), std::env::var("HI_AI_CATALOG_KEY")) else { return };
    loop {
        match fetch_catalog(&url, &key, &fetched_catalog()).await {
            Ok(()) => eprintln!("hi.ai: catalog from {url} verified and kept"),
            Err(e) => eprintln!("hi.ai: catalog from {url} not used: {e}"),
        }
        tokio::time::sleep(Duration::from_secs(86_400)).await;
    }
}

fn catalog_models(cat: &Value, job: &str) -> Vec<Value> {
    let key = match job {
        "code" => "local_code",
        _ => "local_chat",
    };
    cat[key]["models"].as_array().cloned().unwrap_or_default()
}

/// Three picks for a computer with this much memory (whole decimal GB, Atomic Agent's measure): fast is the smallest
/// that runs comfortably, balanced the best ranked one up to an 8 GB download (Atomic Agent's first-run rule), quality
/// the biggest that runs comfortably. With nothing comfortable, the smallest that runs at all, for all three.
#[cfg(test)]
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

/// S73b: the brain's embedding model: the base one, the small one on a computer under 4 GB; the multilingual one is
/// the person's pick for notes in other languages
pub(crate) fn embed_pick(ram: Option<f64>) -> &'static str {
    if ram.is_some_and(|r| r < 4.0) {
        "bge-small-en-v1.5"
    } else {
        "bge-base-en-v1.5"
    }
}

#[cfg(test)]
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

fn round1(x: f64) -> f64 {
    (x * 10.0).round() / 10.0
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Runs {
    Processor,
    Over,
}

impl Runs {
    fn as_str(self) -> &'static str {
        match self {
            Runs::Processor => "processor",
            Runs::Over => "over",
        }
    }

    fn fits(self) -> bool {
        matches!(self, Runs::Processor)
    }
}

// shortcut: processor build only, no graphics offload; a graphics build with offload is a later slice, then the graphics fit returns
fn runs_on(need_gb: f64, free_ram: f64) -> Runs {
    let usable_ram = (free_ram - RAM_HEADROOM_GB).max(0.0);
    if need_gb <= usable_ram {
        Runs::Processor
    } else {
        Runs::Over
    }
}

fn role_picks(models: &[&Value]) -> Option<[String; 3]> {
    let f = |m: &Value, k: &str| m[k].as_f64().unwrap_or(f64::MAX);
    let size = |a: &&Value, b: &&Value| f(a, "size_gb").total_cmp(&f(b, "size_gb"));
    let id = |m: &Value| m["id"].as_str().unwrap_or_default().to_string();
    let (fast, quality) = (models.iter().copied().min_by(size)?, models.iter().copied().max_by(size)?);
    let small = || models.iter().copied().filter(|m| f(m, "size_gb") <= BALANCED_MAX_GB);
    let balanced = small().filter(|m| m["rank"].is_number()).min_by(|a, b| f(a, "rank").total_cmp(&f(b, "rank"))).or_else(|| small().max_by(size)).unwrap_or(fast);
    Some([id(fast), id(balanced), id(quality)])
}

struct FitPick {
    id: String,
    roles: Vec<&'static str>,
    runs: Runs,
    need_gb: f64,
}

/// Picks chat models using measured free RAM only: when free RAM cannot be read, nothing is recommended or picked.
fn chat_fit_picks(models: &[Value], free_ram: Option<f64>) -> (Option<String>, Vec<FitPick>) {
    let Some(fr) = free_ram else {
        return (None, vec![]);
    };
    let need_of = |m: &Value| m["size_gb"].as_f64().map(|s| s + CHAT_CTX_GB).unwrap_or(f64::MAX);
    let evaluated: Vec<(&Value, f64, Runs)> = models
        .iter()
        .map(|m| {
            let need = need_of(m);
            (m, need, runs_on(need, fr))
        })
        .collect();
    let ok_models: Vec<&Value> = evaluated.iter().filter(|(_, _, r)| r.fits()).map(|(m, _, _)| *m).collect();
    let Some(roles) = role_picks(&ok_models) else {
        return (None, vec![]);
    };
    let recommended = Some(roles[1].clone());
    let mut cards: Vec<FitPick> = vec![];
    for (role, id) in ["fast", "balanced", "quality"].iter().zip(roles.iter()) {
        if let Some(c) = cards.iter_mut().find(|c| c.id == *id) {
            c.roles.push(role);
            continue;
        }
        if let Some((_, need, r)) = evaluated.iter().find(|(m, _, _)| m["id"] == id.as_str()) {
            cards.push(FitPick { id: id.clone(), roles: vec![role], runs: *r, need_gb: *need });
        }
    }
    (recommended, cards)
}

fn code_fit_pick(models: &[Value], free_ram: Option<f64>) -> Option<String> {
    let fr = free_ram?;
    models
        .iter()
        .filter(|m| {
            let need = m["size_gb"].as_f64().map(|s| s + CODE_CTX_GB).unwrap_or(f64::MAX);
            runs_on(need, fr).fits()
        })
        .max_by(|a, b| a["size_gb"].as_f64().unwrap_or(0.0).total_cmp(&b["size_gb"].as_f64().unwrap_or(0.0)))
        .and_then(|m| m["id"].as_str().map(String::from))
}

fn rss_kb(status: &str) -> Option<u64> {
    status.lines().find_map(|l| l.strip_prefix("VmRSS:"))?.split_whitespace().next()?.parse().ok()
}

fn running_rss_bytes() -> f64 {
    let pids: Vec<u32> = {
        let mut g = registry().lock().unwrap();
        g.servers.retain(|_, r| matches!(r.child.try_wait(), Ok(None)));
        g.servers.values().map(|r| r.child.id()).collect()
    };
    pids.into_iter().filter_map(|p| fs::read_to_string(format!("/proc/{p}/status")).ok()).filter_map(|s| rss_kb(&s)).map(|k| k as f64 * 1024.0).sum()
}

/// what was set up before: the server, the model file, its id and what was measured here
fn saved_at(path: &Path) -> Value {
    fs::read(path).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_else(|| json!({}))
}

fn saved() -> Value {
    saved_at(&home().join("local.json"))
}

#[cfg(any(unix, test))]
fn parse_df_avail_bytes(out: &str) -> Option<u64> {
    for line in out.lines().skip(1) {
        let cols: Vec<&str> = line.split_whitespace().collect();
        if let Some(pct) = cols.iter().position(|c| c.ends_with('%')) {
            if let Some(avail_kb) = pct.checked_sub(1).and_then(|i| cols.get(i)).and_then(|s| s.parse::<u64>().ok()) {
                return avail_kb.checked_mul(1024);
            }
        }
    }
    None
}

#[cfg(unix)]
fn free_disk_bytes(dir: &Path) -> Option<u64> {
    let mut probe = dir.to_path_buf();
    while !probe.exists() {
        if !probe.pop() {
            break;
        }
    }
    let mut c = Command::new("df");
    c.arg("-Pk").arg(probe).stdin(Stdio::null()).stderr(Stdio::null());
    let out = crate::setup::output_within(c, 5)?;
    out.status.success().then(|| parse_df_avail_bytes(&String::from_utf8_lossy(&out.stdout)))?
}

#[cfg(not(unix))]
fn free_disk_bytes(_dir: &Path) -> Option<u64> {
    None
}

fn check_disk_fit(bytes: u64, free: Option<u64>, what: &str) -> Result<Option<String>, String> {
    let Some(avail) = free else {
        return Ok(Some(format!("Free disk space cannot be read here; continuing to download {what}.")));
    };
    let need = bytes.saturating_add(DISK_HEADROOM_BYTES);
    if avail < need {
        let to_gb = |b: u64| round1(b as f64 / 1_073_741_824.0);
        return Err(format!("Not enough free disk space for {what}: needs about {} GB ({} GB with 1 GB left free), {} GB is free here.", to_gb(bytes), to_gb(need), to_gb(avail)));
    }
    Ok(None)
}

/// Setup's model cards: the three picks for this computer with their sources, which one runs, what was measured here
pub fn local_picks() -> Value {
    let cat = catalog();
    let models = catalog_models(&cat, "chat");
    let ram = setup::memory_bytes().map(|b| (b / 1e9).floor());
    let hw = setup::hardware();
    let free_ram_gb = setup::free_memory_bytes().map(|b| {
        let sum = b + running_rss_bytes();
        let capped = setup::memory_bytes().map_or(sum, |tot| sum.min(tot));
        round1(capped / 1_073_741_824.0)
    });
    let best_gpu = hw["gpus"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|g| {
            let total = g["vram_gb"].as_f64();
            let free = g["free_vram_gb"].as_f64();
            let eff = free.or(total).filter(|&v| v > 0.0)?;
            Some((eff, total, free))
        })
        .max_by(|a, b| a.0.total_cmp(&b.0));
    let has_gpu = best_gpu.is_some();
    let vram_gb = best_gpu.and_then(|g| g.1);
    let free_vram_gb = best_gpu.and_then(|g| g.2);
    let free_disk_gb = free_disk_bytes(&home()).map(|b| round1(b as f64 / 1_073_741_824.0));

    let s = saved();
    let in_use = s["id"].as_str().or(s["model"].as_str().map(|_| OLD_NAME));
    let (recommended, chosen) = chat_fit_picks(&models, free_ram_gb);
    let mut cards: Vec<Value> = vec![];
    for pick in chosen {
        let Some(mut m) = models.iter().find(|m| m["id"] == pick.id.as_str()).cloned() else { continue };
        m["roles"] = json!(pick.roles);
        m["fit"] = json!(if pick.runs.fits() { "fits" } else { "over" });
        m["need_gb"] = json!(round1(pick.need_gb));
        m["runs_on"] = json!(pick.runs.as_str());
        m["here"] = s["here"][pick.id.as_str()].clone();
        cards.push(m);
    }
    // the list's memory figures do not follow the file size, so the cards go from least to most memory
    let sort_key = |m: &Value| (m["ram_gb"].as_f64().unwrap_or(f64::MAX), m["size_gb"].as_f64().unwrap_or(f64::MAX));
    cards.sort_by(|a, b| sort_key(a).partial_cmp(&sort_key(b)).unwrap_or(std::cmp::Ordering::Equal));
    let code_in_use = s["jobs"]["code"]["id"].as_str();
    let code = catalog_models(&cat, "code");
    let code_fit: Vec<Value> = code
        .iter()
        .cloned()
        .map(|mut m| {
            let need = m["size_gb"].as_f64().map(|s| s + CODE_CTX_GB).unwrap_or(f64::MAX);
            let runs = free_ram_gb.map(|fr| runs_on(need, fr));
            m["fit"] = match runs {
                Some(Runs::Processor) => json!("fits"),
                Some(Runs::Over) => json!("over"),
                None => json!("unknown"),
            };
            m["need_gb"] = json!(round1(need));
            m["runs_on"] = match runs {
                Some(r) => json!(r.as_str()),
                None => Value::Null,
            };
            if let Some(id) = m["id"].as_str() {
                m["here"] = s["here"][id].clone();
            }
            m
        })
        .collect();
    let code_rec = code_fit_pick(&code, free_ram_gb);
    json!({
        "ram_gb": ram,
        "free_ram_gb": free_ram_gb,
        "free_disk_gb": free_disk_gb,
        "has_gpu": has_gpu,
        "vram_gb": vram_gb,
        "free_vram_gb": free_vram_gb,
        "checked": cat["checked"],
        "picked_from": cat["local_chat"]["picked_from"],
        "recommended": recommended,
        "in_use": in_use,
        "picks": cards,
        "code": {"picked_from": cat["local_code"]["picked_from"], "memory": cat["local_code"]["memory"], "recommended": code_rec, "in_use": code_in_use, "models": code_fit},
        "embed": {"picked_from": cat["brain_embed"]["picked_from"], "recommended": embed_pick(ram), "models": cat["brain_embed"]["models"]}
    })
}

pub async fn picks_route(State(app): State<Arc<App>>, headers: HeaderMap) -> Response {
    if let Err(r) = board::guard_read(&app, &headers) {
        return r.into_response();
    }
    Json(tokio::task::spawn_blocking(local_picks).await.unwrap_or_default()).into_response()
}

/// One short answer: tokens a second as llama-server times them, and the server's peak memory so far.
async fn measure_in(reg: Arc<Mutex<Registry>>, job_name: &str, port: u16) -> Result<Value, String> {
    let ask = json!({"messages": [{"role": "user", "content": "Write three short sentences about rivers."}], "max_tokens": 64});
    let r: Value =
        http()?.post(format!("{}/chat/completions", base_for(port))).json(&ask).timeout(Duration::from_secs(300)).send().await.map_err(|e| e.to_string())?.json().await.map_err(|e| e.to_string())?;
    let tok_s = r["timings"]["predicted_per_second"].as_f64().ok_or("the model server gave no timings")?;
    let job_owned = job_name.to_string();
    let peak = tokio::task::spawn_blocking(move || {
        let pid = reg.lock().unwrap().servers.get(&job_owned).map(|r| r.child.id());
        pid.and_then(|p| fs::read_to_string(format!("/proc/{p}/status")).ok()).as_deref().and_then(crate::voice::hwm_kb)
    })
    .await
    .ok()
    .flatten();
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

pub(crate) async fn fetch(job: &Job, http: &reqwest::Client, url: &str, to: &Path, sha: &str, what: &str) -> Result<(), String> {
    fetch_sized(job, http, url, to, sha, None, what).await
}

/// downloads into a .part file, checks disk space and sha256, then renames; a file already there with the right sum is kept
async fn fetch_sized(job: &Job, http: &reqwest::Client, url: &str, to: &Path, sha: &str, expected_size: Option<u64>, what: &str) -> Result<(), String> {
    let have = to.to_path_buf();
    if to.is_file() && tokio::task::spawn_blocking(move || sha256_file(&have)).await.map_err(|e| e.to_string())?? == sha {
        job.say(format!("{what}: already here and checked."));
        return Ok(());
    }
    let ask_size = match expected_size {
        Some(n) => Some(n),
        None => http.head(url).send().await.ok().and_then(|r| r.content_length()),
    };
    let dir = to.parent().unwrap_or(Path::new(".")).to_path_buf();
    let free = tokio::task::spawn_blocking(move || free_disk_bytes(&dir)).await.ok().flatten();
    let mut warned_disk = false;
    if let Some(sz) = ask_size {
        if let Some(note) = check_disk_fit(sz, free, what)? {
            job.say(note);
            warned_disk = true;
        }
    }
    let part = to.with_extension("part");
    let mut r = http.get(url).send().await.map_err(|e| format!("{what} could not be downloaded: {e}"))?;
    if !r.status().is_success() {
        return Err(format!("{what} could not be downloaded: {}", r.status()));
    }
    if ask_size.is_none() {
        if let Some(sz) = r.content_length() {
            if let Some(note) = check_disk_fit(sz, free, what)? {
                job.say(note);
            }
        } else if !warned_disk && free.is_none() {
            job.say(format!("Free disk space cannot be read here; continuing to download {what}."));
        }
    }
    job.update(|p| (p.step, p.done, p.total) = (format!("Downloading {what}"), 0, r.content_length().or(ask_size).unwrap_or(0)));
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
        let _ = tokio::fs::remove_file(&part).await;
        return Err(format!("{what} did not match its published checksum, so it was thrown away."));
    }
    tokio::fs::rename(&part, to).await.map_err(|e| e.to_string())?;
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

#[derive(Clone)]
struct CmdSpec {
    program: PathBuf,
    args: Vec<String>,
    ld_path: Option<PathBuf>,
    log_path: PathBuf,
}

fn server_args(job: &str, model: &str, name: &str) -> Result<Vec<String>, String> {
    let port = job_port(job)?;
    let ctx = if job == "code" { CODE_WINDOW } else { CHAT_WINDOW };
    let mut args = vec!["-m".into(), model.to_string(), "--alias".into(), name.to_string(), "--host".into(), "127.0.0.1".into(), "--port".into(), port.to_string(), "-c".into(), ctx.to_string()];
    if job == "code" {
        args.extend(["-np".into(), "1".into(), "--jinja".into()]);
    } else {
        // thinking off: on a processor Qwen 3.5 4B thought 400 tokens (22 s) without an answer, and Atomic Agent measured
        // up to 7,152 thinking tokens a step; without it the first answer took 0.7 s (14 Nov 2026)
        // shortcut: off for chat models hi.ai runs itself; a budget per model is the upgrade once a graphics card runs them
        args.extend(["--reasoning-budget".into(), "0".into()]);
    }
    Ok(args)
}

fn cmd_spec_for(dir: &Path, job: &str, server: &Path, model: &Path, id: &str) -> Result<CmdSpec, String> {
    let libs = server.parent().unwrap_or(Path::new(".")).to_path_buf();
    let log_name = if job == "chat" { "server.log".to_string() } else { format!("server-{job}.log") };
    let args = server_args(job, &model.to_string_lossy(), id)?;
    Ok(CmdSpec { program: server.to_path_buf(), args, ld_path: Some(libs), log_path: dir.join(log_name) })
}

fn job_cmd_at(dir: &Path, job: &str) -> Result<CmdSpec, String> {
    let s = saved_at(&dir.join("local.json"));
    let entry = if job == "chat" && s["server"].is_string() { &s } else { &s["jobs"][job] };
    let server = entry["server"].as_str().filter(|v| !v.is_empty()).ok_or_else(|| format!("No local model server is set up for {job}."))?;
    let model = entry["model"].as_str().filter(|v| !v.is_empty()).ok_or_else(|| format!("No local model file is set up for {job}."))?;
    let id = entry["id"].as_str().unwrap_or(OLD_NAME);
    cmd_spec_for(dir, job, Path::new(server), Path::new(model), id)
}

fn job_cmd(job: &str) -> Result<CmdSpec, String> {
    job_cmd_at(&home(), job)
}

async fn answers_within(port: u16, limit: Duration) -> bool {
    if limit.is_zero() {
        return false;
    }
    tokio::time::timeout(limit.min(Duration::from_secs(2)), setup::models_at(&base_for(port), None)).await.is_ok_and(|r| r.is_ok())
}

async fn answers(port: u16) -> bool {
    answers_within(port, Duration::from_secs(2)).await
}

async fn port_in_use(port: u16) -> bool {
    let addr = std::net::SocketAddr::from(([127, 0, 0, 1], port));
    tokio::task::spawn_blocking(move || std::net::TcpStream::connect_timeout(&addr, Duration::from_millis(250)).is_ok()).await.unwrap_or(false)
}

/// parses llama.cpp GET /slots JSON; any processing slot or unreadable shape counts as busy
/// shortcut: if /slots does not answer or cannot be parsed, treat the server as busy so we never stop what we cannot read
fn slots_busy(v: &Value) -> bool {
    match v.as_array() {
        Some(slots) => slots.iter().any(|s| s["is_processing"].as_bool().unwrap_or(true)),
        None => true,
    }
}

async fn query_slots_busy(http: &reqwest::Client, port: u16) -> bool {
    let url = format!("http://127.0.0.1:{port}/slots");
    // shortcut: if /slots does not answer or cannot be parsed, treat the server as busy so we never stop what we cannot read
    let Ok(resp) = http.get(url).send().await else { return true };
    if !resp.status().is_success() {
        return true;
    }
    match resp.json::<Value>().await {
        Ok(v) => slots_busy(&v),
        Err(_) => true,
    }
}

fn touch_in(reg: &Arc<Mutex<Registry>>, job: &str, now: Instant) {
    let mut g = reg.lock().unwrap();
    if let Some(r) = g.servers.get_mut(job) {
        r.last_used = r.last_used.max(now);
    }
}

pub(crate) fn touch(job: &str) {
    touch_in(registry(), job, Instant::now());
}

async fn idle_tick_in(reg: &Arc<Mutex<Registry>>, http: &reqwest::Client, idle_stop: Duration, now: Instant) {
    let reg_prune = reg.clone();
    let entries: Vec<(String, u16)> = tokio::task::spawn_blocking(move || {
        let mut g = reg_prune.lock().unwrap();
        g.servers.retain(|_, r| matches!(r.child.try_wait(), Ok(None)));
        g.servers.iter().map(|(k, r)| (k.clone(), r.port)).collect()
    })
    .await
    .unwrap_or_default();

    let mut to_stop = vec![];
    for (job, port) in entries {
        let busy = query_slots_busy(http, port).await;
        {
            let mut g = reg.lock().unwrap();
            let Some(r) = g.servers.get(&job) else { continue };
            if r.port != port {
                continue;
            }
            let (last_used, leased) = (r.last_used, g.leases.get(&job).is_some_and(|n| *n > 0));
            if busy || leased {
                if let Some(r) = g.servers.get_mut(&job) {
                    r.last_used = r.last_used.max(now);
                }
            } else if now.saturating_duration_since(last_used) >= idle_stop {
                if let Some(removed) = g.servers.remove(&job) {
                    to_stop.push(removed.child);
                }
            }
        }
    }
    if !to_stop.is_empty() {
        let _ = tokio::task::spawn_blocking(move || {
            for mut c in to_stop {
                let _ = c.kill();
                let _ = c.wait();
            }
        })
        .await;
    }
}

async fn watch_idle() {
    let Ok(http) = reqwest::Client::builder().no_proxy().redirect(reqwest::redirect::Policy::none()).timeout(Duration::from_secs(2)).build() else {
        return;
    };
    let mut tick = tokio::time::interval(IDLE_TICK);
    tick.tick().await;
    loop {
        tick.tick().await;
        idle_tick_in(registry(), &http, IDLE_STOP, Instant::now()).await;
    }
}

fn start_watcher() {
    WATCHER.get_or_init(|| {
        tokio::spawn(watch_idle());
    });
}

fn has_live_child(reg: &Arc<Mutex<Registry>>, job: &str) -> bool {
    let mut g = reg.lock().unwrap();
    let dead = g.servers.get_mut(job).is_some_and(|r| !matches!(r.child.try_wait(), Ok(None)));
    if dead {
        g.servers.remove(job);
    }
    g.servers.contains_key(job)
}

async fn ensure_in(
    reg: Arc<Mutex<Registry>>,
    lock: &tokio::sync::Mutex<()>,
    job: &str,
    port: u16,
    wait: Duration,
    load_cmd: impl FnOnce() -> Result<CmdSpec, String> + Send + 'static,
) -> Result<String, String> {
    let cap = wait.min(START_WAIT);
    let deadline = Instant::now() + cap;
    let _guard = tokio::time::timeout_at(tokio::time::Instant::from_std(deadline), lock.lock()).await.map_err(|_| "the model is starting, try again".to_string())?;
    let base = base_for(port);

    let reg_live = reg.clone();
    let job_live = job.to_string();
    let live = tokio::task::spawn_blocking(move || has_live_child(&reg_live, &job_live)).await.map_err(|e| e.to_string())?;

    let mut log_path: Option<PathBuf> = None;
    if !live {
        if port_in_use(port).await {
            return Err(format!("A model server is already running on port {port}. hi.ai did not start it and does not use it."));
        }
        let spec = tokio::task::spawn_blocking(load_cmd).await.map_err(|e| e.to_string())??;
        log_path = Some(spec.log_path.clone());
        let child = tokio::task::spawn_blocking(move || -> Result<Child, String> {
            if let Some(p) = spec.log_path.parent() {
                fs::create_dir_all(p).map_err(|e| e.to_string())?;
            }
            let log = fs::File::create(&spec.log_path).map_err(|e| e.to_string())?;
            let err = log.try_clone().map_err(|e| e.to_string())?;
            let mut cmd = Command::new(&spec.program);
            cmd.args(&spec.args).stdin(Stdio::null()).stdout(log).stderr(err);
            if let Some(libs) = &spec.ld_path {
                cmd.env("LD_LIBRARY_PATH", libs);
            }
            cmd.spawn().map_err(|e| format!("the model server did not start: {e}"))
        })
        .await
        .map_err(|e| e.to_string())??;
        reg.lock().unwrap().servers.insert(job.to_string(), Running { child, port, last_used: Instant::now() });
    }

    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        if answers_within(port, left).await {
            touch_in(&reg, job, Instant::now());
            return Ok(base);
        }
        let reg2 = reg.clone();
        let job_name = job.to_string();
        let exited = tokio::task::spawn_blocking(move || {
            let mut g = reg2.lock().unwrap();
            let done = g.servers.get_mut(&job_name).and_then(|r| r.child.try_wait().ok().flatten());
            if done.is_some() {
                g.servers.remove(&job_name);
            }
            done
        })
        .await
        .map_err(|e| e.to_string())?;
        if let Some(s) = exited {
            let log_note = log_path.as_ref().map_or_else(String::new, |p| format!("; its log is {}", p.display()));
            return Err(format!("the model server stopped ({s}){log_note}"));
        }
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            break;
        }
        tokio::time::sleep(POLL_WAIT.min(left)).await;
    }

    if cap < START_WAIT {
        Err("the model is starting, try again".into())
    } else {
        stop_in(&reg, Some(job)).await;
        Err("the model server did not answer within 3 minutes.".into())
    }
}

pub(crate) async fn ensure_within(job: &str, wait: Duration) -> Result<String, String> {
    let port = job_port(job)?;
    start_watcher();
    let job_owned = job.to_string();
    ensure_in(registry().clone(), ensure_lock(), job, port, wait, move || job_cmd(&job_owned)).await
}

/// Ensures the named job's model server is running and answering, starting it if needed.
pub async fn ensure(job: &str) -> Result<String, String> {
    ensure_within(job, START_WAIT).await
}

pub(crate) async fn ensure_for_endpoint_within(base: &str, wait: Duration) -> Result<(), String> {
    let Some(job) = job_for_endpoint(base) else { return Ok(()) };
    let configured = tokio::task::spawn_blocking(move || job_cmd(job).is_ok()).await.unwrap_or(false);
    if !configured {
        touch(job);
        return Ok(());
    }
    ensure_within(job, wait).await.map(|_| ())
}

pub(crate) async fn ensure_for_endpoint(base: &str) -> Result<(), String> {
    ensure_for_endpoint_within(base, START_WAIT).await
}

async fn stop_in(reg: &Arc<Mutex<Registry>>, job: Option<&str>) {
    let reg = reg.clone();
    let job = job.map(String::from);
    let _ = tokio::task::spawn_blocking(move || {
        let children: Vec<Child> = {
            let mut g = reg.lock().unwrap();
            match job.as_deref() {
                Some(j) => g.servers.remove(j).map(|r| r.child).into_iter().collect(),
                None => g.servers.drain().map(|(_, r)| r.child).collect(),
            }
        };
        for mut c in children {
            let _ = c.kill();
            let _ = c.wait();
        }
    })
    .await;
}

/// with hi.ai: every model server it started stops too
pub async fn stop() {
    stop_in(registry(), None).await;
}

struct SetUpTarget {
    dir: PathBuf,
    config: PathBuf,
    server: PathBuf,
    model: PathBuf,
    job_name: &'static str,
    port: u16,
    id: String,
}

async fn edit_local_json(path: &Path, f: impl FnOnce(&mut Value) + Send + 'static) -> Result<(), String> {
    let p = path.to_path_buf();
    tokio::task::spawn_blocking(move || {
        let mut s = saved_at(&p);
        f(&mut s);
        fs::write(&p, s.to_string()).map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

async fn read_server_window(port: u16) -> Result<u64, String> {
    let http = reqwest::Client::builder().no_proxy().redirect(reqwest::redirect::Policy::none()).timeout(Duration::from_secs(5)).build().map_err(|e| e.to_string())?;
    let r = http.get(format!("{}/props", root_for(port))).send().await.map_err(|e| format!("The server did not report its window: {e}"))?;
    if !r.status().is_success() {
        return Err(format!("The server did not report its window ({}).", r.status()));
    }
    let v: Value = r.json().await.map_err(|e| format!("The server did not report its window: {e}"))?;
    v["default_generation_settings"]["n_ctx"].as_u64().ok_or_else(|| "The server did not report its window from /props.".into())
}

async fn finish_set_up(
    reg: Arc<Mutex<Registry>>,
    lock: &tokio::sync::Mutex<()>,
    job: &'static Job,
    t: SetUpTarget,
    load_cmd: impl FnOnce() -> Result<CmdSpec, String> + Send + 'static,
) -> Result<(), String> {
    let agent_name = job_agent(t.job_name)?;
    let local_json = t.dir.join("local.json");
    let changed = tokio::task::spawn_blocking({
        let local_json = local_json.clone();
        let model = t.model.clone();
        let job_name = t.job_name;
        move || {
            let s = saved_at(&local_json);
            let prev = s["jobs"][job_name]["model"].as_str().or_else(|| if job_name == "chat" { s["model"].as_str() } else { None });
            prev.is_some_and(|m| Path::new(m) != model)
        }
    })
    .await
    .map_err(|e| e.to_string())?;
    // another model: the server hi.ai started stops first
    if changed {
        stop_in(&reg, Some(t.job_name)).await;
    }

    ensure_in(reg.clone(), lock, t.job_name, t.port, START_WAIT, load_cmd).await?;
    if t.job_name == "code" {
        let n_ctx = match read_server_window(t.port).await {
            Ok(n) if n >= CODE_WINDOW => n,
            Ok(n) => {
                stop_in(&reg, Some(t.job_name)).await;
                return Err(format!("The server runs with a window of {} tokens; the coding agent needs {}.", crate::budget::thousands(n), crate::budget::thousands(CODE_WINDOW)));
            }
            Err(e) => {
                stop_in(&reg, Some(t.job_name)).await;
                return Err(e);
            }
        };
        let _ = n_ctx;
    }

    let (server, model, port, id, job_name) = (t.server.clone(), t.model.clone(), t.port, t.id.clone(), t.job_name);
    edit_local_json(&local_json, move |s| {
        s["jobs"][job_name] = json!({"server": server, "model": model, "port": port, "id": id});
        if job_name == "chat" {
            (s["server"], s["model"], s["port"], s["id"]) = (json!(server), json!(model), json!(port), json!(id));
        }
    })
    .await?;

    job.update(|p| p.step = "Measuring it on this computer".into());
    match measure_in(reg, t.job_name, t.port).await {
        Ok(h) => {
            let id_here = t.id.clone();
            edit_local_json(&local_json, move |s| {
                s["here"][id_here.as_str()] = h;
            })
            .await?;
        }
        Err(e) => job.say(format!("Measuring did not work: {e}")),
    }
    let id2 = t.id.clone();
    let port = t.port;
    let config = t.config;
    let (added, writer) = tokio::task::spawn_blocking(move || setup::add_model_server(&config, agent_name, &base_for(port), &id2, &id2, None)).await.map_err(|e| e.to_string())??;
    job.say(format!("Ready: {added} runs on this computer{}.", if writer { " and writes your prompts" } else { "" }));
    Ok(())
}

async fn set_up(config: PathBuf, job_name: &'static str, models: Vec<Value>, id: String) -> Result<(), String> {
    let _setup_guard = setup_lock().lock().await;
    let job = job_state(job_name)?;
    let port = job_port(job_name)?;
    let m = models.into_iter().find(|m| m["id"] == id.as_str()).ok_or("That model is not in hi.ai's list.")?;
    let txt = |k: &str| m[k].as_str().unwrap_or_default().to_string();
    let (repo, file, label) = (txt("repo"), txt("file"), txt("name"));
    let suffix = build_suffix(std::env::consts::OS, std::env::consts::ARCH).ok_or("There is no ready build of the model server for this system yet.")?;
    let http = http()?;
    let dir = tokio::task::spawn_blocking(|| -> Result<PathBuf, String> {
        let dir = home();
        fs::create_dir_all(&dir).map_err(|e| format!("cannot make {}: {e}", dir.display()))?;
        Ok(dir)
    })
    .await
    .map_err(|e| e.to_string())??;

    job.update(|p| p.step = "Looking up the newest llama.cpp build".into());
    let rel = get_json(&http, "https://api.github.com/repos/ggml-org/llama.cpp/releases?per_page=10").await?;
    let (name, url, sha, asset_size) = pick_asset_info(&rel, "llama-", suffix).ok_or("No llama.cpp build for this system in its newest releases.")?;
    let tgz = dir.join(&name);
    fetch_sized(job, &http, &url, &tgz, &sha, asset_size, "the model server (llama.cpp)").await?;
    let unpacked = dir.join(name.trim_end_matches(".tar.gz"));
    let server = tokio::task::spawn_blocking(move || -> Result<PathBuf, String> {
        if find_file(&unpacked, "llama-server", 3).is_none() {
            unpack(&tgz, &unpacked)?;
        }
        find_file(&unpacked, "llama-server", 3).ok_or_else(|| "The llama.cpp archive has no llama-server.".to_string())
    })
    .await
    .map_err(|e| e.to_string())??;

    job.update(|p| p.step = "Looking up the model".into());
    let tree = get_json(&http, &format!("https://huggingface.co/api/models/{repo}/tree/main")).await?;
    let (msha, msize) = pick_model_info(&tree, &file).ok_or("The model is not listed in its repository any more.")?;
    let model = dir.join(&file);
    fetch_sized(job, &http, &format!("https://huggingface.co/{repo}/resolve/main/{file}"), &model, &msha, msize, &format!("the model ({label})")).await?;

    job.update(|p| (p.step, p.done, p.total) = ("Starting the model".into(), 0, 0));
    start_watcher();
    let (dir_cmd, server_cmd, model_cmd, id_cmd) = (dir.clone(), server.clone(), model.clone(), id.clone());
    finish_set_up(registry().clone(), ensure_lock(), job, SetUpTarget { dir, config, server, model, job_name, port, id }, move || cmd_spec_for(&dir_cmd, job_name, &server_cmd, &model_cmd, &id_cmd))
        .await
}

fn resolve_begin_id(job_name: &str, asked: Option<String>, picks: &Value) -> Result<String, &'static str> {
    if let Some(id) = asked.filter(|s| !s.is_empty()) {
        return Ok(id);
    }
    if job_name == "code" {
        return picks["code"]["recommended"].as_str().map(String::from).ok_or_else(|| {
            if picks["free_ram_gb"].is_null() {
                "This computer's free memory cannot be read here."
            } else {
                "This computer does not have enough free RAM for a local coding model."
            }
        });
    }
    picks["recommended"].as_str().map(String::from).ok_or_else(|| {
        if picks["free_ram_gb"].is_null() {
            "This computer's free memory cannot be read here."
        } else {
            "This computer does not have enough free RAM for a local model. A cloud offer works instead."
        }
    })
}

async fn begin_job_with(app: Arc<App>, headers: HeaderMap, body: axum::body::Bytes, job_name: &'static str, get_picks: impl FnOnce() -> Value + Send + 'static) -> Response {
    if let Err(r) = board::guard(&app, &headers) {
        return r.into_response();
    }
    let asked = serde_json::from_slice::<Value>(&body).ok().and_then(|v| v["id"].as_str().map(str::trim).filter(|s| !s.is_empty()).map(String::from));
    let id = match asked {
        Some(id) => id,
        None => {
            let picks = tokio::task::spawn_blocking(get_picks).await.unwrap_or_default();
            match resolve_begin_id(job_name, None, &picks) {
                Ok(rec) => rec,
                Err(msg) => return (StatusCode::BAD_REQUEST, Json(json!({"error": msg}))).into_response(),
            }
        }
    };
    let Ok(job) = job_state(job_name) else {
        return (StatusCode::BAD_REQUEST, Json(json!({"error": "Unknown local model job."}))).into_response();
    };
    let cat = tokio::task::spawn_blocking(catalog).await.unwrap_or_default();
    let models = catalog_models(&cat, job_name);
    (StatusCode::ACCEPTED, Json(job.begin(set_up(app.files.config.clone(), job_name, models, id)))).into_response()
}

/// the Setup button: starts the download and setup once; the page follows it on small-model.json
/// the body may name a model from the catalog; without one, the balanced pick for this computer
pub async fn begin(State(app): State<Arc<App>>, headers: HeaderMap, body: axum::body::Bytes) -> Response {
    begin_job_with(app, headers, body, "chat", local_picks).await
}

/// Starts the download and setup for the coding model; without {"id"}, uses the code recommended pick.
pub async fn begin_code(State(app): State<Arc<App>>, headers: HeaderMap, body: axum::body::Bytes) -> Response {
    begin_job_with(app, headers, body, "code", local_picks).await
}

/// Guarded POST route for a pane or Setup to ensure a local model server is running.
pub async fn ensure_route(State(app): State<Arc<App>>, headers: HeaderMap, body: axum::body::Bytes) -> Response {
    if let Err(r) = board::guard(&app, &headers) {
        return r.into_response();
    }
    let job = serde_json::from_slice::<Value>(&body).ok().and_then(|v| v["job"].as_str().map(String::from)).unwrap_or_else(|| "chat".into());
    match ensure(&job).await {
        Ok(base) => Json(json!({"ok": true, "job": job, "base": base})).into_response(),
        Err(e) => (StatusCode::BAD_REQUEST, Json(json!({"error": e}))).into_response(),
    }
}

/// S73d: a terminal in the drawer that follows the small model's job, opened by Express next to its own bar
pub async fn follow_term(State(app): State<Arc<App>>, headers: HeaderMap) -> Response {
    if let Err(r) = board::guard(&app, &headers) {
        return r.into_response();
    }
    let tid = "setup-local-ai";
    if app.board.term(tid).is_some_and(|t| t.exit_code().is_none()) {
        return Json(json!({"term": tid})).into_response();
    }
    // shortcut: the job is read on loopback; with hi.ai open to the network (0.0.0.0) the page's own bar still shows it
    let port = app.board.addr.rsplit(':').next().unwrap_or("8650");
    let exe = std::env::current_exe().map(|p| p.display().to_string()).unwrap_or_else(|_| "hi-ai".into());
    let cmd = [exe, "follow".into(), format!("http://127.0.0.1:{port}/setup/small-model.json")];
    match crate::term::Term::spawn_env(&cmd, None, &[], crate::term::RING_CAP, |_| {}) {
        Ok(t) => {
            app.board.put_term(tid, t);
            Json(json!({"term": tid})).into_response()
        }
        Err(e) => (StatusCode::BAD_REQUEST, Json(json!({"error": e}))).into_response(),
    }
}

/// `hi-ai follow <address of a job's JSON>`: what the job says and how far it is, as lines in a terminal, until it ends;
/// 0 when it ended well, 1 with its error
pub async fn follow_cli(url: &str) -> i32 {
    // hi.ai on this computer: a proxy from the environment is never asked
    let Ok(http) = reqwest::Client::builder().no_proxy().timeout(Duration::from_secs(10)).build() else { return 1 };
    let (mut said, mut last) = (0, String::new());
    loop {
        let v: Value = match http.get(url).send().await {
            Ok(r) => r.json().await.unwrap_or_default(),
            Err(e) => {
                println!("hi.ai does not answer: {e}");
                return 1;
            }
        };
        let lines = v["said"].as_array().cloned().unwrap_or_default();
        lines.iter().skip(said).for_each(|l| println!("{}", l.as_str().unwrap_or_default()));
        said = lines.len();
        let (line, key) = progress_line(&v);
        if !line.is_empty() && key != last {
            println!("{line}");
            last = key;
        }
        if v["running"] != true {
            return match v["error"].as_str() {
                Some(e) => {
                    println!("Stopped: {e}");
                    1
                }
                None => {
                    println!("Done.");
                    0
                }
            };
        }
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
}

/// the step with megabytes and percent; the key changes with the step and every 5 percent, so the terminal is not flooded
fn progress_line(v: &Value) -> (String, String) {
    let step = v["step"].as_str().unwrap_or_default();
    let (done, total) = (v["done"].as_u64().unwrap_or(0), v["total"].as_u64().unwrap_or(0));
    match total {
        _ if step.is_empty() => (String::new(), String::new()),
        0 => (step.to_string(), step.to_string()),
        t => {
            let pct = done.min(t) * 100 / t;
            (format!("{step}: {} of {} MB, {pct} %", done / 1_000_000, t / 1_000_000), format!("{step} {}", pct / 5))
        }
    }
}

async fn state_for(app: Arc<App>, headers: HeaderMap, job_name: &'static str) -> Response {
    if let Err(r) = board::guard_read(&app, &headers) {
        return r.into_response();
    }
    let Ok(job) = job_state(job_name) else {
        return (StatusCode::BAD_REQUEST, Json(json!({"error": "Unknown local model job."}))).into_response();
    };
    let Ok(port) = job_port(job_name) else {
        return (StatusCode::BAD_REQUEST, Json(json!({"error": "Unknown local model job."}))).into_response();
    };
    let mut v = serde_json::to_value(job.snapshot()).unwrap_or_default();
    let set_up = tokio::task::spawn_blocking(move || {
        let s = saved();
        s["jobs"][job_name]["server"].is_string() || (job_name == "chat" && s["server"].is_string())
    })
    .await
    .unwrap_or(false);
    v["set_up"] = json!(set_up);
    let answers = answers(port).await;
    // something answers on the port that hi.ai did not start: the page says so
    let ours = has_live_child(registry(), job_name);
    v["answers"] = json!(answers);
    v["foreign"] = json!(answers && !ours);
    Json(v).into_response()
}

pub async fn state(State(app): State<Arc<App>>, headers: HeaderMap) -> Response {
    state_for(app, headers, "chat").await
}

#[cfg(all(test, unix))]
fn free_port() -> u16 {
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    l.local_addr().unwrap().port()
}

#[cfg(all(test, unix))]
fn spawn_standin_http(port: u16, reg: Arc<Mutex<Registry>>, job: &'static str, closed: Arc<std::sync::atomic::AtomicBool>, handle: impl Fn(&str) -> (&'static str, &'static str) + Send + 'static) {
    use std::io::{Read, Write};
    use std::sync::atomic::Ordering;

    closed.store(false, Ordering::Release);
    let l = std::net::TcpListener::bind(("127.0.0.1", port)).unwrap();
    l.set_nonblocking(true).unwrap();
    std::thread::spawn(move || {
        let mut seen = false;
        loop {
            let live = reg.lock().unwrap().servers.contains_key(job);
            if live {
                seen = true;
            } else if seen {
                break;
            }
            match l.accept() {
                Ok((mut c, _)) => {
                    if reg.lock().unwrap().servers.contains_key(job) {
                        seen = true;
                    }
                    let _ = c.set_nonblocking(false);
                    let mut buf = [0u8; 4096];
                    let n = c.read(&mut buf).unwrap_or(0);
                    let req = String::from_utf8_lossy(&buf[..n]);
                    let path = req.lines().next().unwrap_or("").split_whitespace().nth(1).unwrap_or("");
                    let (status, body) = handle(path);
                    let _ = write!(c, "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
                }
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    std::thread::sleep(Duration::from_millis(5));
                }
                Err(_) => break,
            }
        }
        drop(l);
        closed.store(true, Ordering::Release);
    });
}

#[cfg(all(test, unix))]
pub(crate) struct StandinLocal {
    reg: Arc<Mutex<Registry>>,
    lock: tokio::sync::Mutex<()>,
    pub(crate) port: u16,
}

#[cfg(all(test, unix))]
impl StandinLocal {
    pub(crate) fn new() -> Self {
        Self { reg: Arc::new(Mutex::new(Registry::default())), lock: tokio::sync::Mutex::new(()), port: free_port() }
    }

    pub(crate) fn base(&self) -> String {
        base_for(self.port)
    }

    pub(crate) fn is_running(&self, job: &str) -> bool {
        self.reg.lock().unwrap().servers.contains_key(job)
    }

    pub(crate) async fn ensure_sleep(&self, job: &'static str) -> Result<String, String> {
        let port = self.port;
        let reg = self.reg.clone();
        let closed = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let tmp_log = crate::agent::tests::tmp("board-relay-standin").join("server.log");
        ensure_in(self.reg.clone(), &self.lock, job, port, START_WAIT, move || {
            spawn_standin_http(port, reg, job, closed, |path| match path {
                "/v1/models" => ("200 OK", r#"{"data":[{"id":"qwen-3.5-4b"}]}"#),
                "/v1/chat/completions" => ("200 OK", r#"{"choices":[{"message":{"content":"relay ok"}}]}"#),
                _ => ("404 Not Found", "{}"),
            });
            Ok(CmdSpec { program: PathBuf::from("sleep"), args: vec!["600".into()], ld_path: None, log_path: tmp_log })
        })
        .await
    }
}

#[cfg(all(test, unix))]
impl Drop for StandinLocal {
    fn drop(&mut self) {
        let children: Vec<Child> = self.reg.lock().unwrap().servers.drain().map(|(_, r)| r.child).collect();
        for mut c in children {
            let _ = c.kill();
            let _ = c.wait();
        }
    }
}

pub async fn code_state(State(app): State<Arc<App>>, headers: HeaderMap) -> Response {
    state_for(app, headers, "code").await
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
                {"name": "llama-b12375-bin-ubuntu-x64.tar.gz", "browser_download_url": "u3", "digest": "sha256:33", "size": 52428800}]}
        ]);
        assert_eq!(pick_asset(&rel, "llama-", build_suffix("linux", "x86_64").unwrap()), Some(("llama-b12375-bin-ubuntu-x64.tar.gz".into(), "u3".into(), "33".into())));
        assert_eq!(pick_asset_info(&rel, "llama-", build_suffix("linux", "x86_64").unwrap()), Some(("llama-b12375-bin-ubuntu-x64.tar.gz".into(), "u3".into(), "33".into(), Some(52428800))));
        assert_eq!(pick_asset(&rel, "llama-", build_suffix("macos", "aarch64").unwrap()), None);
        assert_eq!(build_suffix("windows", "x86_64"), None);
        let tree = json!([{"path": "README.md"}, {"path": "Qwen3.5-4B-Q4_K_M.gguf", "size": 2740937888u64, "lfs": {"oid": "061b54da"}}]);
        assert_eq!(pick_model_info(&tree, "Qwen3.5-4B-Q4_K_M.gguf"), Some(("061b54da".into(), Some(2740937888))));
    }

    #[test]
    fn the_picks_follow_the_memory_and_every_model_names_its_source() {
        let cat = catalog();
        let models = catalog_models(&cat, "chat");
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
    fn a_big_computer_gets_the_largest_coding_model_that_runs_well_there() {
        let cat: Value = serde_json::from_str(CATALOG).unwrap();
        let code = cat["local_code"]["models"].as_array().unwrap();
        assert!(code.len() >= 3 && code.iter().all(|m| m["source"].as_str().is_some_and(|s| s.starts_with("https://huggingface.co/")) && m["licence"] == "Apache-2.0" && m["checked"].is_string()));
        assert_eq!(code_fit_pick(code, None), None, "unknown free memory recommends nothing");
        let pick = |ram: f64| code_fit_pick(code, Some(ram));
        assert_eq!(pick(22.0), None, "14.33 + 7.0 = 21.33 GB does not fit in 21 GB usable RAM");
        assert_eq!(pick(23.0).as_deref(), Some("devstral-small-2-24b"), "21.33 GB fits in 22 GB usable RAM");
        assert_eq!(pick(26.0).as_deref(), Some("devstral-small-2-24b"), "18.56 + 7.0 = 25.56 GB does not fit in 25 GB usable RAM");
        assert_eq!(pick(27.0).as_deref(), Some("qwen-3-coder-30b-a3b"), "25.56 GB fits in 26 GB usable RAM");
        assert_eq!(pick(32.0).as_deref(), Some("qwen-3-coder-30b-a3b"), "48.53 + 7.0 = 55.53 GB does not fit in 31 GB usable RAM");
        assert_eq!(pick(64.0).as_deref(), Some("qwen-3-coder-next"), "55.53 GB fits in 63 GB usable RAM");
        assert_eq!(pick(128.0).as_deref(), Some("qwen-3-coder-next"));
    }

    #[test]
    fn the_brain_gets_an_embedding_model_its_server_can_run() {
        let cat: Value = serde_json::from_str(CATALOG).unwrap();
        let models = cat["brain_embed"]["models"].as_array().unwrap();
        // a server needs the dimension and the pooling, and the pick must be in the list
        assert!(models.iter().all(|m| m["dim"].as_u64().is_some_and(|d| d > 0) && m["pooling"].is_string() && m["file"].as_str().is_some_and(|f| f.ends_with(".gguf"))));
        for ram in [Some(2.0), Some(16.0), None] {
            assert!(models.iter().any(|m| m["id"] == embed_pick(ram)));
        }
        assert_eq!((embed_pick(Some(2.0)), embed_pick(Some(16.0))), ("bge-small-en-v1.5", "bge-base-en-v1.5"));
    }

    #[test]
    fn the_follow_line_shows_the_step_and_moves_every_five_percent() {
        let at = |done: u64| progress_line(&json!({"step": "Downloading model", "done": done, "total": 2_000_000_000u64}));
        assert_eq!(at(500_000_000).0, "Downloading model: 500 of 2000 MB, 25 %");
        assert_eq!((at(500_000_000).1 == at(590_000_000).1, at(500_000_000).1 == at(600_000_000).1), (true, false));
        assert_eq!(progress_line(&json!({"step": "Starting the server"})).0, "Starting the server");
        assert_eq!(progress_line(&json!({"running": false})).0, "");
    }

    #[tokio::test]
    async fn follow_ends_with_the_jobs_own_end() {
        use std::io::{Read, Write};
        let serve = |answers: Vec<Value>| {
            let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            let url = format!("http://{}/job.json", l.local_addr().unwrap());
            std::thread::spawn(move || {
                for (mut c, v) in l.incoming().flatten().zip(answers.iter().cycle()) {
                    let _ = c.read(&mut [0u8; 2048]);
                    let b = v.to_string();
                    let _ = write!(c, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{b}", b.len());
                }
            });
            url
        };
        let ok = serve(vec![json!({"running": true, "step": "Downloading", "done": 1, "total": 2, "said": ["Picked a model"]}), json!({"running": false, "said": ["Picked a model", "Set up"]})]);
        assert_eq!(follow_cli(&ok).await, 0);
        let bad = serve(vec![json!({"running": false, "error": "the checksum does not match"})]);
        assert_eq!(follow_cli(&bad).await, 1);
        let dead = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap();
        assert_eq!(follow_cli(&format!("http://{dead}/job.json")).await, 1, "hi.ai gone");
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

    /// S73e end to end: a loopback server serves catalog.json and its .sig, signed with a key made here; only a copy that
    /// verifies, is newer and fits in 1 MB is kept, and catalog() then uses it
    #[tokio::test]
    async fn the_signed_catalog_is_fetched_checked_and_kept() {
        use ring::signature::{Ed25519KeyPair, KeyPair};
        use std::io::{Read, Write};
        let pk8 = Ed25519KeyPair::generate_pkcs8(&ring::rand::SystemRandom::new()).unwrap();
        let kp = Ed25519KeyPair::from_pkcs8(pk8.as_ref()).unwrap();
        let hex = |b: &[u8]| b.iter().map(|x| format!("{x:02x}")).collect::<String>();
        let key = hex(kp.public_key().as_ref());
        let built_in: Value = serde_json::from_str(CATALOG).unwrap();
        let dated = |day: &str| {
            let mut c = built_in.clone();
            c["checked"] = json!(day);
            c.to_string().into_bytes()
        };
        let (new, old, big) = (dated("2099-01-01"), dated("2000-01-01"), vec![b' '; (CATALOG_MAX_BYTES + 1) as usize]);
        let files: std::collections::HashMap<String, Vec<u8>> = [
            ("/new.json", new.clone()),
            ("/new.json.sig", hex(kp.sign(&new).as_ref()).into_bytes()),
            ("/forged.json", dated("2099-02-02")),
            ("/forged.json.sig", hex(kp.sign(&new).as_ref()).into_bytes()),
            ("/old.json", old.clone()),
            ("/old.json.sig", hex(kp.sign(&old).as_ref()).into_bytes()),
            ("/big.json", big.clone()),
            ("/big.json.sig", hex(kp.sign(&big).as_ref()).into_bytes()),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_string(), v))
        .collect();
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", l.local_addr().unwrap());
        std::thread::spawn(move || {
            for mut c in l.incoming().flatten() {
                let mut buf = vec![0u8; 4096];
                let n = c.read(&mut buf).unwrap_or(0);
                let path = String::from_utf8_lossy(&buf[..n]).split_whitespace().nth(1).unwrap_or("").to_string();
                let (status, body) = files.get(&path).map_or(("404 Not Found", &b""[..]), |b| ("200 OK", &b[..]));
                let _ = write!(c, "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
                let _ = c.write_all(body);
            }
        });
        let d = crate::agent::tests::tmp("local-fetch");
        let path = d.join("hi.ai/catalog.json");
        let fetch = |name: &str| {
            let url = format!("{base}/{name}");
            let (key, path) = (key.clone(), path.clone());
            async move { fetch_catalog(&url, &key, &path).await }
        };
        assert!(fetch("forged.json").await.unwrap_err().contains("signature"), "bytes the key did not sign");
        assert!(fetch_catalog(&format!("{base}/new.json"), &hex(&[7; 32]), &path).await.unwrap_err().contains("signature"), "another key");
        assert!(fetch("old.json").await.unwrap_err().contains("not newer"));
        assert!(fetch("big.json").await.unwrap_err().contains("bytes"), "over 1 MB");
        assert!(fetch("gone.json").await.unwrap_err().contains("404"));
        assert!(!path.exists(), "nothing kept from a refused copy");
        assert_eq!(catalog_at(&path)["checked"], built_in["checked"], "the built-in one until a copy verifies");
        fetch("new.json").await.unwrap();
        assert_eq!(fs::read(&path).unwrap(), new, "kept byte for byte");
        assert_eq!(catalog_at(&path)["checked"], "2099-01-01");
        let _ = fs::remove_dir_all(d);
    }

    #[test]
    fn runs_on_uses_free_ram_only_and_never_recommends_when_unknown() {
        assert_eq!(CHAT_CTX_GB, 2.0);
        assert_eq!(CODE_CTX_GB, 7.0);
        assert_eq!(runs_on(8.0, 9.0), Runs::Processor);
        assert_eq!(runs_on(8.5, 9.0), Runs::Over);

        let cat = catalog();
        let models = catalog_models(&cat, "chat");
        let code = catalog_models(&cat, "code");

        // Unknown free memory recommends nothing and offers no default picks.
        let (rec_none, cards_none) = chat_fit_picks(&models, None);
        assert_eq!(rec_none, None);
        assert!(cards_none.is_empty());
        assert_eq!(code_fit_pick(&code, None), None);

        // Free RAM only: processor build fits within free_ram - RAM_HEADROOM_GB.
        let (rec_10, cards_10) = chat_fit_picks(&models, Some(10.0));
        assert_eq!(rec_10.as_deref(), Some("qwen-3.5-9b"));
        assert!(cards_10.iter().all(|c| c.runs == Runs::Processor));
        let (rec_8, cards_8) = chat_fit_picks(&models, Some(8.0));
        assert_eq!(rec_8.as_deref(), Some("qwen-3.5-4b"));
        assert!(cards_8.iter().all(|c| c.runs == Runs::Processor));
        assert_eq!(chat_fit_picks(&models, Some(4.0)).0, None);

        // VmRSS parser
        assert_eq!(rss_kb("Name:\tllama-server\nVmRSS:\t 4194304 kB\n"), Some(4194304));
        assert_eq!(rss_kb("Name:\tx\n"), None);
    }

    #[test]
    fn slots_busy_treats_processing_or_unreadable_as_busy() {
        assert!(slots_busy(&json!([{"id": 0, "is_processing": true}])));
        assert!(!slots_busy(&json!([{"id": 0, "is_processing": false}])));
        assert!(!slots_busy(&json!([])));
        assert!(slots_busy(&json!({"error": "loading"})));
        assert!(slots_busy(&json!([{"id": 0}])));
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_server_with_an_open_direct_terminal_is_not_stopped_until_ten_minutes_after_it_closes() {
        let reg = Arc::new(Mutex::new(Registry::default()));
        let port = free_port();
        let child = std::process::Command::new("sleep").arg("600").spawn().unwrap();
        reg.lock().unwrap().servers.insert("chat".into(), Running { child, port, last_used: Instant::now() });
        // nothing listens on the port, so /slots reads as unanswered: use a stand-in that says idle
        let closed = Arc::new(std::sync::atomic::AtomicBool::new(true));
        spawn_standin_http(port, reg.clone(), "chat", closed, |path| match path {
            "/slots" => ("200 OK", r#"[{"id":0,"is_processing":false}]"#),
            _ => ("404 Not Found", "{}"),
        });
        let http = reqwest::Client::builder().no_proxy().timeout(Duration::from_secs(1)).build().unwrap();
        let idle = Duration::from_secs(600);
        let mut now = Instant::now();
        let lease = lease_in(&reg, "chat");
        for _ in 0..30 {
            now += Duration::from_secs(60);
            idle_tick_in(&reg, &http, idle, now).await;
        }
        assert!(reg.lock().unwrap().servers.contains_key("chat"), "an open direct terminal keeps the server for 30 idle minutes");
        drop(lease);
        now += Duration::from_secs(540);
        idle_tick_in(&reg, &http, idle, now).await;
        assert!(reg.lock().unwrap().servers.contains_key("chat"), "9 minutes after the terminal closed is not yet idle");
        now += Duration::from_secs(60);
        idle_tick_in(&reg, &http, idle, now).await;
        assert!(!reg.lock().unwrap().servers.contains_key("chat"), "10 minutes after the last terminal closed the server stops");
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn idle_watcher_stops_idle_server_only_when_both_idle_and_timeout_hold_and_ensure_respects_wait() {
        use std::sync::atomic::{AtomicBool, Ordering};

        let reg = Arc::new(Mutex::new(Registry::default()));
        let lock = tokio::sync::Mutex::new(());
        let busy = Arc::new(AtomicBool::new(true));
        let fail_slots = Arc::new(AtomicBool::new(false));
        let answer_models = Arc::new(AtomicBool::new(true));
        let closed = Arc::new(AtomicBool::new(true));
        let port = free_port();

        let d = crate::agent::tests::tmp("local-idle");
        let make_spec = |dir: PathBuf, r: Arc<Mutex<Registry>>, cl: Arc<AtomicBool>, b: Arc<AtomicBool>, fs_flag: Arc<AtomicBool>, ans: Arc<AtomicBool>| {
            move || {
                spawn_standin_http(port, r, "chat", cl, move |path| match path {
                    "/v1/models" if ans.load(Ordering::Relaxed) => ("200 OK", r#"{"data":[{"id":"m"}]}"#),
                    "/v1/models" => ("503 Service Unavailable", "{}"),
                    "/slots" if fs_flag.load(Ordering::Relaxed) => ("500 Internal Server Error", "{}"),
                    "/slots" if b.load(Ordering::Relaxed) => ("200 OK", r#"[{"id":0,"is_processing":true}]"#),
                    "/slots" => ("200 OK", r#"[{"id":0,"is_processing":false}]"#),
                    _ => ("404 Not Found", "{}"),
                });
                Ok::<CmdSpec, String>(CmdSpec { program: PathBuf::from("sleep"), args: vec!["600".into()], ld_path: None, log_path: dir.join("server.log") })
            }
        };
        let base = ensure_in(reg.clone(), &lock, "chat", port, START_WAIT, make_spec(d.clone(), reg.clone(), closed.clone(), busy.clone(), fail_slots.clone(), answer_models.clone())).await.unwrap();
        assert_eq!(base, base_for(port));
        let pid1 = reg.lock().unwrap().servers.get("chat").unwrap().child.id();

        let http = reqwest::Client::builder().no_proxy().timeout(Duration::from_secs(1)).build().unwrap();
        let idle_10m = Duration::from_secs(600);
        let mut now = Instant::now();

        // Busy slot keeps the server alive even past 10 simulated minutes.
        for _ in 0..12 {
            now += Duration::from_secs(60);
            idle_tick_in(&reg, &http, idle_10m, now).await;
        }
        assert!(reg.lock().unwrap().servers.contains_key("chat"));

        // If /slots fails to answer, treat as busy and keep the server alive.
        fail_slots.store(true, Ordering::Relaxed);
        busy.store(false, Ordering::Relaxed);
        for _ in 0..12 {
            now += Duration::from_secs(60);
            idle_tick_in(&reg, &http, idle_10m, now).await;
        }
        assert!(reg.lock().unwrap().servers.contains_key("chat"));

        // Short requests every simulated minute (even with idle slots) keep the server alive for 20+ minutes.
        fail_slots.store(false, Ordering::Relaxed);
        for _ in 0..20 {
            now += Duration::from_secs(60);
            touch_in(&reg, "chat", now);
            idle_tick_in(&reg, &http, idle_10m, now).await;
        }
        assert!(reg.lock().unwrap().servers.contains_key("chat"), "periodic requests must keep the server alive");

        // No requests and idle slots for 10 simulated minutes stops the server and removes it.
        now += idle_10m;
        idle_tick_in(&reg, &http, idle_10m, now).await;
        assert!(!reg.lock().unwrap().servers.contains_key("chat"), "idle server must be stopped after 10 minutes without requests");
        while !closed.load(Ordering::Acquire) {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }

        // Calling ensure with a short timeout while the model is still starting returns a plain message without killing it.
        answer_models.store(false, Ordering::Relaxed);
        let short_err =
            ensure_in(reg.clone(), &lock, "chat", port, Duration::from_millis(80), make_spec(d.clone(), reg.clone(), closed.clone(), busy.clone(), fail_slots.clone(), answer_models.clone()))
                .await
                .unwrap_err();
        assert_eq!(short_err, "the model is starting, try again");
        let pid2 = reg.lock().unwrap().servers.get("chat").unwrap().child.id();
        assert_ne!(pid2, pid1);

        // Once it answers, the next ensure reuses that child and touches last_used.
        answer_models.store(true, Ordering::Relaxed);
        ensure_in(reg.clone(), &lock, "chat", port, Duration::from_secs(1), make_spec(d.clone(), reg.clone(), closed.clone(), busy, fail_slots, answer_models)).await.unwrap();
        assert_eq!(reg.lock().unwrap().servers.get("chat").unwrap().child.id(), pid2);

        stop_in(&reg, None).await;
        let _ = fs::remove_dir_all(d);
    }

    #[test]
    fn setup_html_has_processor_fit_disk_line_and_no_new_hex_colour() {
        let html = include_str!("../web/setup.html");
        for want in [
            "Free RAM now: ",
            "This computer's free memory cannot be read here.",
            "Does not fit in free RAM",
            "This model needs about ",
            " is free here.",
            "is not used by hi.ai's own server.",
            "estimate",
            "Download size: about ",
            "Free disk space cannot be read here.",
            "Coding model",
            "id=\"code\"",
            "id=\"codepicks\"",
            "/setup/local/code/begin",
            "/setup/local/code.json",
            " and set it up",
            "const codeShow = on =>",
            "const smallShow = on =>",
        ] {
            assert!(html.contains(want), "setup.html missing {want}");
        }
        for forbid in ["Spills into RAM", "would sit in RAM", "spillSentence", "spill_gb"] {
            assert!(!html.contains(forbid), "setup.html must not contain spill wording: {forbid}");
        }
        let style_start = html.find("<style>").unwrap();
        let style_end = html[style_start..].find("</style>").unwrap() + style_start;
        let style = &html[style_start..style_end];
        for (i, _) in style.match_indices('#') {
            let hex_len = style[i + 1..].chars().take_while(char::is_ascii_hexdigit).count();
            assert!(!(3..=8).contains(&hex_len), "hex colour found in setup.html <style> near {}", &style[i..(i + 12).min(style.len())]);
        }
    }

    #[test]
    fn server_args_builds_chat_and_code_flags() {
        let code = server_args("code", "/m/coder.gguf", "qwen-3-coder-30b-a3b").unwrap();
        assert!(code.windows(2).any(|w| w == ["-c", "32768"]), "{code:?}");
        assert!(code.windows(2).any(|w| w == ["-np", "1"]), "{code:?}");
        assert!(code.windows(2).any(|w| w == ["--port", "8094"]), "{code:?}");
        assert!(code.iter().any(|a| a == "--jinja"), "{code:?}");
        assert!(!code.iter().any(|a| a == "--reasoning-budget"), "{code:?}");

        let chat = server_args("chat", "/m/chat.gguf", "qwen-3.5-4b").unwrap();
        assert!(chat.windows(2).any(|w| w == ["-c", "8192"]), "{chat:?}");
        assert!(chat.windows(2).any(|w| w == ["--port", "8093"]), "{chat:?}");
        assert!(chat.windows(2).any(|w| w == ["--reasoning-budget", "0"]), "{chat:?}");
        assert!(!chat.iter().any(|a| a == "--jinja"), "{chat:?}");

        assert!(server_args("unknown", "/m/x.gguf", "x").is_err());
    }

    #[test]
    fn disk_space_check_parses_df_and_refuses_too_little_space() {
        let df_out = "Filesystem     1024-blocks      Used Available Capacity Mounted on\n/dev/nvme0n1p2   487654321 100000000  20971520      50% /home\n";
        assert_eq!(parse_df_avail_bytes(df_out), Some(20_971_520 * 1024));
        assert_eq!(parse_df_avail_bytes("bad\n"), None);

        // 19 GiB file needs 20 GiB free (with 1 GiB headroom)
        let nineteen_gib = 19 * 1_073_741_824u64;
        assert_eq!(check_disk_fit(nineteen_gib, Some(21 * 1_073_741_824), "the model"), Ok(None));
        let err = check_disk_fit(nineteen_gib, Some(20 * 1_073_741_824 - 1), "the model").unwrap_err();
        assert!(err.contains("Not enough free disk space") && err.contains("the model"), "{err}");
        let cont = check_disk_fit(nineteen_gib, None, "the model").unwrap();
        assert!(cont.is_some_and(|s| s.contains("cannot be read here")));
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn coding_model_setup_starts_server_saves_state_and_passes_claude_window_check() {
        let reg = Arc::new(Mutex::new(Registry::default()));
        let lock = tokio::sync::Mutex::new(());
        let port = free_port();
        let closed = Arc::new(std::sync::atomic::AtomicBool::new(true));

        let d = crate::agent::tests::tmp("local-code-setup");
        let cfg_path = d.join("agents.json");
        setup::add_model_server(&cfg_path, AGENT, &base_for(CHAT_PORT), "qwen-3.5-4b", "qwen-3.5-4b", None).unwrap();

        let model_path = d.join("Qwen3-Coder-30B-A3B-Instruct-Q4_K_M.gguf");
        let server_bin = PathBuf::from("/opt/llama/llama-server");
        let job = Job::new();
        let job_ref: &'static Job = Box::leak(Box::new(job));
        let log_dir = d.clone();
        let reg_srv = reg.clone();
        finish_set_up(
            reg.clone(),
            &lock,
            job_ref,
            SetUpTarget { dir: d.clone(), config: cfg_path.clone(), server: server_bin, model: model_path, job_name: "code", port, id: "qwen-3-coder-30b-a3b".into() },
            move || {
                spawn_standin_http(port, reg_srv, "code", closed, |path| match path {
                    "/v1/models" => ("200 OK", r#"{"data":[{"id":"qwen-3-coder-30b-a3b"}]}"#),
                    "/props" => ("200 OK", r#"{"default_generation_settings":{"n_ctx":32768}}"#),
                    "/v1/chat/completions" => ("200 OK", r#"{"choices":[{"message":{"content":"ok"}}],"timings":{"predicted_per_second":18.4}}"#),
                    _ => ("404 Not Found", "{}"),
                });
                Ok(CmdSpec { program: PathBuf::from("sleep"), args: vec!["600".into()], ld_path: None, log_path: log_dir.join("server-code.log") })
            },
        )
        .await
        .unwrap();

        assert!(reg.lock().unwrap().servers.contains_key("code"), "coding server child must be running");
        let args = job_cmd_at(&d, "code").unwrap().args;
        assert!(args.windows(2).any(|w| w == ["-c", "32768"]), "{args:?}");
        assert!(args.windows(2).any(|w| w == ["-np", "1"]), "{args:?}");
        assert!(args.iter().any(|a| a == "--jinja"), "{args:?}");
        assert!(!args.iter().any(|a| a == "--reasoning-budget"), "{args:?}");

        let s = saved_at(&d.join("local.json"));
        assert_eq!(s["jobs"]["code"]["id"], "qwen-3-coder-30b-a3b");
        assert_eq!(s["jobs"]["code"]["port"], port);
        assert_eq!(s["here"]["qwen-3-coder-30b-a3b"]["tok_s"], 18.4);

        let cfg = crate::agent::Config::load(&cfg_path).unwrap();
        assert!(cfg.agents.iter().any(|a| a.name == AGENT), "chat model must keep its entry");
        let code_agent = cfg.agents.iter().find(|a| a.name == CODE_AGENT).expect("coding agent entry");
        assert!(code_agent.command.iter().any(|a| a == &base_for(port)));
        assert_eq!(code_agent.models[0].id.as_deref(), Some("qwen-3-coder-30b-a3b"));

        let vars: std::collections::HashMap<_, _> = crate::board::model_env(&cfg, "local-code/qwen-3-coder-30b-a3b", true, "http://127.0.0.1:0/relay/t0").await.unwrap().into_iter().collect();
        assert_eq!(vars["CLAUDE_CODE_MAX_CONTEXT_TOKENS"], "32768");
        assert_eq!(vars["CLAUDE_CODE_MAX_OUTPUT_TOKENS"], "8192");
        assert_eq!(vars["ANTHROPIC_MODEL"], "qwen-3-coder-30b-a3b");

        stop_in(&reg, None).await;
        let _ = fs::remove_dir_all(d);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn coding_model_setup_stops_when_props_window_is_too_small() {
        let reg = Arc::new(Mutex::new(Registry::default()));
        let lock = tokio::sync::Mutex::new(());
        let port = free_port();
        let closed = Arc::new(std::sync::atomic::AtomicBool::new(true));

        let d = crate::agent::tests::tmp("local-code-small-ctx");
        let cfg_path = d.join("agents.json");
        let job_ref: &'static Job = Box::leak(Box::new(Job::new()));
        let log_dir = d.clone();
        let reg_srv = reg.clone();
        let err = finish_set_up(
            reg.clone(),
            &lock,
            job_ref,
            SetUpTarget { dir: d.clone(), config: cfg_path.clone(), server: PathBuf::from("/opt/llama/llama-server"), model: d.join("m.gguf"), job_name: "code", port, id: "qwen".into() },
            move || {
                spawn_standin_http(port, reg_srv, "code", closed, |path| match path {
                    "/v1/models" => ("200 OK", r#"{"data":[{"id":"qwen"}]}"#),
                    "/props" => ("200 OK", r#"{"default_generation_settings":{"n_ctx":16384}}"#),
                    _ => ("503 Service Unavailable", "{}"),
                });
                Ok(CmdSpec { program: PathBuf::from("sleep"), args: vec!["600".into()], ld_path: None, log_path: log_dir.join("server-code.log") })
            },
        )
        .await
        .unwrap_err();
        assert_eq!(err, "The server runs with a window of 16,384 tokens; the coding agent needs 32,768.");
        assert!(!reg.lock().unwrap().servers.contains_key("code"), "too-small server must be stopped");
        assert!(!cfg_path.exists() && !d.join("local.json").exists(), "agents.json and local.json must stay untouched");
        let _ = fs::remove_dir_all(d);
    }

    #[tokio::test]
    async fn ensure_and_setup_refuse_foreign_server_on_port() {
        use std::io::{Read, Write};

        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        std::thread::spawn(move || {
            for mut c in l.incoming().flatten() {
                let _ = c.read(&mut [0u8; 1024]);
                let body = r#"{"data":[{"id":"foreign-model"}]}"#;
                let _ = write!(c, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
            }
        });

        let reg = Arc::new(Mutex::new(Registry::default()));
        let lock = tokio::sync::Mutex::new(());
        let d = crate::agent::tests::tmp("local-foreign");
        let err = ensure_in(reg.clone(), &lock, "chat", port, START_WAIT, || panic!("must not start child when port is already in use")).await.unwrap_err();
        assert_eq!(err, format!("A model server is already running on port {port}. hi.ai did not start it and does not use it."));
        assert!(!reg.lock().unwrap().servers.contains_key("chat"));

        let cfg_path = d.join("agents.json");
        let job_ref: &'static Job = Box::leak(Box::new(Job::new()));
        let err2 = finish_set_up(
            reg.clone(),
            &lock,
            job_ref,
            SetUpTarget { dir: d.clone(), config: cfg_path.clone(), server: PathBuf::from("/x/llama-server"), model: d.join("m.gguf"), job_name: "code", port, id: "qwen".into() },
            || panic!("must not start child when port is already in use"),
        )
        .await
        .unwrap_err();
        assert_eq!(err2, err);
        assert!(!cfg_path.exists() && !d.join("local.json").exists(), "must not write agents.json or local.json for foreign server");

        // Foreign listener must still be running untouched.
        assert_eq!(setup::models_at(&base_for(port), None).await.unwrap(), vec!["foreign-model".to_string()]);
        let _ = fs::remove_dir_all(d);
    }

    #[tokio::test]
    async fn begin_code_route_requires_write_guard_follows_code_pick_and_returns_400_without_pick() {
        let root = crate::agent::tests::tmp("local-code-guard");
        let app = Arc::new(App {
            graph: serde_json::from_str(crate::DEFAULT_GRAPH).unwrap(),
            brain: crate::Brain::Dry(Duration::ZERO),
            run: Default::default(),
            files: crate::agent::Files { config: root.join("agents.json"), log: root.join("calls.jsonl") },
            usage: Default::default(),
            board: Arc::new(board::Board::load(root.join("board.json"), "127.0.0.1:1")),
            phone: Default::default(),
        });

        // Write and read guards on /setup/local/ensure, /setup/local/code/begin, and /setup/local/code.json
        assert_eq!(ensure_route(State(app.clone()), HeaderMap::new(), axum::body::Bytes::new()).await.status(), StatusCode::FORBIDDEN);
        assert_eq!(begin_code(State(app.clone()), HeaderMap::new(), axum::body::Bytes::new()).await.status(), StatusCode::FORBIDDEN);
        assert_eq!(code_state(State(app.clone()), HeaderMap::new()).await.status(), StatusCode::OK);
        let mut foreign = HeaderMap::new();
        foreign.insert(axum::http::header::ORIGIN, "http://evil.example".parse().unwrap());
        assert_eq!(ensure_route(State(app.clone()), foreign.clone(), axum::body::Bytes::new()).await.status(), StatusCode::FORBIDDEN);
        assert_eq!(begin_code(State(app.clone()), foreign.clone(), axum::body::Bytes::new()).await.status(), StatusCode::FORBIDDEN);
        assert_eq!(code_state(State(app.clone()), foreign).await.status(), StatusCode::FORBIDDEN);
        let mut cross_site = HeaderMap::new();
        cross_site.insert(axum::http::HeaderName::from_static("sec-fetch-site"), axum::http::HeaderValue::from_static("cross-site"));
        assert_eq!(code_state(State(app.clone()), cross_site).await.status(), StatusCode::FORBIDDEN);

        // No pick returns 400 with a plain sentence
        let mut own = HeaderMap::new();
        own.insert(axum::http::header::ORIGIN, "http://127.0.0.1:1".parse().unwrap());
        let no_fit = begin_job_with(
            app.clone(),
            own.clone(),
            axum::body::Bytes::new(),
            "code",
            || json!({"free_ram_gb": 12.0, "code": {"recommended": null, "models": [{"id": "devstral-small-2-24b", "runs_on": "over"}]}}),
        )
        .await;
        assert_eq!(no_fit.status(), StatusCode::BAD_REQUEST);
        let body: Value = serde_json::from_slice(&axum::body::to_bytes(no_fit.into_body(), 1 << 16).await.unwrap()).unwrap();
        assert!(body["error"].as_str().is_some_and(|e| e.contains("enough free RAM")), "{body}");

        let unknown_mem = begin_job_with(app, own, axum::body::Bytes::new(), "code", || json!({"free_ram_gb": null, "code": {"recommended": null, "models": []}})).await;
        assert_eq!(unknown_mem.status(), StatusCode::BAD_REQUEST);
        let body_unk: Value = serde_json::from_slice(&axum::body::to_bytes(unknown_mem.into_body(), 1 << 16).await.unwrap()).unwrap();
        assert_eq!(body_unk["error"], "This computer's free memory cannot be read here.");

        // Default follows code_fit_pick and free-memory fit
        let cat = catalog();
        let code_models = catalog_models(&cat, "code");
        for (ram, expected) in [(22.0, None), (23.0, Some("devstral-small-2-24b")), (27.0, Some("qwen-3-coder-30b-a3b")), (64.0, Some("qwen-3-coder-next"))] {
            let pick = code_fit_pick(&code_models, Some(ram));
            assert_eq!(pick.as_deref(), expected);
            let picks = json!({"free_ram_gb": ram, "code": {"recommended": pick, "models": []}});
            let resolved = resolve_begin_id("code", None, &picks);
            assert_eq!(resolved.ok().as_deref(), expected);
        }
        assert_eq!(resolve_begin_id("code", Some("devstral-small-2-24b".into()), &json!({"free_ram_gb": null, "code": {"recommended": null}})).as_deref(), Ok("devstral-small-2-24b"));

        let _ = fs::remove_dir_all(root);
    }
}
