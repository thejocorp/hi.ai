//! The platform report (S103): what this system calls itself and how it is set up. One shape for GET /platform.json,
//! `hi-ai doctor --json` and the install script tests. Shape only in this commit; the detection fills it.
//! The field names pretty_name, family_chain, family, package_manager, immutable and environment are the ones the
//! fixtures in tests/fixtures/os/<case>/expect.json assert.

use axum::{http::StatusCode, response::IntoResponse, response::Response, Json};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Platform {
    pub os: Os,
    /// the name the system gives itself: PRETTY_NAME, the macOS marketing name with its version, the Windows product name
    pub pretty_name: String,
    /// os-release ID, or macos, windows, freebsd and the like where there is no os-release
    pub id: String,
    pub version: Option<String>,
    pub codename: Option<String>,
    /// os-release VARIANT_ID, the Windows EditionID
    pub variant: Option<String>,
    /// os-release BUILD_ID, the macOS BuildVersion, the Windows CurrentBuild.UBR
    pub build: Option<String>,
    /// the system's own id first, then its ID_LIKE chain in order; [id] where there is no chain
    pub family_chain: Vec<String>,
    /// the first entry of the chain that hi.ai knows; null on macOS, Windows, the BSDs and an unknown chain
    pub family: Option<Family>,
    /// the hardware's architecture as uname names it (x86_64, aarch64, arm64); Apple silicon under Rosetta is still arm64
    pub arch: String,
    /// this process runs translated (Rosetta, Windows on ARM running x64)
    pub translated: bool,
    pub kernel: Option<String>,
    pub environment: Environment,
    /// what the environment check named: kvm, vmware, docker, podman, lxc, crostini
    pub environment_detail: Option<String>,
    /// the package manager hi.ai uses here, a command from `package_managers`; null when none fits
    pub package_manager: Option<String>,
    /// every package manager command present, from the list in docs/contracts.md
    pub package_managers: Vec<String>,
    pub session: Session,
    pub immutable: bool,
    /// the hi.ai package for this system (`package()`); null: there is none, and install.sh says so and stops
    pub package: Option<Package>,
    /// the one line the page and `hi-ai doctor` show: "Kali GNU/Linux Rolling · x86_64 · apt-get · Wayland"
    pub line: String,
    /// for each field read, where it was read ("/etc/os-release PRETTY_NAME", "sw_vers", "registry CurrentBuild")
    pub from: BTreeMap<String, String>,
    /// each field that could not be read, with the reason; the page names these instead of guessing
    pub unread: BTreeMap<String, String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Os {
    Linux,
    Macos,
    Windows,
    Bsd,
    Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Family {
    Debian,
    Rhel,
    Arch,
    Suse,
    Alpine,
    Gentoo,
    Nixos,
    Void,
    Slackware,
    Solus,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Environment {
    BareMetal,
    Vm,
    Container,
    Wsl1,
    Wsl2,
}

/// the release file install.sh picks: deb, AppImage, the server alone, the macOS disk image, the Windows setup program
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Package {
    Deb,
    Appimage,
    Server,
    Dmg,
    SetupExe,
}

/// install.sh's rule, so the report and the installer never disagree: an Apple silicon Mac (also a terminal under
/// Rosetta, where arch still reads arm64 and translated is true) gets the disk image; x86_64 Linux without a desktop session
/// the server alone, with apt-get the deb, else the AppImage; x86_64 Windows the setup program; anything else none
pub fn package(os: Os, arch: &str, translated: bool, session: Session, package_managers: &[String]) -> Option<Package> {
    match (os, arch) {
        (Os::Macos, "aarch64" | "arm64") => Some(Package::Dmg),
        (Os::Macos, "x86_64") if translated => Some(Package::Dmg),
        (Os::Linux, "x86_64") if session == Session::None => Some(Package::Server),
        (Os::Linux, "x86_64") if package_managers.iter().any(|m| m == "apt-get") => Some(Package::Deb),
        (Os::Linux, "x86_64") => Some(Package::Appimage),
        (Os::Windows, "x86_64") => Some(Package::SetupExe),
        _ => None,
    }
}

/// the desktop session; native is the macOS and Windows desktop, none a system without one
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Session {
    X11,
    Wayland,
    Native,
    None,
}

/// What detection may ask of the system. The live answers come from this machine; the fixture answers come from a case
/// folder of tests/fixtures/os (files under root/, recorded command outputs under commands/).
pub trait Source {
    /// the text of the file at this absolute path; None when it cannot be read
    fn file(&self, path: &str) -> Option<String>;
    /// the output of the command with these arguments; None when it cannot run
    fn output(&self, name: &str, args: &[&str]) -> Option<String>;
    /// the value of an environment variable; an empty value counts as unset
    fn env(&self, name: &str) -> Option<String>;
    /// whether a command is on the search path
    fn has_command(&self, name: &str) -> bool;
}

/// the real system
pub struct Live;

impl Source for Live {
    fn file(&self, path: &str) -> Option<String> {
        std::fs::read_to_string(path).ok()
    }

    fn output(&self, name: &str, args: &[&str]) -> Option<String> {
        let out = std::process::Command::new(name).args(args).stdin(std::process::Stdio::null()).stderr(std::process::Stdio::null()).output().ok()?;
        Some(String::from_utf8_lossy(&out.stdout).into_owned())
    }

    fn env(&self, name: &str) -> Option<String> {
        std::env::var(name).ok().filter(|v| !v.trim().is_empty())
    }

    fn has_command(&self, name: &str) -> bool {
        std::env::var_os("PATH").is_some_and(|path| std::env::split_paths(&path).any(|dir| dir.join(name).is_file() || dir.join(format!("{name}.exe")).is_file()))
    }
}

/// Where each read field came from, and why each field that could not be read is missing.
#[derive(Default)]
struct Notes {
    from: BTreeMap<String, String>,
    unread: BTreeMap<String, String>,
}

impl Notes {
    fn take<T>(&mut self, field: &str, value: Option<T>, from: &str, why: &str) -> Option<T> {
        if value.is_some() {
            self.from.insert(field.into(), from.into());
        } else {
            self.unread.insert(field.into(), why.into());
        }
        value
    }
}

type Keys = BTreeMap<String, String>;

/// KEY<sep>value lines; a later line of the same key wins; quotes around a value go
fn key_values(text: &str, sep: char) -> Keys {
    text.lines().filter_map(|line| line.split_once(sep)).map(|(k, v)| (k.trim().to_string(), v.trim().trim_matches(|c| c == '"' || c == '\'').to_string())).collect()
}

/// a key's value; an empty value is no value
fn key(keys: &Keys, name: &str) -> Option<String> {
    keys.get(name).filter(|v| !v.is_empty()).cloned()
}

/// the trimmed output of a command, None when it printed nothing
fn command_text(src: &dyn Source, name: &str, args: &[&str]) -> Option<String> {
    src.output(name, args).map(|t| t.trim().to_string()).filter(|t| !t.is_empty())
}

/// /etc/os-release, else /usr/lib/os-release, else the older release files: the file's label and its keys
fn linux_release(src: &dyn Source) -> Option<(String, Keys)> {
    ["/etc/os-release", "/usr/lib/os-release"].into_iter().find_map(|path| src.file(path).map(|text| (path.to_string(), key_values(&text, '=')))).or_else(|| legacy_release(src))
}

/// the older release files, in install.sh's order, as os-release keys
fn legacy_release(src: &dyn Source) -> Option<(String, Keys)> {
    let first_line = |path: &str| src.file(path).map(|text| text.lines().next().unwrap_or_default().trim().to_string());
    if let Some(text) = src.file("/etc/lsb-release") {
        let keys = key_values(&text, '=');
        let id = keys.get("DISTRIB_ID").cloned().unwrap_or_default();
        let pretty = key(&keys, "DISTRIB_DESCRIPTION").unwrap_or_else(|| id.clone());
        return Some(("/etc/lsb-release".into(), named(&id, &pretty)));
    }
    let redhat = first_line("/etc/redhat-release").map(|line| ("/etc/redhat-release", named(redhat_id(&line), &line)));
    let debian = first_line("/etc/debian_version").map(|v| ("/etc/debian_version", named("debian", &format!("Debian {v}"))));
    let alpine = first_line("/etc/alpine-release").map(|v| ("/etc/alpine-release", named("alpine", &format!("Alpine Linux {v}"))));
    let gentoo = first_line("/etc/gentoo-release").map(|line| ("/etc/gentoo-release", named("gentoo", &line)));
    let slackware = first_line("/etc/slackware-version").map(|line| ("/etc/slackware-version", named("slackware", &line)));
    redhat.or(debian).or(alpine).or(gentoo).or(slackware).map(|(label, keys)| (label.to_string(), keys))
}

fn redhat_id(line: &str) -> &'static str {
    let line = line.to_lowercase();
    ["fedora", "centos", "rocky", "almalinux"].into_iter().find(|w| line.starts_with(*w)).unwrap_or("rhel")
}

/// the keys of a release without an os-release file: its id and its name
fn named(id: &str, pretty: &str) -> Keys {
    [("ID", id.to_lowercase()), ("PRETTY_NAME", pretty.to_string())].into_iter().map(|(k, v)| (k.to_string(), v)).collect()
}

/// what the system calls itself and its version fields; each is None when it could not be read
#[derive(Default)]
struct Names {
    pretty: Option<String>,
    id: Option<String>,
    like: Vec<String>,
    version: Option<String>,
    codename: Option<String>,
    variant: Option<String>,
    build: Option<String>,
}

fn release_key(notes: &mut Notes, field: &str, label: &str, keys: &Keys, name: &str) -> Option<String> {
    notes.take(field, key(keys, name), &format!("{label} {name}"), &format!("{label} has no {name}"))
}

fn keys_names(notes: &mut Notes, label: &str, keys: &Keys) -> Names {
    let pretty = key(keys, "PRETTY_NAME").or_else(|| key(keys, "NAME"));
    Names {
        pretty: notes.take("pretty_name", pretty, &format!("{label} PRETTY_NAME"), &format!("{label} has no PRETTY_NAME or NAME")),
        id: release_key(notes, "id", label, keys, "ID").map(|id| id.to_lowercase()),
        like: key(keys, "ID_LIKE").map(|like| like.to_lowercase().split_whitespace().map(String::from).collect()).unwrap_or_default(),
        version: release_key(notes, "version", label, keys, "VERSION_ID"),
        codename: release_key(notes, "codename", label, keys, "VERSION_CODENAME"),
        variant: release_key(notes, "variant", label, keys, "VARIANT_ID"),
        build: release_key(notes, "build", label, keys, "BUILD_ID"),
    }
}

fn linux_names(src: &dyn Source, notes: &mut Notes) -> Names {
    match linux_release(src) {
        Some((label, keys)) => keys_names(notes, &label, &keys),
        None => {
            for field in ["pretty_name", "id", "version", "codename", "variant", "build"] {
                notes.unread.insert(field.into(), "no /etc/os-release or older release file".into());
            }
            Names::default()
        }
    }
}

fn not_here(notes: &mut Notes, field: &str, why: &str) {
    notes.unread.insert(field.into(), why.into());
}

/// every name field unread, with one reason
fn unread_all(notes: &mut Notes, why: &str) -> Names {
    for field in ["pretty_name", "id", "version", "codename", "variant", "build"] {
        not_here(notes, field, why);
    }
    Names::default()
}

/// Apple's release names, by major version (10.x by its minor number): support.apple.com/en-us/109033, read 17 Nov 2026
const MACOS_NAMES: [(&str, &str); 23] = [
    ("10.0", "Cheetah"),
    ("10.1", "Puma"),
    ("10.2", "Jaguar"),
    ("10.3", "Panther"),
    ("10.4", "Tiger"),
    ("10.5", "Leopard"),
    ("10.6", "Snow Leopard"),
    ("10.7", "Lion"),
    ("10.8", "Mountain Lion"),
    ("10.9", "Mavericks"),
    ("10.10", "Yosemite"),
    ("10.11", "El Capitan"),
    ("10.12", "Sierra"),
    ("10.13", "High Sierra"),
    ("10.14", "Mojave"),
    ("10.15", "Catalina"),
    ("11", "Big Sur"),
    ("12", "Monterey"),
    ("13", "Ventura"),
    ("14", "Sonoma"),
    ("15", "Sequoia"),
    ("26", "Tahoe"),
    ("27", "Golden Gate"),
];

/// the marketing name of a ProductVersion ("15.5", "10.15.7"); None for a version the table does not hold
fn macos_name(version: &str) -> Option<&'static str> {
    let mut parts = version.split('.');
    let major = parts.next()?;
    let key = if major == "10" { format!("10.{}", parts.next()?) } else { major.to_string() };
    MACOS_NAMES.iter().find(|(k, _)| *k == key).map(|(_, name)| *name)
}

/// sw_vers: ProductName and ProductVersion make the name, with the marketing name between them when the table has it
fn macos_names(src: &dyn Source, notes: &mut Notes) -> Names {
    let keys = command_text(src, "sw_vers", &[]).map(|t| key_values(&t, ':')).unwrap_or_default();
    let version = notes.take("version", key(&keys, "ProductVersion"), "sw_vers ProductVersion", "sw_vers has no ProductVersion");
    let product = key(&keys, "ProductName");
    let pretty = match (&product, &version) {
        (Some(p), Some(v)) => Some(match macos_name(v) {
            Some(name) => format!("{p} {v} {name}"),
            None => format!("{p} {v}"),
        }),
        _ => None,
    };
    not_here(notes, "codename", "macOS has no codename");
    not_here(notes, "variant", "macOS has no edition id");
    notes.from.insert("id".into(), "the system name: macos".into());
    Names {
        pretty: notes.take("pretty_name", pretty, "sw_vers ProductName and ProductVersion", "sw_vers has no ProductName or ProductVersion"),
        id: Some("macos".into()),
        like: Vec::new(),
        version,
        codename: None,
        variant: None,
        build: notes.take("build", key(&keys, "BuildVersion"), "sw_vers BuildVersion", "sw_vers has no BuildVersion"),
    }
}

/// `reg query` lines: the value name, its REG_ type, then the value (which may have spaces)
fn reg_values(text: &str) -> Keys {
    text.lines()
        .filter_map(|line| {
            let at = line.find("REG_")?;
            let name = line[..at].trim();
            let value = line[at..].split_once(char::is_whitespace)?.1.trim();
            (!name.is_empty()).then(|| (name.to_string(), value.to_string()))
        })
        .collect()
}

/// the Windows edition words hi.ai names; another EditionID leaves the pretty name unread
fn windows_edition(edition: &str) -> Option<&'static str> {
    Some(match edition {
        "Professional" => "Pro",
        "Core" => "Home",
        "Enterprise" => "Enterprise",
        "Education" => "Education",
        _ => return None,
    })
}

/// the registry: ProductName stays "Windows 10 Pro" on Windows 11, so the number comes from CurrentBuild (22000 and up is 11)
fn windows_names(src: &dyn Source, notes: &mut Notes) -> Names {
    let reg = src.output("reg", &["query", r"HKLM\SOFTWARE\Microsoft\Windows NT\CurrentVersion"]).map(|t| reg_values(&t)).unwrap_or_default();
    let build = key(&reg, "CurrentBuild");
    let edition = key(&reg, "EditionID");
    let generation = build.as_deref().and_then(|b| b.parse::<u32>().ok()).map(|b| if b >= 22000 { "11" } else { "10" });
    let word = edition.as_deref().and_then(windows_edition);
    let pretty = match (generation, word) {
        (Some(g), Some(w)) => Some(format!("Windows {g} {w}")),
        _ => None,
    };
    let ubr = key(&reg, "UBR").and_then(|u| u32::from_str_radix(u.trim_start_matches("0x"), 16).ok());
    let full_build = match (&build, ubr) {
        (Some(b), Some(u)) => Some(format!("{b}.{u}")),
        _ => None,
    };
    notes.from.insert("id".into(), "the system name: windows".into());
    not_here(notes, "codename", "Windows has no codename");
    Names {
        pretty: notes.take("pretty_name", pretty, "registry CurrentBuild and EditionID", "registry has no CurrentBuild, or an EditionID hi.ai does not name"),
        id: Some("windows".into()),
        like: Vec::new(),
        version: notes.take("version", key(&reg, "DisplayVersion"), "registry DisplayVersion", "registry has no DisplayVersion"),
        codename: None,
        variant: notes.take("variant", edition, "registry EditionID", "registry has no EditionID"),
        build: notes.take("build", full_build, "registry CurrentBuild and UBR", "registry has no CurrentBuild or UBR"),
    }
}

/// uname -s names the BSD; uname -r is its release, so the name is "FreeBSD 14.2-RELEASE"
fn bsd_names(src: &dyn Source, notes: &mut Notes) -> Names {
    let system = command_text(src, "uname", &["-s"]);
    let release = command_text(src, "uname", &["-r"]);
    let pretty = match (&system, &release) {
        (Some(s), Some(r)) => Some(format!("{s} {r}")),
        _ => None,
    };
    not_here(notes, "codename", "the BSDs have no codename here");
    not_here(notes, "variant", "the BSDs have no edition id");
    not_here(notes, "build", "the BSDs have no build field here");
    Names {
        pretty: notes.take("pretty_name", pretty, "uname -s and uname -r", "uname -s or uname -r did not run"),
        id: notes.take("id", system.map(|s| s.to_lowercase()), "uname -s", "uname -s did not run"),
        like: Vec::new(),
        version: notes.take("version", release, "uname -r", "uname -r did not run"),
        codename: None,
        variant: None,
        build: None,
    }
}

/// the system kind by uname -s; with no uname, a release file says Linux. macOS, Windows and the BSDs follow (S103 part 2).
fn os_kind(src: &dyn Source) -> Os {
    match command_text(src, "uname", &["-s"]).as_deref() {
        Some("Linux") => Os::Linux,
        Some("Darwin") => Os::Macos,
        Some("FreeBSD" | "OpenBSD" | "NetBSD" | "DragonFly") => Os::Bsd,
        Some(_) => Os::Other,
        // no uname: sw_vers is macOS, the Windows process environment is Windows, a release file is Linux
        None if src.output("sw_vers", &[]).is_some() => Os::Macos,
        None if src.env("PROCESSOR_ARCHITECTURE").is_some() => Os::Windows,
        None if linux_release(src).is_some() => Os::Linux,
        None => Os::Other,
    }
}

/// the first word of the chain that names a family hi.ai knows (install.sh's table)
fn family_of(chain: &[String]) -> Option<Family> {
    chain.iter().find_map(|word| family_word(word))
}

fn family_word(word: &str) -> Option<Family> {
    Some(match word {
        "debian" | "ubuntu" | "kali" | "linuxmint" | "mint" | "pop" | "raspbian" | "parrot" | "mx" | "elementary" | "zorin" | "deepin" => Family::Debian,
        "fedora" | "rhel" | "centos" | "rocky" | "almalinux" | "ol" | "amzn" | "nobara" => Family::Rhel,
        "arch" | "manjaro" | "endeavouros" | "cachyos" | "garuda" => Family::Arch,
        "suse" | "sles" | "sled" => Family::Suse,
        w if w.starts_with("opensuse") => Family::Suse,
        "alpine" => Family::Alpine,
        "gentoo" => Family::Gentoo,
        "nixos" => Family::Nixos,
        "void" => Family::Void,
        "slackware" => Family::Slackware,
        "solus" => Family::Solus,
        _ => return None,
    })
}

/// the family's own command, when it is on the system (rhel: dnf, else yum)
fn family_command(family: Family, present: &[String]) -> &'static str {
    match family {
        Family::Debian => "apt-get",
        Family::Rhel if present.iter().any(|c| c == "dnf") => "dnf",
        Family::Rhel => "yum",
        Family::Arch => "pacman",
        Family::Suse => "zypper",
        Family::Alpine => "apk",
        Family::Gentoo => "emerge",
        Family::Nixos => "nix",
        Family::Void => "xbps-install",
        Family::Slackware => "slackpkg",
        Family::Solus => "eopkg",
    }
}

/// the package manager hi.ai uses: the family's command when it is present; none on an immutable system except nix
fn package_manager_of(os: Os, family: Option<Family>, immutable: bool, present: &[String]) -> Option<String> {
    let wanted = match (os, family) {
        (Os::Linux, Some(Family::Nixos)) => "nix",
        (Os::Linux, Some(family)) if !immutable => family_command(family, present),
        (Os::Linux, _) => return None,
        (Os::Macos, _) => "brew",
        (Os::Windows, _) => "winget",
        (Os::Bsd | Os::Other, _) => return None,
    };
    present.iter().any(|c| c == wanted).then(|| wanted.to_string())
}

/// install.sh's rule: a read-only base by name (ID or VARIANT_ID), SteamOS only on the arch chain, or ostree's marker
fn immutable_of(src: &dyn Source, id: &str, variant: &str, family: Option<Family>) -> bool {
    let tag = format!("{id} {variant}").to_lowercase();
    let by_name = ["nixos", "vanilla", "microos", "silverblue", "kinoite", "sericea", "onyx", "coreos"].iter().any(|w| tag.contains(*w));
    let steamos_on_arch = tag.contains("steamos") && family == Some(Family::Arch);
    by_name || steamos_on_arch || src.file("/run/ostree-booted").is_some()
}

const PACKAGE_MANAGERS: [&str; 14] = ["apt-get", "dnf", "yum", "pacman", "zypper", "apk", "emerge", "xbps-install", "nix", "eopkg", "slackpkg", "brew", "winget", "flatpak"];

fn package_managers_here(src: &dyn Source) -> Vec<String> {
    PACKAGE_MANAGERS.iter().filter(|c| src.has_command(c)).map(|c| c.to_string()).collect()
}

/// The container the markers name, its kind when a marker says it (the two file markers do not), and the marker that named it.
/// The order is the order of trust: the file markers, then the systemd and runtime markers, then systemd-detect-virt -c.
fn container_of(src: &dyn Source) -> Option<(Option<String>, &'static str)> {
    if src.file("/.dockerenv").is_some() || src.file("/run/.containerenv").is_some() {
        return Some((None, "/.dockerenv or /run/.containerenv"));
    }
    if let Some(kind) = systemd_container_file(src) {
        return Some((Some(kind), "/run/systemd/container"));
    }
    if let Some(kind) = pid1_container(src) {
        return Some((Some(kind), "container= in the environment of PID 1"));
    }
    if let Some(kind) = cgroup_container(src) {
        return Some((Some(kind), "/proc/1/cgroup"));
    }
    detect_virt_container(src).map(|kind| (Some(kind), "systemd-detect-virt -c"))
}

/// the kind that /run/systemd/container names: lxc, docker, podman, systemd-nspawn
fn systemd_container_file(src: &dyn Source) -> Option<String> {
    src.file("/run/systemd/container").map(|kind| kind.trim().to_string()).filter(|kind| !kind.is_empty())
}

/// the container= variable of PID 1; /proc/1/environ is NUL separated
fn pid1_container(src: &dyn Source) -> Option<String> {
    src.file("/proc/1/environ")?.split('\0').find_map(|var| var.strip_prefix("container=")).filter(|kind| !kind.is_empty()).map(str::to_string)
}

/// the runtimes that name themselves in PID 1's cgroup path (a cgroup v2 host shows none of them inside an LXC container)
fn cgroup_container(src: &dyn Source) -> Option<String> {
    const RUNTIMES: [(&str, &str); 5] = [("docker", "docker"), ("lxc", "lxc"), ("kubepods", "kubernetes"), ("containerd", "containerd"), ("libpod", "podman")];
    let cgroup = src.file("/proc/1/cgroup")?;
    RUNTIMES.iter().find(|(word, _)| cgroup.contains(word)).map(|(_, kind)| kind.to_string())
}

/// systemd-detect-virt -c, when it names a container
fn detect_virt_container(src: &dyn Source) -> Option<String> {
    command_text(src, "systemd-detect-virt", &["-c"]).filter(|kind| kind != "none")
}

/// install.sh's rule after the container markers: WSL (its kernel string), then a VM (the CPU flag, else the firmware names)
fn environment_of(src: &dyn Source) -> (Environment, &'static str) {
    if let Some(version) = src.file("/proc/version").map(|v| v.to_lowercase()).filter(|v| v.contains("microsoft")) {
        let wsl2 = version.contains("wsl2") || version.contains("microsoft-standard");
        return if wsl2 { (Environment::Wsl2, "/proc/version") } else { (Environment::Wsl1, "/proc/version") };
    }
    if src.file("/proc/cpuinfo").is_some_and(|cpu| cpu.split_whitespace().any(|w| w == "hypervisor")) {
        return (Environment::Vm, "/proc/cpuinfo hypervisor flag");
    }
    let firmware = format!("{}\n{}", src.file("/sys/class/dmi/id/sys_vendor").unwrap_or_default(), src.file("/sys/class/dmi/id/product_name").unwrap_or_default()).to_lowercase();
    const VM_NAMES: [&str; 13] = ["qemu", "kvm", "vmware", "virtualbox", "innotek", "xen", "bochs", "parallels", "hyper-v", "virtual machine", "amazon ec2", "google compute", "openstack"];
    if VM_NAMES.iter().any(|name| firmware.contains(name)) {
        return (Environment::Vm, "/sys/class/dmi/id vendor and product name");
    }
    (Environment::BareMetal, "no container, WSL or VM marker")
}

fn environment_detail(src: &dyn Source, os: Os, container_kind: Option<&str>, notes: &mut Notes) -> Option<String> {
    if os != Os::Linux {
        return None;
    }
    if let Some(kind) = container_kind {
        return Some(kind.to_string());
    }
    let detail = notes.take("environment_detail", command_text(src, "systemd-detect-virt", &[]), "systemd-detect-virt", "systemd-detect-virt did not run");
    detail.filter(|d| d != "none")
}

/// the value of a sysctl line: "hw.optional.arm64: 1" or "1"
fn sysctl_value(text: &str) -> &str {
    text.rsplit(':').next().unwrap_or_default().trim()
}

/// uname's name for a Windows architecture word
fn machine_name(word: &str) -> String {
    match word {
        "ARM64" => "aarch64".into(),
        "AMD64" => "x86_64".into(),
        other => other.to_lowercase(),
    }
}

fn uname_machine(src: &dyn Source, notes: &mut Notes) -> String {
    notes.take("arch", command_text(src, "uname", &["-m"]), "uname -m", "uname -m did not run").unwrap_or_default()
}

/// the hardware arch and whether this process runs translated. On Apple silicon sysctl says arm64 even for a terminal
/// under Rosetta (uname would say x86_64 there), and proc_translated is 1 under Rosetta.
fn arch_of(src: &dyn Source, os: Os, notes: &mut Notes) -> (String, bool) {
    match os {
        Os::Linux | Os::Bsd => {
            notes.from.insert("translated".into(), "no translation layer on this system".into());
            (uname_machine(src, notes), false)
        }
        Os::Macos => {
            let arm = command_text(src, "sysctl", &["hw.optional.arm64"]);
            let arch = match arm.as_deref().map(sysctl_value) {
                Some("1") => {
                    notes.from.insert("arch".into(), "sysctl hw.optional.arm64".into());
                    "arm64".to_string()
                }
                _ => uname_machine(src, notes),
            };
            let translated = command_text(src, "sysctl", &["sysctl.proc_translated"]).map(|t| sysctl_value(&t) == "1");
            (arch, notes.take("translated", translated, "sysctl sysctl.proc_translated", "sysctl sysctl.proc_translated did not run").unwrap_or_default())
        }
        Os::Windows => {
            // an x64 process on Arm Windows has PROCESSOR_ARCHITEW6432 set to the hardware, PROCESSOR_ARCHITECTURE to x64
            let emulated = src.env("PROCESSOR_ARCHITEW6432");
            let raw = emulated.clone().or_else(|| src.env("PROCESSOR_ARCHITECTURE"));
            let arch = notes.take("arch", raw.map(|r| machine_name(&r)), "PROCESSOR_ARCHITECTURE (PROCESSOR_ARCHITEW6432 when emulated)", "PROCESSOR_ARCHITECTURE is not set");
            (arch.unwrap_or_default(), emulated.is_some())
        }
        Os::Other => {
            not_here(notes, "arch", "this system is not one hi.ai detects yet");
            not_here(notes, "translated", "this system is not one hi.ai detects yet");
            (String::new(), false)
        }
    }
}

/// the desktop session from XDG_SESSION_TYPE, else WAYLAND_DISPLAY, else DISPLAY
fn session_of(src: &dyn Source, os: Os, notes: &mut Notes) -> Session {
    match os {
        Os::Macos | Os::Windows => {
            notes.from.insert("session".into(), "the desktop of this system".into());
            Session::Native
        }
        Os::Linux | Os::Bsd => linux_session(src, notes),
        Os::Other => {
            not_here(notes, "session", "this system is not one hi.ai detects yet");
            Session::None
        }
    }
}

/// the desktop session from XDG_SESSION_TYPE, else WAYLAND_DISPLAY, else DISPLAY
fn linux_session(src: &dyn Source, notes: &mut Notes) -> Session {
    let (kind, wayland, display) = (src.env("XDG_SESSION_TYPE"), src.env("WAYLAND_DISPLAY"), src.env("DISPLAY"));
    if kind.is_none() && wayland.is_none() && display.is_none() {
        notes.unread.insert("session".into(), "none of XDG_SESSION_TYPE, WAYLAND_DISPLAY or DISPLAY is set".into());
    } else {
        notes.from.insert("session".into(), "XDG_SESSION_TYPE, WAYLAND_DISPLAY, DISPLAY".into());
    }
    match kind.as_deref() {
        Some("wayland") => Session::Wayland,
        Some("x11") => Session::X11,
        _ if wayland.is_some() => Session::Wayland,
        _ if display.is_some() => Session::X11,
        _ => Session::None,
    }
}

fn line_of(pretty: &str, arch: &str, package_manager: Option<&str>, session: Session) -> String {
    let session = match session {
        Session::Wayland => Some("Wayland"),
        Session::X11 => Some("X11"),
        _ => None,
    };
    [Some(pretty), (!arch.is_empty()).then_some(arch), package_manager, session].into_iter().flatten().collect::<Vec<_>>().join(" · ")
}

/// The report for this system, read through `src`. Each field is read once; a field that cannot be read is named in `unread`.
pub fn detect(src: &dyn Source) -> Platform {
    let mut notes = Notes::default();
    let os = os_kind(src);
    let names = match os {
        Os::Linux => linux_names(src, &mut notes),
        Os::Macos => macos_names(src, &mut notes),
        Os::Windows => windows_names(src, &mut notes),
        Os::Bsd => bsd_names(src, &mut notes),
        Os::Other => unread_all(&mut notes, "this system is not one hi.ai detects yet"),
    };
    let id = names.id.clone().unwrap_or_default();
    let family_chain: Vec<String> = names.id.iter().chain(&names.like).cloned().collect();
    notes.take("family_chain", names.id.as_ref().map(|_| ()), "the system name (ID) and ID_LIKE", "no system name to start the chain");
    let family = if os == Os::Linux { family_of(&family_chain) } else { None };
    let (arch, translated) = arch_of(src, os, &mut notes);
    let kernel = notes.take("kernel", command_text(src, "uname", &["-r"]), "uname -r", "uname -r did not run");
    // only the Linux markers are checked: a VM on macOS or Windows reads bare-metal until those checks exist
    let container = container_of(src);
    let (environment, evidence) = match &container {
        Some((_, evidence)) => (Environment::Container, *evidence),
        None => environment_of(src),
    };
    notes.from.insert("environment".into(), evidence.into());
    let environment_detail = environment_detail(src, os, container.as_ref().and_then(|(kind, _)| kind.as_deref()), &mut notes);
    let package_managers = package_managers_here(src);
    notes.from.insert("package_managers".into(), "PATH".into());
    let immutable = match os {
        Os::Linux => {
            notes.from.insert("immutable".into(), "ID, VARIANT_ID and /run/ostree-booted".into());
            immutable_of(src, &id, names.variant.as_deref().unwrap_or_default(), family)
        }
        _ => {
            notes.from.insert("immutable".into(), "install.sh's read-only rule names Linux systems only".into());
            false
        }
    };
    let session = session_of(src, os, &mut notes);
    let package_manager = package_manager_of(os, family, immutable, &package_managers);
    let package = package(os, &arch, translated, session, &package_managers);
    let line = line_of(names.pretty.as_deref().unwrap_or("name not read"), &arch, package_manager.as_deref(), session);
    Platform {
        os,
        pretty_name: names.pretty.unwrap_or_default(),
        id,
        version: names.version,
        codename: names.codename,
        variant: names.variant,
        build: names.build,
        family_chain,
        family,
        arch,
        translated,
        kernel,
        environment,
        environment_detail,
        package_manager,
        package_managers,
        session,
        immutable,
        package,
        line,
        from: notes.from,
        unread: notes.unread,
    }
}

/// the report for this machine, read live (the reads block: call it through spawn_blocking)
pub fn answer() -> Platform {
    detect(&Live)
}

/// GET /platform.json: the same guard and blocking-read pattern as /hardware.json
pub async fn get() -> Response {
    match tokio::task::spawn_blocking(answer).await {
        Ok(p) => Json(p).into_response(),
        Err(_) => (StatusCode::INTERNAL_SERVER_ERROR, Json(serde_json::json!({"error": "The platform check stopped before it finished."}))).into_response(),
    }
}

/// this module's routes; main.rs merges them into the listener, behind its doors
pub(crate) fn routes() -> axum::Router<std::sync::Arc<crate::App>> {
    use axum::routing::get;
    axum::Router::new().route("/platform.json", get(self::get))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// the live answer has the same fields as the contract fixture, no more and no less
    #[test]
    fn the_live_answer_has_the_contract_fields() {
        let contract: serde_json::Value = crate::fixture::round_trip("contracts/platform.json");
        let live = serde_json::to_value(answer()).expect("the report is JSON");
        let keys = |v: &serde_json::Value| -> Vec<String> {
            let mut k: Vec<String> = v.as_object().expect("an object").keys().cloned().collect();
            k.sort();
            k
        };
        assert_eq!(keys(&live), keys(&contract));
    }

    #[test]
    fn the_fixture_fits_the_shape() {
        let p: Platform = crate::fixture::round_trip("contracts/platform.json");
        assert_eq!((p.family, p.environment, p.session), (Some(Family::Debian), Environment::Vm, Session::Wayland));
        assert_eq!(p.family_chain.first(), Some(&p.id), "the chain starts with the system's own id");
        assert_eq!(p.package, package(p.os, &p.arch, p.translated, p.session, &p.package_managers));
        assert!(p.package_manager.as_ref().is_none_or(|m| p.package_managers.contains(m)));
    }

    #[test]
    fn tokens_are_the_ones_the_os_fixtures_use() {
        let env: Vec<String> = [Environment::BareMetal, Environment::Vm, Environment::Container, Environment::Wsl1, Environment::Wsl2]
            .iter()
            .map(|e| serde_json::to_value(e).unwrap().as_str().unwrap().to_string())
            .collect();
        assert_eq!(env, ["bare-metal", "vm", "container", "wsl1", "wsl2"]);
        let fam =
            serde_json::to_value([Family::Debian, Family::Rhel, Family::Arch, Family::Suse, Family::Alpine, Family::Gentoo, Family::Nixos, Family::Void, Family::Slackware, Family::Solus]).unwrap();
        assert_eq!(fam, serde_json::json!(["debian", "rhel", "arch", "suse", "alpine", "gentoo", "nixos", "void", "slackware", "solus"]));
    }

    #[test]
    fn macos_names_come_from_apples_table() {
        let names = (macos_name("10.15.7"), macos_name("13.7.6"), macos_name("15.5"), macos_name("26.0"), macos_name("16.0"));
        assert_eq!(names, (Some("Catalina"), Some("Ventura"), Some("Sequoia"), Some("Tahoe"), None), "Apple's list has no macOS 16");
    }

    #[test]
    fn the_package_follows_install_sh() {
        let apt = ["apt-get".to_string(), "flatpak".into()];
        let none: [String; 0] = [];
        assert_eq!(package(Os::Linux, "x86_64", false, Session::Wayland, &apt), Some(Package::Deb));
        assert_eq!(package(Os::Linux, "x86_64", false, Session::X11, &["dnf".into()]), Some(Package::Appimage));
        assert_eq!(package(Os::Linux, "x86_64", false, Session::None, &apt), Some(Package::Server), "no desktop: the server alone, also with apt-get");
        assert_eq!(package(Os::Linux, "aarch64", false, Session::Wayland, &apt), None);
        assert_eq!(package(Os::Macos, "arm64", false, Session::Native, &none), Some(Package::Dmg));
        assert_eq!(package(Os::Macos, "x86_64", true, Session::Native, &none), Some(Package::Dmg), "a terminal under Rosetta");
        assert_eq!(package(Os::Macos, "x86_64", false, Session::Native, &none), None, "an Intel Mac");
        assert_eq!(package(Os::Windows, "x86_64", false, Session::Native, &["winget".into()]), Some(Package::SetupExe));
        assert_eq!(package(Os::Bsd, "x86_64", false, Session::X11, &none), None, "the BSDs have no package");
        let tokens: Vec<String> =
            [Package::Deb, Package::Appimage, Package::Server, Package::Dmg, Package::SetupExe].iter().map(|p| serde_json::to_value(p).unwrap().as_str().unwrap().to_string()).collect();
        assert_eq!(tokens, ["deb", "appimage", "server", "dmg", "setup_exe"]);
    }

    /// a system given as a few files, for the cases the fixture folders do not hold; it runs as Linux
    struct Given(Vec<(&'static str, &'static str)>);

    impl Source for Given {
        fn file(&self, path: &str) -> Option<String> {
            self.0.iter().find(|(p, _)| *p == path).map(|(_, text)| text.to_string())
        }
        fn output(&self, name: &str, args: &[&str]) -> Option<String> {
            (name == "uname" && args == ["-s"]).then(|| "Linux\n".to_string())
        }
        fn env(&self, _name: &str) -> Option<String> {
            None
        }
        fn has_command(&self, _name: &str) -> bool {
            false
        }
    }

    #[test]
    fn a_hypervisor_flag_alone_reads_as_a_vm() {
        let system = Given(vec![("/proc/cpuinfo", "flags : fpu vme hypervisor\n")]);
        let report = detect(&system);
        assert_eq!((report.environment, report.environment_detail), (Environment::Vm, None));
    }

    #[test]
    fn pid_one_container_lxc_wins_over_the_hypervisor_flag() {
        let system = Given(vec![("/proc/cpuinfo", "flags : fpu vme hypervisor\n"), ("/proc/1/environ", "PATH=/usr/bin\0container=lxc\0")]);
        let report = detect(&system);
        assert_eq!((report.environment, report.environment_detail.as_deref()), (Environment::Container, Some("lxc")));
    }
}

/// One case folder of tests/fixtures/os as a Source: files under root/, recorded outputs under commands/, and the
/// package managers as empty files under the bin folders below root/.
#[cfg(test)]
pub struct Case {
    pub dir: std::path::PathBuf,
}

#[cfg(test)]
impl Source for Case {
    fn file(&self, path: &str) -> Option<String> {
        std::fs::read_to_string(self.dir.join("root").join(path.trim_start_matches('/'))).ok()
    }

    fn output(&self, name: &str, args: &[&str]) -> Option<String> {
        // uname -s -> uname-s.txt; reg query HKLM\...\CurrentVersion -> reg-currentversion.txt
        if name == "reg" && args.last().is_some_and(|a| a.ends_with("CurrentVersion")) {
            return std::fs::read_to_string(self.dir.join("commands/reg-currentversion.txt")).ok();
        }
        let mut key = name.to_string();
        for arg in args {
            let last = arg.rsplit(['\\', '/']).next().unwrap_or_default();
            key.push('-');
            key.push_str(last.trim_start_matches('-'));
        }
        std::fs::read_to_string(self.dir.join("commands").join(format!("{key}.txt"))).ok()
    }

    fn env(&self, name: &str) -> Option<String> {
        // the fixtures record no environment variables; PROCESSOR_ARCHITECTURE is read from its own file
        self.output("processor-architecture", &[]).filter(|_| name == "PROCESSOR_ARCHITECTURE")
    }

    fn has_command(&self, name: &str) -> bool {
        ["/usr/local/sbin", "/usr/local/bin", "/usr/sbin", "/usr/bin", "/sbin", "/bin", "/opt/homebrew/bin", "/run/current-system/sw/bin"]
            .iter()
            .any(|dir| self.dir.join("root").join(dir.trim_start_matches('/')).join(name).is_file())
    }
}

/// the case folders under tests/fixtures/os, sorted by name
#[cfg(test)]
fn cases() -> Vec<std::path::PathBuf> {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/os");
    let mut dirs: Vec<_> = std::fs::read_dir(&root).expect("tests/fixtures/os").filter_map(|e| e.ok().map(|e| e.path())).filter(|p| p.is_dir()).collect();
    dirs.sort();
    dirs
}

/// the seven keys of expect.json that detect() must match, one case at a time
#[cfg(test)]
fn mismatches(dir: &std::path::Path) -> Vec<String> {
    let text = std::fs::read_to_string(dir.join("expect.json")).expect("expect.json");
    let expect: serde_json::Value = serde_json::from_str(&text).expect("expect.json is JSON");
    let got = serde_json::to_value(detect(&Case { dir: dir.to_path_buf() })).expect("the report is JSON");
    ["pretty_name", "family_chain", "family", "package_manager", "package_managers", "immutable", "environment"]
        .into_iter()
        .filter(|k| got[*k] != expect[*k])
        .map(|k| format!("{k}: expected {} got {}", expect[k], got[k]))
        .collect()
}

/// the Linux cases: uname -s says Linux, or the case has no uname record and a release file
#[cfg(test)]
fn is_linux_case(dir: &std::path::Path) -> bool {
    let uname = std::fs::read_to_string(dir.join("commands/uname-s.txt")).ok();
    match uname {
        Some(name) => name.trim() == "Linux",
        None => dir.join("root/etc/os-release").is_file(),
    }
}

#[cfg(test)]
mod fixture_walk {
    use super::*;

    #[test]
    fn every_linux_case_matches_its_expect_json() {
        let failed: Vec<String> = cases()
            .iter()
            .filter(|dir| is_linux_case(dir))
            .filter_map(|dir| {
                let name = dir.file_name().unwrap_or_default().to_string_lossy().into_owned();
                let bad = mismatches(dir);
                (!bad.is_empty()).then(|| format!("{name}: {}", bad.join("; ")))
            })
            .collect();
        assert!(failed.is_empty(), "{} case(s) differ:\n{}", failed.len(), failed.join("\n"));
    }

    /// macOS, Windows and the BSDs, through the same source
    #[test]
    fn every_other_case_matches_its_expect_json() {
        let failed: Vec<String> = cases()
            .iter()
            .filter(|dir| !is_linux_case(dir))
            .filter_map(|dir| {
                let name = dir.file_name().unwrap_or_default().to_string_lossy().into_owned();
                let bad = mismatches(dir);
                (!bad.is_empty()).then(|| format!("{name}: {}", bad.join("; ")))
            })
            .collect();
        assert!(failed.is_empty(), "{} case(s) differ:\n{}", failed.len(), failed.join("\n"));
    }
}
