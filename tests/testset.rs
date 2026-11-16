//! S96: a test run end to end. A real hi-ai server, a stand-in agent written as a shell script that reports its turn ends
//! through the hook, a temp git repo and a check that looks for a file. No model, no paid session.
#![cfg(unix)]

use serde_json::{json, Value};
use std::{
    fs,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    time::Duration,
};

struct Server {
    child: Child,
    port: u16,
    dir: PathBuf,
    http: reqwest::Client,
    cookie: String,
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = fs::remove_dir_all(&self.dir);
    }
}

fn git(dir: &Path, args: &[&str]) -> String {
    let o = Command::new("git").arg("-C").arg(dir).args(args).output().unwrap();
    assert!(o.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&o.stderr));
    String::from_utf8_lossy(&o.stdout).into_owned()
}

/// a repo with one commit; `done` puts the file the check looks for into that commit
fn repo(dir: &Path, done: bool) -> PathBuf {
    let r = dir.join("repo");
    fs::create_dir_all(&r).unwrap();
    for a in [vec!["init", "-q", "-b", "main"], vec!["config", "user.name", "Test Person"], vec!["config", "user.email", "person@example.com"]] {
        git(&r, &a);
    }
    fs::write(r.join("AGENTS.md"), "be short\n").unwrap();
    if done {
        fs::write(r.join("done.txt"), "ok\n").unwrap();
    }
    git(&r, &["add", "-A"]);
    git(&r, &["commit", "-q", "-m", "first"]);
    r
}

// The task is the last argument. "now" does the work in its first turn, "twice" needs two rounds, "never" does not fix it.
// After each Stop the script waits for the round that hi.ai pastes, then drains the rest of the paste.
const STAND_IN: &str = r#"#!/bin/bash
for last; do :; done
TR=""
stop() { echo '{"hook_event_name":"Stop"'"$TR"'}' | "$HIAI_BIN" hook; }
turn() { echo '{"hook_event_name":"UserPromptSubmit"}' | "$HIAI_BIN" hook; }
round() { read -r _; while read -r -t 1 _; do :; done; turn; }
case "$last" in
  now)
    mkdir -p "$HI_AI_CLAUDE_HOME/projects/p"
    echo '{"type":"assistant","message":{"id":"m1","model":"x","content":[],"usage":{"input_tokens":100,"output_tokens":50,"cache_read_input_tokens":0,"cache_creation_input_tokens":0}}}' > "$HI_AI_CLAUDE_HOME/projects/p/s.jsonl"
    TR=',"transcript_path":"'"$HI_AI_CLAUDE_HOME"'/projects/p/s.jsonl"'
    echo ok > done.txt; stop ;;
  twice) stop; round; stop; round; echo ok > done.txt; stop ;;
  exits) echo ok > done.txt; exit 0 ;;
  never) stop; round; stop; round; stop; round; stop ;;
esac
sleep 60
"#;

async fn server(tag: &str, done_in_base: bool) -> (Server, PathBuf) {
    let dir = std::env::temp_dir().join(format!("hiai-ts-it-{tag}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(dir.join("home/.config/hi.ai")).unwrap();
    fs::create_dir_all(dir.join("state/hi.ai")).unwrap();
    let script = dir.join("stand-in.sh");
    fs::write(&script, STAND_IN).unwrap();
    fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
    let agents = json!([{"name": "fake", "command": ["true"], "models": [{"name": "m"}], "interactive": [script], "task_arg": true, "hooks": "claude"}]);
    fs::write(dir.join("home/.config/hi.ai/agents.json"), json!({"agents": agents}).to_string()).unwrap();
    let r = repo(&dir, done_in_base);
    let project = json!({"projects": [{"id": "p1", "name": "Proj", "folder": r, "check_command": "test -f done.txt", "roles": {"lead": "", "builder": "fake/m"}, "auto_rounds": true}]});
    fs::write(dir.join("state/hi.ai/projects.json"), project.to_string()).unwrap();
    let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let child = Command::new(env!("CARGO_BIN_EXE_hi-ai"))
        .arg("--dry")
        .env("HOME", dir.join("home"))
        .env("XDG_CONFIG_HOME", dir.join("home/.config"))
        .env("XDG_STATE_HOME", dir.join("state"))
        .env("XDG_DATA_HOME", dir.join("data"))
        .env("XDG_CACHE_HOME", dir.join("cache"))
        .env("HI_AI_CLAUDE_HOME", dir.join("home/.claude"))
        .env("HI_AI_ADDR", format!("127.0.0.1:{port}"))
        .env("HI_AI_HOSTS", format!("hi.test:{port}"))
        .env("HIAI_BIN", env!("CARGO_BIN_EXE_hi-ai"))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .spawn()
        .unwrap();
    let mut s = Server { child, port, dir, http: reqwest::Client::new(), cookie: String::new() };
    for _ in 0..100 {
        if let Ok(resp) = s.http.get(s.url("/board")).send().await {
            s.cookie = resp.headers()["set-cookie"].to_str().unwrap().split(';').next().unwrap().to_string();
            return (s, r);
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("server did not start");
}

impl Server {
    fn url(&self, p: &str) -> String {
        format!("http://127.0.0.1:{}{p}", self.port)
    }

    async fn post(&self, p: &str, body: Value) -> (u16, Value) {
        let r = self.http.post(self.url(p)).header("Origin", format!("http://127.0.0.1:{}", self.port)).header("Cookie", &self.cookie).json(&body).send().await.unwrap();
        (r.status().as_u16(), r.json().await.unwrap_or(Value::Null))
    }

    async fn set(&self) -> Value {
        self.http.get(self.url("/testset?project=p1")).send().await.unwrap().json().await.unwrap()
    }

    /// waits for the run record to say its state, however long the stand-in agent takes
    async fn finished(&self) -> Value {
        for _ in 0..2400 {
            let v = self.set().await;
            if let Some(r) = v["runs"].as_array().and_then(|r| r.first()).filter(|r| r["state"] != "running") {
                return r.clone();
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        panic!("the run did not end: {}", self.set().await);
    }

    async fn add(&self, name: &str, task: &str) {
        let (code, t) = self.post("/testset/task", json!({"project": "p1", "name": name, "task": task})).await;
        assert_eq!(code, 200, "{t}");
    }
}

#[tokio::test]
async fn a_run_scores_each_task_by_the_check_and_leaves_nothing_in_the_repository() {
    let (s, r) = server("run", false).await;
    for (n, t) in [("passes at once", "now"), ("needs two rounds", "twice"), ("never passes", "never")] {
        s.add(n, t).await;
    }
    let head = git(&r, &["rev-parse", "HEAD"]).trim().to_string();
    let before = fs::read_to_string(r.join(".git/info/exclude")).unwrap_or_default();
    // the page says what the run costs before it starts
    let v = s.set().await;
    assert_eq!((v["can_run"].as_bool(), v["task_count"].as_u64(), v["agent"].as_str()), (Some(true), Some(3), Some("fake/m")), "{v}");
    let (code, started) = s.post("/testset/run", json!({"project": "p1", "label": "before"})).await;
    assert_eq!(code, 200, "{started}");
    // one run at a time
    assert_eq!(s.post("/testset/run", json!({"project": "p1", "label": "again"})).await.0, 409);
    let run = s.finished().await;
    assert_eq!((run["state"].as_str(), run["label"].as_str(), run["from"].as_str()), (Some("done"), Some("before"), Some(head.as_str())), "{run}");
    assert_eq!(run["baseline"]["ok"], false);
    assert_eq!(run["harness"]["agent"], "fake/m");
    assert_eq!(run["harness"]["rules"][0]["size"], 9);
    assert_eq!(run["harness"]["rules"][0]["sha256"].as_str().unwrap().len(), 64);
    let t = run["tasks"].as_array().unwrap();
    let row = |i: usize| (t[i]["status"].as_str().unwrap().to_string(), t[i]["rounds"].as_u64().unwrap());
    assert_eq!(row(0), ("passed".into(), 0), "{run}");
    assert_eq!(row(1), ("passed".into(), 2), "{run}");
    assert_eq!(row(2), ("failed".into(), 3), "{run}");
    // tokens only where the agent's session could be read, never a zero
    assert_eq!(t[0]["tokens"], 150);
    assert!(t[1]["tokens"].is_null() && t[2]["tokens"].is_null(), "{run}");
    for o in t {
        assert_eq!(o["commit"].as_str().map(str::len), Some(40), "the commit that was tested: {o}");
        assert!(o["ms"].as_u64().unwrap() > 0);
    }
    // a test card never shows on the board, and the repository is as it was
    let board: Value = s.http.get(s.url("/board.json")).send().await.unwrap().json().await.unwrap();
    assert!(board["cards"].as_array().unwrap().is_empty());
    assert_eq!(git(&r, &["worktree", "list"]).lines().count(), 1);
    assert!(git(&r, &["branch", "--list", "hi-ai/*"]).trim().is_empty());
    assert!(git(&r, &["status", "--porcelain"]).is_empty());
    assert_eq!(git(&r, &["rev-parse", "HEAD"]).trim(), head);
    assert_eq!(git(&r, &["branch", "--list"]).lines().count(), 1);
    assert!(fs::read_dir(r.join(".hi-ai/worktrees")).map_or(true, |mut d| d.next().is_none()));
    // what stays is the exclude line the board has always written
    let after = fs::read_to_string(r.join(".git/info/exclude")).unwrap();
    assert_eq!(after.replace(&before, ""), "/.hi-ai/\n");
}

#[tokio::test]
async fn a_check_that_already_passes_on_the_starting_commit_tells_nothing_and_runs_no_task() {
    let (s, r) = server("base", true).await;
    s.add("anything", "now").await;
    let (code, _) = s.post("/testset/run", json!({"project": "p1", "label": "base"})).await;
    assert_eq!(code, 200);
    let run = s.finished().await;
    assert_eq!(run["baseline"]["ok"], true);
    assert_eq!(run["tasks"][0]["status"], "not_telling");
    assert_eq!(run["tasks"][0]["ms"], 0);
    assert_eq!(git(&r, &["worktree", "list"]).lines().count(), 1);
}

#[tokio::test]
async fn a_run_can_be_stopped_and_the_task_in_hand_is_recorded_as_stopped() {
    let (s, r) = server("stop", false).await;
    s.add("never passes", "never").await;
    s.add("second", "now").await;
    assert_eq!(s.post("/testset/run", json!({"project": "p1", "label": "cut"})).await.0, 200);
    // the stop goes in while the first task is running
    for _ in 0..2400 {
        let v = s.set().await;
        if v["runs"][0]["baseline"]["ok"] == false && s.post("/testset/run/stop", json!({})).await.0 == 202 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let run = s.finished().await;
    assert_eq!(run["state"], "stopped", "{run}");
    assert_eq!(run["tasks"][1]["status"], "not_run");
    assert_ne!(run["tasks"][0]["status"], "passed");
    assert_eq!(git(&r, &["worktree", "list"]).lines().count(), 1);
    // a new run may start once the first has ended
    assert_eq!(s.post("/testset/run/stop", json!({})).await.0, 409);
}

#[tokio::test]
async fn an_agent_that_just_exits_is_still_checked_once() {
    let (s, _r) = server("exits", false).await;
    s.add("one shot", "exits").await;
    assert_eq!(s.post("/testset/run", json!({"project": "p1", "label": "one shot"})).await.0, 200);
    let run = s.finished().await;
    let t = &run["tasks"][0];
    assert_eq!((t["status"].as_str(), t["rounds"].as_u64()), (Some("passed"), Some(0)), "{run}");
    assert_eq!(t["commit"].as_str().map(str::len), Some(40), "{run}");
}

#[tokio::test]
async fn work_that_cannot_be_committed_is_an_error_not_a_pass_on_the_start_commit() {
    let (s, r) = server("nogit", false).await;
    for a in [["config", "--unset", "user.name"], ["config", "--unset", "user.email"], ["config", "user.useConfigOnly", "true"]] {
        git(&r, &a);
    }
    s.add("one shot", "exits").await;
    assert_eq!(s.post("/testset/run", json!({"project": "p1", "label": "no name"})).await.0, 200);
    let run = s.finished().await;
    let t = &run["tasks"][0];
    assert_eq!(t["status"], "error", "{run}");
    assert!(t["note"].as_str().unwrap().contains("could not be saved"), "{run}");
}
