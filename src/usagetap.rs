//! `hi-ai usage-tap` (S93): Claude Code runs it as its status line. It saves the rate limit fields of the status line
//! data (percent used and reset time of each window, nothing else) to a file in hi.ai's state folder, hands the same
//! data to the person's own status line command if there is one and prints that command's output unchanged, or prints
//! one plain short line if not. It never breaks the status line: whatever goes wrong, the old command still gets the
//! data and its output is printed; the exit code is always 0.
//!
//! The data and the settings key are from https://code.claude.com/docs/en/statusline (read 15 Nov 2026): JSON on stdin
//! with `rate_limits.five_hour|seven_day|spend_limit.{used_percentage, resets_at}`, `workspace.current_dir` and `cwd`;
//! the setting is `statusLine: {"type": "command", "command": "...", "padding": N}`.

use serde_json::{json, Value};
use std::{
    io::{Read, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::mpsc,
    time::{Duration, Instant},
};

/// the person's own status line command gets this long, then it is killed
const OLD_LIMIT: Duration = Duration::from_secs(5);
/// of the status line data and of the old command's output nothing past this is read
const MAX_IO: u64 = 1 << 20;

/// the rate limit fields as the usage file holds them: saved_at, and per window used_percentage and resets_at
pub fn limits(data: &Value, now: u64) -> Option<Value> {
    let mut out = json!({"saved_at": now});
    let mut any = false;
    for key in ["five_hour", "seven_day", "spend_limit"] {
        let w = &data["rate_limits"][key];
        if let Some(p) = w["used_percentage"].as_f64().filter(|p| p.is_finite()) {
            out[key] = json!({"used_percentage": p, "resets_at": w["resets_at"].as_u64()});
            any = true;
        }
    }
    any.then_some(out)
}

fn save(file: &Path, v: &Value) -> std::io::Result<()> {
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir)?;
    }
    // one temp file per process: several sessions may tap at once
    let tmp = file.with_extension(format!("{}.tmp", std::process::id()));
    std::fs::write(&tmp, v.to_string())?;
    std::fs::rename(&tmp, file).inspect_err(|_| {
        let _ = std::fs::remove_file(&tmp);
    })
}

/// the command line the tap is set as; the tap never runs itself again
pub fn is_tap(command: &str) -> bool {
    command.trim_end().ends_with(" usage-tap")
}

fn status_command(v: &Value) -> Option<String> {
    let l = &v["statusLine"];
    let c = l["command"].as_str()?;
    (l["type"] == "command" && !c.trim().is_empty() && !is_tap(c)).then(|| c.to_string())
}

fn read_json(p: &Path) -> Option<Value> {
    serde_json::from_str(&std::fs::read_to_string(p).ok()?).ok()
}

/// The status line command the person had before the tap, in the order Claude Code would have used it: the copy hi.ai
/// keeps of the project's local settings from before its first rule, the project's shared settings, the person's own.
pub fn previous(folder: Option<&Path>, home: &Path) -> Option<String> {
    let mut files: Vec<PathBuf> = vec![];
    if let Some(f) = folder {
        files.push(f.join(".claude").join("settings.local.json.hi-ai.bak"));
        files.push(f.join(".claude").join("settings.json"));
    }
    files.push(home.join(".claude").join("settings.json"));
    files.iter().find_map(|p| read_json(p).and_then(|v| status_command(&v)))
}

/// Runs the old command with the data on its stdin; its stdout, unchanged, is the result. A command that outlives
/// `limit` is killed and reaped. shortcut: only the shell is killed, not a process group; a grandchild that keeps the
/// pipe open is left behind after 1 s, move to a process group when a person's script needs it.
fn run_old(cmd: &str, input: &[u8], limit: Duration) -> Vec<u8> {
    let (sh, flag) = if cfg!(windows) { ("cmd", "/C") } else { ("sh", "-c") };
    let Ok(mut c) = Command::new(sh).args([flag, cmd]).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn() else { return vec![] };
    let (Some(mut stdin), Some(mut out)) = (c.stdin.take(), c.stdout.take()) else { return vec![] };
    let data = input.to_vec();
    std::thread::spawn(move || {
        let _ = stdin.write_all(&data);
    });
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let mut b = Vec::new();
        let _ = (&mut out).take(MAX_IO).read_to_end(&mut b);
        let _ = tx.send(b);
    });
    let t0 = Instant::now();
    let mut over = false;
    loop {
        match c.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if t0.elapsed() < limit => std::thread::sleep(Duration::from_millis(10)),
            _ => {
                over = true;
                let _ = c.kill();
                let _ = c.wait();
                break;
            }
        }
    }
    rx.recv_timeout(if over { Duration::from_millis(200) } else { Duration::from_secs(1) }).unwrap_or_default()
}

/// a short line when the person has no status line of their own
fn plain_line(lim: Option<&Value>) -> String {
    let parts: Vec<String> =
        [("five_hour", "5 hours"), ("seven_day", "week")].iter().filter_map(|(k, name)| Some(format!("{name} {}%", lim?[*k]["used_percentage"].as_f64()?.round() as i64))).collect();
    if parts.is_empty() {
        "usage not shown yet\n".into()
    } else {
        format!("usage {}\n", parts.join(", "))
    }
}

/// what the tap prints for this status line data
pub fn tap(input: &[u8], now: u64, file: &Path, home: &Path, limit: Duration) -> Vec<u8> {
    let data: Value = serde_json::from_slice(input).unwrap_or(Value::Null);
    let lim = limits(&data, now);
    if let Some(l) = &lim {
        let _ = save(file, l);
    }
    let folder = data["workspace"]["current_dir"].as_str().or(data["cwd"].as_str()).map(PathBuf::from);
    match previous(folder.as_deref().filter(|f| f.is_absolute()), home) {
        Some(cmd) => run_old(&cmd, input, limit),
        None => plain_line(lim.as_ref()).into_bytes(),
    }
}

/// `hi-ai usage-tap`; always 0
pub fn cli() -> i32 {
    let mut input = Vec::new();
    let _ = std::io::stdin().take(MAX_IO).read_to_end(&mut input);
    let out = tap(&input, crate::usage::now(), &crate::usage::claude_file(), &crate::budget::home_dir(), OLD_LIMIT);
    let _ = std::io::stdout().write_all(&out);
    let _ = std::io::stdout().flush();
    0
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent::tests::tmp;

    /// the sample of the documentation's data table, rate_limits part, with the fields around it that must not be kept
    const SAMPLE: &str = r#"{"cwd":"/x","session_id":"abc","model":{"display_name":"Opus"},"cost":{"total_cost_usd":1.5},"workspace":{"current_dir":"DIR"},
        "rate_limits":{"five_hour":{"used_percentage":23.5,"resets_at":1738425600},"seven_day":{"used_percentage":41.2,"resets_at":1738857600},
        "spend_limit":{"used_percentage":62.8,"resets_at":1740787200,"used_usd":314.12,"limit_usd":500,"period":"monthly"}}}"#;

    fn setup(tag: &str) -> (PathBuf, PathBuf, PathBuf, String) {
        let d = tmp(tag);
        let (home, proj) = (d.join("home"), d.join("proj"));
        std::fs::create_dir_all(home.join(".claude")).unwrap();
        std::fs::create_dir_all(proj.join(".claude")).unwrap();
        let sample = SAMPLE.replace("DIR", &proj.display().to_string().replace('\\', "/"));
        (d.join("usage.json"), home, proj, sample)
    }

    #[cfg(unix)]
    fn line(cmd: &str) -> String {
        json!({"statusLine": {"type": "command", "command": cmd}}).to_string()
    }

    #[test]
    fn the_file_holds_the_rate_limit_fields_and_nothing_else() {
        let (file, home, _, sample) = setup("tap-file");
        let out = tap(sample.as_bytes(), 1_738_400_000, &file, &home, OLD_LIMIT);
        assert_eq!(String::from_utf8(out).unwrap(), "usage 5 hours 24%, week 41%\n");
        let v: Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
        assert_eq!(
            v,
            json!({"saved_at": 1_738_400_000u64, "five_hour": {"used_percentage": 23.5, "resets_at": 1_738_425_600u64}, "seven_day": {"used_percentage": 41.2, "resets_at": 1_738_857_600u64},
                   "spend_limit": {"used_percentage": 62.8, "resets_at": 1_740_787_200u64}})
        );
        let text = std::fs::read_to_string(&file).unwrap();
        for leaked in ["abc", "Opus", "314", "monthly", "cost", "session"] {
            assert!(!text.contains(leaked), "{leaked}");
        }
        // hi.ai's reader takes the file as it is
        let u = crate::usage::parse_claude_file(&text, 1_738_400_100).unwrap();
        assert_eq!((u.state, u.windows.len()), (crate::usage::State::Ok, 3));
        // no rate limits yet (before the first answer): the file stays as it was
        let before = std::fs::read(&file).unwrap();
        let out = tap(br#"{"model":{"display_name":"Opus"}}"#, 5, &file, &home, OLD_LIMIT);
        assert_eq!(String::from_utf8(out).unwrap(), "usage not shown yet\n");
        assert_eq!(std::fs::read(&file).unwrap(), before);
    }

    #[cfg(unix)]
    #[test]
    fn the_old_command_gets_the_data_and_its_output_comes_back_unchanged() {
        let (file, home, proj, sample) = setup("tap-old");
        // the person's own, then the project's, then the copy hi.ai kept: the copy wins, as the local file did
        std::fs::write(home.join(".claude/settings.json"), line("echo user")).unwrap();
        let out = |input: &str| String::from_utf8(tap(input.as_bytes(), 1, &file, &home, OLD_LIMIT)).unwrap();
        assert_eq!(out(&sample), "user\n");
        std::fs::write(proj.join(".claude/settings.json"), line("echo project")).unwrap();
        assert_eq!(out(&sample), "project\n");
        std::fs::write(proj.join(".claude/settings.local.json.hi-ai.bak"), line("wc -c; printf 'no newline'; exit 3")).unwrap();
        // the bytes arrive whole, the output is not touched, a failing exit code does not matter
        let o = out(&sample);
        let (count, rest) = o.split_once('\n').unwrap();
        assert_eq!((count.trim(), rest), (sample.len().to_string().as_str(), "no newline"));
        // our own entry is never run again, a bak without a status line falls through
        std::fs::write(proj.join(".claude/settings.local.json.hi-ai.bak"), line("'/bin/hi-ai' usage-tap")).unwrap();
        assert_eq!(out(&sample), "project\n");
        std::fs::write(proj.join(".claude/settings.local.json.hi-ai.bak"), "{}").unwrap();
        assert_eq!(out(&sample), "project\n");
        assert!(file.exists());
    }

    #[cfg(unix)]
    #[test]
    fn broken_input_never_breaks_the_status_line() {
        let (file, home, _, _) = setup("tap-broken");
        std::fs::write(home.join(".claude/settings.json"), line("cat")).unwrap();
        std::fs::write(&file, "kept").unwrap();
        for bad in ["", "{", "garbage \u{0}\u{1}", "[1,2]", "null", r#"{"rate_limits":{"five_hour":{"used_percentage":"x"}}}"#, r#"{"cwd":"relative/path"}"#] {
            let out = tap(bad.as_bytes(), 1, &file, &home, OLD_LIMIT);
            assert_eq!(out, bad.as_bytes(), "{bad}");
            assert_eq!(std::fs::read_to_string(&file).unwrap(), "kept", "{bad}");
        }
        // a file that cannot be written does not stop the old command either
        let blocked = home.join(".claude/settings.json").join("x").join("usage.json");
        let (_, _, _, sample) = setup("tap-broken2");
        assert_eq!(tap(sample.as_bytes(), 1, &blocked, &home, OLD_LIMIT), sample.as_bytes());
        // a missing or broken settings file: the plain line
        let empty = tmp("tap-nohome");
        assert_eq!(String::from_utf8(tap(br#"{"rate_limits":{"seven_day":{"used_percentage":50}}}"#, 1, &empty.join("u.json"), &empty, OLD_LIMIT)).unwrap(), "usage week 50%\n");
        std::fs::create_dir_all(empty.join(".claude")).unwrap();
        std::fs::write(empty.join(".claude/settings.json"), "{ not json").unwrap();
        assert_eq!(String::from_utf8(tap(b"{}", 1, &empty.join("u.json"), &empty, OLD_LIMIT)).unwrap(), "usage not shown yet\n");
    }

    #[cfg(unix)]
    #[test]
    fn a_hung_old_command_is_killed_at_the_limit() {
        let (file, home, _, sample) = setup("tap-hung");
        std::fs::write(home.join(".claude/settings.json"), line("exec sleep 30")).unwrap();
        let t0 = Instant::now();
        let out = tap(sample.as_bytes(), 1, &file, &home, Duration::from_millis(300));
        assert!(out.is_empty() && t0.elapsed() < Duration::from_secs(5));
        // the file was written before the old command ran
        assert!(file.exists());
        // an old command that floods is cut
        std::fs::write(home.join(".claude/settings.json"), line("yes")).unwrap();
        let out = tap(sample.as_bytes(), 1, &file, &home, Duration::from_millis(500));
        assert!(out.len() as u64 <= MAX_IO);
    }
}
