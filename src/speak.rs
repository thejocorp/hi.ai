//! Speech out (S135): a plan read aloud on this computer. sherpa-onnx's build with text to speech and the Supertonic 3
//! voice (MIT, Supertone Inc.) come from sherpa-onnx's GitHub releases, each checked by the sha256 GitHub lists. Since
//! sherpa-onnx 2.0 the Piper voices need an outside phonemizer; Supertonic reads letters, so it needs nothing more.
//! Measured on the agents computer on 21 Nov 2026: 14.4 s of speech in 4.3 s on 2 threads. The page sends one
//! paragraph per call, so playing starts after the first; each sound is kept by its text, so a replay costs nothing.

use crate::local::{self, Job};
use axum::{http::header, http::StatusCode, response::IntoResponse, response::Response, Json};
use serde::Deserialize;
use serde_json::json;
use std::{
    fs,
    hash::{Hash, Hasher},
    path::{Path, PathBuf},
    time::Duration,
};

static JOB: Job = Job::new();
/// one engine at a time: two runs of the same text would share its file, and each run takes two threads
static ENGINE: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// the voice archive in sherpa-onnx's tts-models release, without .tar.bz2
const MODEL: &str = "sherpa-onnx-supertonic-3-tts-int8-2026-05-11";
/// the engine build (28 MB) and the voice (122 MB) as GitHub lists them on 21 Nov 2026
const DOWNLOAD_MB: u32 = 150;
/// one paragraph; the page splits longer text
const MAX_CHARS: usize = 4000;
/// two threads keep the processor free for other work
const THREADS: &str = "2";
/// a kept sound not made again for this long is removed; a plan read aloud again after that is made once more
const KEEP: Duration = Duration::from_secs(30 * 24 * 3600);

fn home() -> PathBuf {
    crate::desktop::data_home().join("hi.ai/voice/speak")
}

/// the end of the name of sherpa-onnx's CPU build with text to speech for this computer (its release names, 21 Nov 2026)
fn build_suffix(os: &str, arch: &str) -> Option<&'static str> {
    match (os, arch) {
        ("linux", "x86_64") => Some("-linux-x64-shared.tar.bz2"),
        ("linux", "aarch64") => Some("-linux-aarch64-shared-cpu.tar.bz2"),
        ("macos", "aarch64") => Some("-osx-arm64-shared.tar.bz2"),
        ("macos", "x86_64") => Some("-osx-x64-shared.tar.bz2"),
        _ => None,
    }
}

fn engine() -> Option<PathBuf> {
    local::find_file(&home(), "sherpa-onnx-offline-tts", 3)
}

fn voice() -> Option<PathBuf> {
    Some(home().join(MODEL)).filter(|m| m.join("voice.bin").is_file())
}

fn args(model: &Path, out: &Path, text: &str) -> Vec<String> {
    let file = |f: &str| model.join(f).display().to_string();
    vec![
        format!("--supertonic-duration-predictor={}", file("duration_predictor.int8.onnx")),
        format!("--supertonic-text-encoder={}", file("text_encoder.int8.onnx")),
        format!("--supertonic-vector-estimator={}", file("vector_estimator.int8.onnx")),
        format!("--supertonic-vocoder={}", file("vocoder.int8.onnx")),
        format!("--supertonic-tts-json={}", file("tts.json")),
        format!("--supertonic-unicode-indexer={}", file("unicode_indexer.bin")),
        format!("--supertonic-voice-style={}", file("voice.bin")),
        "--lang=en".into(),
        "--num-steps=8".into(),
        format!("--num-threads={THREADS}"),
        format!("--output-filename={}", out.display()),
        text.into(),
    ]
}

/// the kept sound for this text
fn kept(text: &str) -> PathBuf {
    let mut h = std::hash::DefaultHasher::new();
    (MODEL, text).hash(&mut h);
    home().join("said").join(format!("{:016x}.wav", h.finish()))
}

async fn set_up() -> Result<(), String> {
    let suffix = build_suffix(std::env::consts::OS, std::env::consts::ARCH).ok_or("There is no ready build of the speech engine for this system yet.")?;
    let http = local::http()?;
    let dir = home();
    fs::create_dir_all(&dir).map_err(|e| format!("cannot make {}: {e}", dir.display()))?;
    if engine().is_none() {
        JOB.update(|p| p.step = "Looking up the newest speech engine".into());
        let rel = local::get_json(&http, "https://api.github.com/repos/k2-fsa/sherpa-onnx/releases?per_page=10").await?;
        let (name, url, sha) = local::pick_asset(&rel, "sherpa-onnx-v", suffix).ok_or("No sherpa-onnx build with speech for this system in its newest releases.")?;
        let arc = dir.join(&name);
        local::fetch(&JOB, &http, &url, &arc, &sha, "the speech engine (sherpa-onnx)").await?;
        JOB.update(|p| (p.step, p.done, p.total) = ("Unpacking the speech engine".into(), 0, 0));
        let (a, into) = (arc.clone(), dir.join(name.trim_end_matches(".tar.bz2")));
        tokio::task::spawn_blocking(move || local::unpack(&a, &into)).await.map_err(|e| e.to_string())??;
        let _ = fs::remove_file(&arc);
        engine().ok_or("The speech engine archive has no sherpa-onnx-offline-tts.")?;
    }
    if voice().is_none() {
        JOB.update(|p| p.step = "Looking up the voice".into());
        let models = local::get_json(&http, "https://api.github.com/repos/k2-fsa/sherpa-onnx/releases/tags/tts-models").await?;
        let (name, url, sha) = local::pick_asset(&json!([models]), &format!("{MODEL}.tar.bz2"), ".tar.bz2").ok_or("The voice is not listed in sherpa-onnx's releases any more.")?;
        let arc = dir.join(&name);
        local::fetch(&JOB, &http, &url, &arc, &sha, "the voice (Supertonic 3)").await?;
        JOB.update(|p| (p.step, p.done, p.total) = ("Unpacking the voice".into(), 0, 0));
        let (a, into) = (arc.clone(), dir.clone());
        tokio::task::spawn_blocking(move || local::unpack(&a, &into)).await.map_err(|e| e.to_string())??;
        let _ = fs::remove_file(&arc);
        voice().ok_or("The voice archive did not hold voice.bin.")?;
    }
    JOB.say("Ready: plans can be read aloud on this computer.");
    Ok(())
}

/// removes the kept sounds (and parts left by a stopped run) last written longer than `keep` ago
fn prune(dir: &Path, keep: Duration) {
    let Ok(entries) = fs::read_dir(dir) else { return };
    for e in entries.flatten() {
        let old = e.metadata().and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).is_some_and(|age| age > keep);
        if old && e.path().extension().is_some_and(|x| x == "wav") {
            let _ = fs::remove_file(e.path());
        }
    }
}

/// the sound of one paragraph, made once and then kept
async fn say(text: &str) -> Result<Vec<u8>, String> {
    // the engine reads a word that starts with dashes as one of its own options
    let text = text.trim_start_matches(|c: char| c == '-' || c.is_whitespace()).trim_end();
    if text.is_empty() || text.chars().count() > MAX_CHARS {
        return Err(format!("Send one paragraph of 1 to {MAX_CHARS} characters."));
    }
    let file = kept(text);
    if let Ok(bytes) = fs::read(&file) {
        return Ok(bytes);
    }
    let _one = ENGINE.lock().await;
    // the run before this one may have made it
    if let Ok(bytes) = fs::read(&file) {
        return Ok(bytes);
    }
    let (bin, model) = engine().zip(voice()).ok_or("The voice is not set up yet.")?;
    fs::create_dir_all(file.parent().unwrap_or(&home())).map_err(|e| e.to_string())?;
    let tmp = file.with_extension("part.wav");
    let libs = bin.parent().and_then(Path::parent).map(|d| d.join("lib")).unwrap_or_default();
    let mut c = tokio::process::Command::new(&bin);
    c.args(args(&model, &tmp, text)).env("LD_LIBRARY_PATH", libs).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::piped()).kill_on_drop(true);
    let out = tokio::time::timeout(Duration::from_secs(120), c.output())
        .await
        .map_err(|_| "The voice took longer than two minutes.".to_string())?
        .map_err(|e| format!("The speech engine could not start: {e}"))?;
    if !out.status.success() || !tmp.is_file() {
        let _ = fs::remove_file(&tmp);
        return Err("The speech engine made no sound for this text.".into());
    }
    fs::rename(&tmp, &file).map_err(|e| e.to_string())?;
    if let Some(dir) = file.parent() {
        prune(dir, KEEP);
    }
    fs::read(&file).map_err(|e| e.to_string())
}

async fn state() -> Response {
    let mut v = serde_json::to_value(JOB.snapshot()).unwrap_or_default();
    v["ready"] = json!(engine().is_some() && voice().is_some());
    v["download_mb"] = json!(DOWNLOAD_MB);
    v["can"] = json!(build_suffix(std::env::consts::OS, std::env::consts::ARCH).is_some());
    Json(v).into_response()
}

async fn setup() -> Response {
    if JOB.snapshot().running {
        return (StatusCode::CONFLICT, Json(json!({"error": "The voice is being set up; wait until it ends."}))).into_response();
    }
    (StatusCode::ACCEPTED, Json(JOB.begin(set_up()))).into_response()
}

#[derive(Deserialize)]
struct SayReq {
    text: String,
}

async fn speak(Json(r): Json<SayReq>) -> Response {
    match say(&r.text).await {
        Ok(wav) => ([(header::CONTENT_TYPE, "audio/wav")], wav).into_response(),
        Err(e) => (StatusCode::UNPROCESSABLE_ENTITY, Json(json!({"error": e}))).into_response(),
    }
}

/// this module's routes; main.rs merges them into the listener, behind its doors
pub(crate) fn routes() -> axum::Router<std::sync::Arc<crate::App>> {
    use axum::routing::{get, post};
    axum::Router::new().route("/voice/speak.json", get(state)).route("/voice/speak/setup", post(setup)).route("/voice/speak", post(speak))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_voice_is_picked_by_its_exact_name_with_its_sha() {
        let rel = json!([{"assets": [
            {"name": "sherpa-onnx-supertonic-3-tts-int8-2026-05-11-extra.tar.bz2", "browser_download_url": "u0", "digest": "sha256:aa"},
            {"name": "sherpa-onnx-supertonic-3-tts-int8-2026-05-11.tar.bz2", "browser_download_url": "u1", "digest": "sha256:bb"}
        ]}]);
        assert_eq!(local::pick_asset(&rel, &format!("{MODEL}.tar.bz2"), ".tar.bz2").map(|(_, u, s)| (u, s)), Some(("u1".into(), "bb".into())));
    }

    #[test]
    fn the_engine_build_is_the_one_with_speech_out() {
        let rel = json!([{"assets": [
            {"name": "sherpa-onnx-v2.0.2-linux-x64-shared-no-tts.tar.bz2", "browser_download_url": "no", "digest": "sha256:aa"},
            {"name": "sherpa-onnx-v2.0.2-linux-x64-shared.tar.bz2", "browser_download_url": "yes", "digest": "sha256:bb"}
        ]}]);
        let suffix = build_suffix("linux", "x86_64").unwrap();
        assert_eq!(local::pick_asset(&rel, "sherpa-onnx-v", suffix).map(|(_, u, _)| u).as_deref(), Some("yes"));
        assert!(build_suffix("windows", "x86_64").is_none());
    }

    #[test]
    fn only_old_sounds_are_pruned() {
        let d = std::env::temp_dir().join(format!("hi-ai-speak-prune-{}", std::process::id()));
        fs::create_dir_all(&d).unwrap();
        for f in ["old.wav", "new.wav", "notes.txt"] {
            fs::write(d.join(f), b"x").unwrap();
        }
        let old = fs::File::options().write(true).open(d.join("old.wav")).unwrap();
        old.set_modified(std::time::SystemTime::now() - Duration::from_secs(3600)).unwrap();
        prune(&d, Duration::from_secs(60));
        assert!(!d.join("old.wav").exists() && d.join("new.wav").exists() && d.join("notes.txt").exists());
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn the_same_text_keeps_one_sound_and_the_args_name_each_part() {
        assert_eq!(kept("Goal: a voice."), kept("Goal: a voice."));
        assert_ne!(kept("Goal: a voice."), kept("Goal: two voices."));
        let a = args(Path::new("/m"), Path::new("/o.wav"), "Hi.");
        assert!(a.contains(&"--supertonic-voice-style=/m/voice.bin".to_string()) && a.contains(&"--num-threads=2".to_string()));
        assert_eq!(a.last().map(String::as_str), Some("Hi."));
    }
}
