#![cfg(unix)]
// Runs install.sh through its Apple silicon branch with fake uname, sysctl, curl, hdiutil and a ditto that fails.
// The failure must name the step and exit non-zero (the detach trap once swallowed the exit code), and keep the download.

use std::os::unix::fs::PermissionsExt;
use std::process::Command;

fn fake(dir: &std::path::Path, name: &str, body: &str) {
    let path = dir.join(name);
    std::fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
}

#[test]
fn a_failing_copy_on_a_mac_stops_with_the_step_and_a_non_zero_exit() {
    let root = std::env::temp_dir().join(format!("hiai-install-darwin-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let (bin, home) = (root.join("bin"), root.join("home"));
    std::fs::create_dir_all(&bin).unwrap();
    std::fs::create_dir_all(home.join("Applications")).unwrap();
    fake(&bin, "uname", r#"case "$1" in -s) echo Darwin ;; *) echo arm64 ;; esac"#);
    fake(&bin, "sysctl", "echo 1");
    fake(&bin, "hdiutil", "exit 0");
    fake(&bin, "ditto", "echo 'ditto: no space left' >&2; exit 1");
    // serves a dmg for the download and a refusal for SHA256SUMS (an old release: the script warns and goes on)
    fake(
        &bin,
        "curl",
        r#"case "$*" in *http_code*) printf 404; exit 0 ;; esac; out=; while [ $# -gt 0 ]; do case $1 in -o) out=$2; shift ;; esac; shift; done; case $out in *SHA256SUMS) exit 22 ;; esac; echo dmg > "$out""#,
    );
    let script = concat!(env!("CARGO_MANIFEST_DIR"), "/install.sh");
    let path = format!("{}:/usr/bin:/bin", bin.display());
    let out = Command::new("sh")
        .arg(script)
        .env_clear()
        .env("PATH", path)
        .env("HOME", &home)
        .env("TMPDIR", &root)
        .env("HIAI_FROM", "https://releases.invalid/hi-ai")
        .env("HIAI_VERSION", "v0.1.2")
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(1), "stderr:\n{stderr}");
    assert!(stderr.contains("stopped at the step: copying hi.ai.app"), "stderr:\n{stderr}");
    assert!(stderr.contains("The files it downloaded are kept in"), "stderr:\n{stderr}");
    let _ = std::fs::remove_dir_all(&root);
}
