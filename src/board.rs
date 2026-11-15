//! The board (step S13): task cards that run as terminals. Cards are saved to board.json,
//! terminals live in memory only (the supervisor in term.rs).

use crate::{
    agent, projects, rules, session,
    term::{self, Term},
    work, App,
};
use axum::{
    body::Body,
    extract::{
        ws::{Message, WebSocket, WebSocketUpgrade},
        Path, Query, RawQuery, State,
    },
    http::{header, HeaderMap, Method, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    fs,
    path::{Path as FsPath, PathBuf},
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, Mutex,
    },
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

const MAX_FINDING_CHARS: usize = 2000;
/// a work order with its context block; the idea itself stays at 4,000
pub const MAX_TASK_CHARS: usize = 20_000;
/// time limit for a project's check command before its whole process group is ended
pub const CHECK_TIMEOUT: Duration = Duration::from_secs(20 * 60);
const CHECK_OUTPUT_LINES: usize = 40;
// shortcut: keeps the last 512 KB of check stdout/stderr in memory before taking the last 40 lines; raise if a test runner dumps more noise before its summary
const CHECK_RING_CAP: usize = 512 * 1024;
// shortcut: stored check output on a card is trimmed at 16,000 characters so board.json stays light
const MAX_CHECK_STORE_CHARS: usize = 16_000;
const MAX_ROUND_OUTPUT_CHARS: usize = 4_000;
pub const ROUND_LIMIT: u32 = 3;
const ROUND_SUFFIX: &str = "Fix the cause, then say when you are done.";
// shortcut (agents without task_arg only): the task is typed once the agent has printed something and then been quiet this long (or after the limit); a real ready signal later
const QUIET: Duration = Duration::from_millis(1500);
const TYPE_LIMIT: Duration = Duration::from_secs(20);

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Debug)]
#[serde(rename_all = "snake_case")]
pub enum Column {
    Backlog,
    ContextReady,
    Running,
    Review,
    Done,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Card {
    pub id: String,
    pub task: String,
    /// "agent/model"
    pub agent: String,
    pub folder: Option<String>,
    pub column: Column,
    /// what the person notes while reviewing, kept apart from the task
    #[serde(default)]
    pub findings: Vec<String>,
    pub exit: Option<i32>,
    pub created: i64,
    #[serde(default)]
    pub worktree: Option<String>,
    #[serde(default)]
    pub branch: Option<String>,
    /// the checkout the worktree belongs to
    #[serde(default)]
    pub repo: Option<String>,
    /// the commit the worktree started from; the diff is against it
    #[serde(default)]
    pub base: Option<String>,
    /// the branch tip when the agent ended
    #[serde(default)]
    pub head: Option<String>,
    /// something the person should know, such as a merge that stopped
    #[serde(default)]
    pub note: Option<String>,
    #[serde(default)]
    pub questions: Vec<Question>,
    /// the agent finished its turn and waits for the person (its Stop hook); any later event clears it
    #[serde(default)]
    pub idle: bool,
    /// how hi.ai knows it waits: "hook" (its Stop or permission hook said so) or "quiet" (a guess: it worked, then
    /// went quiet for 3 s)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wait_by: Option<String>,
    /// its hooks report to hi.ai, so the quiet guess stays off for it
    #[serde(default)]
    pub hooked: bool,
    /// a terminal opened for the person to work in: no task is typed, no worktree is made, it ends in Done
    #[serde(default)]
    pub session: bool,
    /// the agent's own transcript, from its hooks; the session view reads its tokens from it
    #[serde(default)]
    pub transcript: Option<String>,
    /// S64: one of Setup's model servers ("server/model") this pane runs on instead of the agent's own sign-in
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    /// the Hermes profile this pane runs as (`hermes -p`), picked when the person has several
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile: Option<String>,
    /// last completed project check on this card's worktree
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub check: Option<CheckResult>,
    /// how many times a failing check has been sent back to this card's agent
    #[serde(default, skip_serializing_if = "is_zero")]
    pub rounds: u32,
}

fn is_zero(n: &u32) -> bool {
    *n == 0
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct CheckResult {
    pub ok: bool,
    #[serde(default)]
    pub stopped: bool,
    #[serde(default)]
    pub timed_out: bool,
    #[serde(default)]
    pub exit: Option<i32>,
    pub ran_at: i64,
    pub duration_ms: u64,
    #[serde(default)]
    pub command: String,
    #[serde(default)]
    pub output: String,
    /// card.rounds when this check finished, so the UI knows whether a check failed after the 3rd round
    #[serde(default)]
    pub after_round: u32,
    /// HEAD commit hash when the check started, or None when it could not be read
    #[serde(default)]
    pub commit: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Choice {
    pub label: String,
    /// typed into the terminal when the person picks this; none means answer in the terminal
    pub keys: Option<String>,
}

/// what an agent waits for: a permission or a question, from its own hooks
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Question {
    /// set by the board when the question is stored; the page answers by it, never by position
    #[serde(default)]
    pub id: String,
    /// "permission" or "question"
    pub kind: String,
    pub tool: String,
    /// the key input: a path, a command, the question text
    pub detail: String,
    pub choices: Vec<Choice>,
}

impl Question {
    fn same(&self, o: &Question) -> bool {
        (&self.kind, &self.tool, &self.detail, &self.choices) == (&o.kind, &o.tool, &o.detail, &o.choices)
    }
}

const MAX_DETAIL: usize = 400;

fn key_detail(input: &Value) -> String {
    let pick = ["file_path", "command", "path", "url", "pattern", "query"].iter().find_map(|k| input[*k].as_str().map(String::from));
    let text = pick.unwrap_or_else(|| input.to_string());
    text.chars().take(MAX_DETAIL).collect()
}

/// the questions one hook event opens (none for most events)
pub fn questions_from(v: &Value) -> Vec<Question> {
    let tool = v["tool_name"].as_str().unwrap_or("").to_string();
    match (v["hook_event_name"].as_str(), tool.as_str()) {
        // the question tool also asks for permission; its own event carries the choices
        (Some("PermissionRequest"), t) if t != "AskUserQuestion" => vec![Question {
            id: String::new(),
            kind: "permission".into(),
            tool,
            detail: key_detail(&v["tool_input"]),
            choices: PERMISSION_CHOICES.iter().map(|(l, k)| Choice { label: (*l).into(), keys: Some((*k).into()) }).collect(),
        }],
        (Some("PreToolUse"), "AskUserQuestion") => v["tool_input"]["questions"]
            .as_array()
            .map(|qs| {
                qs.iter()
                    .map(|q| Question {
                        id: String::new(),
                        kind: "question".into(),
                        tool: "AskUserQuestion".into(),
                        detail: q["question"].as_str().unwrap_or("").chars().take(MAX_DETAIL).collect(),
                        choices: q["options"].as_array().map(|o| o.iter().filter_map(|o| o["label"].as_str()).map(|l| Choice { label: l.into(), keys: None }).collect()).unwrap_or_default(),
                    })
                    .collect()
            })
            .unwrap_or_default(),
        _ => vec![],
    }
}

/// a later event of the session means the agent went on, so its open questions are over
fn clears(event: &str) -> bool {
    ["PostToolUse", "PostToolUseFailure", "PermissionDenied", "UserPromptSubmit", "Stop", "SessionEnd"].contains(&event)
}

// the real keys of Claude Code's permission prompt, checked on a real prompt
const PERMISSION_CHOICES: [(&str, &str); 2] = [("Yes", "1"), ("No", "\x1b")];

struct CheckRun {
    command: String,
    stop: tokio::sync::watch::Sender<bool>,
    done: tokio::sync::watch::Receiver<bool>,
}

pub struct Board {
    pub path: PathBuf,
    /// host:port the server listens on; the only origin allowed to drive a terminal
    pub addr: String,
    cards: Mutex<Vec<Card>>,
    terms: Mutex<HashMap<String, Arc<Term>>>,
    checks: Mutex<HashMap<String, CheckRun>>,
    /// card id to the secret in its HI_AI_HOOK address
    tokens: Mutex<HashMap<String, String>>,
    /// one merge at a time, so two cards never fight over the checkout
    git_lock: Mutex<()>,
    next_question: AtomicU64,
    /// set when board.json could not be read: what happened, for the board page
    notice: Option<String>,
    frozen: bool,
}

impl Board {
    /// A terminal dies with the server, so a card that was running comes back in Review.
    /// A board.json that cannot be read is kept under another name, never overwritten.
    pub fn load(path: PathBuf, addr: &str) -> Board {
        let mut notice = None;
        let mut cards: Vec<Card> = match fs::read_to_string(&path) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => vec![],
            r => match r.map_err(|e| e.to_string()).and_then(|t| serde_json::from_str(&t).map_err(|e| e.to_string())) {
                Ok(c) => c,
                Err(e) => {
                    let secs = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
                    let bad = path.with_extension(format!("json.bad-{secs}"));
                    let kept = fs::rename(&path, &bad).is_ok();
                    eprintln!("hi.ai: {} could not be read ({e}); {}", path.display(), if kept { format!("kept as {}", bad.display()) } else { "left as it is".into() });
                    notice = Some(if kept {
                        format!("The saved board could not be read, so the board started empty. The old file is kept as {}.", bad.display())
                    } else {
                        "The saved board could not be read and could not be moved aside. Nothing is saved until it is fixed.".into()
                    });
                    vec![]
                }
            },
        };
        for c in cards.iter_mut().filter(|c| c.column == Column::Running) {
            c.column = Column::Review;
            c.questions.clear();
            // the agent died with the server: save what it left, like the normal exit does
            if let Some(p) = c.worktree.as_deref().filter(|p| std::path::Path::new(p).is_dir()) {
                match work::commit_all(p, &c.task) {
                    Ok(h) => c.head = Some(h),
                    Err(e) => c.note = Some(format!("The agent's work could not be saved as a commit: {e}")),
                }
            }
        }
        // shortcut: when the file could not even be moved aside, saving stays off, so it is never overwritten; fix the file and restart
        let frozen = notice.is_some() && path.exists();
        Board {
            path,
            addr: addr.into(),
            cards: Mutex::new(cards),
            terms: Mutex::new(HashMap::new()),
            checks: Mutex::new(HashMap::new()),
            tokens: Mutex::new(HashMap::new()),
            git_lock: Mutex::new(()),
            next_question: AtomicU64::new(1),
            notice,
            frozen,
        }
    }

    fn save(&self, cards: &[Card]) {
        if self.frozen {
            return;
        }
        if let Some(d) = self.path.parent() {
            let _ = fs::create_dir_all(d);
        }
        // a board that cannot be saved must not stop the work
        let tmp = self.path.with_extension("json.tmp");
        if fs::write(&tmp, serde_json::to_string_pretty(cards).unwrap_or_default()).is_ok() {
            let _ = fs::rename(&tmp, &self.path);
        }
    }

    /// change the cards and save
    fn edit<T>(&self, f: impl FnOnce(&mut Vec<Card>) -> T) -> T {
        let mut cards = self.cards.lock().unwrap();
        let out = f(&mut cards);
        self.save(&cards);
        out
    }

    pub fn cards(&self) -> Vec<Card> {
        self.cards.lock().unwrap().clone()
    }

    /// stops every live terminal (TERM, then KILL) and running check, and gives exit handlers a moment to save the work
    pub async fn stop_all(&self) {
        let checks: Vec<_> = self
            .checks
            .lock()
            .unwrap()
            .values()
            .map(|r| {
                let _ = r.stop.send(true);
                r.done.clone()
            })
            .collect();
        for mut done in checks {
            let _ = tokio::time::timeout(Duration::from_secs(4), wait_flag(&mut done)).await;
        }
        let live: Vec<Arc<Term>> = self.terms.lock().unwrap().values().filter(|t| t.exit_code().is_none()).cloned().collect();
        let stops: Vec<_> = live
            .iter()
            .map(|t| {
                tokio::spawn({
                    let t = t.clone();
                    async move { t.stop().await }
                })
            })
            .collect();
        for s in stops {
            let _ = s.await;
        }
        for _ in 0..20 {
            if live.iter().all(|t| t.exit_code().is_some()) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }

    pub fn check_running(&self, id: &str) -> bool {
        self.checks.lock().unwrap().contains_key(id)
    }

    pub fn check_running_command(&self, id: &str) -> Option<String> {
        self.checks.lock().unwrap().get(id).map(|r| r.command.clone())
    }

    pub(crate) fn term(&self, id: &str) -> Option<Arc<Term>> {
        self.terms.lock().unwrap().get(id).cloned()
    }

    /// a terminal that is not a card (the setup page's installs); the same socket route and stop_all serve it
    pub(crate) fn put_term(&self, id: &str, t: Arc<Term>) {
        self.terms.lock().unwrap().insert(id.into(), t);
    }

    pub fn add(&self, task: &str, agent: &str, folder: Option<String>, session: bool) -> Card {
        self.edit(|cards| {
            let n = cards.iter().filter_map(|c| c.id.strip_prefix('c')?.parse::<u64>().ok()).max().unwrap_or(0) + 1;
            let created = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64);
            let c = Card {
                id: format!("c{n}"),
                task: task.into(),
                agent: agent.into(),
                folder,
                column: Column::Backlog,
                findings: vec![],
                exit: None,
                created,
                worktree: None,
                branch: None,
                repo: None,
                base: None,
                head: None,
                note: None,
                questions: vec![],
                idle: false,
                wait_by: None,
                hooked: false,
                session,
                transcript: None,
                model: None,
                profile: None,
                check: None,
                rounds: 0,
            };
            cards.push(c.clone());
            c
        })
    }
}

type Reply = (StatusCode, Json<Value>);

fn fail(code: StatusCode, msg: impl Into<String>) -> Reply {
    (code, Json(json!({"error": msg.into()})))
}

/// every route that starts, stops or types into a process comes through here
pub(crate) fn guard(app: &App, headers: &HeaderMap) -> Result<(), Reply> {
    if !term::is_loopback(&app.board.addr) {
        // shortcut: no login yet; needed before any non-local use
        return Err(fail(StatusCode::FORBIDDEN, "Terminals only run when hi.ai listens on this computer alone (127.0.0.1). There is no login yet."));
    }
    if !term::origin_ok(headers, &app.board.addr) {
        return Err(fail(StatusCode::FORBIDDEN, "This request did not come from the hi.ai page, so it was refused."));
    }
    Ok(())
}

/// the same for a GET: a page's own GET may carry no Origin, so only a foreign one is refused
pub(crate) fn guard_read(app: &App, headers: &HeaderMap) -> Result<(), Reply> {
    let foreign =
        headers.contains_key(header::ORIGIN) && !term::origin_ok(headers, &app.board.addr) || headers.get("sec-fetch-site").is_some_and(|v| !matches!(v.as_bytes(), b"same-origin" | b"none"));
    if !term::is_loopback(&app.board.addr) || foreign {
        return Err(fail(StatusCode::FORBIDDEN, "This request did not come from the hi.ai page on this computer, so it was refused."));
    }
    Ok(())
}

/// a desktop notice that a card waits for the person
/// shortcut: Linux only (notify-send); macOS and Windows come with the window for every system (S65)
fn notice(c: &Card, exe: Option<String>) {
    if cfg!(test) || c.agent.starts_with("shell/") {
        return;
    }
    let who = exe.filter(|e| !e.is_empty()).unwrap_or_else(|| c.agent.trim_start_matches("cli/").split('/').next().unwrap_or_default().to_string());
    let place = c.folder.as_deref().and_then(|f| f.rsplit(['/', '\\']).find(|s| !s.is_empty())).map(|f| format!("in {f}")).unwrap_or_default();
    // a thread waits for it, so no finished notice process is left behind
    std::thread::spawn(move || {
        let _ = std::process::Command::new("notify-send")
            .args(["-a", "hi.ai", &format!("{who} waits for you"), &place])
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status();
    });
}

/// once a second: a card whose agent went quiet after working waits for the person; typing or new work clears it
pub async fn watch_waits(board: Arc<Board>) {
    let mut every = tokio::time::interval(Duration::from_secs(1));
    loop {
        every.tick().await;
        let terms: Vec<(String, Arc<Term>)> = board.terms.lock().unwrap().iter().map(|(k, v)| (k.clone(), v.clone())).collect();
        let cards = board.cards();
        for (id, t) in terms {
            if t.exit_code().is_some() {
                continue;
            }
            let Some(waits) = t.waits() else { continue };
            // the setup page's install terminals are not cards; an agent whose hooks report needs no guess
            if cards.iter().any(|c| c.id == id && !c.hooked && c.idle != waits) {
                board.ask(&id, &[], false, Some(waits), "quiet");
            }
        }
    }
}

/// a file the card's agent named in its output (path:line), read only from inside the card's worktree or folder
pub async fn file_view(State(app): State<Arc<App>>, Path(id): Path<String>, Query(q): Query<HashMap<String, String>>, headers: HeaderMap) -> Response {
    if let Err(r) = guard_read(&app, &headers) {
        return r.into_response();
    }
    let Some(card) = app.board.cards().into_iter().find(|c| c.id == id) else {
        return fail(StatusCode::NOT_FOUND, "No such card.").into_response();
    };
    let Some(root) = card.worktree.or(card.folder) else {
        return fail(StatusCode::BAD_REQUEST, "This terminal has no folder.").into_response();
    };
    let rel = q.get("path").cloned().unwrap_or_default();
    match read_inside(std::path::Path::new(&root), &rel) {
        Ok(text) => Json(json!({"path": rel, "text": text})).into_response(),
        Err(e) => fail(StatusCode::NOT_FOUND, e).into_response(),
    }
}

/// a file name that may hold keys: .env files, ssh keys, certificates
fn secret_name(path: &str) -> bool {
    let name = path.rsplit(['/', '\\']).next().unwrap_or_default().to_lowercase();
    name.starts_with(".env") || name.starts_with("id_") || ["pem", "key", "p12", "pfx"].iter().any(|e| name.ends_with(&format!(".{e}")))
}

/// one changed file before and after, for the side by side view: the base and the branch, or for a session the last
/// commit and the folder
pub async fn diff_file(State(app): State<Arc<App>>, Path(id): Path<String>, Query(q): Query<HashMap<String, String>>, headers: HeaderMap) -> Response {
    if let Err(r) = guard_read(&app, &headers) {
        return r.into_response();
    }
    let Some(c) = app.board.cards().into_iter().find(|c| c.id == id) else {
        return fail(StatusCode::NOT_FOUND, "No such card.").into_response();
    };
    let path = q.get("path").cloned().unwrap_or_default();
    if path.is_empty() || path.starts_with('/') || path.split('/').any(|s| s == "..") || path.contains('\0') {
        return fail(StatusCode::BAD_REQUEST, "Give a path inside the project.").into_response();
    }
    if secret_name(&path) {
        return fail(StatusCode::FORBIDDEN, format!("{path} may hold keys, so hi.ai does not show it.")).into_response();
    }
    // a file missing on one side is empty there: it was added or removed
    let show = |dir: &str, rev: &str, p: &str| work::git(std::path::Path::new(dir), &["show", &format!("{rev}:{p}")]).unwrap_or_default();
    let r = tokio::task::spawn_blocking(move || match (&c.repo, &c.base, &c.branch, &c.folder) {
        (Some(repo), Some(base), Some(br), _) => Ok((show(repo, base, &path), show(repo, br, &path))),
        (_, _, _, Some(f)) => Ok((show(f, "HEAD", &path), read_inside(std::path::Path::new(f), &path).unwrap_or_default())),
        _ => Err("This card has no folder.".to_string()),
    })
    .await;
    match r {
        Ok(Ok((old, new))) if old.len() + new.len() > 4_000_000 => fail(StatusCode::PAYLOAD_TOO_LARGE, "This file is too big to show side by side; the full diff has it.").into_response(),
        Ok(Ok((old, new))) => Json(json!({"old": old, "new": new})).into_response(),
        Ok(Err(e)) => fail(StatusCode::BAD_REQUEST, e).into_response(),
        Err(e) => fail(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    }
}

fn read_inside(root: &std::path::Path, rel: &str) -> Result<String, String> {
    let root = root.canonicalize().map_err(|_| "The folder of this terminal is gone.".to_string())?;
    // an absolute path replaces the root in join; the check below still keeps it inside
    let p = root.join(rel).canonicalize().map_err(|_| format!("{rel} is not in {}.", root.display()))?;
    if !p.starts_with(&root) {
        return Err(format!("{rel} is outside the folder of this terminal."));
    }
    if secret_name(&p.to_string_lossy()) {
        return Err(format!("{rel} may hold keys, so hi.ai does not show it."));
    }
    let meta = fs::metadata(&p).map_err(|e| e.to_string())?;
    if !meta.is_file() || meta.len() > 2_000_000 {
        return Err(format!("{rel} is not a file up to 2 MB."));
    }
    String::from_utf8(fs::read(&p).map_err(|e| e.to_string())?).map_err(|_| format!("{rel} is not text."))
}

/// S64: the variables that put a pane on one of Setup's model servers. Claude Code gets its own (the Messages API at
/// the server's root, the key as a bearer token, the model for its main and its small jobs) and loses the person's
/// Anthropic key and cloud switches; any other agent gets the OpenAI ones. The key comes from the keyring or its
/// file, never from the page.
// shortcut: only Claude Code's variables are checked against a real agent; others read OPENAI_* in their own ways
pub(crate) fn model_env(cfg: &agent::Config, key: &str, claude: bool, relay: &str) -> Result<Vec<(&'static str, String)>, String> {
    let spec = cfg.resolve(key)?;
    let arg = |f: &str| flag(&spec.command, f);
    let base = arg("--endpoint").filter(|_| spec.command.get(1).is_some_and(|a| a == "ask")).ok_or_else(|| format!("{key} is not one of Setup's model servers."))?;
    let id = arg("--model").unwrap_or_default();
    let token = match arg("--key-in").or_else(|| arg("--key-file")) {
        Some(at) => crate::keys::read(&at)?,
        None => "local".to_string(),
    };
    Ok(if claude {
        // through hi.ai's relay, which makes Claude Code's requests fit local models' chat templates
        let server = key.split('/').next().unwrap_or_default();
        // Claude Code does not know a local model's window and assumes a large one, so it would compact too late; it also
        // keeps 32,000 tokens for the answer, which ate a 32k window whole: it compacted before the first answer (14 Nov)
        let root = base.trim_end_matches('/').trim_end_matches("/v1");
        // on an unknown window Claude Code assumes 1M tokens and compacts far too late: it does not start in silence
        let unknown = "Claude Code does not start on an unknown window: it would assume 1M tokens and compact far too late.";
        let (window, list) = server_window(root, &id, &token, WINDOW_WAIT);
        let window = match window {
            Window::Known(n) if n < CLAUDE_MIN_WINDOW => {
                return Err(format!(
                    "{key} runs with a window of {} tokens. Claude Code needs at least {}: its own instructions and tools take about 12,000, and it would compact before its first answer. Start the server with a larger context (llama.cpp: -c 32768 or more), or open this model in another agent.",
                    crate::budget::thousands(n),
                    crate::budget::thousands(CLAUDE_MIN_WINDOW)
                ))
            }
            Window::Known(n) => Some(n),
            Window::Down => return Err(format!("{key} does not answer at {root}. Start the server, or check its address in Setup.")),
            Window::Silent => return Err(format!("{key} did not give its window within {} s (hi.ai asks {root}/props). {unknown}{list}", WINDOW_WAIT.as_secs())),
            Window::Refused(code, words) => return Err(format!("{key} refused the request that loads its model ({code}: {words}).{list} {unknown}")),
            Window::Asleep => return Err(format!("{key} has not loaded its model yet: hi.ai asked it to and waited {} s. Wait a moment and open the terminal again.{list} {unknown}", WINDOW_WAIT.as_secs())),
            Window::Unsaid if root.starts_with("http://") => return Err(format!("{key} does not report its window (hi.ai reads it from a llama.cpp server's /props).{list} {unknown} Run the model with llama.cpp, or open it in another agent.")),
            // shortcut: an https server is a cloud service hi.ai does not ask; Claude Code keeps its own guess there
            Window::Unsaid => None,
        };
        window
            .into_iter()
            .flat_map(|n| [("CLAUDE_CODE_MAX_CONTEXT_TOKENS", n.to_string()), ("CLAUDE_CODE_MAX_OUTPUT_TOKENS", (n / 4).min(32_000).to_string())])
            .chain([
                ("ANTHROPIC_BASE_URL", format!("{relay}/{server}")),
                ("ANTHROPIC_AUTH_TOKEN", token),
                ("ANTHROPIC_MODEL", id.clone()),
                ("ANTHROPIC_DEFAULT_HAIKU_MODEL", id),
                ("ANTHROPIC_API_KEY", String::new()),
                ("CLAUDE_CODE_USE_BEDROCK", String::new()),
                ("CLAUDE_CODE_USE_VERTEX", String::new()),
                // the claude.ai connectors need the claude.ai sign-in for the answers too, so Claude Code keeps them off
                // here and warns that another key "takes precedence"; this switch is its own way to leave them off
                // quietly (it still loads them for a person who set CLAUDE_CODE_I_ACCEPT_CROSS_ORG_DATA_RISK)
                ("ENABLE_CLAUDEAI_MCP_SERVERS", "false".into()),
            ])
            .collect()
    } else {
        vec![("OPENAI_BASE_URL", base), ("OPENAI_API_KEY", token)]
    })
}

/// the value after `f` in a command line
fn flag(cmd: &[String], f: &str) -> Option<String> {
    cmd.iter().position(|a| a == f).and_then(|i| cmd.get(i + 1)).cloned()
}

/// a model server on this computer: its address is a loopback one
// shortcut: a server reached at this computer's network address counts as not local; upgrade when Setup offers one
pub(crate) fn on_this_computer(url: &str) -> bool {
    let host = reqwest::Url::parse(url).ok().and_then(|u| u.host_str().map(|h| h.trim_matches(['[', ']']).to_string()));
    host.is_some_and(|h| h == "localhost" || h.parse::<std::net::IpAddr>().is_ok_and(|ip| ip.is_loopback()))
}

/// the agents hi.ai can put on one of Setup's model servers, each checked with a stand-in server on 14 Nov 2026:
/// Claude Code through its ANTHROPIC_* variables, Hermes through `chat --provider openai -m` and the OPENAI_* ones.
/// Any other agent reads its model from its own settings, so a picked model would only be a label.
fn steers(spec: &agent::Spec) -> bool {
    spec.hooks.as_deref() == Some("claude") || exe_of(&spec.command) == "hermes"
}

/// Hermes takes the profile before its subcommand and the model after `chat` (Hermes Agent 0.23, `hermes chat --help`):
/// the person's pick replaces what the command names. `-q` stays last, since a task follows it.
fn hermes_args(command: &mut Vec<String>, profile: Option<&str>, model: Option<&str>) {
    let drop = |command: &mut Vec<String>, flags: &[&str]| {
        while let Some(i) = command.iter().position(|a| flags.contains(&a.as_str())) {
            command.drain(i..(i + 2).min(command.len()));
        }
    };
    if let Some(p) = profile {
        drop(command, &["-p", "--profile"]);
        command.splice(1..1, ["-p".to_string(), p.to_string()]);
    }
    if let Some(id) = model {
        drop(command, &["-m", "--model", "--provider"]);
        let at = match command.iter().position(|a| a == "chat") {
            Some(i) => i + 1,
            None => {
                command.push("chat".into());
                command.len()
            }
        };
        // shortcut: "openai" with OPENAI_BASE_URL set is Hermes's plain custom endpoint, unless the person's config.yaml
        // defines a provider named openai; the pane head then shows the model Hermes reports, upgrade if that happens
        let mut add = vec!["--provider".to_string(), "openai".to_string()];
        if !id.is_empty() {
            add.extend(["-m".to_string(), id.to_string()]);
        }
        command.splice(at..at, add);
    }
}

/// measured with Claude Code 2.1.325 and a quarter of the window for answers: 32,768 leaves about 6,000 tokens of
/// conversation before it compacts, 24,576 under 2,000, and 20,480 compacts at once
const CLAUDE_MIN_WINDOW: u64 = 32_768;

/// an on-demand server (llama.cpp behind a gate) loads its model on the first request: 10 to 20 s on this computer
const WINDOW_WAIT: Duration = Duration::from_secs(if cfg!(test) { 3 } else { 40 });

#[derive(Debug)]
enum Window {
    Known(u64),
    /// answered without a window, or not asked (https)
    Unsaid,
    /// no request got any answer
    Down,
    /// answered, but no window within WINDOW_WAIT
    Silent,
    /// the request that loads the model came back with a 4xx: its status and the server's own words
    Refused(u16, String),
    /// still says its model is not loaded after a request to load it and the whole wait
    Asleep,
}

/// one plain-http request (HTTP/1.0, so the server closes when it has answered): the status and the body, or None
/// when no answer came before `until`
fn http(root: &str, method: &str, path: &str, token: &str, body: &str, until: std::time::Instant) -> Option<(u16, String)> {
    use std::{
        io::{Read, Write},
        net::{TcpStream, ToSocketAddrs},
    };
    let rest = root.strip_prefix("http://")?;
    let (host, prefix) = rest.split_once('/').map_or((rest, ""), |(h, p)| (h, p));
    let at = if host.contains(':') { host.to_string() } else { format!("{host}:80") };
    let left = until.checked_duration_since(std::time::Instant::now()).filter(|d| !d.is_zero())?;
    let mut s = TcpStream::connect_timeout(&at.to_socket_addrs().ok()?.next()?, left.min(Duration::from_secs(1))).ok()?;
    s.set_read_timeout(Some(left)).ok()?;
    let path = if prefix.is_empty() { path.to_string() } else { format!("{prefix}/{path}") };
    let head = format!(
        "{method} /{path} HTTP/1.0\r\nHost: {host}\r\nAuthorization: Bearer {token}\r\nx-api-key: {token}\r\nanthropic-version: 2023-06-01\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n",
        body.len()
    );
    s.write_all(format!("{head}{body}").as_bytes()).ok()?;
    let mut out = String::new();
    s.read_to_string(&mut out).ok()?;
    let code = out.split_whitespace().nth(1)?.parse().ok()?;
    Some((code, out.split_once("\r\n\r\n").map_or("", |b| b.1).to_string()))
}

/// the context window a model server runs `model` with, and a note when its model list does not name `model`.
/// llama.cpp's /props first: its n_ctx is the window it really runs with. A gate whose list names several models,
/// the picked one among them, answers /props for whichever it has loaded, and its list gives the window before it is
/// split into slots, so there the picked model is asked for by name first and /props read after. Then the model list: context_length
/// (OpenRouter's form, also on-demand gates) or vLLM's max_model_len; llama.cpp's own meta.n_ctx_train there is the
/// length the model was trained on, not its window, so it is not read. A server that loads its model on demand says
/// its window only once the model runs: the pane's own first request (Claude Code's /v1/messages, relayed unchanged)
/// with one token wakes it, then /props is asked each second until the wait is over.
// shortcut: plain http only; Ollama and LM Studio report it elsewhere, add them when someone uses them
fn server_window(root: &str, model: &str, token: &str, wait: Duration) -> (Window, String) {
    if !root.starts_with("http://") {
        return (Window::Unsaid, String::new());
    }
    let until = std::time::Instant::now() + wait;
    let json_of = |a: &Option<(u16, String)>| a.as_ref().filter(|(c, _)| *c < 500).and_then(|(_, b)| serde_json::from_str::<Value>(b).ok());
    let n_ctx = |a: &Option<(u16, String)>| json_of(a).and_then(|v| v["default_generation_settings"]["n_ctx"].as_u64()).filter(|n| *n > 0);
    let listed = http(root, "GET", "v1/models", token, "", until);
    let ids: Vec<String> = json_of(&listed).and_then(|v| v["data"].as_array().map(|a| a.iter().filter_map(|m| m["id"].as_str().map(String::from)).collect())).unwrap_or_default();
    let several = ids.len() > 1 && ids.iter().any(|i| i == model);
    let first = if several { None } else { http(root, "GET", "props", token, "", until) };
    if let Some(n) = n_ctx(&first) {
        return (Window::Known(n), String::new());
    }
    // a llama.cpp server serves its one model under any name; a gate with several picks by name
    let list = if ids.is_empty() || ids.iter().any(|i| i == model) { String::new() } else { format!(" Its model list has {}, not {model}.", ids.join(", ")) };
    let entry = json_of(&listed).and_then(|v| v["data"].as_array()?.iter().find(|m| m["id"] == model).cloned());
    if let Some(n) = entry.filter(|_| !several).and_then(|m| m["context_length"].as_u64().or(m["max_model_len"].as_u64())).filter(|n| *n > 0) {
        return (Window::Known(n), list);
    }
    let wake = json!({"model": model, "max_tokens": 1, "messages": [{"role": "user", "content": "hi"}]}).to_string();
    // a gate with several models switches on an OpenAI chat request that names one; a Messages request (Claude Code's
    // form) goes to whatever it has loaded
    let woke = http(root, "POST", if several { "v1/chat/completions" } else { "v1/messages" }, token, &wake, until);
    // a 4xx is a refusal; a 5xx is what llama.cpp answers while it loads ("Loading model"), so the wait goes on
    if let Some((code, body)) = woke.as_ref().filter(|(c, _)| (400..500).contains(c)) {
        let v = serde_json::from_str::<Value>(body).unwrap_or_default();
        let said = [&v["error"]["message"], &v["error"], &v["message"]].into_iter().find_map(|w| w.as_str().map(String::from)).unwrap_or_else(|| body.trim().to_string());
        let said: String = said.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(300).collect();
        return (Window::Refused(*code, if said.is_empty() { "no reason given".into() } else { said }), list);
    }
    if first.is_none() && listed.is_none() && woke.is_none() {
        return (Window::Down, list);
    }
    let mut last = first;
    loop {
        let now = http(root, "GET", "props", token, "", until);
        if let Some(n) = n_ctx(&now) {
            return (Window::Known(n), list);
        }
        if now.is_some() {
            last = now;
        }
        if std::time::Instant::now() + Duration::from_secs(1) >= until {
            break;
        }
        std::thread::sleep(Duration::from_secs(1));
    }
    let window = match json_of(&last) {
        Some(v) if v["loaded"] == false => Window::Asleep,
        Some(_) => Window::Unsaid,
        None => Window::Silent,
    };
    (window, list)
}

/// the root a model server's API paths hang from: its address without the trailing /v1
fn server_root(cfg: &agent::Config, name: &str) -> Option<String> {
    let a = cfg.agents.iter().find(|a| a.name == name && a.command.get(1).is_some_and(|c| c == "ask"))?;
    let base = a.command.iter().position(|c| c == "--endpoint").and_then(|i| a.command.get(i + 1))?;
    Some(base.trim_end_matches('/').trim_end_matches("/v1").to_string())
}

/// Claude Code puts its environment in a system message after the first turn. Many local models' chat templates
/// (Qwen's among them) refuse every system message but the first, and Claude Code then retries for ever. This moves
/// them, in order, to the end of the leading system prompt; true when it moved any.
fn fold_system(v: &mut Value) -> bool {
    let Some(msgs) = v.get_mut("messages").and_then(Value::as_array_mut) else { return false };
    let mut moved = vec![];
    msgs.retain(|m| {
        let sys = m["role"] == "system";
        if sys {
            moved.push(m["content"].clone());
        }
        !sys
    });
    if moved.is_empty() {
        return false;
    }
    let mut sys = match v.get("system") {
        Some(Value::String(s)) => vec![json!({"type": "text", "text": s})],
        Some(Value::Array(a)) => a.clone(),
        _ => vec![],
    };
    for c in moved {
        match c {
            Value::String(s) => sys.push(json!({"type": "text", "text": s})),
            Value::Array(a) => sys.extend(a.into_iter().filter(|b| b["type"] == "text")),
            _ => {}
        }
    }
    v["system"] = Value::Array(sys);
    true
}

/// S64: a claude pane on one of Setup's model servers talks to it through here. The request goes on unchanged but
/// for fold_system; the answer streams back as it comes. Only for agents in hi.ai's terminals: the address holds the
/// pane's own secret, like its hooks' address.
pub async fn relay(State(app): State<Arc<App>>, Path((tok, name, rest)): Path<(String, String, String)>, RawQuery(q): RawQuery, method: Method, headers: HeaderMap, body: Body) -> Response {
    if !app.board.tokens.lock().unwrap().values().any(|t| crate::phone::same(t, &tok)) {
        return fail(StatusCode::FORBIDDEN, "Only an agent in a hi.ai terminal uses this.").into_response();
    }
    let Some(root) = agent::Config::load(&app.files.config).ok().and_then(|c| server_root(&c, &name)) else {
        return fail(StatusCode::NOT_FOUND, format!("Setup has no model server '{name}'.")).into_response();
    };
    let Ok(mut bytes) = axum::body::to_bytes(body, 64 << 20).await else {
        return fail(StatusCode::PAYLOAD_TOO_LARGE, "The request is larger than 64 MB.").into_response();
    };
    if let Ok(mut v) = serde_json::from_slice::<Value>(&bytes) {
        if fold_system(&mut v) {
            bytes = serde_json::to_vec(&v).unwrap_or_default().into();
        }
    }
    let url = format!("{root}/{rest}{}", q.map(|q| format!("?{q}")).unwrap_or_default());
    let mut req = relay_client().request(method, url).body(bytes);
    let hop = [header::HOST, header::CONTENT_LENGTH, header::CONNECTION, header::TRANSFER_ENCODING];
    for (k, v) in headers.iter().filter(|(k, _)| !hop.contains(k)) {
        req = req.header(k, v);
    }
    let r = match req.send().await {
        Ok(r) => r,
        Err(e) => return fail(StatusCode::BAD_GATEWAY, format!("The model server {name} at {root} does not answer: {e}")).into_response(),
    };
    let mut out = Response::builder().status(r.status().as_u16());
    for (k, v) in r.headers().iter().filter(|(k, _)| !hop.contains(k)) {
        out = out.header(k, v);
    }
    // the answer streams through as it comes; a broken stream ends with the error, so the agent sees it
    let chunks = futures_util::stream::unfold(Some(r), |r| async move {
        let mut r = r?;
        match r.chunk().await {
            Ok(Some(c)) => Some((Ok(c), Some(r))),
            Ok(None) => None,
            Err(e) => Some((Err(e), None)),
        }
    });
    out.body(Body::from_stream(chunks)).unwrap_or_else(|e| fail(StatusCode::BAD_GATEWAY, e.to_string()).into_response())
}

fn relay_client() -> &'static reqwest::Client {
    static C: std::sync::OnceLock<reqwest::Client> = std::sync::OnceLock::new();
    // no overall timeout: an answer may stream for minutes; a server that is not there fails at connect
    C.get_or_init(|| reqwest::Client::builder().connect_timeout(std::time::Duration::from_secs(10)).build().unwrap_or_default())
}

/// the program's own name, which the person knows: "claude", "agy", "hermes"
fn exe_of(cmd: &[String]) -> String {
    cmd.first().map(|c| c.rsplit(['/', '\\']).next().unwrap_or(c).to_string()).unwrap_or_default()
}

pub async fn state(State(app): State<Arc<App>>, watch: Option<axum::Extension<crate::phone::WatchOnly>>) -> Response {
    let cfg = match agent::Config::load(&app.files.config) {
        Ok(c) => c,
        Err(e) => return fail(StatusCode::INTERNAL_SERVER_ERROR, e).into_response(),
    };
    let mut agents = vec![];
    for a in &cfg.agents {
        for m in &a.models {
            let key = format!("{}/{}", a.name, m.name);
            let spec = cfg.resolve_interactive(&key);
            let steer = spec.as_ref().is_ok_and(steers);
            agents.push(json!({"key": key, "ok": spec.is_ok(), "why": spec.err(), "exe": exe_of(a.interactive.as_deref().unwrap_or(&a.command)), "steer": steer}));
        }
    }
    // installed agents from hi.ai's directory that agents.json does not cover yet
    let path = std::env::var_os("PATH").unwrap_or_default();
    for c in crate::catalog::all() {
        let covered = agents.iter().any(|a| a["exe"] == c.bin);
        if !covered && c.group != crate::catalog::Group::Shell && crate::setup::on_path(c.bin, &path).is_some() {
            let key = format!("cli/{}", c.bin);
            let steer = cfg.resolve_interactive(&key).is_ok_and(|s| steers(&s));
            agents.push(json!({"key": key, "ok": true, "why": null, "exe": c.bin, "name": c.name, "steer": steer}));
        }
    }
    if cfg.agent("shell").is_none() {
        let sh = cfg.resolve_interactive(agent::SHELL).map(|s| s.command).unwrap_or_default();
        agents.push(json!({"key": agent::SHELL, "ok": true, "why": null, "exe": exe_of(&sh)}));
    }
    // S64: Setup's model servers, for a pane's model picker: the model id the server gets, and whether it runs here
    let models: Vec<Value> = cfg
        .agents
        .iter()
        .filter(|a| a.command.get(1).is_some_and(|c| c == "ask"))
        .filter_map(|a| flag(&a.command, "--endpoint").map(|base| (a, on_this_computer(&base))))
        .flat_map(|(a, local)| a.models.iter().map(move |m| json!({"key": format!("{}/{}", a.name, m.name), "id": m.id.as_deref().unwrap_or(&m.name), "local": local})))
        .collect();
    let proj_store = projects::load(&projects::path());
    let raw_cards = app.board.cards();
    // read each active worktree's real HEAD so the board spots commits made since the last check
    // shortcut: one git rev-parse per card per poll; cache the head when a board has dozens of cards
    let dirs: Vec<(String, String)> = raw_cards.iter().filter_map(|c| c.worktree.as_ref().filter(|w| FsPath::new(w).is_dir()).map(|w| (c.id.clone(), w.clone()))).collect();
    let heads: HashMap<String, String> = if dirs.is_empty() {
        HashMap::new()
    } else {
        tokio::task::spawn_blocking(move || dirs.into_iter().filter_map(|(id, w)| work::head(FsPath::new(&w)).map(|h| (id, h))).collect()).await.unwrap_or_default()
    };
    let cards: Vec<Value> = raw_cards
        .iter()
        .map(|c| {
            let spec = cfg.resolve_interactive(&c.agent);
            // the model the pane was started with, as far as hi.ai knows it: the picked server's, else its command's
            let (runs, local) = match models.iter().find(|m| c.model.as_deref().is_some_and(|k| m["key"] == k)) {
                Some(m) => (m["id"].clone(), m["local"].clone()),
                None => (json!(spec.as_ref().ok().and_then(|s| flag(&s.command, "--model").or_else(|| flag(&s.command, "-m")))), json!(false)),
            };
            // a Hermes command that names its profile, for a card opened without a pick
            let named = spec.as_ref().ok().filter(|s| exe_of(&s.command) == "hermes").and_then(|s| flag(&s.command, "-p").or_else(|| flag(&s.command, "--profile")));
            let live = app.board.term(&c.id).is_some_and(|t| t.exit_code().is_none());
            let has_term = app.board.term(&c.id).is_some();
            let check_running_command = app.board.check_running_command(&c.id);
            let check_running = check_running_command.is_some();
            let proj = card_project(&proj_store, c);
            let mut v = serde_json::to_value(c).unwrap_or(Value::Null);
            if let Some(h) = heads.get(&c.id) {
                v["head"] = json!(h);
            }
            v["why_not"] = json!(spec.err());
            v["live"] = json!(live);
            v["has_term"] = json!(has_term);
            v["check_running"] = json!(check_running);
            if let Some(cmd) = check_running_command {
                v["check_running_command"] = json!(cmd);
            }
            v["round_limit"] = json!(ROUND_LIMIT);
            if let Some(p) = proj {
                v["project_id"] = json!(p.id);
                v["project_name"] = json!(p.name);
                v["check_command"] = json!(p.check_command);
            }
            (v["runs"], v["local"]) = (runs, local);
            if c.profile.is_none() && named.is_some() {
                v["profile"] = json!(named);
            }
            v
        })
        .collect();
    // Hermes's profiles, for a picker next to the model's when there are several
    let (profiles, sticky) = match agents.iter().any(|a| a["exe"] == "hermes") {
        true => session::hermes_profiles(&session::hermes_root()),
        false => (vec![], String::new()),
    };
    Json(json!({"cards": cards, "agents": agents, "models": models, "config": app.files.config.display().to_string(),
        "profiles": if profiles.len() > 1 { profiles } else { vec![] }, "sticky_profile": sticky,
        "terminals": term::is_loopback(&app.board.addr), "read_only": watch.is_some(), "notice": app.board.notice}))
    .into_response()
}

#[derive(Deserialize)]
pub struct NewReq {
    #[serde(default)]
    task: String,
    agent: String,
    folder: Option<String>,
    /// open a terminal to work in, with no task
    #[serde(default)]
    session: bool,
    /// S64: run on one of Setup's model servers, "server/model"
    #[serde(default)]
    model: Option<String>,
    /// a Hermes profile, one `hermes profile list` shows
    #[serde(default)]
    profile: Option<String>,
}

pub async fn new_card(State(app): State<Arc<App>>, headers: HeaderMap, Json(req): Json<NewReq>) -> Response {
    if let Err(r) = guard(&app, &headers) {
        return r.into_response();
    }
    let task = req.task.trim();
    if (task.is_empty() && !req.session) || task.chars().count() > MAX_TASK_CHARS {
        return fail(StatusCode::BAD_REQUEST, format!("The task must be 1 to {MAX_TASK_CHARS} characters.")).into_response();
    }
    let cfg = match agent::Config::load(&app.files.config) {
        Ok(c) => c,
        Err(e) => return fail(StatusCode::INTERNAL_SERVER_ERROR, e).into_response(),
    };
    // an agent without a terminal command is allowed: the card says why it cannot start
    if let Err(e) = cfg.resolve(&req.agent).or_else(|e| cfg.resolve_interactive(&req.agent).map_err(|_| e)) {
        return fail(StatusCode::BAD_REQUEST, e).into_response();
    }
    let folder = req.folder.map(|f| f.trim().to_string()).filter(|f| !f.is_empty());
    if let Some(f) = &folder {
        if !std::path::Path::new(f).is_dir() {
            return fail(StatusCode::BAD_REQUEST, format!("The folder '{f}' does not exist.")).into_response();
        }
    }
    let model = req.model.map(|m| m.trim().to_string()).filter(|m| !m.is_empty());
    let spec = cfg.resolve_interactive(&req.agent).ok();
    let exe = spec.as_ref().map_or(req.agent.clone(), |s| exe_of(&s.command));
    if let Some(m) = &model {
        if !spec.as_ref().is_some_and(steers) {
            return fail(StatusCode::BAD_REQUEST, format!("{exe} reads its model from its own settings, so hi.ai cannot put it on a model server. Open it on its own sign-in.")).into_response();
        }
        let claude = spec.as_ref().is_some_and(|s| s.hooks.as_deref() == Some("claude"));
        if let Err(e) = model_env(&cfg, m, claude, "") {
            return fail(StatusCode::BAD_REQUEST, e).into_response();
        }
    }
    let profile = req.profile.map(|p| p.trim().to_string()).filter(|p| !p.is_empty());
    if let Some(p) = &profile {
        if exe != "hermes" || !session::hermes_profiles(&session::hermes_root()).0.contains(p) {
            return fail(StatusCode::BAD_REQUEST, format!("Hermes has no profile '{p}'.")).into_response();
        }
    }
    let mut card = app.board.add(task, &req.agent, folder, req.session);
    if model.is_some() || profile.is_some() {
        app.board.edit(|cards| {
            for c in cards.iter_mut().filter(|c| c.id == card.id) {
                (c.model, c.profile) = (model.clone(), profile.clone());
            }
        });
        (card.model, card.profile) = (model, profile);
    }
    // a session opens at once: that is what the person clicked for
    if req.session {
        if let Err((code, e)) = start(&app, &card.id) {
            return (code, e).into_response();
        }
    }
    Json(card).into_response()
}

#[derive(Deserialize)]
pub struct MoveReq {
    column: Column,
}

pub async fn move_card(State(app): State<Arc<App>>, Path(id): Path<String>, headers: HeaderMap, Json(req): Json<MoveReq>) -> Response {
    if let Err(r) = guard(&app, &headers) {
        return r.into_response();
    }
    if req.column == Column::Running {
        return fail(StatusCode::BAD_REQUEST, "A card gets to Running only with Start.").into_response();
    }
    let r = app.board.edit(|cards| match cards.iter_mut().find(|c| c.id == id) {
        None => Err(fail(StatusCode::NOT_FOUND, "No such card.")),
        Some(c) if c.column == Column::Running => Err(fail(StatusCode::CONFLICT, "Stop the card first.")),
        Some(c) => {
            c.column = req.column;
            Ok(())
        }
    });
    r.map_or_else(|e| e.into_response(), |_| StatusCode::NO_CONTENT.into_response())
}

pub async fn delete_card(State(app): State<Arc<App>>, Path(id): Path<String>, Query(q): Query<HashMap<String, String>>, headers: HeaderMap) -> Response {
    if let Err(r) = guard(&app, &headers) {
        return r.into_response();
    }
    let Some(card) = app.board.cards().into_iter().find(|c| c.id == id) else { return fail(StatusCode::NOT_FOUND, "No such card.").into_response() };
    if card.column == Column::Running {
        return fail(StatusCode::CONFLICT, "Stop the card first.").into_response();
    }
    if app.board.check_running(&id) {
        return fail(StatusCode::CONFLICT, "Stop the card's check first.").into_response();
    }
    if let (Some(repo), Some(branch), Some(path)) = (&card.repo, &card.branch, &card.worktree) {
        let lose = !work::merged(repo, branch) || work::worktree_dirty(path);
        if lose && !q.contains_key("force") {
            return (StatusCode::CONFLICT, Json(json!({"error": "This card has work that is not merged. Removing it deletes that work.", "unmerged": true}))).into_response();
        }
        // a card must stay removable even when its branch is already gone
        let _ = work::drop_tree(repo, path, branch, lose);
    }
    app.board.edit(|cards| cards.retain(|c| c.id != id));
    app.board.terms.lock().unwrap().remove(&id);
    app.board.tokens.lock().unwrap().remove(&id);
    StatusCode::NO_CONTENT.into_response()
}

/// what the agent changed, against the commit its worktree started from
pub async fn diff(State(app): State<Arc<App>>, Path(id): Path<String>) -> Response {
    if !term::is_loopback(&app.board.addr) {
        return fail(StatusCode::FORBIDDEN, "Terminals only run when hi.ai listens on this computer alone.").into_response();
    }
    let Some(c) = app.board.cards().into_iter().find(|c| c.id == id) else { return fail(StatusCode::NOT_FOUND, "No such card.").into_response() };
    let (Some(repo), Some(base), Some(branch)) = (c.repo, c.base, c.branch) else { return fail(StatusCode::NOT_FOUND, "This card has no branch.").into_response() };
    match tokio::task::spawn_blocking(move || work::diff(&repo, &base, &branch)).await {
        Ok(Ok(d)) => {
            let files: Vec<Value> = d.files.iter().map(|f| json!({"path": f.path, "add": f.add, "del": f.del})).collect();
            Json(json!({"files": files, "diff": d.text, "truncated": d.truncated})).into_response()
        }
        Ok(Err(e)) => fail(StatusCode::INTERNAL_SERVER_ERROR, e).into_response(),
        Err(e) => fail(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    }
}

#[derive(Deserialize, Default)]
struct MergeReq {
    #[serde(default)]
    confirm: bool,
}

enum MergeOutcome {
    Merged,
    NeedConfirm(String),
    Refused(StatusCode, String),
    Failed(StatusCode, String),
}

fn merge_confirm_reason(ck: &CheckResult, head_now: Option<&str>) -> Option<String> {
    let moved = matches!((&ck.commit, head_now), (Some(c), Some(h)) if c != h);
    if !ck.ok {
        let base = if ck.stopped {
            "The last check was stopped"
        } else if ck.timed_out {
            "The last check timed out"
        } else {
            "The last check failed"
        };
        return Some(if moved { format!("{base}, and the branch moved since then.") } else { format!("{base}.") });
    }
    match (&ck.commit, head_now) {
        (Some(c), Some(h)) if c == h => None,
        (Some(_), Some(_)) => Some("The branch moved since the last check.".into()),
        (None, Some(_)) => Some("The commit of the last check is not known.".into()),
        (_, None) => Some("The current commit of the branch could not be read.".into()),
    }
}

/// merges the card's branch into the person's checkout, then removes the worktree and the branch
pub async fn merge_card(State(app): State<Arc<App>>, Path(id): Path<String>, headers: HeaderMap, body: axum::body::Bytes) -> Response {
    if let Err(r) = guard(&app, &headers) {
        return r.into_response();
    }
    let confirm = !body.is_empty() && serde_json::from_slice::<MergeReq>(&body).is_ok_and(|r| r.confirm);
    merge_card_with(&app, &id, &projects::path(), confirm).await
}

const POISONED_GIT_LOCK: &str = "The board's lock was damaged by an earlier failure. Restart hi.ai, then try again.";

pub(crate) async fn merge_card_with(app: &Arc<App>, id: &str, projects_path: &FsPath, confirm: bool) -> Response {
    let b = app.board.clone();
    let card_id = id.to_string();
    let projects_path = projects_path.to_path_buf();
    let r = tokio::task::spawn_blocking(move || {
        let Ok(_one) = b.git_lock.lock() else {
            return MergeOutcome::Refused(StatusCode::INTERNAL_SERVER_ERROR, POISONED_GIT_LOCK.into());
        };
        let Some(c) = b.cards().into_iter().find(|c| c.id == card_id) else {
            return MergeOutcome::Refused(StatusCode::NOT_FOUND, "No such card.".into());
        };
        if c.column != Column::Review {
            return MergeOutcome::Refused(StatusCode::CONFLICT, "Only a card in Review can be merged.".into());
        }
        if b.check_running(&card_id) {
            return MergeOutcome::Refused(StatusCode::CONFLICT, "Stop the card's check first.".into());
        }
        let (Some(repo), Some(branch), Some(path)) = (c.repo.clone(), c.branch.clone(), c.worktree.clone()) else {
            return MergeOutcome::Refused(StatusCode::BAD_REQUEST, "This card has no branch to merge.".into());
        };
        if work::worktree_dirty(&path) {
            return MergeOutcome::Failed(StatusCode::CONFLICT, "The agent's work is not saved as a commit yet, so it cannot be merged.".into());
        }
        if !confirm {
            if let Some(ck) = &c.check {
                let head_now = work::head(FsPath::new(&path));
                if let Some(reason) = merge_confirm_reason(ck, head_now.as_deref()) {
                    return MergeOutcome::NeedConfirm(reason);
                }
            } else {
                let store = projects::load(&projects_path);
                if card_project(&store, &c).is_some_and(|p| !p.check_command.trim().is_empty()) {
                    return MergeOutcome::NeedConfirm("No check ran on this card.".into());
                }
            }
        }
        match work::merge(&repo, &branch) {
            Ok(()) => match work::drop_tree(&repo, &path, &branch, false) {
                Ok(()) => {
                    b.edit(|cards| {
                        for c in cards.iter_mut().filter(|c| c.id == card_id) {
                            (c.column, c.worktree, c.branch, c.note) = (Column::Done, None, None, Some("Merged into your checkout.".into()));
                        }
                    });
                    MergeOutcome::Merged
                }
                Err(e) => MergeOutcome::Failed(StatusCode::INTERNAL_SERVER_ERROR, format!("Merged, but the cleanup failed: {e}")),
            },
            Err(work::MergeErr::Dirty) => MergeOutcome::Failed(StatusCode::CONFLICT, "Your checkout has uncommitted changes. Commit or stash them, then merge again.".into()),
            Err(work::MergeErr::Conflict(f)) => MergeOutcome::Failed(StatusCode::CONFLICT, format!("The merge was stopped and undone. These files clash with your checkout: {}.", f.join(", "))),
            Err(work::MergeErr::Other(e)) => MergeOutcome::Failed(StatusCode::INTERNAL_SERVER_ERROR, e),
        }
    })
    .await;
    match r {
        Ok(MergeOutcome::Merged) => StatusCode::NO_CONTENT.into_response(),
        Ok(MergeOutcome::NeedConfirm(reason)) => (StatusCode::CONFLICT, Json(json!({"error": reason, "needs_confirm": true}))).into_response(),
        Ok(MergeOutcome::Refused(code, msg)) => fail(code, msg).into_response(),
        Ok(MergeOutcome::Failed(code, msg)) => {
            app.board.edit(|cards| cards.iter_mut().filter(|c| c.id == id).for_each(|c| c.note = Some(msg.clone())));
            fail(code, msg).into_response()
        }
        Err(e) => fail(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    }
}

/// an agent's hook posts here; the secret in the address stands in for the Origin check
pub async fn hook(State(app): State<Arc<App>>, Path(id): Path<String>, Query(q): Query<HashMap<String, String>>, body: String) -> Response {
    let ok = q.get("t").is_some_and(|t| app.board.tokens.lock().unwrap().get(&id) == Some(t));
    if !ok {
        return fail(StatusCode::FORBIDDEN, "Wrong hook address.").into_response();
    }
    let v: Value = serde_json::from_str(&body).unwrap_or(Value::Null);
    let event = v["hook_event_name"].as_str().unwrap_or("");
    if let Some(p) = v["transcript_path"].as_str().and_then(session::allowed) {
        let p = p.display().to_string();
        app.board.edit(|cards| cards.iter_mut().filter(|c| c.id == id && c.transcript.as_deref() != Some(&p)).for_each(|c| c.transcript = Some(p.clone())));
    }
    // a permission prompt or a question waits for the person as much as a finished turn
    let qs = questions_from(&v);
    app.board.ask(&id, &qs, clears(event), Some(event == "Stop" || !qs.is_empty()), "hook");
    StatusCode::NO_CONTENT.into_response()
}

impl Board {
    /// adds the questions an agent opened (once each), after clearing the old ones when the agent went on
    fn ask(&self, id: &str, qs: &[Question], clear: bool, idle: Option<bool>, by: &str) {
        let mut tell = None;
        self.edit(|cards| {
            for c in cards.iter_mut().filter(|c| c.id == id) {
                if clear {
                    c.questions.clear();
                }
                c.hooked |= by == "hook";
                if let Some(i) = idle {
                    if i && !c.idle {
                        tell = Some(c.clone());
                    }
                    c.idle = i;
                    c.wait_by = i.then(|| by.to_string());
                }
                for q in qs {
                    if c.questions.iter().any(|o| o.same(q)) {
                        continue;
                    }
                    let id = format!("q{}", self.next_question.fetch_add(1, Ordering::Relaxed));
                    c.questions.push(Question { id, ..q.clone() });
                }
            }
        });
        if let Some(c) = tell {
            notice(&c, self.term(&c.id).map(|t| t.exe.clone()));
        }
    }
}

// shortcut: Claude Code asks whether to trust a new repo before any hook runs, so the prompt is found by its words in the output; update them when the agent changes its wording
const TRUST_WORDS: &str = "Yes, I trust this folder";
const TRUST_WATCH: Duration = Duration::from_secs(30);

/// the output as plain text: escape sequences out and cursor moves as spaces, so words split by colour codes or column jumps still match
fn plain(b: &[u8]) -> String {
    let s = String::from_utf8_lossy(b);
    let mut out = String::with_capacity(s.len());
    let mut it = s.chars().peekable();
    while let Some(c) = it.next() {
        if c != '\x1b' {
            out.push(c);
            continue;
        }
        // CSI runs to a final byte in @..~, OSC (a title) to BEL or ESC \, ESC ( B and the like are three characters
        match it.next() {
            Some('[') => {
                // a TUI may draw the space between two words as a jump to a column (G) or forward (C)
                if it.find(|c| ('@'..='~').contains(c)).is_some_and(|f| f == 'G' || f == 'C') {
                    out.push(' ');
                }
            }
            Some(']') => {
                while let Some(c) = it.next() {
                    if c == '\x07' || c == '\x1b' {
                        it.next_if_eq(&'\\');
                        break;
                    }
                }
            }
            Some(' '..='/') => {
                it.next();
            }
            _ => {}
        }
    }
    out
}

fn trust_question(folder: &str) -> Question {
    Question {
        id: String::new(),
        kind: "permission".into(),
        tool: "Trust this folder".into(),
        detail: format!("The agent asks once per repo whether it may read, edit and run files in {folder}."),
        // the prompt's cursor starts on "No, exit": down, then Enter (checked on Claude Code 2.1)
        choices: vec![Choice { label: "Yes, trust it".into(), keys: Some("\x1b[B\r".into()) }, Choice { label: "No".into(), keys: Some("\x1b".into()) }],
    }
}

/// turns the folder trust prompt into a question card, so a first card on a new repo does not sit there unseen
async fn watch_trust(b: Arc<Board>, id: String, t: Arc<Term>, folder: String) {
    let (old, mut rx) = t.attach();
    let mut seen = old;
    let end = tokio::time::Instant::now() + TRUST_WATCH;
    loop {
        if plain(&seen).split_whitespace().collect::<Vec<_>>().join(" ").contains(TRUST_WORDS) {
            b.ask(&id, &[trust_question(&folder)], false, None, "");
            return;
        }
        match tokio::time::timeout_at(end, rx.recv()).await {
            Ok(Ok(Some(bytes))) => seen.extend_from_slice(&bytes),
            Ok(Err(tokio::sync::broadcast::error::RecvError::Lagged(_))) => {}
            _ => return,
        }
    }
}

#[derive(Deserialize)]
pub struct AnswerReq {
    /// the id of the question the person saw
    question: String,
    choice: usize,
}

/// types the chosen answer into the agent's terminal and closes the question
pub async fn answer(State(app): State<Arc<App>>, Path(id): Path<String>, headers: HeaderMap, Json(req): Json<AnswerReq>) -> Response {
    if let Err(r) = guard(&app, &headers) {
        return r.into_response();
    }
    let Some(t) = app.board.term(&id) else { return fail(StatusCode::NOT_FOUND, "That card has no terminal.").into_response() };
    // find, type and close under one lock: the list cannot change between the click and the keys
    let r = app.board.edit(|cards| {
        let c = cards.iter_mut().find(|c| c.id == id).ok_or_else(|| fail(StatusCode::NOT_FOUND, "No such card."))?;
        let changed = || fail(StatusCode::CONFLICT, "That question changed. Look again.");
        let i = c.questions.iter().position(|q| q.id == req.question).ok_or_else(changed)?;
        let keys = c.questions[i].choices.get(req.choice).ok_or_else(changed)?.keys.clone();
        let keys = keys.ok_or_else(|| fail(StatusCode::BAD_REQUEST, "Answer this one in the terminal."))?;
        t.input(keys.as_bytes());
        c.questions.remove(i);
        Ok(())
    });
    r.map_or_else(|e: Reply| e.into_response(), |_| StatusCode::NO_CONTENT.into_response())
}

#[derive(Deserialize)]
pub struct FindingReq {
    text: String,
}

pub async fn add_finding(State(app): State<Arc<App>>, Path(id): Path<String>, headers: HeaderMap, Json(req): Json<FindingReq>) -> Response {
    if let Err(r) = guard(&app, &headers) {
        return r.into_response();
    }
    let text = req.text.trim();
    if text.is_empty() || text.chars().count() > MAX_FINDING_CHARS {
        return fail(StatusCode::BAD_REQUEST, format!("A finding must be 1 to {MAX_FINDING_CHARS} characters.")).into_response();
    }
    let r = app.board.edit(|cards| cards.iter_mut().find(|c| c.id == id).map(|c| c.findings.push(text.into())));
    r.map_or_else(|| fail(StatusCode::NOT_FOUND, "No such card.").into_response(), |_| StatusCode::NO_CONTENT.into_response())
}

const REVIEW_TIMEOUT: Duration = Duration::from_secs(300);
const MAX_REVIEW_FINDINGS: usize = 10;

#[derive(Deserialize)]
pub struct ReviewReq {
    /// an agent key; empty picks the first agent that runs another program and whose usage allows it
    #[serde(default)]
    agent: String,
}

/// "Review in another agent": a second agent reads the card's change in structured mode and its findings join the
/// card's list; merging stays the person's click
pub async fn review(State(app): State<Arc<App>>, Path(id): Path<String>, headers: HeaderMap, Json(req): Json<ReviewReq>) -> Response {
    if let Err(r) = guard(&app, &headers) {
        return r.into_response();
    }
    let Some(card) = app.board.cards().into_iter().find(|c| c.id == id) else {
        return fail(StatusCode::NOT_FOUND, "No such card.").into_response();
    };
    let cfg = match agent::Config::load(&app.files.config) {
        Ok(c) => c,
        Err(e) => return fail(StatusCode::INTERNAL_SERVER_ERROR, e).into_response(),
    };
    let own = cfg.resolve_interactive(&card.agent).or_else(|_| cfg.resolve(&card.agent)).map(|s| exe_of(&s.command)).unwrap_or_default();
    let (key, mut spec) = match pick_reviewer(&cfg, &req.agent, &own).await {
        Ok(x) => x,
        Err(e) => return fail(StatusCode::BAD_REQUEST, e).into_response(),
    };
    let c = card.clone();
    let diff = match tokio::task::spawn_blocking(move || work_diff(&c)).await {
        Ok(Ok(d)) => d,
        Ok(Err(e)) => return fail(StatusCode::BAD_REQUEST, e).into_response(),
        Err(e) => return fail(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    };
    if diff.trim().is_empty() {
        return fail(StatusCode::CONFLICT, "There is nothing to review yet: no change against the base.").into_response();
    }
    // the reviewer may read the files around the change; the prompt tells it not to change any
    spec.cwd = card.worktree.clone().or(card.folder.clone());
    let who = exe_of(&spec.command);
    let note = |b: &Board, id: &str, text: String| b.edit(|cs| cs.iter_mut().filter(|c| c.id == id).for_each(|c| c.note = Some(text.clone())));
    note(&app.board, &id, format!("{who} reviews the change."));
    let (a, prompt, w) = (app.clone(), review_prompt(&card.task, &diff), who.clone());
    tokio::spawn(async move {
        let said = match agent::run(&spec, &prompt, &format!("review {id}"), REVIEW_TIMEOUT, &a.files.log).await {
            Ok(out) => {
                let found = findings_of(&crate::stream::digest(&out).text);
                let n = found.len();
                a.board.edit(|cs| cs.iter_mut().filter(|c| c.id == id).for_each(|c| c.findings.extend(found.iter().map(|f| format!("{w}: {f}")))));
                if n == 0 {
                    format!("{w} found nothing to fix.")
                } else {
                    format!("{w} found {n} things to look at.")
                }
            }
            Err(e) => format!("The review by {w} failed: {e}"),
        };
        note(&a.board, &id, said);
    });
    (StatusCode::ACCEPTED, Json(json!({"reviewer": key, "exe": who}))).into_response()
}

/// the asked agent, or the first in agents.json that runs another program than the card and whose usage allows a call
async fn pick_reviewer(cfg: &agent::Config, wanted: &str, own: &str) -> Result<(String, agent::Spec), String> {
    let keys: Vec<String> = if wanted.is_empty() { cfg.agents.iter().flat_map(|a| a.models.iter().map(move |m| format!("{}/{}", a.name, m.name))).collect() } else { vec![wanted.to_string()] };
    for k in keys {
        let spec = match cfg.resolve(&k) {
            Ok(s) => s,
            Err(e) if !wanted.is_empty() => return Err(e),
            Err(_) => continue,
        };
        let exe = exe_of(&spec.command);
        // the same program reviewing its own work tends to agree with itself
        if exe == own {
            if !wanted.is_empty() {
                return Err(format!("{k} runs {exe}, like the card's agent. Pick an agent that runs another program."));
            }
            continue;
        }
        if let Some(cmd) = cfg.agent(&spec.agent).and_then(|a| a.usage.as_ref()).filter(|c| !c.is_empty()) {
            if let Some((line, agent::Level::Stop)) = agent::usage_of(cmd).await {
                if !wanted.is_empty() {
                    return Err(format!("The usage of {k} says STOP ({line})."));
                }
                continue;
            }
        }
        return Ok((k, spec));
    }
    Err(format!("No other agent can review: every agent in agents.json runs {own} or its usage says STOP."))
}

/// the card's work: its branch against its base, or for a session in a git folder what is not committed yet
fn work_diff(c: &Card) -> Result<String, String> {
    match (&c.repo, &c.base, &c.branch, &c.folder) {
        (Some(r), Some(b), Some(br), _) => work::diff(r, b, br).map(|d| d.text),
        (_, _, _, Some(f)) => work::diff_head(f),
        _ => Err("This card has no folder, so there is no change to review.".into()),
    }
}

fn review_prompt(task: &str, diff: &str) -> String {
    let task = if task.trim().is_empty() { "(a terminal session, no task written down)" } else { task.trim() };
    format!(
        "Review this change before it is merged. Do not change any file.\n\nThe task was: {task}\n\n\
         Look for bugs, missing cases, security holes, and anything the task asked for that is not done. Read the files \
         around the change when you need to.\n\nAnswer with a list, one finding per line, each line starting with \"- \". \
         Name file:line where you can. Most serious first, at most {MAX_REVIEW_FINDINGS}. If nothing needs fixing, answer \
         with the single line: - Nothing to fix.\n\nThe diff:\n```diff\n{diff}\n```"
    )
}

/// the "- " lines of a review answer (numbered and "* " lines too), without "Nothing to fix"
fn findings_of(text: &str) -> Vec<String> {
    text.lines()
        .filter_map(|l| {
            let l = l.trim();
            let rest = l.strip_prefix("- ").or_else(|| l.strip_prefix("* ")).or_else(|| {
                let (n, r) = l.split_once(". ")?;
                (!n.is_empty() && n.chars().all(|c| c.is_ascii_digit())).then_some(r)
            })?;
            Some(rest.trim())
        })
        .filter(|f| !f.is_empty() && !f.to_lowercase().starts_with("nothing to fix"))
        .take(MAX_REVIEW_FINDINGS)
        .map(|f| f.chars().take(MAX_FINDING_CHARS - 40).collect())
        .collect()
}

pub async fn start_card(State(app): State<Arc<App>>, Path(id): Path<String>, headers: HeaderMap) -> Response {
    if let Err(r) = guard(&app, &headers) {
        return r.into_response();
    }
    match start(&app, &id) {
        Ok(()) => StatusCode::ACCEPTED.into_response(),
        Err(r) => r.into_response(),
    }
}

/// 32 hex characters from the system's random source
/// pictures and long pastes for the agents; the page puts the saved path into the task or the terminal
pub const MAX_FILE_BYTES: usize = 25 << 20;

pub fn files_dir(app: &App) -> PathBuf {
    app.files.log.with_file_name("files")
}

fn agy_log(app: &App, id: &str) -> PathBuf {
    app.files.log.with_file_name("agy").join(format!("{id}.log"))
}

/// keeps letters, digits, dot, dash and underscore, never a leading dot, at most the last 60 characters (the extension stays)
fn safe_name(name: &str) -> String {
    let s: String = name.chars().map(|c| if c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_') { c } else { '-' }).collect();
    let s = s.trim_start_matches(['.', '-']);
    let n = s.chars().count();
    let s: String = s.chars().skip(n.saturating_sub(60)).collect();
    if s.is_empty() {
        "file".into()
    } else {
        s
    }
}

pub async fn upload(State(app): State<Arc<App>>, headers: HeaderMap, Query(q): Query<HashMap<String, String>>, body: axum::body::Bytes) -> Response {
    if let Err(r) = guard(&app, &headers) {
        return r.into_response();
    }
    if body.is_empty() {
        return fail(StatusCode::BAD_REQUEST, "The file is empty.").into_response();
    }
    let dir = files_dir(&app);
    let tag = match token() {
        Ok(t) => t[..8].to_string(),
        Err(e) => return fail(StatusCode::INTERNAL_SERVER_ERROR, e).into_response(),
    };
    let path = dir.join(format!("{tag}-{}", safe_name(q.get("name").map_or("file", |s| s.as_str()))));
    if let Err(e) = fs::create_dir_all(&dir).and_then(|_| fs::write(&path, &body)) {
        return fail(StatusCode::INTERNAL_SERVER_ERROR, format!("The file could not be saved: {e}")).into_response();
    }
    Json(json!({"path": path.display().to_string(), "bytes": body.len()})).into_response()
}

pub(crate) fn token() -> Result<String, String> {
    let mut b = [0u8; 16];
    random(&mut b)?;
    Ok(b.iter().map(|x| format!("{x:02x}")).collect())
}

/// random bytes from the system, through the same call on Linux, macOS and Windows
pub(crate) fn random(b: &mut [u8]) -> Result<(), String> {
    use ring::rand::SecureRandom;
    ring::rand::SystemRandom::new().fill(b).map_err(|_| "The system gave no random bytes.".to_string())
}

/// the --settings value that makes a Claude Code session report its questions to `hi-ai hook`
fn claude_hooks(plugins_off: &Value) -> String {
    let exe = crate::desktop::exe().map_or("hi-ai".into(), |p| p.display().to_string());
    let h = json!([{"type": "command", "command": format!("'{}' hook", exe.replace('\'', "'\\''")), "timeout": 5}]);
    let on = |m: Option<&str>| match m {
        Some(m) => json!([{"matcher": m, "hooks": h}]),
        None => json!([{"hooks": h}]),
    };
    let mut v = json!({"hooks": {
        "PermissionRequest": on(None),
        "PreToolUse": on(Some("AskUserQuestion")),
        "PostToolUse": on(None),
        "PostToolUseFailure": on(None),
        "PermissionDenied": on(None),
        "UserPromptSubmit": on(None),
        "Stop": on(None),
    }});
    // the Canvas switches: these plugins stay off in this session only; the person's own settings do not change
    if plugins_off.as_object().is_some_and(|o| !o.is_empty()) {
        v["enabledPlugins"] = plugins_off.clone();
    }
    v.to_string()
}

impl Board {
    /// Checks "not running" and sets Running in one step, so two starts cannot both pass. Returns the card as it was.
    fn claim(&self, id: &str) -> Result<Card, Reply> {
        self.edit(|cards| match cards.iter_mut().find(|c| c.id == id) {
            None => Err(fail(StatusCode::NOT_FOUND, "No such card.")),
            Some(c) if c.column == Column::Running => Err(fail(StatusCode::CONFLICT, "The card is already running.")),
            Some(c) => {
                let before = c.clone();
                (c.column, c.exit, c.note, c.idle) = (Column::Running, None, None, false);
                c.questions.clear();
                Ok(before)
            }
        })
    }
}

/// puts the card in Running and opens its terminal; when that fails the card goes back with the reason
fn start(app: &Arc<App>, id: &str) -> Result<(), Reply> {
    #[cfg(unix)]
    return start_with(app, id, work::no_push_hooks_dir);
    #[cfg(not(unix))]
    return start_with(app, id, || Ok(PathBuf::new()));
}

fn start_with(app: &Arc<App>, id: &str, hooks_dir: impl FnOnce() -> Result<PathBuf, String>) -> Result<(), Reply> {
    let card = app.board.claim(id)?;
    start_claimed_with(app, &card, hooks_dir).inspect_err(|(_, e)| {
        let why = e["error"].as_str().unwrap_or("The card could not start.").to_string();
        app.board.edit(|cards| {
            for c in cards.iter_mut().filter(|c| c.id == card.id) {
                (c.column, c.note) = (card.column, Some(why.clone()));
            }
        });
    })
}

fn start_claimed_with(app: &Arc<App>, card: &Card, hooks_dir: impl FnOnce() -> Result<PathBuf, String>) -> Result<(), Reply> {
    let id = card.id.as_str();
    let cfg = agent::Config::load(&app.files.config).map_err(|e| fail(StatusCode::INTERNAL_SERVER_ERROR, e))?;
    let spec = cfg.resolve_interactive(&card.agent).map_err(|e| fail(StatusCode::BAD_REQUEST, e))?;
    let tok = token().map_err(|e| fail(StatusCode::INTERNAL_SERVER_ERROR, e))?;
    let relay = format!("http://{}/relay/{tok}", app.board.addr);
    let model_vars = match &card.model {
        Some(m) => model_env(&cfg, m, spec.hooks.as_deref() == Some("claude"), &relay).map_err(|e| fail(StatusCode::BAD_REQUEST, e))?,
        None => vec![],
    };
    let folder = card.folder.clone().or(spec.cwd.clone());
    // Run again goes back into the same worktree; a first start makes one when the folder is a git repo
    let (mut fresh, mut cwd, mut tree) = (false, folder.clone(), None);
    match (&card.worktree, &card.repo, &card.branch, &card.base) {
        (Some(p), Some(_), Some(_), Some(_)) if std::path::Path::new(p).is_dir() => {
            cwd = Some(work::cwd_in(p, folder.as_deref()));
        }
        _ if card.session => {}
        _ => {
            if let Some(t) = folder.as_deref().map(|f| work::make_tree(f, &card.id)).transpose().map_err(|e| fail(StatusCode::BAD_REQUEST, e))?.flatten() {
                (fresh, cwd) = (true, Some(t.cwd.clone()));
                tree = Some(t);
            }
        }
    }
    let wt = tree.as_ref().map(|t| t.path.clone()).or(card.worktree.clone());
    let hook = format!("http://{}/board/{}/hook?t={tok}", app.board.addr, card.id);
    let mut command = spec.command.clone();
    let server =
        card.model.as_deref().and_then(|m| cfg.resolve(m).ok()).map(|s| (flag(&s.command, "--model").unwrap_or_default(), flag(&s.command, "--endpoint").is_some_and(|b| on_this_computer(&b))));
    if exe_of(&command) == "hermes" {
        hermes_args(&mut command, card.profile.as_deref(), server.as_ref().map(|s| s.0.as_str()));
    }
    // what Claude Code prints about the claude.ai connectors on a model server, said once in plain words
    let note = server
        .as_ref()
        .filter(|_| spec.hooks.as_deref() == Some("claude"))
        .map(|(id, local)| format!("Runs on {id}{}, not on your claude.ai sign-in, so your claude.ai connectors stay off in this terminal.", if *local { " on this computer" } else { "" }));
    // agy names its conversation only in its log: one log per terminal, so the token view finds it
    if exe_of(&command) == "agy" {
        let log = agy_log(app, id);
        let _ = fs::create_dir_all(log.parent().unwrap_or(&log));
        command.splice(1..1, ["--log-file".to_string(), log.display().to_string()]);
    }
    if spec.hooks.as_deref() == Some("claude") {
        // the agent may read the pictures and pastes without asking; --settings right after ends the folder list
        let files = files_dir(app);
        let _ = fs::create_dir_all(&files);
        let (deny, plugins_off) = crate::canvas::flags(&crate::canvas::load_off());
        let mut extra = vec!["--add-dir".to_string(), files.display().to_string()];
        // tools and servers switched off on the Canvas; --settings right after ends this list too
        if !deny.is_empty() {
            extra.push("--disallowedTools".to_string());
            extra.extend(deny);
        }
        extra.extend(["--settings".to_string(), claude_hooks(&plugins_off)]);
        if let Some(b) = tree.as_ref().map(|t| t.branch.as_str()).or(card.branch.as_deref()) {
            extra.extend(["--append-system-prompt".to_string(), worktree_note(b)]);
        }
        command.splice(1..1, extra);
    }
    // a session has no task: a flag that would take it (hermes chat -q) goes too, or the program stops at once
    if spec.task_arg && card.task.trim().is_empty() && command.last().is_some_and(|a| a.starts_with('-')) {
        command.pop();
    }
    if spec.task_arg && !card.task.trim().is_empty() {
        let task = card.task.trim();
        // a leading space keeps a task like "-v fails" from reading as a flag, in every option parser
        command.push(if task.starts_with('-') { format!(" {task}") } else { task.to_string() });
    }
    let b = app.board.clone();
    let (cid, task, done) = (card.id.clone(), card.task.clone(), if card.session { Column::Done } else { Column::Review });
    let exit_wt = wt.clone();
    let (env, guard_note) = card_env_with(hook, model_vars, wt.is_some(), hooks_dir);
    let note = match (note, guard_note) {
        (Some(a), Some(b)) => Some(format!("{a} {b}")),
        (a, b) => a.or(b),
    };
    // the card is already Running (claimed), so a process that ends at once still lands in Review
    app.board.edit(|cards| {
        for c in cards.iter_mut().filter(|c| c.id == id) {
            if note.is_some() {
                c.note.clone_from(&note);
            }
            if let Some(t) = &tree {
                (c.worktree, c.branch, c.repo, c.base, c.head) = (Some(t.path.clone()), Some(t.branch.clone()), Some(t.repo.clone()), Some(t.base.clone()), None);
            }
        }
    });
    app.board.tokens.lock().unwrap().insert(id.into(), tok);
    let t = Term::spawn_env(&command, cwd.as_deref(), &env, term::RING_CAP, move |code| {
        // the agent's work becomes a commit on its branch, so Review has something to diff
        let (head, note) = match &exit_wt {
            Some(p) => match work::commit_all(p, &task) {
                Ok(h) => (Some(h), None),
                Err(e) => (None, Some(format!("The agent's work could not be saved as a commit: {e}"))),
            },
            None => (None, None),
        };
        b.edit(|cards| {
            for c in cards.iter_mut().filter(|c| c.id == cid) {
                (c.column, c.exit, c.note, c.idle) = (done, Some(code), note.clone(), false);
                c.questions.clear();
                if head.is_some() {
                    c.head = head.clone();
                }
            }
        });
    });
    let t = match t {
        Ok(t) => t,
        Err(e) => {
            app.board.edit(|cards| {
                for c in cards.iter_mut().filter(|c| c.id == id) {
                    if fresh {
                        (c.worktree, c.branch, c.repo, c.base) = (None, None, None, None);
                    }
                }
            });
            if let (true, Some(t)) = (fresh, &tree) {
                let _ = work::drop_tree(&t.repo, &t.path, &t.branch, true);
            }
            return Err(fail(StatusCode::BAD_REQUEST, e));
        }
    };
    app.board.terms.lock().unwrap().insert(id.into(), t.clone());
    if !card.task.trim().is_empty() {
        t.arm();
    }
    if spec.hooks.as_deref() == Some("claude") {
        tokio::spawn(watch_trust(app.board.clone(), id.into(), t.clone(), card.repo.clone().or(tree.as_ref().map(|t| t.repo.clone())).or(cwd.clone()).unwrap_or_default()));
    }
    if !spec.task_arg && !card.task.trim().is_empty() {
        tokio::spawn(type_task(t, card.task.clone()));
    }
    Ok(())
}

#[cfg(unix)]
const NO_PUSH_GUARD_NOTE: &str = "This card runs without the push guard, so an agent in it can push.";
#[cfg(unix)]
const MAX_GUARD_ERR_CHARS: usize = 160;

#[cfg(unix)]
fn push_guard_note(err: &str, words: &[String]) -> String {
    let clean = err.trim().trim_end_matches('.');
    let safe = !clean.is_empty()
        && !clean.contains(['\n', '\r'])
        && clean.chars().count() <= MAX_GUARD_ERR_CHARS
        && !rules::looks_like_key(clean)
        && !words.iter().any(|w| clean.to_lowercase().contains(w.as_str()));
    if safe {
        format!("{NO_PUSH_GUARD_NOTE} Reason: {clean}.")
    } else {
        NO_PUSH_GUARD_NOTE.into()
    }
}

#[cfg(unix)]
fn card_env_with(hook: String, model_vars: Vec<(&'static str, String)>, has_worktree: bool, hooks_dir: impl FnOnce() -> Result<PathBuf, String>) -> (Vec<(&'static str, String)>, Option<String>) {
    // shortcut: if the person already has GIT_CONFIG_COUNT in their environment, setting GIT_CONFIG_COUNT=1 replaces it for the card terminal
    let mut env = vec![("HI_AI_HOOK", hook)];
    env.extend(model_vars);
    let mut note = None;
    if has_worktree {
        match hooks_dir() {
            Ok(dir) => env.extend([("GIT_CONFIG_COUNT", "1".into()), ("GIT_CONFIG_KEY_0", "core.hooksPath".into()), ("GIT_CONFIG_VALUE_0", dir.display().to_string())]),
            Err(e) => {
                let msg = push_guard_note(&e, &rules::private_words());
                eprintln!("hi.ai: could not prepare card no-push hooks ({}); starting card without GIT_CONFIG_COUNT", if msg == NO_PUSH_GUARD_NOTE { "reason omitted" } else { e.as_str() });
                note = Some(msg);
            }
        }
    }
    (env, note)
}

#[cfg(not(unix))]
fn card_env_with(hook: String, model_vars: Vec<(&'static str, String)>, _has_worktree: bool, _hooks_dir: impl FnOnce() -> Result<PathBuf, String>) -> (Vec<(&'static str, String)>, Option<String>) {
    // shortcut: git pre-push hooks need a POSIX shell and executable bit, so card worktree push blocking is Unix only; add a Windows hook wrapper when hi.ai runs board agents there
    let mut env = vec![("HI_AI_HOOK", hook)];
    env.extend(model_vars);
    (env, None)
}

/// told to an agent in a worktree, so its own rules (merge yourself, push) do not bypass the review on the board
fn worktree_note(branch: &str) -> String {
    format!("You work in your own git worktree on the branch {branch}, made by hi.ai. Commit there if you like. Do not switch branches, merge or push: the person reviews your changes on the hi.ai board and merges them.")
}

/// types the task into the agent once it has started
async fn type_task(t: Arc<Term>, task: String) {
    let (_, mut rx) = t.attach();
    let end = tokio::time::Instant::now() + TYPE_LIMIT;
    // first output, then quiet
    let mut wait = TYPE_LIMIT;
    while let Ok(Ok(Some(_))) = tokio::time::timeout(wait.min(end - tokio::time::Instant::now()), rx.recv()).await {
        wait = QUIET;
    }
    if t.exit_code().is_some() {
        return;
    }
    paste(&t, &task).await;
}

/// types a prompt into a running agent and presses Enter
pub(crate) async fn paste(t: &Term, text: &str) {
    let text = text.trim();
    // a pasted block, so a line break does not send half of the prompt
    if text.contains('\n') {
        t.input(format!("\x1b[200~{text}\x1b[201~").as_bytes());
    } else {
        t.input(text.as_bytes());
    }
    // Enter apart from the text, or some agents read it as part of a paste
    tokio::time::sleep(Duration::from_millis(300)).await;
    t.input(b"\r");
}

#[derive(Deserialize)]
pub struct SendReq {
    text: String,
}

/// the workspace's Send: the prompt goes into a running terminal as if typed, and Enter
pub async fn send(State(app): State<Arc<App>>, Path(id): Path<String>, headers: HeaderMap, Json(req): Json<SendReq>) -> Response {
    if let Err(r) = guard(&app, &headers) {
        return r.into_response();
    }
    if req.text.trim().is_empty() || req.text.chars().count() > MAX_TASK_CHARS {
        return fail(StatusCode::BAD_REQUEST, format!("The prompt must be 1 to {MAX_TASK_CHARS} characters.")).into_response();
    }
    match app.board.term(&id).filter(|t| t.exit_code().is_none()) {
        Some(t) => {
            paste(&t, &req.text).await;
            StatusCode::NO_CONTENT.into_response()
        }
        None => fail(StatusCode::CONFLICT, "That terminal has ended. Open a new one.").into_response(),
    }
}

fn card_project(store: &projects::Store, card: &Card) -> Option<projects::Project> {
    [card.folder.as_deref(), card.repo.as_deref(), card.worktree.as_deref()].into_iter().flatten().map(projects::expand).find_map(|p| projects::for_folder_in(store, &p))
}

fn check_cwd(card: &Card) -> Option<PathBuf> {
    if let Some(wt) = card.worktree.as_deref() {
        let wt_path = FsPath::new(wt);
        if wt_path.is_dir() {
            let sub = PathBuf::from(work::cwd_in(wt, card.folder.as_deref()));
            return Some(if sub.is_dir() { sub } else { wt_path.to_path_buf() });
        }
    }
    card.folder.as_deref().map(projects::expand).filter(|p| p.is_dir())
}

fn truncate_tail(s: &str, max_chars: usize) -> String {
    let n = s.chars().count();
    if n <= max_chars {
        return s.to_string();
    }
    let skip = n - max_chars;
    let byte_idx = s.char_indices().nth(skip).map_or(s.len(), |(i, _)| i);
    format!("...\n{}", &s[byte_idx..])
}

/// strips terminal escape codes, masks secrets via repo leak rules, keeps the last 40 lines
fn format_check_output(raw: &[u8], words: &[String]) -> String {
    let clean = session::sanitize_text(&plain(raw), words);
    let lines: Vec<&str> = clean.lines().collect();
    let tail = &lines[lines.len().saturating_sub(CHECK_OUTPUT_LINES)..];
    truncate_tail(tail.join("\n").trim(), MAX_CHECK_STORE_CHARS)
}

#[cfg(unix)]
fn check_command(cmd: &str) -> tokio::process::Command {
    // shortcut: runs via sh -c on Unix (and cmd /C on Windows); add configurable shells when needed
    let mut c = tokio::process::Command::new("sh");
    c.args(["-c", cmd]);
    c.process_group(0);
    c
}

#[cfg(not(unix))]
fn check_command(cmd: &str) -> tokio::process::Command {
    let mut c = tokio::process::Command::new("cmd");
    c.args(["/C", cmd]);
    // CREATE_NEW_PROCESS_GROUP
    c.creation_flags(0x0000_0200);
    c
}

async fn read_into_ring<R: tokio::io::AsyncRead + Unpin>(mut r: R, ring: Arc<Mutex<term::Ring>>) {
    let mut buf = [0u8; 8192];
    while let Ok(n) = tokio::io::AsyncReadExt::read(&mut r, &mut buf).await {
        if n == 0 {
            break;
        }
        ring.lock().unwrap().push(&buf[..n]);
    }
}

async fn wait_flag(rx: &mut tokio::sync::watch::Receiver<bool>) {
    loop {
        let set = *rx.borrow_and_update();
        if set {
            return;
        }
        if rx.changed().await.is_err() {
            return;
        }
    }
}

async fn run_check_cmd(cmd: &str, dir: &FsPath, timeout: Duration, mut stop: tokio::sync::watch::Receiver<bool>, words: &[String]) -> CheckResult {
    let started = Instant::now();
    let ran_at = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64);
    let mut c = check_command(cmd);
    c.current_dir(dir);
    c.stdin(std::process::Stdio::null());
    c.stdout(std::process::Stdio::piped());
    c.stderr(std::process::Stdio::piped());
    // desktop::login_env() is already in this server's environment; strip only inherited agent session markers
    for (k, _) in std::env::vars_os() {
        if k.to_str().is_some_and(term::inherited_session) {
            c.env_remove(&k);
        }
    }
    let mut child = match c.spawn() {
        Ok(ch) => ch,
        Err(e) => {
            return CheckResult {
                ok: false,
                stopped: false,
                timed_out: false,
                exit: None,
                ran_at,
                duration_ms: started.elapsed().as_millis() as u64,
                command: cmd.to_string(),
                output: format!("Cannot start check command: {e}"),
                after_round: 0,
                commit: None,
            };
        }
    };
    let pid = child.id();
    let ring = Arc::new(Mutex::new(term::Ring::new(CHECK_RING_CAP)));
    let out_task = child.stdout.take().map(|out| tokio::spawn(read_into_ring(out, Arc::clone(&ring))));
    let err_task = child.stderr.take().map(|err| tokio::spawn(read_into_ring(err, Arc::clone(&ring))));

    let (mut ok, mut stopped, mut timed_out, mut exit) = (false, false, false, None);
    let deadline = tokio::time::sleep(timeout);
    tokio::pin!(deadline);

    tokio::select! {
        status = child.wait() => {
            exit = status.as_ref().ok().and_then(|s| s.code());
            ok = status.is_ok_and(|s| s.success());
        }
        _ = &mut deadline => {
            timed_out = true;
            if let Some(p) = pid {
                term::kill_child_group(p, &mut child).await;
            }
        }
        _ = wait_flag(&mut stop) => {
            stopped = true;
            if let Some(p) = pid {
                term::kill_child_group(p, &mut child).await;
            }
        }
    }
    for t in [out_task, err_task].into_iter().flatten() {
        let _ = tokio::time::timeout(Duration::from_millis(500), t).await;
    }
    let raw = ring.lock().unwrap().bytes();
    CheckResult {
        ok,
        stopped,
        timed_out,
        exit,
        ran_at,
        duration_ms: started.elapsed().as_millis() as u64,
        command: cmd.to_string(),
        output: format_check_output(&raw, words),
        after_round: 0,
        commit: None,
    }
}

impl Board {
    /// starts the project's check command on `id`; refuses if one is already running on the same card or a merge is running
    pub(crate) fn start_check_with(self: &Arc<Board>, id: &str, projects_path: &FsPath, timeout: Duration, words: Option<Vec<String>>) -> Result<(), Reply> {
        let _git = match self.git_lock.try_lock() {
            Ok(g) => g,
            Err(std::sync::TryLockError::WouldBlock) => {
                return Err(fail(StatusCode::CONFLICT, "A merge is running on the board."));
            }
            Err(std::sync::TryLockError::Poisoned(_)) => {
                return Err(fail(StatusCode::INTERNAL_SERVER_ERROR, POISONED_GIT_LOCK));
            }
        };
        let card = self.cards().into_iter().find(|c| c.id == id).ok_or_else(|| fail(StatusCode::NOT_FOUND, "No such card."))?;
        if self.check_running(id) {
            return Err(fail(StatusCode::CONFLICT, "A check is already running on this card."));
        }
        let store = projects::load(projects_path);
        let proj = card_project(&store, &card);
        let cmd = proj.map(|p| p.check_command).unwrap_or_default();
        if cmd.trim().is_empty() {
            return Err(fail(StatusCode::BAD_REQUEST, "No check command is saved for this project."));
        }
        let cwd = check_cwd(&card).ok_or_else(|| fail(StatusCode::CONFLICT, "This card has no folder on disk to check."))?;

        let (stop_tx, stop_rx) = tokio::sync::watch::channel(false);
        let (done_tx, done_rx) = tokio::sync::watch::channel(false);
        {
            let mut checks = self.checks.lock().unwrap();
            if checks.contains_key(id) {
                return Err(fail(StatusCode::CONFLICT, "A check is already running on this card."));
            }
            checks.insert(id.into(), CheckRun { command: cmd.clone(), stop: stop_tx, done: done_rx });
        }
        let board = Arc::clone(self);
        let card_id = id.to_string();
        tokio::spawn(async move {
            let commit = tokio::task::spawn_blocking({
                let dir = cwd.clone();
                move || work::head(&dir)
            })
            .await
            .ok()
            .flatten();
            let words = words.unwrap_or_else(rules::private_words);
            let res = run_check_cmd(&cmd, &cwd, timeout, stop_rx, &words).await;
            board.edit(|cards| {
                if let Some(c) = cards.iter_mut().find(|c| c.id == card_id) {
                    let mut saved = res;
                    saved.after_round = c.rounds;
                    saved.commit = commit;
                    c.check = Some(saved);
                }
            });
            board.checks.lock().unwrap().remove(&card_id);
            let _ = done_tx.send(true);
        });
        Ok(())
    }

    pub(crate) async fn stop_check(&self, id: &str) -> Result<(), Reply> {
        let mut done = {
            let checks = self.checks.lock().unwrap();
            let Some(run) = checks.get(id) else {
                return Err(fail(StatusCode::CONFLICT, "No check is running on this card."));
            };
            let _ = run.stop.send(true);
            run.done.clone()
        };
        let _ = tokio::time::timeout(Duration::from_secs(4), wait_flag(&mut done)).await;
        Ok(())
    }
}

/// runs the project's saved check command inside the card's worktree
pub async fn check_card(State(app): State<Arc<App>>, Path(id): Path<String>, headers: HeaderMap) -> Response {
    if let Err(r) = guard(&app, &headers) {
        return r.into_response();
    }
    match app.board.start_check_with(&id, &projects::path(), CHECK_TIMEOUT, None) {
        Ok(()) => StatusCode::ACCEPTED.into_response(),
        Err(r) => r.into_response(),
    }
}

/// stops a running check on a card and its whole process group
pub async fn stop_check_card(State(app): State<Arc<App>>, Path(id): Path<String>, headers: HeaderMap) -> Response {
    if let Err(r) = guard(&app, &headers) {
        return r.into_response();
    }
    match app.board.stop_check(&id).await {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(r) => r.into_response(),
    }
}

pub(crate) fn round_message(check: &CheckResult, next_round: u32, words: &[String]) -> String {
    let lines: Vec<&str> = check.output.lines().collect();
    let tail = lines[lines.len().saturating_sub(CHECK_OUTPUT_LINES)..].join("\n");
    let clean = session::sanitize_text(&tail, words);
    let output = truncate_tail(clean.trim(), MAX_ROUND_OUTPUT_CHARS);
    let round_note = format!("Round {next_round} of {ROUND_LIMIT}");
    let head = if check.command.is_empty() { format!("The project's check failed ({round_note}).") } else { format!("The project's check ({}) failed ({round_note}).", check.command) };
    if output.is_empty() {
        format!("{head}\n\n{ROUND_SUFFIX}")
    } else {
        format!("{head}\n\n{output}\n\n{ROUND_SUFFIX}")
    }
}

/// sends a failing check's output to the card's running agent as the next round
pub async fn round_card(State(app): State<Arc<App>>, Path(id): Path<String>, headers: HeaderMap) -> Response {
    if let Err(r) = guard(&app, &headers) {
        return r.into_response();
    }
    if app.board.cards().iter().find(|c| c.id == id).is_some_and(|c| c.rounds >= ROUND_LIMIT) {
        return fail(StatusCode::CONFLICT, "Three rounds did not fix it. A person should look.").into_response();
    }
    if app.board.check_running(&id) {
        return fail(StatusCode::CONFLICT, "Wait for the running check to finish.").into_response();
    }
    let Some(t) = app.board.term(&id).filter(|t| t.exit_code().is_none()) else {
        return fail(StatusCode::CONFLICT, "The card's agent is not running.").into_response();
    };
    let claimed = app.board.edit(|cards| {
        let Some(c) = cards.iter_mut().find(|c| c.id == id) else {
            return Err(fail(StatusCode::NOT_FOUND, "No such card."));
        };
        if c.rounds >= ROUND_LIMIT {
            return Err(fail(StatusCode::CONFLICT, "Three rounds did not fix it. A person should look."));
        }
        let Some(ck) = c.check.clone() else {
            return Err(fail(StatusCode::CONFLICT, "Run the check first."));
        };
        if ck.ok {
            return Err(fail(StatusCode::CONFLICT, "The last check passed."));
        }
        if ck.stopped {
            return Err(fail(StatusCode::CONFLICT, "The last check was stopped. Run it again first."));
        }
        c.rounds = c.rounds.saturating_add(1);
        Ok((ck, c.rounds))
    });
    let (ck, next_round) = match claimed {
        Ok(v) => v,
        Err(r) => return r.into_response(),
    };
    let msg = round_message(&ck, next_round, &rules::private_words());
    paste(&t, &msg).await;
    Json(json!({"rounds": next_round})).into_response()
}

#[derive(Clone)]
struct SessionSource {
    exe: String,
    program: String,
    profile: Option<String>,
    local: bool,
    log: PathBuf,
    folder: String,
    tty: Option<PathBuf>,
    transcript: Option<String>,
    created: i64,
}

fn session_source(app: &App, card: &Card) -> SessionSource {
    let cfg = agent::Config::load(&app.files.config).ok();
    let spec = cfg.as_ref().and_then(|c| c.resolve_interactive(&card.agent).ok());
    let program = spec.as_ref().and_then(|s| s.command.first().cloned()).unwrap_or_default();
    let exe = exe_of(std::slice::from_ref(&program));
    // a Hermes pane keeps its session in its profile's home: the picked one, else the one its command names
    let profile = card.profile.clone().or_else(|| spec.as_ref().and_then(|s| flag(&s.command, "-p").or_else(|| flag(&s.command, "--profile"))));
    // a pane on a model server on this computer: the model its agent reports runs here
    let local = card.model.as_deref().and_then(|m| cfg.as_ref()?.resolve(m).ok()).and_then(|s| flag(&s.command, "--endpoint")).is_some_and(|b| on_this_computer(&b));
    let (log, folder) = (agy_log(app, &card.id), card.worktree.clone().or(card.folder.clone()).unwrap_or_default());
    let tty = app.board.term(&card.id).and_then(|t| t.tty());
    SessionSource { exe, program, profile, local, log, folder, tty, transcript: card.transcript.clone(), created: card.created }
}

/// what the card's agent session spent, turn by turn, when its agent reports a transcript
pub async fn session_view(State(app): State<Arc<App>>, Path(id): Path<String>, headers: HeaderMap) -> Response {
    if let Err(r) = guard_read(&app, &headers) {
        return r.into_response();
    }
    let Some(card) = app.board.cards().into_iter().find(|c| c.id == id) else {
        return fail(StatusCode::NOT_FOUND, "No such card.").into_response();
    };
    let src = session_source(&app, &card);
    let local = src.local;
    // each agent keeps its session its own way: Claude Code reports a transcript, agy names it in its log, Hermes exports it
    let got = tokio::task::spawn_blocking(move || match src.exe.as_str() {
        "agy" => match session::agy_transcript(&src.log).filter(|p| p.is_file()) {
            Some(p) => Ok(session::read_agy(&p)),
            None => Err("agy names its conversation after your first message."),
        },
        "hermes" => match src.tty.map_or(Ok(None), |t| session::hermes(&src.program, src.profile.as_deref(), &t, std::path::Path::new(&src.folder), src.created)) {
            Ok(Some(s)) => Ok(Ok(s)),
            Ok(None) => Err("Hermes names this terminal's session after its first answer (with its session.terminal_continue setting on, the default)."),
            Err(e) => Ok(Err(e)),
        },
        _ => match src.transcript.as_deref().and_then(session::allowed) {
            Some(p) if p.is_file() => Ok(session::read(&p)),
            Some(_) => Err("The session has not written its first turn yet."),
            None => Err("This agent has not reported a session file yet. Claude Code reports it with its first prompt."),
        },
    })
    .await;
    match got {
        Ok(Ok(Ok(mut s))) => {
            s.local |= local;
            Json(s).into_response()
        }
        Ok(Err(none)) => Json(json!({"none": none})).into_response(),
        Ok(Ok(Err(e))) => fail(StatusCode::INTERNAL_SERVER_ERROR, e).into_response(),
        Err(_) => fail(StatusCode::INTERNAL_SERVER_ERROR, "The session could not be read.").into_response(),
    }
}

const NO_CONVERSATION: &str = "This agent's conversation record could not be read.";

fn read_conversation_in(src: &SessionSource, claude_root: &std::path::Path, agy_root: &std::path::Path, words: &[String]) -> Option<String> {
    match src.exe.as_str() {
        "agy" => {
            let p = session::agy_transcript_in(&src.log, agy_root).filter(|p| p.is_file())?;
            session::export_agy(&p, words).ok().flatten()
        }
        "hermes" => {
            let t = src.tty.as_deref()?;
            let v = session::hermes_raw(&src.program, src.profile.as_deref(), t, std::path::Path::new(&src.folder), src.created, true).ok()??;
            session::export_hermes(&v, words)
        }
        _ => {
            let p = src.transcript.as_deref().and_then(|p| session::allowed_in(p, claude_root)).filter(|p| p.is_file())?;
            session::export_claude(&p, words).ok().flatten()
        }
    }
}

/// the card's agent conversation in Markdown, for the terminal's Export button
pub async fn conversation(State(app): State<Arc<App>>, Path(id): Path<String>, headers: HeaderMap) -> Response {
    if let Err(r) = guard_read(&app, &headers) {
        return r.into_response();
    }
    let Some(card) = app.board.cards().into_iter().find(|c| c.id == id) else {
        return fail(StatusCode::NOT_FOUND, "No such card.").into_response();
    };
    let src = session_source(&app, &card);
    match tokio::task::spawn_blocking(move || {
        let words = crate::rules::private_words();
        read_conversation_in(&src, &session::projects_dir(), &session::agy_home(), &words)
    })
    .await
    {
        Ok(Some(markdown)) => Json(json!({"markdown": markdown})).into_response(),
        _ => Json(json!({"none": NO_CONVERSATION})).into_response(),
    }
}

pub async fn stop_card(State(app): State<Arc<App>>, Path(id): Path<String>, headers: HeaderMap) -> Response {
    if let Err(r) = guard(&app, &headers) {
        return r.into_response();
    }
    match app.board.term(&id) {
        Some(t) => {
            t.stop().await;
            StatusCode::NO_CONTENT.into_response()
        }
        None => fail(StatusCode::NOT_FOUND, "That card has no terminal.").into_response(),
    }
}

pub async fn ws(State(app): State<Arc<App>>, Path(id): Path<String>, headers: HeaderMap, phone: Option<axum::Extension<crate::phone::PhoneConn>>, up: WebSocketUpgrade) -> Response {
    if let Err(r) = guard(&app, &headers) {
        return r.into_response();
    }
    let from_phone = phone.is_some();
    match app.board.term(&id) {
        Some(t) => up.on_upgrade(move |s| pump(s, app, t, from_phone)),
        None => fail(StatusCode::NOT_FOUND, "That card has no terminal.").into_response(),
    }
}

/// buffer first, then live output; keys and resizes come back as JSON text, unless the other end only reads
async fn pump(mut s: WebSocket, app: Arc<App>, t: Arc<Term>, from_phone: bool) {
    let (old, mut rx) = t.attach();
    if s.send(Message::Binary(old.into())).await.is_err() {
        return;
    }
    if let Some(code) = t.exit_code() {
        let _ = s.send(Message::Text(json!({"exit": code}).to_string().into())).await;
        return;
    }
    loop {
        tokio::select! {
            msg = s.recv() => match msg {
                Some(Ok(Message::Text(m))) => {
                    let v: Value = serde_json::from_str(m.as_str()).unwrap_or(Value::Null);
                    if from_phone && !app.phone.can_type() {
                        if v["input"].as_str().is_some() {
                            let _ = s.send(Message::Text(json!({"error": "The phone only reads. Switch on \"On: the phone can type\" at the computer."}).to_string().into())).await;
                        }
                        continue;
                    }
                    if let Some(i) = v["input"].as_str() {
                        t.input(i.as_bytes());
                    } else if let (Some(c), Some(r)) = (v["resize"][0].as_u64(), v["resize"][1].as_u64()) {
                        t.resize(c.min(1000) as u16, r.min(1000) as u16);
                    }
                }
                Some(Ok(Message::Close(_))) | Some(Err(_)) | None => return,
                _ => {}
            },
            out = rx.recv() => match out {
                Ok(Some(bytes)) => {
                    if s.send(Message::Binary(bytes.into())).await.is_err() {
                        return;
                    }
                }
                Ok(None) => {
                    let _ = s.send(Message::Text(json!({"exit": t.exit_code()}).to_string().into())).await;
                    return;
                }
                // too slow to follow: close, and the page reconnects and gets the whole buffer again
                Err(_) => return,
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pane_on_a_model_server_gets_the_agents_own_variables() {
        let d = crate::agent::tests::tmp("model-env");
        let cfg_path = d.join("agents.json");
        let key = d.join("key");
        fs::write(&key, "sk-or-test\n").unwrap();
        // a port kept bound that accepts and drops each connection without answering: the server that does not answer
        let dead = {
            let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            let port = l.local_addr().unwrap().port();
            std::thread::spawn(move || {
                for conn in l.incoming().flatten() {
                    drop(conn);
                }
            });
            port
        };
        crate::setup::add_model_server(&cfg_path, "local", &format!("http://127.0.0.1:{dead}/v1"), "qwen-3.5-4b", "qwen-3.5-4b", None).unwrap();
        crate::setup::add_model_server(&cfg_path, "paid", "https://openrouter.ai/api/v1", "a/b", "b", Some(&key.display().to_string())).unwrap();
        // stand-ins for model servers: each answers by request line and by whether a chat request came (the wake)
        // the path of the last POST, "" before one came
        type Answer = fn(&str, &str) -> (&'static str, String);
        let stand_in = |answer: Answer| {
            let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            let port = l.local_addr().unwrap().port();
            std::thread::spawn(move || {
                let mut woke = String::new();
                for mut c in l.incoming().flatten() {
                    let mut buf = [0u8; 4096];
                    let n = std::io::Read::read(&mut c, &mut buf).unwrap_or(0);
                    let line = String::from_utf8_lossy(&buf[..n]).lines().next().unwrap_or_default().to_string();
                    if line.starts_with("POST ") {
                        woke = line.split_whitespace().nth(1).unwrap_or_default().to_string();
                    }
                    let (status, body) = answer(&line, &woke);
                    let _ = std::io::Write::write_all(&mut c, format!("HTTP/1.0 {status}\r\nContent-Type: application/json\r\n\r\n{body}").as_bytes());
                }
            });
            format!("http://127.0.0.1:{port}/v1")
        };
        fn llama(ctx: u64) -> String {
            format!("{{\"default_generation_settings\":{{\"n_ctx\":{ctx}}}}}")
        }
        fn asleep() -> String {
            r#"{"status": "ok", "model": null, "loaded": false, "models": ["model-a"]}"#.to_string()
        }
        fn twins(l: &str) -> Option<String> {
            l.starts_with("GET /v1/models").then(|| r#"{"data": [{"id": "other", "context_length": 65536}, {"id": "q", "context_length": 65536}]}"#.into())
        }
        let servers: [(&str, Answer); 10] = [
            ("big", |_, _| ("200 OK", llama(32768))),
            ("small", |_, _| ("200 OK", llama(16384))),
            // an on-demand gate: its own status until a chat request loads the model, then llama.cpp's
            ("gate", |l, woke| {
                (
                    "200 OK",
                    if l.starts_with("GET /props") && !woke.is_empty() {
                        llama(32768)
                    } else if l.starts_with("GET /props") {
                        asleep()
                    } else {
                        "{}".into()
                    },
                )
            }),
            // a gate whose model list carries the window: no wake needed
            ("listed", |l, _| ("200 OK", if l.starts_with("GET /v1/models") { r#"{"data": [{"id": "q", "context_length": 65536, "status": "sleeping"}]}"#.into() } else { asleep() })),
            ("sleeper", |l, _| ("200 OK", if l.starts_with("GET /props") { asleep() } else { "{}".into() })),
            ("plain", |_, _| ("200 OK", "{}".into())),
            // a gate with several models that loads only one it knows by name
            ("picky", |l, _| match l {
                l if l.starts_with("GET /v1/models") => ("200 OK", r#"{"data": [{"id": "model-a"}, {"id": "model-b"}]}"#.into()),
                l if l.starts_with("POST") => ("400 Bad Request", r#"{"error": {"message": "unknown local model 'q'; choose: model-a", "type": "invalid_request_error"}}"#.into()),
                _ => ("200 OK", asleep()),
            }),
            ("failing", |_, _| ("503 Service Unavailable", String::new())),
            // a gate with two models, "other" loaded: its /props speaks for the loaded one until a chat request names q and
            // the gate switches (a Messages request does not); its list gives both the window before the split into slots
            ("twins", |l, woke| ("200 OK", twins(l).unwrap_or_else(|| llama(if woke == "/v1/chat/completions" { 32768 } else { 16384 })))),
            ("twins-small", |l, woke| ("200 OK", twins(l).unwrap_or_else(|| llama(if woke == "/v1/chat/completions" { 16384 } else { 32768 })))),
        ];
        for (name, answer) in servers {
            crate::setup::add_model_server(&cfg_path, name, &stand_in(answer), "q", "q", None).unwrap();
        }
        let cfg = agent::Config::load(&cfg_path).unwrap();
        let env = |k: &str, claude: bool| model_env(&cfg, k, claude, "http://127.0.0.1:8664/relay/t0").unwrap().into_iter().collect::<std::collections::HashMap<_, _>>();
        let c = env("big/q", true);
        assert_eq!((c["ANTHROPIC_BASE_URL"].as_str(), c["ANTHROPIC_AUTH_TOKEN"].as_str(), c["ANTHROPIC_MODEL"].as_str()), ("http://127.0.0.1:8664/relay/t0/big", "local", "q"));
        assert_eq!((c["CLAUDE_CODE_MAX_CONTEXT_TOKENS"].as_str(), c["CLAUDE_CODE_MAX_OUTPUT_TOKENS"].as_str()), ("32768", "8192"));
        assert_eq!(c["ANTHROPIC_API_KEY"], "", "the person's own key is taken out");
        assert_eq!(c["ENABLE_CLAUDEAI_MCP_SERVERS"], "false", "the connectors that need the claude.ai sign-in stay off quietly");
        assert_eq!(env("gate/q", true)["CLAUDE_CODE_MAX_CONTEXT_TOKENS"], "32768", "woken, then asked again");
        assert_eq!(env("listed/q", true)["CLAUDE_CODE_MAX_CONTEXT_TOKENS"], "65536", "from the model list");
        assert_eq!(env("twins/q", true)["CLAUDE_CODE_MAX_CONTEXT_TOKENS"], "32768", "the picked model's window, not the loaded one's or the list's");
        assert!(model_env(&cfg, "twins-small/q", true, "r").unwrap_err().contains("window of 16,384 tokens"), "the loaded model's larger window is not taken");
        let err = |k: &str| model_env(&cfg, k, true, "r").unwrap_err();
        let small = err("small/q");
        assert!(small.contains("window of 16,384 tokens") && small.contains("at least 32,768"), "{small}");
        let at = std::time::Instant::now();
        let sleeper = err("sleeper/q");
        assert!(sleeper.contains("has not loaded its model yet") && sleeper.contains("waited 3 s") && at.elapsed() >= Duration::from_secs(2), "{sleeper}");
        let picky = err("picky/q");
        assert!(picky.contains("refused the request that loads its model (400: unknown local model 'q'; choose: model-a)") && picky.contains("Its model list has model-a, model-b, not q."), "{picky}");
        let plain = err("plain/q");
        assert!(plain.contains("does not report its window") && plain.contains("unknown window"), "{plain}");
        let failed = err("failing/q");
        assert!(failed.contains("did not give its window within 3 s"), "{failed}");
        let down = err("local/qwen-3.5-4b");
        assert!(down.contains("does not answer at http://127.0.0.1:"), "{down}");
        assert!(model_env(&cfg, "local/qwen-3.5-4b", false, "r").is_ok(), "other agents do not need the window");
        assert_eq!((server_root(&cfg, "local").unwrap(), server_root(&cfg, "paid").unwrap()), (format!("http://127.0.0.1:{dead}"), "https://openrouter.ai/api".to_string()));
        assert!(server_root(&cfg, "shell").is_none());
        let o = env("paid/b", false);
        assert_eq!((o["OPENAI_BASE_URL"].as_str(), o["OPENAI_API_KEY"].as_str()), ("https://openrouter.ai/api/v1", "sk-or-test"));
        assert!(!env("paid/b", true).contains_key("CLAUDE_CODE_MAX_CONTEXT_TOKENS"), "a cloud server is not asked: Claude Code keeps its own guess");
        assert!(model_env(&cfg, "shell/default", true, "x").is_err() && model_env(&cfg, "nope/x", true, "x").is_err());
        // Claude Code's shape: a system message after the first turn moves to the end of the leading system prompt
        let mut req = json!({"system": [{"type": "text", "text": "a"}], "messages": [{"role": "user", "content": "hi"}, {"role": "system", "content": [{"type": "text", "text": "env"}]}, {"role": "assistant", "content": "ok"}, {"role": "system", "content": "more"}]});
        assert!(fold_system(&mut req));
        assert_eq!(req["system"], json!([{"type": "text", "text": "a"}, {"type": "text", "text": "env"}, {"type": "text", "text": "more"}]));
        assert_eq!(req["messages"].as_array().unwrap().iter().map(|m| m["role"].as_str().unwrap()).collect::<Vec<_>>(), ["user", "assistant"]);
        let mut plain = json!({"system": "a", "messages": [{"role": "user", "content": "hi"}]});
        assert!(!fold_system(&mut plain) && plain["system"] == "a");
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn hermes_gets_the_picked_profile_and_model_and_other_agents_are_not_steered() {
        let cmd = |s: &str| s.split_whitespace().map(String::from).collect::<Vec<_>>();
        let args = |c: &str, p: Option<&str>, m: Option<&str>| {
            let mut c = cmd(c);
            hermes_args(&mut c, p, m);
            c.join(" ")
        };
        assert_eq!(args("hermes -p vampire chat -q", Some("worker"), Some("model-a")), "hermes -p worker chat --provider openai -m model-a -q");
        assert_eq!(args("hermes --profile x chat -m model-b --provider minimax -q", None, Some("model-a")), "hermes --profile x chat --provider openai -m model-a -q");
        assert_eq!(args("hermes", Some("default"), Some("model-a")), "hermes -p default chat --provider openai -m model-a");
        assert_eq!(args("hermes -p vampire chat -q", None, None), "hermes -p vampire chat -q", "nothing picked, nothing changed");
        let spec = |c: &str, hooks: Option<&str>| agent::Spec { agent: "a".into(), model: "m".into(), command: cmd(c), cwd: None, task_arg: false, hooks: hooks.map(String::from) };
        assert!(steers(&spec("claude", Some("claude"))) && steers(&spec("/home/x/.local/bin/hermes chat -q", None)));
        assert!(!steers(&spec("agy --model model-a", None)) && !steers(&spec("codex", None)) && !steers(&spec("bash", None)));
    }

    /// the real gate of this computer both ways round, each pick while the other model is loaded (a switch takes about
    /// 15 s): HIAI_GATE=http://host:port HIAI_GATE_MODELS=<loaded now>,<the other> cargo test real_gate -- --ignored --nocapture
    /// asks for the other one first, then switches back
    #[test]
    #[ignore]
    fn real_gate_gives_each_picked_model_its_own_window() {
        let (Ok(root), Ok(models)) = (std::env::var("HIAI_GATE"), std::env::var("HIAI_GATE_MODELS")) else { return };
        let models: Vec<&str> = models.split(',').collect();
        for m in models.iter().rev() {
            let at = std::time::Instant::now();
            let (w, list) = server_window(&root, m, "local", Duration::from_secs(60));
            eprintln!("{m}: {w:?}{list} in {:.1} s", at.elapsed().as_secs_f32());
            assert!(matches!(w, Window::Known(_)), "{m}: {w:?}");
        }
    }

    #[test]
    fn cards_survive_a_restart_and_a_dead_terminal_means_review() {
        let dir = agent::tests::tmp("board");
        let path = dir.join("state/board.json");
        let b = Board::load(path.clone(), "127.0.0.1:1");
        assert!(b.cards().is_empty());
        let c = b.add("Write a haiku", "tool/small", Some("/tmp".into()), false);
        let c2 = b.add("Second", "tool/plain", None, false);
        assert_eq!((c.id.as_str(), c2.id.as_str()), ("c1", "c2"));
        b.edit(|cs| {
            cs[0].findings.push("Looks fine".into());
            cs[0].column = Column::Running;
            cs[1].column = Column::ContextReady;
        });
        let b2 = Board::load(path, "127.0.0.1:1");
        let cards = b2.cards();
        assert_eq!(cards.len(), 2);
        assert_eq!((cards[0].task.as_str(), cards[0].findings.clone(), cards[0].folder.as_deref()), ("Write a haiku", vec!["Looks fine".to_string()], Some("/tmp")));
        assert_eq!((cards[0].column, cards[1].column), (Column::Review, Column::ContextReady));
        assert_eq!(b2.add("Third", "tool/small", None, false).id, "c3");
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn hooks_make_questions_only_for_permissions_and_the_question_tool() {
        let perm = questions_from(&json!({"hook_event_name": "PermissionRequest", "tool_name": "Edit", "tool_input": {"file_path": "/p/a.rs", "old_string": "x"}}));
        assert_eq!((perm.len(), perm[0].kind.as_str(), perm[0].detail.as_str()), (1, "permission", "/p/a.rs"));
        let ask = questions_from(&json!({"hook_event_name": "PreToolUse", "tool_name": "AskUserQuestion", "tool_input": {"questions": [
            {"question": "Which one?", "header": "Pick", "options": [{"label": "Red"}, {"label": "Blue"}]}]}}));
        assert_eq!((ask[0].kind.as_str(), ask[0].detail.as_str(), ask[0].choices.len(), ask[0].choices[0].keys.clone()), ("question", "Which one?", 2, None));
        // the question tool's permission event, idle and done are not questions
        for v in [
            json!({"hook_event_name": "PermissionRequest", "tool_name": "AskUserQuestion", "tool_input": {}}),
            json!({"hook_event_name": "Notification", "notification_type": "idle_prompt"}),
            json!({"hook_event_name": "Stop"}),
            json!({"hook_event_name": "PreToolUse", "tool_name": "Bash", "tool_input": {"command": "ls"}}),
        ] {
            assert!(questions_from(&v).is_empty(), "{v}");
        }
        assert!(clears("PostToolUse") && clears("Stop") && !clears("PermissionRequest"));
        let s: Value = serde_json::from_str(&claude_hooks(&Value::Null)).unwrap();
        assert_eq!(s["hooks"]["PreToolUse"][0]["matcher"], "AskUserQuestion");
        assert!(s["hooks"]["PermissionRequest"][0]["hooks"][0]["command"].as_str().unwrap().ends_with("' hook"));
        assert!(s.get("enabledPlugins").is_none(), "no switch, no plugin change");
        let s: Value = serde_json::from_str(&claude_hooks(&json!({"kit@market": false}))).unwrap();
        assert_eq!(s["enabledPlugins"]["kit@market"], false);
    }

    #[test]
    fn a_board_file_that_does_not_parse_is_kept_and_never_overwritten() {
        let dir = agent::tests::tmp("badboard");
        let path = dir.join("board.json");
        fs::write(&path, "{ not json").unwrap();
        let b = Board::load(path.clone(), "127.0.0.1:1");
        assert!(b.cards().is_empty() && b.notice.is_some());
        b.add("New", "tool/small", None, false);
        let kept: Vec<_> = fs::read_dir(&dir).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).filter(|n| n.starts_with("board.json.bad-")).collect();
        assert_eq!(kept.len(), 1);
        assert_eq!(fs::read_to_string(dir.join(&kept[0])).unwrap(), "{ not json");
        assert!(Board::load(path, "127.0.0.1:1").notice.is_none(), "the new file is fine");
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn a_second_claim_on_a_running_card_is_a_conflict() {
        let dir = agent::tests::tmp("claim");
        let b = Board::load(dir.join("board.json"), "127.0.0.1:1");
        let id = b.add("Go", "tool/small", None, false).id;
        assert_eq!(b.claim(&id).unwrap().column, Column::Backlog);
        assert_eq!(b.cards()[0].column, Column::Running);
        assert_eq!(b.claim(&id).err().map(|e| e.0), Some(StatusCode::CONFLICT));
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn a_card_that_was_running_keeps_a_new_file_the_agent_made() {
        let r = work::tests::repo("crash");
        let rs = r.display().to_string();
        let t = work::make_tree(&rs, "c1").unwrap().unwrap();
        // the agent made one new file and never committed
        fs::write(std::path::Path::new(&t.path).join("new.txt"), "x\n").unwrap();
        assert!(work::worktree_dirty(&t.path));
        let path = r.join(".hi-ai/board.json");
        let b = Board::load(path.clone(), "127.0.0.1:1");
        let c = b.add("Make a file", "tool/small", Some(rs.clone()), false);
        b.edit(|cs| {
            cs[0].column = Column::Running;
            (cs[0].worktree, cs[0].branch, cs[0].repo, cs[0].base) = (Some(t.path.clone()), Some(t.branch.clone()), Some(rs.clone()), Some(t.base.clone()));
        });
        let b2 = Board::load(path, "127.0.0.1:1");
        let c = b2.cards().into_iter().find(|x| x.id == c.id).unwrap();
        assert_eq!(c.column, Column::Review);
        assert!(c.head.is_some() && !work::worktree_dirty(&t.path));
        assert_eq!(work::git(&r, &["show", &format!("{}:new.txt", t.branch)]).unwrap(), "x\n");
        let _ = fs::remove_dir_all(r);
    }

    #[test]
    fn a_review_answer_becomes_a_list_and_nothing_to_fix_none() {
        let said = "Here is what I found:\n- src/a.rs:3 divides by zero when n is 0\n2. No test for the empty list\n* The README still names the old flag\n\nThanks.";
        assert_eq!(findings_of(said), ["src/a.rs:3 divides by zero when n is 0", "No test for the empty list", "The README still names the old flag"]);
        assert!(findings_of("- Nothing to fix.").is_empty());
        assert_eq!(findings_of(&"- x\n".repeat(30)).len(), MAX_REVIEW_FINDINGS);
        let p = review_prompt("", "+fn a() {}");
        assert!(p.contains("Do not change any file") && p.contains("+fn a() {}") && p.contains("no task written down"));
    }

    #[test]
    fn a_file_link_reads_only_inside_the_folder_and_never_key_files() {
        let dir = agent::tests::tmp("fileview");
        fs::create_dir_all(dir.join("src")).unwrap();
        fs::write(dir.join("src/a.rs"), "fn main() {}\n").unwrap();
        fs::write(dir.join(".env"), "KEY=1").unwrap();
        assert_eq!(read_inside(&dir, "src/a.rs").unwrap(), "fn main() {}\n");
        assert_eq!(read_inside(&dir, &dir.join("src/a.rs").display().to_string()).unwrap(), "fn main() {}\n");
        assert!(read_inside(&dir, "../../../etc/passwd").is_err());
        assert!(read_inside(&dir, "/etc/passwd").is_err());
        assert!(read_inside(&dir, ".env").unwrap_err().contains("keys"));
        assert!(read_inside(&dir, "src").is_err());
        // Windows paths use the backslash; the key check must see the file name there too
        assert!(secret_name(r"C:\work\app\.env") && secret_name(r"src\id_rsa") && secret_name(r"C:\k\site.PEM") && secret_name("a/b/.env.local"));
        assert!(!secret_name(r"C:\work\app\main.rs") && !secret_name("src/main.rs"));
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn the_stop_hook_marks_a_card_idle_and_the_next_event_clears_it() {
        let dir = agent::tests::tmp("idle");
        let b = Board::load(dir.join("board.json"), "127.0.0.1:1");
        let id = b.add("Go", "tool/small", None, false).id;
        b.ask(&id, &[], clears("Stop"), Some(true), "hook");
        let c = &b.cards()[0];
        assert!(c.idle && c.hooked && c.wait_by.as_deref() == Some("hook"), "the light says where it came from");
        b.ask(&id, &[], clears("UserPromptSubmit"), Some(false), "hook");
        let c = &b.cards()[0];
        assert!(!c.idle && c.wait_by.is_none() && c.hooked);
        let s: Value = serde_json::from_str(&claude_hooks(&Value::Null)).unwrap();
        assert!(s["hooks"]["UserPromptSubmit"].is_array(), "a typed prompt must reach the board to clear idle");
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn a_worktree_agent_is_told_to_leave_merging_to_the_board() {
        let n = worktree_note("hi-ai/c3");
        assert!(n.contains("branch hi-ai/c3") && n.contains("Do not switch branches, merge or push"));
    }

    #[test]
    fn plain_text_drops_escape_sequences() {
        assert_eq!(plain(b"Yes,\x1b[6GI\x1b[8Gtrust\x1b[1Cthis"), "Yes, I trust this");
        assert_eq!(plain(b"\x1b]0;title\x07\x1b[1m\x1b[38;2;1;2;3mYes, I\x1b[0m trust this folder\x1b(B\x1b]2;t\x1b\\"), "Yes, I trust this folder");
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn the_folder_trust_prompt_becomes_a_question_card() {
        let dir = agent::tests::tmp("trust");
        let b = Arc::new(Board::load(dir.join("board.json"), "127.0.0.1:1"));
        let id = b.add("Go", "tool/small", None, false).id;
        let sh = dir.join("agent.sh");
        crate::write_script(&sh, "#!/bin/sh\nprintf ' \\033[1m> No, exit\\033[0m\\n   Yes,\\033[9GI\\033[11G\\033[36mtrust\\033[17Gthis folder\\033[0m\\n'\nsleep 3\n");
        let t = Term::spawn(&[sh.display().to_string()], None, 4096, |_| {}).unwrap();
        tokio::time::timeout(Duration::from_secs(5), watch_trust(b.clone(), id.clone(), t.clone(), "/r".into())).await.unwrap();
        let q = &b.cards()[0].questions;
        assert_eq!((q.len(), q[0].tool.as_str()), (1, "Trust this folder"));
        assert_eq!(q[0].choices[0].keys.as_deref(), Some("\x1b[B\r"));
        t.stop().await;
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn columns_use_plain_names_in_the_file() {
        assert_eq!(serde_json::to_string(&Column::ContextReady).unwrap(), "\"context_ready\"");
    }

    #[tokio::test]
    async fn conversation_route_guards_reads_and_ignores_other_sessions_in_same_folder() {
        let dir = agent::tests::tmp("conv");
        let b = Board::load(dir.join("board.json"), "127.0.0.1:1");
        let card = b.add("Go", "shell/default", Some(dir.display().to_string()), true);
        let app = Arc::new(App {
            graph: serde_json::from_str(crate::DEFAULT_GRAPH).unwrap(),
            brain: crate::Brain::Dry(Duration::ZERO),
            run: Default::default(),
            files: agent::Files { config: PathBuf::from("/nonexistent/agents.json"), log: PathBuf::from("/nonexistent/log") },
            usage: Default::default(),
            board: Arc::new(b),
            phone: Default::default(),
        });
        let mut foreign = HeaderMap::new();
        foreign.insert(header::ORIGIN, "http://evil.example".parse().unwrap());
        assert_eq!(conversation(State(app.clone()), Path(card.id.clone()), foreign).await.status(), StatusCode::FORBIDDEN);
        assert_eq!(conversation(State(app.clone()), Path("no-such-id".into()), HeaderMap::new()).await.status(), StatusCode::NOT_FOUND);
        let r = conversation(State(app.clone()), Path(card.id.clone()), HeaderMap::new()).await;
        assert_eq!(r.status(), StatusCode::OK);
        let body: Value = serde_json::from_slice(&axum::body::to_bytes(r.into_body(), 1 << 16).await.unwrap()).unwrap();
        assert_eq!(body["none"].as_str(), Some(NO_CONVERSATION));

        // another session in the same folder is ignored for Claude Code and agy
        let claude_root = dir.join("claude/projects");
        let proj = claude_root.join("-proj");
        fs::create_dir_all(&proj).unwrap();
        let mine = proj.join("mine.jsonl");
        let other = proj.join("other.jsonl");
        fs::write(&mine, json!({"type": "user", "message": {"content": "my turn"}}).to_string()).unwrap();
        fs::write(&other, json!({"type": "user", "message": {"content": "other turn"}}).to_string()).unwrap();

        let no_transcript = SessionSource {
            exe: "claude".into(),
            program: "claude".into(),
            profile: None,
            local: false,
            log: dir.join("none.log"),
            folder: dir.display().to_string(),
            tty: None,
            transcript: None,
            created: 1000,
        };
        assert_eq!(read_conversation_in(&no_transcript, &claude_root, &dir.join("agy"), &[]), None);

        let with_transcript = SessionSource { transcript: Some(mine.display().to_string()), ..no_transcript.clone() };
        let md = read_conversation_in(&with_transcript, &claude_root, &dir.join("agy"), &[]).unwrap();
        assert!(md.contains("my turn") && !md.contains("other turn"), "{md}");

        let agy_root = dir.join("agy");
        let id1 = "aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa";
        let id2 = "bbbbbbbb-bbbb-bbbb-bbbb-bbbbbbbbbbbb";
        for (id, text) in [(id1, "agy mine"), (id2, "agy other")] {
            let p = agy_root.join("brain").join(id).join(".system_generated/logs");
            fs::create_dir_all(&p).unwrap();
            fs::write(p.join("transcript_full.jsonl"), json!({"type": "USER_INPUT", "step_index": 0, "content": text}).to_string()).unwrap();
        }
        let log = dir.join("card.log");
        fs::write(&log, format!("cascade_id:{id1}")).unwrap();
        let agy_src = SessionSource { exe: "agy".into(), program: "agy".into(), log, ..no_transcript };
        let agy_md = read_conversation_in(&agy_src, &claude_root, &agy_root, &[]).unwrap();
        assert!(agy_md.contains("agy mine") && !agy_md.contains("agy other"), "{agy_md}");

        let _ = fs::remove_dir_all(dir);
    }

    #[cfg(unix)]
    async fn wait_check_done(board: &Board, id: &str) -> CheckResult {
        for _ in 0..100 {
            if !board.check_running(id) {
                if let Some(c) = board.cards().into_iter().find(|c| c.id == id).and_then(|c| c.check) {
                    return c;
                }
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        panic!("check on {id} did not finish in time");
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn check_runs_passing_and_failing_commands_and_masks_leaks() {
        let dir = agent::tests::tmp("check-pass-fail");
        let repo = dir.join("proj");
        let pfile = dir.join("projects.json");
        let bfile = dir.join("board.json");

        let mut store = projects::Store::default();
        projects::add(&mut store, "Proj", &repo.display().to_string(), "true").unwrap();
        fs::write(&pfile, serde_json::to_vec_pretty(&store).unwrap()).unwrap();

        let board = Arc::new(Board::load(bfile.clone(), "127.0.0.1:1"));
        let card = board.add("Test task", "tool/small", Some(repo.display().to_string()), false);

        board.start_check_with(&card.id, &pfile, Duration::from_secs(5), Some(vec![])).unwrap();
        let res = wait_check_done(&board, &card.id).await;
        assert!(res.ok && !res.stopped && !res.timed_out && res.exit == Some(0), "{res:?}");

        // reload from disk: check result stays
        let reloaded = Board::load(bfile, "127.0.0.1:1");
        assert!(reloaded.cards()[0].check.as_ref().is_some_and(|c| c.ok));

        // failing stand-in command
        projects::set_check(&mut store, "proj", r#"sh -c "echo broken; exit 3""#).unwrap();
        fs::write(&pfile, serde_json::to_vec_pretty(&store).unwrap()).unwrap();
        board.start_check_with(&card.id, &pfile, Duration::from_secs(5), Some(vec![])).unwrap();
        let res = wait_check_done(&board, &card.id).await;
        assert!(!res.ok && !res.stopped && !res.timed_out && res.exit == Some(3), "{res:?}");
        assert!(res.output.contains("broken"), "{}", res.output);

        // leak masking (key shapes and private words) and last-40-line cap
        let secret = ["ghp_", "0123456789abcdef0123456789abcdef0123"].concat();
        let mut raw = String::new();
        for i in 1..=60 {
            raw.push_str(&format!("line {i}\n"));
        }
        raw.push_str(&format!("TOKEN={secret}\nHOST=bluefjord.internal\nlast broken line\n"));
        let cleaned = format_check_output(raw.as_bytes(), &["bluefjord".into()]);
        assert!(!cleaned.contains(&secret), "secret must be masked: {cleaned}");
        assert!(!cleaned.contains("bluefjord"), "private word must be masked: {cleaned}");
        assert!(!cleaned.contains("line 1\n"), "older lines must be dropped: {cleaned}");
        assert!(cleaned.contains("last broken line"), "{cleaned}");

        // when a card has a worktree, the check runs inside that worktree, not the main folder
        let wt = dir.join("wt");
        fs::create_dir_all(&wt).unwrap();
        fs::write(wt.join("in-worktree.txt"), "ok\n").unwrap();
        board.edit(|cards| cards[0].worktree = Some(wt.display().to_string()));
        projects::set_check(&mut store, "proj", "test -f in-worktree.txt").unwrap();
        fs::write(&pfile, serde_json::to_vec_pretty(&store).unwrap()).unwrap();
        board.start_check_with(&card.id, &pfile, Duration::from_secs(5), Some(vec![])).unwrap();
        let wt_res = wait_check_done(&board, &card.id).await;
        assert!(wt_res.ok, "check should run in the card's worktree: {wt_res:?}");

        let _ = fs::remove_dir_all(dir);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn check_timeout_kills_sleep_and_its_children() {
        let dir = agent::tests::tmp("check-timeout");
        let repo = dir.join("proj");
        let pfile = dir.join("projects.json");
        let pidfile = repo.join("child.pid");

        let mut store = projects::Store::default();
        projects::add(&mut store, "Proj", &repo.display().to_string(), "sleep 30 & echo $! > child.pid; wait").unwrap();
        fs::write(&pfile, serde_json::to_vec_pretty(&store).unwrap()).unwrap();

        let board = Arc::new(Board::load(dir.join("board.json"), "127.0.0.1:1"));
        let card = board.add("Timeout task", "tool/small", Some(repo.display().to_string()), false);

        board.start_check_with(&card.id, &pfile, Duration::from_secs(2), Some(vec![])).unwrap();
        for _ in 0..40 {
            if pidfile.is_file() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        let child_pid = fs::read_to_string(&pidfile).unwrap_or_default().trim().to_string();
        assert!(!child_pid.is_empty(), "child sleep should have written its pid");

        let res = wait_check_done(&board, &card.id).await;
        assert!(!res.ok && res.timed_out && !res.stopped, "{res:?}");
        let alive = std::process::Command::new("kill").args(["-0", &child_pid]).status().is_ok_and(|s| s.success());
        assert!(!alive, "child sleep {child_pid} should have been killed with the process group");

        let _ = fs::remove_dir_all(dir);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn two_checks_on_one_card_at_once_are_refused_and_stop_ends_check() {
        let dir = agent::tests::tmp("check-once");
        let repo = dir.join("proj");
        let pfile = dir.join("projects.json");

        let mut store = projects::Store::default();
        projects::add(&mut store, "Proj", &repo.display().to_string(), "sleep 30 & wait").unwrap();
        fs::write(&pfile, serde_json::to_vec_pretty(&store).unwrap()).unwrap();

        let board = Arc::new(Board::load(dir.join("board.json"), "127.0.0.1:1"));
        let card = board.add("Concurrent check task", "tool/small", Some(repo.display().to_string()), false);

        board.start_check_with(&card.id, &pfile, Duration::from_secs(30), Some(vec![])).unwrap();
        let (code, body) = board.start_check_with(&card.id, &pfile, Duration::from_secs(30), Some(vec![])).unwrap_err();
        assert_eq!(code, StatusCode::CONFLICT, "{body:?}");

        board.stop_check(&card.id).await.unwrap();
        let res = board.cards()[0].check.clone().unwrap();
        assert!(!res.ok && res.stopped && !res.timed_out, "{res:?}");
        assert!(!board.check_running(&card.id));

        projects::set_check(&mut store, "proj", "true").unwrap();
        fs::write(&pfile, serde_json::to_vec_pretty(&store).unwrap()).unwrap();
        board.start_check_with(&card.id, &pfile, Duration::from_secs(5), Some(vec![])).unwrap();
        let ok = wait_check_done(&board, &card.id).await;
        assert!(ok.ok);

        let _ = fs::remove_dir_all(dir);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn round_message_holds_failing_lines_and_round_count_and_routes_require_write_guard() {
        let dir = agent::tests::tmp("check-round");
        let b = Board::load(dir.join("board.json"), "127.0.0.1:1");
        let card = b.add("Fix test", "shell/default", Some(dir.display().to_string()), false);

        let aws_secret = ["AK", "IA", "IOSFODNN7EXAMPLE"].concat();
        let ck = CheckResult {
            ok: false,
            stopped: false,
            timed_out: false,
            exit: Some(3),
            ran_at: 100,
            duration_ms: 50,
            command: "cargo test".into(),
            output: format!("{}\nKEY={aws_secret}\nHOST=bluefjord.internal\nbroken: failed test", "x".repeat(5000)),
            after_round: 1,
            commit: None,
        };
        let msg = round_message(&ck, 2, &["bluefjord".into()]);
        assert!(msg.contains("check") && msg.contains("failed"), "{msg}");
        assert!(msg.contains("Round 2 of 3"), "{msg}");
        assert!(msg.contains("broken: failed test"), "{msg}");
        assert!(!msg.contains(&aws_secret), "leaks must be masked: {msg}");
        assert!(!msg.contains("bluefjord"), "private words must be masked: {msg}");
        assert!(msg.ends_with("Fix the cause, then say when you are done."), "{msg}");
        assert!(msg.chars().count() < MAX_ROUND_OUTPUT_CHARS + 300, "round output should be capped");

        // attach a short-lived pty and send round 1 through round_card
        b.edit(|cards| {
            cards[0].check = Some(CheckResult { output: "broken: unit failure".into(), ..ck });
        });
        let t = Term::spawn(&["cat".into()], Some(&dir.display().to_string()), 4096, |_| {}).unwrap();
        b.put_term(&card.id, t.clone());

        let app = test_app(Arc::new(b));

        let mut foreign = HeaderMap::new();
        foreign.insert(header::ORIGIN, "http://evil.example".parse().unwrap());
        for headers in [HeaderMap::new(), foreign] {
            assert_eq!(check_card(State(app.clone()), Path(card.id.clone()), headers.clone()).await.status(), StatusCode::FORBIDDEN);
            assert_eq!(stop_check_card(State(app.clone()), Path(card.id.clone()), headers.clone()).await.status(), StatusCode::FORBIDDEN);
            assert_eq!(round_card(State(app.clone()), Path(card.id.clone()), headers).await.status(), StatusCode::FORBIDDEN);
        }

        let res = round_card(State(app.clone()), Path(card.id.clone()), own_origin()).await;
        assert_eq!(res.status(), StatusCode::OK);
        let body: Value = serde_json::from_slice(&axum::body::to_bytes(res.into_body(), 1 << 16).await.unwrap()).unwrap();
        assert_eq!(body["rounds"].as_u64(), Some(1));
        assert_eq!(app.board.cards()[0].rounds, 1);

        // rounds survive reload
        let reloaded = Board::load(dir.join("board.json"), "127.0.0.1:1");
        assert_eq!(reloaded.cards()[0].rounds, 1);

        tokio::time::sleep(Duration::from_millis(100)).await;
        let seen = plain(&t.attach().0);
        assert!(seen.contains("Round 1 of 3") && seen.contains("broken: unit failure") && seen.contains("Fix the cause, then say when you are done."), "{seen}");
        t.stop().await;

        let _ = fs::remove_dir_all(dir);
    }

    #[cfg(unix)]
    fn test_app(board: Arc<Board>) -> Arc<App> {
        Arc::new(App {
            graph: serde_json::from_str(crate::DEFAULT_GRAPH).unwrap(),
            brain: crate::Brain::Dry(Duration::ZERO),
            run: Default::default(),
            files: agent::Files { config: PathBuf::from("/nonexistent/agents.json"), log: PathBuf::from("/nonexistent/log") },
            usage: Default::default(),
            board,
            phone: Default::default(),
        })
    }

    #[cfg(unix)]
    async fn resp_json(res: Response) -> Value {
        serde_json::from_slice(&axum::body::to_bytes(res.into_body(), 1 << 16).await.unwrap()).unwrap()
    }

    #[cfg(unix)]
    fn own_origin() -> HeaderMap {
        let mut h = HeaderMap::new();
        h.insert(header::ORIGIN, "http://127.0.0.1:1".parse().unwrap());
        h
    }

    #[cfg(unix)]
    fn review_card_repo(tag: &str, check_cmd: &str) -> (PathBuf, PathBuf, projects::Store, Arc<Board>, String, String, String) {
        let r = work::tests::repo(tag);
        let rs = r.display().to_string();
        let t = work::make_tree(&rs, "c1").unwrap().unwrap();
        fs::write(FsPath::new(&t.path).join("work.txt"), "work\n").unwrap();
        let h = work::commit_all(&t.path, "Work").unwrap();
        let pfile = r.join(".hi-ai/projects.json");
        let mut store = projects::Store::default();
        projects::add(&mut store, "Proj", &rs, check_cmd).unwrap();
        fs::write(&pfile, serde_json::to_vec_pretty(&store).unwrap()).unwrap();
        let b = Arc::new(Board::load(r.join(".hi-ai/board.json"), "127.0.0.1:1"));
        let c = b.add("Do work", "shell/default", Some(rs.clone()), false);
        b.edit(|cards| {
            cards[0].column = Column::Review;
            cards[0].worktree = Some(t.path.clone());
            cards[0].branch = Some(t.branch.clone());
            cards[0].repo = Some(rs);
            cards[0].base = Some(t.base.clone());
            cards[0].head = Some(h.clone());
        });
        (r, pfile, store, b, c.id, t.path, h)
    }

    #[test]
    fn old_board_json_without_check_commit_loads() {
        let dir = agent::tests::tmp("old-check");
        let path = dir.join("board.json");
        let old = json!([{
            "id": "c1",
            "task": "Old task",
            "agent": "tool/small",
            "folder": null,
            "column": "review",
            "exit": 0,
            "created": 100,
            "check": {
                "ok": true,
                "ran_at": 200,
                "duration_ms": 42,
                "command": "true",
                "output": ""
            }
        }]);
        fs::write(&path, serde_json::to_vec_pretty(&old).unwrap()).unwrap();
        let b = Board::load(path, "127.0.0.1:1");
        let cards = b.cards();
        assert_eq!(cards.len(), 1);
        let ck = cards[0].check.as_ref().unwrap();
        assert!(ck.ok && ck.commit.is_none() && ck.after_round == 0);
        let _ = fs::remove_dir_all(dir);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn check_stores_head_and_state_reports_moved_branch() {
        let (r, pfile, mut store, board, id, wt, h1) = review_card_repo("check-commit", "true");
        board.start_check_with(&id, &pfile, Duration::from_secs(5), Some(vec![])).unwrap();
        let pass = wait_check_done(&board, &id).await;
        assert!(pass.ok && pass.commit.as_deref() == Some(h1.as_str()), "{pass:?}");

        projects::set_check(&mut store, "proj", r#"sh -c "echo bad; exit 2""#).unwrap();
        fs::write(&pfile, serde_json::to_vec_pretty(&store).unwrap()).unwrap();
        board.start_check_with(&id, &pfile, Duration::from_secs(5), Some(vec![])).unwrap();
        let fail = wait_check_done(&board, &id).await;
        assert!(!fail.ok && fail.exit == Some(2) && fail.commit.as_deref() == Some(h1.as_str()), "{fail:?}");

        fs::write(FsPath::new(&wt).join("next.txt"), "next\n").unwrap();
        let h2 = work::commit_all(&wt, "Next").unwrap();
        assert_ne!(h1, h2);

        let app = test_app(board);
        let resp = state(State(app), None).await;
        assert_eq!(resp.status(), StatusCode::OK);
        let body = resp_json(resp).await;
        assert_eq!(body["cards"][0]["head"].as_str(), Some(h2.as_str()));
        assert_eq!(body["cards"][0]["check"]["commit"].as_str(), Some(h1.as_str()));

        let _ = fs::remove_dir_all(r);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn merge_checks_commit_and_requires_confirm_when_failed_or_moved() {
        // passed check on current head merges without asking
        {
            let (r, pfile, _, board, id, _, h1) = review_card_repo("merge-pass", "true");
            board.start_check_with(&id, &pfile, Duration::from_secs(5), Some(vec![])).unwrap();
            let ck = wait_check_done(&board, &id).await;
            assert!(ck.ok && ck.commit.as_deref() == Some(h1.as_str()));
            let app = test_app(board);
            let res = merge_card(State(app.clone()), Path(id), own_origin(), axum::body::Bytes::new()).await;
            assert_eq!(res.status(), StatusCode::NO_CONTENT);
            assert_eq!(app.board.cards()[0].column, Column::Done);
            assert!(r.join("work.txt").exists());
            let _ = fs::remove_dir_all(r);
        }

        // moved head after a passing check asks, then merges with confirm
        {
            let (r, pfile, _, board, id, wt, _) = review_card_repo("merge-moved", "true");
            board.start_check_with(&id, &pfile, Duration::from_secs(5), Some(vec![])).unwrap();
            assert!(wait_check_done(&board, &id).await.ok);
            fs::write(FsPath::new(&wt).join("later.txt"), "later\n").unwrap();
            work::commit_all(&wt, "Later").unwrap();
            let app = test_app(board);
            let res = merge_card(State(app.clone()), Path(id.clone()), own_origin(), axum::body::Bytes::new()).await;
            assert_eq!(res.status(), StatusCode::CONFLICT);
            let body = resp_json(res).await;
            assert_eq!(body["needs_confirm"].as_bool(), Some(true));
            assert!(body["error"].as_str().unwrap_or("").contains("moved"), "{body}");
            assert_eq!(app.board.cards()[0].column, Column::Review);
            assert!(app.board.cards()[0].note.is_none());

            let res = merge_card(State(app.clone()), Path(id), own_origin(), axum::body::Bytes::from_static(br#"{"confirm":true}"#)).await;
            assert_eq!(res.status(), StatusCode::NO_CONTENT);
            assert_eq!(app.board.cards()[0].column, Column::Done);
            assert!(r.join("later.txt").exists());
            let _ = fs::remove_dir_all(r);
        }

        // failed check asks and merges only with confirm
        {
            let (r, pfile, _, board, id, _, _) = review_card_repo("merge-fail", "false");
            board.start_check_with(&id, &pfile, Duration::from_secs(5), Some(vec![])).unwrap();
            assert!(!wait_check_done(&board, &id).await.ok);
            let app = test_app(board);
            let res = merge_card(State(app.clone()), Path(id.clone()), own_origin(), axum::body::Bytes::new()).await;
            assert_eq!(res.status(), StatusCode::CONFLICT);
            let body = resp_json(res).await;
            assert_eq!(body["needs_confirm"].as_bool(), Some(true));
            assert!(body["error"].as_str().unwrap_or("").contains("failed"), "{body}");

            let no = merge_card(State(app.clone()), Path(id.clone()), own_origin(), axum::body::Bytes::from_static(br#"{"confirm":false}"#)).await;
            assert_eq!(no.status(), StatusCode::CONFLICT);
            assert_eq!(app.board.cards()[0].column, Column::Review);

            let yes = merge_card(State(app.clone()), Path(id), own_origin(), axum::body::Bytes::from_static(br#"{"confirm":true}"#)).await;
            assert_eq!(yes.status(), StatusCode::NO_CONTENT);
            assert_eq!(app.board.cards()[0].column, Column::Done);
            assert!(r.join("work.txt").exists());
            let _ = fs::remove_dir_all(r);
        }

        // card outside any project without a check merges as before
        {
            let (r, _, _, board, id, _, _) = review_card_repo("merge-outside", "true");
            let empty_pfile = r.join(".hi-ai/empty-projects.json");
            let app = test_app(board);
            let res = merge_card_with(&app, &id, &empty_pfile, false).await;
            assert_eq!(res.status(), StatusCode::NO_CONTENT);
            assert_eq!(app.board.cards()[0].column, Column::Done);
            assert!(r.join("work.txt").exists());
            let _ = fs::remove_dir_all(r);
        }

        // project without a check command and no check result merges without asking
        {
            let (r, pfile, _, board, id, _, _) = review_card_repo("merge-empty-cmd", "");
            let app = test_app(board);
            let res = merge_card_with(&app, &id, &pfile, false).await;
            assert_eq!(res.status(), StatusCode::NO_CONTENT);
            assert_eq!(app.board.cards()[0].column, Column::Done);
            assert!(r.join("work.txt").exists());
            let _ = fs::remove_dir_all(r);
        }

        // project with a check command and no check result asks, then merges with confirm
        {
            let (r, pfile, _, board, id, _, _) = review_card_repo("merge-missing-check", "true");
            let app = test_app(board);
            let res = merge_card_with(&app, &id, &pfile, false).await;
            assert_eq!(res.status(), StatusCode::CONFLICT);
            let body = resp_json(res).await;
            assert_eq!(body["needs_confirm"].as_bool(), Some(true));
            assert_eq!(body["error"].as_str(), Some("No check ran on this card."));
            assert_eq!(app.board.cards()[0].column, Column::Review);
            assert!(app.board.cards()[0].note.is_none());

            let no = merge_card_with(&app, &id, &pfile, false).await;
            assert_eq!(no.status(), StatusCode::CONFLICT);
            assert_eq!(app.board.cards()[0].column, Column::Review);

            let yes = merge_card_with(&app, &id, &pfile, true).await;
            assert_eq!(yes.status(), StatusCode::NO_CONTENT);
            assert_eq!(app.board.cards()[0].column, Column::Done);
            assert!(r.join("work.txt").exists());
            let _ = fs::remove_dir_all(r);
        }
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn merge_and_check_serialize_on_git_lock() {
        // 1) while a merge holds git_lock, starting a check is refused and the merge completes once released
        {
            let (r, pfile, _, board, id, _, _) = review_card_repo("lock-check-refused", "true");
            board.start_check_with(&id, &pfile, Duration::from_secs(5), Some(vec![])).unwrap();
            assert!(wait_check_done(&board, &id).await.ok);
            let app = test_app(board.clone());

            let lock = board.git_lock.lock().unwrap();
            let merge_task = tokio::spawn({
                let app = app.clone();
                let id = id.clone();
                let pfile = pfile.clone();
                async move { merge_card_with(&app, &id, &pfile, false).await }
            });

            let (code, Json(body)) = board.start_check_with(&id, &pfile, Duration::from_secs(5), Some(vec![])).unwrap_err();
            assert_eq!(code, StatusCode::CONFLICT);
            assert!(body["error"].as_str().unwrap_or("").contains("merge"), "{body}");

            drop(lock);
            let res = merge_task.await.unwrap();
            assert_eq!(res.status(), StatusCode::NO_CONTENT);
            assert_eq!(board.cards()[0].column, Column::Done);
            assert!(!board.check_running(&id));
            let _ = fs::remove_dir_all(r);
        }

        // 2) if a check becomes active before merge acquires git_lock, merge re-reads check_running inside the lock and refuses
        {
            let (r, pfile, _, board, id, _, _) = review_card_repo("lock-rereads-check", "true");
            let app = test_app(board.clone());
            let lock = board.git_lock.lock().unwrap();
            let merge_task = tokio::spawn({
                let app = app.clone();
                let id = id.clone();
                let pfile = pfile.clone();
                async move { merge_card_with(&app, &id, &pfile, true).await }
            });
            let (stop_tx, _stop_rx) = tokio::sync::watch::channel(false);
            let (_done_tx, done_rx) = tokio::sync::watch::channel(false);
            board.checks.lock().unwrap().insert(id.clone(), CheckRun { command: "true".into(), stop: stop_tx, done: done_rx });
            drop(lock);

            let res = merge_task.await.unwrap();
            assert_eq!(res.status(), StatusCode::CONFLICT);
            let body = resp_json(res).await;
            assert_eq!(body["error"].as_str(), Some("Stop the card's check first."));
            assert_eq!(board.cards()[0].column, Column::Review);
            board.checks.lock().unwrap().remove(&id);
            let _ = fs::remove_dir_all(r);
        }
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn merge_route_requires_write_guard_and_cookie() {
        let (r, _, _, board, id, _, _) = review_card_repo("merge-guard", "true");
        let app = test_app(board.clone());

        let mut foreign = HeaderMap::new();
        foreign.insert(header::ORIGIN, "http://evil.example".parse().unwrap());
        for headers in [HeaderMap::new(), foreign] {
            let res = merge_card(State(app.clone()), Path(id.clone()), headers, axum::body::Bytes::new()).await;
            assert_eq!(res.status(), StatusCode::FORBIDDEN);
        }
        assert_eq!(board.cards()[0].column, Column::Review);

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap().to_string();
        let routed_board = Arc::new(Board::load(r.join(".hi-ai/board.json"), &addr));
        let router = crate::gated(crate::routes(test_app(routed_board.clone())), &addr);
        tokio::spawn(async move { axum::serve(listener, router).await });

        let base = format!("http://{addr}");
        let client = reqwest::Client::builder().no_proxy().build().unwrap();
        let page_res = client.get(format!("{base}/board")).send().await.unwrap();
        let cookie = page_res.headers()[header::SET_COOKIE].to_str().unwrap().split(';').next().unwrap().to_string();

        let no_cookie = client.post(format!("{base}/board/{id}/merge")).header(header::ORIGIN, &base).header(header::CONTENT_TYPE, "application/json").body("{}").send().await.unwrap();
        assert_eq!(no_cookie.status(), reqwest::StatusCode::FORBIDDEN);

        let foreign_origin = client
            .post(format!("{base}/board/{id}/merge"))
            .header(header::COOKIE, &cookie)
            .header(header::ORIGIN, "http://evil.example")
            .header(header::CONTENT_TYPE, "application/json")
            .body("{}")
            .send()
            .await
            .unwrap();
        assert_eq!(foreign_origin.status(), reqwest::StatusCode::FORBIDDEN);
        assert_eq!(routed_board.cards()[0].column, Column::Review);

        let _ = fs::remove_dir_all(r);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn running_check_state_keeps_started_command_after_project_edit() {
        let (r, pfile, mut store, board, id, _, _) = review_card_repo("check-running-cmd", "sleep 5");
        board.start_check_with(&id, &pfile, Duration::from_secs(5), Some(vec![])).unwrap();
        projects::set_check(&mut store, "proj", "echo changed").unwrap();
        fs::write(&pfile, serde_json::to_vec_pretty(&store).unwrap()).unwrap();

        let app = test_app(board.clone());
        let resp = state(State(app), None).await;
        assert_eq!(resp.status(), StatusCode::OK);
        let body = resp_json(resp).await;
        assert_eq!(body["cards"][0]["check_running"].as_bool(), Some(true));
        assert_eq!(body["cards"][0]["check_running_command"].as_str(), Some("sleep 5"));

        board.stop_check(&id).await.unwrap();
        let _ = fs::remove_dir_all(r);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn round_four_is_refused_by_server_and_pastes_nothing() {
        let (r, pfile, _, board, id, wt, _) = review_card_repo("round-limit", "false");
        board.start_check_with(&id, &pfile, Duration::from_secs(5), Some(vec![])).unwrap();
        assert!(!wait_check_done(&board, &id).await.ok);
        let t = Term::spawn(&["cat".into()], Some(&wt), 4096, |_| {}).unwrap();
        board.put_term(&id, t.clone());
        let app = test_app(board);

        for want in 1..=ROUND_LIMIT {
            let res = round_card(State(app.clone()), Path(id.clone()), own_origin()).await;
            assert_eq!(res.status(), StatusCode::OK);
            let body = resp_json(res).await;
            assert_eq!(body["rounds"].as_u64(), Some(u64::from(want)));
        }
        app.board.edit(|cards| {
            if let Some(ck) = cards[0].check.as_mut() {
                ck.output = "ROUND_FOUR_MARKER".into();
                ck.after_round = ROUND_LIMIT;
            }
        });
        tokio::time::sleep(Duration::from_millis(100)).await;

        let res = round_card(State(app.clone()), Path(id), own_origin()).await;
        assert_eq!(res.status(), StatusCode::CONFLICT);
        let body = resp_json(res).await;
        assert_eq!(body["error"].as_str(), Some("Three rounds did not fix it. A person should look."));
        assert_eq!(app.board.cards()[0].rounds, ROUND_LIMIT);

        tokio::time::sleep(Duration::from_millis(100)).await;
        let seen = plain(&t.attach().0);
        assert!(seen.contains("Round 3 of 3"), "{seen}");
        assert!(!seen.contains("ROUND_FOUR_MARKER") && !seen.contains("Round 4"), "round 4 must paste nothing: {seen}");
        t.stop().await;
        let _ = fs::remove_dir_all(r);
    }

    #[test]
    fn board_and_projects_pages_have_check_and_round_ui() {
        let web = FsPath::new(env!("CARGO_MANIFEST_DIR")).join("web");
        let projects = fs::read_to_string(web.join("projects.html")).unwrap();
        for need in ["id=\"check_cmd\"", "Check command", "Save check", "/projects/check", "'check-' + p.id"] {
            assert!(projects.contains(need), "projects.html lacks {need}");
        }
        let board = fs::read_to_string(web.join("board.html")).unwrap();
        for need in [
            "Run check",
            "Stop check",
            "Send to the agent",
            "/check",
            "/check/stop",
            "/round",
            "/projects#check-",
            "Round ",
            "Three rounds did not fix it. A person should look.",
            "Check passed",
            "Check failed",
            "check_running_command",
            "ck.commit.slice(0, 7)",
            "commit not known",
            "The branch moved since this check.",
            "needs_confirm",
            "confirm: true",
            "hiaiAsk(",
            "Merge anyway?",
            "(c.rounds || 0) < (c.round_limit || 3)",
        ] {
            assert!(board.contains(need), "board.html lacks {need}");
        }
        for page in [&projects, &board] {
            for bad in ["confirm(", "alert(", "prompt("] {
                assert!(!page.contains(bad), "page must not call {bad}");
            }
        }
    }

    #[cfg(unix)]
    #[test]
    fn card_env_adds_git_hooks_only_for_worktree_and_survives_unwritable_hooks_dir() {
        use std::os::unix::fs::PermissionsExt;
        let base = std::env::temp_dir().join(format!("hiai-board-env-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(&base).unwrap();

        // (f) unwritable hooks folder (chmod 0555 and path under a file): prepare errors, card env omits git vars and returns a note
        let ro = base.join("ro");
        fs::create_dir_all(&ro).unwrap();
        fs::set_permissions(&ro, fs::Permissions::from_mode(0o555)).unwrap();
        if work::prepare_no_push_hooks_in(&ro).is_err() {
            let (env, note) = card_env_with("http://127.0.0.1:1/hook".into(), vec![], true, || work::prepare_no_push_hooks_in(&ro));
            assert!(env.iter().any(|(k, _)| *k == "HI_AI_HOOK"));
            assert!(!env.iter().any(|(k, _)| k.starts_with("GIT_CONFIG_")));
            assert!(note.as_deref().is_some_and(|n| n.starts_with(NO_PUSH_GUARD_NOTE)));
        }
        let _ = fs::set_permissions(&ro, fs::Permissions::from_mode(0o755));

        let file = base.join("blocker");
        fs::write(&file, "x").unwrap();
        let under_file = file.join("hooks");
        assert!(work::prepare_no_push_hooks_in(&under_file).is_err());
        let (env, note) = card_env_with("http://127.0.0.1:1/hook".into(), vec![], true, || work::prepare_no_push_hooks_in(&under_file));
        assert!(env.iter().any(|(k, _)| *k == "HI_AI_HOOK"));
        assert!(!env.iter().any(|(k, _)| k.starts_with("GIT_CONFIG_")), "expected no git env vars when hooks dir fails");
        assert!(note.as_deref().is_some_and(|n| n.starts_with(NO_PUSH_GUARD_NOTE)));

        // (g) writable hooks folder: sets the three vars for a card with a worktree, and none without; no note
        let hooks = base.join("hooks");
        let (with_wt, note_wt) = card_env_with("http://127.0.0.1:1/hook".into(), vec![], true, || work::prepare_no_push_hooks_in(&hooks));
        assert!(note_wt.is_none());
        let val = &with_wt.iter().find(|(k, _)| *k == "GIT_CONFIG_VALUE_0").unwrap().1;
        assert!(FsPath::new(val).is_absolute());
        assert_eq!(val, &hooks.display().to_string());
        assert!(with_wt.contains(&("GIT_CONFIG_COUNT", "1".to_string())));
        assert!(with_wt.contains(&("GIT_CONFIG_KEY_0", "core.hooksPath".to_string())));

        let (without_wt, note_no_wt) = card_env_with("http://127.0.0.1:1/hook".into(), vec![], false, || work::prepare_no_push_hooks_in(&hooks));
        assert!(note_no_wt.is_none());
        assert!(without_wt.iter().any(|(k, _)| *k == "HI_AI_HOOK"));
        assert!(!without_wt.iter().any(|(k, _)| k.starts_with("GIT_CONFIG_")));

        let _ = fs::remove_dir_all(base);
    }

    #[cfg(unix)]
    #[test]
    fn push_guard_note_hides_long_or_secret_errors() {
        let short = push_guard_note("permission denied.", &[]);
        assert_eq!(short, format!("{NO_PUSH_GUARD_NOTE} Reason: permission denied."));

        let long = push_guard_note(&"x".repeat(MAX_GUARD_ERR_CHARS + 1), &[]);
        assert_eq!(long, NO_PUSH_GUARD_NOTE);

        let multi = push_guard_note("line one\nline two", &[]);
        assert_eq!(multi, NO_PUSH_GUARD_NOTE);

        let aws_secret = ["AK", "IA", "IOSFODNN7EXAMPLE"].concat();
        let with_key = push_guard_note(&format!("bad {aws_secret}"), &[]);
        assert_eq!(with_key, NO_PUSH_GUARD_NOTE);
        assert!(!with_key.contains(&aws_secret));

        let with_priv = push_guard_note("cannot write /home/bluefjord/hooks", &["bluefjord".into()]);
        assert_eq!(with_priv, NO_PUSH_GUARD_NOTE);
        assert!(!with_priv.contains("bluefjord"));
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn start_card_sets_push_guard_note_only_when_hooks_fail() {
        let r = work::tests::repo("push-guard-note");
        let rs = r.display().to_string();
        let cfg_dir = r.join(".hi-ai");
        fs::create_dir_all(&cfg_dir).unwrap();
        let cfg_path = cfg_dir.join("agents.json");
        fs::write(&cfg_path, r#"{"agents":[{"name":"sleeper","command":["sleep","5"],"interactive":["sleep","5"],"models":[{"name":"m"}]}]}"#).unwrap();
        let app = Arc::new(App {
            graph: serde_json::from_str(crate::DEFAULT_GRAPH).unwrap(),
            brain: crate::Brain::Dry(Duration::ZERO),
            run: Default::default(),
            files: agent::Files { config: cfg_path, log: cfg_dir.join("log.jsonl") },
            usage: Default::default(),
            board: Arc::new(Board::load(cfg_dir.join("board.json"), "127.0.0.1:1")),
            phone: Default::default(),
        });

        let c1 = app.board.add("", "sleeper/m", Some(rs.clone()), false);
        let blocker = cfg_dir.join("blocker");
        fs::write(&blocker, "x").unwrap();
        let bad_hooks = blocker.join("hooks");
        start_with(&app, &c1.id, || work::prepare_no_push_hooks_in(&bad_hooks)).unwrap();
        let card1 = app.board.cards().into_iter().find(|c| c.id == c1.id).unwrap();
        assert_eq!(card1.column, Column::Running);
        assert!(card1.note.as_deref().is_some_and(|n| n.starts_with(NO_PUSH_GUARD_NOTE)), "{:?}", card1.note);

        let c2 = app.board.add("", "sleeper/m", Some(rs), false);
        let good_hooks = cfg_dir.join("hooks");
        start_with(&app, &c2.id, || work::prepare_no_push_hooks_in(&good_hooks)).unwrap();
        let card2 = app.board.cards().into_iter().find(|c| c.id == c2.id).unwrap();
        assert_eq!(card2.column, Column::Running);
        assert_eq!(card2.note, None);

        app.board.stop_all().await;
        let _ = fs::remove_dir_all(r);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn poisoned_git_lock_returns_error_for_check_and_merge() {
        let (r, pfile, _, board, id, _, _) = review_card_repo("poisoned-git-lock", "true");
        let app = test_app(board.clone());

        let poison = board.clone();
        let _ = std::thread::spawn(move || {
            let _g = poison.git_lock.lock().unwrap();
            panic!("boom");
        })
        .join();
        assert!(board.git_lock.is_poisoned());

        let (code, Json(body)) = board.start_check_with(&id, &pfile, Duration::from_secs(5), Some(vec![])).unwrap_err();
        assert_eq!(code, StatusCode::INTERNAL_SERVER_ERROR);
        let msg = body["error"].as_str().unwrap_or("");
        assert_eq!(msg, POISONED_GIT_LOCK);
        assert!(!msg.contains("A merge is running"));
        assert!(board.git_lock.is_poisoned(), "poison must not be cleared silently");

        let res = merge_card_with(&app, &id, &pfile, true).await;
        assert_eq!(res.status(), StatusCode::INTERNAL_SERVER_ERROR);
        let mbody = resp_json(res).await;
        let mmsg = mbody["error"].as_str().unwrap_or("");
        assert_eq!(mmsg, POISONED_GIT_LOCK);
        assert!(!mmsg.contains("A merge is running"));
        assert!(board.git_lock.is_poisoned(), "poison must not be cleared silently");

        let _ = fs::remove_dir_all(r);
    }
}
