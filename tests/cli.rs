use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

fn run(args: &[&str]) -> Option<std::process::Output> {
    let home = std::env::temp_dir().join(format!("hiai-cli-{}", std::process::id()));
    let mut c =
        Command::new(env!("CARGO_BIN_EXE_hi-ai")).args(args).env("HOME", &home).env("HI_AI_ADDR", "127.0.0.1:0").stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
    let end = Instant::now() + Duration::from_secs(20);
    while Instant::now() < end {
        if c.try_wait().unwrap().is_some() {
            return Some(c.wait_with_output().unwrap());
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    c.kill().unwrap();
    c.wait().unwrap();
    None
}

#[test]
fn an_unknown_option_never_starts_the_app() {
    for args in [&["--bogus"][..], &["serve", "-x"], &["--dry", "--bogus"]] {
        let o = run(args).expect("the app started instead of refusing the option");
        let err = String::from_utf8_lossy(&o.stderr);
        assert_eq!(o.status.code(), Some(2), "{args:?}");
        assert!(err.contains("unknown option") && err.contains("usage:"), "{err}");
    }
}

#[test]
fn version_prints_and_exits() {
    for flag in ["--version", "-V"] {
        let o = run(&[flag]).expect("--version did not exit");
        assert!(o.status.success());
        assert_eq!(String::from_utf8_lossy(&o.stdout), format!("hi.ai {}\n", env!("CARGO_PKG_VERSION")));
    }
}

#[test]
fn research_add_from_the_command_line_waits_for_a_yes_in_a_fresh_home() {
    let home = std::env::temp_dir().join(format!("hiai-cli-research-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&home);
    std::fs::create_dir_all(&home).unwrap();
    let file = home.join("pumps.md");
    std::fs::write(&file, "# Heat pumps\n\nThey win. Really.\n").unwrap();
    let go = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_hi-ai"))
            .args(args)
            .env("HOME", &home)
            .env_remove("XDG_DATA_HOME")
            .env_remove("XDG_STATE_HOME")
            .env_remove("HI_AI_VAULT")
            .env_remove("HI_AI_VIKING")
            .output()
            .unwrap()
    };
    let o = go(&["research", "add", file.to_str().unwrap(), "--project", "nowhere"]);
    assert!(!o.status.success() && String::from_utf8_lossy(&o.stderr).contains("No project called"), "{o:?}");
    let o = go(&["research", "add", file.to_str().unwrap(), "--project", "all", "--source", "Perplexity", "--date", "2026-11-10"]);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let said = String::from_utf8_lossy(&o.stdout).to_string();
    assert!(said.contains("waits for a yes on the brain page") && said.contains("research/all/2026-11-10-heat-pumps.md"), "{said}");
    // from the command line it is a proposal: nothing is in the vault or the list before the person's yes
    assert!(!home.join(".local/share/hi.ai/vault/research/all/2026-11-10-heat-pumps.md").exists());
    let out = String::from_utf8_lossy(&go(&["research", "list"]).stdout).to_string();
    assert!(out.contains("No research yet"), "{out}");
    let waiting = std::fs::read_dir(home.join(".local/state/hi.ai/proposals")).unwrap().filter_map(Result::ok).filter(|e| e.path().extension().is_some_and(|x| x == "json")).count();
    assert_eq!(waiting, 1, "one proposal waits");
    let _ = std::fs::remove_dir_all(&home);
}
