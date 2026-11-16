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
