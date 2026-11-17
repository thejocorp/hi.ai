//! Voice intake. Built in (S70): the page records the microphone and sends a WAV; hi.ai turns it into text on this
//! computer's processor with sherpa-onnx (Apache-2.0) and NVIDIA's Parakeet TDT 0.6B v3 int8 (CC-BY-4.0, 25 European
//! languages, found by itself: no language is set). Both download on the first press, each checked against the sha256 GitHub lists.
//! Hex (S14) stays a plug in: with HI_AI_VOICE set or hex on PATH, Speak starts and stops Hex as before; its CLI
//! replies in versioned JSON and `dictation stop --print` waits for the transcript instead of pasting it.
use crate::{
    board,
    local::{self, Job},
    App,
};
use axum::{
    body::Bytes,
    extract::State,
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    sync::{atomic::AtomicU64, Arc},
    time::Duration,
};

/// about 8 minutes of 16 kHz mono
pub const MAX_WAV: usize = 16 << 20;
static JOB: Job = Job::new();

fn home() -> PathBuf {
    crate::desktop::data_home().join("hi.ai/voice")
}

/// the end of the name of sherpa-onnx's CPU build for this computer (its release names, 14 Nov 2026)
fn sherpa_suffix(os: &str, arch: &str) -> Option<&'static str> {
    match (os, arch) {
        ("linux", "x86_64") => Some("-linux-x64-shared-no-tts.tar.bz2"),
        ("linux", "aarch64") => Some("-linux-aarch64-shared-cpu.tar.bz2"),
        ("macos", "aarch64") => Some("-osx-arm64-shared-no-tts.tar.bz2"),
        ("macos", "x86_64") => Some("-osx-x64-shared-no-tts.tar.bz2"),
        _ => None,
    }
}

/// A built-in engine a person can pick on Setup (S70b). The reference numbers were measured on 14 Nov 2026 with
/// `/usr/bin/time -v` on a 28-thread desktop (i7-14700KF), GPU hidden, 2 threads, a 17.6 s English sentence; the
/// download is the model plus the 25 MB engine as GitHub lists them. After its download hi.ai measures this computer
/// too, on a 10 s recording made from the model's own test files.
pub struct Local {
    pub id: &'static str,
    pub name: &'static str,
    asset: &'static str,
    pub download_mb: u32,
    pub ram_gb: f64,
    pub secs: f64,
    pub languages: &'static str,
    pub good_for: &'static str,
    /// a file in the unpacked model folder that shows it is complete
    check: &'static str,
    /// the archive's sha256 when GitHub lists none for it (older uploads), taken from a download on 14 Nov 2026
    sha256: Option<&'static str>,
    /// runs on an NVIDIA graphics card with sherpa-onnx's CUDA build; memory it holds on the card, in GB
    card: bool,
    vram_gb: f64,
}

pub const LOCALS: &[Local] = &[
    Local {
        id: "parakeet",
        name: "Parakeet v3 on the processor",
        asset: "sherpa-onnx-nemo-parakeet-tdt-0.6b-v3-int8",
        download_mb: 512,
        ram_gb: 0.94,
        secs: 2.1,
        languages: "25 European languages, found by itself",
        good_for: "The most accurate one here. Needs about 1 GB free while it writes.",
        check: "encoder.int8.onnx",
        sha256: None,
        card: false,
        vram_gb: 0.0,
    },
    Local {
        id: "whisper-base",
        name: "Whisper base on the processor",
        asset: "sherpa-onnx-whisper-base",
        download_mb: 233,
        ram_gb: 0.38,
        secs: 1.8,
        languages: "About 100 languages, found by itself or picked",
        good_for: "For a computer with little memory. A little less accurate.",
        check: "base-encoder.int8.onnx",
        sha256: Some("911b2083efd7c0dca2ac3b358b75222660dc09fb716d64fbfc417ba6c99ff3de"),
        card: false,
        vram_gb: 0.0,
    },
    // The same model's full precision files on the card. Measured on 16 Nov 2026 on the agents computer's GTX 1650:
    // the process held 0.93 GB on the card (nvidia-smi) and 1.05 GB of memory. The download is the CUDA build
    // (255 MB), NVIDIA's libraries (1878 MB) and the model (208 MB) as their makers list them.
    Local {
        id: "whisper-base-card",
        name: "Whisper base on the graphics card",
        asset: "sherpa-onnx-whisper-base",
        download_mb: 2341,
        ram_gb: 1.05,
        secs: 0.0,
        languages: "About 100 languages, found by itself or picked",
        good_for: "Writes on the NVIDIA graphics card, so the processor stays free. A large download: NVIDIA's own libraries come with it.",
        check: "base-encoder.onnx",
        sha256: Some("911b2083efd7c0dca2ac3b358b75222660dc09fb716d64fbfc417ba6c99ff3de"),
        card: true,
        vram_gb: 0.95,
    },
];

/// Speech to text on a graphics card (lead's choice, 16 Nov 2026, from the makers' release lists that day):
/// sherpa-onnx, the engine above, ships builds for NVIDIA cards (CUDA 12 and 13) for Linux and Windows on x64.
/// whisper.cpp ships GPU builds only for Windows (CUDA, and OpenCL for Adreno); for Linux only processor builds, for
/// macOS only a library for apps, and no Vulkan or SYCL build anywhere. So hi.ai uses sherpa-onnx's CUDA 13 build,
/// pinned with the NVIDIA libraries of the same CUDA level, and says on Setup why any other card stays unused.
const CARD_RELEASE: &str = "https://api.github.com/repos/k2-fsa/sherpa-onnx/releases/tags/v2.0.1";
const CARD_BUILD: &str = "sherpa-onnx-v2.0.1-cuda-13.x-cudnn-9.x-onnxruntime1.28.2-linux-x64-gpu.tar.bz2";
pub const CARD_BUILD_TEXT: &str = "sherpa-onnx 2.0.1 for CUDA 13, with NVIDIA's CUDA 13.5 and cuDNN 9.28 libraries";
/// NVIDIA's own lists of its library archives, each with its sha256
const CUDA_BASE: &str = "https://developer.download.nvidia.com/compute/cuda/redist/";
const CUDNN_BASE: &str = "https://developer.download.nvidia.com/compute/cudnn/redist/";
/// the disk the card's set up needs while it unpacks (2.4 GB after it, measured on 16 Nov 2026)
const CARD_DISK_BYTES: u64 = 3_400_000_000;

fn nvidia_lib() -> PathBuf {
    home().join("nvidia-cuda13/lib")
}

/// the address and sha256 of each NVIDIA library archive the CUDA build needs, from NVIDIA's redistrib lists
fn nvidia_parts(cuda: &Value, cudnn: &Value) -> Option<Vec<(String, String)>> {
    let part = |base: &str, p: &Value| Some((format!("{base}{}", p["relative_path"].as_str()?), p["sha256"].as_str()?.to_string()));
    let mut v = ["cuda_cudart", "libcublas", "libcurand"].iter().map(|k| part(CUDA_BASE, &cuda[k]["linux-x86_64"])).collect::<Option<Vec<_>>>()?;
    // last, so its library on disk means every part is there
    v.push(part(CUDNN_BASE, &cudnn["cudnn"]["linux-x86_64"]["cuda13"])?);
    Some(v)
}

/// The graphics card the speech engine can use here (name, memory, free memory in GB), or the plain reason it writes
/// on the processor. CUDA 13 runs on cards with CUDA level 7.5 or newer (GeForce 16, RTX 20 and later) and needs
/// NVIDIA's driver 580 or newer.
fn card_plan(gpus: &[Value], os: &str, arch: &str) -> Result<(String, Option<f64>, Option<f64>), String> {
    let nv: Vec<&Value> = gpus.iter().filter(|g| g["vendor"] == "nvidia").collect();
    let driver = |g: &Value| g["driver"].as_str().and_then(|d| d.split('.').next()?.parse::<u32>().ok());
    let fits = |g: &Value| g["compute_cap"].as_f64().is_some_and(|c| c >= 7.5) && driver(g).is_some_and(|d| d >= 580);
    let free = |g: &Value| g["free_vram_gb"].as_f64().or(g["vram_gb"].as_f64()).unwrap_or(0.0);
    let linux_x64 = (os, arch) == ("linux", "x86_64");
    if let Some(g) = nv.iter().filter(|g| linux_x64 && fits(g)).max_by(|a, b| free(a).total_cmp(&free(b))) {
        return Ok((g["name"].as_str().unwrap_or("NVIDIA card").to_string(), g["vram_gb"].as_f64(), g["free_vram_gb"].as_f64()));
    }
    let Some(g) = nv.first().copied().or(gpus.first()) else { return Err("No graphics card found, so speech to text writes on the processor.".into()) };
    let name = g["name"].as_str().unwrap_or("This graphics card");
    let then = "so speech to text writes on the processor.";
    Err(match g["vendor"].as_str().unwrap_or("") {
        "nvidia" if !linux_x64 => format!("{name}: hi.ai has a tested build for NVIDIA cards on Linux with an x64 processor only so far, {then}"),
        "nvidia" if g["compute_cap"].is_null() => format!("{name}: the NVIDIA driver does not say which CUDA level the card has. The build needs driver 580 or newer, {then}"),
        "nvidia" if !g["compute_cap"].as_f64().is_some_and(|c| c >= 7.5) => format!("{name} is older than the cards the CUDA 13 build runs on (GeForce 16, RTX 20 and newer), {then}"),
        "nvidia" => format!(
            "{name}: the NVIDIA driver here is {}; the CUDA 13 build needs 580 or newer. After a driver update the card can write, until then {then}",
            g["driver"].as_str().unwrap_or("unknown")
        ),
        "apple" => format!("{name}: neither sherpa-onnx nor whisper.cpp offers a ready speech program for it (whisper.cpp has Metal only as a library for apps), {then}"),
        v => format!(
            "{name}: neither sherpa-onnx nor whisper.cpp offers a ready build for {} cards (whisper.cpp's Vulkan and SYCL versions must be built from source), {then}",
            if v == "amd" { "AMD" } else { "Intel" }
        ),
    })
}

fn gpus() -> Vec<Value> {
    crate::setup::hardware()["gpus"].as_array().cloned().unwrap_or_default()
}

/// sherpa-onnx prints these and still exits 0 with an empty text when the card does not work: the CUDA libraries
/// did not load (it then writes on the processor), or a step failed on the card
fn card_failed(out: &str) -> Option<String> {
    let l = out.lines().find(|l| l.contains("Failed to enable CUDA") || l.contains("Caught exception") || l.contains("Fallback to cpu"))?;
    if !l.contains("Caught exception") {
        return Some("The graphics card did not work: NVIDIA's CUDA libraries did not load.".into());
    }
    let msg = out.lines().skip_while(|x| *x != l).nth(1).unwrap_or("").trim();
    Some(format!("The graphics card did not work: a step failed on it ({}).", msg.chars().take(120).collect::<String>()))
}

/// the card memory one process holds, in MiB, from `nvidia-smi --query-compute-apps=pid,used_memory
/// --format=csv,noheader,nounits`
fn card_mib(raw: &str, pid: u32) -> Option<u64> {
    raw.lines().find_map(|l| {
        let (p, m) = l.split_once(',')?;
        (p.trim().parse::<u32>().ok()? == pid).then(|| m.trim().parse().ok())?
    })
}

/// the files of `archive` that match `only` (GNU tar patterns), without the archive's top folder
async fn unpack_only(archive: &Path, into: &Path, only: &[&str]) -> Result<(), String> {
    fs::create_dir_all(into).map_err(|e| e.to_string())?;
    let st = tokio::process::Command::new("tar").arg("-xf").arg(archive).arg("-C").arg(into).args(["--strip-components=1", "--wildcards"]).args(only).status().await;
    st.is_ok_and(|s| s.success()).then_some(()).ok_or_else(|| format!("{} could not be unpacked (tar; it also needs bzip2 and xz).", archive.display()))
}

/// sherpa-onnx's CUDA build and the NVIDIA libraries it loads, each checked against the sha256 its maker lists
async fn set_up_card(http: &reqwest::Client, dir: &Path, c: &mut Cfg) -> Result<(), String> {
    if let Some(note) = local::check_disk_fit(CARD_DISK_BYTES, local::free_disk_bytes(dir), "the speech engine for the graphics card")? {
        JOB.say(note);
    }
    if !c.card_bin.as_ref().is_some_and(|b| b.is_file()) {
        JOB.update(|p| p.step = "Looking up the speech engine for NVIDIA cards".into());
        let rel = local::get_json(http, CARD_RELEASE).await?;
        let (name, url, sha) = local::pick_asset(&json!([rel]), CARD_BUILD, "").ok_or("sherpa-onnx's release no longer lists its build for NVIDIA cards.")?;
        let (arc, eng) = (dir.join(&name), dir.join("sherpa-onnx-cuda13"));
        local::fetch(&JOB, http, &url, &arc, &sha, "the speech engine for NVIDIA cards (sherpa-onnx)").await?;
        JOB.update(|p| (p.step, p.done, p.total) = ("Unpacking the speech engine".into(), 0, 0));
        unpack_only(&arc, &eng, &["*/bin/sherpa-onnx-offline", "*/lib/*"]).await?;
        let _ = fs::remove_file(&arc);
        c.card_bin = Some(eng.join("bin/sherpa-onnx-offline"));
        save(c)?;
    }
    if !nvidia_lib().join("libcudnn.so.9").is_file() {
        JOB.update(|p| p.step = "Looking up NVIDIA's CUDA and cuDNN libraries".into());
        let cuda = local::get_json(http, &format!("{CUDA_BASE}redistrib_13.5.0.json")).await?;
        let cudnn = local::get_json(http, &format!("{CUDNN_BASE}redistrib_9.28.1.json")).await?;
        for (url, sha) in nvidia_parts(&cuda, &cudnn).ok_or("NVIDIA's lists no longer name the CUDA 13 libraries.")? {
            let arc = dir.join(url.rsplit('/').next().unwrap_or("nvidia.tar.xz"));
            local::fetch(&JOB, http, &url, &arc, &sha, "NVIDIA's libraries for the card").await?;
            JOB.update(|p| (p.step, p.done, p.total) = ("Unpacking NVIDIA's libraries".into(), 0, 0));
            unpack_only(&arc, &home().join("nvidia-cuda13"), &["*/lib/*.so*"]).await?;
            let _ = fs::remove_file(&arc);
        }
    }
    Ok(())
}

/// the reference sentence the numbers above were measured on
const REF_SAMPLE_SECS: f64 = 17.6;

/// the model archive by its exact name (a prefix would also match whisper-base.en, English only), with its sha256
fn model_asset(release: &Value, l: &Local) -> Option<(String, String, String)> {
    let name = format!("{}.tar.bz2", l.asset);
    let a = release["assets"].as_array()?.iter().find(|a| a["name"] == name.as_str())?;
    let sha = l.sha256.or_else(|| a["digest"].as_str()?.strip_prefix("sha256:"))?;
    Some((name, a["browser_download_url"].as_str()?.to_string(), sha.to_string()))
}

fn local_engine(id: &str) -> Option<&'static Local> {
    LOCALS.iter().find(|l| l.id == id)
}

/// what the person picked on Setup and what is set up, in voice.json
#[derive(Serialize, Deserialize, Default, Clone, Debug)]
struct Cfg {
    /// off, hex, or a built-in engine's id; none until the person picks
    #[serde(default, skip_serializing_if = "Option::is_none")]
    choice: Option<String>,
    /// a Whisper language code; none: the engine finds the language
    #[serde(default, skip_serializing_if = "Option::is_none")]
    language: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    bin: Option<PathBuf>,
    /// sherpa-onnx's CUDA build, for the graphics card
    #[serde(default, skip_serializing_if = "Option::is_none")]
    card_bin: Option<PathBuf>,
    /// the S70 layout, Parakeet's folder only; read once, then kept under models
    #[serde(default, skip_serializing)]
    model: Option<PathBuf>,
    #[serde(default)]
    models: BTreeMap<String, PathBuf>,
    /// measured on this computer after the download: seconds for the 10 s sample, peak RAM
    #[serde(default)]
    here: BTreeMap<String, Value>,
    /// the speech to text service the person named, when "cloud" is picked
    #[serde(default, skip_serializing_if = "Option::is_none")]
    cloud: Option<Cloud>,
}

/// S70: an OpenAI style speech to text service (its /audio/transcriptions); the key is where the person keeps it (S64)
#[derive(Serialize, Deserialize, Clone, Debug)]
struct Cloud {
    base: String,
    model: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    key_at: Option<String>,
}

/// the recording goes to the service as one multipart form: the model, the language when one is picked, the WAV
// shortcut: one request per recording; OpenAI takes up to 25 MB, about 13 minutes at 16 kHz, so longer ones are refused there
async fn cloud_text(c: &Cloud, wav: &[u8], language: Option<&str>) -> Result<String, String> {
    let key = c.key_at.as_deref().map(crate::keys::read).transpose()?;
    let b = format!("hiai-{}", crate::board::token()?);
    let field = |name: &str, v: &str| format!("--{b}\r\nContent-Disposition: form-data; name=\"{name}\"\r\n\r\n{v}\r\n");
    let mut body = field("model", &c.model).into_bytes();
    if let Some(l) = language {
        body.extend(field("language", l).as_bytes());
    }
    body.extend(format!("--{b}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"speech.wav\"\r\nContent-Type: audio/wav\r\n\r\n").as_bytes());
    body.extend(wav);
    body.extend(format!("\r\n--{b}--\r\n").as_bytes());
    let http = reqwest::Client::builder().timeout(std::time::Duration::from_secs(120)).build().map_err(|e| e.to_string())?;
    let mut rq = http.post(format!("{}/audio/transcriptions", c.base)).header("Content-Type", format!("multipart/form-data; boundary={b}")).body(body);
    if let Some(k) = key {
        rq = rq.bearer_auth(k);
    }
    let r = rq.send().await.map_err(|e| format!("The speech service at {} does not answer: {e}", c.base))?;
    let (code, v) = (r.status(), r.json::<Value>().await.unwrap_or_default());
    if !code.is_success() {
        let said = v["error"]["message"].as_str().or(v["error"].as_str()).unwrap_or("no reason given");
        return Err(format!("The speech service refused the recording ({code}: {said})."));
    }
    let text = v["text"].as_str().unwrap_or_default().trim().to_string();
    if text.is_empty() {
        return Err(NO_SPEECH.into());
    }
    Ok(text)
}

fn read_cfg(text: &str) -> Cfg {
    let mut c: Cfg = serde_json::from_str(text).unwrap_or_default();
    if let Some(m) = c.model.take() {
        c.models.entry("parakeet".into()).or_insert(m);
        c.choice.get_or_insert_with(|| "parakeet".into());
    }
    c
}

fn cfg() -> Cfg {
    read_cfg(&fs::read_to_string(home().join("voice.json")).unwrap_or_default())
}

/// where the speech to text cloud key is kept, for GET /keys.json
pub(crate) fn cloud_key_at() -> Option<String> {
    cfg().cloud.and_then(|c| c.key_at)
}

/// read, change and save at once, so a long download does not write back settings from before it
fn update(change: impl FnOnce(&mut Cfg)) -> Result<(), String> {
    let mut c = cfg();
    change(&mut c);
    save(&c)
}

fn save(c: &Cfg) -> Result<(), String> {
    fs::create_dir_all(home()).and_then(|_| fs::write(home().join("voice.json"), serde_json::to_vec_pretty(c).unwrap_or_default())).map_err(|e| format!("Cannot save the voice choice: {e}"))
}

/// a built-in engine that is downloaded and complete: the program and the model folder
fn ready_for(c: &Cfg, id: &str) -> Option<(PathBuf, PathBuf)> {
    let l = local_engine(id)?;
    let bin = if l.card { c.card_bin.clone().filter(|_| nvidia_lib().join("libcudnn.so.9").is_file())? } else { c.bin.clone()? };
    let model = c.models.get(id)?.clone();
    (bin.is_file() && model.join(l.check).is_file()).then_some((bin, model))
}

/// the built-in engine in use when it is set up: the person's pick, or the HI_AI_VOICE=builtin override's first set-up one
fn current() -> Option<(&'static Local, PathBuf, PathBuf, Option<String>)> {
    let c = cfg();
    let picked = c.choice.as_deref().and_then(local_engine);
    // with Hex picked, a built-in engine that is set up still writes what the phone recorded: Hex listens only here
    let l = picked.or_else(|| LOCALS.iter().find(|l| ready_for(&c, l.id).is_some()).filter(|_| engine() != "off"))?;
    let (bin, model) = ready_for(&c, l.id)?;
    Some((l, bin, model, c.language))
}

/// HI_AI_VOICE=builtin picks the built-in engine, any other value is a dictation command with Hex's CLI.
/// Else the person's pick on Setup; with no pick yet, Hex when it is installed, else the built-in engine
pub fn engine() -> &'static str {
    match std::env::var("HI_AI_VOICE").ok().as_deref() {
        Some("builtin") => return "local",
        Some(_) => return "hex",
        None => {}
    }
    match cfg().choice.as_deref() {
        Some("off") => "off",
        Some("hex") => "hex",
        Some(_) => "local",
        None if available() => "hex",
        None => "local",
    }
}

/// memory this process may use, in GiB
fn ram_gb() -> Option<f64> {
    crate::setup::memory_bytes().map(|b| b / 1073741824.0)
}

/// little memory or few cores: the small model; else the most accurate one
fn recommend(ram_gb: f64, cpus: usize) -> &'static str {
    if ram_gb < 4.0 || cpus <= 2 {
        "whisper-base"
    } else {
        "parakeet"
    }
}

fn engine_args(l: &Local, model: &Path, language: Option<&str>) -> Vec<String> {
    let f = |n: &str| model.join(n).display().to_string();
    let threads = std::thread::available_parallelism().map_or(2, |n| n.get().min(8));
    // the card gets the full precision files: most int8 steps have no CUDA version and would run on the processor
    let q = if l.card { "" } else { ".int8" };
    let mut a = match l.id {
        "whisper-base" | "whisper-base-card" => vec![
            format!("--whisper-encoder={}", f(&format!("base-encoder{q}.onnx"))),
            format!("--whisper-decoder={}", f(&format!("base-decoder{q}.onnx"))),
            format!("--tokens={}", f("base-tokens.txt")),
            "--whisper-task=transcribe".into(),
            // sherpa-onnx's advice for multilingual Whisper models
            "--whisper-tail-paddings=300".into(),
            format!("--whisper-language={}", language.unwrap_or("")),
        ],
        _ => vec![
            format!("--encoder={}", f("encoder.int8.onnx")),
            format!("--decoder={}", f("decoder.int8.onnx")),
            format!("--joiner={}", f("joiner.int8.onnx")),
            format!("--tokens={}", f("tokens.txt")),
            "--model-type=nemo_transducer".into(),
        ],
    };
    a.push(format!("--num-threads={threads}"));
    if l.card {
        a.push("--provider=cuda".into());
    }
    a
}

/// the peak memory line of /proc/<pid>/status, in kB
pub(crate) fn hwm_kb(status: &str) -> Option<u64> {
    status.lines().find_map(|l| l.strip_prefix("VmHWM:"))?.split_whitespace().next()?.parse().ok()
}

/// One run of the engine on a WAV file: the text, the seconds it took, its peak memory and, on the card, the card
/// memory it held, in GB. The engine starts, loads the model, writes the text and exits, so nothing stays in memory
/// between recordings.
/// shortcut: the model loads on every recording (about a second); keep sherpa-onnx's server running when that hurts
async fn run_engine(bin: &Path, args: &[String], wavs: &[PathBuf], card: bool) -> Result<(String, f64, f64, f64), String> {
    let t0 = std::time::Instant::now();
    let mut c = tokio::process::Command::new(bin);
    // the shared build keeps its libraries in lib/ next to bin/; the CUDA build also loads NVIDIA's
    let libs = std::env::join_paths([bin.parent().and_then(|b| b.parent()).map(|d| d.join("lib")).unwrap_or_default(), nvidia_lib()]).unwrap_or_default();
    c.args(args).args(wavs).env("LD_LIBRARY_PATH", libs).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped()).kill_on_drop(true);
    let child = c.spawn().map_err(|e| format!("The speech engine could not start: {e}"))?;
    let pid = child.id().unwrap_or(0);
    let status = child.id().map(|p| PathBuf::from(format!("/proc/{p}/status")));
    let card_poll = card.then(|| {
        let status = status.clone();
        tokio::spawn(async move {
            let mut peak = 0;
            while status.as_ref().is_some_and(|p| p.exists()) {
                let mut q = tokio::process::Command::new("nvidia-smi");
                q.args(["--query-compute-apps=pid,used_memory", "--format=csv,noheader,nounits"]).stdin(std::process::Stdio::null()).stderr(std::process::Stdio::null());
                if let Ok(o) = q.output().await {
                    peak = peak.max(card_mib(&String::from_utf8_lossy(&o.stdout), pid).unwrap_or(0));
                }
                tokio::time::sleep(Duration::from_millis(250)).await;
            }
            peak
        })
    });
    // VmHWM is the highest the process got; read it while it runs, a finished one has none
    let poll = tokio::spawn(async move {
        let mut peak = 0;
        while let Some(k) = status.as_ref().and_then(|p| fs::read_to_string(p).ok()).as_deref().and_then(hwm_kb) {
            peak = peak.max(k);
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        peak
    });
    let out = tokio::time::timeout(Duration::from_secs(180), child.wait_with_output()).await;
    let secs = t0.elapsed().as_secs_f64();
    let peak = poll.await.unwrap_or(0);
    let card_peak = match card_poll {
        Some(p) => p.await.unwrap_or(0) as f64 / 1024.0,
        None => 0.0,
    };
    let out = out.map_err(|_| "The speech engine did not finish within 3 minutes.".to_string())?.map_err(|e| format!("The speech engine failed: {e}"))?;
    let all = format!("{}\n{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    if let Some(why) = card.then(|| card_failed(&all)).flatten() {
        return Err(why);
    }
    match heard(&all) {
        Some(t) if !t.is_empty() => Ok((t, secs, peak as f64 / 1048576.0, card_peak)),
        Some(_) => Err(NO_SPEECH.into()),
        None => Err(format!("The speech engine gave no text (exit {}).", out.status.code().unwrap_or(-1))),
    }
}

/// the sample rate and the samples of a 16-bit mono PCM WAV
fn pcm16(w: &[u8]) -> Option<(u32, &[u8])> {
    if w.len() < 12 || &w[..4] != b"RIFF" || &w[8..12] != b"WAVE" {
        return None;
    }
    let (mut i, mut rate, mut ok) = (12, 0, false);
    while i + 8 <= w.len() {
        let n = u32::from_le_bytes(w[i + 4..i + 8].try_into().ok()?) as usize;
        let body = &w[i + 8..(i + 8 + n).min(w.len())];
        match &w[i..i + 4] {
            b"fmt " if body.len() >= 16 => {
                rate = u32::from_le_bytes(body[4..8].try_into().ok()?);
                ok = body[..4] == [1, 0, 1, 0] && body[14..16] == [16, 0];
            }
            // a real recording is at most 192 kHz; a made up rate would size the silence pad in gigabytes
            b"data" => return (ok && (1..=192_000).contains(&rate)).then_some((rate, body)),
            _ => {}
        }
        i += 8 + n + (n & 1);
    }
    None
}

fn wav_bytes(rate: u32, pcm: &[u8]) -> Vec<u8> {
    let mut v = Vec::with_capacity(44 + pcm.len());
    v.extend_from_slice(b"RIFF");
    v.extend_from_slice(&(36 + pcm.len() as u32).to_le_bytes());
    v.extend_from_slice(b"WAVEfmt ");
    for x in [16u32.to_le_bytes(), [1, 0, 1, 0], rate.to_le_bytes(), (rate * 2).to_le_bytes(), [2, 0, 16, 0]] {
        v.extend_from_slice(&x);
    }
    v.extend_from_slice(b"data");
    v.extend_from_slice(&(pcm.len() as u32).to_le_bytes());
    v.extend_from_slice(pcm);
    v
}

/// a 10 s recording from the model's own test files (speech repeated with short pauses), to time this computer
fn sample10(model: &Path) -> Result<PathBuf, String> {
    let mut wavs: Vec<PathBuf> = fs::read_dir(model.join("test_wavs"))
        .map_err(|e| format!("The model has no test recordings: {e}"))?
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "wav"))
        .collect();
    wavs.sort();
    let src = fs::read(wavs.first().ok_or("The model has no test recordings.")?).map_err(|e| e.to_string())?;
    let (rate, pcm) = pcm16(&src).ok_or("The model's test recording is not 16-bit mono.")?;
    let want = rate as usize * 2 * 10;
    let mut out = Vec::with_capacity(want + pcm.len());
    while out.len() < want {
        out.extend_from_slice(pcm);
        out.resize(out.len() + rate as usize * 2 * 3 / 10, 0);
    }
    out.truncate(want);
    let f = home().join("sample-10s.wav");
    fs::write(&f, wav_bytes(rate, &out)).map_err(|e| e.to_string())?;
    Ok(f)
}

async fn set_up(id: &'static str) -> Result<(), String> {
    let l = local_engine(id).ok_or("There is no such speech engine.")?;
    let mut c = cfg();
    if ready_for(&c, id).is_none() {
        let suffix = sherpa_suffix(std::env::consts::OS, std::env::consts::ARCH).ok_or("There is no ready build of the speech engine for this system yet.")?;
        let http = local::http()?;
        let dir = home();
        fs::create_dir_all(&dir).map_err(|e| format!("cannot make {}: {e}", dir.display()))?;
        if l.card {
            card_plan(&tokio::task::spawn_blocking(gpus).await.unwrap_or_default(), std::env::consts::OS, std::env::consts::ARCH)?;
            set_up_card(&http, &dir, &mut c).await?;
        } else if !c.bin.as_ref().is_some_and(|b| b.is_file()) {
            JOB.update(|p| p.step = "Looking up the newest speech engine".into());
            let rel = local::get_json(&http, "https://api.github.com/repos/k2-fsa/sherpa-onnx/releases?per_page=10").await?;
            let (name, url, sha) = local::pick_asset(&rel, "sherpa-onnx-v", suffix).ok_or("No sherpa-onnx build for this system in its newest releases.")?;
            let arc = dir.join(&name);
            local::fetch(&JOB, &http, &url, &arc, &sha, "the speech engine (sherpa-onnx)").await?;
            let eng = dir.join(name.trim_end_matches(".tar.bz2"));
            local::unpack(&arc, &eng)?;
            c.bin = Some(local::find_file(&eng, "sherpa-onnx-offline", 3).ok_or("The speech engine archive has no sherpa-onnx-offline.")?);
            let _ = fs::remove_file(&arc);
        }
        // the card and the processor share Whisper's model folder
        if !dir.join(l.asset).join(l.check).is_file() {
            JOB.update(|p| p.step = "Looking up the speech model".into());
            let models = local::get_json(&http, "https://api.github.com/repos/k2-fsa/sherpa-onnx/releases/tags/asr-models").await?;
            let (mname, murl, msha) = model_asset(&models, l).ok_or("The speech model is not listed in sherpa-onnx's releases any more.")?;
            let marc = dir.join(&mname);
            local::fetch(&JOB, &http, &murl, &marc, &msha, &format!("the speech model ({})", l.name)).await?;
            JOB.update(|p| (p.step, p.done, p.total) = ("Unpacking the speech model".into(), 0, 0));
            let (a, into) = (marc.clone(), dir.clone());
            tokio::task::spawn_blocking(move || local::unpack(&a, &into)).await.map_err(|e| e.to_string())??;
            let _ = fs::remove_file(&marc);
        }
        c.models.insert(id.into(), dir.join(l.asset));
        if ready_for(&c, id).is_none() {
            return Err(format!("The speech model archive did not hold {}.", l.check));
        }
    }
    // the person may pick another option or language while this downloads: their newer settings stay
    let (bin, card_bin, models, started_with) = (c.bin.clone(), c.card_bin.clone(), c.models.clone(), c.choice.clone());
    update(|n| {
        (n.bin, n.card_bin, n.models) = (bin, card_bin, models);
        if n.choice == started_with {
            n.choice = Some(id.into());
        }
    })?;
    JOB.update(|p| (p.step, p.done, p.total) = ("Measuring it on this computer".into(), 0, 0));
    if let Some((bin, model)) = ready_for(&c, id) {
        let lang = c.language.clone();
        let measured = match sample10(&model) {
            Ok(wav) => run_engine(&bin, &engine_args(l, &model, lang.as_deref()), std::slice::from_ref(&wav), l.card).await.map(|r| (r, wav)),
            Err(e) => Err(e),
        };
        match measured {
            Ok(((_, secs, gb, card_gb), wav)) => {
                let mut here = json!({"secs": (secs * 10.0).round() / 10.0, "sample_secs": 10, "ram_gb": (gb * 100.0).round() / 100.0});
                if l.card {
                    here["vram_gb"] = json!((card_gb * 100.0).round() / 100.0);
                    // the same build on the processor, so the card's gain shows in numbers
                    let cpu = local_engine("whisper-base").unwrap_or(l);
                    if let Ok((_, s, _, _)) = run_engine(&bin, &engine_args(cpu, &model, lang.as_deref()), &[wav], false).await {
                        here["cpu_secs"] = json!((s * 10.0).round() / 10.0);
                    }
                }
                update(|n| {
                    n.here.insert(id.into(), here);
                })?;
            }
            Err(e) => JOB.say(format!("Measuring did not work: {e}")),
        }
    }
    JOB.say(format!("Ready: {} turns speech into text on this computer.", l.name));
    Ok(())
}

/// the text in sherpa-onnx-offline's JSON result line
fn heard(out: &str) -> Option<String> {
    let parts: Vec<String> =
        out.lines().filter(|l| l.trim_start().starts_with('{')).filter_map(|l| serde_json::from_str::<Value>(l.trim()).ok()?["text"].as_str().map(|t| t.trim().to_string())).collect();
    // one line per piece of the recording, in order
    (!parts.is_empty()).then(|| parts.iter().filter(|t| !t.is_empty()).cloned().collect::<Vec<_>>().join(" "))
}

/// the longest piece the engine gets, in seconds: Parakeet through sherpa-onnx dropped a whole stretch inside a 23 s
/// English recording of two sentences (14 Nov), while each sentence alone came back word for word
const PIECE_SECS: usize = 12;

/// a recording cut into pieces of at most PIECE_SECS, each cut at the quietest 0.2 s between 4 s and PIECE_SECS
/// into the piece, so a cut falls in a pause between words where there is one. The engines make up a word for a piece
/// that holds none ("Uh", "1.0" after a 12.5 s recording whose last 1.5 s were quiet), so: the quiet before the first
/// word and after the last goes, all but half a second; the last piece keeps at least 2 s; and a piece whose loudest
/// 0.2 s stays 30 dB under the recording's loudest is left out (the pauses between words in a real recording sit about
/// 36 dB under its loudest)
fn pieces(s: &[i16], rate: usize) -> Vec<&[i16]> {
    let (max, min, win, step) = (rate * PIECE_SECS, rate * 4, (rate / 5).max(1), (rate / 50).max(1));
    let energy = |w: &[i16]| w.iter().map(|&x| (x as i64 * x as i64) as u64).sum::<u64>();
    let loudest = |p: &[i16]| p.chunks(win).map(energy).max().unwrap_or(0);
    let top = loudest(s);
    let words = |w: &[i16]| energy(w) * 1000 >= top;
    let (first, last) = (s.chunks(win).position(words).unwrap_or(0), s.chunks(win).rposition(words).unwrap_or(0));
    let s = &s[(first * win).saturating_sub(rate / 2)..((last + 1) * win + rate / 2).min(s.len())];
    let (mut out, mut start) = (vec![], 0);
    while s.len() - start > max {
        let last = (start + max - win).min(s.len() - rate * 2 - win);
        let cut = (start + min..=last).step_by(step).min_by_key(|&i| energy(&s[i..i + win])).map_or(start + max, |i| i + win / 2);
        out.push(&s[start..cut]);
        start = cut;
    }
    out.push(&s[start..]);
    out.retain(|p| loudest(p) * 1000 >= top);
    out
}

/// 16-bit mono PCM in a plain WAV header, what the engine reads
fn wav16(rate: u32, s: &[i16]) -> Vec<u8> {
    let n = (s.len() * 2) as u32;
    let mut w = Vec::with_capacity(44 + n as usize);
    w.extend_from_slice(b"RIFF");
    w.extend_from_slice(&(36 + n).to_le_bytes());
    w.extend_from_slice(b"WAVEfmt ");
    for v in [16u32.to_le_bytes(), [1, 0, 1, 0], rate.to_le_bytes(), (rate * 2).to_le_bytes(), [2, 0, 16, 0]] {
        w.extend_from_slice(&v);
    }
    w.extend_from_slice(b"data");
    w.extend_from_slice(&n.to_le_bytes());
    s.iter().for_each(|x| w.extend_from_slice(&x.to_le_bytes()));
    w
}

/// one recording to text: hi.ai writes the WAV, the engine reads it and prints one JSON line
pub async fn transcribe(wav: &[u8]) -> Result<String, String> {
    let c = cfg();
    if c.choice.as_deref() == Some("cloud") {
        let cloud = c.cloud.ok_or("The speech service is not set up. Pick it again on Setup, under Voice.")?;
        return cloud_text(&cloud, wav, c.language.as_deref()).await;
    }
    let (l, bin, model, lang) = current().ok_or("No speech engine is set up yet. Pick one on Setup, under Voice.")?;
    // the memory check starts a program off Linux, so it stays off the async threads
    let need = l.ram_gb;
    tokio::task::spawn_blocking(move || local::fits_now("Speech to text", need)).await.map_err(|e| e.to_string())??;
    let (rate, data) = pcm16(wav).ok_or("That was not a 16-bit WAV recording.")?;
    let samples: Vec<i16> = data.as_chunks::<2>().0.iter().map(|b| i16::from_le_bytes(*b)).collect();
    static N: AtomicU64 = AtomicU64::new(0);
    let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let files = Pieces((0..pieces(&samples, rate as usize).len()).map(|k| home().join(format!("rec-{}-{n}-{k}.wav", std::process::id()))).collect());
    // half a second of silence around each piece: Parakeet returned nothing for a clip that ended mid-word (14 Nov)
    let pad = vec![0i16; rate as usize / 2];
    let wrote = pieces(&samples, rate as usize).iter().zip(&files.0).try_for_each(|(p, f)| fs::write(f, wav16(rate, &[&pad[..], p, &pad[..]].concat())));
    let r = match wrote {
        Ok(()) => run_picked(l, &bin, &model, lang.as_deref(), &files.0).await,
        Err(e) => Err(e.to_string()),
    };
    r
}

/// a recording's pieces go when the request ends, also when the page closed before the answer
struct Pieces(Vec<PathBuf>);
impl Drop for Pieces {
    fn drop(&mut self) {
        self.0.iter().for_each(|f| drop(fs::remove_file(f)));
    }
}

/// on the card when it is picked and has room for the job now, else on the processor with the same build and model
async fn run_picked(l: &Local, bin: &Path, model: &Path, lang: Option<&str>, files: &[PathBuf]) -> Result<String, String> {
    if !l.card {
        return run_engine(bin, &engine_args(l, model, lang), files, false).await.map(|r| r.0);
    }
    let cards = tokio::task::spawn_blocking(gpus).await.unwrap_or_default();
    let tried = match card_plan(&cards, std::env::consts::OS, std::env::consts::ARCH).and_then(|(name, _, free)| local::fits_card_now("Speech to text", &name, l.vram_gb, free)) {
        Ok(()) => run_engine(bin, &engine_args(l, model, lang), files, true).await,
        Err(e) => Err(e),
    };
    match tried {
        Err(e) if e != NO_SPEECH => {
            eprintln!("voice: {e} It writes on the processor this time.");
            run_engine(bin, &engine_args(local_engine("whisper-base").unwrap_or(l), model, lang), files, false).await.map(|r| r.0)
        }
        r => r.map(|r| r.0),
    }
}

fn status_for(e: &str, c: &Cfg, hex_avail: bool, has_sherpa: bool, local_ready: bool) -> Value {
    let cloud = e == "local" && c.choice.as_deref() == Some("cloud") && c.cloud.is_some();
    let can = match e {
        "hex" => hex_avail,
        "off" => false,
        _ => cloud || has_sherpa,
    };
    json!({"available": can, "engine": e, "ready": local_ready || cloud})
}

/// what the page needs to show Speak: the engine, and whether it is set up and can run here
pub fn status() -> Value {
    let e = engine();
    let c = cfg();
    let has_sherpa = sherpa_suffix(std::env::consts::OS, std::env::consts::ARCH).is_some();
    status_for(e, &c, available(), has_sherpa, current().is_some())
}

/// the Setup flow's voice fact: nothing picked yet, off, or the picked engine can run here (a check that has not run counts as not usable)
pub(crate) fn flow_choice(path: &std::ffi::OsStr) -> crate::steps::Chosen {
    let c = cfg();
    voice_fact(c.choice.as_deref(), |id| match id {
        "hex" => crate::verify::checked_installed(&tool(), path),
        "cloud" => c.cloud.is_some(),
        id => ready_for(&c, id).is_some(),
    })
}

fn voice_fact(choice: Option<&str>, usable: impl Fn(&str) -> bool) -> crate::steps::Chosen {
    use crate::steps::Chosen;
    match choice {
        None => Chosen::Nothing,
        Some("off") => Chosen::Ready,
        Some(id) if usable(id) => Chosen::Ready,
        Some(_) => Chosen::NotReady,
    }
}

/// Setup's Voice step: every option with its facts, the one that fits this computer, and the person's pick
pub fn options() -> Value {
    let c = cfg();
    let ram = ram_gb();
    let cpus = std::thread::available_parallelism().map_or(1, |n| n.get());
    let can = sherpa_suffix(std::env::consts::OS, std::env::consts::ARCH).is_some();
    let cards = gpus();
    let card = card_plan(&cards, std::env::consts::OS, std::env::consts::ARCH);
    let mut list = vec![
        json!({"id": "off", "name": "Off: type only", "good_for": "No speech to text. Turn it on here any time.", "runs": "Nothing runs. Speak is hidden.", "privacy": "The microphone is never used.", "cost": "Free", "ready": true}),
    ];
    if can {
        // the card's option shows whenever a card is found: with its build, or with the reason it stays unused
        list.extend(LOCALS.iter().filter(|l| !l.card || !cards.is_empty()).map(|l| {
            let mut o = json!({"id": l.id, "name": l.name, "runs": "This computer, on the processor", "download_mb": l.download_mb, "ram_gb": l.ram_gb, "secs": l.secs,
                "sample_secs": REF_SAMPLE_SECS, "measured_on": "a 28-thread desktop, 2 threads", "here": c.here.get(l.id), "languages": l.languages,
                "good_for": l.good_for, "cost": "Free", "privacy": "The recording stays on this computer.", "ready": ready_for(&c, l.id).is_some()});
            if l.card {
                o["vram_gb"] = json!(l.vram_gb);
                o["build"] = json!(CARD_BUILD_TEXT);
                match &card {
                    Ok((name, total, free)) => {
                        let mem = match (total, free) {
                            (Some(t), Some(f)) => format!(" ({t} GB, {f} GB free now)"),
                            (Some(t), None) => format!(" ({t} GB)"),
                            _ => String::new(),
                        };
                        o["runs"] = json!(format!("This computer, on the {name}{mem}"));
                    }
                    Err(why) => {
                        o["runs"] = json!("Not on this computer");
                        o["blocked"] = json!(why);
                    }
                }
            }
            o
        }));
    }
    let card_fits = card.as_ref().is_ok_and(|(_, _, free)| free.is_none_or(|f| f >= local_engine("whisper-base-card").map_or(0.0, |l| l.vram_gb)));
    let cards: Vec<String> = cards.iter().map(|g| format!("{}{}", g["name"].as_str().unwrap_or("a graphics card"), g["vram_gb"].as_f64().map(|v| format!(" ({v} GB)")).unwrap_or_default())).collect();
    // S70: the person's own service; picked only by them, never recommended, and the card says where the audio goes
    let cl = c.cloud.as_ref();
    list.push(json!({"id": "cloud", "name": "A speech service you name", "runs": "A service on the internet that takes OpenAI style recordings, with your key",
        "good_for": "Any computer, also a slow one. The languages are the service's.", "cost": "The service's own price",
        "privacy": "The recording leaves this computer: it goes to that service, and its rules apply.", "ready": cl.is_some(),
        "base": cl.map(|x| x.base.clone()), "model": cl.map(|x| x.model.clone())}));
    if available() {
        list.push(json!({"id": "hex", "name": "Hex, installed here", "runs": "This computer, through the Hex app", "privacy": "Hex writes the text on this computer.", "cost": "Free", "ready": true}));
    }
    // lead's choice, for Jo's review: a card that can write and has room for it now is recommended over the processor
    let recommended = match (can, card_fits) {
        (false, _) => "off",
        (true, true) => "whisper-base-card",
        (true, false) => recommend(ram.unwrap_or(0.0), cpus),
    };
    json!({"ram_gb": ram.map(|r| (r * 10.0).round() / 10.0), "cpus": cpus, "cards": cards, "recommended": recommended,
        "choice": c.choice, "language": c.language, "options": list})
}

pub async fn options_route(State(app): State<Arc<App>>, headers: HeaderMap) -> Response {
    if let Err(r) = board::guard_read(&app, &headers) {
        return r.into_response();
    }
    Json(tokio::task::spawn_blocking(options).await.unwrap_or_default()).into_response()
}

#[derive(Deserialize)]
pub struct Choose {
    choice: String,
    #[serde(default)]
    language: Option<String>,
    /// "cloud": the service's address, its model and the key (kept by S64's rule, never in voice.json)
    #[serde(default)]
    base: String,
    #[serde(default)]
    model: String,
    #[serde(default)]
    key: String,
    #[serde(default)]
    file_ok: bool,
}

/// the person's pick: off and Hex are saved at once; a built-in engine downloads only now, with its progress
pub async fn choose(State(app): State<Arc<App>>, headers: HeaderMap, Json(r): Json<Choose>) -> Response {
    if let Err(e) = board::guard(&app, &headers) {
        return e.into_response();
    }
    let bad = |e: &str| (StatusCode::BAD_REQUEST, Json(json!({"error": e}))).into_response();
    let mut c = cfg();
    c.language = r.language.filter(|l| (2..=3).contains(&l.len()) && l.chars().all(|c| c.is_ascii_lowercase()));
    match (r.choice.as_str(), local_engine(&r.choice)) {
        ("hex", _) if !available() => bad("Hex is not installed here."),
        ("cloud", _) => {
            let (base, model, key) = (r.base.trim().trim_end_matches('/').to_string(), r.model.trim().to_string(), r.key.trim().to_string());
            let local = crate::term::is_local_http(&base);
            if model.is_empty() || !(base.starts_with("https://") || base.starts_with("http://")) {
                return bad("Give the service's address (it starts with https://) and its model.");
            }
            if !local && base.starts_with("http://") {
                return bad("A recording and a key go only over https, or to a service on this computer.");
            }
            // the page empties the key field after a save: an empty key keeps the one kept for this same address
            let mut key_at = c.cloud.as_ref().filter(|o| o.base == base).and_then(|o| o.key_at.clone());
            if !key.is_empty() {
                match crate::keys::keep("voice-cloud", &key, r.file_ok) {
                    Ok(k) => key_at = Some(k.at()),
                    Err(crate::keys::Fail::NoKeyring(why)) => return Json(json!({"ask": format!("{why} Keep the key in a file only you can read instead?"), "no_keyring": true})).into_response(),
                    Err(crate::keys::Fail::Other(e)) => return bad(&e),
                }
            }
            c.choice = Some("cloud".into());
            c.cloud = Some(Cloud { base, model, key_at });
            match save(&c) {
                Ok(()) => Json(options()).into_response(),
                Err(e) => bad(&e),
            }
        }
        ("off" | "hex", _) => {
            c.choice = Some(r.choice);
            match save(&c) {
                Ok(()) => Json(options()).into_response(),
                Err(e) => bad(&e),
            }
        }
        (_, Some(_)) if JOB.snapshot().running => bad("A speech engine is being set up; wait until it ends."),
        (_, Some(l)) => match save(&c) {
            Ok(()) => (StatusCode::ACCEPTED, Json(JOB.begin(set_up(l.id)))).into_response(),
            Err(e) => bad(&e),
        },
        _ => bad("There is no such voice option."),
    }
}

pub async fn setup_state(State(app): State<Arc<App>>, headers: HeaderMap) -> Response {
    if let Err(r) = board::guard_read(&app, &headers) {
        return r.into_response();
    }
    let mut v = serde_json::to_value(JOB.snapshot()).unwrap_or_default();
    v["ready"] = json!(current().is_some());
    Json(v).into_response()
}

pub async fn text_route(State(app): State<Arc<App>>, headers: HeaderMap, body: Bytes) -> Response {
    if let Err(r) = board::guard(&app, &headers) {
        return r.into_response();
    }
    match transcribe(&body).await {
        Ok(t) => Json(json!({"text": t})).into_response(),
        Err(e) => (StatusCode::BAD_REQUEST, Json(json!({"error": e}))).into_response(),
    }
}

/// the dictation command; `HI_AI_VOICE` points at another one with the same CLI
fn tool() -> String {
    std::env::var("HI_AI_VOICE").unwrap_or_else(|_| "hex".into())
}

/// true when the dictation command is installed, so the page can offer the button
pub fn available() -> bool {
    available_in(&std::env::var_os("PATH").unwrap_or_default())
}

/// the same on a given PATH; the engine decides, with HI_AI_VOICE (a name or a path) as the program
pub(crate) fn available_in(path: &std::ffi::OsStr) -> bool {
    crate::verify::state_at("hex", &tool(), path).is_some_and(|p| p.state == crate::verify::State::Installed)
}

pub async fn start() -> Result<(), String> {
    let t = tool();
    ensure_running(&t, Duration::from_secs(30)).await?;
    run(&t, &["dictation", "start", "--json"]).await.map(|_| ())
}

/// one start at a time, so two quick presses never leave two Hex running
static STARTING: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// Starts Hex in the background (`hex service`, no window) when it does not answer, and waits until it does.
/// A Hex the person started stays theirs: it answers, so nothing is started and nothing is ever stopped here.
/// shortcut: a Hex that never answers is killed through the process hi.ai started; behind `setsid` that may be a wrapper, so a stuck Hex could stay, fix when seen
async fn ensure_running(tool: &str, limit: Duration) -> Result<(), String> {
    let _one = STARTING.lock().await;
    match run(tool, &["status", "--json"]).await {
        Err(e) if e == NOT_RUNNING => {}
        r => return r.map(|_| ()),
    }
    let mut cmd = std::process::Command::new(tool);
    cmd.arg("service").stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null());
    let mut child = crate::desktop::detached(cmd)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .map_err(|e| format!("Hex could not be started: {e}."))?;
    let end = tokio::time::Instant::now() + limit;
    while tokio::time::Instant::now() < end {
        tokio::time::sleep(Duration::from_millis(300)).await;
        if let Ok(Some(code)) = child.try_wait() {
            // the service ends at once when it cannot run, for example without a desktop session or a microphone
            return Err(format!("Hex was started but stopped again at once (exit {}). Run `hex logs` to see why.", code.code().unwrap_or(-1)));
        }
        if run(tool, &["status", "--json"]).await.is_ok() {
            std::thread::spawn(move || child.wait());
            return Ok(());
        }
    }
    let _ = child.kill();
    let _ = child.wait();
    Err(format!("Hex was started but did not answer within {} seconds.", limit.as_secs()))
}

/// stops the recording and returns what was said
pub async fn stop() -> Result<String, String> {
    text(&run(&tool(), &["dictation", "stop", "--print", "--json"]).await?)
}

fn text(v: &Value) -> Result<String, String> {
    match v["text"].as_str().map(str::trim) {
        Some(t) if v["status"] == "transcript" && !t.is_empty() => Ok(t.to_string()),
        _ => Err(NO_SPEECH.into()),
    }
}

const NOT_RUNNING: &str = "Hex is not running.";
const NO_SPEECH: &str = "No speech was heard. Try again a little closer to the microphone.";

async fn run(tool: &str, args: &[&str]) -> Result<Value, String> {
    let mut c = tokio::process::Command::new(tool);
    c.args(args).stdin(std::process::Stdio::null()).kill_on_drop(true);
    // Hex waits up to 60 s for a transcript
    let out = tokio::time::timeout(Duration::from_secs(70), c.output())
        .await
        .map_err(|_| "The dictation did not answer within 70 seconds.".to_string())?
        .map_err(|e| format!("The dictation app could not start: {e}. Install Hex or set HI_AI_VOICE."))?;
    reply(out.status.code(), &String::from_utf8_lossy(&out.stdout))
}

/// Hex's exit codes and JSON reply as one result with a plain message
fn reply(code: Option<i32>, stdout: &str) -> Result<Value, String> {
    let v: Value = serde_json::from_str(stdout.trim()).unwrap_or(Value::Null);
    match (code, v["code"].as_str()) {
        (Some(0), _) if v["status"] != "error" => Ok(v),
        (Some(3), _) | (_, Some("not-running")) => Err(NOT_RUNNING.into()),
        (Some(4), _) | (_, Some("no-speech")) => Err(NO_SPEECH.into()),
        (_, Some("not-recording")) => Err("Nothing was recording. Press Speak first.".into()),
        _ => Err(v["message"].as_str().map_or_else(|| format!("The dictation failed (exit {}).", code.unwrap_or(-1)), String::from)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_flow_reads_the_voice_pick() {
        use crate::steps::Chosen;
        assert_eq!(voice_fact(None, |_| true), Chosen::Nothing, "no pick is no choice");
        assert_eq!(voice_fact(Some("off"), |_| false), Chosen::Ready, "off counts as ready");
        assert_eq!(voice_fact(Some("hex"), |_| true), Chosen::Ready);
        assert_eq!(voice_fact(Some("local"), |_| false), Chosen::NotReady, "picked but not installed");
    }

    /// S70 cloud: one multipart request with the model, the language and the WAV byte for byte, the key as a bearer
    #[tokio::test]
    async fn a_cloud_service_gets_the_recording_and_its_text_comes_back() {
        use std::io::{Read, Write};
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}/v1", l.local_addr().unwrap());
        let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::<Vec<u8>>::new()));
        let s2 = seen.clone();
        std::thread::spawn(move || {
            for (k, mut c) in l.incoming().flatten().enumerate() {
                let mut all = vec![];
                let mut buf = [0u8; 65536];
                // read until the closing boundary line, the end of the form
                while let Ok(n) = c.read(&mut buf) {
                    all.extend_from_slice(&buf[..n]);
                    if n == 0 || all.windows(4).rev().take(64).any(|w| w == b"--\r\n") {
                        break;
                    }
                }
                s2.lock().unwrap().push(all);
                let (status, body) = [("200 OK", r#"{"text": " Hello there. "}"#), ("401 Unauthorized", r#"{"error": {"message": "bad key"}}"#), ("200 OK", r#"{"text": ""}"#)][k.min(2)];
                let _ = write!(c, "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
            }
        });
        let d = crate::agent::tests::tmp("voice-cloud");
        fs::write(d.join("key"), "k-voice\n").unwrap();
        let cloud = Cloud { base: base.clone(), model: "m1".into(), key_at: Some(d.join("key").display().to_string()) };
        let wav = wav16(16000, &[1, -2, 3, 0x0d0a, 0x2d2d]);
        assert_eq!(cloud_text(&cloud, &wav, Some("de")).await.unwrap(), "Hello there.");
        let req = seen.lock().unwrap()[0].clone();
        let text = String::from_utf8_lossy(&req).to_string();
        assert!(text.starts_with("POST /v1/audio/transcriptions ") && text.to_lowercase().contains("authorization: bearer k-voice"), "{text}");
        assert!(text.contains("name=\"model\"\r\n\r\nm1\r\n") && text.contains("name=\"language\"\r\n\r\nde\r\n") && text.contains("filename=\"speech.wav\""));
        assert!(req.windows(wav.len()).any(|w| w == wav.as_slice()), "the WAV arrives byte for byte");
        assert!(cloud_text(&cloud, &wav, None).await.unwrap_err().contains("401 Unauthorized: bad key"));
        assert_eq!(cloud_text(&cloud, &wav, None).await.unwrap_err(), NO_SPEECH);
        let _ = fs::remove_dir_all(d);
    }

    #[test]
    fn the_engine_build_the_model_and_the_text_are_read_from_real_shapes() {
        // shapes as GitHub listed them and as sherpa-onnx's docs show its output, 14 Nov 2026
        let rel = json!([
            {"tag_name": "fa-models", "assets": [{"name": "x.tar.bz2", "browser_download_url": "u0", "digest": "sha256:00"}]},
            {"tag_name": "v2.0.1", "assets": [
                {"name": "sherpa-onnx-v2.0.1-linux-x64-shared-no-tts-lib.tar.bz2", "browser_download_url": "u1", "digest": "sha256:11"},
                {"name": "sherpa-onnx-v2.0.1-linux-x64-shared-no-tts.tar.bz2", "browser_download_url": "u2", "digest": "sha256:22"}]}
        ]);
        let pick = |s| local::pick_asset(&rel, "sherpa-onnx-v", s).map(|a| a.1);
        assert_eq!(pick(sherpa_suffix("linux", "x86_64").unwrap()).as_deref(), Some("u2"));
        assert_eq!(sherpa_suffix("windows", "x86_64"), None);
        // Whisper's older uploads have no digest, so its pinned sha256 counts; the English-only .en archive is not it
        let models = json!({"tag_name": "asr-models", "assets": [
            {"name": "sherpa-onnx-nemo-parakeet-tdt-0.6b-v2-int8.tar.bz2", "browser_download_url": "m2", "digest": "sha256:aa"},
            {"name": "sherpa-onnx-nemo-parakeet-tdt-0.6b-v3-int8.tar.bz2", "browser_download_url": "m3", "digest": "sha256:bb"},
            {"name": "sherpa-onnx-whisper-base.en.tar.bz2", "browser_download_url": "w-en", "digest": null},
            {"name": "sherpa-onnx-whisper-base.tar.bz2", "browser_download_url": "w", "digest": null}]});
        assert_eq!(model_asset(&models, &LOCALS[0]).map(|a| (a.1, a.2)), Some(("m3".into(), "bb".into())));
        assert_eq!(model_asset(&models, &LOCALS[1]).map(|a| (a.1, a.2)), Some(("w".into(), LOCALS[1].sha256.unwrap().into())));
        let out =
            "Started\n\nDone!\n\n./x/test_wavs/en.wav\n{\"lang\": \"\", \"emotion\": \"\", \"text\": \" Ask not what your country can do for you.\", \"timestamps\": [0.00]}\n----\nnum threads: 2";
        assert_eq!(heard(out).as_deref(), Some("Ask not what your country can do for you."));
        assert_eq!(heard("no result here"), None);
        assert_eq!(heard("{\"text\": \"One.\"}\nlog line\n{\"text\": \" Two.\"}").as_deref(), Some("One. Two."), "pieces join in order");
        // 30 s of loud sound at 16 kHz with a pause at 10.5 s: the first cut lands in the pause, every piece is at most
        // 12 s, and nothing is lost
        let rate = 16000;
        let mut a: Vec<i16> = (0..rate * 30).map(|i| if i % 2 == 0 { 8000 } else { -8000 }).collect();
        a[rate * 21 / 2..rate * 11].iter_mut().for_each(|x| *x = 0);
        let p = pieces(&a, rate);
        assert!(p.len() >= 3 && p.iter().all(|x| x.len() <= rate * 12), "{:?}", p.iter().map(|x| x.len()).collect::<Vec<_>>());
        assert!((rate * 21 / 2..rate * 11).contains(&p[0].len()), "cut in the pause: {}", p[0].len());
        assert_eq!(p.iter().map(|x| x.len()).sum::<usize>(), a.len());
        assert_eq!(pieces(&a[..rate * 5], rate).len(), 1);
        // 11 s of speech and 1.5 s of quiet before Stop: one piece, the speech whole and half a second of the quiet
        let mut b: Vec<i16> = (0..rate * 25 / 2).map(|i| if i % 2 == 0 { 8000 } else { -8000 }).collect();
        b[rate * 11..].iter_mut().for_each(|x| *x = 3);
        let p = pieces(&b, rate);
        assert_eq!(p.iter().map(|x| x.len()).collect::<Vec<_>>(), [rate * 23 / 2]);
        // 12.4 s of speech without a pause: the last piece is no scrap
        let p = pieces(&a[..rate * 62 / 5], rate);
        assert!(p.len() == 2 && p[1].len() >= rate * 2, "{:?}", p.iter().map(|x| x.len()).collect::<Vec<_>>());
        // a long pause in the middle of a long recording: the piece that holds only the pause is left out, the speech is all there
        let mut c: Vec<i16> = (0..rate * 30).map(|i| if i % 2 == 0 { 8000 } else { -8000 }).collect();
        c[rate * 9..rate * 20].iter_mut().for_each(|x| *x = 3);
        let p = pieces(&c, rate);
        assert!(p.iter().all(|x| x.contains(&8000)), "every piece holds speech: {:?}", p.iter().map(|x| x.len()).collect::<Vec<_>>());
        assert_eq!(p.iter().map(|x| x.iter().filter(|&&v| v == 8000).count()).sum::<usize>(), c.iter().filter(|&&v| v == 8000).count());
        let w = wav16(16000, &[1, -2, 3]);
        assert_eq!(pcm16(&w), Some((16000, &[1u8, 0, 254, 255, 3, 0][..])));
        assert_eq!(pcm16(&wav16(400_000, &[1])), None, "a made up rate is no recording");
    }

    #[tokio::test]
    async fn only_a_wav_reaches_the_engine() {
        // without a set-up engine it says how to get one; a set-up one gets only WAV bytes
        if current().is_none() {
            assert!(transcribe(b"RIFF....WAVEfmt ").await.unwrap_err().contains("set up yet"));
        } else {
            assert!(transcribe(b"<html>").await.unwrap_err().contains("not a WAV"));
        }
    }

    #[test]
    fn the_pick_the_memory_limit_and_the_sample_are_read_right() {
        // the S70 layout becomes a Parakeet pick; a new file has no pick, so nothing downloads by itself
        let old = read_cfg(r#"{"bin": "/v/bin/sherpa-onnx-offline", "model": "/v/parakeet"}"#);
        assert_eq!((old.choice.as_deref(), old.models.get("parakeet").map(|p| p.display().to_string())), (Some("parakeet"), Some("/v/parakeet".into())));
        assert!(read_cfg("").choice.is_none() && !serde_json::to_string(&old).unwrap().contains("\"model\""));
        // a cgroup limit on the way up counts; "max" is no limit
        let files = |p: &Path| match p.to_str()?.replace('\\', "/").as_str() {
            "/sys/fs/cgroup/user.slice/user-1001.slice/memory.max" => Some("3221225472\n".to_string()),
            "/sys/fs/cgroup/user.slice/memory.max" => Some("max\n".to_string()),
            _ => None,
        };
        assert_eq!(crate::setup::cgroup_limit("0::/user.slice/user-1001.slice/session-4.scope\n", files), Some(3221225472.0));
        assert_eq!(crate::setup::cgroup_limit("0::/system.slice/x.service\n", files), None);
        assert_eq!((recommend(3.0, 8), recommend(16.0, 2), recommend(7.6, 4)), ("whisper-base", "whisper-base", "parakeet"));
        assert_eq!(hwm_kb("Name:\tx\nVmHWM:\t  889536 kB\nVmRSS:\t 1 kB\n"), Some(889536));
        // a 16-bit mono WAV round trip, and a stereo one refused
        let w = wav_bytes(16000, &[1, 0, 2, 0]);
        assert_eq!(pcm16(&w), Some((16000, &[1u8, 0, 2, 0][..])));
        let mut stereo = w.clone();
        stereo[22] = 2;
        assert_eq!(pcm16(&stereo), None);
        // Whisper gets the picked language, Parakeet finds it by itself
        let wb = engine_args(&LOCALS[1], Path::new("/m"), Some("de"));
        let tokens = format!("--tokens={}", Path::new("/m").join("base-tokens.txt").display());
        assert!(wb.contains(&"--whisper-language=de".to_string()) && wb.contains(&tokens));
        assert!(!engine_args(&LOCALS[0], Path::new("/m"), Some("de")).iter().any(|a| a.contains("language")));
    }

    #[test]
    fn a_card_run_that_failed_or_fell_back_to_the_processor_is_not_taken_for_silence_or_for_the_card() {
        // what sherpa-onnx 2.0.1's CUDA build printed on the agents computer on 16 Nov 2026, exit 0 both times: without
        // cuDNN an empty text, without NVIDIA's libraries the text from the processor
        let no_cudnn = "Started\n[E:onnxruntime:, sequential_executor.cc:671 ExecuteKernel] Non-zero status code\nsherpa-onnx/csrc/offline-recognizer-whisper-impl.h:DecodeStream:141 \nCaught exception:\nNon-zero status code returned while running Conv node. Name:'/audioEncoder/conv1/Conv' Status Message: RequireCudnnHandle\nReturn an empty result.\n{\"lang\": \"\", \"text\": \"\", \"tokens\":[]}\n";
        let no_libs = "Creating recognizer ...\nsherpa-onnx/csrc/session.cc:AppendCudaProviderV2:198 Failed to enable CUDA: libcublasLt.so.13: cannot open shared object file\n. Available providers: TensorrtExecutionProvider, CUDAExecutionProvider, CPUExecutionProvider, . Fallback to cpu\n{\"text\": \"After early nightfall\"}\n";
        assert_eq!(heard(no_cudnn).as_deref(), Some(""), "read alone, this is silence");
        assert!(card_failed(no_cudnn).is_some_and(|e| e.contains("Conv node")));
        assert!(card_failed(no_libs).is_some_and(|e| e.contains("did not load")));
        assert_eq!(card_failed("Started\n{\"text\": \"hello\"}\n"), None);
        // the card memory of the engine's own process, from nvidia-smi's list of processes
        assert_eq!((card_mib("2332874, 930\n17, 12\n", 2332874), card_mib("No running processes found\n", 1)), (Some(930), None));
        // the card gets the full precision files and CUDA; the processor keeps int8
        let a = engine_args(local_engine("whisper-base-card").unwrap(), Path::new("/m"), None);
        assert!(a.contains(&"--provider=cuda".to_string()) && a.iter().any(|x| x.ends_with("base-encoder.onnx")), "{a:?}");
        assert!(!engine_args(&LOCALS[1], Path::new("/m"), None).iter().any(|x| x.contains("provider")));
    }

    #[test]
    fn every_kind_of_card_gets_the_build_or_the_reason_it_stays_unused() {
        let nv = |cap: Value, driver: &str| json!({"name": "NVIDIA GeForce GTX 1650", "vendor": "nvidia", "vram_gb": 4.0, "free_vram_gb": 3.9, "compute_cap": cap, "driver": driver});
        let intel = json!({"name": "Intel Arc Pro B60", "vendor": "intel", "vram_gb": 24.0, "free_vram_gb": null});
        assert_eq!(card_plan(&[intel.clone(), nv(json!(7.5), "615.78.08")], "linux", "x86_64"), Ok(("NVIDIA GeForce GTX 1650".into(), Some(4.0), Some(3.9))));
        let why = |g: Vec<Value>, os: &str, arch: &str| card_plan(&g, os, arch).unwrap_err();
        let reasons = [
            (why(vec![nv(json!(6.1), "615.78.08")], "linux", "x86_64"), "older than"),
            (why(vec![nv(json!(7.5), "550.120")], "linux", "x86_64"), "550.120"),
            (why(vec![nv(Value::Null, "")], "linux", "x86_64"), "does not say"),
            (why(vec![nv(json!(8.7), "615.78.08")], "linux", "aarch64"), "tested build"),
            (why(vec![intel], "linux", "x86_64"), "Intel cards"),
            (why(vec![json!({"name": "AMD graphics", "vendor": "amd"})], "linux", "x86_64"), "AMD cards"),
            (why(vec![json!({"name": "Apple graphics", "vendor": "apple"})], "macos", "aarch64"), "Metal"),
            (why(vec![], "linux", "x86_64"), "No graphics card"),
        ];
        for (r, has) in reasons {
            assert!(r.contains(has) && r.ends_with("writes on the processor."), "{r}");
        }
    }

    #[test]
    fn the_card_build_and_nvidias_libraries_are_picked_by_exact_name_with_their_makers_sums() {
        // sherpa-onnx lists a CUDA 12 build beside the CUDA 13 one; the libraries below are CUDA 13's
        let rel = json!({"tag_name": "v2.0.1", "assets": [
            {"name": "sherpa-onnx-v2.0.1-cuda-12.x-cudnn-9.x-onnxruntime1.28.2-linux-x64-gpu.tar.bz2", "browser_download_url": "c12", "digest": "sha256:aa"},
            {"name": CARD_BUILD, "browser_download_url": "c13", "digest": "sha256:40ca"}]});
        assert_eq!(local::pick_asset(&json!([rel]), CARD_BUILD, ""), Some((CARD_BUILD.into(), "c13".into(), "40ca".into())));
        let part = |p: &str, sha: &str| json!({"linux-x86_64": {"relative_path": p, "sha256": sha, "size": "1"}});
        let cuda = json!({"release_date": "2026-11-04", "cuda_cudart": part("cuda_cudart/a.tar.xz", "26ca"), "libcublas": part("libcublas/b.tar.xz", "6da2"), "libcurand": part("libcurand/c.tar.xz", "b583")});
        let cudnn =
            json!({"cudnn": {"linux-x86_64": {"cuda12": {"relative_path": "cudnn/x_cuda12.tar.xz", "sha256": "bcd9"}, "cuda13": {"relative_path": "cudnn/x_cuda13.tar.xz", "sha256": "324d"}}}});
        let p = nvidia_parts(&cuda, &cudnn).unwrap();
        assert_eq!(p[0], (format!("{CUDA_BASE}cuda_cudart/a.tar.xz"), "26ca".into()));
        assert_eq!(p[3], (format!("{CUDNN_BASE}cudnn/x_cuda13.tar.xz"), "324d".into()), "cuDNN comes last, for CUDA 13");
        // a list that misses one gives nothing, so nothing is set up half
        assert!(nvidia_parts(&json!({"cuda_cudart": cuda["cuda_cudart"].clone()}), &cudnn).is_none());
    }

    #[test]
    fn hex_replies_become_text_or_a_plain_message() {
        let ok = reply(Some(0), r#"{"version": 4, "status": "transcript", "text": " Ship it. "}"#).unwrap();
        assert_eq!(text(&ok).unwrap(), "Ship it.");
        assert!(text(&serde_json::json!({"status": "transcript", "text": "  "})).is_err());
        assert_eq!(reply(Some(3), "").unwrap_err(), NOT_RUNNING);
        assert!(reply(Some(1), r#"{"version":4,"status":"error","code":"not-running","message":"x"}"#).unwrap_err().contains("not running"));
        assert!(reply(Some(4), "").unwrap_err().contains("No speech"));
        assert!(reply(Some(1), r#"{"version":4,"status":"error","code":"not-recording","message":"x"}"#).unwrap_err().contains("Press Speak"));
        assert_eq!(reply(Some(1), r#"{"version":4,"status":"error","code":"busy","message":"Busy now"}"#).unwrap_err(), "Busy now");
        assert!(reply(Some(1), "").unwrap_err().contains("exit 1"));
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_fake_dictation_app_round_trip() {
        let dir = std::env::temp_dir().join(format!("hi-ai-voice-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let fake = dir.join("fake-hex");
        crate::write_script(&fake, "#!/bin/sh\ncase \"$2\" in start) echo '{\"version\":4,\"status\":\"done\",\"changed\":true}';; stop) echo '{\"version\":4,\"status\":\"transcript\",\"text\":\"a landing page for a bakery\"}';; esac\n");
        let f = fake.to_str().unwrap();
        assert!(run(f, &["dictation", "start", "--json"]).await.is_ok());
        assert_eq!(text(&run(f, &["dictation", "stop", "--print", "--json"]).await.unwrap()).unwrap(), "a landing page for a bakery");
        std::fs::remove_dir_all(&dir).ok();
    }

    /// a stand-in for hex: `status` answers once `up` exists, `service` writes the lines of `service` and counts its starts
    #[cfg(unix)]
    fn stand_in(name: &str, service: &str) -> (std::path::PathBuf, String) {
        let dir = std::env::temp_dir().join(format!("hi-ai-hex-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let d = dir.display();
        let script = format!(
            "#!/bin/sh\ncd '{d}'\ncase \"$1\" in status) if [ -f up ]; then echo '{{\"version\":4,\"status\":\"ok\"}}'; else echo '{{\"version\":4,\"status\":\"error\",\"code\":\"not-running\"}}'; exit 3; fi;; service) echo x >> starts; {service};; esac\n"
        );
        crate::write_script(&dir.join("fake-hex"), &script);
        let tool = dir.join("fake-hex").display().to_string();
        (dir, tool)
    }

    #[cfg(unix)]
    fn starts(dir: &std::path::Path) -> usize {
        std::fs::read_to_string(dir.join("starts")).map_or(0, |t| t.lines().count())
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn hex_that_runs_already_is_left_alone() {
        let (dir, tool) = stand_in("up", "sleep 2");
        std::fs::write(dir.join("up"), "").unwrap();
        assert!(ensure_running(&tool, Duration::from_secs(3)).await.is_ok());
        assert_eq!(starts(&dir), 0);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn hex_that_is_not_running_is_started_once_and_awaited() {
        let (dir, tool) = stand_in("start", "touch up; sleep 3");
        // two presses at once still start one Hex
        let (a, b) = tokio::join!(ensure_running(&tool, Duration::from_secs(5)), ensure_running(&tool, Duration::from_secs(5)));
        assert!(a.is_ok() && b.is_ok(), "{a:?} {b:?}");
        assert_eq!(starts(&dir), 1);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn hex_that_never_answers_or_fails_gives_the_real_reason() {
        let (dir, tool) = stand_in("silent", "sleep 5");
        let e = ensure_running(&tool, Duration::from_secs(1)).await.unwrap_err();
        assert!(e.contains("did not answer within 1 seconds"), "{e}");
        let (dir2, tool2) = stand_in("fails", "exit 1");
        let e = ensure_running(&tool2, Duration::from_secs(3)).await.unwrap_err();
        assert!(e.contains("stopped again at once (exit 1)") && e.contains("hex logs"), "{e}");
        let e = ensure_running("/nonexistent/hex", Duration::from_secs(1)).await.unwrap_err();
        assert!(e.contains("could not start"), "{e}");
        for d in [dir, dir2] {
            std::fs::remove_dir_all(&d).ok();
        }
    }

    #[test]
    fn voice_status_tracks_cloud_local_hex_and_off() {
        let mut empty = Cfg::default();
        assert_eq!(status_for("off", &empty, false, true, false), json!({"available": false, "engine": "off", "ready": false}));
        assert_eq!(status_for("local", &empty, false, true, false), json!({"available": true, "engine": "local", "ready": false}));
        assert_eq!(status_for("local", &empty, false, true, true), json!({"available": true, "engine": "local", "ready": true}));
        assert_eq!(status_for("hex", &empty, true, false, false), json!({"available": true, "engine": "hex", "ready": false}));
        empty.choice = Some("cloud".into());
        empty.cloud = Some(Cloud { base: "https://api.example/v1".into(), model: "whisper-1".into(), key_at: None });
        assert_eq!(status_for("local", &empty, false, false, false), json!({"available": true, "engine": "local", "ready": true}));
    }
}
