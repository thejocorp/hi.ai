#![cfg(unix)]
// Runs tools/install.sh, the script inside the downloaded folder, with a fake hi-ai next to it. No network.
// It keeps the install line's contract: the verification line last, a stop that names its step, a cut file that runs nothing.

use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

const SCRIPT: &str = include_str!("../tools/install.sh");
// answers --version, and writes a marker file for `desktop install`
const FAKE_HI_AI: &str = "#!/bin/sh\ncase \"$1\" in --version) echo \"hi.ai ${HIAI_FAKE_VERSION:-0.1.3}\" ;; desktop) : > \"$HOME/menu-entry-added\" ;; esac\n";

struct Folder {
    root: PathBuf,
    unpacked: PathBuf,
    home: PathBuf,
}

impl Folder {
    /// An unpacked download whose folder name has a space and a star, with `script` as its install.sh.
    fn new(name: &str, script: &str) -> Folder {
        let root = std::env::temp_dir().join(format!("hiai-install-folder-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let folder = Folder { unpacked: root.join("hi-ai * unpacked"), home: root.join("my home *"), root };
        std::fs::create_dir_all(&folder.unpacked).unwrap();
        std::fs::create_dir_all(&folder.home).unwrap();
        program(&folder.unpacked.join("install.sh"), script);
        program(&folder.unpacked.join("hi-ai"), FAKE_HI_AI);
        folder
    }

    // `home` "" runs without HOME; `answer` is what the person types at the question
    fn run(&self, home: &str, answer: &str) -> Output {
        let mut command = Command::new("sh");
        command.arg(self.unpacked.join("install.sh")).env_clear().env("PATH", "/usr/bin:/bin").current_dir(&self.root);
        if !home.is_empty() {
            command.env("HOME", home);
        }
        let mut child = command.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
        let _ = child.stdin.take().unwrap().write_all(answer.as_bytes());
        child.wait_with_output().unwrap()
    }

    fn installed(&self) -> PathBuf {
        self.home.join(".local/bin/hi-ai")
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn program(path: &Path, body: &str) {
    std::fs::write(path, body).unwrap();
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

#[test]
fn the_folder_script_installs_and_verifies() {
    // no answer at all (no terminal), a no, and a yes
    for (case, answer, adds_menu_entry) in [("none", "", false), ("no", "n\n", false), ("yes", "y\n", true)] {
        let folder = Folder::new(case, SCRIPT);
        let out = folder.run(folder.home.to_str().unwrap(), answer);
        let stdout = text(&out.stdout);
        assert!(out.status.success(), "answer {answer:?}: exit {:?}\n{stdout}\n{}", out.status.code(), text(&out.stderr));
        assert_eq!(stdout.lines().last(), Some("hi.ai v0.1.3 is installed and verified."), "answer {answer:?}:\n{stdout}");
        assert!(folder.installed().is_file(), "answer {answer:?}: no hi-ai in ~/.local/bin");
        assert_eq!(folder.home.join("menu-entry-added").exists(), adds_menu_entry, "answer {answer:?}");
    }
}

#[test]
fn an_installed_copy_that_answers_another_version_is_not_called_verified() {
    let folder = Folder::new("other-version", SCRIPT);
    // install is replaced by one that copies a hi-ai with another answer
    let bin = folder.root.join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    program(&bin.join("install"), "#!/bin/sh\nfor last; do :; done\nprintf '#!/bin/sh\\necho hi.ai 0.1.2\\n' > \"$last\"\nchmod 755 \"$last\"\n");
    let out =
        Command::new("sh").arg(folder.unpacked.join("install.sh")).env_clear().env("PATH", format!("{}:/usr/bin:/bin", bin.display())).env("HOME", &folder.home).stdin(Stdio::null()).output().unwrap();
    let all = format!("{}{}", text(&out.stdout), text(&out.stderr));
    assert_eq!(out.status.code(), Some(1), "{all}");
    assert!(all.contains("install.sh stopped at the step: verifying the installed hi-ai"), "{all}");
    assert!(all.contains("the installed hi-ai says 'hi.ai 0.1.2', this folder's says 'hi.ai 0.1.3'"), "{all}");
    assert!(!all.contains("is installed and verified."), "{all}");
}

#[test]
fn without_home_the_folder_script_says_so_and_copies_nothing() {
    let folder = Folder::new("no-home", SCRIPT);
    let out = folder.run("", "");
    let all = format!("{}{}", text(&out.stdout), text(&out.stderr));
    assert_eq!(out.status.code(), Some(1), "{all}");
    assert!(all.contains("install.sh: HOME is not set"), "{all}");
    assert!(!all.contains("is installed and verified."), "{all}");
    assert!(!folder.root.join(".local").exists() && !Path::new("/.local/bin/hi-ai").exists(), "it copied hi-ai without a home");
}

// a file cut anywhere (a download that stopped, a full disk) runs nothing, exits non-zero and says why
#[test]
fn a_cut_folder_script_runs_nothing() {
    // the script ends with a newline, so the byte before the end is still a whole script: the last real cut is one byte earlier
    let mut cuts: Vec<usize> = (0..SCRIPT.len() - 1).step_by(53).collect();
    cuts.extend(SCRIPT.len().saturating_sub(120)..SCRIPT.len() - 1);
    let folder = Folder::new("cut", SCRIPT);
    for cut in cuts {
        if !SCRIPT.is_char_boundary(cut) {
            continue;
        }
        program(&folder.unpacked.join("install.sh"), &SCRIPT[..cut]);
        let out = folder.run(folder.home.to_str().unwrap(), "y\n");
        assert!(!folder.installed().exists(), "cut at byte {cut} installed hi-ai");
        assert!(!text(&out.stdout).contains("is installed and verified."), "cut at byte {cut} printed the verification line");
        // a cut inside the comment lines at the top leaves an empty script, which has nothing to say
        if SCRIPT[..cut].lines().any(|l| !l.starts_with('#')) {
            assert!(!out.status.success(), "cut at byte {cut} of {} exited 0", SCRIPT.len());
            assert!(!out.stderr.is_empty(), "cut at byte {cut} of {} ended without a word", SCRIPT.len());
        }
    }
}
