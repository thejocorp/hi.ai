//! The hardware profiler's readers (S104): memory, processor, graphics cards, disk and the memory copy test, on Linux,
//! macOS and Windows, with no root, no sudo and no prompt. Every outside program comes from `COMMANDS`, runs with no
//! input and a time limit, and none of them is sudo, pkexec, doas or su (a test holds the table to that).
//! The memory readers that the model jobs use (`memory_bytes`, `free_memory_bytes`, the cgroup limits) live here too.

use crate::hardware::{ComputePath, Cpu, CpuFeature, Disk, Gpu, Memory, Profile, Vendor};
use std::{
    collections::BTreeMap,
    ffi::OsString,
    fs,
    path::Path as FsPath,
    process::{Command, Stdio},
    time::{Duration, Instant},
};

const GB: f64 = 1e9;
const GIB: f64 = 1_073_741_824.0;

pub(crate) struct Cmd {
    pub id: &'static str,
    pub program: &'static str,
    pub args: &'static [&'static str],
    pub secs: u64,
}

/// One table for every outside program the profile starts. Docs: nvidia-smi `--help-query-gpu`; clinfo(1) `--raw`;
/// df(1) `-P` (the POSIX layout) with the folder as its last argument; sysctl(8) and vm_stat(1) man pages; PowerShell
/// Get-CimInstance with the Win32_OperatingSystem, Win32_Processor, Win32_PageFileUsage and Win32_VideoController
/// classes (Microsoft Learn, "Win32 classes"), and the display drivers' registry entries for the cards' memory
/// (see `windows_video`).
pub(crate) const COMMANDS: &[Cmd] = &[
    Cmd { id: "nvidia_memory", program: "nvidia-smi", args: &["--query-gpu=name,memory.total,memory.free", "--format=csv,noheader,nounits"], secs: 5 },
    // a separate query: older drivers do not know compute_cap and fail the whole query
    Cmd { id: "nvidia_compute", program: "nvidia-smi", args: &["--query-gpu=compute_cap,driver_version", "--format=csv,noheader,nounits"], secs: 5 },
    Cmd { id: "clinfo", program: "clinfo", args: &["--raw"], secs: 10 },
    Cmd { id: "df", program: "df", args: &["-Pk"], secs: 5 },
    Cmd { id: "mac_memsize", program: "sysctl", args: &["-n", "hw.memsize"], secs: 5 },
    Cmd { id: "mac_vm_stat", program: "vm_stat", args: &[], secs: 5 },
    Cmd { id: "mac_swap", program: "sysctl", args: &["-n", "vm.swapusage"], secs: 5 },
    Cmd { id: "mac_brand", program: "sysctl", args: &["-n", "machdep.cpu.brand_string"], secs: 5 },
    Cmd { id: "mac_physical", program: "sysctl", args: &["-n", "hw.physicalcpu"], secs: 5 },
    Cmd { id: "mac_logical", program: "sysctl", args: &["-n", "hw.logicalcpu"], secs: 5 },
    Cmd { id: "mac_features", program: "sysctl", args: &["-n", "machdep.cpu.features", "machdep.cpu.leaf7_features"], secs: 5 },
    Cmd {
        id: "windows_all",
        program: "powershell",
        args: &[
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            "$o=Get-CimInstance Win32_OperatingSystem;$c=@(Get-CimInstance Win32_Processor);$p=@(Get-CimInstance Win32_PageFileUsage);\
             $r=@(Get-ItemProperty 'HKLM:\\SYSTEM\\CurrentControlSet\\Control\\Class\\{4d36e968-e325-11ce-bfc1-08002be10318}\\0*' -ErrorAction SilentlyContinue);\
             [pscustomobject]@{mem_total_kb=$o.TotalVisibleMemorySize;mem_free_kb=$o.FreePhysicalMemory;\
             swap_mb=($p|Measure-Object AllocatedBaseSize -Sum).Sum;cpu=$c[0].Name;cores=($c|Measure-Object NumberOfCores -Sum).Sum;\
             threads=($c|Measure-Object NumberOfLogicalProcessors -Sum).Sum;\
             gpus=@(Get-CimInstance Win32_VideoController|ForEach-Object{$n=$_.Name;[pscustomobject]@{name=$n;ram=$_.AdapterRAM;driver=$_.DriverVersion;\
             memory=($r|Where-Object{$_.DriverDesc -eq $n}|Select-Object -First 1).'HardwareInformation.qwMemorySize'}})}\
             |ConvertTo-Json -Compress -Depth 3",
        ],
        secs: 20,
    },
    // memory alone, for the model jobs that ask before each start: no processor and no card query
    Cmd {
        id: "windows_memory",
        program: "powershell",
        args: &[
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            "$o=Get-CimInstance Win32_OperatingSystem;$p=@(Get-CimInstance Win32_PageFileUsage);\
             [pscustomobject]@{mem_total_kb=$o.TotalVisibleMemorySize;mem_free_kb=$o.FreePhysicalMemory;\
             swap_mb=($p|Measure-Object AllocatedBaseSize -Sum).Sum}|ConvertTo-Json -Compress",
        ],
        secs: 10,
    },
    Cmd {
        id: "windows_disk",
        program: "powershell",
        args: &["-NoProfile", "-NonInteractive", "-Command", "[System.IO.DriveInfo]::new([System.IO.Path]::GetPathRoot($env:HI_AI_PROBE_PATH)).AvailableFreeSpace"],
        secs: 10,
    },
];

/// where programs are looked up; the default is this process's PATH
#[derive(Default, Clone)]
pub(crate) struct Sys {
    pub path: Option<OsString>,
}

impl Sys {
    /// the program's output when it starts, ends in time and succeeds
    pub fn run(&self, id: &str) -> Option<String> {
        self.run_with(id, &[], &[])
    }

    /// with arguments after the table's own (a folder) and variables for the program
    fn run_with(&self, id: &str, more: &[&std::ffi::OsStr], env: &[(&str, &str)]) -> Option<String> {
        let cmd = COMMANDS.iter().find(|c| c.id == id)?;
        let mut c = Command::new(cmd.program);
        c.args(cmd.args).args(more).stdin(Stdio::null()).stderr(Stdio::null());
        if let Some(p) = &self.path {
            c.env("PATH", p);
        }
        for (k, v) in env {
            c.env(k, v);
        }
        let out = crate::setup::output_within(c, cmd.secs)?;
        out.status.success().then(|| String::from_utf8_lossy(&out.stdout).to_string())
    }
}

// ---------- memory (Linux readers, shared with the model jobs) ----------

#[cfg_attr(not(any(target_os = "linux", test)), allow(dead_code))]
fn meminfo_kb(meminfo: &str, key: &str) -> Option<f64> {
    meminfo.lines().find_map(|l| l.strip_prefix(key))?.split_whitespace().next()?.parse().ok()
}

#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn capped_meminfo_bytes(key: &str, meminfo: &str, cgroup: &str, read: impl Fn(&FsPath) -> Option<String>) -> Option<f64> {
    let kb = meminfo_kb(meminfo, key)?;
    let limit = cgroup_limit(cgroup, read);
    Some(limit.map_or(kb * 1024.0, |l| l.min(kb * 1024.0)))
}

/// memory this process may use, in bytes: the computer's, or less under a cgroup limit (a container, a limited user)
pub(crate) fn memory_bytes() -> Option<f64> {
    #[cfg(target_os = "linux")]
    {
        let meminfo = fs::read_to_string("/proc/meminfo").ok()?;
        let cgroup = fs::read_to_string("/proc/self/cgroup").unwrap_or_default();
        capped_meminfo_bytes("MemTotal:", &meminfo, &cgroup, |p| fs::read_to_string(p).ok())
    }
    #[cfg(not(target_os = "linux"))]
    {
        other_memory(&Sys::default(), None).map(|m| m.0)
    }
}

/// free memory: MemAvailable, or less under a cgroup limit, where what the cgroup already holds counts as used
#[cfg_attr(not(any(target_os = "linux", test)), allow(dead_code))]
pub(crate) fn free_memory_bytes_from(meminfo: &str, cgroup: &str, read: impl Fn(&FsPath) -> Option<String>) -> Option<f64> {
    let kb = meminfo_kb(meminfo, "MemAvailable:")?;
    Some(cgroup_room(cgroup, read).map_or(kb * 1024.0, |r| r.min(kb * 1024.0)))
}

/// the room left under the cgroup limits on the way up: memory.max less what that level holds (memory.current without
/// the inactive file cache no process maps, which the kernel takes back first; a model server's mapped weights count
/// as held); the smallest wins. A level without memory.current counts as empty.
#[cfg_attr(not(any(target_os = "linux", test)), allow(dead_code))]
fn cgroup_room(cgroup: &str, read: impl Fn(&FsPath) -> Option<String>) -> Option<f64> {
    let rel = cgroup.lines().find_map(|l| l.strip_prefix("0::"))?;
    let mut p = FsPath::new("/sys/fs/cgroup").join(rel.trim().trim_start_matches('/'));
    let mut min: Option<f64> = None;
    while p.starts_with("/sys/fs/cgroup") {
        if let Some(max) = read(&p.join("memory.max")).and_then(|s| s.trim().parse::<f64>().ok()) {
            let current = read(&p.join("memory.current")).and_then(|s| s.trim().parse::<f64>().ok()).unwrap_or(0.0);
            let stat = read(&p.join("memory.stat")).unwrap_or_default();
            let field = |k: &str| stat.lines().find_map(|l| l.strip_prefix(k)?.strip_prefix(' ')?.trim().parse::<f64>().ok()).unwrap_or(0.0);
            let cache = (field("inactive_file") - field("file_mapped")).max(0.0);
            let room = (max - (current - cache).max(0.0)).max(0.0);
            min = Some(min.map_or(room, |m| m.min(room)));
        }
        if !p.pop() {
            break;
        }
    }
    min
}

/// whether a cgroup memory limit applies to this process (a container, a limited user)
pub(crate) fn cgroup_limited() -> bool {
    cgroup_limit(&fs::read_to_string("/proc/self/cgroup").unwrap_or_default(), |p| fs::read_to_string(p).ok()).is_some()
}

/// free memory this process may use, in bytes: MemAvailable, capped by any cgroup memory limit; on macOS and Windows
/// what the system reports as free
pub(crate) fn free_memory_bytes() -> Option<f64> {
    #[cfg(target_os = "linux")]
    {
        let meminfo = fs::read_to_string("/proc/meminfo").ok()?;
        let cgroup = fs::read_to_string("/proc/self/cgroup").unwrap_or_default();
        free_memory_bytes_from(&meminfo, &cgroup, |p| fs::read_to_string(p).ok())
    }
    #[cfg(not(target_os = "linux"))]
    {
        other_memory(&Sys::default(), None).map(|m| m.1)
    }
}

/// the smallest memory.max on the way from this process's cgroup up to the root; "max" means no limit there
pub(crate) fn cgroup_limit(cgroup: &str, read: impl Fn(&FsPath) -> Option<String>) -> Option<f64> {
    let rel = cgroup.lines().find_map(|l| l.strip_prefix("0::"))?;
    let mut p = FsPath::new("/sys/fs/cgroup").join(rel.trim().trim_start_matches('/'));
    let mut min: Option<f64> = None;
    while p.starts_with("/sys/fs/cgroup") {
        if let Some(v) = read(&p.join("memory.max")).and_then(|s| s.trim().parse::<f64>().ok()) {
            min = Some(min.map_or(v, |m| m.min(v)));
        }
        if !p.pop() {
            break;
        }
    }
    min
}

/// (total, available, swap) in bytes on macOS and Windows. `windows` is the whole Windows answer where the caller
/// has read it; without it Windows is asked for the memory alone.
#[cfg(not(target_os = "linux"))]
fn other_memory(sys: &Sys, windows: Option<&serde_json::Value>) -> Option<(f64, f64, f64)> {
    if cfg!(target_os = "macos") {
        macos_memory(&sys.run("mac_memsize")?, &sys.run("mac_vm_stat")?, &sys.run("mac_swap").unwrap_or_default())
    } else if let Some(v) = windows {
        windows_memory(v)
    } else {
        windows_memory(&serde_json::from_str(sys.run("windows_memory")?.trim()).ok()?)
    }
}

/// `sysctl hw.memsize`, `vm_stat` and `sysctl vm.swapusage`. Available is taken as the free, inactive and speculative
/// pages; the page size is in vm_stat's first line. UNCHECKED: never run on a Mac. That this sum is what Activity
/// Monitor shows as available memory is a GUESS, and the outputs in the test are written from the man pages.
#[cfg_attr(not(any(target_os = "macos", test)), allow(dead_code, reason = "only macOS and the tests call it"))]
fn macos_memory(memsize: &str, vm_stat: &str, swapusage: &str) -> Option<(f64, f64, f64)> {
    let total: f64 = memsize.trim().parse().ok()?;
    let page: f64 = vm_stat.lines().next()?.split("page size of ").nth(1)?.split_whitespace().next()?.parse().ok()?;
    let pages = |key: &str| vm_stat.lines().find_map(|l| l.strip_prefix(key)?.trim().trim_end_matches('.').parse::<f64>().ok());
    let available = (pages("Pages free:")? + pages("Pages inactive:").unwrap_or(0.0) + pages("Pages speculative:").unwrap_or(0.0)) * page;
    // "total = 2048.00M  used = 1024.00M  free = 1024.00M  (encrypted)"
    let swap = swapusage.split("total = ").nth(1).and_then(|s| s.split_whitespace().next()).and_then(|s| Some(s.strip_suffix('M')?.parse::<f64>().ok()? * 1_048_576.0)).unwrap_or(0.0);
    Some((total, available, swap))
}

/// memory, processor and cards from one PowerShell start (each start costs about a second); None off Windows
fn windows_all(sys: &Sys) -> Option<serde_json::Value> {
    if !cfg!(windows) {
        return None;
    }
    serde_json::from_str(sys.run("windows_all")?.trim()).ok()
}

/// the Windows answer holds sizes in KB and MB (Win32_OperatingSystem: TotalVisibleMemorySize, FreePhysicalMemory;
/// Win32_PageFileUsage: AllocatedBaseSize)
#[cfg_attr(not(any(windows, test)), allow(dead_code, reason = "only Windows and the tests call it"))]
fn windows_memory(v: &serde_json::Value) -> Option<(f64, f64, f64)> {
    Some((v["mem_total_kb"].as_f64()? * 1024.0, v["mem_free_kb"].as_f64()? * 1024.0, v["swap_mb"].as_f64().unwrap_or(0.0) * 1_048_576.0))
}

// ---------- processor ----------

/// (model, physical cores) from /proc/cpuinfo text; cores are the distinct (physical id, core id) pairs
#[cfg_attr(not(any(target_os = "linux", test)), allow(dead_code))]
fn linux_cpu(cpuinfo: &str) -> (Option<String>, Option<u32>) {
    let model = ["model name", "Hardware", "Model"]
        .iter()
        .find_map(|k| cpuinfo.lines().find_map(|l| l.strip_prefix(k)?.trim_start().strip_prefix(':').map(|v| v.trim().to_string())))
        .filter(|m| !m.is_empty());
    let mut pairs = std::collections::BTreeSet::new();
    let (mut package, mut core) = (None::<String>, None::<String>);
    for l in cpuinfo.lines().chain(std::iter::once("")) {
        match l.split_once(':').map(|(k, v)| (k.trim(), v.trim())) {
            Some(("physical id", v)) => package = Some(v.into()),
            Some(("core id", v)) => core = Some(v.into()),
            _ if l.is_empty() => {
                if let (Some(p), Some(c)) = (package.take(), core.take()) {
                    pairs.insert((p, c));
                }
            }
            _ => {}
        }
    }
    (model, u32::try_from(pairs.len()).ok().filter(|&n| n > 0))
}

/// the instruction sets of the vocabulary in the flag words of /proc/cpuinfo ("flags" on x86, "Features" on Arm)
#[cfg_attr(not(any(target_os = "linux", test)), allow(dead_code))]
fn linux_features(cpuinfo: &str) -> Vec<CpuFeature> {
    let words: Vec<&str> = cpuinfo.lines().filter(|l| l.starts_with("flags") || l.starts_with("Features")).flat_map(|l| l.split_once(':').map_or("", |x| x.1).split_whitespace()).collect();
    feature_list(|names| names.iter().any(|n| words.contains(n)))
}

fn feature_list(has: impl Fn(&[&str]) -> bool) -> Vec<CpuFeature> {
    let table: [(CpuFeature, &[&str]); 6] = [
        (CpuFeature::Avx2, &["avx2", "AVX2"]),
        (CpuFeature::Avx512, &["avx512f", "AVX512F"]),
        (CpuFeature::AvxVnni, &["avx_vnni", "AVXVNNI"]),
        (CpuFeature::Amx, &["amx_tile", "AMX-TILE"]),
        (CpuFeature::Neon, &["asimd", "neon"]),
        (CpuFeature::Sve, &["sve"]),
    ];
    table.iter().filter(|(_, names)| has(names)).map(|(f, _)| *f).collect()
}

fn cpu_profile(sys: &Sys, windows: Option<&serde_json::Value>, notes: &mut Notes) -> Cpu {
    let threads = std::thread::available_parallelism().map_or(1, |n| u32::try_from(n.get()).unwrap_or(u32::MAX));
    let (mut model, mut cores, mut features) = (None, None, vec![]);
    #[cfg(target_os = "linux")]
    if let Ok(text) = fs::read_to_string("/proc/cpuinfo") {
        let (m, c) = linux_cpu(&text);
        (model, cores, features) = (m, c, linux_features(&text));
        notes.from("cpu", "/proc/cpuinfo");
    }
    if cfg!(target_os = "macos") {
        let number = |id: &str| sys.run(id).and_then(|s| s.trim().parse::<u32>().ok());
        model = sys.run("mac_brand").map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
        cores = number("mac_physical");
        if cfg!(target_arch = "aarch64") {
            // every Arm Mac has NEON; the sysctl feature keys of Intel Macs do not exist there
            features = vec![CpuFeature::Neon];
        } else if let Some(text) = sys.run("mac_features") {
            let words: Vec<&str> = text.split_whitespace().collect();
            features = feature_list(|names| names.iter().any(|n| words.contains(n)));
        }
        notes.from("cpu", "sysctl machdep.cpu and hw.physicalcpu");
    }
    if cfg!(windows) {
        if let Some(v) = windows {
            model = v["cpu"].as_str().map(|s| s.trim().to_string());
            cores = v["cores"].as_u64().and_then(|c| u32::try_from(c).ok());
            notes.from("cpu", "Win32_Processor");
        }
        // CPUID through the standard library; AVX-VNNI and AMX are not read here
        #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
        {
            features = feature_list(|names| match names[0] {
                "avx2" => std::arch::is_x86_feature_detected!("avx2"),
                "avx512f" => std::arch::is_x86_feature_detected!("avx512f"),
                _ => false,
            });
        }
        #[cfg(target_arch = "aarch64")]
        {
            features = vec![CpuFeature::Neon];
        }
    }
    if model.is_none() {
        notes.unread("cpu.model", "the system did not name the processor");
    }
    if cores.is_none() {
        notes.unread("cpu.cores", "physical cores not reported; counted as the threads");
    }
    let cores = cores.unwrap_or(threads).min(threads);
    Cpu { model: model.unwrap_or_else(|| "unknown".into()), cores, threads, features }
}

// ---------- graphics cards ----------

/// a card as read, with sizes in bytes; `Profile` holds GB, the model jobs' older view holds GiB
#[derive(Debug, Clone, PartialEq, Default)]
pub(crate) struct RawGpu {
    pub name: String,
    pub vendor: Option<Vendor>,
    pub memory: Option<f64>,
    pub free: Option<f64>,
    pub unified: bool,
    pub compute_cap: Option<f64>,
    pub driver: Option<String>,
    /// the platform tag in clinfo's output that names this card's vendor (NV, AMD, INTEL)
    pub cl: &'static str,
}

/// `nvidia-smi --query-gpu=name,memory.total,memory.free --format=csv,noheader,nounits` lines (MiB)
fn parse_nvidia_smi(raw: &str) -> Vec<RawGpu> {
    let mib = |s: &str| s.trim().parse::<f64>().ok().map(|m| m * 1_048_576.0);
    raw.lines()
        .filter_map(|l| {
            let (rest, free) = l.rsplit_once(',')?;
            let (name, total) = rest.rsplit_once(',')?;
            Some(RawGpu { name: name.trim().into(), vendor: Some(Vendor::Nvidia), memory: mib(total), free: mib(free), cl: "NV", ..Default::default() })
        })
        .collect()
}

/// adds each NVIDIA card's CUDA level and driver from `compute_cap,driver_version` lines
fn add_cuda_level(gpus: &mut [RawGpu], raw: &str) {
    for (g, l) in gpus.iter_mut().filter(|g| g.vendor == Some(Vendor::Nvidia)).zip(raw.lines()) {
        let Some((cap, driver)) = l.split_once(',') else { continue };
        g.compute_cap = cap.trim().parse().ok();
        g.driver = Some(driver.trim().to_string());
    }
}

/// AMD sysfs mem_info_vram_total and mem_info_vram_used (bytes) into (total, free)
fn amd_vram(total: Option<&str>, used: Option<&str>) -> (Option<f64>, Option<f64>) {
    let total_b = total.and_then(|s| s.trim().parse::<f64>().ok());
    let used_b = used.and_then(|s| s.trim().parse::<f64>().ok());
    (total_b, total_b.zip(used_b).map(|(t, u)| (t - u).max(0.0)))
}

/// (platform tag such as INTEL/0, device name, memory in bytes) for each device in `clinfo --raw`
fn clinfo_gpus(raw: &str) -> Vec<(String, String, f64)> {
    let mut out: Vec<(String, String, f64)> = vec![];
    for l in raw.lines() {
        let mut w = l.split_whitespace();
        let (Some(tag), Some(key)) = (w.next(), w.next()) else { continue };
        let (tag, value) = (tag.trim_matches(|c| c == '[' || c == ']').to_string(), w.collect::<Vec<_>>().join(" "));
        match key {
            "CL_DEVICE_NAME" => out.push((tag, value.replace("(R)", "").replace("(TM)", "").replace("(tm)", ""), 0.0)),
            "CL_DEVICE_GLOBAL_MEM_SIZE" => {
                if let (Some(last), Ok(b)) = (out.last_mut().filter(|d| d.0 == tag), value.parse::<f64>()) {
                    last.2 = b;
                }
            }
            _ => {}
        }
    }
    out
}

/// the cards under /sys/class/drm (card0, card1; not their outputs such as card0-DP-1); none off Linux
fn drm_cards() -> Vec<std::path::PathBuf> {
    let card = |name: &str| name.starts_with("card") && !name.contains('-');
    let mut cards: Vec<_> = fs::read_dir("/sys/class/drm").into_iter().flatten().flatten().filter(|e| card(&e.file_name().to_string_lossy())).map(|e| e.path()).collect();
    cards.sort();
    cards
}

/// What tells a changed computer from the one a cached profile was measured on, read without the copy test or a
/// card query: the memory, the threads, and the vendor of each card under /sys/class/drm.
pub(crate) fn computer() -> String {
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get());
    let vendors: Vec<String> = drm_cards().iter().map(|c| fs::read_to_string(c.join("device/vendor")).unwrap_or_default().trim().to_string()).collect();
    format!("{} GB, {threads} threads, cards {}", memory_bytes().map_or(0.0, gb), vendors.join(" "))
}

/// every graphics card on this computer, as read; `windows` is the Windows answer, which holds its list
pub(crate) fn gpus(sys: &Sys, windows: Option<&serde_json::Value>, notes: &mut Notes) -> Vec<RawGpu> {
    let mut gpus = vec![];
    if cfg!(windows) {
        return windows_gpus(sys, windows, notes);
    }
    if let Some(raw) = sys.run("nvidia_memory") {
        gpus.extend(parse_nvidia_smi(&raw));
        if !gpus.is_empty() {
            notes.from("gpus", "nvidia-smi");
            match sys.run("nvidia_compute") {
                Some(raw) => add_cuda_level(&mut gpus, &raw),
                None => notes.unread("gpus.nvidia.compute_cap", "this driver does not answer the compute_cap query"),
            }
        }
    }
    let nvidia_read = !gpus.is_empty();
    for card in drm_cards() {
        let dev = card.join("device");
        let text = |f: &str| fs::read_to_string(dev.join(f)).ok();
        let driver = fs::read_link(dev.join("driver")).ok().and_then(|p| p.file_name().map(|s| s.to_string_lossy().to_string()));
        match text("vendor").unwrap_or_default().trim() {
            "0x1002" => {
                let (memory, free) = amd_vram(text("mem_info_vram_total").as_deref(), text("mem_info_vram_used").as_deref());
                let name = text("product_name").map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).unwrap_or_else(|| "AMD graphics".into());
                // an AMD APU shares the system's memory; its mem_info_vram_total is only the slice set aside in firmware.
                // UNCHECKED: this test for an APU (no vendor file, 2 GiB or less, a GTT size) never ran on one; a GUESS
                // from the amdgpu driver's documentation
                let unified = text("mem_info_vram_vendor").is_none() && memory.is_some_and(|m| m <= 2.0 * GIB) && dev.join("mem_info_gtt_total").exists();
                gpus.push(RawGpu { name, vendor: Some(Vendor::Amd), memory, free, unified, driver, cl: "AMD", ..Default::default() });
            }
            "0x8086" => {
                // integrated Intel graphics sit at PCI address 00:02.0 and share the system's memory; a card has its own
                let integrated = fs::read_link(&dev).ok().and_then(|p| p.file_name().map(|s| s.to_string_lossy().ends_with(":00:02.0"))).unwrap_or(false);
                gpus.push(RawGpu { name: "Intel graphics".into(), vendor: Some(Vendor::Intel), unified: integrated, driver, cl: "INTEL", ..Default::default() });
            }
            "0x10de" if !nvidia_read => {
                gpus.push(RawGpu { name: "NVIDIA graphics".into(), vendor: Some(Vendor::Nvidia), driver, cl: "NV", ..Default::default() });
                notes.unread("gpus.nvidia", "an NVIDIA card is there but nvidia-smi is not, so its memory is not read");
            }
            _ => {}
        }
    }
    let needs_name = |g: &RawGpu| g.vendor != Some(Vendor::Nvidia) && (g.memory.is_none() && !g.unified || g.name.ends_with("graphics"));
    if gpus.iter().any(needs_name) {
        // Intel's xe driver keeps the memory size out of sysfs (the PCI window is bigger than the memory); OpenCL knows
        // the name and the size of each card
        let found = sys.run("clinfo").map(|o| clinfo_gpus(&o)).unwrap_or_default();
        if !found.is_empty() {
            notes.from("gpus.names", "clinfo --raw");
        }
        let mut found = found.into_iter();
        for g in gpus.iter_mut().filter(|g| needs_name(g)) {
            if let Some((_, name, bytes)) = found.by_ref().find(|(tag, _, _)| tag.starts_with(g.cl)) {
                g.name = name;
                if g.memory.is_none() && !g.unified {
                    g.memory = Some(bytes);
                }
            }
        }
    }
    if cfg!(all(target_os = "macos", target_arch = "aarch64")) {
        // every Apple silicon Mac has its graphics on the chip, sharing the computer's memory
        let name = sys.run("mac_brand").map_or_else(|| "Apple graphics".into(), |s| s.trim().to_string());
        gpus.push(RawGpu { name, vendor: Some(Vendor::Apple), unified: true, ..Default::default() });
        notes.from("gpus", "sysctl machdep.cpu.brand_string (Apple silicon, unified memory)");
    }
    if cfg!(all(target_os = "macos", target_arch = "x86_64")) {
        // shortcut: an Intel Mac's cards are not read (system_profiler is slow and its text changes), so such a Mac is judged on its processor; upgrade with a recorded system_profiler output
        notes.unread("gpus", "graphics cards of an Intel Mac are not read");
    }
    for g in &gpus {
        if g.memory.is_none() && !g.unified {
            notes.unread(&format!("gpus.{}.memory_gb", g.name), "the driver does not report this card's memory");
        }
        if g.free.is_none() && !g.unified {
            notes.unread(&format!("gpus.{}.free_gb", g.name), "the driver does not report this card's free memory");
        }
    }
    if !notes.from.contains_key("gpus") && !gpus.is_empty() {
        notes.from("gpus", "/sys/class/drm");
    }
    gpus
}

/// NVIDIA cards are read by nvidia-smi; any other card comes from the one Windows answer (`windows_video`).
fn windows_gpus(sys: &Sys, windows: Option<&serde_json::Value>, notes: &mut Notes) -> Vec<RawGpu> {
    let mut gpus = vec![];
    if let Some(raw) = sys.run("nvidia_memory") {
        gpus.extend(parse_nvidia_smi(&raw));
        if let Some(raw) = sys.run("nvidia_compute") {
            add_cuda_level(&mut gpus, &raw);
        }
    }
    let nvidia_read = !gpus.is_empty();
    if nvidia_read {
        notes.from("gpus", "nvidia-smi");
    }
    for (g, exact) in windows.map(windows_video).unwrap_or_default() {
        if g.vendor == Some(Vendor::Nvidia) && nvidia_read {
            continue;
        }
        if !exact {
            notes.unread(
                &format!("gpus.{}.memory_gb", g.name),
                "the driver's registry entry gave no memory size; Windows itself reports at most 4 GB for a card (a 32-bit field), so the card may have more",
            );
        }
        notes.from.entry("gpus".into()).or_insert_with(|| "Win32_VideoController and the display drivers' registry entries".into());
        gpus.push(g);
    }
    gpus
}

/// The cards of the Windows answer, each with whether its memory is exact. Exact is `memory`: the 64-bit
/// `HardwareInformation.qwMemorySize` of the display driver's registry entry (under Control\Class\{4d36e968-...},
/// the display adapter class) whose `DriverDesc` is the card's name. Without it the card is held to `ram`,
/// Win32_VideoController's AdapterRAM, a 32-bit number that stops at 4 GB (no guess above it).
// shortcut: never run on a real Windows card, DXGI (needs a COM call) is the upgrade
fn windows_video(v: &serde_json::Value) -> Vec<(RawGpu, bool)> {
    let list = match &v["gpus"] {
        serde_json::Value::Array(a) => a.clone(),
        serde_json::Value::Null => vec![],
        one => vec![one.clone()],
    };
    list.iter()
        .filter_map(|g| {
            let name = g["name"].as_str()?.trim().to_string();
            let lower = name.to_lowercase();
            // the basic display driver of a virtual machine is not a card
            if lower.contains("basic") || lower.contains("remote display") || lower.contains("virtual") {
                return None;
            }
            let vendor = vendor_from_name(&lower)?;
            let size = |key: &str| g[key].as_f64().filter(|b| *b > 0.0);
            let exact = size("memory");
            Some((RawGpu { name, vendor: Some(vendor), memory: exact.or(size("ram")), driver: g["driver"].as_str().map(String::from), ..Default::default() }, exact.is_some()))
        })
        .collect()
}

fn vendor_from_name(lower: &str) -> Option<Vendor> {
    if lower.contains("nvidia") || lower.contains("geforce") {
        Some(Vendor::Nvidia)
    } else if lower.contains("amd") || lower.contains("radeon") {
        Some(Vendor::Amd)
    } else if lower.contains("intel") {
        Some(Vendor::Intel)
    } else {
        None
    }
}

/// What each card can compute with, from its vendor and the OS (not a test run). NVIDIA: CUDA and Vulkan. AMD: Vulkan,
/// and ROCm where the kernel's compute device /dev/kfd exists (Linux only). Intel: Vulkan and SYCL (oneAPI) on Linux
/// and Windows. Apple: Metal.
fn compute_paths(vendor: Vendor, rocm_device: bool) -> Vec<ComputePath> {
    match vendor {
        Vendor::Nvidia => vec![ComputePath::Cuda, ComputePath::Vulkan],
        Vendor::Amd if rocm_device => vec![ComputePath::Rocm, ComputePath::Vulkan],
        Vendor::Amd => vec![ComputePath::Vulkan],
        Vendor::Intel => vec![ComputePath::Vulkan, ComputePath::Sycl],
        Vendor::Apple => vec![ComputePath::Metal],
        Vendor::Other => vec![],
    }
}

/// Memory bandwidth of the card in GB/s, from the vendors' published specifications, matched on the card's name.
/// GUESS until checked: these figures were written from the vendors' product pages as remembered and not fetched
/// again in this step; the three cards of the build machines are the ones a person has seen. A card that is not in
/// the list has none (null), and the tiering uses its own guess.
const GPU_BANDWIDTH: &[(&str, f64)] = &[
    ("GTX 1650", 128.0),
    ("GTX 1070 Ti", 256.0),
    ("GTX 1060", 192.0),
    ("RTX 2060", 336.0),
    ("RTX 3060", 360.0),
    ("RTX 3070", 448.0),
    ("RTX 3080", 760.0),
    ("RTX 3090", 936.0),
    ("RTX 4060 Ti", 288.0),
    ("RTX 4060", 272.0),
    ("RTX 4070", 504.0),
    ("RTX 4080", 717.0),
    ("RTX 4090", 1008.0),
    ("RTX 5070", 672.0),
    ("RTX 5080", 960.0),
    ("RTX 5090", 1792.0),
    ("Arc Pro B60", 456.0),
    ("Arc B580", 456.0),
    ("Arc A770", 560.0),
    ("Arc A750", 512.0),
    ("RX 7600", 288.0),
    ("RX 7800 XT", 624.0),
    ("RX 7900 XTX", 960.0),
    ("RX 6800", 512.0),
];

/// Unified memory bandwidth of Apple chips in GB/s from Apple's chip announcements. GUESS until checked (as above).
/// The first match wins, so a Max, Pro or Ultra comes before its base chip.
const APPLE_BANDWIDTH: &[(&str, f64)] = &[
    ("M4 Max", 410.0),
    ("M4 Pro", 273.0),
    ("M4", 120.0),
    ("M3 Ultra", 819.0),
    ("M3 Max", 400.0),
    ("M3 Pro", 150.0),
    ("M3", 100.0),
    ("M2 Ultra", 800.0),
    ("M2 Max", 400.0),
    ("M2 Pro", 200.0),
    ("M2", 100.0),
    ("M1 Ultra", 800.0),
    ("M1 Max", 400.0),
    ("M1 Pro", 200.0),
    ("M1", 68.25),
];

/// A laptop card carries its desktop card's name and not its memory, so it gets no figure and goes the way of an
/// unknown card: a name with Laptop, Mobile or Max-Q, or a letter right after the model number (RX 7600M, RX 7600S,
/// Arc A770M).
// shortcut: an older laptop card whose driver writes the plain desktop name (GTX 10 series) is not told apart, until the profile reads whether the computer is a laptop
fn known_bandwidth(name: &str, vendor: Vendor) -> Option<f64> {
    let table = if vendor == Vendor::Apple { APPLE_BANDWIDTH } else { GPU_BANDWIDTH };
    if vendor != Vendor::Apple && ["Laptop", "Mobile", "Max-Q"].iter().any(|w| name.contains(w)) {
        return None;
    }
    let whole = |k: &str| name.find(k).is_some_and(|i| !name[i + k.len()..].starts_with(|c: char| c.is_ascii_alphanumeric()));
    table.iter().find(|(k, _)| whole(k)).map(|(_, b)| *b)
}

/// the share of an Apple Mac's memory its graphics may use: Metal's recommended working set is about two thirds of
/// the memory up to 36 GB and three quarters above. GUESS: seen in llama.cpp reports (10.7 GB on a 16 GB Mac), not
/// stated by Apple, which only documents that `recommendedMaxWorkingSetSize` exists.
fn apple_gpu_share(total_gb: f64) -> f64 {
    if total_gb <= 36.0 {
        2.0 / 3.0
    } else {
        0.75
    }
}

// ---------- disk ----------

/// what the profile's `from` says of the disk figure
const DISK_READER: &str = if cfg!(windows) { "System.IO.DriveInfo" } else { "df -Pk" };

/// free space, in GB, of the filesystem that holds `dir`
pub(crate) fn free_disk_gb(dir: &FsPath, sys: &Sys) -> Option<f64> {
    if cfg!(windows) {
        let raw = sys.run_with("windows_disk", &[], &[("HI_AI_PROBE_PATH", &dir.to_string_lossy())])?;
        return raw.trim().parse::<f64>().ok().map(gb);
    }
    // df wants a folder that is there: the nearest one above a models folder that is not made yet
    let there = dir.ancestors().find(|p| p.exists())?;
    df_available_bytes(&sys.run_with("df", &[there.as_os_str()], &[])?).map(gb)
}

/// the Available column of `df -Pk` (1024-byte blocks): the number before the Capacity column, since a device name
/// may hold spaces
fn df_available_bytes(out: &str) -> Option<f64> {
    let columns: Vec<&str> = out.lines().nth(1)?.split_whitespace().collect();
    let capacity = columns.iter().position(|c| c.ends_with('%'))?;
    Some(columns.get(capacity.checked_sub(1)?)?.parse::<f64>().ok()? * 1024.0)
}

// ---------- memory copy test ----------

/// Copies memory on up to 8 threads for about 200 ms and returns the GB per second copied (bytes copied, not read
/// plus written). Each thread has its own buffers, 8 to 64 MiB each, well above any processor cache and never more
/// than an eighth of the available memory in all. Not cached here: `hardware::get` runs it once and holds the lock.
pub(crate) fn copy_test(threads: u32, available_bytes: f64) -> Option<f64> {
    let workers = threads.clamp(1, 8) as usize;
    let per_buffer = usize::try_from(crate::round_to_u64(available_bytes / 8.0 / workers as f64 / 2.0)).unwrap_or(usize::MAX).clamp(8 << 20, 64 << 20);
    if available_bytes < (workers * per_buffer * 2 * 2) as f64 {
        return None;
    }
    let limit = Duration::from_millis(200);
    let runs: Vec<(u64, f64)> = std::thread::scope(|s| {
        let handles: Vec<_> = (0..workers)
            .map(|_| {
                s.spawn(move || {
                    // non-zero fill so every page is really there before the clock starts
                    let src = vec![1u8; per_buffer];
                    let mut dst = vec![2u8; per_buffer];
                    let (start, mut bytes) = (Instant::now(), 0u64);
                    while start.elapsed() < limit {
                        dst.copy_from_slice(std::hint::black_box(&src));
                        std::hint::black_box(&mut dst);
                        bytes += per_buffer as u64;
                    }
                    (bytes, start.elapsed().as_secs_f64())
                })
            })
            .collect();
        handles.into_iter().filter_map(|h| h.join().ok()).collect()
    });
    // over the longest thread's own loop: the time to start the threads and fill their buffers is not copying time
    let (copied, secs) = runs.iter().fold((0u64, 0f64), |(bytes, secs), run| (bytes + run.0, secs.max(run.1)));
    (copied > 0 && secs > 0.0).then(|| (copied as f64 / secs / GB * 10.0).round() / 10.0)
}

// ---------- the profile ----------

#[derive(Default)]
pub(crate) struct Notes {
    pub from: BTreeMap<String, String>,
    pub unread: BTreeMap<String, String>,
}

impl Notes {
    fn from(&mut self, field: &str, source: &str) {
        self.from.insert(field.into(), source.into());
    }
    fn unread(&mut self, field: &str, why: &str) {
        self.unread.insert(field.into(), why.into());
    }
}

fn gb(bytes: f64) -> f64 {
    (bytes / GB * 100.0).round() / 100.0
}

/// the whole profile; `models_dir` is where the models are kept, for the disk
pub(crate) fn measure(models_dir: &FsPath, sys: &Sys, now_secs: i64) -> Profile {
    let mut notes = Notes::default();
    #[cfg(target_os = "linux")]
    let memory = {
        let meminfo = fs::read_to_string("/proc/meminfo").unwrap_or_default();
        let cgroup = fs::read_to_string("/proc/self/cgroup").unwrap_or_default();
        let read = |p: &FsPath| fs::read_to_string(p).ok();
        let total = capped_meminfo_bytes("MemTotal:", &meminfo, &cgroup, read);
        let swap = meminfo_kb(&meminfo, "SwapTotal:").map(|k| k * 1024.0);
        total.map(|t| (t, free_memory_bytes_from(&meminfo, &cgroup, read).unwrap_or(0.0), swap.unwrap_or(0.0)))
    };
    let windows = windows_all(sys);
    #[cfg(not(target_os = "linux"))]
    let memory = other_memory(sys, windows.as_ref());
    let memory = match memory {
        Some((t, a, s)) => {
            notes.from(
                "memory",
                if cfg!(target_os = "linux") {
                    "/proc/meminfo and the cgroup limits"
                } else if cfg!(target_os = "macos") {
                    "sysctl hw.memsize, vm_stat, sysctl vm.swapusage"
                } else {
                    "Win32_OperatingSystem, Win32_PageFileUsage"
                },
            );
            Memory { total_gb: gb(t), available_gb: gb(a), swap_gb: gb(s) }
        }
        None => {
            notes.unread("memory", "the system did not report its memory");
            Memory { total_gb: 0.0, available_gb: 0.0, swap_gb: 0.0 }
        }
    };
    let cpu = cpu_profile(sys, windows.as_ref(), &mut notes);
    if !cpu.features.is_empty() {
        notes.from("cpu.features", if cfg!(target_os = "linux") { "/proc/cpuinfo flags" } else { "the processor's feature list" });
    }
    let rocm_device = FsPath::new("/dev/kfd").exists();
    let raw = gpus(sys, windows.as_ref(), &mut notes);
    let gpus: Vec<Gpu> = raw
        .iter()
        .map(|g| {
            let vendor = g.vendor.unwrap_or(Vendor::Other);
            let memory_gb = if g.unified {
                // shared memory: the slice the system lets the card use
                notes.from(
                    &format!("gpus.{}.memory_gb", g.name),
                    if vendor == Vendor::Apple { "a share of the computer's memory (two thirds, above 36 GB three quarters: a guess)" } else { "half of the computer's memory (a guess)" },
                );
                Some(gb(memory.total_gb * 1e9 * if vendor == Vendor::Apple { apple_gpu_share(memory.total_gb) } else { 0.5 }))
            } else {
                g.memory.map(gb)
            };
            let free_gb = if g.unified { memory_gb.map(|m| m.min(memory.available_gb)) } else { g.free.map(gb) };
            let bandwidth_gb_s = known_bandwidth(&g.name, vendor);
            if bandwidth_gb_s.is_none() {
                let stand_in = if g.unified { "its token speeds use the computer's own memory speed" } else { "its token speeds are a guess from an entry level card" };
                notes.unread(&format!("gpus.{}.bandwidth_gb_s", g.name), &format!("the card's memory speed is not in hi.ai's list; {stand_in}"));
            }
            Gpu {
                name: g.name.clone(),
                vendor,
                memory_gb,
                free_gb,
                unified: g.unified,
                bandwidth_gb_s,
                paths: compute_paths(vendor, rocm_device && cfg!(target_os = "linux")),
                driver: g.driver.clone(),
            }
        })
        .collect();
    let disk_free = free_disk_gb(models_dir, sys);
    match disk_free {
        Some(_) => notes.from("disk", &format!("{DISK_READER} {}", crate::setup::tilde(models_dir))),
        None => notes.unread("disk", "the free space could not be read"),
    }
    let bandwidth_gb_s = copy_test(cpu.threads, memory.available_gb * 1e9);
    match bandwidth_gb_s {
        Some(_) => notes.from("bandwidth_gb_s", "copy test, 200 ms"),
        None => notes.unread("bandwidth_gb_s", "too little free memory to run the copy test"),
    }
    Profile {
        measured: format!("{}Z", crate::calls::iso(now_secs)),
        memory,
        cpu,
        gpus,
        disk: Disk { path: crate::setup::tilde(models_dir), free_gb: disk_free.unwrap_or(0.0) },
        bandwidth_gb_s,
        from: notes.from,
        unread: notes.unread,
    }
}

/// The view the model jobs have always had: memory and cards in GiB with a CUDA level, measured live (free memory
/// moves). The cards come from the same readers as the profile.
pub(crate) fn hardware() -> serde_json::Value {
    use serde_json::json;
    let round = |b: f64| (b / GIB * 10.0).round() / 10.0;
    let (sys, mut notes) = (Sys::default(), Notes::default());
    let windows = windows_all(&sys);
    let mut cards: Vec<serde_json::Value> = vec![];
    for g in gpus(&sys, windows.as_ref(), &mut notes) {
        let vendor = g.vendor.unwrap_or(Vendor::Other);
        let mut c = json!({"name": g.name, "vendor": format!("{vendor:?}").to_lowercase(), "vram_gb": g.memory.map(round), "free_vram_gb": g.free.map(round)});
        if vendor == Vendor::Nvidia {
            if let Some(cap) = g.compute_cap {
                c["compute_cap"] = json!(cap);
            }
            if let Some(d) = &g.driver {
                c["driver"] = json!(d);
            }
        }
        cards.push(c);
    }
    #[cfg(target_os = "linux")]
    let (ram, free) = (memory_bytes(), free_memory_bytes());
    #[cfg(not(target_os = "linux"))]
    let (ram, free) = other_memory(&sys, windows.as_ref()).map_or((None, None), |m| (Some(m.0), Some(m.1)));
    json!({"ram_gb": ram.map(round), "free_ram_gb": free.map(round), "gpus": cards})
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn free_memory_readers_parse_meminfo_nvidia_smi_and_amd_sysfs() {
        let meminfo = "MemTotal:       32768000 kB\nMemFree:         2000000 kB\nMemAvailable:   15728640 kB\n";
        let cg = "0::/user.slice/app.scope\n";
        assert_eq!(free_memory_bytes_from(meminfo, cg, |_| None), Some(15728640.0 * 1024.0));
        let capped = free_memory_bytes_from(meminfo, cg, |p| p.ends_with("app.scope/memory.max").then(|| "8589934592\n".into()));
        assert_eq!(capped, Some(8_589_934_592.0));
        // what the cgroup already holds is not free: 8 GiB limit, 3 GiB held of which 1 GiB is inactive file cache
        let held = free_memory_bytes_from(meminfo, cg, |p| match p.file_name()?.to_str()? {
            "memory.max" if p.ends_with("app.scope/memory.max") => Some("8589934592\n".into()),
            "memory.current" if p.ends_with("app.scope/memory.current") => Some("3221225472\n".into()),
            "memory.stat" if p.ends_with("app.scope/memory.stat") => Some("anon 2147483648\ninactive_file 1073741824\nfile_mapped 268435456\n".into()),
            _ => None,
        });
        // 8 GiB less (3 GiB less the 0.75 GiB of cache nothing maps)
        assert_eq!(held, Some(6_174_015_488.0), "free memory under a cgroup limit subtracts what the cgroup already holds");
        assert_eq!(free_memory_bytes_from("MemTotal: 1000 kB\n", cg, |_| None), None);

        let nv = "NVIDIA GeForce RTX 3090, 24576, 15360\nNVIDIA Tesla, 16384, [N/A]\n";
        let parsed = parse_nvidia_smi(nv);
        assert_eq!(parsed.len(), 2);
        assert_eq!((parsed[0].name.as_str(), parsed[0].memory, parsed[0].free), ("NVIDIA GeForce RTX 3090", Some(24576.0 * 1_048_576.0), Some(15360.0 * 1_048_576.0)));
        assert_eq!((parsed[1].memory, parsed[1].free), (Some(16384.0 * 1_048_576.0), None));
        // the CUDA level goes to the NVIDIA cards in order; a card the query skipped keeps none
        let mut cards = vec![RawGpu { vendor: Some(Vendor::Amd), ..Default::default() }, parsed[0].clone(), parsed[1].clone()];
        add_cuda_level(&mut cards, "7.5, 615.78.08\n");
        assert_eq!((cards[0].driver.as_deref(), cards[1].compute_cap, cards[1].driver.as_deref(), cards[2].driver.as_deref()), (None, Some(7.5), Some("615.78.08"), None));

        assert_eq!(amd_vram(Some("17179869184\n"), Some("2147483648\n")), (Some(17_179_869_184.0), Some(15_032_385_536.0)));
        assert_eq!(amd_vram(Some("8589934592\n"), None), (Some(8_589_934_592.0), None));
        assert_eq!(amd_vram(None, None), (None, None));
    }

    #[test]
    fn cpuinfo_gives_model_cores_and_features() {
        let x86 = "processor\t: 0\nmodel name\t: Test CPU 3000\nphysical id\t: 0\ncore id\t\t: 0\nflags\t\t: fpu avx2 avx512f avx_vnni amx_tile\n\n\
                   processor\t: 1\nmodel name\t: Test CPU 3000\nphysical id\t: 0\ncore id\t\t: 0\nflags\t\t: fpu avx2\n\n\
                   processor\t: 2\nmodel name\t: Test CPU 3000\nphysical id\t: 0\ncore id\t\t: 1\nflags\t\t: fpu avx2\n";
        assert_eq!(linux_cpu(x86), (Some("Test CPU 3000".into()), Some(2)));
        assert_eq!(linux_features(x86), vec![CpuFeature::Avx2, CpuFeature::Avx512, CpuFeature::AvxVnni, CpuFeature::Amx]);
        let arm = "processor\t: 0\nFeatures\t: fp asimd evtstrm sve\nCPU part\t: 0xd40\n\nModel\t\t: Test Board\n";
        assert_eq!(linux_cpu(arm), (Some("Test Board".into()), None));
        assert_eq!(linux_features(arm), vec![CpuFeature::Neon, CpuFeature::Sve]);
    }

    #[test]
    fn macos_and_windows_outputs_parse() {
        let vm = "Mach Virtual Memory Statistics: (page size of 16384 bytes)\nPages free:                               10000.\nPages active:                            300000.\nPages inactive:                           50000.\nPages speculative:                         2000.\n";
        let (total, available, swap) = macos_memory("17179869184\n", vm, "total = 2048.00M  used = 1024.00M  free = 1024.00M  (encrypted)\n").unwrap();
        assert_eq!((total, available, swap), (17_179_869_184.0, 62000.0 * 16384.0, 2048.0 * 1_048_576.0));
        let v = json!({"mem_total_kb": 16_000_000, "mem_free_kb": 8_000_000, "swap_mb": null, "cpu": "Test CPU", "cores": 8, "threads": 16,
            "gpus": [{"name": "Microsoft Basic Display Adapter", "ram": 0, "driver": "1"}, {"name": "AMD Radeon RX 7600", "ram": 4294967295u64, "driver": "32.0"}]});
        assert_eq!(windows_memory(&v), Some((16_384_000_000.0, 8_192_000_000.0, 0.0)));
        let gpus = windows_video(&v);
        assert_eq!((gpus.len(), gpus[0].0.vendor, gpus[0].0.memory, gpus[0].1), (1, Some(Vendor::Amd), Some(4_294_967_295.0), false));
        // one card: PowerShell writes an object, not a list of one
        assert_eq!(windows_video(&json!({"gpus": {"name": "NVIDIA GeForce RTX 4060", "ram": 4294967295u64, "driver": "1"}})).len(), 1);
    }

    /// NOT captured from a real machine: this is the shape the `windows_all` command writes, put together from the
    /// documented formats (ConvertTo-Json of Win32_VideoController and of a REG_QWORD registry value). A card above
    /// 4 GB gets its size from the registry; one whose driver entry has no such value, or keeps it as bytes, is held
    /// to AdapterRAM and gets the note.
    #[test]
    fn a_windows_card_takes_its_memory_from_the_registry() {
        let out = r#"{"mem_total_kb":33400000,"mem_free_kb":20000000,"swap_mb":4096,"cpu":"Test CPU","cores":8,"threads":16,"gpus":[
            {"name":"AMD Radeon RX 7800 XT","ram":4293918720,"driver":"32.0.12033.1030","memory":17163091968},
            {"name":"Intel(R) Arc(TM) A770 Graphics","ram":4293918720,"driver":"32.0.101.6078","memory":null},
            {"name":"AMD Radeon RX 6800","ram":4293918720,"driver":"31.0","memory":[0,0,0,0,4,0,0,0]},
            {"name":"Microsoft Basic Display Adapter","ram":0,"driver":"10.0","memory":null}]}"#;
        let answer: serde_json::Value = serde_json::from_str(out).unwrap();
        let mut notes = Notes::default();
        // no program is started: the PATH is empty, so the cards come from the answer alone
        let cards = windows_gpus(&Sys { path: Some("".into()) }, Some(&answer), &mut notes);
        let read: Vec<(&str, Option<f64>)> = cards.iter().map(|g| (g.name.as_str(), g.memory)).collect();
        assert_eq!(read, [("AMD Radeon RX 7800 XT", Some(17_163_091_968.0)), ("Intel(R) Arc(TM) A770 Graphics", Some(4_293_918_720.0)), ("AMD Radeon RX 6800", Some(4_293_918_720.0))]);
        assert!(!notes.unread.contains_key("gpus.AMD Radeon RX 7800 XT.memory_gb"), "an exact size carries no note");
        for held in ["Intel(R) Arc(TM) A770 Graphics", "AMD Radeon RX 6800"] {
            assert!(notes.unread[&format!("gpus.{held}.memory_gb")].contains("at most 4 GB"), "{held}");
        }
        assert!(windows_gpus(&Sys { path: Some("".into()) }, None, &mut Notes::default()).is_empty(), "no answer, no cards");
    }

    #[test]
    fn df_gives_the_free_space_of_a_folder() {
        let out = "Filesystem     1024-blocks      Used Available Capacity Mounted on
/dev/mapper/my disk   98831908  61234567  32553341      66% /
";
        assert_eq!(df_available_bytes(out), Some(32_553_341.0 * 1024.0));
        assert_eq!(
            df_available_bytes(
                "df: no such file
"
            ),
            None
        );
        // the real df through the table, for a models folder that is not made yet
        #[cfg(unix)]
        assert!(free_disk_gb(&std::env::temp_dir().join("hi-ai-not-made/local"), &Sys::default()).is_some());
    }

    #[test]
    fn clinfo_names_and_sizes() {
        let raw = "[NV/0]       CL_DEVICE_NAME                                  NVIDIA GeForce GTX 1070 Ti\n[NV/0]       CL_DEVICE_GLOBAL_MEM_SIZE                       8500871168\n\
                   [INTEL/0]    CL_DEVICE_NAME                                  Intel(R) Arc(TM) Pro B60 Graphics\n[INTEL/0]    CL_DEVICE_GLOBAL_MEM_SIZE                       24385683456\n";
        let found = clinfo_gpus(raw);
        assert_eq!((found[1].0.as_str(), found[1].1.as_str(), found[1].2), ("INTEL/0", "Intel Arc Pro B60 Graphics", 24_385_683_456.0));
        assert!(clinfo_gpus("").is_empty());
    }

    #[test]
    fn no_command_asks_for_a_password() {
        for c in COMMANDS {
            assert!(!["sudo", "pkexec", "doas", "su", "gksu", "runas"].contains(&c.program), "{} starts {}", c.id, c.program);
            assert!(c.args.iter().all(|a| !["sudo", "pkexec", "doas"].contains(a)), "{} passes a privilege program as an argument", c.id);
        }
    }

    /// a whole measurement with a PATH that holds a sudo, pkexec and doas which write a marker: none of them starts,
    /// and the fake nvidia-smi on that PATH is the one the profile reads
    #[cfg(unix)]
    #[test]
    fn a_measurement_never_starts_sudo() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("hi-ai-hw-path-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let marker = dir.join("marker");
        for name in ["sudo", "pkexec", "doas"] {
            fs::write(dir.join(name), format!("#!/bin/sh\necho {name} >> {}\n", marker.display())).unwrap();
        }
        fs::write(dir.join("nvidia-smi"), "#!/bin/sh\ncase \"$1\" in *compute_cap*) echo '8.6, 570.1';; *) echo 'Test Card, 8192, 4096';; esac\n").unwrap();
        for entry in fs::read_dir(&dir).unwrap().flatten() {
            fs::set_permissions(entry.path(), fs::Permissions::from_mode(0o755)).unwrap();
        }
        let sys = Sys { path: Some(dir.clone().into_os_string()) };
        let profile = measure(&dir, &sys, 0);
        let card = profile.gpus.iter().find(|g| g.name == "Test Card").expect("the nvidia-smi on the PATH was read");
        assert_eq!((card.memory_gb, card.driver.as_deref()), (Some(8.59), Some("570.1")));
        assert!(!marker.exists(), "a privilege program was started");
        // a card no program on this PATH can read (an Intel Arc without clinfo) is in the answer with its note
        for g in profile.gpus.iter().filter(|g| g.memory_gb.is_none()) {
            assert!(profile.unread.contains_key(&format!("gpus.{}.memory_gb", g.name)), "{} has no memory and no note", g.name);
        }
        assert_eq!(profile.unread.get("disk").map(String::as_str), Some("the free space could not be read"), "no df on this PATH");
        assert!(!profile.from.contains_key("disk"), "a figure that was not read names no reader");
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_copy_test_measures_something() {
        let speed = copy_test(2, 8e9).expect("8 GB is enough");
        assert!(speed > 0.5, "{speed}");
        assert_eq!(copy_test(2, 20e6), None, "too little free memory runs no test");
    }

    #[test]
    fn apple_and_card_tables_match_the_longest_name_first() {
        assert_eq!(known_bandwidth("Apple M4 Max", Vendor::Apple), Some(410.0));
        assert_eq!(known_bandwidth("Apple M2", Vendor::Apple), Some(100.0));
        assert_eq!(known_bandwidth("NVIDIA GeForce RTX 4060 Ti", Vendor::Nvidia), Some(288.0));
        assert_eq!(known_bandwidth("Mystery card", Vendor::Amd), None);
        assert!((apple_gpu_share(16.0) - 2.0 / 3.0).abs() < 1e-9 && apple_gpu_share(64.0) == 0.75);
    }

    /// names as nvidia-smi, clinfo and Windows write them
    #[test]
    fn a_laptop_card_gets_no_desktop_figure() {
        for laptop in [
            "NVIDIA GeForce RTX 4060 Laptop GPU",
            "NVIDIA GeForce RTX 3070 Ti Laptop GPU",
            "NVIDIA GeForce GTX 1650 with Max-Q Design",
            "GeForce RTX 2060 Mobile",
            "AMD Radeon RX 7600M XT",
            "AMD Radeon RX 7600S",
            "AMD Radeon RX 6800M",
            "Intel Arc A770M Graphics",
        ] {
            let vendor = vendor_from_name(&laptop.to_lowercase()).unwrap();
            assert_eq!(known_bandwidth(laptop, vendor), None, "{laptop}");
        }
        for (desktop, vendor, figure) in [
            ("NVIDIA GeForce RTX 4060", Vendor::Nvidia, 272.0),
            ("AMD Radeon RX 7600 XT", Vendor::Amd, 288.0),
            ("Intel Arc A770 Graphics", Vendor::Intel, 560.0),
            ("Intel Arc Pro B60 Graphics", Vendor::Intel, 456.0),
        ] {
            assert_eq!(known_bandwidth(desktop, vendor), Some(figure), "{desktop}");
        }
    }
}
