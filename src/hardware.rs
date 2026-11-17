//! The hardware profile and its tiering (S104). One shape for GET /hardware.json and every
//! tests/fixtures/hardware/<profile>.json: the profile as measured, then the verdict and one fit per local catalog model.
//! The readers are in hwprobe.rs; this file holds the shape, the tiering (a pure function), the cache and the routes.
//! No part of it may need root, sudo or a prompt.

use crate::{board, hwprobe, App};
use axum::{extract::State, http::HeaderMap, http::StatusCode, response::IntoResponse, response::Response, Json};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{collections::BTreeMap, path::PathBuf, sync::Arc};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Hardware {
    pub profile: Profile,
    pub verdict: Verdict,
    /// one entry per model of the catalog's local_chat and local_code lists, in catalog order
    pub fits: Vec<Fit>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Profile {
    /// When it was measured (RFC 3339, UTC). The cache keeps the profile until a refresh or until the computer's
    /// memory, threads or cards change; the free memory figures are of this moment, the free disk space is read for
    /// every answer.
    pub measured: String,
    pub memory: Memory,
    pub cpu: Cpu,
    pub gpus: Vec<Gpu>,
    pub disk: Disk,
    /// system memory speed from the short copy test; null until it ran
    pub bandwidth_gb_s: Option<f64>,
    /// for each field read, where it was read ("/proc/meminfo", "nvidia-smi", "sysctl hw.memsize")
    pub from: BTreeMap<String, String>,
    /// each field that could not be read, with the reason
    pub unread: BTreeMap<String, String>,
}

/// sizes in GB of 10^9 bytes, as the catalog's size_gb and min_ram_gb
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Memory {
    pub total_gb: f64,
    pub available_gb: f64,
    pub swap_gb: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Cpu {
    pub model: String,
    pub cores: u32,
    pub threads: u32,
    /// only the instruction sets that matter for local models
    pub features: Vec<CpuFeature>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CpuFeature {
    Avx2,
    Avx512,
    AvxVnni,
    Amx,
    Neon,
    Sve,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Gpu {
    pub name: String,
    pub vendor: Vendor,
    /// the memory this GPU may use; on unified memory the share the system gives it
    pub memory_gb: Option<f64>,
    pub free_gb: Option<f64>,
    pub unified: bool,
    pub bandwidth_gb_s: Option<f64>,
    pub paths: Vec<ComputePath>,
    pub driver: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Vendor {
    Nvidia,
    Amd,
    Intel,
    Apple,
    Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ComputePath {
    Cuda,
    Rocm,
    Vulkan,
    Sycl,
    Metal,
}

/// free space on the filesystem that holds the models folder
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Disk {
    /// the models folder, with ~ for the home folder
    pub path: String,
    pub free_gb: f64,
}

/// the line at the top of Models
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Verdict {
    pub pick: Pick,
    /// the recommended model with the best catalog rank (one without a rank after the ranked, then the larger, then
    /// the faster); when none is recommended the fastest that runs slowly; else null. `tokens_s` is its estimate.
    pub best: Option<String>,
    pub tokens_s: Option<f64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Pick {
    Local,
    Cloud,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Fit {
    /// the catalog id
    pub model: String,
    /// the catalog entry's quantisation, as its file name spells it ("UD-Q4_K_XL", "Q4_K_M")
    // shortcut: one quantisation per model, upgrade when the catalog lists a second file for a model
    pub quantisation: String,
    pub size_gb: f64,
    /// memory it needs with room for its context and the system
    pub needs_gb: f64,
    /// the index in profile.gpus it would run on; null is the CPU with system memory
    pub gpu: Option<usize>,
    /// estimated decode speed; null when it does not fit
    pub tokens_s: Option<f64>,
    pub badge: Badge,
    /// free disk after the download
    pub disk_after_gb: f64,
}

/// Recommended, Runs slowly, Insufficient hardware · cloud recommended
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Badge {
    Recommended,
    RunsSlowly,
    Insufficient,
}

// ---------- tiering ----------

/// What the tiering reads of a catalog model.
pub struct CatalogModel {
    pub id: String,
    pub quantisation: String,
    pub size_gb: f64,
    pub min_ram_gb: f64,
    /// the catalog's order of quality among its local chat models, 1 is best; the code models carry none
    pub rank: Option<f64>,
}

/// the models of the catalog's `local_chat` and `local_code` lists, in catalog order
pub fn catalog_models(catalog: &Value) -> Vec<CatalogModel> {
    ["local_chat", "local_code"]
        .iter()
        .flat_map(|k| catalog[k]["models"].as_array().into_iter().flatten())
        .filter_map(|m| {
            Some(CatalogModel {
                id: m["id"].as_str()?.into(),
                quantisation: m["quantisation"].as_str()?.into(),
                size_gb: m["size_gb"].as_f64()?,
                min_ram_gb: m["min_ram_gb"].as_f64()?,
                rank: m["rank"].as_f64(),
            })
        })
        .collect()
}

// The formula. Decoding one token reads the model's active weights once, so
//     tokens_s = bandwidth_gb_s * efficiency / (size_gb * active_share)
// where bandwidth is the memory the model sits in (the card's, or the copy test's for the processor), and the badge
// follows the tokens: 15 or more is recommended, 3 or more runs slowly, else insufficient (the lead's thresholds,
// spec S104). Constants and why:
// - RECOMMENDED_TOKENS_S 15 and SLOW_TOKENS_S 3: the spec's starting values (reading speed is about 5 to 8 words a
//   second, 15 tokens a second keeps up with it; below 3 a reply takes minutes). Not measured here.
// - GPU_EFFICIENCY_DENSE 0.6: a dense model on a card reaches about 60 percent of the card's peak bandwidth in
//   llama.cpp. GUESS from common reports; the one measurement on the build machine (Qwen 3.8 27B, Arc Pro B60, 15 Nov)
//   wrote 28 to 34 tokens a second with a draft model, against 25.8 as the plain bandwidth bound, so it does not
//   contradict 0.6 but does not prove it either.
// - GPU_EFFICIENCY_MOE 0.3: a mixture of experts model reads only its active share, but gathering experts costs more
//   than streaming. GUESS, and likely high: the one measurement (Qwen 3.6 35B A3B on the same card) wrote 63 tokens a
//   second where the bound is 456 / (22.36 * 3 / 35) = 238, a ratio of 0.27, and that run had a draft model's help,
//   so the model alone is at or below 0.27.
// - CPU_EFFICIENCY_DENSE 1.0: the copy test counts bytes copied, which moves twice that much memory traffic, so the
//   read bandwidth of decoding is about what the test reports. GUESS (the lead's contract fixture used the same).
// - CPU_EFFICIENCY_MOE 0.5: GUESS, half the dense value for the same reason as on a card.
// - GPU_CONTEXT_GB 1.5: room for an 8k context and the compute buffers beside the weights. The measured 64k context
//   on the Arc took 6 GiB more than the weights, so 8k is about a tenth of that plus the buffers: GUESS.
// - DISPLAY_RESERVE_GB 0.5: a card that drives a screen gives the desktop some of its memory. GUESS.
// - UNKNOWN_GPU_BANDWIDTH_GB_S 100: a card hi.ai has no figure for is taken as an entry level card, so a stronger card
//   is never promised more than it has. GUESS.
// - The processor's need is the catalog's own `min_ram_gb` (it already holds context and the system), tested against the
//   total memory, so the answer does not move with what is open when the profile was measured.
// - Unified memory of Intel and AMD processors: half of the memory for the graphics, GUESS; Apple's share is in
//   hwprobe::apple_gpu_share.
// - A model that does not fit on one card is not split over two cards or partly moved to the card (shortcut: one place
//   per model, upgrade when hi.ai starts models with a layer split).
// - The active share of a mixture of experts model is read from the id ("-35b-a3b" means 3 of 35 billion);
//   shortcut: other ids count as dense, so qwen-3-coder-next's speed is underestimated (the safe side: never
//   Recommended on a guess), until the catalog carries active_params_b.
const RECOMMENDED_TOKENS_S: f64 = 15.0;
const SLOW_TOKENS_S: f64 = 3.0;
const GPU_EFFICIENCY_DENSE: f64 = 0.6;
const GPU_EFFICIENCY_MOE: f64 = 0.3;
const CPU_EFFICIENCY_DENSE: f64 = 1.0;
const CPU_EFFICIENCY_MOE: f64 = 0.5;
const GPU_CONTEXT_GB: f64 = 1.5;
const DISPLAY_RESERVE_GB: f64 = 0.5;
const UNKNOWN_GPU_BANDWIDTH_GB_S: f64 = 100.0;

/// the share of the weights read per token: 3 of 35 billion for "-35b-a3b" ids, 1 for the rest
fn active_share(id: &str) -> f64 {
    let parts: Vec<&str> = id.split('-').collect();
    parts
        .windows(2)
        .find_map(|w| {
            let total: f64 = w[0].strip_suffix('b')?.parse().ok()?;
            let active: f64 = w[1].strip_prefix('a')?.strip_suffix('b')?.parse().ok()?;
            (active > 0.0 && active <= total).then_some(active / total)
        })
        .unwrap_or(1.0)
}

fn round1(x: f64) -> f64 {
    (x * 10.0).round() / 10.0
}

fn round2(x: f64) -> f64 {
    (x * 100.0).round() / 100.0
}

/// (verdict, one fit per model in the given order) for a profile
pub fn tier(profile: &Profile, models: &[CatalogModel]) -> (Verdict, Vec<Fit>) {
    let fits: Vec<Fit> = models.iter().map(|m| fit_one(profile, m)).collect();
    let speed = |f: &Fit| f.tokens_s.unwrap_or(0.0);
    let rank = |m: &CatalogModel| m.rank.unwrap_or(f64::INFINITY);
    let with = |badge: Badge| fits.iter().zip(models).filter(move |(f, _)| f.badge == badge);
    // the best rank among the recommended, then the larger download, then the faster; else the fastest that runs slowly
    let best = with(Badge::Recommended)
        .min_by(|(a, x), (b, y)| rank(x).total_cmp(&rank(y)).then(b.size_gb.total_cmp(&a.size_gb)).then(speed(b).total_cmp(&speed(a))))
        .or_else(|| with(Badge::RunsSlowly).max_by(|(a, _), (b, _)| speed(a).total_cmp(&speed(b))))
        .map(|(f, _)| f);
    let pick = if best.is_some_and(|f| f.badge == Badge::Recommended) { Pick::Local } else { Pick::Cloud };
    (Verdict { pick, best: best.map(|f| f.model.clone()), tokens_s: best.and_then(|f| f.tokens_s) }, fits)
}

fn fit_one(profile: &Profile, m: &CatalogModel) -> Fit {
    let share = active_share(&m.id);
    let moe = share < 1.0;
    let read_gb = m.size_gb * share;
    // (gpu index, memory it needs there, tokens a second) for each place the model fits
    let mut places: Vec<(Option<usize>, f64, Option<f64>)> = vec![];
    for (i, g) in profile.gpus.iter().enumerate() {
        let Some(memory) = g.memory_gb else { continue };
        let needs = m.size_gb + GPU_CONTEXT_GB;
        let room = if g.unified { memory } else { memory - DISPLAY_RESERVE_GB };
        if needs <= room {
            let bandwidth = g.bandwidth_gb_s.or(if g.unified { profile.bandwidth_gb_s } else { Some(UNKNOWN_GPU_BANDWIDTH_GB_S) });
            places.push((Some(i), needs, bandwidth.map(|b| b * if moe { GPU_EFFICIENCY_MOE } else { GPU_EFFICIENCY_DENSE } / read_gb)));
        }
    }
    if m.min_ram_gb <= profile.memory.total_gb {
        places.push((None, m.min_ram_gb, profile.bandwidth_gb_s.map(|b| b * if moe { CPU_EFFICIENCY_MOE } else { CPU_EFFICIENCY_DENSE } / read_gb)));
    }
    let best = places.iter().copied().max_by(|a, b| a.2.unwrap_or(-1.0).total_cmp(&b.2.unwrap_or(-1.0)));
    let (gpu, needs_gb, tokens_s) = best.map_or((None, m.min_ram_gb, None), |(g, n, t)| (g, n, t.map(round1)));
    let badge = match tokens_s {
        Some(t) if t >= RECOMMENDED_TOKENS_S => Badge::Recommended,
        Some(t) if t >= SLOW_TOKENS_S => Badge::RunsSlowly,
        _ => Badge::Insufficient,
    };
    Fit { model: m.id.clone(), quantisation: m.quantisation.clone(), size_gb: m.size_gb, needs_gb: round2(needs_gb), gpu, tokens_s, badge, disk_after_gb: round2(profile.disk.free_gb - m.size_gb) }
}

// ---------- the cache and the routes ----------

fn cache_file() -> PathBuf {
    crate::local::home().join("hardware.json")
}

/// the cache file: a profile and the computer it was measured on (`hwprobe::computer`)
#[derive(Serialize, Deserialize)]
struct Cached {
    computer: String,
    profile: Profile,
}

fn read_cache(path: &std::path::Path) -> Option<Cached> {
    serde_json::from_slice(&std::fs::read(path).ok()?).ok()
}

fn write_cache(path: &std::path::Path, cached: &Cached) -> Result<(), String> {
    let tmp = path.with_extension("json.part");
    std::fs::create_dir_all(path.parent().unwrap_or(std::path::Path::new("."))).map_err(|e| e.to_string())?;
    std::fs::write(&tmp, serde_json::to_vec_pretty(cached).map_err(|e| e.to_string())?).and_then(|_| std::fs::rename(&tmp, path)).map_err(|e| e.to_string())
}

fn now_secs() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}

/// The profile from the cache file, measured when there is none, when it is broken, when it was measured on another
/// `computer` (memory, threads or cards changed since), or on `refresh`. One run at a time: a second caller waits
/// and then reads what the first one saved, so the copy test never runs twice at once.
fn profile_with(cache: &std::path::Path, refresh: bool, computer: &str, measure: impl FnOnce() -> Profile) -> Profile {
    static ONE_AT_A_TIME: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _turn = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    if !refresh {
        if let Some(c) = read_cache(cache).filter(|c| c.computer == computer) {
            return c.profile;
        }
    }
    let c = Cached { computer: computer.into(), profile: measure() };
    // shortcut: a cache that cannot be written means the next call measures again; the answer is still real
    let _ = write_cache(cache, &c);
    c.profile
}

pub fn profile(refresh: bool) -> Profile {
    profile_with(&cache_file(), refresh, &hwprobe::computer(), || hwprobe::measure(&crate::local::home(), &hwprobe::Sys::default(), now_secs()))
}

/// the profile already cached for this computer, as `profile` would read it; never measures (the Setup flow asks on every answer)
pub fn cached_profile() -> Option<Profile> {
    cached_profile_at(&cache_file(), &hwprobe::computer())
}

fn cached_profile_at(cache: &std::path::Path, computer: &str) -> Option<Profile> {
    read_cache(cache).filter(|c| c.computer == computer).map(|c| c.profile)
}

/// the profile with the free disk space as read now (it moves with every download, so the cached figure is only
/// kept when the read fails), and the tiering over `models`
fn answer_from(mut profile: Profile, free_disk_gb: Option<f64>, models: &[CatalogModel]) -> Hardware {
    profile.disk.free_gb = free_disk_gb.unwrap_or(profile.disk.free_gb);
    let (verdict, fits) = tier(&profile, models);
    Hardware { profile, verdict, fits }
}

/// the answer of both routes: the profile, with the tiering over the catalog as it is now (the catalog can update
/// without a release, so only the profile is cached)
pub fn answer(refresh: bool) -> Hardware {
    let free_disk_gb = hwprobe::free_disk_gb(&crate::local::home(), &hwprobe::Sys::default());
    answer_from(profile(refresh), free_disk_gb, &catalog_models(&crate::local::catalog()))
}

async fn serve(refresh: bool) -> Response {
    match tokio::task::spawn_blocking(move || answer(refresh)).await {
        Ok(h) => Json(h).into_response(),
        Err(_) => (StatusCode::INTERNAL_SERVER_ERROR, Json(serde_json::json!({"error": "The hardware check stopped before it finished."}))).into_response(),
    }
}

pub async fn get(State(app): State<Arc<App>>, headers: HeaderMap) -> Response {
    if let Err(r) = board::guard_read(&app, &headers) {
        return r.into_response();
    }
    serve(false).await
}

pub async fn refresh(State(app): State<Arc<App>>, headers: HeaderMap) -> Response {
    if let Err(r) = board::guard(&app, &headers) {
        return r.into_response();
    }
    serve(true).await
}

#[cfg(test)]
mod tests {
    use super::*;

    /// every hardware case and the route fixture fit the shape, and each fit follows the starting thresholds
    #[test]
    fn the_fixtures_fit_the_shape() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/hardware");
        let cat: serde_json::Value = serde_json::from_str(include_str!("../data/catalog.json")).unwrap();
        let quant: std::collections::HashMap<&str, &str> =
            ["local_chat", "local_code"].iter().flat_map(|k| cat[k]["models"].as_array().unwrap()).map(|m| (m["id"].as_str().unwrap(), m["quantisation"].as_str().unwrap())).collect();
        let mut cases: Vec<String> = std::fs::read_dir(dir).unwrap().flatten().map(|e| format!("hardware/{}", e.file_name().to_string_lossy())).collect();
        cases.push("contracts/hardware.json".into());
        for case in &cases {
            let h: Hardware = crate::fixture::round_trip(case);
            for f in &h.fits {
                assert_eq!(Some(f.quantisation.as_str()), quant.get(f.model.as_str()).copied(), "{case} {}: the catalog's quantisation", f.model);
                let want = match f.tokens_s {
                    Some(t) if t >= 15.0 => Badge::Recommended,
                    Some(t) if t >= 3.0 => Badge::RunsSlowly,
                    _ => Badge::Insufficient,
                };
                assert_eq!(f.badge, want, "{case} {}", f.model);
                assert!(f.gpu.is_none_or(|g| g < h.profile.gpus.len()), "{case} {} names a GPU that is not there", f.model);
            }
            assert_eq!(h.verdict.pick == Pick::Local, h.fits.iter().any(|f| f.badge == Badge::Recommended), "{case}: local is picked when a model is recommended");
        }
        assert!(cases.len() >= 2);
    }

    #[test]
    fn each_catalog_file_carries_its_quantisation() {
        let cat: serde_json::Value = serde_json::from_str(include_str!("../data/catalog.json")).unwrap();
        let models: Vec<&serde_json::Value> = ["local_chat", "local_code", "brain_embed"].iter().flat_map(|k| cat[k]["models"].as_array().unwrap()).collect();
        assert!(models.len() >= 15);
        for m in models {
            let (file, q) = (m["file"].as_str().unwrap(), m["quantisation"].as_str().unwrap_or_default());
            assert!(!q.is_empty() && file.ends_with(&format!("-{q}.gguf")), "{file}: quantisation {q:?} is not the one in the file name");
        }
    }

    fn catalog_set() -> Vec<CatalogModel> {
        catalog_models(&serde_json::from_str(include_str!("../data/catalog.json")).unwrap())
    }

    fn fixture_dir() -> std::path::PathBuf {
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures")
    }

    fn fixture_names() -> Vec<String> {
        let mut cases: Vec<String> = std::fs::read_dir(fixture_dir().join("hardware")).unwrap().flatten().map(|e| format!("hardware/{}", e.file_name().to_string_lossy())).collect();
        cases.push("contracts/hardware.json".into());
        cases.sort();
        cases
    }

    /// each fixture's verdict and fits are what the pure function returns for its profile
    #[test]
    fn each_fixture_answer_is_the_tiering_of_its_profile() {
        let models = catalog_set();
        for case in fixture_names() {
            let h: Hardware = crate::fixture::round_trip(&case);
            let (verdict, fits) = tier(&h.profile, &models);
            assert_eq!(h.verdict, verdict, "{case}: verdict");
            assert_eq!(h.fits, fits, "{case}: fits (regenerate with `cargo test refresh_fixture_answers -- --ignored`)");
        }
    }

    /// The badge of a fixed set of models on each computer, in plain sight: a change of the formula that flips one
    /// fails here, by name.
    #[test]
    fn badges_on_each_fixture_computer() {
        use Badge::{Insufficient as No, Recommended as Yes, RunsSlowly as Slow};
        let want: &[(&str, &[(&str, Badge)])] = &[
            ("hardware/no-card-8gb.json", &[("qwen-3.5-2b", Slow), ("qwen-3.5-4b", Slow), ("gemma-4-e4b", No), ("qwen-3.5-9b", No), ("qwen-3.8-27b", No)]),
            ("hardware/vm-no-card-4gb.json", &[("qwen-3.5-2b", Slow), ("qwen-3.5-4b", No), ("qwen-3.5-9b", No), ("qwen-3.6-35b-a3b", No)]),
            (
                "hardware/gtx-and-arc-16gb.json",
                &[("qwen-3.5-4b", Yes), ("qwen-3.5-9b", Yes), ("qwen-3.8-27b", Yes), ("qwen-3.6-35b-a3b", Yes), ("devstral-small-2-24b", Yes), ("qwen-3-coder-next", No)],
            ),
            ("hardware/apple-m-series-16gb.json", &[("qwen-3.5-4b", Yes), ("gemma-4-e4b", Slow), ("qwen-3.5-9b", Slow), ("gemma-4-31b", No), ("qwen-3.8-27b", No)]),
            ("hardware/windows-nvidia-8gb.json", &[("qwen-3.5-4b", Yes), ("qwen-3.5-9b", Yes), ("gemma-4-12b", Slow), ("gemma-4-31b", No), ("qwen-3.8-27b", No)]),
        ];
        for (case, badges) in want {
            let h: Hardware = crate::fixture::round_trip(case);
            for (model, badge) in *badges {
                let fit = h.fits.iter().find(|f| f.model == *model).unwrap_or_else(|| panic!("{case}: no fit for {model}"));
                assert_eq!(fit.badge, *badge, "{case}: {model} runs at {:?}", fit.tokens_s);
            }
        }
        // the best model: the best catalog rank among the recommended; with none recommended the fastest that runs slowly
        let verdict = |case: &str| {
            let v = crate::fixture::round_trip::<Hardware>(case).verdict;
            (v.pick, v.best.unwrap_or_default(), v.tokens_s)
        };
        assert_eq!(verdict("hardware/no-card-8gb.json"), (Pick::Cloud, "qwen-3.5-2b".into(), Some(9.0)));
        assert_eq!(verdict("hardware/vm-no-card-4gb.json"), (Pick::Cloud, "qwen-3.5-2b".into(), Some(7.5)));
        assert_eq!(verdict("hardware/gtx-and-arc-16gb.json"), (Pick::Local, "qwen-3.6-35b-a3b".into(), Some(71.4)));
        assert_eq!(verdict("hardware/apple-m-series-16gb.json"), (Pick::Local, "qwen-3.5-4b".into(), Some(21.9)));
        assert_eq!(verdict("hardware/windows-nvidia-8gb.json"), (Pick::Local, "qwen-3.5-9b".into(), Some(28.7)));
        assert_eq!(verdict("contracts/hardware.json"), (Pick::Cloud, "qwen-3.5-2b".into(), Some(9.0)));
    }

    #[test]
    fn the_best_model_follows_rank_then_size_then_speed() {
        let h: Hardware = crate::fixture::round_trip("hardware/gtx-and-arc-16gb.json");
        let model = |id: &str, size_gb: f64, rank: Option<f64>| CatalogModel { id: id.into(), quantisation: "Q4_K_M".into(), size_gb, min_ram_gb: size_gb + 2.0, rank };
        let best = |models: &[CatalogModel]| tier(&h.profile, models).0.best;
        // all four are recommended on the 24 GB card
        assert_eq!(best(&[model("model-a", 3.0, Some(5.0)), model("model-b", 6.0, Some(2.0)), model("model-c", 2.0, None)]), Some("model-b".into()), "the best rank, not the fastest");
        assert_eq!(best(&[model("model-a", 3.0, None), model("model-b", 6.0, None), model("model-c", 2.0, Some(9.0))]), Some("model-c".into()), "a rank comes before no rank");
        assert_eq!(best(&[model("model-a", 3.0, None), model("model-b", 6.0, None)]), Some("model-b".into()), "the same rank: the larger download");
        // nothing recommended: the fastest that runs slowly; nothing that runs: none
        let no_card = Profile { gpus: vec![], ..h.profile.clone() };
        let slow = tier(&no_card, &[model("model-a", 3.0, Some(2.0)), model("model-b", 6.0, Some(1.0))]).0;
        assert_eq!((slow.pick, slow.best, slow.tokens_s), (Pick::Cloud, Some("model-a".into()), Some(8.4)), "25.2 GB/s over 3 GB, whatever the rank");
        assert_eq!(tier(&no_card, &[model("model-a", 300.0, Some(1.0))]).0.best, None);
    }

    /// no fixture file names a machine, a host, a user or a path of this network
    #[test]
    fn fixture_files_name_hardware_only() {
        for case in fixture_names() {
            let text = std::fs::read_to_string(fixture_dir().join(&case)).unwrap().to_lowercase();
            for bad in ["/home/", "192.168.", "/users/"] {
                assert!(!text.contains(bad), "{case} holds {bad}");
            }
        }
    }

    #[test]
    fn the_active_share_comes_from_the_id() {
        assert!((active_share("qwen-3.6-35b-a3b") - 3.0 / 35.0).abs() < 1e-9);
        assert!((active_share("gemma-4-26b-a4b") - 4.0 / 26.0).abs() < 1e-9);
        assert_eq!((active_share("qwen-3.5-9b"), active_share("qwen-3-coder-next"), active_share("gemma-4-e4b")), (1.0, 1.0, 1.0));
    }

    #[test]
    fn a_model_moves_to_the_card_only_when_it_fits_there() {
        let mut h: Hardware = crate::fixture::round_trip("hardware/windows-nvidia-8gb.json");
        let model = CatalogModel { id: "model-a".into(), quantisation: "Q4_K_M".into(), size_gb: 6.5, min_ram_gb: 9.0, rank: None };
        let on_card = fit_one(&h.profile, &model);
        assert_eq!((on_card.gpu, on_card.badge), (Some(0), Badge::Recommended), "6.5 + 1.5 fits 8.59 - 0.5");
        let big = CatalogModel { size_gb: 7.5, ..model };
        h.profile.gpus[0].memory_gb = Some(8.0);
        let on_cpu = fit_one(&h.profile, &big);
        assert_eq!(on_cpu.gpu, None, "7.5 + 1.5 does not fit 8.0 - 0.5, so it runs on the processor");
        assert_eq!(on_cpu.tokens_s, Some(round1(38.0 / 7.5)));
        h.profile.bandwidth_gb_s = None;
        let unmeasured = fit_one(&h.profile, &big);
        assert_eq!((unmeasured.tokens_s, unmeasured.badge), (None, Badge::Insufficient));
    }

    #[test]
    fn the_profile_is_measured_once_and_again_on_refresh() {
        let dir = std::env::temp_dir().join(format!("hi-ai-hw-cache-{}", std::process::id()));
        let cache = dir.join("local/hardware.json");
        let template: Hardware = crate::fixture::round_trip("hardware/no-card-8gb.json");
        let runs = std::cell::Cell::new(0);
        let measure = || {
            runs.set(runs.get() + 1);
            Profile { measured: format!("run {}", runs.get()), ..template.profile.clone() }
        };
        let pc = "8 GB, 4 threads, cards ";
        assert_eq!(profile_with(&cache, false, pc, measure).measured, "run 1");
        assert_eq!(profile_with(&cache, false, pc, measure).measured, "run 1", "the second call reads the cache");
        assert_eq!(profile_with(&cache, true, pc, measure).measured, "run 2", "a refresh measures again");
        assert_eq!(profile_with(&cache, false, pc, measure).measured, "run 2", "and keeps the new one");
        std::fs::write(&cache, "{ broken").unwrap();
        assert_eq!(profile_with(&cache, false, pc, measure).measured, "run 3", "a broken cache is measured again");
        std::fs::remove_file(&cache).unwrap();
        assert_eq!(profile_with(&cache, false, pc, measure).measured, "run 4", "a missing cache too");
        let more_memory = "16 GB, 4 threads, cards ";
        assert_eq!(profile_with(&cache, false, more_memory, measure).measured, "run 5", "a changed computer is measured again");
        assert_eq!(profile_with(&cache, false, more_memory, measure).measured, "run 5", "once");
        assert_eq!(profile_with(&cache, false, "16 GB, 4 threads, cards 0x10de", measure).measured, "run 6", "a new card too");
        assert_eq!(runs.get(), 6);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_flow_reads_a_cached_profile_and_never_measures() {
        let dir = std::env::temp_dir().join(format!("hi-ai-hw-flow-{}", std::process::id()));
        let cache = dir.join("local/hardware.json");
        let template: Hardware = crate::fixture::round_trip("hardware/no-card-8gb.json");
        let pc = "8 GB, 4 threads, cards ";
        assert!(cached_profile_at(&cache, pc).is_none(), "no cache is no profile, and nothing is measured");
        write_cache(&cache, &Cached { computer: pc.into(), profile: template.profile.clone() }).unwrap();
        assert_eq!(cached_profile_at(&cache, pc).map(|p| p.measured), Some(template.profile.measured.clone()));
        assert!(cached_profile_at(&cache, "16 GB, 4 threads, cards ").is_none(), "another computer's profile is not this one's");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// the cached profile's free disk space gives way to the figure read for this answer
    #[test]
    fn the_free_disk_space_is_the_one_read_now() {
        let cached: Hardware = crate::fixture::round_trip("hardware/no-card-8gb.json");
        let models = [CatalogModel { id: "model-a".into(), quantisation: "Q4_K_M".into(), size_gb: 3.0, min_ram_gb: 5.0, rank: None }];
        let now = answer_from(cached.profile.clone(), Some(2.5), &models);
        assert_eq!((now.profile.disk.free_gb, now.fits[0].disk_after_gb), (2.5, -0.5), "a download since the measurement filled the disk");
        let unread = answer_from(cached.profile.clone(), None, &models);
        assert_eq!(unread.profile.disk.free_gb, cached.profile.disk.free_gb, "a failed read keeps the measured figure");
    }

    /// Writes every fixture's verdict and fits from its profile. Run by hand after a change of the formula:
    /// `cargo test refresh_fixture_answers -- --ignored`, then read the diff.
    #[test]
    #[ignore]
    fn refresh_fixture_answers() {
        let models = catalog_set();
        for case in fixture_names() {
            let path = fixture_dir().join(&case);
            let mut h: Hardware = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
            (h.verdict, h.fits) = tier(&h.profile, &models);
            std::fs::write(&path, serde_json::to_string_pretty(&h).unwrap() + "\n").unwrap();
        }
    }
}
