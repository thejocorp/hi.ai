//! The board end to end: a real hi-ai server, fake agents written as shell scripts, a temp git repo. No model.

use serde_json::{json, Value};
use std::{
    fs,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    time::Duration,
};

struct Server {
    child: Child,
    port: u16,
    dir: PathBuf,
    http: reqwest::Client,
    /// what a hi.ai page gets with its HTML; every change sends it back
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

fn repo(dir: &Path) -> PathBuf {
    let r = dir.join("repo");
    fs::create_dir_all(&r).unwrap();
    for a in [vec!["init", "-q", "-b", "main"], vec!["config", "core.autocrlf", "false"], vec!["config", "user.name", "Test Person"], vec!["config", "user.email", "person@example.com"]] {
        git(&r, &a);
    }
    fs::write(r.join("a.txt"), "one\n").unwrap();
    git(&r, &["add", "-A"]);
    git(&r, &["commit", "-q", "-m", "first"]);
    r
}

/// `scripts` are (agent name, shell body); every agent has one model "m" and takes the task as its last argument
async fn server(tag: &str, scripts: &[(&str, &str)]) -> Server {
    let dir = std::env::temp_dir().join(format!("hiai-it-{tag}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(dir.join("home/.config/hi.ai")).unwrap();
    let agents: Vec<Value> = scripts
        .iter()
        .map(|(name, body)| {
            let p = dir.join(format!("{name}.sh"));
            fs::write(&p, body).unwrap();
            json!({"name": name, "command": ["true"], "models": [{"name": "m"}], "interactive": ["sh", p], "task_arg": true})
        })
        .collect();
    fs::write(dir.join("home/.config/hi.ai/agents.json"), json!({"agents": agents}).to_string()).unwrap();
    let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let child = Command::new(env!("CARGO_BIN_EXE_hi-ai"))
        .arg("--dry")
        .env("HOME", dir.join("home"))
        .env("XDG_CONFIG_HOME", dir.join("home/.config"))
        .env("XDG_STATE_HOME", dir.join("state"))
        .env("XDG_DATA_HOME", dir.join("data"))
        .env("XDG_CACHE_HOME", dir.join("cache"))
        .env("HI_AI_ADDR", format!("127.0.0.1:{port}"))
        .env("HI_AI_HOSTS", format!("hi.test:{port}"))
        .env("HIAI_BIN", env!("CARGO_BIN_EXE_hi-ai"))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .spawn()
        .unwrap();
    let mut s = Server { child, port, dir, http: reqwest::Client::new(), cookie: String::new() };
    for _ in 0..100 {
        if let Ok(r) = s.http.get(s.url("/board")).send().await {
            s.cookie = r.headers()["set-cookie"].to_str().unwrap().split(';').next().unwrap().to_string();
            return s;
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

    async fn cards(&self) -> Vec<Value> {
        self.http.get(self.url("/board.json")).send().await.unwrap().json::<Value>().await.unwrap()["cards"].as_array().unwrap().clone()
    }

    async fn card(&self, id: &str) -> Value {
        self.cards().await.into_iter().find(|c| c["id"] == id).unwrap()
    }

    async fn until(&self, id: &str, what: &str, f: impl Fn(&Value) -> bool) -> Value {
        for _ in 0..200 {
            let c = self.card(id).await;
            if f(&c) {
                return c;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        panic!("{what}: {:?}", self.card(id).await);
    }

    async fn add(&self, task: &str, folder: &Path) -> String {
        let (code, c) = self.post("/board/new", json!({"task": task, "agent": "fake/m", "folder": folder})).await;
        assert_eq!(code, 200, "{c}");
        c["id"].as_str().unwrap().to_string()
    }
}

// the task is the last argument; the agent writes a file named after it, then stays up long enough that a second
// card starts beside it even on a busy machine (one second was not, with the CI build beside it)
const WRITER: &str = "for last; do :; done\necho \"$last\" > \"file-$last.txt\"\nsleep 3\n";

#[tokio::test]
async fn two_cards_edit_one_repo_at_once_and_both_merge() {
    let s = server("two", &[("fake", WRITER)]).await;
    let r = repo(&s.dir);
    let (a, b) = (s.add("alpha", &r).await, s.add("beta", &r).await);
    assert_eq!(s.post(&format!("/board/{a}/start"), json!({})).await.0, 202);
    assert_eq!(s.post(&format!("/board/{b}/start"), json!({})).await.0, 202);
    // both run at the same time, each in its own worktree
    let (ca, cb) = (s.card(&a).await, s.card(&b).await);
    assert_eq!((ca["column"].as_str(), cb["column"].as_str()), (Some("running"), Some("running")));
    assert_ne!(ca["worktree"], cb["worktree"]);
    for id in [&a, &b] {
        s.until(id, "review", |c| c["column"] == "review" && c["head"].is_string()).await;
    }
    assert!(git(&r, &["status", "--porcelain"]).is_empty(), "the person's checkout is untouched");
    let d: Value = s.http.get(s.url(&format!("/board/{a}/diff"))).send().await.unwrap().json().await.unwrap();
    assert_eq!(d["files"][0]["path"], "file-alpha.txt");
    assert_eq!(d["files"][0]["add"], 1);
    assert_eq!(s.post(&format!("/board/{a}/merge"), json!({})).await.0, 204);
    assert_eq!(s.post(&format!("/board/{b}/merge"), json!({})).await.0, 204);
    assert!(r.join("file-alpha.txt").exists() && r.join("file-beta.txt").exists());
    assert!(git(&r, &["branch", "--list", "hi-ai/*"]).trim().is_empty());
    assert!(!r.join(".hi-ai/worktrees/c1").exists());
    let log = git(&r, &["log", "--format=%an|%s"]);
    assert!(log.contains("Test Person|hi.ai: alpha") && log.contains("Test Person|hi.ai: beta"), "{log}");
    assert_eq!(s.card(&a).await["column"], "done");
}

#[tokio::test]
async fn a_conflict_aborts_and_a_dirty_checkout_refuses() {
    let s = server("conf", &[("fake", "echo agent > a.txt\n")]).await;
    let r = repo(&s.dir);
    let id = s.add("edit a", &r).await;
    s.post(&format!("/board/{id}/start"), json!({})).await;
    s.until(&id, "review", |c| c["column"] == "review" && c["head"].is_string()).await;
    fs::write(r.join("a.txt"), "dirty\n").unwrap();
    let (code, e) = s.post(&format!("/board/{id}/merge"), json!({})).await;
    assert_eq!(code, 409);
    assert!(e["error"].as_str().unwrap().contains("uncommitted"), "{e}");
    assert_eq!(fs::read_to_string(r.join("a.txt")).unwrap(), "dirty\n");
    git(&r, &["commit", "-q", "-am", "person"]);
    let (code, e) = s.post(&format!("/board/{id}/merge"), json!({})).await;
    assert_eq!(code, 409);
    assert!(e["error"].as_str().unwrap().contains("a.txt"), "{e}");
    assert!(git(&r, &["status", "--porcelain"]).is_empty());
    assert_eq!(fs::read_to_string(r.join("a.txt")).unwrap(), "dirty\n");
    assert_eq!(s.card(&id).await["column"], "review");
    // removing unmerged work asks first
    let (code, e) = s.post(&format!("/board/{id}/delete"), json!({})).await;
    assert_eq!((code, e["unmerged"].as_bool()), (409, Some(true)));
    assert_eq!(s.post(&format!("/board/{id}/delete?force=1"), json!({})).await.0, 204);
    assert!(git(&r, &["branch", "--list", "hi-ai/*"]).trim().is_empty());
}

// writes its hook address, asks a permission question through the hook command, then reads one typed key
#[cfg(unix)]
const ASKER: &str = r#"echo "$HI_AI_HOOK" > url.txt
echo '{"hook_event_name":"PermissionRequest","tool_name":"Write","tool_input":{"file_path":"/x/hello.txt","content":"hi"}}' | "$HIAI_BIN" hook
stty raw -echo
dd bs=1 count=1 of=key.txt 2>/dev/null
sleep 3
"#;

#[cfg(unix)]
#[tokio::test]
async fn a_hook_makes_a_question_and_the_answer_types_the_key() {
    let s = server("hook", &[("fake", ASKER)]).await;
    let work = s.dir.join("plain");
    fs::create_dir_all(&work).unwrap();
    let id = s.add("ask", &work).await;
    s.post(&format!("/board/{id}/start"), json!({})).await;
    let c = s.until(&id, "question", |c| !c["questions"].as_array().unwrap().is_empty()).await;
    let q = &c["questions"][0];
    assert_eq!((q["kind"].as_str(), q["tool"].as_str(), q["detail"].as_str()), (Some("permission"), Some("Write"), Some("/x/hello.txt")));
    assert_eq!(q["choices"][0]["label"], "Yes");
    assert_eq!((c["idle"].as_bool(), c["wait_by"].as_str()), (Some(true), Some("hook")), "a permission prompt waits, and the light knows it from the hook");
    // the hook address carries the secret; a wrong one is refused
    let url = fs::read_to_string(work.join("url.txt")).unwrap();
    let url = url.trim();
    assert!(url.contains("/hook?t=") && url.split("t=").nth(1).unwrap().len() == 32);
    let bad = s.http.post(url.replace("t=", "t=0")).body("{}").send().await.unwrap();
    assert_eq!(bad.status().as_u16(), 403);
    // a later event of the session closes the question
    let ok = s.http.post(url).body(r#"{"hook_event_name":"PostToolUse","tool_name":"Write"}"#).send().await.unwrap();
    assert_eq!(ok.status().as_u16(), 204);
    let c = s.card(&id).await;
    assert!(c["questions"].as_array().unwrap().is_empty());
    assert_eq!((c["idle"].as_bool(), c["wait_by"].as_str()), (Some(false), None));
    // a new question, answered on the board: the key reaches the agent
    s.http.post(url).body(r#"{"hook_event_name":"PermissionRequest","tool_name":"Bash","tool_input":{"command":"ls"}}"#).send().await.unwrap();
    let qid = s.card(&id).await["questions"][0]["id"].as_str().unwrap().to_string();
    // an answer for a question that is not (or no longer) there is refused and types nothing
    let (code, _) = s.post(&format!("/board/{id}/answer"), json!({"question": "q0", "choice": 0})).await;
    assert_eq!(code, 409);
    assert!(fs::read_to_string(work.join("key.txt")).unwrap_or_default().is_empty());
    let (code, _) = s.post(&format!("/board/{id}/answer"), json!({"question": qid, "choice": 0})).await;
    assert_eq!(code, 204);
    for _ in 0..100 {
        if work.join("key.txt").exists() && !fs::read_to_string(work.join("key.txt")).unwrap().is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!(fs::read_to_string(work.join("key.txt")).unwrap(), "1");
    assert!(s.card(&id).await["questions"].as_array().unwrap().is_empty());
    // the answer route is not open to a page from another origin
    let r = s.http.post(s.url(&format!("/board/{id}/answer"))).header("Origin", "http://evil.example").json(&json!({"question": "q1", "choice": 0})).send().await.unwrap();
    assert_eq!(r.status().as_u16(), 403);
}

#[test]
fn the_hook_command_exits_zero_when_the_server_is_down() {
    let mut c = Command::new(env!("CARGO_BIN_EXE_hi-ai")).arg("hook").env("HI_AI_HOOK", "http://127.0.0.1:1/board/c1/hook?t=x").stdin(Stdio::piped()).spawn().unwrap();
    use std::io::Write;
    c.stdin.take().unwrap().write_all(b"{}").unwrap();
    assert!(c.wait().unwrap().success());
}

#[tokio::test]
async fn only_our_own_host_names_are_answered() {
    let s = server("host", &[("fake", WRITER)]).await;
    let get = |host: String| s.http.get(s.url("/board.json")).header("Host", host).send();
    assert_eq!(get(format!("evil.example:{}", s.port)).await.unwrap().status().as_u16(), 403);
    for good in [format!("localhost:{}", s.port), format!("hi.test:{}", s.port)] {
        assert_eq!(get(good).await.unwrap().status().as_u16(), 200);
    }
}

#[tokio::test]
async fn the_process_routes_refuse_a_request_from_another_origin() {
    let s = server("guard", &[("fake", WRITER)]).await;
    for p in ["/idea.json", "/run"] {
        let plain = s.http.post(s.url(p)).json(&json!({"idea": "x", "task": "x"})).send().await.unwrap();
        assert_eq!(plain.status().as_u16(), 403, "{p} without an Origin");
        let evil = s.http.post(s.url(p)).header("Origin", "http://evil.example").json(&json!({"idea": "x", "task": "x"})).send().await.unwrap();
        assert_eq!(evil.status().as_u16(), 403, "{p} from another origin");
    }
    let r = s.http.get(s.url("/code/status.json")).header("Origin", "http://evil.example").send().await.unwrap();
    assert_eq!(r.status().as_u16(), 403);
    let r = s.http.get(s.url("/code/status.json")).header("Sec-Fetch-Site", "cross-site").send().await.unwrap();
    assert_eq!(r.status().as_u16(), 403);
}

#[tokio::test]
async fn two_starts_at_once_give_one_terminal() {
    let s = server("race", &[("fake", "echo started >> ../runs.txt\nsleep 3\n")]).await;
    let work = s.dir.join("plain");
    fs::create_dir_all(&work).unwrap();
    let id = s.add("go", &work).await;
    let path = format!("/board/{id}/start");
    let ((a, _), (b, _)) = tokio::join!(s.post(&path, json!({})), s.post(&path, json!({})));
    let mut codes = [a, b];
    codes.sort();
    assert_eq!(codes, [202, 409]);
    tokio::time::sleep(Duration::from_millis(800)).await;
    assert_eq!(fs::read_to_string(s.dir.join("runs.txt")).unwrap().lines().count(), 1);
}

#[cfg(unix)]
#[tokio::test]
async fn ctrl_c_style_shutdown_stops_the_agent_before_the_server_exits() {
    let mut s = server("down", &[("fake", "echo $$ > ../agent.pid\nsleep 300 &\nwait\n")]).await;
    let work = s.dir.join("plain");
    fs::create_dir_all(&work).unwrap();
    let id = s.add("go", &work).await;
    s.post(&format!("/board/{id}/start"), json!({})).await;
    for _ in 0..100 {
        if s.dir.join("agent.pid").exists() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    tokio::time::sleep(Duration::from_millis(200)).await;
    let pid = fs::read_to_string(s.dir.join("agent.pid")).unwrap().trim().to_string();
    let alive = |p: &str| Command::new("kill").args(["-0", p]).stderr(Stdio::null()).status().unwrap().success();
    assert!(alive(&pid));
    Command::new("kill").args(["-s", "TERM", &s.child.id().to_string()]).status().unwrap();
    // the server ends itself 6 s after TERM; the bound is wall time, so a loaded machine that stretches every sleep cannot fail it
    let t0 = std::time::Instant::now();
    let mut gone = false;
    while t0.elapsed() < Duration::from_secs(40) {
        if s.child.try_wait().unwrap().is_some() {
            gone = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    eprintln!("server exited {:?} after TERM", t0.elapsed());
    assert!(gone, "the server did not exit within {:?}", t0.elapsed());
    assert!(!alive(&pid), "the agent outlived the server");
}

// Jo, 16 Nov: closing a terminal took Stop, then Close. Close now stops and closes in one step, and asks first only while
// something runs in it. The card's "busy" is what the question reads: an idle shell is not busy, a program in it is, an agent always.
#[cfg(unix)]
#[tokio::test]
async fn close_asks_only_while_an_agent_or_a_program_runs_in_the_terminal() {
    let s = server("busy", &[("shell", "exec sh -i\n"), ("fake", "sleep 30\n")]).await;
    let work = s.dir.join("plain");
    fs::create_dir_all(&work).unwrap();
    let new = |agent: &'static str| {
        let (s, work) = (&s, work.clone());
        async move {
            let (code, c) = s.post("/board/new", json!({"task": "go", "agent": agent, "folder": work})).await;
            assert_eq!(code, 200, "{c}");
            let id = c["id"].as_str().unwrap().to_string();
            assert_eq!(s.post(&format!("/board/{id}/start"), json!({})).await.0, 202);
            id
        }
    };
    let sh = new("shell/m").await;
    let idle = s.until(&sh, "the shell is live", |c| c["live"] == true).await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(idle["busy"], false, "an idle shell closes without asking: {idle}");
    assert_eq!(s.post(&format!("/board/{sh}/send"), json!({"text": "sleep 20"})).await.0, 204);
    s.until(&sh, "a program runs in the shell", |c| c["busy"] == true).await;
    let agent = new("fake/m").await;
    s.until(&agent, "an agent counts as busy", |c| c["live"] == true && c["busy"] == true).await;
    for id in [&sh, &agent] {
        assert_eq!(s.post(&format!("/board/{id}/stop"), json!({})).await.0, 204);
        s.until(id, "stopped", |c| c["live"] == false && c["busy"] == false).await;
    }
}
