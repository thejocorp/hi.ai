#![cfg(unix)]
// install.sh --detect must agree with the shared OS fixtures (tests/fixtures/os, see its README).
// Each case's files are the HIAI_ROOT, so the script reads the case's own os-release.
// With no fixtures folder (it is not on every branch yet) the test prints a note and checks zero cases.

use std::path::{Path, PathBuf};
use std::process::Command;

const LEGACY: [&str; 6] = ["lsb-release", "redhat-release", "debian_version", "alpine-release", "gentoo-release", "slackware-version"];

// Every value expect.json may hold. The script prints some of them; a key only expect.json has is skipped with a note.
const KEYS: [&str; 7] = ["pretty_name", "family_chain", "family", "package_manager", "immutable", "environment", "package_managers"];

fn fixtures_dir() -> PathBuf {
    match std::env::var("HIAI_OS_FIXTURES") {
        Ok(p) => PathBuf::from(p),
        Err(_) => Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/os"),
    }
}

fn install_script() -> PathBuf {
    match std::env::var("HIAI_INSTALL_SH") {
        Ok(p) => PathBuf::from(p),
        Err(_) => Path::new(env!("CARGO_MANIFEST_DIR")).join("install.sh"),
    }
}

// Has the case the files detection reads: etc/os-release, or one of the older release files.
fn has_os_files(root: &Path) -> bool {
    root.join("etc/os-release").is_file() || LEGACY.iter().any(|f| root.join("etc").join(f).is_file())
}

// expect.json value as the script prints it: null and empty are the same, arrays are space-joined.
fn as_text(v: &serde_json::Value) -> String {
    match v {
        serde_json::Value::Null => String::new(),
        serde_json::Value::String(s) => s.clone(),
        serde_json::Value::Array(a) => a.iter().map(as_text).collect::<Vec<_>>().join(" "),
        other => other.to_string(),
    }
}

// key=value lines the script printed, by key.
fn detected(stdout: &str) -> std::collections::HashMap<String, String> {
    stdout.lines().filter_map(|l| l.split_once('=')).map(|(k, v)| (k.to_string(), v.to_string())).collect()
}

#[test]
fn detect_agrees_with_the_os_fixtures() {
    let dir = fixtures_dir();
    let Ok(entries) = std::fs::read_dir(&dir) else {
        println!("note: no OS fixtures folder at {} (checked 0 cases)", dir.display());
        return;
    };
    let mut paths: Vec<PathBuf> = entries.filter_map(|e| e.ok().map(|e| e.path())).collect();
    paths.sort();

    let (mut checked, mut untestable) = (0, Vec::new());
    let mut differing: Vec<String> = Vec::new();

    for case in paths {
        let name = case.file_name().unwrap().to_string_lossy().to_string();
        let Ok(text) = std::fs::read_to_string(case.join("expect.json")) else { continue };
        let root = case.join("root");
        if !has_os_files(&root) {
            untestable.push(name);
            continue;
        }
        let json: serde_json::Value = serde_json::from_str(&text).expect("expect.json parses");

        let out =
            Command::new("sh").arg(install_script()).arg("--detect").env_clear().env("PATH", "/usr/bin:/bin").env("HOME", std::env::temp_dir()).env("HIAI_ROOT", &root).output().expect("sh runs");
        checked += 1;
        let got = detected(&String::from_utf8_lossy(&out.stdout));

        let mut diffs = Vec::new();
        for key in KEYS {
            let Some(want_v) = json.get(key) else { continue };
            let want = as_text(want_v);
            match got.get(key) {
                None => println!("  {name}: key {key} only in expect.json, skipped"),
                Some(g) if *g != want => diffs.push(format!("{key} expected {want:?} got {g:?}")),
                Some(_) => {}
            }
        }
        if !out.status.success() {
            diffs.push(format!("exit code {:?}", out.status.code()));
        }
        if diffs.is_empty() {
            println!("ok {name}");
        } else {
            println!("DIFF {name}: {}", diffs.join("; "));
            differing.push(name);
        }
    }

    println!("checked {checked} OS fixture case(s) in {}", dir.display());
    for name in &untestable {
        println!("not testable through install.sh: {name} (no etc/os-release or legacy file under root/)");
    }
    assert!(differing.is_empty(), "{} case(s) differ from expect.json: {}", differing.len(), differing.join(", "));
}
