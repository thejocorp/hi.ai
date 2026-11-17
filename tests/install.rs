#![cfg(unix)]
// Runs install.sh through a shell with fake curl, sudo, apt-get, zypper and ldd on PATH (tests/install/bin) and a fake
// release (tests/install/release). No network. The system the script sees is the sandbox's HIAI_ROOT folder.
// HIAI_INSTALL_SH=<path> tests another install.sh than the repo's own.

use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

const VERSION: &str = "v0.1.3";
const VERIFIED: &str = "hi.ai v0.1.3 is installed and verified.";
const DEB: &str = "hi.ai-linux-amd64.deb";
const APPIMAGE: &str = "hi.ai-linux-x86_64.AppImage";
const SERVER: &str = "hi-ai-linux-x86_64";
const FAKE_HI_AI: &str = include_str!("install/bin/hi-ai");
const FAKES: [(&str, &str); 7] = [
    ("curl", include_str!("install/bin/curl")),
    ("sudo", include_str!("install/bin/sudo")),
    ("apt-get", include_str!("install/bin/apt-get")),
    ("zypper", include_str!("install/bin/zypper")),
    ("ldd", include_str!("install/bin/ldd")),
    ("hi-ai", FAKE_HI_AI),
    ("hi-ai-window", include_str!("install/bin/hi-ai-window")),
];
const DEBIAN: &str = "ID=debian\nVERSION_ID=\"13\"\nPRETTY_NAME=\"Debian GNU/Linux 13\"\n";
const OPENSUSE: &str = "ID=\"opensuse-tumbleweed\"\nID_LIKE=\"opensuse suse\"\nPRETTY_NAME=\"openSUSE Tumbleweed\"\n";
const FEDORA: &str = "ID=fedora\nVERSION_ID=42\nPRETTY_NAME=\"Fedora Linux 42\"\n";
const NIXOS: &str = "ID=nixos\nVERSION_ID=\"25.05\"\nPRETTY_NAME=\"NixOS 25.05\"\n";

fn program(path: &Path, body: &str) {
    std::fs::write(path, body).unwrap();
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
}

struct Sandbox {
    root: PathBuf,
    bin: PathBuf,
    home: PathBuf,
    release: PathBuf,
    system: PathBuf,
    log: PathBuf,
}

impl Sandbox {
    /// A Debian system with apt-get.
    fn new(name: &str) -> Sandbox {
        Sandbox::on(name, DEBIAN, "apt-get")
    }

    /// A system that names itself with `os_release` and has `manager` installed ("" for none).
    fn on(name: &str, os_release: &str, manager: &str) -> Sandbox {
        let root = std::env::temp_dir().join(format!("hiai-install-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let sandbox = Sandbox { bin: root.join("bin"), home: root.join("home"), release: root.join("release"), system: root.join("root"), log: root.join("log"), root };
        for dir in [&sandbox.bin, &sandbox.home, &sandbox.release, &sandbox.system.join("etc"), &sandbox.system.join("usr/bin")] {
            std::fs::create_dir_all(dir).unwrap();
        }
        for (name, body) in FAKES {
            program(&sandbox.bin.join(name), body);
        }
        std::fs::write(sandbox.release.join(DEB), b"not a real package\n").unwrap();
        program(&sandbox.release.join(APPIMAGE), include_str!("install/release/hi.ai-linux-x86_64.AppImage"));
        program(&sandbox.release.join(SERVER), FAKE_HI_AI);
        // the script reads the OS from HIAI_ROOT, whatever the host is
        std::fs::write(sandbox.system.join("etc/os-release"), os_release).unwrap();
        // a package manager counts only where its command file sits below HIAI_ROOT
        if !manager.is_empty() {
            program(&sandbox.system.join("usr/bin").join(manager), "");
        }
        sandbox.write_sums();
        sandbox
    }

    /// SHA256SUMS for the three release files, made with sha256sum as a real release is.
    fn write_sums(&self) {
        let out = Command::new("sha256sum").args([DEB, APPIMAGE, SERVER]).current_dir(&self.release).output().unwrap();
        assert!(out.status.success(), "sha256sum failed");
        std::fs::write(self.release.join("SHA256SUMS"), out.stdout).unwrap();
    }

    fn run_piped(&self, script: &[u8]) -> Output {
        self.run(&["sh"], script, &[])
    }

    fn run_piped_with(&self, script: &[u8], extra: &[(&str, &str)]) -> Output {
        self.run(&["sh"], script, extra)
    }

    // extra variables go last, so they replace the defaults; an empty value takes the variable away
    fn run(&self, shell: &[&str], script: &[u8], extra: &[(&str, &str)]) -> Output {
        // only the fakes and the system folders: a real hi-ai or ~/.local/bin must not be reachable
        let path = format!("{}:/usr/bin:/bin", self.bin.display());
        let mut command = Command::new(shell[0]);
        command
            .args(&shell[1..])
            .env_clear()
            .env("PATH", path)
            .env("HOME", &self.home)
            .env("TMPDIR", &self.root)
            .env("DISPLAY", ":0")
            .env("HIAI_TEST_LOG", &self.log)
            .env("HIAI_FAKE_RELEASE", &self.release)
            .env("HIAI_FROM", "https://releases.invalid/hi-ai")
            .env("HIAI_VERSION", VERSION)
            .env("HIAI_ROOT", &self.system)
            .env("HIAI_FAKE_VERSION", &VERSION[1..]);
        for (k, v) in extra {
            if v.is_empty() {
                command.env_remove(k);
            } else {
                command.env(k, v);
            }
        }
        let mut child = command.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
        // a shell that stops at a syntax error closes the pipe before it has read everything
        let _ = child.stdin.take().unwrap().write_all(script);
        child.wait_with_output().unwrap()
    }

    fn log(&self) -> String {
        std::fs::read_to_string(&self.log).unwrap_or_default()
    }

    fn home_is_empty(&self) -> bool {
        std::fs::read_dir(&self.home).unwrap().next().is_none()
    }
}

impl Drop for Sandbox {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn install_script() -> Vec<u8> {
    let path = std::env::var("HIAI_INSTALL_SH").unwrap_or_else(|_| concat!(env!("CARGO_MANIFEST_DIR"), "/install.sh").into());
    std::fs::read(&path).unwrap_or_else(|e| panic!("cannot read {path}: {e}"))
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

/// sh and every other shell a system may have behind that name, where this machine has it: dash, bash, busybox ash.
fn shells() -> Vec<Vec<&'static str>> {
    let mut found = vec![vec!["sh"]];
    for shell in [vec!["dash"], vec!["bash"], vec!["busybox", "sh"]] {
        if ["/usr/bin", "/bin"].iter().any(|dir| Path::new(dir).join(shell[0]).exists()) {
            found.push(shell);
        }
    }
    found
}

fn verified(out: &Output, sandbox: &Sandbox) -> String {
    let stdout = text(&out.stdout);
    assert!(out.status.success(), "exit {:?}\nstdout:\n{stdout}\nstderr:\n{}\nlog:\n{}", out.status.code(), text(&out.stderr), sandbox.log());
    assert_eq!(stdout.lines().last(), Some(VERIFIED), "stdout:\n{stdout}");
    stdout
}

/// A stop: a non-zero exit, the step named, and no verification line.
fn stops(out: &Output, sandbox: &Sandbox) -> String {
    let all = format!("{}{}", text(&out.stdout), text(&out.stderr));
    assert!(!out.status.success(), "the install did not stop (exit 0):\n{all}\nlog:\n{}", sandbox.log());
    assert!(text(&out.stderr).contains("install.sh stopped at the step: "), "the stop does not name its step:\n{all}");
    assert!(!all.contains("is installed and verified."), "a verification line after a stop:\n{all}");
    all
}

/// A stop before anything was installed, which the script says in these words.
fn stops_clean(out: &Output, sandbox: &Sandbox) -> String {
    let all = stops(out, sandbox);
    assert!(all.contains("Nothing was installed"), "no 'Nothing was installed' in the output:\n{all}");
    all
}

// ---- a piped script: nothing eats it, a cut one runs nothing ----

#[test]
fn piped_install_survives_a_greedy_package_manager() {
    for shell in shells() {
        let sandbox = Sandbox::new(&format!("piped-{}", shell[0]));
        let out = sandbox.run(&shell, &install_script(), &[]);
        let stdout = verified(&out, &sandbox);
        assert!(sandbox.log().contains("apt-get install"), "{shell:?}: the package manager never ran:\n{}", sandbox.log());
        // the mirror is named, in the words the lead chose
        assert!(stdout.lines().any(|l| l == "Installing from https://releases.invalid/hi-ai, not from the official releases."), "{shell:?}:\n{stdout}");
        // the fake hi-ai on PATH is not the package's: the script checked the packaged file and says which copy a typed hi-ai starts
        assert!(stdout.contains("comes first on your PATH"), "{shell:?}:\n{stdout}");
    }
}

#[test]
fn a_truncated_script_runs_nothing() {
    let script = install_script();
    for shell in shells() {
        // the script ends with a newline, so the byte before the end is still a whole script: the last real cut is one byte earlier
        let mut cuts: Vec<usize> = (0..script.len() - 1).step_by(97).collect();
        cuts.push(script.len() - 2);
        for cut in cuts {
            let sandbox = Sandbox::new(&format!("cut-{}-{cut}", shell[0]));
            let out = sandbox.run(&shell, &script[..cut], &[]);
            assert_eq!(sandbox.log(), "", "{shell:?}: cut at byte {cut} ran a command (exit {:?}):\n{}", out.status.code(), text(&out.stdout));
            assert!(sandbox.home_is_empty(), "{shell:?}: cut at byte {cut} wrote into HOME");
        }
    }
}

// A cut script never exits 0 and never ends without a word. The last byte is left out: without the final newline the script is still whole.
#[test]
fn every_cut_in_the_last_300_bytes_exits_non_zero() {
    let script = install_script();
    let start = script.len().saturating_sub(300);
    for shell in shells() {
        for cut in start..script.len() - 1 {
            let sandbox = Sandbox::new(&format!("tail-cut-{}-{cut}", shell[0]));
            let out = sandbox.run(&shell, &script[..cut], &[]);
            assert!(!out.status.success(), "{shell:?}: cut at byte {cut} of {} exited 0:\n{}", script.len(), text(&out.stdout));
            assert!(!out.stderr.is_empty(), "{shell:?}: cut at byte {cut} of {} ended without a word", script.len());
            assert_eq!(sandbox.log(), "", "{shell:?}: cut at byte {cut} ran a command");
        }
    }
}

// ---- integrity: SHA256SUMS decides, and only v0.1.0 to v0.1.2 install without it ----

#[test]
fn a_wrong_checksum_stops_the_install() {
    let sandbox = Sandbox::new("checksum");
    std::fs::write(sandbox.release.join("SHA256SUMS"), format!("{} {DEB}\n", "0".repeat(64))).unwrap();
    let out = sandbox.run_piped(&install_script());
    let all = stops_clean(&out, &sandbox);
    assert!(all.contains("checking hi.ai-linux-amd64.deb against SHA256SUMS"), "the failure does not name the step:\n{all}");
    assert!(!sandbox.log().contains("apt-get"), "the package manager ran anyway:\n{}", sandbox.log());
}

#[test]
fn sums_404_on_a_new_release_stops() {
    let sandbox = Sandbox::new("sums-404");
    std::fs::remove_file(sandbox.release.join("SHA256SUMS")).unwrap();
    let out = sandbox.run_piped(&install_script());
    stops_clean(&out, &sandbox);
    assert!(!sandbox.log().contains(DEB), "the package was downloaded without SHA256SUMS:\n{}", sandbox.log());
}

#[test]
fn sums_500_stops() {
    for (version, answers) in [(VERSION, "0.1.3"), ("v0.1.2", "0.1.2")] {
        let sandbox = Sandbox::new(&format!("sums-500-{answers}"));
        std::fs::remove_file(sandbox.release.join("SHA256SUMS")).unwrap();
        let out = sandbox.run_piped_with(&install_script(), &[("HIAI_FAKE_MISSING_CODE", "500"), ("HIAI_VERSION", version), ("HIAI_FAKE_VERSION", answers)]);
        stops_clean(&out, &sandbox);
        assert!(!sandbox.log().contains(DEB), "{version}: the package was downloaded without SHA256SUMS:\n{}", sandbox.log());
    }
}

#[test]
fn sums_empty_stops() {
    for (version, answers) in [(VERSION, "0.1.3"), ("v0.1.2", "0.1.2")] {
        let sandbox = Sandbox::new(&format!("sums-empty-{answers}"));
        std::fs::write(sandbox.release.join("SHA256SUMS"), b"").unwrap();
        let out = sandbox.run_piped_with(&install_script(), &[("HIAI_VERSION", version), ("HIAI_FAKE_VERSION", answers)]);
        stops_clean(&out, &sandbox);
    }
}

#[test]
fn sums_without_the_file_stops() {
    let sandbox = Sandbox::new("sums-unlisted");
    std::fs::write(sandbox.release.join("SHA256SUMS"), format!("{} other.deb\n", "0".repeat(64))).unwrap();
    let out = sandbox.run_piped(&install_script());
    stops_clean(&out, &sandbox);
    assert!(!sandbox.log().contains("apt-get"), "the package manager ran anyway:\n{}", sandbox.log());
}

// the three releases made before SHA256SUMS existed, and no other, install without it, with a warning
#[test]
fn sums_404_on_an_old_release_goes_on() {
    for (version, answers) in [("v0.1.0", "0.1.0"), ("v0.1.1", "0.1.1"), ("v0.1.2", "0.1.2")] {
        let sandbox = Sandbox::new(&format!("sums-404-old-{answers}"));
        std::fs::remove_file(sandbox.release.join("SHA256SUMS")).unwrap();
        let out = sandbox.run_piped_with(&install_script(), &[("HIAI_VERSION", version), ("HIAI_FAKE_VERSION", answers)]);
        let stdout = text(&out.stdout);
        assert!(out.status.success(), "exit {:?}:\n{stdout}\n{}", out.status.code(), text(&out.stderr));
        assert_eq!(stdout.lines().last(), Some(format!("hi.ai {version} is installed and verified.").as_str()), "stdout:\n{stdout}");
        assert!(stdout.contains(&format!("warning: {version} has no SHA256SUMS")), "no warning about the unchecked files:\n{stdout}");
    }
}

// ---- the verification line comes only after a real check of what was installed ----

// a package manager that exits 0 and installs nothing must not pass on the hi-ai PATH finds
#[test]
fn deb_that_installs_nothing_fails_even_with_a_hi_ai_on_path() {
    let sandbox = Sandbox::new("deb-nothing");
    let out = sandbox.run_piped_with(&install_script(), &[("HIAI_FAKE_APT", "nothing")]);
    let all = stops(&out, &sandbox);
    assert!(sandbox.log().contains("apt-get install"), "the package manager never ran:\n{}", sandbox.log());
    assert!(all.contains("/usr/bin/hi-ai is not there"), "the stop does not say what is missing:\n{all}");
    assert!(all.contains("To finish by hand, run:") && all.contains("apt-get install -y --reinstall"), "the stop does not give the command to run:\n{all}");
}

#[test]
fn a_package_that_answers_another_version_fails() {
    let sandbox = Sandbox::new("deb-other-version");
    let out = sandbox.run_piped_with(&install_script(), &[("HIAI_FAKE_VERSION", "0.1.2")]);
    let all = stops(&out, &sandbox);
    assert!(all.contains("says 'hi.ai 0.1.2', expected 'hi.ai 0.1.3'"), "the stop does not show both versions:\n{all}");
}

// ---- stops before any download ----

#[test]
fn bad_versions_are_refused_before_any_download() {
    for (case, bad) in ["v1/../../x", "v1", "0.1.3", "v0.1.3/../v0.1.2", "v0.1.3 x", "v0.1.*"].iter().enumerate() {
        let sandbox = Sandbox::new(&format!("version-{case}"));
        let out = sandbox.run_piped_with(&install_script(), &[("HIAI_VERSION", bad)]);
        stops(&out, &sandbox);
        assert_eq!(sandbox.log(), "", "HIAI_VERSION {bad:?} downloaded before refusing");
    }
}

#[test]
fn a_mirror_without_a_version_is_refused_before_any_download() {
    let sandbox = Sandbox::new("mirror-no-version");
    let out = sandbox.run_piped_with(&install_script(), &[("HIAI_VERSION", "")]);
    let all = stops(&out, &sandbox);
    assert!(all.contains("HIAI_FROM needs HIAI_VERSION too"), "{all}");
    assert_eq!(sandbox.log(), "", "it downloaded before refusing");
}

#[test]
fn without_home_it_says_so_before_any_download() {
    let sandbox = Sandbox::new("no-home");
    let out = sandbox.run_piped_with(&install_script(), &[("HOME", "")]);
    let all = stops(&out, &sandbox);
    assert!(all.contains("install.sh: HOME is not set"), "{all}");
    assert_eq!(sandbox.log(), "", "it downloaded before refusing");
}

#[test]
fn a_machine_without_a_package_gets_a_plain_message_before_any_download() {
    let sandbox = Sandbox::new("no-package");
    program(&sandbox.bin.join("uname"), "#!/bin/sh\ncase \"$1\" in -s) echo Linux ;; *) echo riscv64 ;; esac\n");
    let out = sandbox.run_piped(&install_script());
    let all = stops(&out, &sandbox);
    assert_eq!(out.status.code(), Some(1), "{all}");
    assert!(all.contains("install.sh: there is no hi.ai package for Linux on riscv64 yet."), "{all}");
    assert_eq!(sandbox.log(), "", "it downloaded before refusing");
}

// ---- NixOS: the server alone, and never a verification line for something that did not run ----

#[test]
fn nixos_gets_the_server_alone() {
    let sandbox = Sandbox::on("nixos", NIXOS, "nix");
    let out = sandbox.run_piped(&install_script());
    let stdout = verified(&out, &sandbox);
    assert!(sandbox.log().contains(SERVER), "the server was not downloaded:\n{}", sandbox.log());
    assert!(!sandbox.log().contains("AppImage") && !sandbox.log().contains(DEB), "NixOS was given a package that cannot run there:\n{}", sandbox.log());
    assert!(stdout.contains("This is NixOS"), "the reason for the server alone is not said:\n{stdout}");
    assert!(sandbox.home.join(".local/bin/hi-ai").is_file(), "no hi-ai in ~/.local/bin");
}

#[test]
fn a_server_that_does_not_run_on_nixos_is_never_called_verified() {
    let sandbox = Sandbox::on("nixos-broken", NIXOS, "nix");
    program(&sandbox.release.join(SERVER), "#!/bin/sh\necho 'cannot execute: required file not found' >&2\nexit 127\n");
    sandbox.write_sums();
    let out = sandbox.run_piped(&install_script());
    let all = stops(&out, &sandbox);
    assert!(all.contains("nothing was verified"), "{all}");
}

// ---- the AppImage path: libraries, zypper's keys, ldconfig, odd folder names ----

fn exec_line(home: &Path) -> String {
    let entry = std::fs::read_to_string(home.join(".local/share/applications/hi.ai.desktop")).unwrap();
    entry.lines().find(|l| l.starts_with("Exec=")).unwrap().to_string()
}

// zypper is asked without a prompt and without a key import, whatever it answers; its input is empty, so it cannot eat the script
#[test]
fn zypper_installs_the_missing_library_and_is_never_told_to_import_keys() {
    // 106: installed, a repository was skipped. 4: it failed, and fails again without a refresh.
    for (exit, ends_verified, calls) in [("0", true, 1), ("106", true, 1), ("4", false, 2)] {
        let sandbox = Sandbox::on(&format!("zypper-{exit}"), OPENSUSE, "zypper");
        let out = sandbox.run_piped_with(&install_script(), &[("HIAI_FAKE_MISSING_LIBRARY", "libX11.so.6"), ("HIAI_FAKE_ZYPPER_EXIT", exit)]);
        if ends_verified {
            verified(&out, &sandbox);
        } else {
            let all = stops(&out, &sandbox);
            assert!(all.contains("sudo zypper refresh"), "zypper exit {exit}: the stop does not say how to answer a key question:\n{all}");
        }
        let log = sandbox.log();
        let zypper: Vec<&str> = log.lines().filter(|l| l.starts_with("zypper ")).collect();
        assert_eq!(zypper.len(), calls, "zypper exit {exit}:\n{log}");
        for call in zypper {
            assert!(call.starts_with("zypper --non-interactive ") && call.contains(" install ") && call.contains("libX11.so.6()(64bit)"), "{call}");
            assert!(!call.contains("gpg") && !call.contains("import"), "zypper was told about keys: {call}");
        }
    }
}

// a user whose PATH has no /sbin (openSUSE) still has the system's ldconfig asked about FUSE
#[test]
fn ldconfig_off_the_path_is_still_asked() {
    for has_fuse in [true, false] {
        let sandbox = Sandbox::on(&format!("ldconfig-{has_fuse}"), FEDORA, "");
        program(&sandbox.bin.join("ldconfig"), "#!/bin/sh\nexit 127\n");
        if has_fuse {
            std::fs::create_dir_all(sandbox.system.join("sbin")).unwrap();
            program(&sandbox.system.join("sbin/ldconfig"), "#!/bin/sh\necho '\tlibfuse.so.2 (libc6,x86-64) => /lib64/libfuse.so.2'\n");
        }
        let out = sandbox.run_piped(&install_script());
        verified(&out, &sandbox);
        let appimage = sandbox.home.join(".local/bin/hi.ai.AppImage");
        let direct = format!("Exec=\"{}\"", appimage.display());
        let unpacking = format!("Exec=env APPIMAGE_EXTRACT_AND_RUN=1 \"{}\"", appimage.display());
        assert_eq!(exec_line(&sandbox.home), if has_fuse { direct } else { unpacking });
    }
}

// a home and a temporary folder with a space and a star in their names: every path stays one word and nothing is globbed
#[test]
fn folders_with_a_space_and_a_star_install() {
    let sandbox = Sandbox::on("odd-names", FEDORA, "");
    let (home, temporary) = (sandbox.root.join("my home *"), sandbox.root.join("my tmp *"));
    std::fs::create_dir_all(&home).unwrap();
    std::fs::create_dir_all(&temporary).unwrap();
    // the build computer's own ldconfig must not decide the Exec line: this sandbox has no FUSE 2
    program(&sandbox.bin.join("ldconfig"), "#!/bin/sh\nexit 127\n");
    let out = sandbox.run_piped_with(&install_script(), &[("HOME", home.to_str().unwrap()), ("TMPDIR", temporary.to_str().unwrap())]);
    verified(&out, &sandbox);
    let appimage = home.join(".local/bin/hi.ai.AppImage");
    assert!(appimage.is_file(), "no AppImage in the home with the odd name");
    assert_eq!(exec_line(&home), format!("Exec=env APPIMAGE_EXTRACT_AND_RUN=1 \"{}\"", appimage.display()));
    assert!(sandbox.home_is_empty(), "something was written into another folder than HOME");
    assert!(std::fs::read_dir(&temporary).unwrap().next().is_none(), "the download folder was left behind after a good install");
}

// the icon is a download like any other: it is installed only when SHA256SUMS confirms it
#[test]
fn an_icon_the_checksums_do_not_confirm_is_left_out() {
    for listed in [true, false] {
        let sandbox = Sandbox::on(&format!("icon-{listed}"), FEDORA, "");
        std::fs::write(sandbox.release.join("hi.ai.png"), b"not a real picture\n").unwrap();
        if listed {
            let out = Command::new("sha256sum").args([APPIMAGE, "hi.ai.png"]).current_dir(&sandbox.release).output().unwrap();
            std::fs::write(sandbox.release.join("SHA256SUMS"), out.stdout).unwrap();
        }
        let out = sandbox.run_piped(&install_script());
        verified(&out, &sandbox);
        assert_eq!(sandbox.home.join(".local/share/icons/hicolor/128x128/apps/hi.ai.png").is_file(), listed, "listed in SHA256SUMS: {listed}");
    }
}

// a star in the system's own files stays a star: no word the script reads is matched against file names
#[test]
fn a_star_in_os_release_is_never_matched_against_file_names() {
    let sandbox = Sandbox::on("star", "ID=debian\nID_LIKE=\"* ubuntu\"\n", "apt-get");
    // the test runs in the repo folder, where a star would match many files
    let out = sandbox.run(&["sh", "-s", "--", "--detect"], &install_script(), &[]);
    let stdout = text(&out.stdout);
    assert!(out.status.success(), "exit {:?}:\n{stdout}\n{}", out.status.code(), text(&out.stderr));
    assert!(stdout.lines().any(|l| l == "family_chain=debian * ubuntu"), "{stdout}");
    assert!(stdout.lines().any(|l| l == "family=debian"), "{stdout}");
}

// a connection that goes quiet must end in a stop with a message, never in a wait without end
#[test]
fn every_download_gives_up_on_a_connection_that_goes_quiet() {
    for (name, os_release, manager) in [("deb", DEBIAN, "apt-get"), ("appimage", FEDORA, ""), ("server", NIXOS, "nix")] {
        let sandbox = Sandbox::on(&format!("stall-{name}"), os_release, manager);
        std::fs::write(sandbox.release.join("hi.ai.png"), b"not a real picture\n").unwrap();
        let out = sandbox.run_piped(&install_script());
        verified(&out, &sandbox);
        let log = sandbox.log();
        let downloads: Vec<&str> = log.lines().filter(|l| l.starts_with("curl ")).collect();
        assert!(downloads.len() >= 2, "{name}:\n{log}");
        for call in downloads {
            assert!(call.contains(" --connect-timeout 30 --speed-limit 1 --speed-time 60 "), "{name}: a download that can wait for ever: {call}");
        }
    }
}
