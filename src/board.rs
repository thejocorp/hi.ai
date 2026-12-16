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
    collections::{HashMap, HashSet},
    fs,
    io::{BufRead, BufReader},
    path::{Path as FsPath, PathBuf},
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        Arc, Mutex,
    },
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

#[cfg(test)]
mod flow_tests;
mod once;
pub mod pictures;
pub mod testset;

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
/// a preview that nobody stopped ends after this long
pub const PREVIEW_LIMIT: Duration = Duration::from_secs(2 * 60 * 60);
/// previews that may run at once on this computer
const MAX_PREVIEWS: usize = 2;
const MAX_LINKS: usize = 10;
/// the part of the agent's terminal output that is searched for links
const LINK_TEXT_CHARS: usize = 64 * 1024;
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
    /// the brief written by the lead and edited by the person; when set, the builder gets it instead of the task
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub brief: Option<String>,
    /// seconds the agent has run on this card, without the run that is going on now (cards from before this was kept have none)
    #[serde(default, skip_serializing_if = "is_zero_u64")]
    pub work_secs: u64,
    /// when the run that is going on began
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub work_since: Option<i64>,
    /// the span of each finished run on this card, one per round; cards from before this was kept have none
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub round_runs: Vec<RoundRun>,
    /// commit the card's worktree starts from; None means HEAD when it starts
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
    /// id of the test run this card belongs to; kept apart from the board
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub test: Option<String>,
    /// the card waits for its agent's usage (see `follow_usage`)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hold: Option<Hold>,
    /// working mode ("plan", "build" or "review") the agent starts in
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mode: Option<String>,
}

/// What a card waits for: a start that was refused, or a round that was not sent, because the agent's usage said stop
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Hold {
    pub round: bool,
    /// unix seconds when the agent can work again; none when hi.ai does not know
    pub until: Option<u64>,
}

fn is_zero_u64(n: &u64) -> bool {
    *n == 0
}

fn now_secs() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(0))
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
/// S135: a finished plan is read aloud whole, so its question keeps far more than other details
const MAX_PLAN: usize = 20_000;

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
            // read before `tool` moves into the question
            detail: match v["tool_input"]["plan"].as_str() {
                Some(plan) if t == "ExitPlanMode" => plan.chars().take(MAX_PLAN).collect(),
                _ => key_detail(&v["tool_input"]),
            },
            tool,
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

/// a card's preview server: nothing of it is saved, it dies with hi.ai and with its card
struct PreviewState {
    port: u16,
    up: AtomicBool,
    /// why it ended and the last lines it printed
    ended: Mutex<Option<(String, String)>>,
}

struct PreviewRun {
    state: Arc<PreviewState>,
    stop: tokio::sync::watch::Sender<bool>,
    done: tokio::sync::watch::Receiver<bool>,
}

/// size and modified time of a file: enough to tell that a record changed
type Stamp = (u64, Option<SystemTime>);

type SeenSession = (Option<Stamp>, Instant, Result<session::Session, String>);

/// what the costs page read last: the answer, the agent log, and each card's session record with the stamp it was read at
#[derive(Default)]
struct CostsSeen {
    answer: Option<(Instant, Value)>,
    log: Option<(Stamp, String)>,
    sessions: HashMap<String, SeenSession>,
}

/// how long a costs answer is kept, and how long a Hermes session export (a process per card, no file to stamp) is kept
const COSTS_KEEP: Duration = Duration::from_secs(5);
const EXPORT_KEEP: Duration = Duration::from_secs(30);

pub struct Board {
    pub path: PathBuf,
    /// host:port the server listens on; the only origin allowed to drive a terminal
    pub addr: String,
    cards: Mutex<Vec<Card>>,
    terms: Mutex<HashMap<String, Arc<Term>>>,
    checks: Mutex<HashMap<String, CheckRun>>,
    previews: Mutex<HashMap<String, PreviewRun>>,
    /// card id to the secret in its HI_AI_HOOK address
    tokens: Mutex<HashMap<String, String>>,
    /// cards whose brief is being written by the lead right now
    brief_writes: Mutex<HashSet<String>>,
    /// one merge at a time, so two cards never fight over the checkout
    git_lock: Mutex<()>,
    /// the test set file is read, changed and written under this
    sets_lock: Mutex<()>,
    /// the stop signal of the test run that is going on; only one runs at a time
    test_run: Mutex<Option<tokio::sync::watch::Sender<bool>>>,
    /// one automatic check at a time across the board: a check can be a full build
    auto_slot: Arc<tokio::sync::Semaphore>,
    /// the costs page: one reader at a time, and what it read last
    costs_run: tokio::sync::Mutex<()>,
    costs_seen: Mutex<CostsSeen>,
    next_question: AtomicU64,
    /// agents.json, set by the server: a round is held back by the usage of the agents in it
    config: std::sync::OnceLock<PathBuf>,
    /// set when board.json could not be read: what happened, for the board page
    notice: Option<String>,
    frozen: bool,
    /// bumps after every card edit or terminal registration so waiters wake without polling
    changed: tokio::sync::watch::Sender<u64>,
}

impl Board {
    pub fn set_config(&self, path: PathBuf) {
        let _ = self.config.set(path);
    }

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
        let had_test = cards.iter().any(|c| c.test.is_some());
        for c in cards.iter().filter(|c| c.test.is_some()) {
            let _ = drop_card_tree(c);
        }
        cards.retain(|c| c.test.is_none());
        // shortcut: a run that a restart cut off is counted until the board file was last saved; the exact end is not known
        let saved_at = fs::metadata(&path).and_then(|m| m.modified()).ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(0));
        for c in cards.iter_mut() {
            if let Some(since) = c.work_since.take() {
                c.work_secs += u64::try_from(saved_at - since).unwrap_or(0);
                c.round_runs.push(RoundRun { start: since, end: saved_at });
            }
        }
        for c in cards.iter_mut().filter(|c| c.column == Column::Running) {
            c.column = Column::Review;
            c.questions.clear();
            // the agent died with the server: save what it left, like the normal exit does
            if let Some(p) = c.worktree.as_deref().filter(|p| std::path::Path::new(p).is_dir()) {
                match work::commit_work(p, &c.task, c.branch.as_deref()) {
                    Ok(saved) => {
                        c.head = Some(saved.head);
                        c.note = left_out_note(&saved.left_out).or(c.note.take());
                    }
                    Err(e) => c.note = Some(format!("The agent's work could not be saved as a commit: {e}")),
                }
            }
        }
        // shortcut: when the file could not even be moved aside, saving stays off, so it is never overwritten; fix the file and restart
        let frozen = notice.is_some() && path.exists();
        let board = Board {
            path,
            addr: addr.into(),
            cards: Mutex::new(cards),
            terms: Mutex::new(HashMap::new()),
            checks: Mutex::new(HashMap::new()),
            previews: Mutex::new(HashMap::new()),
            tokens: Mutex::new(HashMap::new()),
            brief_writes: Mutex::new(HashSet::new()),
            git_lock: Mutex::new(()),
            sets_lock: Mutex::new(()),
            test_run: Mutex::new(None),
            auto_slot: Arc::new(tokio::sync::Semaphore::new(1)),
            costs_run: Default::default(),
            costs_seen: Default::default(),
            next_question: AtomicU64::new(1),
            config: Default::default(),
            notice,
            frozen,
            changed: tokio::sync::watch::channel(0).0,
        };
        board.end_cut_off_runs();
        if had_test {
            let keep = board.cards();
            board.save(&keep);
        }
        board
    }

    fn save(&self, cards: &[Card]) {
        if self.frozen {
            return;
        }
        // a board that cannot be saved must not stop the work
        let _ = crate::savefile::save(&self.path, cards);
    }

    /// change the cards and save
    fn edit<T>(&self, f: impl FnOnce(&mut Vec<Card>) -> T) -> T {
        let mut cards = self.cards.lock().unwrap();
        let out = f(&mut cards);
        self.save(&cards);
        drop(cards);
        self.changed.send_modify(|n| *n = n.wrapping_add(1));
        out
    }

    pub fn cards(&self) -> Vec<Card> {
        self.cards.lock().unwrap().clone()
    }

    /// stops every live terminal (TERM, then KILL) and running check, and gives exit handlers a moment to save the work
    pub async fn stop_all(&self) {
        // a test run goes first, or it would start the next task as the terminals end
        self.stop_test_run();
        let previews: Vec<_> = self
            .previews
            .lock()
            .unwrap()
            .values()
            .map(|r| {
                let _ = r.stop.send(true);
                r.done.clone()
            })
            .collect();
        for mut done in previews {
            let _ = tokio::time::timeout(Duration::from_secs(4), wait_flag(&mut done)).await;
        }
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
        let _ = tokio::time::timeout(Duration::from_secs(10), async {
            for t in &live {
                t.wait_done().await;
            }
        })
        .await;
    }

    /// the agent's work as a commit on the card's own branch, under the board's git lock like a merge
    fn save_work(&self, worktree: &str, task: &str, branch: Option<&str>) -> Result<work::Saved, String> {
        let _one = self.git_lock.lock().map_err(|_| POISONED_GIT_LOCK.to_string())?;
        work::commit_work(worktree, task, branch)
    }

    pub fn check_running(&self, id: &str) -> bool {
        self.checks.lock().unwrap().contains_key(id)
    }

    pub fn check_running_command(&self, id: &str) -> Option<String> {
        self.checks.lock().unwrap().get(id).map(|r| r.command.clone())
    }

    pub fn brief_writing(&self, id: &str) -> bool {
        self.brief_writes.lock().unwrap().contains(id)
    }

    pub(crate) fn term(&self, id: &str) -> Option<Arc<Term>> {
        self.terms.lock().unwrap().get(id).cloned()
    }

    /// a terminal that is not a card (the setup page's installs); the same socket route and stop_all serve it
    pub(crate) fn put_term(&self, id: &str, t: Arc<Term>) {
        self.terms.lock().unwrap().insert(id.into(), t);
        self.changed.send_modify(|n| *n = n.wrapping_add(1));
    }

    #[allow(clippy::too_many_arguments, reason = "one argument per field of a new card; both callers name each one")]
    fn add_card(&self, task: &str, agent: &str, folder: Option<String>, session: bool, model: Option<String>, from: Option<String>, test: Option<String>) -> Card {
        self.edit(|cards| {
            // an id is never handed out twice, so a removed card's pictures, agy log and branch never pass to a new card
            let last_at = self.path.with_extension("last-id");
            let last = fs::read_to_string(&last_at).ok().and_then(|s| s.trim().parse::<u64>().ok()).unwrap_or(0);
            let n = cards.iter().filter_map(|c| c.id.strip_prefix('c')?.parse::<u64>().ok()).max().unwrap_or(0).max(last) + 1;
            if let Some(d) = last_at.parent() {
                let _ = fs::create_dir_all(d);
            }
            let _ = fs::write(&last_at, n.to_string());
            let created = now_secs();
            let c = Card {
                id: format!("c{n}"),
                task: task.into(),
                agent: agent.into(),
                folder,
                column: Column::Backlog,
                findings: vec![],
                exit: None,
                created,
                work_secs: 0,
                work_since: None,
                round_runs: vec![],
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
                model,
                profile: None,
                check: None,
                rounds: 0,
                brief: None,
                from,
                test,
                hold: None,
                mode: None,
            };
            cards.push(c.clone());
            c
        })
    }

    pub fn add(&self, task: &str, agent: &str, folder: Option<String>, session: bool) -> Card {
        self.add_card(task, agent, folder, session, None, None, None)
    }

    pub(crate) fn add_test(&self, run: &str, task: &str, agent: &str, folder: &str, model: Option<String>, from: &str) -> Card {
        self.add_card(task, agent, Some(folder.into()), false, model, Some(from.into()), Some(run.into()))
    }

    /// Removes a test card along with its worktree, branch, terminal and hook token; blocks on the git lock.
    pub(crate) fn remove_test_card(&self, id: &str) -> Result<(), String> {
        let _one = self.git_lock.lock().map_err(|_| POISONED_GIT_LOCK.to_string())?;
        let card = { self.cards.lock().unwrap().iter().find(|c| c.id == id).cloned() }.ok_or_else(|| "No such card.".to_string())?;
        if card.test.is_none() {
            return Err("Only a test card can be removed this way.".into());
        }
        drop_card_tree(&card)?;
        self.edit(|cards| cards.retain(|c| c.id != id));
        self.terms.lock().unwrap().remove(id);
        self.tokens.lock().unwrap().remove(id);
        Ok(())
    }
}

fn drop_card_tree(c: &Card) -> Result<(), String> {
    if let (Some(repo), Some(path), Some(branch)) = (&c.repo, &c.worktree, &c.branch) {
        work::drop_tree(repo, path, branch, true)?;
    }
    Ok(())
}

type Reply = (StatusCode, Json<Value>);

fn fail(code: StatusCode, msg: impl Into<String>) -> Reply {
    (code, Json(json!({"error": msg.into()})))
}

/// files a person would lose with the card's folder, as a short list
fn loose_list(files: &[String]) -> String {
    let more = files.len().saturating_sub(5);
    let more = if more > 0 { format!(" and {more} more") } else { String::new() };
    format!("{}{more}", files.iter().take(5).cloned().collect::<Vec<_>>().join(", "))
}

/// the card's line for new files that look like secrets and stayed out of the commit
fn left_out_note(files: &[String]) -> Option<String> {
    if files.is_empty() {
        return None;
    }
    let more = files.len().saturating_sub(5);
    let more = if more > 0 { format!(" and {more} more") } else { String::new() };
    Some(format!("Left out of the commit: {}{more}. These look like secrets.", files.iter().take(5).map(|f| work::plain_name(f)).collect::<Vec<_>>().join(", ")))
}

/// the phone notice for the same moment, when the person set an address (phone.rs); off by default
fn notice_phone(c: &Card, who: &str) {
    let Some(address) = crate::phone::notice_address(&crate::agent::config_dir()) else { return };
    let project = card_project(&projects::load(&projects::path()), c).map(|p| p.name).filter(|n| !n.trim().is_empty());
    crate::phone::send_notice_in_thread(address, crate::phone::notice_text(who, project.as_deref()));
}

/// a desktop notice that a card waits for the person
/// shortcut: Linux only (notify-send); macOS and Windows come with the window for every system (S65)
fn notice(c: &Card, exe: Option<String>) {
    if cfg!(test) || c.agent.starts_with("shell/") {
        return;
    }
    let who = exe.filter(|e| !e.is_empty()).unwrap_or_else(|| c.agent.trim_start_matches("cli/").split('/').next().unwrap_or_default().to_string());
    notice_phone(c, &who);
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

/// once a second: a card whose agent went quiet after working waits for the person; typing or new work clears it.
/// The quiet guess only lights that mark: it is never a turn end, so no commit, check or round follows from it.
pub async fn watch_waits(board: Arc<Board>) {
    let mut every = tokio::time::interval(Duration::from_secs(1));
    loop {
        every.tick().await;
        board.reap_previews();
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
async fn file_view(State(app): State<Arc<App>>, Path(id): Path<String>, Query(q): Query<HashMap<String, String>>) -> Response {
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

/// one changed file before and after, for the side by side view: the base and the branch, or for a session the last
/// commit and the folder
async fn diff_file(State(app): State<Arc<App>>, Path(id): Path<String>, Query(q): Query<HashMap<String, String>>) -> Response {
    let Some(c) = app.board.cards().into_iter().find(|c| c.id == id) else {
        return fail(StatusCode::NOT_FOUND, "No such card.").into_response();
    };
    let path = q.get("path").cloned().unwrap_or_default();
    if path.is_empty() || path.starts_with('/') || path.split('/').any(|s| s == "..") || path.contains('\0') {
        return fail(StatusCode::BAD_REQUEST, "Give a path inside the project.").into_response();
    }
    if work::secret_looking(&path) {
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
    if work::secret_looking(&p.to_string_lossy()) {
        return Err(format!("{rel} may hold keys, so hi.ai does not show it."));
    }
    let meta = fs::metadata(&p).map_err(|e| e.to_string())?;
    if !meta.is_file() || meta.len() > 2_000_000 {
        return Err(format!("{rel} is not a file up to 2 MB."));
    }
    String::from_utf8(fs::read(&p).map_err(|e| e.to_string())?).map_err(|_| format!("{rel} is not text."))
}

/// a card's model must be one of Setup's model servers; nothing is started or asked here (the start does that)
fn model_known(cfg: &agent::Config, key: &str) -> Result<(), String> {
    let spec = cfg.resolve(key)?;
    flag(&spec.command, "--endpoint").filter(|_| spec.command.get(1).is_some_and(|a| a == "ask")).map(|_| ()).ok_or_else(|| format!("{key} is not one of Setup's model servers."))
}

/// S64: the variables that put a pane on one of Setup's model servers. Claude Code gets its own (the Messages API at
/// the server's root, the key as a bearer token, the model for its main and its small jobs) and loses the person's
/// Anthropic key and cloud switches; any other agent gets the OpenAI ones. The key comes from the keyring or its
/// file, never from the page.
// shortcut: only Claude Code's variables are checked against a real agent; others read OPENAI_* in their own ways
pub(crate) async fn model_env(cfg: &agent::Config, key: &str, claude: bool, relay: &str) -> Result<Vec<(&'static str, String)>, String> {
    let spec = cfg.resolve(key)?;
    let arg = |f: &str| flag(&spec.command, f);
    let base = arg("--endpoint").filter(|_| spec.command.get(1).is_some_and(|a| a == "ask")).ok_or_else(|| format!("{key} is not one of Setup's model servers."))?;
    crate::local::ensure_for_endpoint(&base).await?;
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
        let (root_own, id_own, token_own) = (root.to_string(), id.clone(), token.clone());
        let extra = header_lines(&crate::keytest::headers_of_command(&spec.command)?);
        let (window, list) = tokio::task::spawn_blocking(move || server_window(&root_own, &id_own, &token_own, &extra, WINDOW_WAIT)).await.map_err(|e| e.to_string())?;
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

/// a server's saved headers as raw request lines, for the plain socket probe
fn header_lines(h: &reqwest::header::HeaderMap) -> String {
    h.iter().filter_map(|(k, v)| Some(format!("{k}: {}\r\n", v.to_str().ok()?))).collect()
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
pub(crate) const CLAUDE_MIN_WINDOW: u64 = 32_768;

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
fn http(root: &str, method: &str, path: &str, token: &str, extra: &str, body: &str, until: std::time::Instant) -> Option<(u16, String)> {
    use std::{
        io::{Read, Write},
        net::{TcpStream, ToSocketAddrs},
    };
    let rest = root.strip_prefix("http://")?;
    let (host, prefix) = rest.split_once('/').map_or((rest, ""), |(h, p)| (h, p));
    let has_port = host.rsplit_once(':').is_some_and(|(_, p)| !p.is_empty() && p.chars().all(|c| c.is_ascii_digit()));
    let at = if has_port { host.to_string() } else { format!("{host}:80") };
    let left = || until.checked_duration_since(std::time::Instant::now()).filter(|d| !d.is_zero());
    // every address of the name in turn: localhost is often ::1 first while the server listens on 127.0.0.1 only
    let mut s = at.to_socket_addrs().ok()?.find_map(|a| TcpStream::connect_timeout(&a, left()?.min(Duration::from_secs(1))).ok())?;
    s.set_read_timeout(Some(left()?)).ok()?;
    let path = if prefix.is_empty() { path.to_string() } else { format!("{prefix}/{path}") };
    let auth = if token.is_empty() { String::new() } else { format!("Authorization: Bearer {token}\r\nx-api-key: {token}\r\nanthropic-version: 2023-06-01\r\n") };
    let head = format!("{method} /{path} HTTP/1.0\r\nHost: {host}\r\n{auth}{extra}Content-Type: application/json\r\nContent-Length: {}\r\n\r\n", body.len());
    s.write_all(format!("{head}{body}").as_bytes()).ok()?;
    let mut out = String::new();
    s.read_to_string(&mut out).ok()?;
    let code = out.split_whitespace().nth(1)?.parse().ok()?;
    Some((code, out.split_once("\r\n\r\n").map_or("", |b| b.1).to_string()))
}

fn list_entry_window(listed: &Value, model: &str) -> Option<u64> {
    listed["data"].as_array()?.iter().find(|m| m["id"] == model).and_then(|m| m["context_length"].as_u64().or_else(|| m["max_model_len"].as_u64())).filter(|&n| n > 0)
}

/// Context window for `model` from a model server's `GET <base>/models`, read-only and plain HTTP (2 s timeout),
/// cached per base + model so polling never wakes a sleeping model or stalls on an unreachable server.
// shortcut: reads only `context_length` / `max_model_len` from GET <base>/models over plain HTTP; does not probe /props or wake sleeping models
pub(crate) fn models_window(base: &str, model: &str) -> Option<u64> {
    let base = base.trim().trim_end_matches('/');
    if !base.starts_with("http://") || model.is_empty() {
        return None;
    }
    type Seen = HashMap<(String, String), (Instant, Option<u64>)>;
    static CACHE: std::sync::OnceLock<Mutex<Seen>> = std::sync::OnceLock::new();
    let cache = CACHE.get_or_init(Default::default);
    let key = (base.to_string(), model.to_string());
    if let Some((at, w)) = cache.lock().unwrap().get(&key) {
        let ttl = if w.is_some() { Duration::from_secs(60) } else { Duration::from_secs(15) };
        if at.elapsed() < ttl {
            return *w;
        }
    }
    let w = models_window_at(base, model, Duration::from_secs(2));
    cache.lock().unwrap().insert(key, (Instant::now(), w));
    w
}

fn models_window_at(base: &str, model: &str, wait: Duration) -> Option<u64> {
    let until = Instant::now() + wait;
    let (code, body) = http(base, "GET", "models", "", "", "", until)?;
    if code >= 400 {
        return None;
    }
    let v = serde_json::from_str::<Value>(&body).ok()?;
    list_entry_window(&v, model)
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
fn server_window(root: &str, model: &str, token: &str, extra: &str, wait: Duration) -> (Window, String) {
    if !root.starts_with("http://") {
        return (Window::Unsaid, String::new());
    }
    let until = std::time::Instant::now() + wait;
    let json_of = |a: &Option<(u16, String)>| a.as_ref().filter(|(c, _)| *c < 500).and_then(|(_, b)| serde_json::from_str::<Value>(b).ok());
    let n_ctx = |a: &Option<(u16, String)>| json_of(a).and_then(|v| v["default_generation_settings"]["n_ctx"].as_u64()).filter(|n| *n > 0);
    let listed = http(root, "GET", "v1/models", token, extra, "", until);
    let ids: Vec<String> = json_of(&listed).and_then(|v| v["data"].as_array().map(|a| a.iter().filter_map(|m| m["id"].as_str().map(String::from)).collect())).unwrap_or_default();
    let several = ids.len() > 1 && ids.iter().any(|i| i == model);
    let first = if several { None } else { http(root, "GET", "props", token, extra, "", until) };
    if let Some(n) = n_ctx(&first) {
        return (Window::Known(n), String::new());
    }
    // a llama.cpp server serves its one model under any name; a gate with several picks by name
    let list = if ids.is_empty() || ids.iter().any(|i| i == model) { String::new() } else { format!(" Its model list has {}, not {model}.", ids.join(", ")) };
    if let Some(n) = json_of(&listed).filter(|_| !several).and_then(|v| list_entry_window(&v, model)) {
        return (Window::Known(n), list);
    }
    let wake = json!({"model": model, "max_tokens": 1, "messages": [{"role": "user", "content": "hi"}]}).to_string();
    // a gate with several models switches on an OpenAI chat request that names one; a Messages request (Claude Code's
    // form) goes to whatever it has loaded
    let woke = http(root, "POST", if several { "v1/chat/completions" } else { "v1/messages" }, token, extra, &wake, until);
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
        let now = http(root, "GET", "props", token, extra, "", until);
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

struct RelayReq {
    tok: String,
    name: String,
    rest: String,
    q: Option<String>,
    method: Method,
    headers: HeaderMap,
    body: Body,
}

/// S64: a claude pane on one of Setup's model servers talks to it through here. The request goes on unchanged but
/// for fold_system; the answer streams back as it comes. Only for agents in hi.ai's terminals: the address holds the
/// pane's own secret, like its hooks' address.
pub async fn relay(State(app): State<Arc<App>>, Path((tok, name, rest)): Path<(String, String, String)>, RawQuery(q): RawQuery, method: Method, headers: HeaderMap, body: Body) -> Response {
    relay_with(app, RelayReq { tok, name, rest, q, method, headers, body }, |root| async move { crate::local::ensure_for_endpoint(&root).await }).await
}

async fn relay_with<F, Fut>(app: Arc<App>, req: RelayReq, ensure_fn: F) -> Response
where
    F: FnOnce(String) -> Fut,
    Fut: std::future::Future<Output = Result<(), String>>,
{
    let RelayReq { tok, name, rest, q, method, headers, body } = req;
    if !app.board.tokens.lock().unwrap().values().any(|t| crate::phone::same(t, &tok)) {
        return fail(StatusCode::FORBIDDEN, "Only an agent in a hi.ai terminal uses this.").into_response();
    }
    let cfg_path = app.files.config.clone();
    let name_find = name.clone();
    // the server's own headers (saved with it in Setup) go on every request, over the agent's
    let Some((root, own_headers)) = tokio::task::spawn_blocking(move || {
        let c = agent::Config::load(&cfg_path).ok()?;
        let root = server_root(&c, &name_find)?;
        let own = c.agents.iter().find(|a| a.name == name_find).and_then(|a| crate::keytest::headers_of_command(&a.command).ok()).unwrap_or_default();
        Some((root, own))
    })
    .await
    .ok()
    .flatten() else {
        return fail(StatusCode::NOT_FOUND, format!("Setup has no model server '{name}'.")).into_response();
    };
    if let Err(e) = ensure_fn(root.clone()).await {
        return fail(StatusCode::BAD_GATEWAY, format!("The model server {name} could not start: {e}")).into_response();
    }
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
    req = req.headers(own_headers);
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
    // the model behind each role, as a person reads it (names.rs): the catalogue and the agents' own settings
    let (cat, home, hermes) = (crate::names::catalog(), crate::budget::home_dir(), session::hermes_root());
    let shown = |cmd: &[String]| {
        let v = crate::names::view(cmd, &cat, &home, &hermes);
        (crate::names::short(&v), crate::names::long(&v), v)
    };
    for a in &cfg.agents {
        for m in &a.models {
            let key = format!("{}/{}", a.name, m.name);
            let spec = cfg.resolve_interactive(&key);
            let steer = spec.as_ref().is_ok_and(steers);
            let exe = exe_of(a.interactive.as_deref().unwrap_or(&a.command));
            let (short, long, view) = shown(&spec.as_ref().map(|s| s.command.clone()).unwrap_or_else(|_| cfg.resolve(&key).map(|s| s.command).unwrap_or_default()));
            agents.push(json!({"key": key, "ok": spec.is_ok(), "why": spec.err(), "exe": exe, "steer": steer, "shows": format!("{exe} · {short}"), "about": long, "model": view}));
        }
    }
    // installed agents from hi.ai's directory that agents.json does not cover yet
    let path = std::env::var_os("PATH").unwrap_or_default();
    for c in crate::catalog::all() {
        let covered = agents.iter().any(|a| a["exe"] == c.bin);
        if !covered && c.group != crate::catalog::Group::Shell && crate::verify::installed(c.bin, &path) {
            let key = format!("cli/{}", c.bin);
            let steer = cfg.resolve_interactive(&key).is_ok_and(|s| steers(&s));
            agents.push(json!({"key": key, "ok": true, "why": null, "exe": c.bin, "name": c.name, "steer": steer, "shows": format!("{} · {}", c.bin, crate::names::short(&json!({}))), "about": crate::names::long(&json!({"own": true}))}));
        }
    }
    if cfg.agent("shell").is_none() {
        let sh = cfg.resolve_interactive(agent::SHELL).map(|s| s.command).unwrap_or_default();
        agents.push(json!({"key": agent::SHELL, "ok": true, "why": null, "exe": exe_of(&sh), "shows": exe_of(&sh)}));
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
    let raw_cards: Vec<Card> = app.board.cards().into_iter().filter(|c| c.test.is_none()).collect();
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
            let hooks = c.hooked || spec.as_ref().is_ok_and(|s| s.hooks.is_some());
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
            v["why_not"] = json!(spec.as_ref().err());
            v["live"] = json!(live);
            v["has_term"] = json!(has_term);
            // Close asks first only when something runs in the terminal: an agent, or a program in a shell
            v["busy"] = json!(live && app.board.term(&c.id).is_some_and(|t| !c.agent.starts_with("shell") || t.foreground_busy()));
            v["check_running"] = json!(check_running);
            v["brief_writing"] = json!(app.board.brief_writing(&c.id));
            if let Some(cmd) = check_running_command {
                v["check_running_command"] = json!(cmd);
            }
            v["round_limit"] = json!(ROUND_LIMIT);
            v["hooks"] = json!(hooks);
            if let Some(pv) = app.board.preview_view(&c.id) {
                v["preview"] = pv;
            }
            v["pictures"] = json!(pictures::widths(&app, &c.id));
            if let Some(p) = proj {
                v["preview_command"] = json!(p.preview_command);
                v["project_id"] = json!(p.id);
                v["project_name"] = json!(p.name);
                v["check_command"] = json!(p.check_command);
                v["auto_rounds"] = json!(p.auto_rounds);
                v["once_builders"] = json!(p.once_builders);
            }
            (v["runs"], v["local"]) = (runs, local);
            if c.profile.is_none() && named.is_some() {
                v["profile"] = json!(named);
            }
            let cmd = spec.as_ref().map(|s| s.command.clone()).unwrap_or_default();
            let (short, long, _) = shown(&cmd);
            v["shows"] = json!(match (cmd.is_empty(), c.agent.starts_with("shell")) {
                (true, _) => c.agent.clone(),
                (false, true) => exe_of(&cmd),
                (false, false) => format!("{} · {short}", exe_of(&cmd)),
            });
            v["about"] = json!(long);
            v
        })
        .collect();
    // Hermes's profiles, for a picker next to the model's when there are several
    let (profiles, sticky) = match agents.iter().any(|a| a["exe"] == "hermes") {
        true => session::hermes_profiles(&session::hermes_root()),
        false => (vec![], String::new()),
    };
    Json(json!({"cards": cards, "agents": agents, "models": models, "model_names": crate::names::names(&cat), "config": app.files.config.display().to_string(),
        "profiles": if profiles.len() > 1 { profiles } else { vec![] }, "sticky_profile": sticky,
        "terminals": term::is_loopback(&app.board.addr), "read_only": watch.is_some(), "notice": app.board.notice}))
    .into_response()
}

#[derive(Deserialize)]
pub struct NewReq {
    #[serde(default)]
    task: String,
    #[serde(default)]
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
    /// commit to start the card's worktree from
    #[serde(default)]
    from: Option<String>,
    /// working mode ("plan", "build" or "review")
    #[serde(default)]
    mode: Option<String>,
}

async fn new_card(State(app): State<Arc<App>>, Json(req): Json<NewReq>) -> Response {
    new_card_with(app, req, &projects::path()).await
}

pub(crate) async fn new_card_with(app: Arc<App>, req: NewReq, projects_path: &FsPath) -> Response {
    let task = req.task.trim();
    if (task.is_empty() && !req.session) || task.chars().count() > MAX_TASK_CHARS {
        return fail(StatusCode::BAD_REQUEST, format!("The task must be 1 to {MAX_TASK_CHARS} characters.")).into_response();
    }
    let folder = req.folder.map(|f| f.trim().to_string()).filter(|f| !f.is_empty());
    if let Some(f) = &folder {
        if !std::path::Path::new(f).is_dir() {
            return fail(StatusCode::BAD_REQUEST, format!("The folder '{f}' does not exist.")).into_response();
        }
    }
    let agent = {
        let asked = req.agent.trim();
        if !asked.is_empty() {
            asked.to_string()
        } else {
            let store = projects::load(projects_path);
            folder.as_deref().map(projects::expand).and_then(|p| projects::for_folder_in(&store, &p)).map(|p| p.roles.builder.trim().to_string()).filter(|b| !b.is_empty()).unwrap_or_default()
        }
    };
    if agent.is_empty() {
        return fail(StatusCode::BAD_REQUEST, "Pick an agent, or set the project's builder on the Projects page.").into_response();
    }
    let cfg = match agent::Config::load(&app.files.config) {
        Ok(c) => c,
        Err(e) => return fail(StatusCode::INTERNAL_SERVER_ERROR, e).into_response(),
    };
    // an agent without a terminal command is allowed: the card says why it cannot start
    if let Err(e) = cfg.resolve(&agent).or_else(|e| cfg.resolve_interactive(&agent).map_err(|_| e)) {
        return fail(StatusCode::BAD_REQUEST, e).into_response();
    }
    let model = req.model.map(|m| m.trim().to_string()).filter(|m| !m.is_empty());
    let spec = cfg.resolve_interactive(&agent).ok();
    let exe = spec.as_ref().map_or(agent.clone(), |s| exe_of(&s.command));
    if let Some(m) = &model {
        if !spec.as_ref().is_some_and(steers) {
            return fail(StatusCode::BAD_REQUEST, format!("{exe} reads its model from its own settings, so hi.ai cannot put it on a model server. Open it on its own sign-in.")).into_response();
        }
        if let Err(e) = model_known(&cfg, m) {
            return fail(StatusCode::BAD_REQUEST, e).into_response();
        }
    }
    let profile = req.profile.map(|p| p.trim().to_string()).filter(|p| !p.is_empty());
    if let Some(p) = &profile {
        if exe != "hermes" || !session::hermes_profiles(&session::hermes_root()).0.contains(p) {
            return fail(StatusCode::BAD_REQUEST, format!("Hermes has no profile '{p}'.")).into_response();
        }
    }
    let mode = req.mode.map(|m| m.trim().to_string()).filter(|m| !m.is_empty());
    if let Some(m) = &mode {
        if !matches!(m.as_str(), "plan" | "build" | "review") {
            return fail(StatusCode::BAD_REQUEST, "The mode must be plan, build or review.").into_response();
        }
        if !matches!(crate::catalog::modes(&exe), Some(crate::catalog::Modes::Flags { .. })) {
            return fail(StatusCode::BAD_REQUEST, crate::catalog::mode_none_line(&exe)).into_response();
        }
    }
    let from = match req.from.map(|r| r.trim().to_string()).filter(|r| !r.is_empty()) {
        Some(rev) => {
            let Some(f) = folder.clone() else {
                return fail(StatusCode::BAD_REQUEST, "Pick a folder to start from a commit.").into_response();
            };
            match tokio::task::spawn_blocking(move || work::resolve_commit(&f, &rev)).await {
                Ok(Ok(hash)) => Some(hash),
                Ok(Err(e)) => return fail(StatusCode::BAD_REQUEST, e).into_response(),
                Err(e) => return fail(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
            }
        }
        None => None,
    };
    let mut card = app.board.add(task, &agent, folder, req.session);
    if model.is_some() || profile.is_some() || from.is_some() || mode.is_some() {
        app.board.edit(|cards| {
            for c in cards.iter_mut().filter(|c| c.id == card.id) {
                (c.model, c.profile, c.from, c.mode) = (model.clone(), profile.clone(), from.clone(), mode.clone());
            }
        });
        (card.model, card.profile, card.from, card.mode) = (model, profile, from, mode);
    }
    // a session opens at once: that is what the person clicked for
    if req.session {
        if let Err((code, e)) = start(&app, &card.id).await {
            return (code, e).into_response();
        }
    }
    Json(card).into_response()
}

#[derive(Deserialize)]
pub struct MoveReq {
    column: Column,
}

async fn move_card(State(app): State<Arc<App>>, Path(id): Path<String>, Json(req): Json<MoveReq>) -> Response {
    if req.column == Column::Running {
        return fail(StatusCode::BAD_REQUEST, "A card gets to Running only with Start.").into_response();
    }
    let r = app.board.edit(|cards| match cards.iter_mut().find(|c| c.id == id) {
        None => Err(fail(StatusCode::NOT_FOUND, "No such card.")),
        Some(c) if c.test.is_some() => Err(fail(StatusCode::CONFLICT, "A test card belongs to its test run.")),
        Some(c) if c.column == Column::Running => Err(fail(StatusCode::CONFLICT, "Stop the card first.")),
        Some(c) => {
            c.column = req.column;
            Ok(())
        }
    });
    r.map_or_else(|e| e.into_response(), |_| StatusCode::NO_CONTENT.into_response())
}

async fn delete_card(State(app): State<Arc<App>>, Path(id): Path<String>, Query(q): Query<HashMap<String, String>>) -> Response {
    let Some(card) = app.board.cards().into_iter().find(|c| c.id == id) else { return fail(StatusCode::NOT_FOUND, "No such card.").into_response() };
    if card.test.is_some() {
        return fail(StatusCode::CONFLICT, "A test card belongs to its test run.").into_response();
    }
    if card.column == Column::Running {
        return fail(StatusCode::CONFLICT, "Stop the card first.").into_response();
    }
    if app.board.check_running(&id) {
        return fail(StatusCode::CONFLICT, "Stop the card's check first.").into_response();
    }
    if let (Some(repo), Some(branch), Some(path)) = (&card.repo, &card.branch, &card.worktree) {
        let (loose, unsaved) = (work::untracked_files(path), !work::merged(repo, branch) || work::tracked_dirty(path));
        let lose = unsaved || !loose.is_empty();
        if lose && !q.contains_key("force") {
            let mut say = vec![];
            if unsaved {
                say.push("This card has work that is not merged. Removing it deletes that work.".to_string());
            }
            if !loose.is_empty() {
                say.push(format!("These files are in no commit: {}. Removing the card deletes them unless you copy them first.", loose_list(&loose)));
            }
            return (StatusCode::CONFLICT, Json(json!({"error": say.join(" "), "unmerged": true}))).into_response();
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
    /// the reasons the person was shown when they said yes; the yes holds only for exactly these
    #[serde(default)]
    seen: String,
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
async fn merge_card(State(app): State<Arc<App>>, Path(id): Path<String>, body: axum::body::Bytes) -> Response {
    let req = if body.is_empty() { MergeReq::default() } else { serde_json::from_slice::<MergeReq>(&body).unwrap_or_default() };
    merge_card_with(&app, &id, &projects::path(), req.confirm.then_some(req.seen.as_str())).await
}

const POISONED_GIT_LOCK: &str = "The board's lock was damaged by an earlier failure. Restart hi.ai, then try again.";

/// `yes`: the reasons the person agreed to merge despite; a reason that is new since that question is asked again
pub(crate) async fn merge_card_with(app: &Arc<App>, id: &str, projects_path: &FsPath, yes: Option<&str>) -> Response {
    let yes = yes.map(str::to_string);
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
        if c.test.is_some() {
            return MergeOutcome::Refused(StatusCode::CONFLICT, "A test card is never merged.".into());
        }
        if c.column != Column::Review {
            return MergeOutcome::Refused(StatusCode::CONFLICT, "Only a card in Review can be merged.".into());
        }
        if b.check_running(&card_id) {
            return MergeOutcome::Refused(StatusCode::CONFLICT, "Stop the card's check first.".into());
        }
        let (Some(repo), Some(branch), Some(path)) = (c.repo.clone(), c.branch.clone(), c.worktree.clone()) else {
            return MergeOutcome::Refused(StatusCode::BAD_REQUEST, "This card has no branch to merge.".into());
        };
        if work::tracked_dirty(&path) {
            return MergeOutcome::Failed(StatusCode::CONFLICT, "The agent's work is not saved as a commit yet, so it cannot be merged.".into());
        }
        // every reason in one question; the yes names the reasons it was given for, so one that appeared since is asked again
        let mut why = Vec::new();
        let loose = work::untracked_files(&path);
        if !loose.is_empty() {
            why.push(format!("These files are in no commit: {}. They are removed with the card's folder when it is merged, unless you copy them first.", loose_list(&loose)));
        }
        if let Some(ck) = &c.check {
            let head_now = work::head(FsPath::new(&path));
            why.extend(merge_confirm_reason(ck, head_now.as_deref()));
        } else {
            let store = projects::load(&projects_path);
            if card_project(&store, &c).is_some_and(|p| !p.check_command.trim().is_empty()) {
                why.push("No check ran on this card.".into());
            }
        }
        let why = why.join(" ");
        if !why.is_empty() && yes.as_deref() != Some(why.as_str()) {
            return MergeOutcome::NeedConfirm(why);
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
    let waits = app.board.ask(&id, &qs, clears(event), Some(event == "Stop" || !qs.is_empty()), "hook");
    // a finished turn (not a question) is where the project's check runs by itself
    if waits && event == "Stop" {
        app.board.turn_ended(&id);
    }
    StatusCode::NO_CONTENT.into_response()
}

impl Board {
    /// adds the questions an agent opened (once each), after clearing the old ones when the agent went on
    fn ask(&self, id: &str, qs: &[Question], clear: bool, idle: Option<bool>, by: &str) -> bool {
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
        let newly_idle = tell.is_some();
        if let Some(c) = tell {
            notice(&c, self.term(&c.id).map(|t| t.exe.clone()));
        }
        newly_idle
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

/// A terminal that shows its agent's limit message sets the agent's usage to "limit reached" until the reset. Only
/// what is printed from now on counts, and only the marks of that agent's own message; the text can make hi.ai
/// more careful and nothing else.
async fn watch_limit(t: Arc<Term>, agent: String, program: String) {
    let (_, mut rx) = t.attach();
    let mut seen = String::new();
    loop {
        match rx.recv().await {
            Ok(Some(bytes)) => {
                seen.push_str(&plain(&bytes));
                // shortcut: a message cut in two by the chunk edge is found on the next chunk, since the tail stays
                let from = seen.char_indices().rev().nth(1500).map_or(0, |(i, _)| i);
                seen.drain(..from);
                if let Some(c) = crate::catalog::find(&program) {
                    if crate::usage::find_limit(c.limit, &seen).is_some() {
                        crate::usage::WATCH.note_text(&agent, &program, &seen);
                        seen.clear();
                    }
                }
            }
            Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {}
            _ => return,
        }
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
pub async fn answer(State(app): State<Arc<App>>, Path(id): Path<String>, Json(req): Json<AnswerReq>) -> Response {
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

async fn add_finding(State(app): State<Arc<App>>, Path(id): Path<String>, Json(req): Json<FindingReq>) -> Response {
    let text = req.text.trim();
    if text.is_empty() || text.chars().count() > MAX_FINDING_CHARS {
        return fail(StatusCode::BAD_REQUEST, format!("A finding must be 1 to {MAX_FINDING_CHARS} characters.")).into_response();
    }
    let r = app.board.edit(|cards| cards.iter_mut().find(|c| c.id == id).map(|c| c.findings.push(text.into())));
    r.map_or_else(|| fail(StatusCode::NOT_FOUND, "No such card.").into_response(), |_| StatusCode::NO_CONTENT.into_response())
}

const REVIEW_TIMEOUT: Duration = Duration::from_secs(300);
const BRIEF_TIMEOUT: Duration = Duration::from_secs(if cfg!(test) { 2 } else { 300 });
const MAX_REVIEW_FINDINGS: usize = 10;

#[derive(Deserialize)]
pub struct ReviewReq {
    /// an agent key; empty picks the first agent that runs another program and whose usage allows it
    #[serde(default)]
    agent: String,
}

/// "Review in another agent": a second agent reads the card's change in structured mode and its findings join the
/// card's list; merging stays the person's click
pub async fn review(State(app): State<Arc<App>>, Path(id): Path<String>, Json(req): Json<ReviewReq>) -> Response {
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
        if !own.is_empty() && exe == own {
            if !wanted.is_empty() {
                return Err(format!("{k} runs {exe}, like the card's agent. Pick an agent that runs another program."));
            }
            continue;
        }
        if let Some(a) = cfg.agent(&spec.agent) {
            if let Err((why, _)) = crate::usage::may_work(&crate::usage::WATCH, &crate::usage::Env::here(), a).await {
                if !wanted.is_empty() {
                    return Err(format!("The usage of {k} says STOP ({why})."));
                }
                continue;
            }
        }
        return Ok((k, spec));
    }
    if own.is_empty() {
        Err("No agent in agents.json can write the brief (or its usage says STOP).".into())
    } else {
        Err(format!("No other agent can review: every agent in agents.json runs {own} or its usage says STOP."))
    }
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

fn lead_key_in(store: &projects::Store, card: &Card) -> String {
    card_project(store, card).map(|p| p.roles.lead.trim().to_string()).unwrap_or_default()
}

/// the project's lead agent key, or empty when none is set
fn lead_key(_app: &App, card: &Card) -> String {
    lead_key_in(&projects::load(&projects::path()), card)
}

/// a brief reaches a terminal as typed text, so no control character may stay in it: C0 and C1 characters (escape
/// sequences, Ctrl+C, the end of a bracketed paste) are dropped, newline and tab are kept
fn clean_brief(s: &str) -> String {
    s.chars().filter(|c| matches!(c, '\n' | '\t') || !c.is_control()).collect::<String>().trim().to_string()
}

/// puts the agent's own read only switch into its command, where the catalogue names one and its --help shows it
/// (checked 15 Nov 2026: claude --permission-mode plan, codex exec --sandbox read-only, gemini --approval-mode plan,
/// agy --mode plan, opencode run --agent plan); false when the agent has none or the command already sets another value
fn apply_read_only(command: &mut Vec<String>) -> bool {
    // switches that give the agent back its write rights, from each tool's own --help (15 Nov 2026)
    let (sub, flag, overrides): (Option<&str>, [&str; 2], &[&str]) = match exe_of(command).as_str() {
        "claude" => (None, ["--permission-mode", "plan"], &["--dangerously-skip-permissions", "--allow-dangerously-skip-permissions", "--allowedTools", "--allowed-tools"]),
        "codex" => (Some("exec"), ["--sandbox", "read-only"], &["--full-auto", "--yolo", "--dangerously-bypass-approvals-and-sandbox"]),
        "gemini" => (None, ["--approval-mode", "plan"], &["--yolo", "-y"]),
        "agy" => (None, ["--mode", "plan"], &["--dangerously-skip-permissions"]),
        "opencode" => (Some("run"), ["--agent", "plan"], &[]),
        _ => return false,
    };
    let is_switch = |a: &str, o: &str| a == o || a.strip_prefix(o).is_some_and(|r| r.starts_with('='));
    if command.iter().any(|a| overrides.iter().any(|o| is_switch(a, o))) {
        return false;
    }
    // codex also takes its sandbox as -s
    if flag[0] == "--sandbox" {
        if let Some(i) = command.iter().position(|a| a == "-s") {
            return command.get(i + 1).is_some_and(|v| v == flag[1]);
        }
    }
    if let Some(i) = command.iter().position(|a| a == flag[0]) {
        return command.get(i + 1).is_some_and(|v| v == flag[1]);
    }
    if command.iter().any(|a| a.starts_with(&format!("{}=", flag[0]))) {
        return command.iter().any(|a| *a == format!("{}={}", flag[0], flag[1]));
    }
    let at = match sub {
        None => 1,
        Some(s) if command.get(1).is_some_and(|c| c == s) => 2,
        Some(_) => return false,
    };
    command.splice(at..at, flag.map(String::from));
    true
}

fn brief_prompt(task: &str, check_command: &str, folder: &str) -> String {
    let task = task.trim();
    let check = check_command.trim();
    let folder = folder.trim();
    let where_line =
        if folder.is_empty() { "No folder is set for this task.".to_string() } else { format!("Project folder: {folder}\nYou may read files in this folder, but you must not change any file.") };
    let check_line = if check.is_empty() { "Check command: the project has no check command.".to_string() } else { format!("Check command: {check}") };
    let done_rule =
        if check.is_empty() { "Done when: what shows the work is finished." } else { "Done when: say that the project's check command passes, and add what else shows the work is finished." };
    format!(
        "Write a brief for another agent that has not seen this project.\n\n\
         Task: {task}\n\
         {where_line}\n\
         {check_line}\n\n\
         You must not change any file.\n\n\
         Answer in plain text, at most 400 words, with these three parts in order:\n\
         Goal: what the change is for in two or three sentences.\n\
         Files: the files and folders to read or change, one per line.\n\
         {done_rule}"
    )
}

#[derive(Deserialize, Default)]
pub struct WriteBriefReq {
    #[serde(default)]
    agent: String,
}

#[derive(Deserialize, Default)]
pub struct BriefReq {
    #[serde(default)]
    text: String,
}

struct BriefWriteGuard {
    board: Arc<Board>,
    id: String,
}

impl Drop for BriefWriteGuard {
    fn drop(&mut self) {
        if let Ok(mut set) = self.board.brief_writes.lock() {
            set.remove(&self.id);
        }
    }
}

fn card_editable(c: &Card, what: &str, action: &str) -> Result<(), Reply> {
    if c.column == Column::Running {
        return Err(fail(StatusCode::CONFLICT, "Stop the card first."));
    }
    if !matches!(c.column, Column::Backlog | Column::ContextReady) {
        return Err(fail(StatusCode::CONFLICT, format!("A {what} can only be {action} in Backlog or Context ready.")));
    }
    if c.session {
        return Err(fail(StatusCode::CONFLICT, format!("A terminal session has no {what}.")));
    }
    Ok(())
}

fn brief_editable(c: &Card, action: &str) -> Result<(), Reply> {
    card_editable(c, "brief", action)
}

/// S131, the plan and clarify gate: a spec with several parts or open questions starts the card in plan mode, when the
/// person picked no mode and hi.ai has checked a plan mode for the agent; the mode to set and the line for the note
fn gate_mode(exe: &str, picked: Option<&str>, spec: &crate::translate::AgentSpec) -> (Option<&'static str>, &'static str) {
    if spec.size != crate::translate::Size::MultiFile && spec.questions.is_empty() {
        return (None, "");
    }
    if picked.is_some() {
        return (None, " It has several parts or open questions; the card keeps the mode you picked.");
    }
    match crate::catalog::modes(exe) {
        Some(crate::catalog::Modes::Flags { .. }) => {
            (Some("plan"), " It has several parts or open questions, so the card starts in plan mode: the agent plans and asks first. Build directly switches that off.")
        }
        _ => (None, " It has several parts or open questions, and hi.ai has checked no plan mode for this agent, so ask it to plan first."),
    }
}

#[derive(Deserialize)]
struct ModeReq {
    #[serde(default)]
    mode: String,
}

/// the person's switch between plan first and the agent's own start, before Start
async fn set_mode(State(app): State<Arc<App>>, Path(id): Path<String>, Json(r): Json<ModeReq>) -> Response {
    let Some(card) = app.board.cards().into_iter().find(|c| c.id == id) else {
        return fail(StatusCode::NOT_FOUND, "No such card.").into_response();
    };
    if let Err(r) = card_editable(&card, "mode", "changed") {
        return r.into_response();
    }
    let mode = Some(r.mode.trim().to_string()).filter(|m| !m.is_empty());
    if let Some(m) = &mode {
        let exe = agent::Config::load(&app.files.config).ok().and_then(|c| c.resolve_interactive(&card.agent).ok()).map_or(card.agent.clone(), |s| exe_of(&s.command));
        if !matches!(m.as_str(), "plan" | "build" | "review") {
            return fail(StatusCode::BAD_REQUEST, "The mode must be plan, build or review.").into_response();
        }
        if !matches!(crate::catalog::modes(&exe), Some(crate::catalog::Modes::Flags { .. })) {
            return fail(StatusCode::BAD_REQUEST, crate::catalog::mode_none_line(&exe)).into_response();
        }
    }
    app.board.edit(|cs| cs.iter_mut().filter(|c| c.id == id).for_each(|c| c.mode = mode.clone()));
    StatusCode::NO_CONTENT.into_response()
}

/// S133: the skills the card's agent session loaded, from the transcript its hooks reported
async fn card_skills(State(app): State<Arc<App>>, Path(id): Path<String>) -> Response {
    let Some(card) = app.board.cards().into_iter().find(|c| c.id == id) else {
        return fail(StatusCode::NOT_FOUND, "No such card.").into_response();
    };
    let log = card.transcript.as_deref().and_then(session::allowed);
    let read = tokio::task::spawn_blocking(move || log.map(|p| crate::skillsession::read(&p)).unwrap_or_default()).await.unwrap_or_default();
    Json(read).into_response()
}

/// S130: the translate job turns the card's task into a spec, written as its brief; the person edits it before Start
async fn translate_brief(State(app): State<Arc<App>>, Path(id): Path<String>) -> Response {
    let Some(card) = app.board.cards().into_iter().find(|c| c.id == id) else {
        return fail(StatusCode::NOT_FOUND, "No such card.").into_response();
    };
    if let Err(r) = brief_editable(&card, "written") {
        return r.into_response();
    }
    if !app.board.brief_writes.lock().unwrap().insert(id.clone()) {
        return fail(StatusCode::CONFLICT, "The brief of this card is being written already.").into_response();
    }
    let guard = BriefWriteGuard { board: app.board.clone(), id: id.clone() };
    let note = |b: &Board, id: &str, brief: Option<String>, mode: Option<&str>, text: String| {
        b.edit(|cs| {
            for c in cs.iter_mut().filter(|c| c.id == id && matches!(c.column, Column::Backlog | Column::ContextReady)) {
                if brief.is_some() {
                    c.brief = brief.clone();
                }
                if let Some(m) = mode {
                    c.mode = Some(m.to_string());
                }
                c.note = Some(text.clone());
            }
        })
    };
    note(&app.board, &id, None, None, "Turning the task into a spec.".into());
    let exe = agent::Config::load(&app.files.config).ok().and_then(|c| c.resolve_interactive(&card.agent).ok()).map_or(card.agent.clone(), |s| exe_of(&s.command));
    let a = app.clone();
    tokio::spawn(async move {
        let _guard = guard;
        let words = rules::private_words();
        match crate::translate::translate(&card.task, &a.files).await {
            Ok(t) => {
                let brief: String = session::sanitize_text(&t.brief, &words).chars().take(MAX_TASK_CHARS).collect();
                let effort = t.effort.map(|e| format!(" at {e} effort")).unwrap_or_default();
                let (mode, gate) = gate_mode(&exe, card.mode.as_deref(), &t.spec);
                note(&a.board, &id, Some(brief), mode, format!("{}{effort} turned the task into a spec.{gate} Read it and change it if you like.", t.by));
            }
            Err(e) => note(&a.board, &id, None, None, format!("Not turned into a spec: {} The agent gets the task as you wrote it.", session::sanitize_text(&e, &words))),
        }
    });
    StatusCode::ACCEPTED.into_response()
}

/// asks the lead agent to write a card's brief in structured mode
async fn write_brief(State(app): State<Arc<App>>, Path(id): Path<String>, Json(req): Json<WriteBriefReq>) -> Response {
    write_brief_with(&app, &id, req, None).await
}

pub(crate) async fn write_brief_with(app: &Arc<App>, id: &str, req: WriteBriefReq, projects_path: Option<&FsPath>) -> Response {
    let Some(card) = app.board.cards().into_iter().find(|c| c.id == id) else {
        return fail(StatusCode::NOT_FOUND, "No such card.").into_response();
    };
    if let Err(r) = brief_editable(&card, "written") {
        return r.into_response();
    }
    {
        let mut writes = app.board.brief_writes.lock().unwrap();
        if !writes.insert(id.to_string()) {
            return fail(StatusCode::CONFLICT, "The lead is already writing the brief for this card.").into_response();
        }
    }
    let write_guard = BriefWriteGuard { board: app.board.clone(), id: id.to_string() };
    let cfg = match agent::Config::load(&app.files.config) {
        Ok(c) => c,
        Err(e) => return fail(StatusCode::INTERNAL_SERVER_ERROR, e).into_response(),
    };
    let proj_store = projects::load(projects_path.unwrap_or(&projects::path()));
    // the asked agent, then the project's lead, then the first agent that can write; an asked agent that fails is an error
    let lead = if projects_path.is_none() { lead_key(app, &card) } else { lead_key_in(&proj_store, &card) };
    let asked = req.agent.trim().to_string();
    let mut instead: Option<(String, String)> = None;
    let picked = if !asked.is_empty() {
        pick_reviewer(&cfg, &asked, "").await
    } else if lead.is_empty() {
        pick_reviewer(&cfg, "", "").await
    } else {
        match pick_reviewer(&cfg, &lead, "").await {
            Ok(x) => Ok(x),
            Err(e) => {
                instead = Some((lead.clone(), e));
                pick_reviewer(&cfg, "", "").await
            }
        }
    };
    let (key, mut spec) = match picked {
        Ok(x) => x,
        Err(e) => return fail(StatusCode::BAD_REQUEST, e).into_response(),
    };
    let read_only = apply_read_only(&mut spec.command);
    if let Some(dir) = card.folder.as_deref().map(projects::expand).filter(|p| p.is_dir()) {
        spec.cwd = Some(dir.display().to_string());
    }
    let check_cmd = card_project(&proj_store, &card).map(|p| p.check_command).unwrap_or_default();
    let who = exe_of(&spec.command);
    let set_note = |b: &Board, id: &str, text: String| {
        b.edit(|cs| cs.iter_mut().filter(|c| c.id == id && matches!(c.column, Column::Backlog | Column::ContextReady)).for_each(|c| c.note = Some(text.clone())));
    };
    let mut working = format!("{who} is writing the brief{}.", if read_only { " in read only mode" } else { "" });
    if !read_only {
        working.push_str(" It reads the project folder, and hi.ai cannot make this agent read only.");
    }
    if let Some((l, why)) = &instead {
        working.push_str(&format!(" The project's lead {l} could not be used: {why}"));
    }
    set_note(&app.board, id, working);
    let inplace = instead.as_ref().map(|(l, _)| format!(" in place of the lead {l}")).unwrap_or_default();
    let prompt = brief_prompt(&card.task, &check_cmd, card.folder.as_deref().unwrap_or(""));
    let (a, card_id, w) = (app.clone(), id.to_string(), who.clone());
    tokio::spawn(async move {
        let _guard = write_guard;
        let out = agent::run(&spec, &prompt, &format!("brief {card_id}"), BRIEF_TIMEOUT, &a.files.log).await;
        let words = rules::private_words();
        match out {
            Ok(raw) => {
                let text = crate::stream::digest(&raw).text;
                let mut clean = clean_brief(&session::sanitize_text(text.trim(), &words));
                let cut = clean.chars().count() > MAX_TASK_CHARS;
                if cut {
                    clean = clean.chars().take(MAX_TASK_CHARS).collect::<String>().trim_end().to_string();
                }
                if clean.is_empty() {
                    set_note(&a.board, &card_id, "The lead could not write the brief: The agent gave an empty answer.".into());
                } else {
                    a.board.edit(|cs| {
                        for c in cs.iter_mut().filter(|c| c.id == card_id && matches!(c.column, Column::Backlog | Column::ContextReady)) {
                            c.brief = Some(clean.clone());
                            c.note = Some(format!(
                                "{w} wrote the brief{inplace}.{} Read it and change it if you like.",
                                if cut { format!(" It was cut at {MAX_TASK_CHARS} characters.") } else { String::new() }
                            ));
                        }
                    });
                }
            }
            Err(e) => {
                let clean_err = session::sanitize_text(&e, &words);
                let msg = if clean_err.trim().is_empty() { "The agent failed.".to_string() } else { clean_err };
                set_note(&a.board, &card_id, format!("The lead could not write the brief: {msg}"));
            }
        }
    });
    (StatusCode::ACCEPTED, Json(json!({"lead": key, "exe": who}))).into_response()
}

/// stores or clears the edited brief on a card in Backlog or Context ready
async fn save_brief(State(app): State<Arc<App>>, Path(id): Path<String>, Json(req): Json<BriefReq>) -> Response {
    let text = clean_brief(&req.text);
    let text = text.as_str();
    if text.chars().count() > MAX_TASK_CHARS {
        return fail(StatusCode::BAD_REQUEST, format!("The brief may be at most {MAX_TASK_CHARS} characters.")).into_response();
    }
    let r = app.board.edit(|cards| match cards.iter_mut().find(|c| c.id == id) {
        None => Err(fail(StatusCode::NOT_FOUND, "No such card.")),
        Some(c) => {
            brief_editable(c, "changed")?;
            c.brief = if text.is_empty() { None } else { Some(text.to_string()) };
            Ok(())
        }
    });
    r.map_or_else(|e| e.into_response(), |_| StatusCode::NO_CONTENT.into_response())
}

/// replaces the task text on a card in Backlog or Context ready
async fn save_task(State(app): State<Arc<App>>, Path(id): Path<String>, Json(req): Json<BriefReq>) -> Response {
    let text = clean_brief(&req.text);
    if text.is_empty() || text.chars().count() > MAX_TASK_CHARS {
        return fail(StatusCode::BAD_REQUEST, format!("The task must be 1 to {MAX_TASK_CHARS} characters.")).into_response();
    }
    let r = app.board.edit(|cards| match cards.iter_mut().find(|c| c.id == id) {
        None => Err(fail(StatusCode::NOT_FOUND, "No such card.")),
        Some(c) => {
            card_editable(c, "task", "changed")?;
            c.task = text;
            Ok(())
        }
    });
    r.map_or_else(|e| e.into_response(), |_| StatusCode::NO_CONTENT.into_response())
}

async fn start_card(State(app): State<Arc<App>>, Path(id): Path<String>) -> Response {
    if app.board.cards().into_iter().any(|c| c.id == id && c.test.is_some()) {
        return fail(StatusCode::CONFLICT, "A test card belongs to its test run.").into_response();
    }
    match start(&app, &id).await {
        Ok(()) => StatusCode::ACCEPTED.into_response(),
        Err(r) => r.into_response(),
    }
}

/// cancels a held start ("Start after the reset"), clearing the hold and its "Not started" note without moving the card
async fn cancel_hold(State(app): State<Arc<App>>, Path(id): Path<String>) -> Response {
    let r = app.board.edit(|cards| match cards.iter_mut().find(|c| c.id == id) {
        None => Err(fail(StatusCode::NOT_FOUND, "No such card.")),
        Some(c) if c.test.is_some() => Err(fail(StatusCode::CONFLICT, "A test card belongs to its test run.")),
        Some(c) if matches!(&c.hold, Some(h) if !h.round) => {
            c.hold = None;
            if c.note.as_deref().is_some_and(|n| n.starts_with("Not started")) {
                c.note = None;
            }
            Ok(())
        }
        Some(_) => Err(fail(StatusCode::CONFLICT, "This card has no held start.")),
    });
    r.map_or_else(|e| e.into_response(), |_| StatusCode::NO_CONTENT.into_response())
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

pub async fn upload(State(app): State<Arc<App>>, Query(q): Query<HashMap<String, String>>, body: axum::body::Bytes) -> Response {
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
/// the card says this while its model server comes up
const STARTING_NOTE: &str = "Starting the model server. This can take a few minutes.";

/// how long a request waits for the start before it answers that the card is starting
const START_ANSWER_WAIT: Duration = Duration::from_secs(if cfg!(test) { 1 } else { 3 });

/// The start runs in its own task: a request that is dropped (tab closed, fetch timeout) while the model server comes
/// up cannot leave the card Running with no terminal, because the task ends it started or back where it was. A start
/// that takes longer than START_ANSWER_WAIT answers at once; the card carries the note until the terminal is there.
async fn start(app: &Arc<App>, id: &str) -> Result<(), Reply> {
    start_at(app, id, &projects::path(), crate::usage::now()).await
}

async fn start_at(app: &Arc<App>, id: &str, projects_path: &FsPath, now: u64) -> Result<(), Reply> {
    usage_gate(app, id, projects_path, now).await?;
    #[cfg(unix)]
    return start_hooked_in(app, id, projects_path, work::no_push_hooks_dir).await;
    #[cfg(not(unix))]
    return start_hooked_in(app, id, projects_path, || Ok(PathBuf::new())).await;
}

/// puts the slow-start note on a card that is still Running, unless its start is over
fn mark_starting(board: &Board, id: &str, over: &std::sync::atomic::AtomicBool) {
    board.edit(|cards| {
        // read under the board's lock: the start sets `over` before it clears the note, which takes the same lock
        if over.load(std::sync::atomic::Ordering::SeqCst) {
            return;
        }
        for c in cards.iter_mut().filter(|c| c.id == id && c.column == Column::Running && c.note.is_none()) {
            c.note = Some(STARTING_NOTE.to_string());
        }
    });
}

const START_CUT_OFF: &str = "The start stopped unexpectedly. Start the card again.";

#[cfg(all(test, unix))]
async fn start_hooked(app: &Arc<App>, id: &str, hooks_dir: impl FnOnce() -> Result<PathBuf, String> + Send + 'static) -> Result<(), Reply> {
    start_hooked_in(app, id, &projects::path(), hooks_dir).await
}

/// The start in a task of its own, in an inner task so that a panic is seen: a card claimed Running with no terminal goes
/// back where it was, with a note, instead of staying Running until the next restart.
async fn start_hooked_in(app: &Arc<App>, id: &str, projects_path: &FsPath, hooks_dir: impl FnOnce() -> Result<PathBuf, String> + Send + 'static) -> Result<(), Reply> {
    let before = app.board.cards().into_iter().find(|c| c.id == id).map(|c| c.column);
    let over = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let (a, i, o, pp) = (app.clone(), id.to_string(), over.clone(), projects_path.to_path_buf());
    let mut task = tokio::spawn(async move {
        let inner = tokio::spawn({
            let (a, i) = (a.clone(), i.clone());
            async move { start_with_in(&a, &i, &pp, hooks_dir).await }
        });
        let res = match inner.await {
            Ok(r) => r,
            Err(_) => {
                let alone = a.board.term(&i).is_none();
                a.board.edit(|cards| {
                    for c in cards.iter_mut().filter(|c| c.id == i && c.column == Column::Running && alone) {
                        (c.column, c.note) = (before.unwrap_or(Column::Backlog), Some(START_CUT_OFF.to_string()));
                    }
                });
                Err(fail(StatusCode::INTERNAL_SERVER_ERROR, START_CUT_OFF))
            }
        };
        o.store(true, std::sync::atomic::Ordering::SeqCst);
        // a note set by the slow-start timer just before the start ended goes with it
        a.board.edit(|cards| cards.iter_mut().filter(|c| c.id == i && c.note.as_deref() == Some(STARTING_NOTE)).for_each(|c| c.note = None));
        res
    });
    match tokio::time::timeout(START_ANSWER_WAIT, &mut task).await {
        Ok(r) => r.unwrap_or_else(|_| Err(fail(StatusCode::INTERNAL_SERVER_ERROR, "The start was cut off."))),
        Err(_) => {
            mark_starting(&app.board, id, &over);
            Ok(())
        }
    }
}

/// Inserts the mode's start flags right after the program name (`command[0]`).
fn with_mode(command: &mut Vec<String>, bin: &str, mode: Option<&str>) {
    let Some(args) = mode.and_then(|m| crate::catalog::modes(bin)?.flags(m)) else { return };
    if !args.is_empty() && !command.is_empty() {
        command.splice(1..1, args.iter().map(|s| (*s).to_string()));
    }
}

#[cfg(all(test, unix))]
async fn start_with(app: &Arc<App>, id: &str, hooks_dir: impl FnOnce() -> Result<PathBuf, String>) -> Result<(), Reply> {
    start_with_in(app, id, &projects::path(), hooks_dir).await
}

async fn start_with_in(app: &Arc<App>, id: &str, projects_path: &FsPath, hooks_dir: impl FnOnce() -> Result<PathBuf, String>) -> Result<(), Reply> {
    let card = app.board.claim(id)?;
    let late = app.board.brief_writing(id);
    start_claimed_with(app, &card, projects_path, hooks_dir)
        .await
        .inspect(|_| {
            if late {
                let note = "The lead was still writing the brief when this card started, so the new brief was not used.";
                app.board.edit(|cards| cards.iter_mut().filter(|c| c.id == card.id).for_each(|c| c.note = Some(note.into())));
            }
        })
        .inspect_err(|(_, e)| {
            let mut why = e["error"].as_str().unwrap_or("The card could not start.").to_string();
            // the writer ended while the card was Running, where an answer is not stored: say so instead of losing it silently
            if late && !app.board.brief_writing(id) {
                why.push_str(" The brief the lead was writing came during the start and was not kept. Write it again.");
            }
            app.board.edit(|cards| {
                for c in cards.iter_mut().filter(|c| c.id == card.id) {
                    (c.column, c.note) = (card.column, Some(why.clone()));
                }
            });
        })
}

async fn start_claimed_with(app: &Arc<App>, card: &Card, projects_path: &FsPath, hooks_dir: impl FnOnce() -> Result<PathBuf, String>) -> Result<(), Reply> {
    let id = card.id.as_str();
    let cfg = agent::Config::load(&app.files.config).map_err(|e| fail(StatusCode::INTERNAL_SERVER_ERROR, e))?;
    let proj_store = projects::load(projects_path);
    let proj = card_project(&proj_store, card);
    let (spec, once_run) = match once::spec(&cfg, card, proj.as_ref()) {
        Some(s) => (s, true),
        None => (cfg.resolve_interactive(&card.agent).map_err(|e| fail(StatusCode::BAD_REQUEST, e))?, false),
    };
    let tok = token().map_err(|e| fail(StatusCode::INTERNAL_SERVER_ERROR, e))?;
    let relay = format!("http://{}/relay/{tok}", app.board.addr);
    let model_vars = match &card.model {
        Some(m) => model_env(&cfg, m, spec.hooks.as_deref() == Some("claude"), &relay).await.map_err(|e| fail(StatusCode::BAD_REQUEST, e))?,
        None => vec![],
    };
    // another agent gets the server's address directly, so hi.ai sees none of its requests: the open terminal holds the
    // server (see local::Lease); it is let go when the terminal ends
    let lease = model_vars.iter().find(|(k, _)| *k == "OPENAI_BASE_URL").and_then(|(_, v)| crate::local::lease_for_endpoint(v));
    let folder = card.folder.clone().or(spec.cwd.clone());
    // Run again goes back into the same worktree; a first start makes one when the folder is a git repo
    let (mut fresh, mut cwd, mut tree) = (false, folder.clone(), None);
    match (&card.worktree, &card.repo, &card.branch, &card.base) {
        (Some(p), Some(_), Some(_), Some(_)) if std::path::Path::new(p).is_dir() => {
            cwd = Some(work::cwd_in(p, folder.as_deref()));
        }
        _ if card.session => {}
        _ => {
            if card.from.is_some() && folder.is_none() {
                return Err(fail(StatusCode::BAD_REQUEST, "Pick a folder to start from a commit."));
            }
            // a worktree is a git write: it waits for a merge or a check that holds the board lock
            let made = {
                let _one = app.board.git_lock.lock().map_err(|_| fail(StatusCode::INTERNAL_SERVER_ERROR, POISONED_GIT_LOCK))?;
                folder.as_deref().map(|f| work::make_tree_from(f, &card.id, card.from.as_deref())).transpose().map_err(|e| fail(StatusCode::BAD_REQUEST, e))?.flatten()
            };
            if let Some(t) = made {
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
    let exe = exe_of(&command);
    if !once_run {
        with_mode(&mut command, &exe, card.mode.as_deref());
    }
    let mode_note = (once_run && card.mode.is_some()).then(|| once::mode_note().to_string());
    let brief_text = card.brief.as_deref().map(clean_brief).filter(|s| !s.is_empty());
    let text = brief_text.as_deref().unwrap_or_else(|| card.task.trim());
    // a session has no task: a flag that would take it (hermes chat -q) goes too, or the program stops at once
    if spec.task_arg && text.is_empty() && command.last().is_some_and(|a| a.starts_with('-')) {
        command.pop();
    }
    if spec.task_arg && !text.is_empty() {
        // a leading space keeps a task like "-v fails" from reading as a flag, in every option parser
        command.push(if text.starts_with('-') { format!(" {text}") } else { text.to_string() });
    }
    let b = app.board.clone();
    let (cid, task, done) = (card.id.clone(), card.task.clone(), if card.session { Column::Done } else { Column::Review });
    let exit_wt = wt.clone();
    let exit_branch = tree.as_ref().map(|t| t.branch.clone()).or(card.branch.clone());
    let (env, guard_note) = card_env_with(hook, model_vars, wt.is_some(), hooks_dir);
    let note_parts: Vec<String> = [note, mode_note, guard_note].into_iter().flatten().collect();
    let note = (!note_parts.is_empty()).then(|| note_parts.join(" "));
    let rt = tokio::runtime::Handle::current();
    // a weak handle: a terminal that holds the app would keep it alive as long as the terminal runs
    let app_exit = once_run.then(|| Arc::downgrade(app));
    let exit_projects_path = projects_path.to_path_buf();
    // the card is already Running (claimed), so a process that ends at once still lands in Review
    app.board.edit(|cards| {
        for c in cards.iter_mut().filter(|c| c.id == id) {
            if note.is_some() || c.note.as_deref() == Some(STARTING_NOTE) {
                c.note.clone_from(&note);
            }
            c.work_since = Some(now_secs());
            if let Some(t) = &tree {
                (c.worktree, c.branch, c.repo, c.base, c.head) = (Some(t.path.clone()), Some(t.branch.clone()), Some(t.repo.clone()), Some(t.base.clone()), None);
            }
        }
    });
    app.board.tokens.lock().unwrap().insert(id.into(), tok);
    let t = Term::spawn_env(&command, cwd.as_deref(), &env, term::RING_CAP, move |code| {
        drop(lease);
        // the agent's work becomes a commit on its branch, so Review has something to diff
        let (head, note) = match &exit_wt {
            Some(p) => match b.save_work(p, &task, exit_branch.as_deref()) {
                Ok(saved) => (Some(saved.head), left_out_note(&saved.left_out)),
                Err(e) => (None, Some(format!("The agent's work could not be saved as a commit: {e}"))),
            },
            None => (None, None),
        };
        b.edit(|cards| {
            for c in cards.iter_mut().filter(|c| c.id == cid) {
                (c.column, c.exit, c.note, c.idle) = (done, Some(code), note.clone(), false);
                if let Some(since) = c.work_since.take() {
                    let end = now_secs();
                    c.work_secs += u64::try_from(end - since).unwrap_or(0);
                    c.round_runs.push(RoundRun { start: since, end });
                }
                c.questions.clear();
                if head.is_some() {
                    c.head = head.clone();
                }
            }
        });
        if let Some(a) = app_exit.as_ref().and_then(std::sync::Weak::upgrade) {
            let (id, pp) = (cid.clone(), exit_projects_path.clone());
            rt.spawn(once::after_exit_boxed(a, id, pp, CHECK_TIMEOUT));
        }
    });
    let t = match t {
        Ok(t) => t,
        Err(e) => {
            // the agent never ran: no work time counts and its hook token goes
            app.board.edit(|cards| {
                for c in cards.iter_mut().filter(|c| c.id == id) {
                    c.work_since = None;
                    if fresh {
                        (c.worktree, c.branch, c.repo, c.base) = (None, None, None, None);
                    }
                }
            });
            app.board.tokens.lock().unwrap().remove(id);
            if let (true, Some(t)) = (fresh, &tree) {
                let _ = work::drop_tree(&t.repo, &t.path, &t.branch, true);
            }
            return Err(fail(StatusCode::BAD_REQUEST, e));
        }
    };
    app.board.put_term(id, t.clone());
    if !text.is_empty() {
        t.arm();
    }
    if spec.hooks.as_deref() == Some("claude") {
        tokio::spawn(watch_trust(app.board.clone(), id.into(), t.clone(), card.repo.clone().or(tree.as_ref().map(|t| t.repo.clone())).or(cwd.clone()).unwrap_or_default()));
    }
    let program = crate::agentedit::program(&spec.command);
    if crate::catalog::find(&program).is_some_and(|c| !c.limit.is_empty()) {
        tokio::spawn(watch_limit(t.clone(), spec.agent.clone(), program));
    }
    if !spec.task_arg && !text.is_empty() {
        let (agent, model) = crate::record::split_agent_model(&card.agent);
        let rec = crate::record::begin(&crate::record::file_of(&app.board.path), &format!("start {id}"), agent, model, card.folder.as_deref(), text, "waiting");
        tokio::spawn(type_task(t, text.to_string(), rec));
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
async fn type_task(t: Arc<Term>, task: String, rec: crate::record::Rec) {
    let (_, mut rx) = t.attach();
    let end = tokio::time::Instant::now() + TYPE_LIMIT;
    // first output, then quiet
    let mut wait = TYPE_LIMIT;
    while let Ok(Ok(Some(_))) = tokio::time::timeout(wait.min(end - tokio::time::Instant::now()), rx.recv()).await {
        wait = QUIET;
    }
    if t.exit_code().is_some() {
        rec.end(Err("The agent ended before the task was typed."), (None, None));
        return;
    }
    paste(&t, &task).await;
    rec.state("sent");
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

fn check_prompt(text: &str) -> Result<(), Reply> {
    if text.trim().is_empty() || text.chars().count() > MAX_TASK_CHARS {
        return Err(fail(StatusCode::BAD_REQUEST, format!("The prompt must be 1 to {MAX_TASK_CHARS} characters.")));
    }
    Ok(())
}

fn record_sent(app: &App, id: &str, card: Option<&Card>, text: &str) {
    crate::record::sent(&crate::record::file_of(&app.board.path), &format!("send {id}"), card.map_or("", |c| c.agent.as_str()), card.and_then(|c| c.folder.as_deref()), text);
}

/// the workspace's Send: the prompt goes into a running terminal as if typed, and Enter
pub async fn send(State(app): State<Arc<App>>, Path(id): Path<String>, Json(req): Json<SendReq>) -> Response {
    if let Err(r) = check_prompt(&req.text) {
        return r.into_response();
    }
    match app.board.term(&id).filter(|t| t.exit_code().is_none()) {
        Some(t) => {
            paste(&t, &req.text).await;
            let card = app.board.cards().into_iter().find(|c| c.id == id);
            record_sent(&app, &id, card.as_ref(), &req.text);
            StatusCode::NO_CONTENT.into_response()
        }
        None => fail(StatusCode::CONFLICT, "That terminal has ended. Open a new one.").into_response(),
    }
}

/// records a reply sent from the board terminal bar without pasting it
pub async fn sent(State(app): State<Arc<App>>, Path(id): Path<String>, Json(req): Json<SendReq>) -> Response {
    if let Err(r) = check_prompt(&req.text) {
        return r.into_response();
    }
    let Some(card) = app.board.cards().into_iter().find(|c| c.id == id) else {
        return fail(StatusCode::NOT_FOUND, "No such card.").into_response();
    };
    record_sent(&app, &id, Some(&card), &req.text);
    StatusCode::NO_CONTENT.into_response()
}

/// Err(why, until) when the usage of the agent behind `key` says stop or limit hit. Not known and slow down do not
/// block, and an agent that is not in agents.json is not judged. Reads files and the person's own usage command only.
async fn usage_block(cfg: &agent::Config, key: &str, fresh: bool, now: u64) -> Option<(String, Option<u64>)> {
    let name = cfg.resolve(key).or_else(|_| cfg.resolve_interactive(key)).ok()?.agent;
    crate::usage::may_work_at(&crate::usage::WATCH, &crate::usage::Env::here(), cfg.agent(&name)?, fresh, now).await.err()
}

/// the reset in words, unless the agent's own words (`why`) already say it
fn when_words(why: &str, until: Option<u64>, now: u64) -> String {
    match until {
        _ if why.contains("resets in") => String::new(),
        Some(u) if u > now => format!(" It can work again in {}.", crate::usage::span(u - now)),
        _ => " hi.ai does not know when it can work again.".into(),
    }
}

/// the project's named fallback builder, when it is another agent than the card's
fn fallback_of(card: &Card, projects_path: &FsPath, cfg: &agent::Config) -> Option<String> {
    let f = card_project(&projects::load(projects_path), card)?.roles.fallback;
    (!f.is_empty() && f != card.agent && cfg.resolve_interactive(&f).is_ok()).then_some(f)
}

/// A card is not started on an agent whose usage says stop or limit hit. The card keeps the reason and the time, and
/// starts by itself after the reset only when the project has that switched on. A session the person opens is not held.
async fn usage_gate(app: &Arc<App>, id: &str, projects_path: &FsPath, now: u64) -> Result<(), Reply> {
    let Some(card) = app.board.cards().into_iter().find(|c| c.id == id) else { return Ok(()) };
    if card.session || card.test.is_some() || card.column == Column::Running {
        return Ok(());
    }
    let Ok(cfg) = agent::Config::load(&app.files.config) else { return Ok(()) };
    let Some((why, until)) = usage_block(&cfg, &card.agent, true, now).await else { return Ok(()) };
    let resume = card_project(&projects::load(projects_path), &card).is_some_and(|p| p.resume_on_reset);
    let line = format!(
        "Not started: {why}.{}{}",
        when_words(&why, until, now),
        match (resume, until) {
            (false, _) => "",
            (true, Some(_)) => " It starts by itself then.",
            (true, None) => " It starts by itself once it can.",
        }
    );
    app.board.edit(|cards| {
        for c in cards.iter_mut().filter(|c| c.id == id) {
            (c.note, c.hold) = (Some(line.clone()), resume.then_some(Hold { round: false, until }));
        }
    });
    Err(fail(StatusCode::CONFLICT, line))
}

/// Cards held back by usage, looked at again: a refused start begins after the reset; a paused round goes on after the
/// reset, or goes to the project's named fallback while that one's usage allows. Answers come from files and the
/// person's own usage command and are kept a minute, so this costs no tokens.
pub(crate) async fn follow_usage(app: &Arc<App>, projects_path: &FsPath, now: u64) {
    let held: Vec<Card> = app.board.cards().into_iter().filter(|c| c.hold.is_some()).collect();
    let Some(cfg) = (!held.is_empty()).then(|| agent::Config::load(&app.files.config).ok()).flatten() else { return };
    for c in held {
        let Some(hold) = c.hold.clone() else { continue };
        let id = c.id.as_str();
        let clear = |note_if: &str| {
            app.board.edit(|cards| {
                for k in cards.iter_mut().filter(|k| k.id == id) {
                    k.hold = None;
                    if k.note.as_deref().is_some_and(|n| n.starts_with(note_if)) {
                        k.note = None;
                    }
                }
            })
        };
        if !hold.round {
            if c.column == Column::Running {
                clear("Not started");
            } else if hold.until.is_none_or(|u| now >= u) && usage_block(&cfg, &c.agent, false, now).await.is_none() {
                clear("Not started");
                let _ = start_at(app, id, projects_path, now).await;
            }
            continue;
        }
        // a round waits for a terminal that still runs; a person who stopped it or moved the card ends the wait
        if c.column != Column::Running || app.board.term(id).is_none_or(|t| t.exit_code().is_some()) {
            clear("Round paused");
        } else if app.board.check_running(id) {
            continue;
        } else if usage_block(&cfg, &c.agent, false, now).await.is_none() {
            clear("Round paused");
            let _ = app.board.send_round(id).await;
        } else if let Some(f) = fallback_of(&c, projects_path, &cfg) {
            if usage_block(&cfg, &f, false, now).await.is_none() {
                round_to_fallback(app, &c, &f, projects_path, now).await;
            }
        }
    }
}

pub(super) fn round_brief(c: &Card, ck: &CheckResult, next_round: u32) -> String {
    let own = c.brief.as_deref().map(clean_brief).filter(|b| !b.is_empty()).unwrap_or_else(|| c.task.clone());
    format!("{own}\n\n{}", round_message(ck, next_round, &rules::private_words()))
}

/// The stopped agent's terminal ends (its work is saved as a commit by the usual exit), and the fallback agent starts
/// on the same card and worktree with the brief and the failing lines of the check. It counts as the next round.
async fn round_to_fallback(app: &Arc<App>, c: &Card, fallback: &str, projects_path: &FsPath, now: u64) {
    let id = c.id.as_str();
    if let Some(t) = app.board.term(id) {
        t.stop().await;
        // wait for on_exit to move the card out of Running before take_round / start_at checks it
        let _ = tokio::time::timeout(Duration::from_secs(30), t.wait_done()).await;
    }
    let (ck, n) = match app.board.take_round(id) {
        Ok(r) => r,
        Err((_, e)) => {
            let err = e["error"].as_str().unwrap_or("The fallback builder could not take another round.");
            app.board.edit(|cards| {
                for k in cards.iter_mut().filter(|k| k.id == id) {
                    k.hold = None;
                    k.note = Some(if k.rounds >= ROUND_LIMIT { "Round limit reached: the fallback builder cannot take another round. A person should look.".to_string() } else { err.to_string() });
                }
            });
            return;
        }
    };
    let brief = round_brief(c, &ck, n);
    let from = c.agent.clone();
    crate::record::sent(&crate::record::file_of(&app.board.path), &format!("round {id}"), fallback, c.folder.as_deref(), &brief);
    app.board.edit(|cards| {
        for k in cards.iter_mut().filter(|k| k.id == id) {
            (k.agent, k.model, k.profile, k.transcript, k.brief, k.hold) = (fallback.to_string(), None, None, None, Some(brief.clone()), None);
        }
    });
    if start_at(app, id, projects_path, now).await.is_ok() {
        let note = format!("Round {n} went to {fallback}, because the usage of {from} says stop.");
        app.board.edit(|cards| cards.iter_mut().filter(|k| k.id == id).for_each(|k| k.note = Some(note.clone())));
    }
}

pub(crate) async fn follow_usage_loop(app: Arc<App>) {
    let mut every = tokio::time::interval(Duration::from_secs(5));
    loop {
        every.tick().await;
        follow_usage(&app, &projects::path(), crate::usage::now()).await;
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

/// the result of a check that was stopped before it began
fn stopped_result(cmd: &str) -> CheckResult {
    let ran_at = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(0));
    CheckResult { ok: false, stopped: true, timed_out: false, exit: None, ran_at, duration_ms: 0, command: cmd.to_string(), output: String::new(), after_round: 0, commit: None }
}

async fn run_check_cmd(cmd: &str, dir: &FsPath, timeout: Duration, mut stop: tokio::sync::watch::Receiver<bool>, words: &[String]) -> CheckResult {
    let started = Instant::now();
    let ran_at = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(0));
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
                duration_ms: u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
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
        duration_ms: u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
        command: cmd.to_string(),
        output: format_check_output(&raw, words),
        after_round: 0,
        commit: None,
    }
}

impl Board {
    /// starts the project's check command on `id`; refuses if one is already running on the same card or a merge is running
    pub(crate) fn start_check_with(self: &Arc<Board>, id: &str, projects_path: &FsPath, timeout: Duration, words: Option<Vec<String>>) -> Result<(), Reply> {
        self.start_check_inner(id, projects_path, timeout, words, false)
    }

    /// `auto`: the check was started by a finished turn, so its result also moves the card on (see `after_auto_check`)
    fn start_check_inner(self: &Arc<Board>, id: &str, projects_path: &FsPath, timeout: Duration, words: Option<Vec<String>>, auto: bool) -> Result<(), Reply> {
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
        let slot = Arc::clone(&self.auto_slot);
        let pp = projects_path.to_path_buf();
        let mut stop_wait = stop_rx.clone();
        tokio::spawn(async move {
            // the others wait their turn; a stop ends the wait
            let turn = if auto {
                tokio::select! {
                    p = slot.acquire_owned() => p.ok(),
                    _ = wait_flag(&mut stop_wait) => None,
                }
            } else {
                None
            };
            let skipped = auto && turn.is_none();
            let commit = tokio::task::spawn_blocking({
                let dir = cwd.clone();
                move || work::head(&dir)
            })
            .await
            .ok()
            .flatten();
            let words = words.unwrap_or_else(rules::private_words);
            let res = if skipped { stopped_result(&cmd) } else { run_check_cmd(&cmd, &cwd, timeout, stop_rx, &words).await };
            drop(turn);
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
            if auto {
                board.after_auto_check(&card_id, &pp).await;
            }
        });
        Ok(())
    }

    /// the agent of a card finished a turn: when its project has a check command and automatic rounds are on, the work is
    /// committed and the check runs; a fail is sent back as the next round, a pass or the round limit moves the card to Review
    pub(crate) fn turn_ended(self: &Arc<Board>, id: &str) {
        drop(self.turn_ended_with(id, projects::path(), CHECK_TIMEOUT, None));
    }

    pub(crate) fn turn_ended_with(self: &Arc<Board>, id: &str, projects_path: PathBuf, timeout: Duration, words: Option<Vec<String>>) -> tokio::task::JoinHandle<()> {
        let (board, id) = (Arc::clone(self), id.to_string());
        tokio::spawn(async move {
            let Some(card) = board.cards().into_iter().find(|c| c.id == id) else { return };
            // only a turn end the agent's hook reported counts (it sets wait_by to "hook"); a quiet guess does not
            if card.column != Column::Running || card.session || card.wait_by.as_deref() != Some("hook") || board.check_running(&id) || board.term(&id).is_none_or(|t| t.exit_code().is_some()) {
                return;
            }
            let Some(worktree) = card.worktree.clone() else { return };
            let (path, task, b) = (projects_path.clone(), card.task.clone(), Arc::clone(&board));
            let saved = tokio::task::spawn_blocking(move || {
                let proj = card_project(&projects::load(&path), &card).filter(|p| p.auto_rounds && !p.check_command.trim().is_empty())?;
                // the check is tied to a commit, so what the agent left is saved first, as when it ends
                Some(b.save_work(&worktree, &task, card.branch.as_deref()).map(|s| (proj, s)))
            })
            .await
            .ok()
            .flatten();
            match saved {
                None => {}
                Some(Err(e)) => {
                    board.edit(|cards| cards.iter_mut().filter(|c| c.id == id).for_each(|c| c.note = Some(format!("The agent's work could not be saved as a commit, so the check did not run: {e}"))))
                }
                Some(Ok((_, saved))) => {
                    board.edit(|cards| {
                        for c in cards.iter_mut().filter(|c| c.id == id) {
                            c.head = Some(saved.head.clone());
                            if let Some(n) = left_out_note(&saved.left_out) {
                                c.note = Some(n);
                            }
                        }
                    });
                    let _ = board.start_check_inner(&id, &projects_path, timeout, words, true);
                }
            }
        })
    }

    async fn after_auto_check(self: &Arc<Board>, id: &str, projects_path: &FsPath) {
        let Some(card) = self.cards().into_iter().find(|c| c.id == id) else { return };
        let Some(ck) = card.check.clone().filter(|ck| !ck.stopped) else { return };
        let note = if ck.ok {
            Some(format!("Check passed on {}.", ck.commit.as_deref().map_or("a commit that is not known", |c| &c[..c.len().min(7)])))
        } else if ck.timed_out {
            Some("The check ran past its time limit, so no round was sent. A person should look.".to_string())
        } else if card.rounds >= ROUND_LIMIT {
            Some("Three rounds did not fix it. A person should look.".to_string())
        } else {
            None
        };
        match note {
            Some(note) => self.edit(|cards| {
                for c in cards.iter_mut().filter(|c| c.id == id && c.column == Column::Running) {
                    c.column = Column::Review;
                    c.note = Some(c.note.take().map_or(note.clone(), |old| format!("{old} {note}")));
                }
            }),
            // an agent that is gone already left for Review by itself, so a refused round needs no second word
            None => {
                if !self.hold_round(&card, projects_path, crate::usage::now()).await {
                    let _ = self.send_round(id).await;
                }
            }
        }
    }

    /// The round of a card whose agent is stopped by its usage is not sent: the card says why and holds it (true).
    /// Not known and slow down never hold a round.
    async fn hold_round(&self, card: &Card, projects_path: &FsPath, now: u64) -> bool {
        let Some(cfg) = self.config.get().and_then(|p| agent::Config::load(p).ok()) else { return false };
        let Some((why, until)) = usage_block(&cfg, &card.agent, false, now).await else { return false };
        let fallback = fallback_of(card, projects_path, &cfg);
        let line = match &fallback {
            Some(f) => format!("Round paused: {why}. {f} takes it when its usage allows."),
            None => format!("Round paused: {why}.{} It goes on by itself.", when_words(&why, until, now)),
        };
        self.edit(|cards| {
            for c in cards.iter_mut().filter(|c| c.id == card.id) {
                (c.note, c.hold) = (Some(line.clone()), Some(Hold { round: true, until }));
            }
        });
        true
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

    pub(super) async fn wait_check(&self, id: &str, limit: Duration) -> bool {
        let Some(mut done) = self.checks.lock().unwrap().get(id).map(|run| run.done.clone()) else {
            return true;
        };
        tokio::time::timeout(limit, wait_flag(&mut done)).await.is_ok()
    }
}

/// a free port on this computer's own address; shortcut: it is found by binding and letting go, so another program could take it before the preview does, upgrade when a preview command can take port 0
fn free_port() -> Result<u16, String> {
    std::net::TcpListener::bind(("127.0.0.1", 0)).and_then(|l| l.local_addr()).map(|a| a.port()).map_err(|e| format!("No free port for the preview: {e}"))
}

/// The preview command runs under an outer shell that leads its own process group. That shell ends the whole group when it
/// gets TERM (a stop, or on Linux the parent-death signal when hi.ai itself dies, even by KILL), also what ignores TERM.
/// shortcut: the parent-death signal follows the thread that started the preview, and a hi.ai that is killed hard while a
/// preview starts could miss it; macOS and Windows have no parent-death signal, there the preview ends at stop, limit, card end and normal exit only.
#[cfg(unix)]
fn preview_command(cmd: &str) -> tokio::process::Command {
    let mut c = tokio::process::Command::new("sh");
    c.args(["-c", "trap 'kill -9 0' TERM; sh -c \"$0\" & wait $!", cmd]);
    c.process_group(0);
    #[cfg(target_os = "linux")]
    {
        extern "C" {
            fn prctl(option: i32, ...) -> i32;
            fn getppid() -> i32;
        }
        let app = std::process::id().cast_signed();
        // SAFETY: between fork and exec only these system calls run (PR_SET_PDEATHSIG = 1, SIGTERM = 15). A parent that
        // died before the signal was set shows as another parent id: the child then does not start.
        unsafe {
            c.pre_exec(move || {
                if prctl(1, 15 as std::ffi::c_ulong) != 0 {
                    return Err(std::io::Error::last_os_error());
                }
                if getppid() != app {
                    return Err(std::io::Error::other("hi.ai ended while the preview started"));
                }
                Ok(())
            });
        }
    }
    c
}

#[cfg(not(unix))]
fn preview_command(cmd: &str) -> tokio::process::Command {
    check_command(cmd)
}

async fn run_preview(cmd: &str, dir: &FsPath, limit: Duration, mut stop: tokio::sync::watch::Receiver<bool>, st: Arc<PreviewState>, words: &[String]) {
    let mut c = preview_command(cmd);
    c.current_dir(dir).env("PORT", st.port.to_string());
    c.stdin(std::process::Stdio::null()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped());
    for (k, _) in std::env::vars_os() {
        if k.to_str().is_some_and(term::inherited_session) {
            c.env_remove(&k);
        }
    }
    let mut child = match c.spawn() {
        Ok(ch) => ch,
        Err(e) => {
            *st.ended.lock().unwrap() = Some((format!("Cannot start the preview command: {e}"), String::new()));
            return;
        }
    };
    let pid = child.id();
    let ring = Arc::new(Mutex::new(term::Ring::new(CHECK_RING_CAP)));
    let tasks: Vec<_> = [child.stdout.take().map(|o| tokio::spawn(read_into_ring(o, Arc::clone(&ring)))), child.stderr.take().map(|e| tokio::spawn(read_into_ring(e, Arc::clone(&ring))))]
        .into_iter()
        .flatten()
        .collect();
    let deadline = tokio::time::sleep(limit);
    tokio::pin!(deadline);
    let mut probe = tokio::time::interval(Duration::from_millis(250));
    let reason = loop {
        tokio::select! {
            status = child.wait() => {
                break match status.ok().and_then(|s| s.code()) {
                    Some(code) => format!("The preview command ended (code {code})."),
                    None => "The preview command ended.".to_string(),
                };
            }
            _ = &mut deadline => {
                if let Some(p) = pid { term::kill_child_group(p, &mut child).await; }
                let span = if limit.as_secs() >= 120 { format!("{} minutes", limit.as_secs() / 60) } else { format!("{} seconds", limit.as_secs()) };
                break format!("The preview ran for {span} and was stopped.");
            }
            _ = wait_flag(&mut stop) => {
                if let Some(p) = pid { term::kill_child_group(p, &mut child).await; }
                break "The preview was stopped.".to_string();
            }
            _ = probe.tick(), if !st.up.load(Ordering::Relaxed) => {
                let reach = tokio::net::TcpStream::connect(("127.0.0.1", st.port));
                if tokio::time::timeout(Duration::from_millis(200), reach).await.is_ok_and(|r| r.is_ok()) {
                    st.up.store(true, Ordering::Relaxed);
                }
            }
        }
    };
    // a leader that ended on its own may leave children running: the rest of its group goes too
    if let Some(p) = pid {
        term::kill_leftovers(p);
    }
    for t in tasks {
        let _ = tokio::time::timeout(Duration::from_millis(500), t).await;
    }
    let raw = ring.lock().unwrap().bytes();
    *st.ended.lock().unwrap() = Some((reason, format_check_output(&raw, words)));
}

impl Board {
    /// what the card shows of its preview: starting, up with its link, or ended with the reason
    pub(crate) fn preview_view(&self, id: &str) -> Option<Value> {
        let previews = self.previews.lock().unwrap();
        let st = &previews.get(id)?.state;
        let ended = st.ended.lock().unwrap().clone();
        Some(match ended {
            Some((reason, output)) => json!({"state": "ended", "reason": reason, "output": output}),
            None => json!({"state": if st.up.load(Ordering::Relaxed) { "up" } else { "starting" }, "url": format!("http://127.0.0.1:{}/", st.port)}),
        })
    }

    /// starts the project's preview command in the card's worktree on a port of its own ($PORT)
    /// shortcut: a preview command must take its port from $PORT, hi.ai does not check that it does, upgrade when a command can say so in the project
    pub(crate) fn start_preview_with(&self, id: &str, projects_path: &FsPath, limit: Duration, words: Option<Vec<String>>) -> Result<(), Reply> {
        let card = self.cards().into_iter().find(|c| c.id == id).ok_or_else(|| fail(StatusCode::NOT_FOUND, "No such card."))?;
        if card.session || !matches!(card.column, Column::Running | Column::Review) {
            return Err(fail(StatusCode::CONFLICT, "A preview runs only while the card is in Running or Review."));
        }
        let dir = card.worktree.as_deref().and(check_cwd(&card)).ok_or_else(|| fail(StatusCode::CONFLICT, "This card has no worktree on disk to preview."))?;
        let cmd = card_project(&projects::load(projects_path), &card).map(|p| p.preview_command).unwrap_or_default();
        if cmd.trim().is_empty() {
            return Err(fail(StatusCode::BAD_REQUEST, "No preview command is saved for this project."));
        }
        let (stop_tx, stop_rx) = tokio::sync::watch::channel(false);
        let (done_tx, done_rx) = tokio::sync::watch::channel(false);
        let st = {
            let mut previews = self.previews.lock().unwrap();
            if previews.get(id).is_some_and(|r| r.state.ended.lock().unwrap().is_none()) {
                return Err(fail(StatusCode::CONFLICT, "A preview is already running on this card."));
            }
            if previews.values().filter(|r| r.state.ended.lock().unwrap().is_none()).count() >= MAX_PREVIEWS {
                return Err(fail(StatusCode::CONFLICT, format!("{MAX_PREVIEWS} previews are running. Stop one first.")));
            }
            let st = Arc::new(PreviewState { port: free_port().map_err(|e| fail(StatusCode::INTERNAL_SERVER_ERROR, e))?, up: AtomicBool::new(false), ended: Mutex::new(None) });
            previews.insert(id.into(), PreviewRun { state: Arc::clone(&st), stop: stop_tx, done: done_rx });
            st
        };
        tokio::spawn(async move {
            let words = words.unwrap_or_else(rules::private_words);
            run_preview(&cmd, &dir, limit, stop_rx, st, &words).await;
            let _ = done_tx.send(true);
        });
        Ok(())
    }

    pub(crate) async fn stop_preview(&self, id: &str) -> Result<(), Reply> {
        let mut done = {
            let previews = self.previews.lock().unwrap();
            let Some(run) = previews.get(id).filter(|r| r.state.ended.lock().unwrap().is_none()) else {
                return Err(fail(StatusCode::CONFLICT, "No preview is running on this card."));
            };
            let _ = run.stop.send(true);
            run.done.clone()
        };
        let _ = tokio::time::timeout(Duration::from_secs(4), wait_flag(&mut done)).await;
        Ok(())
    }

    /// once a second: a preview whose card is gone, in Backlog or Done, or merged ends with it
    pub(crate) fn reap_previews(&self) {
        let cards = self.cards();
        let alive: HashSet<&str> = cards.iter().filter(|c| matches!(c.column, Column::Running | Column::Review)).map(|c| c.id.as_str()).collect();
        let all: HashSet<&str> = cards.iter().map(|c| c.id.as_str()).collect();
        let mut previews = self.previews.lock().unwrap();
        previews.retain(|id, r| all.contains(id.as_str()) || r.state.ended.lock().unwrap().is_none());
        for (_, r) in previews.iter().filter(|(id, _)| !alive.contains(id.as_str())) {
            let _ = r.stop.send(true);
        }
    }
}

/// starts the preview of a card
async fn preview_card(State(app): State<Arc<App>>, Path(id): Path<String>) -> Response {
    match app.board.start_preview_with(&id, &projects::path(), PREVIEW_LIMIT, None) {
        Ok(()) => StatusCode::ACCEPTED.into_response(),
        Err(r) => r.into_response(),
    }
}

async fn stop_preview_card(State(app): State<Arc<App>>, Path(id): Path<String>) -> Response {
    match app.board.stop_preview(&id).await {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(r) => r.into_response(),
    }
}

/// each address through the report checker's fetch: it opens, it does not open (not found, or the name does not
/// resolve: it may be made up) or it could not be checked; `own` is the card's own preview, which is not fetched
async fn link_marks(urls: Vec<String>, own: Option<String>, allow_local: bool) -> Vec<Value> {
    let mut set = tokio::task::JoinSet::new();
    for (i, url) in urls.into_iter().enumerate() {
        let own = own.clone();
        set.spawn(async move {
            if own.as_deref().is_some_and(|o| url.starts_with(o)) {
                return (i, json!({"url": url, "mark": "preview", "why": "This card's own preview."}));
            }
            let f = crate::report::fetch(&url, allow_local).await;
            let (mark, why) = match f.status {
                "ok" | "not_text" | "too_big" => ("opens", String::new()),
                "http_error" if f.detail == "HTTP 404" || f.detail == "HTTP 410" => ("does_not_open", f.detail),
                // with a proxy set, a name that does not resolve here may resolve there: it is not proven made up
                "error" if f.detail == "The name did not resolve." && !crate::report::proxy_configured() => ("does_not_open", f.detail),
                _ => ("not_checked", f.detail),
            };
            (i, json!({"url": url, "mark": mark, "why": why}))
        });
    }
    let mut out = vec![];
    while let Some(Ok(x)) = set.join_next().await {
        out.push(x);
    }
    out.sort_by_key(|x| x.0);
    out.into_iter().map(|x| x.1).collect()
}

/// the links in the card's agent output (what it last printed), each fetched once on the person's ask
async fn card_links(State(app): State<Arc<App>>, Path(id): Path<String>) -> Response {
    let Some(t) = app.board.term(&id) else {
        return fail(StatusCode::CONFLICT, "This card has no terminal output to read. The agent's output is kept until hi.ai stops.").into_response();
    };
    let text = plain(&t.attach().0);
    let tail: String = text.chars().rev().take(LINK_TEXT_CHARS).collect::<Vec<_>>().into_iter().rev().collect();
    // text from an agent is data: keys and private words are masked and the links are shown as text, never as anchors
    let clean = session::sanitize_text(&tail, &rules::private_words());
    let mut urls = crate::report::urls_in(&clean);
    let more = urls.len().saturating_sub(MAX_LINKS);
    urls.truncate(MAX_LINKS);
    let own = app.board.preview_view(&id).filter(|v| v["state"] != "ended").and_then(|v| v["url"].as_str().map(|u| u.trim_end_matches('/').to_string()));
    Json(json!({"links": link_marks(urls, own, false).await, "more": more})).into_response()
}

/// runs the project's saved check command inside the card's worktree
async fn check_card(State(app): State<Arc<App>>, Path(id): Path<String>) -> Response {
    match app.board.start_check_with(&id, &projects::path(), CHECK_TIMEOUT, None) {
        Ok(()) => StatusCode::ACCEPTED.into_response(),
        Err(r) => r.into_response(),
    }
}

/// stops a running check on a card and its whole process group
async fn stop_check_card(State(app): State<Arc<App>>, Path(id): Path<String>) -> Response {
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

impl Board {
    /// sends a failing check's output to the card's running agent as the next round; the round is counted first, so a second request cannot send the same one
    async fn send_round(&self, id: &str) -> Result<u32, Reply> {
        if self.cards().iter().find(|c| c.id == id).is_some_and(|c| c.rounds >= ROUND_LIMIT) {
            return Err(fail(StatusCode::CONFLICT, "Three rounds did not fix it. A person should look."));
        }
        if self.check_running(id) {
            return Err(fail(StatusCode::CONFLICT, "Wait for the running check to finish."));
        }
        let Some(t) = self.term(id).filter(|t| t.exit_code().is_none()) else {
            return Err(fail(StatusCode::CONFLICT, "The card's agent is not running."));
        };
        let (ck, next_round) = self.take_round(id)?;
        let message = round_message(&ck, next_round, &rules::private_words());
        paste(&t, &message).await;
        let card = self.cards().into_iter().find(|c| c.id == id);
        crate::record::sent(&crate::record::file_of(&self.path), &format!("round {id}"), card.as_ref().map_or("", |c| c.agent.as_str()), card.as_ref().and_then(|c| c.folder.as_deref()), &message);
        Ok(next_round)
    }

    /// counts the next round of a card with a failing check and returns that check
    fn take_round(&self, id: &str) -> Result<(CheckResult, u32), Reply> {
        self.edit(|cards| {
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
        })
    }
}

/// sends a failing check's output to the card's running agent as the next round
async fn round_card(State(app): State<Arc<App>>, Path(id): Path<String>) -> Response {
    match app.board.send_round(&id).await {
        Ok(n) => Json(json!({"rounds": n})).into_response(),
        Err(r) => r.into_response(),
    }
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
    session_source_with(app, cfg.as_ref(), card)
}

fn session_source_with(app: &App, cfg: Option<&agent::Config>, card: &Card) -> SessionSource {
    let spec = cfg.and_then(|c| c.resolve_interactive(&card.agent).ok());
    let program = spec.as_ref().and_then(|s| s.command.first().cloned()).unwrap_or_default();
    let exe = exe_of(std::slice::from_ref(&program));
    // a Hermes pane keeps its session in its profile's home: the picked one, else the one its command names
    let profile = card.profile.clone().or_else(|| spec.as_ref().and_then(|s| flag(&s.command, "-p").or_else(|| flag(&s.command, "--profile"))));
    // a pane on a model server on this computer: the model its agent reports runs here
    let local = card.model.as_deref().and_then(|m| cfg?.resolve(m).ok()).and_then(|s| flag(&s.command, "--endpoint")).is_some_and(|b| on_this_computer(&b));
    let (log, folder) = (agy_log(app, &card.id), card.worktree.clone().or(card.folder.clone()).unwrap_or_default());
    let tty = app.board.term(&card.id).and_then(|t| t.tty());
    SessionSource { exe, program, profile, local, log, folder, tty, transcript: card.transcript.clone(), created: card.created }
}

/// the session of a card's agent as its own records give it: Err(why) when the agent has no record to read yet
fn read_card_session(src: &SessionSource) -> Result<Result<session::Session, String>, &'static str> {
    match src.exe.as_str() {
        "agy" => match session::agy_transcript(&src.log).filter(|p| p.is_file()) {
            Some(p) => Ok(session::read_agy(&p)),
            None => Err("agy names its conversation after your first message."),
        },
        "hermes" => match src.tty.clone().map_or(Ok(None), |t| session::hermes(&src.program, src.profile.as_deref(), &t, std::path::Path::new(&src.folder), src.created)) {
            Ok(Some(s)) => Ok(Ok(s)),
            Ok(None) => Err("Hermes names this terminal's session after its first answer (with its session.terminal_continue setting on, the default)."),
            Err(e) => Ok(Err(e)),
        },
        _ => match src.transcript.as_deref().and_then(session::allowed) {
            Some(p) if p.is_file() => Ok(session::read(&p)),
            Some(_) => Err("The session has not written its first turn yet."),
            None => Err("This agent has not reported a session file yet. Claude Code reports it with its first prompt."),
        },
    }
}

/// the span of one finished run of the builder, in unix seconds
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq)]
pub struct RoundRun {
    pub start: i64,
    pub end: i64,
}

/// what one role cost on one card, or summed for a project
#[derive(Serialize, Default, Clone, Debug, PartialEq)]
pub struct RoleCost {
    /// runs of the role (the lead's brief runs, the builder's one session)
    pub runs: u32,
    /// seconds of work; none when hi.ai did not keep the time
    pub secs: Option<u64>,
    /// tokens in and out of every run that reported them, cache reads included; none when no run did
    pub tokens: Option<u64>,
    /// runs whose tokens could not be read
    pub unknown: u32,
    /// why the builder's tokens cannot be read
    #[serde(skip_serializing_if = "Option::is_none")]
    pub why: Option<String>,
    /// at least one count is an estimate, not the agent's own
    pub estimated: bool,
}

impl RoleCost {
    fn add(&mut self, o: &RoleCost) {
        self.runs += o.runs;
        self.unknown += o.unknown;
        self.estimated |= o.estimated;
        for (a, b) in [(&mut self.secs, o.secs), (&mut self.tokens, o.tokens)] {
            *a = match (*a, b) {
                (None, None) => None,
                (x, y) => Some(x.unwrap_or(0) + y.unwrap_or(0)),
            };
        }
    }
}

/// shortcut: a review run by another agent is not counted as the lead's cost, only the brief runs are; upgrade when the review's own time and tokens are kept
/// the lead writes the card's brief: its runs are in the agent log under the node "brief <card>"
fn lead_cost(log: &str, id: &str) -> RoleCost {
    let node = format!("brief {id}");
    let mut c = RoleCost::default();
    for v in log.lines().filter_map(|l| serde_json::from_str::<Value>(l).ok()).filter(|v| v["node"] == node.as_str()) {
        c.runs += 1;
        c.secs = Some(c.secs.unwrap_or(0) + crate::round_to_u64(v["secs"].as_f64().unwrap_or(0.0)));
        match (v["in_tokens"].as_u64(), v["out_tokens"].as_u64()) {
            (None, None) => c.unknown += 1,
            (i, o) => c.tokens = Some(c.tokens.unwrap_or(0) + i.unwrap_or(0) + o.unwrap_or(0)),
        }
    }
    c
}

/// the builder is the agent in the card's terminal: its time is kept by the board, its tokens are its own session record
fn builder_cost(card: &Card, now: i64, session: &Result<session::Session, String>) -> RoleCost {
    let live = card.work_since.map_or(0, |s| u64::try_from(now - s).unwrap_or(0));
    let mut c = RoleCost { runs: 1, secs: (card.work_secs + live > 0).then_some(card.work_secs + live), ..Default::default() };
    match session {
        Ok(s) => {
            c.tokens = Some(s.fresh + s.cache_read + s.cache_new + s.output);
            c.estimated = s.estimated.is_some();
        }
        Err(why) => (c.unknown, c.why) = (1, Some(why.clone())),
    }
    c
}

/// one round of the builder: one run of the agent on the card, with the time it ran and the tokens its turns used
#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct RoundCost {
    pub secs: u64,
    /// none when the session record cannot place the round's turns; never a zero for an unknown count
    pub tokens: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub why: Option<String>,
    /// the counts are estimated, not the agent's own
    pub estimated: bool,
}

/// the card's rounds: each kept run span, plus the run that is going on now; the session turns inside a span are its tokens
fn rounds_cost(card: &Card, now: i64, session: &Result<session::Session, String>) -> Vec<RoundCost> {
    let mut spans = card.round_runs.clone();
    if let Some(start) = card.work_since {
        spans.push(RoundRun { start, end: now });
    }
    spans
        .iter()
        .map(|r| {
            let secs = u64::try_from(r.end - r.start).unwrap_or(0);
            match session {
                Ok(s) => match tokens_between(s, r) {
                    Some(tokens) => RoundCost { secs, tokens: Some(tokens), why: None, estimated: s.estimated.is_some() },
                    None => RoundCost { secs, tokens: None, why: Some("A turn in the record has no readable time.".into()), estimated: false },
                },
                Err(why) => RoundCost { secs, tokens: None, why: Some(why.clone()), estimated: false },
            }
        })
        .collect()
}

/// the tokens of the turns answered inside a round; none when a turn's time cannot be read, so no part is left out unseen
fn tokens_between(s: &session::Session, r: &RoundRun) -> Option<u64> {
    let mut sum = 0;
    for t in &s.turns {
        let at = i64::try_from(crate::usage::parse_iso(&t.time)?).ok()?;
        if (r.start..=r.end).contains(&at) {
            sum += t.fresh + t.cache_read + t.cache_new + t.output;
        }
    }
    Some(sum)
}

/// per card and per project: what the lead and the builders cost; `read` gives a card's session record
fn costs_in(cards: &[Card], store: &projects::Store, log: &str, now: i64, read: impl Fn(&Card) -> Result<session::Session, String>) -> Value {
    let mut per_card = serde_json::Map::new();
    let mut per_project: Vec<(String, String, RoleCost, RoleCost)> = vec![];
    for c in cards.iter().filter(|c| !c.session && c.test.is_none()) {
        let lead = lead_cost(log, &c.id);
        let started = !matches!(c.column, Column::Backlog | Column::ContextReady);
        let session = started.then(|| read(c));
        let builder = session.as_ref().map(|s| builder_cost(c, now, s));
        let rounds = session.as_ref().map(|s| rounds_cost(c, now, s)).unwrap_or_default();
        let proj = card_project(store, c);
        if let Some(p) = &proj {
            let i = per_project.iter().position(|x| x.0 == p.id).unwrap_or_else(|| {
                per_project.push((p.id.clone(), p.name.clone(), RoleCost::default(), RoleCost::default()));
                per_project.len() - 1
            });
            per_project[i].2.add(&lead);
            if let Some(b) = &builder {
                per_project[i].3.add(b);
            }
        }
        if lead.runs > 0 || builder.is_some() {
            per_card.insert(c.id.clone(), json!({"lead": lead, "builder": builder, "rounds": rounds}));
        }
    }
    let projects: Vec<Value> = per_project.into_iter().map(|(id, name, lead, builder)| json!({"id": id, "name": name, "lead": lead, "builder": builder})).collect();
    json!({"cards": per_card, "projects": projects})
}

fn file_stamp(p: &FsPath) -> Option<Stamp> {
    let m = fs::metadata(p).ok()?;
    Some((m.len(), m.modified().ok()))
}

/// the record a card's session is read from, for its stamp; Hermes keeps no file hi.ai can stamp
fn session_stamp(src: &SessionSource) -> Option<Stamp> {
    match src.exe.as_str() {
        "agy" => session::agy_transcript(&src.log).and_then(|p| file_stamp(&p)),
        "hermes" => None,
        _ => src.transcript.as_deref().and_then(session::allowed).and_then(|p| file_stamp(&p)),
    }
}

impl Board {
    /// a card's session record, read again only when its file changed (a Hermes export: after EXPORT_KEEP)
    fn cached_session(&self, id: &str, stamp: Option<Stamp>, export: bool, read: impl FnOnce() -> Result<session::Session, String>) -> Result<session::Session, String> {
        if let Some((old, at, r)) = self.costs_seen.lock().unwrap().sessions.get(id) {
            let same = match (&stamp, old) {
                (Some(a), Some(b)) => a == b,
                _ => export && at.elapsed() < EXPORT_KEEP,
            };
            if same {
                return r.clone();
            }
        }
        let r = read();
        self.costs_seen.lock().unwrap().sessions.insert(id.to_string(), (stamp, Instant::now(), r.clone()));
        r
    }

    /// the agent log, read again only when its file changed
    fn cached_log(&self, path: &FsPath) -> String {
        let stamp = file_stamp(path);
        if let Some((old, text)) = &self.costs_seen.lock().unwrap().log {
            if stamp.as_ref() == Some(old) {
                return text.clone();
            }
        }
        let text = fs::read_to_string(path).unwrap_or_default();
        self.costs_seen.lock().unwrap().log = stamp.map(|s| (s, text.clone()));
        text
    }
}

/// time and tokens per role for every card and project; read only.
/// The page asks every 10 s: the answer is kept for COSTS_KEEP, a record is read again only when its file changed, and
/// one reader runs at a time (a Hermes card costs a process).
pub async fn costs(State(app): State<Arc<App>>) -> Response {
    let _one = app.board.costs_run.lock().await;
    if let Some((at, v)) = &app.board.costs_seen.lock().unwrap().answer {
        if at.elapsed() < COSTS_KEEP {
            return Json(v.clone()).into_response();
        }
    }
    let a = app.clone();
    let got = tokio::task::spawn_blocking(move || {
        let cards: Vec<Card> = a.board.cards().into_iter().filter(|c| c.test.is_none()).collect();
        let store = projects::load(&projects::path());
        let log = a.board.cached_log(&a.files.log);
        a.board.costs_seen.lock().unwrap().sessions.retain(|id, _| cards.iter().any(|c| &c.id == id));
        let sources: HashMap<String, SessionSource> = cards.iter().filter(|c| !c.session).map(|c| (c.id.clone(), session_source(&a, c))).collect();
        costs_in(&cards, &store, &log, now_secs(), |c| match sources.get(&c.id) {
            Some(src) => a.board.cached_session(&c.id, session_stamp(src), src.exe == "hermes", || match read_card_session(src) {
                Ok(r) => r,
                Err(why) => Err(why.to_string()),
            }),
            None => Err("This card has no agent session.".to_string()),
        })
    })
    .await;
    match got {
        Ok(v) => {
            app.board.costs_seen.lock().unwrap().answer = Some((Instant::now(), v.clone()));
            Json(v).into_response()
        }
        Err(_) => fail(StatusCode::INTERNAL_SERVER_ERROR, "The costs could not be read.").into_response(),
    }
}

/// what the card's agent session spent, turn by turn, when its agent reports a transcript
async fn session_view(State(app): State<Arc<App>>, Path(id): Path<String>) -> Response {
    let Some(card) = app.board.cards().into_iter().find(|c| c.id == id) else {
        return fail(StatusCode::NOT_FOUND, "No such card.").into_response();
    };
    let src = session_source(&app, &card);
    let local = src.local;
    // each agent keeps its session its own way: Claude Code reports a transcript, agy names it in its log, Hermes exports it
    let got = tokio::task::spawn_blocking(move || read_card_session(&src)).await;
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

const MAX_TASK_STEPS: usize = 200;
const MAX_STEP_SUBJECT_CHARS: usize = 300;
// shortcut: reads step files up to 1 MB each; raise if a Claude Code task grows past that
const MAX_STEP_FILE_BYTES: u64 = 1 << 20;
// shortcut: skips Gemini chat files larger than 20 MB so one huge session cannot stall /board/tasks.json; raise or stream backwards if sessions grow past this
const MAX_GEMINI_FILE_BYTES: u64 = 20 * 1024 * 1024;
// shortcut: inspects at most the 50 newest Codex rollout files per card when matching cwd; raise if many sessions share a day
const MAX_CODEX_SCAN_FILES: usize = 50;
const SESSION_MTIME_SLACK_SECS: i64 = 60;

enum SessionSteps {
    Found(Vec<TaskStep>),
    NoFile,
    NoList,
}

fn trim_trailing_slash(s: &str) -> &str {
    let t = s.trim_end_matches('/');
    if t.is_empty() && s.starts_with('/') {
        "/"
    } else {
        t
    }
}

fn session_cutoff(created: i64) -> SystemTime {
    let secs = u64::try_from(created.saturating_sub(SESSION_MTIME_SLACK_SECS)).unwrap_or(0);
    UNIX_EPOCH + Duration::from_secs(secs)
}

fn subdirs(dir: &FsPath) -> impl Iterator<Item = PathBuf> {
    fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.is_dir())
}

fn numbered_steps<'a>(items: impl Iterator<Item = (&'a str, &'a str)>) -> Vec<TaskStep> {
    items
        .take(MAX_TASK_STEPS)
        .enumerate()
        .map(|(i, (subject, status))| TaskStep { id: (i + 1).to_string(), subject: subject.chars().take(MAX_STEP_SUBJECT_CHARS).collect(), status: status.to_string() })
        .collect()
}

#[derive(Serialize, Clone, Debug, PartialEq)]
struct TaskStep {
    id: String,
    subject: String,
    status: String,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
struct TaskRow {
    id: String,
    task: String,
    column: Column,
    done: bool,
    agent: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    steps: Option<Vec<TaskStep>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    steps_none: Option<String>,
}

fn valid_session_id(id: &str) -> bool {
    !id.is_empty() && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
}

fn parse_step(bytes: &[u8]) -> Option<(u64, TaskStep)> {
    let v: Value = serde_json::from_slice(bytes).ok()?;
    let id = match v.get("id") {
        Some(Value::String(s)) if !s.trim().is_empty() => s.trim().to_string(),
        Some(Value::Number(n)) => n.to_string(),
        _ => return None,
    };
    let num = id.parse::<u64>().unwrap_or(u64::MAX);
    let subject = v.get("subject").and_then(Value::as_str)?;
    let status = v.get("status").and_then(Value::as_str)?;
    let subject: String = subject.chars().take(MAX_STEP_SUBJECT_CHARS).collect();
    Some((num, TaskStep { id, subject, status: status.to_string() }))
}

fn read_claude_steps(transcript: &str, claude_home: &FsPath) -> Vec<TaskStep> {
    let Some(stem) = FsPath::new(transcript).file_stem().and_then(|s| s.to_str()) else {
        return vec![];
    };
    if !valid_session_id(stem) {
        return vec![];
    }
    let Ok(entries) = fs::read_dir(claude_home.join("tasks").join(stem)) else {
        return vec![];
    };
    let mut parsed: Vec<(u64, TaskStep)> = entries
        .flatten()
        .filter_map(|e| {
            let p = e.path();
            if p.extension().is_none_or(|x| x != "json") || !p.is_file() {
                return None;
            }
            if fs::metadata(&p).ok().is_none_or(|m| m.len() > MAX_STEP_FILE_BYTES) {
                return None;
            }
            parse_step(&fs::read(&p).ok()?)
        })
        .collect();
    parsed.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.id.cmp(&b.1.id)));
    parsed.truncate(MAX_TASK_STEPS);
    parsed.into_iter().map(|(_, s)| s).collect()
}

fn codex_rollout_files(home: &FsPath, cutoff: SystemTime) -> Vec<PathBuf> {
    let mut files: Vec<(SystemTime, PathBuf)> = vec![];
    // walk exactly 3 levels: YYYY / MM / DD / rollout-*.jsonl
    for y in subdirs(&home.join(".codex").join("sessions")) {
        for m in subdirs(&y) {
            for d in subdirs(&m) {
                let Ok(entries) = fs::read_dir(&d) else {
                    continue;
                };
                for f in entries.flatten() {
                    let Ok(name) = f.file_name().into_string() else {
                        continue;
                    };
                    if !name.starts_with("rollout-") || !name.ends_with(".jsonl") {
                        continue;
                    }
                    let p = f.path();
                    let Ok(meta) = fs::metadata(&p) else {
                        continue;
                    };
                    if !meta.is_file() {
                        continue;
                    }
                    let Ok(mtime) = meta.modified() else {
                        continue;
                    };
                    if mtime >= cutoff {
                        files.push((mtime, p));
                    }
                }
            }
        }
    }
    files.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| b.1.cmp(&a.1)));
    files.truncate(MAX_CODEX_SCAN_FILES);
    files.into_iter().map(|(_, p)| p).collect()
}

// Shape from notes, NOT confirmed against real Codex rollout files (Codex 0.163.0 is on the test VM but not signed in, so no real record exists yet):
// line is JSON with payload.type == "function_call", payload.name == "update_plan",
// payload.arguments (JSON string or object) -> {"plan": [{"step": "...", "status": "pending"|"in_progress"|"completed"}], ...}
fn parse_codex_plan_line(v: &Value) -> Option<Vec<TaskStep>> {
    let payload = v.get("payload")?;
    if payload.get("type").and_then(Value::as_str) != Some("function_call") || payload.get("name").and_then(Value::as_str) != Some("update_plan") {
        return None;
    }
    let parsed;
    let args = match payload.get("arguments") {
        Some(Value::String(s)) => {
            parsed = serde_json::from_str::<Value>(s).ok()?;
            &parsed
        }
        Some(obj @ Value::Object(_)) => obj,
        _ => return None,
    };
    let plan = args.get("plan").and_then(Value::as_array)?;
    Some(numbered_steps(plan.iter().filter_map(|item| {
        let subject = item.get("step").and_then(Value::as_str)?;
        let status = item.get("status").and_then(Value::as_str)?;
        Some((subject, status))
    })))
}

fn read_codex_steps(folder: &str, created: i64, home: &FsPath) -> SessionSteps {
    let folder = trim_trailing_slash(folder.trim());
    if folder.is_empty() {
        return SessionSteps::NoFile;
    }
    // Shape from notes, NOT confirmed against real Codex rollout files (Codex 0.163.0 is on the test VM but not signed in, so no real record exists yet):
    // first line has payload.cwd matching the card's folder
    for path in codex_rollout_files(home, session_cutoff(created)) {
        let Ok(file) = fs::File::open(&path) else {
            continue;
        };
        let mut lines = BufReader::new(file).lines();
        let Some(Ok(first)) = lines.next() else {
            continue;
        };
        let Ok(first_val) = serde_json::from_str::<Value>(&first) else {
            continue;
        };
        let Some(cwd) = first_val.get("payload").and_then(|p| p.get("cwd")).and_then(Value::as_str) else {
            continue;
        };
        if trim_trailing_slash(cwd) != folder {
            continue;
        }
        let mut last_plan = parse_codex_plan_line(&first_val);
        for line in lines.map_while(Result::ok) {
            if let Ok(v) = serde_json::from_str::<Value>(&line) {
                if let Some(steps) = parse_codex_plan_line(&v) {
                    last_plan = Some(steps);
                }
            }
        }
        return match last_plan {
            Some(steps) => SessionSteps::Found(steps),
            None => SessionSteps::NoList,
        };
    }
    SessionSteps::NoFile
}

fn gemini_project_matches(proj_dir: &FsPath, folder: &str) -> bool {
    let root_file = proj_dir.join(".project_root");
    let Ok(meta) = fs::metadata(&root_file) else {
        return false;
    };
    if !meta.is_file() || meta.len() > MAX_STEP_FILE_BYTES {
        return false;
    }
    let Ok(file) = fs::File::open(&root_file) else {
        return false;
    };
    let Some(Ok(first)) = BufReader::new(file).lines().next() else {
        return false;
    };
    trim_trailing_slash(first.trim()) == folder
}

fn gemini_session_file(home: &FsPath, folder: &str, cutoff: SystemTime) -> Option<PathBuf> {
    let mut best: Option<(SystemTime, PathBuf)> = None;
    for proj in subdirs(&home.join(".gemini").join("tmp")) {
        if !gemini_project_matches(&proj, folder) {
            continue;
        }
        let Ok(entries) = fs::read_dir(proj.join("chats")) else {
            continue;
        };
        for f in entries.flatten() {
            let Ok(name) = f.file_name().into_string() else {
                continue;
            };
            if !name.starts_with("session-") || !(name.ends_with(".json") || name.ends_with(".jsonl")) {
                continue;
            }
            let p = f.path();
            let Ok(meta) = fs::metadata(&p) else {
                continue;
            };
            if !meta.is_file() || meta.len() > MAX_GEMINI_FILE_BYTES {
                continue;
            }
            let Ok(mtime) = meta.modified() else {
                continue;
            };
            if mtime >= cutoff && best.as_ref().is_none_or(|b| mtime > b.0 || (mtime == b.0 && p > b.1)) {
                best = Some((mtime, p));
            }
        }
    }
    best.map(|(_, p)| p)
}

// Shape from notes, NOT confirmed against real Gemini CLI chat files (Gemini 0.64.0 is on the test VM but not signed in, so no real record exists yet):
// .json: {"messages": [{"toolCalls": [{"name": "write_todos", "args": {"todos": [{"description": "...", "status": "pending"|"in_progress"|"completed"|"cancelled"}]}}]}]}
// .jsonl: one JSON object per line, either {"messages": [...]} or a message object itself with "toolCalls": [...]
fn parse_gemini_tool_calls(msg: &Value) -> Option<Vec<TaskStep>> {
    let calls = msg.get("toolCalls").and_then(Value::as_array)?;
    let mut last = None;
    for call in calls {
        if call.get("name").and_then(Value::as_str) != Some("write_todos") {
            continue;
        }
        let Some(todos) = call.get("args").and_then(|a| a.get("todos")).and_then(Value::as_array) else {
            continue;
        };
        last = Some(numbered_steps(todos.iter().filter_map(|item| {
            let subject = item.get("description").and_then(Value::as_str)?;
            let status = item.get("status").and_then(Value::as_str)?;
            Some((subject, status))
        })));
    }
    last
}

fn parse_gemini_value(v: &Value) -> Option<Vec<TaskStep>> {
    let mut last = None;
    if let Some(msgs) = v.get("messages").and_then(Value::as_array) {
        for msg in msgs {
            if let Some(steps) = parse_gemini_tool_calls(msg) {
                last = Some(steps);
            }
        }
    }
    if let Some(steps) = parse_gemini_tool_calls(v) {
        last = Some(steps);
    }
    last
}

fn read_gemini_steps(folder: &str, created: i64, home: &FsPath) -> SessionSteps {
    let folder = trim_trailing_slash(folder.trim());
    if folder.is_empty() {
        return SessionSteps::NoFile;
    }
    let Some(path) = gemini_session_file(home, folder, session_cutoff(created)) else {
        return SessionSteps::NoFile;
    };
    let mut last = None;
    if path.extension().and_then(|e| e.to_str()) == Some("jsonl") {
        let Ok(file) = fs::File::open(&path) else {
            return SessionSteps::NoFile;
        };
        for line in BufReader::new(file).lines().map_while(Result::ok) {
            if let Ok(v) = serde_json::from_str::<Value>(&line) {
                if let Some(steps) = parse_gemini_value(&v) {
                    last = Some(steps);
                }
            }
        }
    } else {
        let Ok(bytes) = fs::read(&path) else {
            return SessionSteps::NoFile;
        };
        if let Ok(v) = serde_json::from_slice::<Value>(&bytes) {
            last = parse_gemini_value(&v);
        }
    }
    match last {
        Some(steps) => SessionSteps::Found(steps),
        None => SessionSteps::NoList,
    }
}

fn session_steps_result(res: SessionSteps) -> (Option<Vec<TaskStep>>, Option<String>) {
    match res {
        SessionSteps::Found(steps) => (Some(steps), None),
        SessionSteps::NoFile => (None, Some("No session file was found for this card yet.".to_string())),
        SessionSteps::NoList => (None, Some("This session has no task list yet.".to_string())),
    }
}

fn card_in_current_project(store: &projects::Store, card: &Card) -> bool {
    let Some(cur_id) = store.current.as_deref().filter(|id| store.projects.iter().any(|p| p.id == *id)) else {
        return true;
    };
    card_project(store, card).is_some_and(|p| p.id == cur_id)
}

fn agent_display_name(agent_key: &str, exe: &str) -> String {
    let bin = if exe.is_empty() { agent_key.strip_prefix("cli/").unwrap_or_else(|| agent_key.split('/').next().unwrap_or(agent_key)) } else { exe };
    crate::catalog::find(bin).map_or_else(|| bin.to_string(), |c| c.name.to_string())
}

fn tasks_in(app: &App, projects_path: &FsPath, claude_home: &FsPath, home: &FsPath) -> Vec<TaskRow> {
    let proj_store = projects::load(projects_path);
    let cfg = agent::Config::load(&app.files.config).ok();
    app.board
        .cards()
        .into_iter()
        .filter(|c| c.test.is_none() && card_in_current_project(&proj_store, c))
        .map(|c| {
            let (steps, steps_none) = if matches!(c.column, Column::Backlog | Column::ContextReady) || c.agent.trim().is_empty() {
                (None, None)
            } else {
                let src = session_source_with(app, cfg.as_ref(), &c);
                match src.exe.as_str() {
                    "claude" => match c.transcript.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                        Some(t) => (Some(read_claude_steps(t, claude_home)), None),
                        None => (None, Some("This card has no session yet.".to_string())),
                    },
                    "codex" => session_steps_result(read_codex_steps(&src.folder, src.created, home)),
                    "gemini" => session_steps_result(read_gemini_steps(&src.folder, src.created, home)),
                    _ => {
                        let name = agent_display_name(&c.agent, &src.exe);
                        (None, Some(format!("hi.ai cannot read the task list of {name} yet.")))
                    }
                }
            };
            TaskRow { id: c.id, task: c.task, column: c.column, done: c.column == Column::Done, agent: c.agent, steps, steps_none }
        })
        .collect()
}

pub(crate) async fn tasks_with(app: &Arc<App>, projects_path: &FsPath, claude_home: &FsPath, home: &FsPath) -> Response {
    let (a, ppath, chome, uhome) = (app.clone(), projects_path.to_path_buf(), claude_home.to_path_buf(), home.to_path_buf());
    match tokio::task::spawn_blocking(move || tasks_in(&a, &ppath, &chome, &uhome)).await {
        Ok(rows) => Json(json!({"tasks": rows})).into_response(),
        Err(_) => fail(StatusCode::INTERNAL_SERVER_ERROR, "The tasks could not be read.").into_response(),
    }
}

/// cards of the chosen project as a task list, with agent task steps when readable; read only
pub async fn tasks(State(app): State<Arc<App>>) -> Response {
    let claude_home = session::projects_dir().parent().map(FsPath::to_path_buf).unwrap_or_else(crate::budget::claude_home);
    tasks_with(&app, &projects::path(), &claude_home, &crate::budget::home_dir()).await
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
pub async fn conversation(State(app): State<Arc<App>>, Path(id): Path<String>) -> Response {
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

async fn stop_card(State(app): State<Arc<App>>, Path(id): Path<String>) -> Response {
    match app.board.term(&id) {
        Some(t) => {
            t.stop().await;
            StatusCode::NO_CONTENT.into_response()
        }
        None => fail(StatusCode::NOT_FOUND, "That card has no terminal.").into_response(),
    }
}

pub async fn ws(State(app): State<Arc<App>>, Path(id): Path<String>, phone: Option<axum::Extension<crate::phone::PhoneConn>>, up: WebSocketUpgrade) -> Response {
    let from_phone = phone.is_some();
    match app.board.term(&id) {
        Some(t) => up.on_upgrade(move |s| pump(s, app, t, from_phone, id)),
        None => fail(StatusCode::NOT_FOUND, "That card has no terminal.").into_response(),
    }
}

/// buffer first, then live output; keys and resizes come back as JSON text, unless the other end only reads
async fn pump(mut s: WebSocket, app: Arc<App>, t: Arc<Term>, from_phone: bool, id: String) {
    let mut tap = crate::record::LineTap::default();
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
                        for line in tap.feed(i) {
                            // a shell is not an agent: its commands are not requests
                            if let Some(c) = app.board.cards().into_iter().find(|c| c.id == id).filter(|c| !c.agent.starts_with("shell")) {
                                crate::record::typed(&crate::record::file_of(&app.board.path), &id, &c.agent, c.folder.as_deref(), &line);
                            }
                        }
                    } else if let (Some(c), Some(r)) = (v["resize"][0].as_u64(), v["resize"][1].as_u64()) {
                        t.resize(c.min(1000) as u16, r.min(1000) as u16);
                    }
                }
                Some(Ok(Message::Close(_))) | Some(Err(_)) | None => return,
                _ => {}
            },
            out = rx.recv() => match out {
                Ok(Some(bytes)) => {
                    // None: too slow to follow, as below
                    let Some((bytes, ended)) = crate::term::coalesce(&mut rx, bytes).await else { return };
                    if s.send(Message::Binary(bytes.into())).await.is_err() {
                        return;
                    }
                    if ended {
                        let _ = s.send(Message::Text(json!({"exit": t.exit_code()}).to_string().into())).await;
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

/// the two routes that carry their own secret in the address, so they stay outside the page gate: an agent's hook
/// posts from its own process, and a pane on a model server talks through the relay
pub(crate) fn open_routes() -> axum::Router<std::sync::Arc<crate::App>> {
    use axum::routing::{any, post};
    axum::Router::new().route("/board/{id}/hook", post(hook)).route("/relay/{tok}/{name}/{*rest}", any(relay))
}

/// this module's routes; main.rs merges them into the listener, behind its doors
pub(crate) fn routes() -> axum::Router<std::sync::Arc<crate::App>> {
    use axum::routing::{get, post};
    axum::Router::new()
        .route("/board.json", get(state))
        .route("/board/tasks.json", get(tasks))
        .route("/board/costs", get(costs))
        .route("/testset", get(testset::show))
        .route("/testset/task", post(testset::task_add))
        .route("/testset/task/edit", post(testset::task_edit))
        .route("/testset/task/remove", post(testset::task_remove))
        .route("/testset/compare", get(testset::compare_route))
        .route("/testset/run", post(testset::run_start))
        .route("/testset/run/stop", post(testset::run_stop))
        .route("/board/new", post(new_card))
        .route("/files", post(upload).layer(axum::extract::DefaultBodyLimit::max(MAX_FILE_BYTES)))
        .route("/board/{id}/move", post(move_card))
        .route("/board/{id}/delete", post(delete_card))
        .route("/board/{id}/finding", post(add_finding))
        .route("/board/{id}/start", post(start_card))
        .route("/board/{id}/cancel-hold", post(cancel_hold))
        .route("/board/{id}/stop", post(stop_card))
        .route("/board/{id}/merge", post(merge_card))
        .route("/board/{id}/diff", get(diff))
        .route("/board/{id}/diff/file", get(diff_file))
        .route("/board/{id}/answer", post(answer))
        .route("/term/{id}/ws", get(ws))
        .route("/board/{id}/send", post(send))
        .route("/board/{id}/sent", post(sent))
        .route("/board/{id}/check", post(check_card))
        .route("/board/{id}/check/stop", post(stop_check_card))
        .route("/board/{id}/round", post(round_card))
        .route("/board/{id}/preview", post(preview_card))
        .route("/board/{id}/preview/stop", post(stop_preview_card))
        .route("/board/{id}/pictures", post(pictures::take_card))
        .route("/board/{id}/picture/{width}", get(pictures::picture_file))
        .route("/board/{id}/links", post(card_links))
        .route("/board/{id}/file", get(file_view))
        .route("/board/{id}/review", post(review))
        .route("/board/{id}/brief", post(save_brief))
        .route("/board/{id}/task", post(save_task))
        .route("/board/{id}/brief/write", post(write_brief))
        .route("/board/{id}/translate", post(translate_brief))
        .route("/board/{id}/mode", post(set_mode))
        .route("/board/{id}/skills.json", get(card_skills))
        .route("/board/{id}/session.json", get(session_view))
        .route("/board/{id}/conversation", get(conversation))
}

#[cfg(test)]
mod tests {
    // board.html plus its copy deck: the visible words moved to web/deck.json (guided text)
    fn board_src(web: &FsPath) -> String {
        fs::read_to_string(web.join("board.html")).unwrap() + &fs::read_to_string(web.join("deck.json")).unwrap()
    }

    use super::*;

    #[tokio::test]
    async fn a_pane_on_a_model_server_gets_the_agents_own_variables() {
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
        let c = model_env(&cfg, "big/q", true, "http://127.0.0.1:8664/relay/t0").await.unwrap().into_iter().collect::<std::collections::HashMap<_, _>>();
        assert_eq!((c["ANTHROPIC_BASE_URL"].as_str(), c["ANTHROPIC_AUTH_TOKEN"].as_str(), c["ANTHROPIC_MODEL"].as_str()), ("http://127.0.0.1:8664/relay/t0/big", "local", "q"));
        assert_eq!((c["CLAUDE_CODE_MAX_CONTEXT_TOKENS"].as_str(), c["CLAUDE_CODE_MAX_OUTPUT_TOKENS"].as_str()), ("32768", "8192"));
        assert_eq!(c["ANTHROPIC_API_KEY"], "", "the person's own key is taken out");
        assert_eq!(c["ENABLE_CLAUDEAI_MCP_SERVERS"], "false", "the connectors that need the claude.ai sign-in stay off quietly");
        assert_eq!(
            model_env(&cfg, "gate/q", true, "http://127.0.0.1:8664/relay/t0").await.unwrap().into_iter().collect::<std::collections::HashMap<_, _>>()["CLAUDE_CODE_MAX_CONTEXT_TOKENS"],
            "32768",
            "woken, then asked again"
        );
        assert_eq!(
            model_env(&cfg, "listed/q", true, "http://127.0.0.1:8664/relay/t0").await.unwrap().into_iter().collect::<std::collections::HashMap<_, _>>()["CLAUDE_CODE_MAX_CONTEXT_TOKENS"],
            "65536",
            "from the model list"
        );
        assert_eq!(
            model_env(&cfg, "twins/q", true, "http://127.0.0.1:8664/relay/t0").await.unwrap().into_iter().collect::<std::collections::HashMap<_, _>>()["CLAUDE_CODE_MAX_CONTEXT_TOKENS"],
            "32768",
            "the picked model's window, not the loaded one's or the list's"
        );
        assert!(model_env(&cfg, "twins-small/q", true, "r").await.unwrap_err().contains("window of 16,384 tokens"), "the loaded model's larger window is not taken");
        let small = model_env(&cfg, "small/q", true, "r").await.unwrap_err();
        assert!(small.contains("window of 16,384 tokens") && small.contains("at least 32,768"), "{small}");
        let at = std::time::Instant::now();
        let sleeper = model_env(&cfg, "sleeper/q", true, "r").await.unwrap_err();
        assert!(sleeper.contains("has not loaded its model yet") && sleeper.contains("waited 3 s") && at.elapsed() >= Duration::from_secs(2), "{sleeper}");
        let picky = model_env(&cfg, "picky/q", true, "r").await.unwrap_err();
        assert!(picky.contains("refused the request that loads its model (400: unknown local model 'q'; choose: model-a)") && picky.contains("Its model list has model-a, model-b, not q."), "{picky}");
        let plain = model_env(&cfg, "plain/q", true, "r").await.unwrap_err();
        assert!(plain.contains("does not report its window") && plain.contains("unknown window"), "{plain}");
        let failed = model_env(&cfg, "failing/q", true, "r").await.unwrap_err();
        assert!(failed.contains("did not give its window within 3 s"), "{failed}");
        let down = model_env(&cfg, "local/qwen-3.5-4b", true, "r").await.unwrap_err();
        assert!(down.contains("does not answer at http://127.0.0.1:"), "{down}");
        assert!(model_env(&cfg, "local/qwen-3.5-4b", false, "r").await.is_ok(), "other agents do not need the window");
        assert_eq!((server_root(&cfg, "local").unwrap(), server_root(&cfg, "paid").unwrap()), (format!("http://127.0.0.1:{dead}"), "https://openrouter.ai/api".to_string()));
        assert!(server_root(&cfg, "shell").is_none());
        let o = model_env(&cfg, "paid/b", false, "http://127.0.0.1:8664/relay/t0").await.unwrap().into_iter().collect::<std::collections::HashMap<_, _>>();
        assert_eq!((o["OPENAI_BASE_URL"].as_str(), o["OPENAI_API_KEY"].as_str()), ("https://openrouter.ai/api/v1", "sk-or-test"));
        assert!(
            !model_env(&cfg, "paid/b", true, "http://127.0.0.1:8664/relay/t0").await.unwrap().into_iter().collect::<std::collections::HashMap<_, _>>().contains_key("CLAUDE_CODE_MAX_CONTEXT_TOKENS"),
            "a cloud server is not asked: Claude Code keeps its own guess"
        );
        assert!(model_env(&cfg, "shell/default", true, "x").await.is_err() && model_env(&cfg, "nope/x", true, "x").await.is_err());
        // Claude Code's shape: a system message after the first turn moves to the end of the leading system prompt
        let mut req = json!({"system": [{"type": "text", "text": "a"}], "messages": [{"role": "user", "content": "hi"}, {"role": "system", "content": [{"type": "text", "text": "env"}]}, {"role": "assistant", "content": "ok"}, {"role": "system", "content": "more"}]});
        assert!(fold_system(&mut req));
        assert_eq!(req["system"], json!([{"type": "text", "text": "a"}, {"type": "text", "text": "env"}, {"type": "text", "text": "more"}]));
        assert_eq!(req["messages"].as_array().unwrap().iter().map(|m| m["role"].as_str().unwrap()).collect::<Vec<_>>(), ["user", "assistant"]);
        let mut plain = json!({"system": "a", "messages": [{"role": "user", "content": "hi"}]});
        assert!(!fold_system(&mut plain) && plain["system"] == "a");
        let _ = fs::remove_dir_all(&d);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn stopped_local_server_starts_on_relay_request_and_answers() {
        let standin = Arc::new(crate::local::StandinLocal::new());
        assert!(!standin.is_running("chat"));
        let d = crate::agent::tests::tmp("board-relay-ensure");
        let cfg_path = d.join("agents.json");
        crate::setup::add_model_server(&cfg_path, "local", &standin.base(), "qwen-3.5-4b", "qwen-3.5-4b", None).unwrap();
        let board = Arc::new(Board::load(d.join("board.json"), "127.0.0.1:1"));
        board.tokens.lock().unwrap().insert("t0".into(), "secret-tok".into());
        let app = Arc::new(crate::App {
            graph: serde_json::from_str(crate::DEFAULT_GRAPH).unwrap(),
            brain: crate::Brain::Dry(Duration::ZERO),
            run: Default::default(),
            files: agent::Files { config: cfg_path, log: d.join("calls.jsonl") },
            usage: Default::default(),
            board,
            phone: Default::default(),
        });

        let bad = relay_with(
            app.clone(),
            RelayReq { tok: "wrong".into(), name: "local".into(), rest: "v1/models".into(), q: None, method: Method::GET, headers: HeaderMap::new(), body: Body::empty() },
            |_| async { Ok(()) },
        )
        .await;
        assert_eq!(bad.status(), StatusCode::FORBIDDEN);

        let standin_ref = standin.clone();
        let resp = relay_with(
            app,
            RelayReq {
                tok: "secret-tok".into(),
                name: "local".into(),
                rest: "v1/chat/completions".into(),
                q: None,
                method: Method::POST,
                headers: HeaderMap::new(),
                body: Body::from(r#"{"messages":[{"role":"user","content":"hi"}]}"#),
            },
            move |_root| {
                let s = standin_ref.clone();
                async move { s.ensure_sleep("chat").await.map(|_| ()) }
            },
        )
        .await;
        assert_eq!(resp.status(), StatusCode::OK);
        let bytes = axum::body::to_bytes(resp.into_body(), 1 << 16).await.unwrap();
        assert!(String::from_utf8_lossy(&bytes).contains("relay ok"));
        assert!(standin.is_running("chat"));
        let _ = fs::remove_dir_all(&d);
    }

    /// a provider that answers only a request that carries its gateway header: the relay and the model listing send it
    #[tokio::test]
    async fn saved_headers_reach_the_relay_and_the_model_listing() {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://127.0.0.1:{}/v1", l.local_addr().unwrap().port());
        std::thread::spawn(move || {
            for mut c in l.incoming().flatten() {
                let mut buf = [0u8; 8192];
                let n = std::io::Read::read(&mut c, &mut buf).unwrap_or(0);
                let head = String::from_utf8_lossy(&buf[..n]).to_lowercase();
                let body = if !head.contains("x-gateway: g-1") {
                    ("403 Forbidden", String::new())
                } else if head.starts_with("get /props") {
                    ("200 OK", r#"{"default_generation_settings":{"n_ctx":65536}}"#.into())
                } else {
                    ("200 OK", r#"{"data":[{"id":"model-a"}],"relayed":true}"#.into())
                };
                let _ = std::io::Write::write_all(&mut c, format!("HTTP/1.0 {}\r\nContent-Type: application/json\r\n\r\n{}", body.0, body.1).as_bytes());
            }
        });
        let d = crate::agent::tests::tmp("board-relay-headers");
        let cfg_path = d.join("agents.json");
        crate::setup::add_model_server(&cfg_path, "gated", &base, "model-a", "model-a", None).unwrap();
        fs::write(d.join("headers"), "X-Gateway: g-1\n").unwrap();
        crate::setup::set_headers_arg(&cfg_path, "gated", &d.join("headers").display().to_string()).unwrap();
        // adding another model to the server keeps its headers
        crate::setup::add_model_server(&cfg_path, "gated", &base, "model-b", "model-b", None).unwrap();
        let cfg = agent::Config::load(&cfg_path).unwrap();
        let env = model_env(&cfg, "gated/model-a", true, "http://127.0.0.1:1/relay/t0").await.unwrap().into_iter().collect::<std::collections::HashMap<_, _>>();
        assert_eq!(env["CLAUDE_CODE_MAX_CONTEXT_TOKENS"], "65536");

        let board = Arc::new(Board::load(d.join("board.json"), "127.0.0.1:1"));
        board.tokens.lock().unwrap().insert("t0".into(), "secret-tok".into());
        let app = Arc::new(crate::App {
            graph: serde_json::from_str(crate::DEFAULT_GRAPH).unwrap(),
            brain: crate::Brain::Dry(Duration::ZERO),
            run: Default::default(),
            files: agent::Files { config: cfg_path, log: d.join("calls.jsonl") },
            usage: Default::default(),
            board,
            phone: Default::default(),
        });
        let req = RelayReq { tok: "secret-tok".into(), name: "gated".into(), rest: "v1/models".into(), q: None, method: Method::GET, headers: HeaderMap::new(), body: Body::empty() };
        let resp = relay_with(app, req, |_| async { Ok(()) }).await;
        assert_eq!(resp.status(), StatusCode::OK);
        let bytes = axum::body::to_bytes(resp.into_body(), 1 << 16).await.unwrap();
        assert!(String::from_utf8_lossy(&bytes).contains("relayed"));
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
        assert_eq!(args("hermes -p worker-a chat -q", Some("worker"), Some("model-a")), "hermes -p worker chat --provider openai -m model-a -q");
        assert_eq!(args("hermes --profile x chat -m model-b --provider minimax -q", None, Some("model-a")), "hermes --profile x chat --provider openai -m model-a -q");
        assert_eq!(args("hermes", Some("default"), Some("model-a")), "hermes -p default chat --provider openai -m model-a");
        assert_eq!(args("hermes -p worker-a chat -q", None, None), "hermes -p worker-a chat -q", "nothing picked, nothing changed");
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
            let (w, list) = server_window(&root, m, "local", "", Duration::from_secs(60));
            eprintln!("{m}: {w:?}{list} in {:.1} s", at.elapsed().as_secs_f32());
            assert!(matches!(w, Window::Known(_)), "{m}: {w:?}");
        }
    }

    #[test]
    fn models_window_reads_models_without_waking_and_caches_per_base_and_model() {
        let hits = Arc::new(AtomicU64::new(0));
        let woke = Arc::new(AtomicBool::new(false));
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        let hits_bg = hits.clone();
        let woke_bg = woke.clone();
        std::thread::spawn(move || {
            for mut c in l.incoming().flatten() {
                let mut buf = [0u8; 4096];
                let n = std::io::Read::read(&mut c, &mut buf).unwrap_or(0);
                let line = String::from_utf8_lossy(&buf[..n]).lines().next().unwrap_or_default().to_string();
                if line.starts_with("POST ") {
                    woke_bg.store(true, Ordering::SeqCst);
                }
                hits_bg.fetch_add(1, Ordering::SeqCst);
                let (status, body) = if line.starts_with("GET /v1/models") {
                    ("200 OK", r#"{"data": [{"id": "q", "context_length": 65536, "status": "sleeping"}, {"id": "other", "context_length": 32768}]}"#)
                } else {
                    ("404 Not Found", "{}")
                };
                let _ = std::io::Write::write_all(&mut c, format!("HTTP/1.0 {status}\r\nContent-Type: application/json\r\n\r\n{body}").as_bytes());
            }
        });
        let base = format!("http://127.0.0.1:{port}/v1");
        assert_eq!(models_window(&base, "q"), Some(65536));
        assert_eq!(hits.load(Ordering::SeqCst), 1);
        assert_eq!(models_window(&format!("{base}/"), "q"), Some(65536), "cached by trimmed base + model");
        assert_eq!(hits.load(Ordering::SeqCst), 1);
        assert_eq!(models_window(&base, "other"), Some(32768));
        assert_eq!(hits.load(Ordering::SeqCst), 2);
        assert_eq!(models_window(&base, "missing"), None);
        assert!(!woke.load(Ordering::SeqCst), "models_window must never POST to wake a sleeping model");
        assert_eq!(models_window("https://example.com/v1", "q"), None, "plain http only");
        assert_eq!(models_window("", "q"), None);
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
        let b2 = Board::load(path.clone(), "127.0.0.1:1");
        let cards = b2.cards();
        assert_eq!(cards.len(), 2);
        assert_eq!((cards[0].task.as_str(), cards[0].findings.clone(), cards[0].folder.as_deref()), ("Write a haiku", vec!["Looks fine".to_string()], Some("/tmp")));
        assert_eq!((cards[0].column, cards[1].column), (Column::Review, Column::ContextReady));
        assert_eq!(b2.add("Third", "tool/small", None, false).id, "c3");
        // the newest card goes, the board restarts: its id is not handed out again (its pictures and log would pass on)
        b2.edit(|cs| cs.retain(|c| c.id != "c3"));
        assert_eq!(Board::load(path, "127.0.0.1:1").add("Fourth", "tool/small", None, false).id, "c4");
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn hooks_make_questions_only_for_permissions_and_the_question_tool() {
        let perm = questions_from(&json!({"hook_event_name": "PermissionRequest", "tool_name": "Edit", "tool_input": {"file_path": "/p/a.rs", "old_string": "x"}}));
        assert_eq!((perm.len(), perm[0].kind.as_str(), perm[0].detail.as_str()), (1, "permission", "/p/a.rs"));
        // S135: a finished plan keeps its whole text, to be read aloud
        let plan = "Step one.\n".repeat(100);
        let done = questions_from(&json!({"hook_event_name": "PermissionRequest", "tool_name": "ExitPlanMode", "tool_input": {"plan": plan}}));
        assert_eq!((done[0].tool.as_str(), done[0].detail.as_str()), ("ExitPlanMode", plan.as_str()));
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
        let secret = work::secret_looking;
        assert!(secret(r"C:\work\app\.env") && secret(r"src\id_rsa") && secret(r"C:\k\site.PEM") && secret("a/b/.env.local"));
        // the views refuse every name a commit leaves out
        assert!(secret(".netrc") && secret(".npmrc") && secret("credentials.json") && secret("secrets.yaml") && secret("app.keystore") && secret("id_dsa"));
        assert!(!secret(r"C:\work\app\main.rs") && !secret("src/main.rs") && !secret(".env.example") && !secret("id_rsa.pub"));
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

    #[cfg(unix)]
    #[tokio::test]
    async fn a_limit_message_in_a_terminal_sets_the_agent_to_limit_reached() {
        let dir = agent::tests::tmp("limit-term");
        let gate = dir.join("gate");
        let sh = dir.join("agent.sh");
        // the message is printed after the watch started
        crate::write_script(&sh, &format!("#!/bin/sh\nuntil [ -e {} ]; do sleep 0.05; done\nprintf '\\033[1mIndividual quota reached. Resets in 2h3m\\033[0m\\n'\nsleep 3\n", gate.display()));
        let t = Term::spawn(&[sh.display().to_string()], None, 4096, |_| {}).unwrap();
        let w = tokio::spawn(watch_limit(t.clone(), "term-agy".into(), "agy".into()));
        // let the watch attach before the gate opens
        tokio::time::sleep(Duration::from_millis(200)).await;
        fs::write(&gate, "").unwrap();
        let t0 = tokio::time::Instant::now();
        let hit = loop {
            if let Some(h) = crate::usage::WATCH.hit("term-agy", crate::usage::now()) {
                break h;
            }
            assert!(t0.elapsed() < Duration::from_secs(10), "no hit");
            tokio::time::sleep(Duration::from_millis(20)).await;
        };
        let n = crate::usage::now();
        assert!(hit.0 > n + 2 * 3600 && hit.0 <= n + 2 * 3600 + 3 * 60 + 5 && hit.1.is_none(), "{hit:?}");
        assert!(crate::usage::WATCH.hit("term-other", n).is_none());
        t.stop().await;
        w.abort();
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
        assert_eq!(conversation(State(app.clone()), Path("no-such-id".into())).await.status(), StatusCode::NOT_FOUND);
        let r = conversation(State(app.clone()), Path(card.id.clone())).await;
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

        // the limit also covers the shell writing its pid file, so it must hold on a loaded machine; the wait is on wall time, not on a count of sleeps
        board.start_check_with(&card.id, &pfile, Duration::from_secs(5), Some(vec![])).unwrap();
        let until = Instant::now() + Duration::from_secs(30);
        while !pidfile.is_file() && Instant::now() < until {
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        let child_pid = fs::read_to_string(&pidfile).unwrap_or_default().trim().to_string();
        assert!(!child_pid.is_empty(), "child sleep should have written its pid");

        let res = wait_check_done(&board, &card.id).await;
        assert!(!res.ok && res.timed_out && !res.stopped, "{res:?}");
        // the signal lands a moment after the check reports: until the orphan is reaped `kill -0` still finds it
        let alive = || std::process::Command::new("kill").args(["-0", &child_pid]).status().is_ok_and(|s| s.success());
        let gone_by = Instant::now() + Duration::from_secs(5);
        while alive() && Instant::now() < gone_by {
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        assert!(!alive(), "child sleep {child_pid} should have been killed with the process group");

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

        let res = round_card(State(app.clone()), Path(card.id.clone())).await;
        assert_eq!(res.status(), StatusCode::OK);
        let body: Value = serde_json::from_slice(&axum::body::to_bytes(res.into_body(), 1 << 16).await.unwrap()).unwrap();
        assert_eq!(body["rounds"].as_u64(), Some(1));
        assert_eq!(app.board.cards()[0].rounds, 1);
        let recs = crate::record::list(&crate::record::file_of(&app.board.path));
        assert_eq!(recs.len(), 1);
        let sent_msg = round_message(app.board.cards()[0].check.as_ref().unwrap(), 1, &rules::private_words());
        let proj = dir.file_name().unwrap().to_str().unwrap();
        let round_where = format!("round {}", card.id);
        assert_eq!(
            (
                recs[0]["kind"].as_str(),
                recs[0]["where"].as_str(),
                recs[0]["agent"].as_str(),
                recs[0]["model"].as_str(),
                recs[0]["project"].as_str(),
                recs[0]["state"].as_str(),
                recs[0]["text"].as_str(),
            ),
            (Some("round"), Some(round_where.as_str()), Some("shell"), Some("default"), Some(proj), Some("sent"), Some(sent_msg.as_str()))
        );

        // rounds survive reload
        let reloaded = Board::load(dir.join("board.json"), "127.0.0.1:1");
        assert_eq!(reloaded.cards()[0].rounds, 1);

        tokio::time::sleep(Duration::from_millis(100)).await;
        let seen = plain(&t.attach().0);
        assert!(seen.contains("Round 1 of 3") && seen.contains("broken: unit failure") && seen.contains("Fix the cause, then say when you are done."), "{seen}");
        t.stop().await;

        let _ = fs::remove_dir_all(dir);
    }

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

    async fn resp_json(res: Response) -> Value {
        serde_json::from_slice(&axum::body::to_bytes(res.into_body(), 1 << 16).await.unwrap()).unwrap()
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

    #[cfg(unix)]
    pub(super) async fn wait_for(what: &str, mut ok: impl FnMut() -> bool) {
        for _ in 0..200 {
            if ok() {
                return;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        panic!("did not happen in time: {what}");
    }

    /// waits until `ok()` holds, waking on every board edit or terminal registration
    #[cfg(unix)]
    pub(super) async fn wait_board(b: &Board, what: &str, mut ok: impl FnMut() -> bool) {
        let mut rx = b.changed.subscribe();
        let deadline = tokio::time::Instant::now() + Duration::from_secs(30);
        loop {
            let _ = rx.borrow_and_update();
            if ok() {
                return;
            }
            if tokio::time::timeout_at(deadline, rx.changed()).await.is_err() {
                assert!(ok(), "did not happen in time: {what}");
                return;
            }
        }
    }

    /// waits until `t`'s plain output contains `needle`, waking on each output chunk
    #[cfg(unix)]
    async fn wait_term_output(t: &Term, needle: &str) {
        let (mut buf, mut rx) = t.attach();
        if plain(&buf).contains(needle) {
            return;
        }
        let deadline = tokio::time::Instant::now() + Duration::from_secs(30);
        loop {
            match tokio::time::timeout_at(deadline, rx.recv()).await {
                Ok(Ok(Some(chunk))) => {
                    buf.extend_from_slice(&chunk);
                    if plain(&buf).contains(needle) {
                        return;
                    }
                }
                Ok(Err(tokio::sync::broadcast::error::RecvError::Lagged(_))) => {
                    buf = t.attach().0;
                    if plain(&buf).contains(needle) {
                        return;
                    }
                }
                Ok(Ok(None)) | Ok(Err(tokio::sync::broadcast::error::RecvError::Closed)) => {
                    buf = t.attach().0;
                    assert!(plain(&buf).contains(needle), "terminal ended before {needle:?}");
                    return;
                }
                Err(_) => panic!("did not happen in time: {needle}"),
            }
        }
    }

    /// the agent's hook says its turn ended, then the board acts on it
    #[cfg(unix)]
    async fn turn_end(b: &Arc<Board>, id: &str, pfile: PathBuf, timeout: Duration) {
        b.ask(id, &[], false, Some(true), "hook");
        b.turn_ended_with(id, pfile, timeout, Some(vec![])).await.unwrap();
    }

    /// a card whose stand-in agent (`cat`) is running in its worktree, in Running, with the project's check saved
    #[cfg(unix)]
    fn running_card(tag: &str, check_cmd: &str, auto: bool) -> (PathBuf, PathBuf, Arc<Board>, String, String, Arc<Term>) {
        let (r, pfile, mut store, b, id, wt, _) = review_card_repo(tag, check_cmd);
        store.projects[0].auto_rounds = auto;
        fs::write(&pfile, serde_json::to_vec_pretty(&store).unwrap()).unwrap();
        b.edit(|cards| cards[0].column = Column::Running);
        let t = Term::spawn(&["cat".into()], Some(&wt), 1 << 16, |_| {}).unwrap();
        b.put_term(&id, t.clone());
        (r, pfile, b, id, wt, t)
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_check_that_fails_twice_and_then_passes_lands_in_review_on_its_head() {
        let tag = "auto-rounds-pass";
        // the check command is in the round message and a line with one of the person's private words is dropped, so the path has no digits (a pid can hold "54" or "100")
        let letters: String = std::process::id().to_string().bytes().map(|d| (b'a' + d - b'0') as char).collect();
        let cnt = std::env::temp_dir().join(format!("hiai-{tag}-{letters}"));
        let cmd = format!("n=$(cat {c} 2>/dev/null || echo 0); n=$((n+1)); echo $n > {c}; if [ $n -ge 3 ]; then echo fine; else echo \"broken line $n\"; exit 1; fi", c = cnt.display());
        let (r, pfile, b, id, wt, t) = running_card(tag, &cmd, true);
        for turn in 1u32..=3 {
            turn_end(&b, &id, pfile.clone(), Duration::from_secs(20)).await;
            if turn < 3 {
                wait_for("a round is sent", || b.cards()[0].rounds == turn && !b.check_running(&id)).await;
                assert_eq!(b.cards()[0].column, Column::Running, "a failed check keeps the card with its agent");
            } else {
                wait_for("the card moves to Review", || b.cards()[0].column == Column::Review).await;
            }
        }
        let c = b.cards().remove(0);
        let head = work::head(FsPath::new(&wt)).unwrap();
        assert_eq!(c.rounds, 2);
        assert!(c.check.as_ref().is_some_and(|k| k.ok && k.commit.as_deref() == Some(head.as_str())), "{:?}", c.check);
        assert_eq!(c.note.as_deref(), Some(format!("Check passed on {}.", &head[..7]).as_str()));
        wait_for("the agent got both rounds", || plain(&t.attach().0).contains("Round 2 of 3")).await;
        let seen = plain(&t.attach().0);
        assert!(seen.contains("broken line 1") && seen.contains("broken line 2") && !seen.contains("Round 3 of 3"), "{seen}");
        wait_for("both rounds are recorded", || {
            let recs = crate::record::list(&crate::record::file_of(&b.path));
            recs.iter().filter(|r| r["kind"] == "round" && r["agent"] == "shell" && r["state"] == "sent").count() == 2
        })
        .await;
        let recs = crate::record::list(&crate::record::file_of(&b.path));
        assert_eq!(recs.len(), 2);
        let proj = r.file_name().unwrap().to_str().unwrap();
        let round_where = format!("round {id}");
        for (rec, round_num, line) in [(&recs[1], 1u32, "broken line 1"), (&recs[0], 2u32, "broken line 2")] {
            assert_eq!(
                (rec["kind"].as_str(), rec["where"].as_str(), rec["agent"].as_str(), rec["model"].as_str(), rec["project"].as_str(), rec["state"].as_str()),
                (Some("round"), Some(round_where.as_str()), Some("shell"), Some("default"), Some(proj), Some("sent"))
            );
            let text = rec["text"].as_str().unwrap();
            assert!(text.contains(&format!("Round {round_num} of {ROUND_LIMIT}")) && text.contains(line) && text.ends_with(ROUND_SUFFIX), "{text}");
        }
        t.stop().await;
        let _ = fs::remove_file(&cnt);
        let _ = fs::remove_dir_all(r);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn the_round_limit_a_hanging_check_and_the_off_switch() {
        // always failing: three rounds are sent, the fourth fail goes to Review with the limit note
        let (r, pfile, b, id, _wt, t) = running_card("auto-rounds-limit", "echo nope; exit 1", true);
        for turn in 1u32..=ROUND_LIMIT {
            turn_end(&b, &id, pfile.clone(), Duration::from_secs(20)).await;
            wait_for("a round is sent", || b.cards()[0].rounds == turn && !b.check_running(&id)).await;
        }
        turn_end(&b, &id, pfile.clone(), Duration::from_secs(20)).await;
        wait_for("the limit moves the card", || b.cards()[0].column == Column::Review).await;
        assert_eq!((b.cards()[0].rounds, b.cards()[0].note.as_deref()), (ROUND_LIMIT, Some("Three rounds did not fix it. A person should look.")));
        t.stop().await;
        let _ = fs::remove_dir_all(r);

        // a check that hangs ends at its time limit and the card goes to Review without a round
        let (r, pfile, b, id, _wt, t) = running_card("auto-rounds-hang", "sleep 30", true);
        let started = Instant::now();
        turn_end(&b, &id, pfile, Duration::from_secs(1)).await;
        wait_for("the hanging check ends", || b.cards()[0].column == Column::Review).await;
        let c = b.cards().remove(0);
        assert!(started.elapsed() < Duration::from_secs(10) && c.check.is_some_and(|k| k.timed_out) && c.rounds == 0);
        assert!(c.note.unwrap_or_default().contains("time limit"));
        t.stop().await;
        let _ = fs::remove_dir_all(r);

        // switched off: no check runs, nothing is committed, the card stays as it is
        let marker = std::env::temp_dir().join(format!("hiai-auto-off-{}", std::process::id()));
        let (r, pfile, b, id, wt, t) = running_card("auto-rounds-off", &format!("touch {}", marker.display()), false);
        fs::write(FsPath::new(&wt).join("loose.txt"), "x").unwrap();
        turn_end(&b, &id, pfile, Duration::from_secs(5)).await;
        let c = b.cards().remove(0);
        assert!(!marker.exists() && !b.check_running(&id) && c.check.is_none() && c.column == Column::Running && c.rounds == 0);
        assert!(work::worktree_dirty(&wt), "the person's switch also stops the commit");
        t.stop().await;
        let _ = fs::remove_dir_all(r);
    }

    #[test]
    fn only_the_first_idle_event_of_a_turn_counts_as_a_turn_end() {
        let dir = agent::tests::tmp("turn-end");
        let b = Board::load(dir.join("board.json"), "127.0.0.1:1");
        let id = b.add("Go", "tool/small", None, false).id;
        assert!(b.ask(&id, &[], clears("Stop"), Some(true), "hook"));
        assert!(!b.ask(&id, &[], clears("Stop"), Some(true), "hook"), "a second Stop with no work between is no new turn");
        assert!(!b.ask(&id, &[], clears("UserPromptSubmit"), Some(false), "hook"));
        assert!(b.ask(&id, &[], clears("Stop"), Some(true), "hook"));
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn costs_add_up_per_role_and_say_when_a_count_cannot_be_read() {
        let dir = agent::tests::tmp("role-cost");
        let rec = dir.join("builder.jsonl");
        // two answers of the stand-in builder: 10+100+5 in and 20 out, then 1+200+0 in and 7 out
        let lines = [
            r#"{"type":"assistant","timestamp":"t1","message":{"id":"m1","content":[],"usage":{"input_tokens":10,"cache_read_input_tokens":100,"cache_creation_input_tokens":5,"output_tokens":20}}}"#,
            r#"{"type":"assistant","timestamp":"t2","message":{"id":"m2","content":[],"usage":{"input_tokens":1,"cache_read_input_tokens":200,"cache_creation_input_tokens":0,"output_tokens":7}}}"#,
        ];
        fs::write(&rec, lines.join("\n")).unwrap();
        let log = [
            r#"{"node":"brief c1","secs":12.4,"in_tokens":1000,"out_tokens":200}"#,
            r#"{"node":"brief c1","secs":3.0,"in_tokens":null,"out_tokens":null}"#,
            r#"{"node":"brief c1","secs":1.0,"in_tokens":50,"out_tokens":null}"#,
            r#"{"node":"review c1","secs":99.0,"in_tokens":7777,"out_tokens":1}"#,
            r#"{"node":"brief c2","secs":5.0,"in_tokens":300,"out_tokens":30}"#,
            "not json",
        ]
        .join("\n");
        let root = dir.join("proj");
        fs::create_dir_all(&root).unwrap();
        let mut store = projects::Store::default();
        projects::add(&mut store, "Proj", &root.display().to_string(), "").unwrap();
        let b = Board::load(dir.join("board.json"), "127.0.0.1:1");
        for _ in 0..3 {
            b.add("t", "shell/default", Some(root.display().to_string()), false);
        }
        b.edit(|cs| {
            cs[0].column = Column::Review;
            cs[0].work_secs = 90;
            cs[1].column = Column::Running;
            cs[1].work_since = Some(1000);
            cs[2].column = Column::Backlog;
        });
        let read = |c: &Card| if c.id == "c1" { session::read(&rec) } else { Err("The agent keeps no record.".to_string()) };
        let v = costs_in(&b.cards(), &store, &log, 1075, read);
        let (c1, c2, c3) = (&v["cards"]["c1"], &v["cards"]["c2"], &v["cards"]["c3"]);
        // lead of c1: three brief runs, 12 + 3 + 1 seconds, 1,200 + 50 tokens, one run with no count at all; the review is not the lead
        assert_eq!((c1["lead"]["runs"].as_u64(), c1["lead"]["secs"].as_u64(), c1["lead"]["tokens"].as_u64(), c1["lead"]["unknown"].as_u64()), (Some(3), Some(16), Some(1250), Some(1)));
        // builder of c1: 90 s kept, tokens = (10+100+5+20) + (1+200+0+7) = 343
        assert_eq!((c1["builder"]["secs"].as_u64(), c1["builder"]["tokens"].as_u64()), (Some(90), Some(343)));
        // builder of c2: still running for 75 s, its tokens cannot be read: no number, the reason instead
        assert_eq!((c2["builder"]["secs"].as_u64(), c2["builder"]["unknown"].as_u64(), c2["builder"]["why"].as_str()), (Some(75), Some(1), Some("The agent keeps no record.")));
        assert!(c2["builder"]["tokens"].is_null());
        // c3 is in Backlog and has no brief run: nothing to show
        assert!(c3.is_null());
        let p = &v["projects"][0];
        assert_eq!((p["lead"]["runs"].as_u64(), p["lead"]["secs"].as_u64(), p["lead"]["tokens"].as_u64()), (Some(4), Some(21), Some(1580)));
        assert_eq!((p["builder"]["secs"].as_u64(), p["builder"]["tokens"].as_u64(), p["builder"]["unknown"].as_u64()), (Some(165), Some(343), Some(1)));
        // a card from before the time was kept shows no time, not a zero
        let old = Card { work_secs: 0, work_since: None, ..b.cards().remove(0) };
        assert_eq!(builder_cost(&old, 5, &Err("x".into())).secs, None);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn round_costs_add_up_to_the_builder_total() {
        let dir = agent::tests::tmp("round-cost");
        let rec = dir.join("builder.jsonl");
        // two answers: the first at 10:00:30 falls in round 1, the second at 10:05:30 in round 2
        let lines = [
            r#"{"type":"assistant","timestamp":"2026-11-17T10:00:30Z","message":{"id":"m1","content":[],"usage":{"input_tokens":10,"cache_read_input_tokens":100,"cache_creation_input_tokens":5,"output_tokens":20}}}"#,
            r#"{"type":"assistant","timestamp":"2026-11-17T10:05:30Z","message":{"id":"m2","content":[],"usage":{"input_tokens":1,"cache_read_input_tokens":200,"cache_creation_input_tokens":0,"output_tokens":7}}}"#,
        ];
        fs::write(&rec, lines.join("\n")).unwrap();
        let at = |s: &str| i64::try_from(crate::usage::parse_iso(s).unwrap()).unwrap();
        let runs = vec![RoundRun { start: at("2026-11-17T10:00:00Z"), end: at("2026-11-17T10:01:00Z") }, RoundRun { start: at("2026-11-17T10:05:00Z"), end: at("2026-11-17T10:06:00Z") }];
        let b = Board::load(dir.join("board.json"), "127.0.0.1:1");
        b.add("t", "shell/default", None, false);
        b.edit(|cs| {
            cs[0].column = Column::Review;
            cs[0].work_secs = 120;
            cs[0].round_runs = runs;
        });
        let card = b.cards().remove(0);
        let session = session::read(&rec);
        let rounds = rounds_cost(&card, 0, &session);
        let builder = builder_cost(&card, 0, &session);
        // 60 + 60 s and 135 + 208 tokens: the rounds add up to the builder's total
        assert_eq!(rounds.iter().map(|r| r.secs).collect::<Vec<_>>(), vec![60, 60]);
        assert_eq!(rounds.iter().map(|r| r.tokens).collect::<Vec<_>>(), vec![Some(135), Some(208)]);
        assert_eq!(rounds.iter().map(|r| r.secs).sum::<u64>(), builder.secs.unwrap());
        assert_eq!(rounds.iter().filter_map(|r| r.tokens).sum::<u64>(), builder.tokens.unwrap());
        // a record that cannot be read gives no token count for any round, and says why
        let failed = rounds_cost(&card, 0, &Err("The agent keeps no record.".into()));
        assert!(failed.iter().all(|r| r.tokens.is_none() && r.why.as_deref() == Some("The agent keeps no record.")));
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn a_card_without_round_runs_reads_as_not_recorded() {
        let dir = agent::tests::tmp("round-old");
        let b = Board::load(dir.join("board.json"), "127.0.0.1:1");
        b.add("t", "shell/default", None, false);
        let card = b.cards().remove(0);
        // a card written before rounds were kept has no field in the data file, and it reads back with no rounds
        let v = serde_json::to_value(&card).unwrap();
        assert!(v.get("round_runs").is_none());
        let old: Card = serde_json::from_value(v).unwrap();
        assert!(old.round_runs.is_empty());
        assert!(rounds_cost(&old, 100, &Ok(session::Session::default())).is_empty());
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn a_run_cut_off_by_a_restart_is_counted_until_the_board_was_last_saved() {
        let dir = agent::tests::tmp("work-secs");
        let p = dir.join("board.json");
        let b = Board::load(p.clone(), "127.0.0.1:1");
        let id = b.add("t", "shell/default", None, false).id;
        let since = now_secs() - 50;
        b.edit(|cs| (cs[0].column, cs[0].work_since, cs[0].work_secs) = (Column::Running, Some(since), 10));
        let again = Board::load(p, "127.0.0.1:1");
        let c = again.cards().remove(0);
        assert_eq!((c.id, c.column, c.work_since), (id, Column::Review, None));
        assert!((59..=61).contains(&c.work_secs), "{}", c.work_secs);
        let _ = fs::remove_dir_all(dir);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn the_costs_route_is_read_only_behind_the_origin_guard() {
        let dir = agent::tests::tmp("costs-route");
        let app = test_app(Arc::new(Board::load(dir.join("board.json"), "127.0.0.1:1")));
        let ok = costs(State(app)).await;
        assert_eq!(ok.status(), StatusCode::OK);
        assert!(resp_json(ok).await["cards"].as_object().is_some_and(|m| m.is_empty()));
        let _ = fs::remove_dir_all(dir);
    }

    #[cfg(unix)]
    fn preview_card_repo(tag: &str, cmd: &str) -> (PathBuf, PathBuf, Arc<Board>, String) {
        let (r, pfile, mut store, b, id, _, _) = review_card_repo(tag, "");
        store.projects[0].preview_command = cmd.into();
        fs::write(&pfile, serde_json::to_vec_pretty(&store).unwrap()).unwrap();
        (r, pfile, b, id)
    }

    #[cfg(unix)]
    fn preview_state(b: &Board, id: &str) -> String {
        b.preview_view(id).map_or("none".to_string(), |v| v["state"].as_str().unwrap_or("").to_string())
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_preview_gets_its_port_stops_on_ask_ends_at_its_limit_and_is_refused_where_it_must() {
        let words = || Some(vec![]);
        // nothing saved: refused; a card outside Running and Review: refused
        let (r, pfile, b, id) = preview_card_repo("preview-refuse", "");
        assert_eq!(b.start_preview_with(&id, &pfile, Duration::from_secs(5), words()).unwrap_err().0, StatusCode::BAD_REQUEST);
        let (r2, pfile2, b2, id2) = preview_card_repo("preview-refuse2", "sleep 30");
        b2.edit(|cs| cs[0].column = Column::Backlog);
        assert_eq!(b2.start_preview_with(&id2, &pfile2, Duration::from_secs(5), words()).unwrap_err().0, StatusCode::CONFLICT);
        assert_eq!(b2.start_preview_with("nope", &pfile2, Duration::from_secs(5), words()).unwrap_err().0, StatusCode::NOT_FOUND);
        assert!(b2.preview_view(&id2).is_none());
        // the command gets $PORT, the link names that port, a second start is refused, Stop ends it
        let portfile = std::env::temp_dir().join(format!("hiai-preview-port-{}", std::process::id()));
        let (r3, pfile3, b3, id3) = preview_card_repo("preview-port", &format!("echo $PORT > {}; sleep 30", portfile.display()));
        b3.start_preview_with(&id3, &pfile3, Duration::from_secs(60), words()).unwrap();
        let url = b3.preview_view(&id3).unwrap()["url"].as_str().unwrap().to_string();
        assert!(url.starts_with("http://127.0.0.1:") && url.ends_with('/'), "{url}");
        assert_eq!(b3.start_preview_with(&id3, &pfile3, Duration::from_secs(60), words()).unwrap_err().0, StatusCode::CONFLICT);
        // the command has written the port it was given before it is stopped
        wait_for("the command ran", || fs::read_to_string(&portfile).is_ok_and(|t| !t.trim().is_empty())).await;
        b3.stop_preview(&id3).await.unwrap();
        let v = b3.preview_view(&id3).unwrap();
        assert_eq!(v["state"], "ended");
        assert_eq!(v["reason"], "The preview was stopped.");
        let port = url.trim_start_matches("http://127.0.0.1:").trim_end_matches('/');
        assert_eq!(fs::read_to_string(&portfile).unwrap().trim(), port, "the command got the port of the link");
        let _ = fs::remove_file(&portfile);
        assert_eq!(b3.stop_preview(&id3).await.unwrap_err().0, StatusCode::CONFLICT);
        // a preview nobody stops ends at its limit
        let (r4, pfile4, b4, id4) = preview_card_repo("preview-limit", "sleep 30");
        let started = Instant::now();
        b4.start_preview_with(&id4, &pfile4, Duration::from_secs(1), words()).unwrap();
        wait_for("the limit ends the preview", || preview_state(&b4, &id4) == "ended").await;
        assert!(started.elapsed() < Duration::from_secs(10));
        assert!(b4.preview_view(&id4).unwrap()["reason"].as_str().unwrap().contains("was stopped"));
        for d in [r, r2, r3, r4] {
            let _ = fs::remove_dir_all(d);
        }
    }

    /// waits up to 30 s for a preview to answer (a loaded macOS runner starts python slowly), and shows its state when it does not
    #[cfg(unix)]
    async fn wait_preview_up(b: &Board, id: &str, what: &str) {
        for _ in 0..600 {
            if preview_state(b, id) == "up" {
                return;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        panic!("did not happen in time: {what}: {:?}", b.preview_view(id));
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_preview_link_lives_with_its_card_and_dies_when_the_card_ends() {
        if !std::process::Command::new("python3").arg("--version").output().is_ok_and(|o| o.status.success()) {
            return;
        }
        let (r, pfile, b, id) = preview_card_repo(
            "preview-life",
            // not http.server: its bind does a name lookup (getfqdn) that can stall for many seconds on a macOS runner
            "python3 -c \"import os,socketserver as s; s.TCPServer.allow_reuse_address=True; s.TCPServer(('127.0.0.1',int(os.environ['PORT'])),s.BaseRequestHandler).serve_forever()\"",
        );
        b.start_preview_with(&id, &pfile, Duration::from_secs(60), Some(vec![])).unwrap();
        wait_preview_up(&b, &id, "the server answers").await;
        let url = b.preview_view(&id).unwrap()["url"].as_str().unwrap().to_string();
        let addr = url.trim_start_matches("http://").trim_end_matches('/').to_string();
        assert!(std::net::TcpStream::connect(&addr).is_ok(), "the link answers while the card lives");
        // the card goes to Done: the watcher's next tick ends the preview and its port goes quiet
        b.edit(|cs| cs[0].column = Column::Done);
        b.reap_previews();
        wait_for("the preview ends with the card", || preview_state(&b, &id) == "ended").await;
        wait_for("the port is closed", || std::net::TcpStream::connect(&addr).is_err()).await;
        b.reap_previews();
        assert!(b.preview_view(&id).is_some(), "the card is still there, so its note of the end stays");
        // a removed card takes its preview and the note with it
        b.edit(|cs| cs[0].column = Column::Review);
        b.start_preview_with(&id, &pfile, Duration::from_secs(60), Some(vec![])).unwrap();
        wait_preview_up(&b, &id, "the second preview answers").await;
        b.edit(|cs| cs.clear());
        b.reap_previews();
        wait_for("the removed card's preview ends", || b.previews.lock().unwrap().get(&id).is_some_and(|r| r.state.ended.lock().unwrap().is_some())).await;
        b.reap_previews();
        assert!(b.preview_view(&id).is_none());
        let _ = fs::remove_dir_all(r);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn links_an_agent_cites_are_fetched_and_a_made_up_one_is_marked() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        // a stand-in site on a port held for the whole test: /real exists, everything else is a 404
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move {
            while let Ok((mut sock, _)) = listener.accept().await {
                tokio::spawn(async move {
                    let mut buf = [0u8; 1024];
                    let n = sock.read(&mut buf).await.unwrap_or(0);
                    let real = String::from_utf8_lossy(&buf[..n]).starts_with("GET /real ");
                    let (status, body) = if real { ("200 OK", "<p>a real page</p>") } else { ("404 Not Found", "no") };
                    let _ = sock.write_all(format!("HTTP/1.1 {status}\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).as_bytes()).await;
                });
            }
        });
        let said = format!("Done. See [the docs](http://127.0.0.1:{port}/real) and http://127.0.0.1:{port}/invented-page. The look is at http://127.0.0.1:{port}/own.");
        let urls = crate::report::urls_in(&said);
        assert_eq!(urls.len(), 3, "{urls:?}");
        let marks = link_marks(urls.clone(), Some(format!("http://127.0.0.1:{port}/own")), true).await;
        let m = |i: usize| (marks[i]["mark"].as_str().unwrap().to_string(), marks[i]["why"].as_str().unwrap().to_string());
        assert_eq!(m(0), ("opens".to_string(), String::new()));
        assert_eq!(m(1), ("does_not_open".to_string(), "HTTP 404".to_string()));
        assert_eq!(m(2).0, "preview");
        // the real checker never fetches a local address: such a link is not checked, not called real
        let local = link_marks(vec![urls[0].clone()], None, false).await;
        assert_eq!(local[0]["mark"], "not_checked");
        // the route is behind the guard and needs the card's output
        let dir = agent::tests::tmp("links-route");
        let app = test_app(Arc::new(Board::load(dir.join("board.json"), "127.0.0.1:1")));
        assert_eq!(card_links(State(app), Path("c1".into())).await.status(), StatusCode::CONFLICT);
        let _ = fs::remove_dir_all(dir);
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
            let res = merge_card(State(app.clone()), Path(id), axum::body::Bytes::new()).await;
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
            let res = merge_card(State(app.clone()), Path(id.clone()), axum::body::Bytes::new()).await;
            assert_eq!(res.status(), StatusCode::CONFLICT);
            let body = resp_json(res).await;
            assert_eq!(body["needs_confirm"].as_bool(), Some(true));
            assert!(body["error"].as_str().unwrap_or("").contains("moved"), "{body}");
            assert_eq!(app.board.cards()[0].column, Column::Review);
            assert!(app.board.cards()[0].note.is_none());

            let yes = json!({"confirm": true, "seen": body["error"]}).to_string();
            let res = merge_card(State(app.clone()), Path(id), axum::body::Bytes::from(yes)).await;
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
            let res = merge_card(State(app.clone()), Path(id.clone()), axum::body::Bytes::new()).await;
            assert_eq!(res.status(), StatusCode::CONFLICT);
            let body = resp_json(res).await;
            assert_eq!(body["needs_confirm"].as_bool(), Some(true));
            assert!(body["error"].as_str().unwrap_or("").contains("failed"), "{body}");

            let no = merge_card(State(app.clone()), Path(id.clone()), axum::body::Bytes::from_static(br#"{"confirm":false}"#)).await;
            assert_eq!(no.status(), StatusCode::CONFLICT);
            assert_eq!(app.board.cards()[0].column, Column::Review);

            // a yes without the reasons it was given for is a question again
            let blind = merge_card(State(app.clone()), Path(id.clone()), axum::body::Bytes::from_static(br#"{"confirm":true}"#)).await;
            assert_eq!(blind.status(), StatusCode::CONFLICT);
            let yes = json!({"confirm": true, "seen": body["error"]}).to_string();
            let yes = merge_card(State(app.clone()), Path(id), axum::body::Bytes::from(yes)).await;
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
            let res = merge_card_with(&app, &id, &empty_pfile, None).await;
            assert_eq!(res.status(), StatusCode::NO_CONTENT);
            assert_eq!(app.board.cards()[0].column, Column::Done);
            assert!(r.join("work.txt").exists());
            let _ = fs::remove_dir_all(r);
        }

        // project without a check command and no check result merges without asking
        {
            let (r, pfile, _, board, id, _, _) = review_card_repo("merge-empty-cmd", "");
            let app = test_app(board);
            let res = merge_card_with(&app, &id, &pfile, None).await;
            assert_eq!(res.status(), StatusCode::NO_CONTENT);
            assert_eq!(app.board.cards()[0].column, Column::Done);
            assert!(r.join("work.txt").exists());
            let _ = fs::remove_dir_all(r);
        }

        // project with a check command and no check result asks, then merges with confirm
        {
            let (r, pfile, _, board, id, _, _) = review_card_repo("merge-missing-check", "true");
            let app = test_app(board);
            let res = merge_card_with(&app, &id, &pfile, None).await;
            assert_eq!(res.status(), StatusCode::CONFLICT);
            let body = resp_json(res).await;
            assert_eq!(body["needs_confirm"].as_bool(), Some(true));
            assert_eq!(body["error"].as_str(), Some("No check ran on this card."));
            assert_eq!(app.board.cards()[0].column, Column::Review);
            assert!(app.board.cards()[0].note.is_none());

            let no = merge_card_with(&app, &id, &pfile, None).await;
            assert_eq!(no.status(), StatusCode::CONFLICT);
            assert_eq!(app.board.cards()[0].column, Column::Review);

            // a reason that appears between the question and the yes is asked again, with every reason
            let (wt, asked) = (app.board.cards()[0].worktree.clone().unwrap(), "No check ran on this card.");
            fs::write(FsPath::new(&wt).join("late.txt"), "late\n").unwrap();
            let again = merge_card_with(&app, &id, &pfile, Some(asked)).await;
            assert_eq!(again.status(), StatusCode::CONFLICT);
            let now = resp_json(again).await["error"].as_str().unwrap().to_string();
            assert!(now.contains("late.txt") && now.contains(asked), "{now}");
            assert_eq!(app.board.cards()[0].column, Column::Review);

            let yes = merge_card_with(&app, &id, &pfile, Some(&now)).await;
            assert_eq!(yes.status(), StatusCode::NO_CONTENT);
            assert_eq!(app.board.cards()[0].column, Column::Done);
            assert!(r.join("work.txt").exists());
            let _ = fs::remove_dir_all(r);
        }

        // a loose file and a missing check are asked about together, since one yes skips both (ultra review, 16 Nov)
        {
            let (r, pfile, _, board, id, _, _) = review_card_repo("merge-two-reasons", "true");
            let app = test_app(board);
            let wt = app.board.cards()[0].worktree.clone().unwrap();
            fs::write(FsPath::new(&wt).join("notes.txt"), "draft").unwrap();
            let body = resp_json(merge_card_with(&app, &id, &pfile, None).await).await;
            let e = body["error"].as_str().unwrap();
            assert!(e.contains("notes.txt") && e.ends_with("No check ran on this card."), "{e}");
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
                async move { merge_card_with(&app, &id, &pfile, None).await }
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
                async move { merge_card_with(&app, &id, &pfile, Some("")).await }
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
            let res = round_card(State(app.clone()), Path(id.clone())).await;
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

        let res = round_card(State(app.clone()), Path(id)).await;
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
        for need in [
            "id=\"check_cmd\"",
            "Check command",
            "Save check",
            "/projects/check",
            "'check-' + p.id",
            "/projects/auto",
            "Automatic rounds: on. Turn off",
            "/projects/preview",
            "Preview command",
            "Save preview",
        ] {
            assert!(projects.contains(need), "projects.html lacks {need}");
        }
        let board = board_src(&web);
        for need in [
            "Run check",
            "Stop check",
            "Send to the agent",
            "/check",
            "/check/stop",
            "/round",
            "/projects#check-",
            "\"board.round\"",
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
            "/board/costs",
            "Time and tokens",
            "tokens not readable",
            "time not kept",
            "/preview/stop",
            "Start preview",
            "\"Open preview\"",
            "/links",
            "Does not open",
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

    /// a card for a Claude Code like agent on a model server that never answers (nothing listens on its port)
    #[cfg(unix)]
    fn card_on_a_dead_server(tag: &str) -> (Arc<App>, String, PathBuf) {
        let r = work::tests::repo(tag);
        let cfg_dir = r.join(".hi-ai");
        fs::create_dir_all(&cfg_dir).unwrap();
        let cfg_path = cfg_dir.join("agents.json");
        fs::write(&cfg_path, r#"{"agents":[{"name":"fakeclaude","command":["sleep","5"],"interactive":["sleep","5"],"hooks":"claude","models":[{"name":"m"}]}]}"#).unwrap();
        let dead = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        crate::setup::add_model_server(&cfg_path, "dead", &format!("http://127.0.0.1:{dead}/v1"), "q", "q", None).unwrap();
        let app = Arc::new(App {
            graph: serde_json::from_str(crate::DEFAULT_GRAPH).unwrap(),
            brain: crate::Brain::Dry(Duration::ZERO),
            run: Default::default(),
            files: agent::Files { config: cfg_path, log: cfg_dir.join("log.jsonl") },
            usage: Default::default(),
            board: Arc::new(Board::load(cfg_dir.join("board.json"), "127.0.0.1:1")),
            phone: Default::default(),
        });
        let c = app.board.add("", "fakeclaude/m", Some(r.display().to_string()), true);
        app.board.edit(|cards| {
            for x in cards.iter_mut().filter(|x| x.id == c.id) {
                x.model = Some("dead/q".into());
            }
        });
        (app, c.id, r)
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_start_whose_model_server_never_comes_up_ends_reset_with_the_reason() {
        let (app, id, r) = card_on_a_dead_server("start-dead-server");
        let (code, _) = start(&app, &id).await.unwrap_err();
        assert_eq!(code, StatusCode::BAD_REQUEST);
        let card = app.board.cards().into_iter().find(|c| c.id == id).unwrap();
        assert_ne!(card.column, Column::Running, "a failed start puts the card back");
        assert!(card.note.as_deref().is_some_and(|n| n.contains("does not answer")), "{:?}", card.note);
        let _ = fs::remove_dir_all(r);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_start_whose_request_is_dropped_still_ends_reset_and_never_stuck() {
        let (app, id, r) = card_on_a_dead_server("start-dropped");
        // the request goes away after its first poll, as a closed tab or a fetch timeout does; whether the first poll
        // already finished the start depends on how fast the refusal comes back, so only the end state is asserted
        let _ = tokio::time::timeout(Duration::ZERO, start(&app, &id)).await;
        let mut card = app.board.cards().into_iter().find(|c| c.id == id).unwrap();
        for _ in 0..500 {
            if card.column != Column::Running || card.note.as_deref().is_some_and(|n| n != STARTING_NOTE) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
            card = app.board.cards().into_iter().find(|c| c.id == id).unwrap();
        }
        assert_ne!(card.column, Column::Running, "the card is not left Running with no terminal");
        assert!(card.note.as_deref().is_some_and(|n| n.contains("does not answer")), "{:?}", card.note);
        let _ = fs::remove_dir_all(r);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_panic_in_the_start_task_does_not_leave_the_card_running() {
        let (app, id, r) = card_on_a_dead_server("start-panic");
        app.board.edit(|cards| cards.iter_mut().for_each(|c| (c.model, c.session) = (None, false)));
        let _ = start_hooked(&app, &id, || -> Result<PathBuf, String> { panic!("boom") }).await;
        let mut card = app.board.cards().into_iter().find(|c| c.id == id).unwrap();
        for _ in 0..100 {
            if card.column != Column::Running {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
            card = app.board.cards().into_iter().find(|c| c.id == id).unwrap();
        }
        assert_ne!(card.column, Column::Running, "the card is not left Running with no terminal");
        assert!(card.note.as_deref().is_some_and(|n| n.contains("stopped unexpectedly")), "{:?}", card.note);
        let _ = fs::remove_dir_all(r);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn the_starting_note_is_not_put_on_a_card_whose_start_is_over() {
        let (app, id, r) = card_on_a_dead_server("start-note");
        app.board.edit(|cards| cards.iter_mut().for_each(|c| (c.column, c.note) = (Column::Running, None)));
        // the start has finished (a terminal is there) when the slow-start timer fires
        let t = Term::spawn(&["cat".into()], None, 4096, |_| {}).unwrap();
        app.board.put_term(&id, t);
        mark_starting(&app.board, &id, &std::sync::atomic::AtomicBool::new(true));
        assert_eq!(app.board.cards().into_iter().find(|c| c.id == id).unwrap().note, None);
        app.board.stop_all().await;
        let _ = fs::remove_dir_all(r);
    }

    #[cfg(unix)]
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_brief_that_comes_during_a_start_that_then_fails_is_reported_not_dropped() {
        let (app, pfile, _, id) = lead_card("brief-failed-start", "#!/bin/sh\nsleep 0.5\nprintf '%s\\n' '{\"result\":\"Goal: late\"}'\n", "");
        let proj = app.board.cards()[0].folder.clone().unwrap();
        let proj = PathBuf::from(proj);
        for a in [vec!["init", "-q", "-b", "main"], vec!["config", "user.name", "T"], vec!["config", "user.email", "t@example.com"]] {
            work::git(&proj, &a).unwrap();
        }
        fs::write(proj.join("a.txt"), "one\n").unwrap();
        work::git(&proj, &["add", "-A"]).unwrap();
        work::git(&proj, &["commit", "-q", "-m", "first"]).unwrap();
        // the program of the terminal is not there, so the start fails after its slow step
        fs::write(&app.files.config, json!({"agents": [{"name": "lead", "command": ["sh", "-c", "true"], "interactive": ["/nonexistent/agent"], "models": [{"name": "m"}]}]}).to_string()).unwrap();
        write_brief_with(&app, &id, WriteBriefReq::default(), Some(&pfile)).await;
        // the guard step takes longer than the brief
        let slow = || -> Result<PathBuf, String> {
            std::thread::sleep(Duration::from_millis(1500));
            Err("no hooks".into())
        };
        let err = start_hooked(&app, &id, slow).await;
        brief_done(&app, &id).await;
        let mut c = app.board.cards().into_iter().next().unwrap();
        for _ in 0..100 {
            if c.column != Column::Running {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
            c = app.board.cards().into_iter().next().unwrap();
        }
        assert!(err.is_err() || c.column != Column::Running, "the start fails");
        assert_eq!(c.brief, None, "an answer that comes while the card is Running is not stored");
        assert!(c.note.as_deref().is_some_and(|n| n.contains("was not kept. Write it again.")), "{:?}", c.note);
        let _ = fs::remove_dir_all(app.files.log.parent().unwrap());
    }

    #[cfg(unix)]
    #[test]
    fn making_a_card_only_checks_the_model_and_starts_no_server() {
        let (app, _, r) = card_on_a_dead_server("card-no-server");
        let cfg = agent::Config::load(&app.files.config).unwrap();
        // a plain (non async) check: it cannot start a server or ask one
        assert!(model_known(&cfg, "dead/q").is_ok());
        assert!(model_known(&cfg, "fakeclaude/m").is_err(), "an agent without an endpoint is not a model server");
        let _ = fs::remove_dir_all(r);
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
        start_with(&app, &c1.id, || work::prepare_no_push_hooks_in(&bad_hooks)).await.unwrap();
        let card1 = app.board.cards().into_iter().find(|c| c.id == c1.id).unwrap();
        assert_eq!(card1.column, Column::Running);
        assert!(card1.note.as_deref().is_some_and(|n| n.starts_with(NO_PUSH_GUARD_NOTE)), "{:?}", card1.note);

        let c2 = app.board.add("", "sleeper/m", Some(rs), false);
        let good_hooks = cfg_dir.join("hooks");
        start_with(&app, &c2.id, || work::prepare_no_push_hooks_in(&good_hooks)).await.unwrap();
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

        let res = merge_card_with(&app, &id, &pfile, Some("")).await;
        assert_eq!(res.status(), StatusCode::INTERNAL_SERVER_ERROR);
        let mbody = resp_json(res).await;
        let mmsg = mbody["error"].as_str().unwrap_or("");
        assert_eq!(mmsg, POISONED_GIT_LOCK);
        assert!(!mmsg.contains("A merge is running"));
        assert!(board.git_lock.is_poisoned(), "poison must not be cleared silently");

        let _ = fs::remove_dir_all(r);
    }

    #[test]
    fn brief_prompt_holds_task_check_command_three_parts_and_no_change_rule() {
        let p = brief_prompt("Add retry on timeout", "cargo test", "/home/me/app");
        for need in ["Add retry on timeout", "cargo test", "/home/me/app", "must not change", "Goal:", "Files:", "Done when:"] {
            assert!(p.contains(need), "prompt lacks {need}:\n{p}");
        }
        let none = brief_prompt("Add retry", "", "");
        for need in ["Add retry", "the project has no check command", "must not change", "Goal:", "Files:", "Done when:"] {
            assert!(none.contains(need), "prompt without check lacks {need}:\n{none}");
        }
    }

    #[tokio::test]
    async fn save_brief_validates_clears_survives_reload_and_refuses_non_editable_cards() {
        let dir = agent::tests::tmp("brief-save");
        let bfile = dir.join("board.json");
        let board = Arc::new(Board::load(bfile.clone(), "127.0.0.1:1"));
        let c1 = board.add("Original task", "shell/default", None, false);
        let c_run = board.add("Running task", "shell/default", None, false);
        let c_rev = board.add("Review task", "shell/default", None, false);
        let c_sess = board.add("", "shell/default", None, true);
        board.edit(|cs| {
            cs.iter_mut().find(|c| c.id == c_run.id).unwrap().column = Column::Running;
            cs.iter_mut().find(|c| c.id == c_rev.id).unwrap().column = Column::Review;
        });
        let app = test_app(board.clone());

        let r = save_brief(State(app.clone()), Path(c1.id.clone()), Json(BriefReq { text: "  Goal: keep it.\nFiles: a.rs  \n".into() })).await;
        assert_eq!(r.status(), StatusCode::NO_CONTENT);
        assert_eq!(board.cards()[0].brief.as_deref(), Some("Goal: keep it.\nFiles: a.rs"));

        let reloaded = Board::load(bfile.clone(), "127.0.0.1:1");
        assert_eq!(reloaded.cards()[0].brief.as_deref(), Some("Goal: keep it.\nFiles: a.rs"));

        let too_long = save_brief(State(app.clone()), Path(c1.id.clone()), Json(BriefReq { text: "x".repeat(MAX_TASK_CHARS + 1) })).await;
        assert_eq!(too_long.status(), StatusCode::BAD_REQUEST);

        let with_nul = save_brief(State(app.clone()), Path(c1.id.clone()), Json(BriefReq { text: "bad\0brief".into() })).await;
        assert_eq!(with_nul.status(), StatusCode::NO_CONTENT, "control characters are dropped, not stored");
        assert_eq!(board.cards()[0].brief.as_deref(), Some("badbrief"));
        let hostile = save_brief(State(app.clone()), Path(c1.id.clone()), Json(BriefReq { text: "a\x1b[201~b\x03\x04c\u{85}d\te\r\nf".into() })).await;
        assert_eq!(hostile.status(), StatusCode::NO_CONTENT);
        assert_eq!(board.cards()[0].brief.as_deref(), Some("a[201~bcd\te\nf"), "escape, C0 and C1 characters are gone, tab and newline stay");

        let cleared = save_brief(State(app.clone()), Path(c1.id.clone()), Json(BriefReq { text: "   \n ".into() })).await;
        assert_eq!(cleared.status(), StatusCode::NO_CONTENT);
        assert_eq!(board.cards()[0].brief, None);
        assert_eq!(Board::load(bfile, "127.0.0.1:1").cards()[0].brief, None);

        for bad_id in [&c_run.id, &c_rev.id, &c_sess.id] {
            let sr = save_brief(State(app.clone()), Path(bad_id.clone()), Json(BriefReq { text: "x".into() })).await;
            assert_eq!(sr.status(), StatusCode::CONFLICT, "save_brief on {bad_id}");
            let wr = write_brief(State(app.clone()), Path(bad_id.clone()), Json(WriteBriefReq::default())).await;
            assert_eq!(wr.status(), StatusCode::CONFLICT, "write_brief on {bad_id}");
        }

        let _ = fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn brief_routes_require_write_guard_and_cookie() {
        let dir = agent::tests::tmp("brief-guard");

        let mut foreign = HeaderMap::new();
        foreign.insert(header::ORIGIN, "http://evil.example".parse().unwrap());

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap().to_string();
        let routed_board = Arc::new(Board::load(dir.join("routed-board.json"), &addr));
        let rid = routed_board.add("Task", "shell/default", None, false).id;
        let router = crate::gated(crate::routes(test_app(routed_board.clone())), &addr);
        tokio::spawn(async move { axum::serve(listener, router).await });

        let base = format!("http://{addr}");
        let client = reqwest::Client::builder().no_proxy().build().unwrap();
        let page_res = client.get(format!("{base}/board")).send().await.unwrap();
        let cookie = page_res.headers()[header::SET_COOKIE].to_str().unwrap().split(';').next().unwrap().to_string();

        for path in [format!("/board/{rid}/brief"), format!("/board/{rid}/brief/write")] {
            let no_cookie = client.post(format!("{base}{path}")).header(header::ORIGIN, &base).header(header::CONTENT_TYPE, "application/json").body("{}").send().await.unwrap();
            assert_eq!(no_cookie.status(), reqwest::StatusCode::FORBIDDEN, "{path} without cookie");

            let foreign_origin = client
                .post(format!("{base}{path}"))
                .header(header::COOKIE, &cookie)
                .header(header::ORIGIN, "http://evil.example")
                .header(header::CONTENT_TYPE, "application/json")
                .body("{}")
                .send()
                .await
                .unwrap();
            assert_eq!(foreign_origin.status(), reqwest::StatusCode::FORBIDDEN, "{path} with foreign origin");
        }
        assert_eq!(routed_board.cards().into_iter().find(|c| c.id == rid).unwrap().brief, None);

        let _ = fs::remove_dir_all(dir);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn lead_writes_brief_masks_secrets_and_blocks_concurrent_writes() {
        let dir = agent::tests::tmp("brief-lead");
        let work_dir = dir.join("proj");
        fs::create_dir_all(&work_dir).unwrap();
        let pfile = dir.join("projects.json");
        let mut store = projects::Store::default();
        projects::add(&mut store, "Proj", &work_dir.display().to_string(), "cargo test").unwrap();
        fs::write(&pfile, serde_json::to_vec_pretty(&store).unwrap()).unwrap();

        let gate = dir.join("gate");
        let prompt_log = dir.join("prompt.txt");
        let secret = ["ghp_", "0123456789abcdef0123456789abcdef0123"].concat();
        let script = dir.join("lead.sh");
        let reply = format!("Goal: tighten brief flow.\nFiles: src/board.rs\nTOKEN={secret}\nDone when: cargo test passes.");
        let body = format!(
            "#!/bin/sh\nprintf '%s' \"$1\" > '{}'\nn=0\nwhile [ ! -f '{}' ] && [ $n -lt 100 ]; do sleep 0.05; n=$((n+1)); done\nprintf '%s\\n' '{}'\n",
            prompt_log.display(),
            gate.display(),
            json!({"result": reply})
        );
        crate::write_script(&script, &body);

        let cfg_path = dir.join("agents.json");
        fs::write(&cfg_path, json!({"agents": [{"name": "lead", "command": ["sh", script], "interactive": ["sh"], "models": [{"name": "m"}]}]}).to_string()).unwrap();

        let board = Arc::new(Board::load(dir.join("board.json"), "127.0.0.1:1"));
        // uses the same program ("sh") as the lead to confirm pick_reviewer's own-program check stays off here
        let card = board.add("Tighten brief flow", "lead/m", Some(work_dir.display().to_string()), false);
        let app = Arc::new(App {
            graph: serde_json::from_str(crate::DEFAULT_GRAPH).unwrap(),
            brain: crate::Brain::Dry(Duration::ZERO),
            run: Default::default(),
            files: agent::Files { config: cfg_path, log: dir.join("calls.jsonl") },
            usage: Default::default(),
            board: board.clone(),
            phone: Default::default(),
        });
        assert_eq!(lead_key(&app, &card), "");

        let res1 = write_brief_with(&app, &card.id, WriteBriefReq::default(), Some(&pfile)).await;
        assert_eq!(res1.status(), StatusCode::ACCEPTED);
        assert!(board.brief_writing(&card.id));
        assert_eq!(board.cards()[0].note.as_deref(), Some("sh is writing the brief. It reads the project folder, and hi.ai cannot make this agent read only."));

        let state_body = resp_json(state(State(app.clone()), None).await).await;
        assert_eq!(state_body["cards"][0]["brief_writing"].as_bool(), Some(true));

        let res2 = write_brief_with(&app, &card.id, WriteBriefReq::default(), Some(&pfile)).await;
        assert_eq!(res2.status(), StatusCode::CONFLICT);

        fs::write(&gate, "go").unwrap();
        for _ in 0..100 {
            if !board.brief_writing(&card.id) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        assert!(!board.brief_writing(&card.id));

        let saved = board.cards().into_iter().next().unwrap();
        let brief = saved.brief.expect("lead should store brief");
        assert!(brief.contains("Goal: tighten brief flow.") && brief.contains("Done when: cargo test passes."), "{brief}");
        assert!(!brief.contains(&secret), "secret-looking string must be masked: {brief}");
        assert_eq!(saved.note.as_deref(), Some("sh wrote the brief. Read it and change it if you like."));
        let seen_prompt = fs::read_to_string(&prompt_log).unwrap();
        assert!(seen_prompt.contains("Tighten brief flow") && seen_prompt.contains("cargo test"), "{seen_prompt}");

        // empty answer leaves existing brief unchanged and sets failure note
        crate::write_script(&script, "#!/bin/sh\nprintf '%s\\n' '{\"result\":\"   \"}'\n");
        let empty_res = write_brief_with(&app, &card.id, WriteBriefReq::default(), Some(&pfile)).await;
        assert_eq!(empty_res.status(), StatusCode::ACCEPTED);
        for _ in 0..100 {
            if !board.brief_writing(&card.id) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        let after_empty = board.cards().into_iter().next().unwrap();
        assert_eq!(after_empty.brief.as_deref(), Some(brief.as_str()));
        assert!(after_empty.note.as_deref().is_some_and(|n| n.starts_with("The lead could not write the brief:")), "{:?}", after_empty.note);

        // failing command leaves existing brief unchanged and sets failure note
        crate::write_script(&script, "#!/bin/sh\necho broken >&2\nexit 2\n");
        let err_res = write_brief_with(&app, &card.id, WriteBriefReq::default(), Some(&pfile)).await;
        assert_eq!(err_res.status(), StatusCode::ACCEPTED);
        for _ in 0..100 {
            if !board.brief_writing(&card.id) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        let after_err = board.cards().into_iter().next().unwrap();
        assert_eq!(after_err.brief.as_deref(), Some(brief.as_str()));
        assert!(after_err.note.as_deref().is_some_and(|n| n.starts_with("The lead could not write the brief:")), "{:?}", after_err.note);

        let _ = fs::remove_dir_all(dir);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn start_sends_edited_brief_or_task_when_no_brief() {
        let dir = agent::tests::tmp("brief-proof");
        let out_brief_pty = dir.join("pty-brief.bin");
        let out_task_pty = dir.join("pty-task.bin");
        let out_brief_arg = dir.join("arg-brief.bin");
        let out_task_arg = dir.join("arg-task.bin");
        let out_evil1 = dir.join("pty-evil1.bin");
        let out_evil2 = dir.join("pty-evil2.bin");

        let cfg_path = dir.join("agents.json");
        let raw_cmd = |out: &FsPath| ["sh".to_string(), "-c".to_string(), format!("stty raw -echo; sleep 1; printf ready; exec cat > '{}'", out.display())];
        let arg_cmd = |out: &FsPath| ["sh".to_string(), "-c".to_string(), format!("printf '%s' \"$1\" > '{}'", out.display()), "sh".to_string()];
        fs::write(
            &cfg_path,
            json!({"agents": [
                {"name": "pty_brief", "command": ["true"], "interactive": raw_cmd(&out_brief_pty), "models": [{"name": "m"}]},
                {"name": "pty_task", "command": ["true"], "interactive": raw_cmd(&out_task_pty), "models": [{"name": "m"}]},
                {"name": "arg_brief", "command": ["true"], "interactive": arg_cmd(&out_brief_arg), "task_arg": true, "models": [{"name": "m"}]},
                {"name": "arg_task", "command": ["true"], "interactive": arg_cmd(&out_task_arg), "task_arg": true, "models": [{"name": "m"}]},
                {"name": "pty_evil1", "command": ["true"], "interactive": raw_cmd(&out_evil1), "models": [{"name": "m"}]},
                {"name": "pty_evil2", "command": ["true"], "interactive": raw_cmd(&out_evil2), "models": [{"name": "m"}]}
            ]})
            .to_string(),
        )
        .unwrap();

        let board = Arc::new(Board::load(dir.join("board.json"), "127.0.0.1:1"));
        let app = Arc::new(App {
            graph: serde_json::from_str(crate::DEFAULT_GRAPH).unwrap(),
            brain: crate::Brain::Dry(Duration::ZERO),
            run: Default::default(),
            files: agent::Files { config: cfg_path, log: dir.join("calls.jsonl") },
            usage: Default::default(),
            board: board.clone(),
            phone: Default::default(),
        });

        let task = "Short original task";
        let brief = "Goal: fix \"quotes\" — check\nFiles: src/board.rs\nrm -rf /tmp/not-a-command\nDone when: cargo test passes 'ok'";

        let c_pty_brief = board.add(task, "pty_brief/m", None, false);
        let c_pty_task = board.add(task, "pty_task/m", None, false);
        let c_arg_brief = board.add(task, "arg_brief/m", None, false);
        let c_arg_task = board.add(task, "arg_task/m", None, false);

        for id in [&c_pty_brief.id, &c_arg_brief.id] {
            let res = save_brief(State(app.clone()), Path(id.clone()), Json(BriefReq { text: brief.into() })).await;
            assert_eq!(res.status(), StatusCode::NO_CONTENT);
        }
        // briefs that were stored with control characters (an old card file, a lead answer from before) are cleaned again at the start
        let c_evil1 = board.add(task, "pty_evil1/m", None, false);
        let c_evil2 = board.add(task, "pty_evil2/m", None, false);
        let evil1 = "one\x1b[201~\x03\x04 two\u{85}\u{9b}x\x1b[31m";
        let evil2 = "first\n\x1b[201~rm -rf /\x03\nthird\u{90}\r\u{7f}end";
        board.edit(|cs| {
            cs.iter_mut().find(|c| c.id == c_evil1.id).unwrap().brief = Some(evil1.into());
            cs.iter_mut().find(|c| c.id == c_evil2.id).unwrap().brief = Some(evil2.into());
        });
        for id in [&c_pty_brief.id, &c_pty_task.id, &c_arg_brief.id, &c_arg_task.id, &c_evil1.id, &c_evil2.id] {
            start_with(&app, id, || Ok(PathBuf::new())).await.unwrap();
        }
        // starting does not add extra text to the card note
        assert_eq!(board.cards().into_iter().find(|c| c.id == c_pty_brief.id).unwrap().note, None);

        let wait_bytes = |path: PathBuf, suffix: &'static [u8]| async move {
            for _ in 0..500 {
                if let Ok(b) = fs::read(&path) {
                    if b.ends_with(suffix) {
                        return b;
                    }
                }
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
            panic!("did not receive {suffix:?} in {}: {:?}", path.display(), fs::read(&path));
        };

        let (pty_b, pty_t) = tokio::join!(wait_bytes(out_brief_pty.clone(), b"\x1b[201~\r"), wait_bytes(out_task_pty.clone(), b"\r"));
        let stripped_b = pty_b.strip_prefix(b"\x1b[200~").and_then(|b| b.strip_suffix(b"\x1b[201~\r")).expect("bracketed paste and carriage return");
        assert_eq!(stripped_b, brief.as_bytes());
        assert_ne!(stripped_b, task.as_bytes());

        let (e1, e2) = tokio::join!(wait_bytes(out_evil1.clone(), b"\r"), wait_bytes(out_evil2.clone(), b"\x1b[201~\r"));
        assert_eq!(e1, b"one[201~ twox[31m\r", "a single line brief arrives without escape or control characters");
        assert_eq!(e2, b"\x1b[200~first\n[201~rm -rf /\nthirdend\x1b[201~\r", "only hi.ai's own paste markers carry an escape");

        let stripped_t = pty_t.strip_suffix(b"\r").expect("final carriage return");
        let stripped_t = stripped_t.strip_prefix(b"\x1b[200~").and_then(|b| b.strip_suffix(b"\x1b[201~")).unwrap_or(stripped_t);
        assert_eq!(stripped_t, task.as_bytes());

        for _ in 0..100 {
            let cards = board.cards();
            let done = [&c_arg_brief.id, &c_arg_task.id].iter().all(|id| cards.iter().find(|c| c.id == **id).is_some_and(|c| c.column == Column::Review));
            if done {
                break;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        assert_eq!(fs::read(&out_brief_arg).unwrap(), brief.as_bytes());
        assert_eq!(fs::read(&out_task_arg).unwrap(), task.as_bytes());
        wait_for("the card start records reach sent", || {
            let recs = crate::record::list(&crate::record::file_of(&app.board.path));
            ["pty_brief", "pty_task"].iter().all(|a| recs.iter().any(|r| r["kind"] == "card start" && r["agent"] == *a && r["state"] == "sent"))
        })
        .await;
        let recs = crate::record::list(&crate::record::file_of(&app.board.path));
        assert_eq!(recs.iter().filter(|r| r["kind"] == "card start").count(), 4);
        for (card_id, expected_agent, expected_text) in [(&c_pty_brief.id, "pty_brief", brief), (&c_pty_task.id, "pty_task", task)] {
            let w = format!("start {card_id}");
            let r = recs.iter().find(|r| r["where"] == w).expect("card start record");
            assert_eq!(
                (r["kind"].as_str(), r["agent"].as_str(), r["model"].as_str(), r["project"].is_null(), r["state"].as_str(), r["text"].as_str()),
                (Some("card start"), Some(expected_agent), Some("m"), true, Some("sent"), Some(expected_text))
            );
        }

        app.board.stop_all().await;
        let _ = fs::remove_dir_all(dir);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn start_records_card_start_waiting_then_sent_with_project_and_failed_on_early_exit() {
        let dir = agent::tests::tmp("start-record");
        let proj_dir = dir.join("my-app");
        fs::create_dir_all(&proj_dir).unwrap();
        let out = dir.join("builder.bin");
        let cfg_path = dir.join("agents.json");
        let raw_cmd = ["sh".to_string(), "-c".to_string(), format!("stty raw -echo; sleep 1; printf ready; exec cat > '{}'", out.display())];
        let quit_cmd = ["sh".to_string(), "-c".to_string(), "sleep 1; exit 1".to_string()];
        fs::write(
            &cfg_path,
            json!({"agents": [
                {"name": "builder", "command": ["true"], "interactive": raw_cmd, "models": [{"name": "sonnet"}]},
                {"name": "quitter", "command": ["true"], "interactive": quit_cmd, "models": [{"name": "fast"}]}
            ]})
            .to_string(),
        )
        .unwrap();

        let board = Arc::new(Board::load(dir.join("board.json"), "127.0.0.1:1"));
        let app = Arc::new(App {
            graph: serde_json::from_str(crate::DEFAULT_GRAPH).unwrap(),
            brain: crate::Brain::Dry(Duration::ZERO),
            run: Default::default(),
            files: agent::Files { config: cfg_path, log: dir.join("calls.jsonl") },
            usage: Default::default(),
            board: board.clone(),
            phone: Default::default(),
        });

        let folder = proj_dir.display().to_string();
        let c1 = board.add("Fix the bug", "builder/sonnet", Some(folder.clone()), false);
        start_with(&app, &c1.id, || Ok(PathBuf::new())).await.unwrap();

        let rec_file = crate::record::file_of(&app.board.path);
        let recs = crate::record::list(&rec_file);
        assert_eq!(recs.len(), 1);
        let rec_id = recs[0]["id"].as_str().unwrap().to_string();
        let w1 = format!("start {}", c1.id);
        assert_eq!(
            (
                recs[0]["kind"].as_str(),
                recs[0]["where"].as_str(),
                recs[0]["agent"].as_str(),
                recs[0]["model"].as_str(),
                recs[0]["project"].as_str(),
                recs[0]["folder"].as_str(),
                recs[0]["text"].as_str(),
                recs[0]["state"].as_str(),
            ),
            (Some("card start"), Some(w1.as_str()), Some("builder"), Some("sonnet"), Some("my-app"), Some(folder.as_str()), Some("Fix the bug"), Some("waiting"))
        );

        wait_for("card start record reaches sent", || crate::record::list(&rec_file).iter().any(|r| r["id"] == rec_id && r["state"] == "sent")).await;
        let recs = crate::record::list(&rec_file);
        let r1 = recs.iter().find(|r| r["id"] == rec_id).unwrap();
        assert_eq!(
            (r1["kind"].as_str(), r1["where"].as_str(), r1["agent"].as_str(), r1["model"].as_str(), r1["project"].as_str(), r1["text"].as_str(), r1["state"].as_str()),
            (Some("card start"), Some(w1.as_str()), Some("builder"), Some("sonnet"), Some("my-app"), Some("Fix the bug"), Some("sent"))
        );

        let c2 = board.add("Quick exit", "quitter/fast", Some(folder), false);
        start_with(&app, &c2.id, || Ok(PathBuf::new())).await.unwrap();
        let w2 = format!("start {}", c2.id);
        wait_for("early exit records failed", || crate::record::list(&rec_file).iter().any(|r| r["where"] == w2 && r["state"] == "failed")).await;
        let recs = crate::record::list(&rec_file);
        let r2 = recs.iter().find(|r| r["where"] == w2).unwrap();
        assert_eq!(
            (r2["kind"].as_str(), r2["agent"].as_str(), r2["model"].as_str(), r2["project"].as_str(), r2["text"].as_str(), r2["state"].as_str(), r2["error"].as_str()),
            (Some("card start"), Some("quitter"), Some("fast"), Some("my-app"), Some("Quick exit"), Some("failed"), Some("The agent ended before the task was typed."))
        );

        app.board.stop_all().await;
        let _ = fs::remove_dir_all(dir);
    }

    /// a stand-in lead (`script` answers as a structured result) on a card of a project with a check command
    #[cfg(unix)]
    fn lead_card(tag: &str, script_body: &str, lead_role: &str) -> (Arc<App>, PathBuf, PathBuf, String) {
        let dir = agent::tests::tmp(tag);
        let work_dir = dir.join("proj");
        fs::create_dir_all(&work_dir).unwrap();
        let pfile = dir.join("projects.json");
        let mut store = projects::Store::default();
        projects::add(&mut store, "Proj", &work_dir.display().to_string(), "cargo test").unwrap();
        store.projects[0].roles.lead = lead_role.into();
        fs::write(&pfile, serde_json::to_vec_pretty(&store).unwrap()).unwrap();
        let script = dir.join("lead.sh");
        crate::write_script(&script, script_body);
        let cfg_path = dir.join("agents.json");
        fs::write(&cfg_path, json!({"agents": [{"name": "lead", "command": ["sh", script], "interactive": ["sh", "-c", "sleep 20"], "models": [{"name": "m"}]}]}).to_string()).unwrap();
        let board = Arc::new(Board::load(dir.join("board.json"), "127.0.0.1:1"));
        let card = board.add("Tighten brief flow", "lead/m", Some(work_dir.display().to_string()), false);
        let app = Arc::new(App {
            graph: serde_json::from_str(crate::DEFAULT_GRAPH).unwrap(),
            brain: crate::Brain::Dry(Duration::ZERO),
            run: Default::default(),
            files: agent::Files { config: cfg_path, log: dir.join("calls.jsonl") },
            usage: Default::default(),
            board,
            phone: Default::default(),
        });
        (app, pfile, script, card.id)
    }

    #[cfg(unix)]
    async fn brief_done(app: &Arc<App>, id: &str) {
        for _ in 0..400 {
            if !app.board.brief_writing(id) {
                return;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        panic!("the brief write did not end");
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_lead_answer_is_cleaned_cut_and_a_slow_lead_times_out() {
        let huge = format!("Goal: {}", "x".repeat(MAX_TASK_CHARS + 500));
        let body = format!("#!/bin/sh\nprintf '%s\\n' '{}'\n", json!({"result": format!("{huge}\u{1b}[201~\u{3}")}));
        let (app, pfile, script, id) = lead_card("brief-cut", &body, "");
        assert_eq!(write_brief_with(&app, &id, WriteBriefReq::default(), Some(&pfile)).await.status(), StatusCode::ACCEPTED);
        brief_done(&app, &id).await;
        let c = app.board.cards().into_iter().next().unwrap();
        let brief = c.brief.unwrap();
        assert_eq!(brief.chars().count(), MAX_TASK_CHARS, "a huge answer is cut to the same limit as a saved brief");
        assert!(c.note.unwrap().contains(&format!("It was cut at {MAX_TASK_CHARS} characters.")));

        let evil = json!({"result": "Goal: a\u{1b}[201~b\u{3}c\u{85}d\nDone when: ok"});
        crate::write_script(&script, &format!("#!/bin/sh\nprintf '%s\\n' '{evil}'\n"));
        write_brief_with(&app, &id, WriteBriefReq::default(), Some(&pfile)).await;
        brief_done(&app, &id).await;
        assert_eq!(app.board.cards()[0].brief.as_deref(), Some("Goal: a[201~bcd\nDone when: ok"), "control characters never reach a stored brief");

        // a lead that does not answer in time: the old brief stays and the card says why
        crate::write_script(&script, "#!/bin/sh\nsleep 30\n");
        let before = app.board.cards()[0].brief.clone();
        write_brief_with(&app, &id, WriteBriefReq::default(), Some(&pfile)).await;
        brief_done(&app, &id).await;
        let c = app.board.cards().into_iter().next().unwrap();
        assert_eq!(c.brief, before);
        let note = c.note.unwrap();
        assert!(note.starts_with("The lead could not write the brief:") && note.contains("did not answer within 2 seconds"), "{note}");
        let _ = fs::remove_dir_all(app.files.log.parent().unwrap());
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_missing_project_lead_falls_back_and_the_card_says_who_wrote() {
        let (app, pfile, _, id) = lead_card("brief-fallback", "#!/bin/sh\nprintf '%s\\n' '{\"result\":\"Goal: g\"}'\n", "gone/m");
        assert_eq!(write_brief_with(&app, &id, WriteBriefReq::default(), Some(&pfile)).await.status(), StatusCode::ACCEPTED);
        let working = app.board.cards()[0].note.clone().unwrap();
        assert!(working.contains("The project's lead gone/m could not be used"), "{working}");
        brief_done(&app, &id).await;
        let c = app.board.cards().into_iter().next().unwrap();
        assert_eq!(c.brief.as_deref(), Some("Goal: g"));
        assert_eq!(c.note.as_deref(), Some("sh wrote the brief in place of the lead gone/m. Read it and change it if you like."));
        // an agent the person asked for by name never falls back
        let asked = write_brief_with(&app, &id, WriteBriefReq { agent: "gone/m".into() }, Some(&pfile)).await;
        assert_eq!(asked.status(), StatusCode::BAD_REQUEST);
        assert!(!app.board.brief_writing(&id));
        let _ = fs::remove_dir_all(app.files.log.parent().unwrap());
    }

    #[test]
    fn a_spec_with_several_parts_or_questions_starts_in_plan_mode_unless_the_person_picked() {
        use crate::translate::{AgentSpec, Size};
        let spec = |size, q: &[&str]| AgentSpec { goal: "g".into(), context: String::new(), constraints: vec![], acceptance: vec![], size, questions: q.iter().map(|s| s.to_string()).collect() };
        assert_eq!(gate_mode("claude", None, &spec(Size::Direct, &[])), (None, ""));
        assert_eq!(gate_mode("claude", None, &spec(Size::MultiFile, &[])).0, Some("plan"));
        assert_eq!(gate_mode("claude", None, &spec(Size::Direct, &["Which page?"])).0, Some("plan"));
        let kept = gate_mode("claude", Some("build"), &spec(Size::MultiFile, &[]));
        assert_eq!(kept.0, None, "the person's pick wins");
        assert!(kept.1.contains("keeps the mode you picked"));
        let none = gate_mode("no-such-agent", None, &spec(Size::MultiFile, &[]));
        assert!(none.0.is_none() && none.1.contains("no plan mode"), "{none:?}");
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_card_started_while_the_lead_writes_says_the_brief_came_too_late() {
        let (app, pfile, _, id) = lead_card("brief-late", "#!/bin/sh\nsleep 1\nprintf '%s\\n' '{\"result\":\"Goal: late\"}'\n", "");
        write_brief_with(&app, &id, WriteBriefReq::default(), Some(&pfile)).await;
        assert!(app.board.brief_writing(&id));
        start_with(&app, &id, || Ok(PathBuf::new())).await.unwrap();
        brief_done(&app, &id).await;
        let c = app.board.cards().into_iter().next().unwrap();
        assert_eq!(c.column, Column::Running);
        assert_eq!(c.brief, None, "an answer that comes after the start is not stored");
        assert_eq!(c.note.as_deref(), Some("The lead was still writing the brief when this card started, so the new brief was not used."));
        app.board.stop_all().await;
        let _ = fs::remove_dir_all(app.files.log.parent().unwrap());
    }

    #[test]
    fn clean_brief_drops_every_control_character_but_newline_and_tab() {
        assert_eq!(clean_brief(" \x1b[201~x\x03\x04\x00y\u{80}\u{9f}z\x7f\t\n w \r"), "[201~xyz\t\n w");
        let all: String = (0u32..0xa0).filter_map(char::from_u32).collect();
        assert!(clean_brief(&all).chars().all(|c| c == '\n' || c == '\t' || !c.is_control()));
        assert_eq!(clean_brief("Grüße, 日本語 — ok"), "Grüße, 日本語 — ok");
    }

    #[test]
    fn read_only_switch_is_added_only_where_the_agent_has_one() {
        let v = |s: &str| s.split_whitespace().map(String::from).collect::<Vec<_>>();
        let mut c = v("claude -p --output-format stream-json");
        assert!(apply_read_only(&mut c));
        assert_eq!(c.join(" "), "claude --permission-mode plan -p --output-format stream-json");
        let mut c = v("/usr/bin/codex exec --json");
        assert!(apply_read_only(&mut c));
        assert_eq!(c.join(" "), "/usr/bin/codex exec --sandbox read-only --json");
        let mut c = v("codex --json");
        assert!(!apply_read_only(&mut c) && c.join(" ") == "codex --json", "codex outside exec is left alone");
        let mut c = v("agy -p");
        assert!(apply_read_only(&mut c));
        assert_eq!(c.join(" "), "agy --mode plan -p");
        let mut c = v("claude -p --permission-mode acceptEdits");
        assert!(!apply_read_only(&mut c) && c.join(" ") == "claude -p --permission-mode acceptEdits", "another value is not overridden");
        let mut c = v("claude --permission-mode plan -p");
        assert!(apply_read_only(&mut c) && c.join(" ") == "claude --permission-mode plan -p");
        let mut c = v("hermes chat -q");
        assert!(!apply_read_only(&mut c) && c.join(" ") == "hermes chat -q");
    }

    #[test]
    fn read_only_is_not_claimed_when_the_command_overrides_it() {
        let v = |s: &str| s.split_whitespace().map(String::from).collect::<Vec<_>>();
        for bad in [
            "claude -p --dangerously-skip-permissions",
            "claude -p --allow-dangerously-skip-permissions",
            "claude -p --allowedTools Bash",
            "claude -p --allowed-tools=Bash",
            "claude -p --permission-mode plan --dangerously-skip-permissions",
            "codex exec --full-auto",
            "codex exec --yolo",
            "codex exec --dangerously-bypass-approvals-and-sandbox",
            "codex exec -s danger-full-access",
            "codex exec --sandbox=danger-full-access",
            "gemini -p hi --yolo",
            "gemini -y -p hi",
            "gemini --yolo=true",
            "gemini --approval-mode yolo",
            "agy -p --dangerously-skip-permissions",
        ] {
            let mut c = v(bad);
            assert!(!apply_read_only(&mut c), "{bad} must not count as read only");
            assert_eq!(c.join(" "), bad, "{bad} is left as it is");
        }
        let mut c = v("codex exec -s read-only");
        assert!(apply_read_only(&mut c) && c.join(" ") == "codex exec -s read-only");
    }

    #[test]
    fn board_page_has_brief_ui() {
        let web = FsPath::new(env!("CARGO_MANIFEST_DIR")).join("web");
        let board = board_src(&web);
        for need in [
            "Brief",
            "The lead writes this: the goal, the files and when the task is done. You can edit it. The builder gets exactly this text.",
            "Write the brief",
            "Save brief",
            "/brief/write",
            "/brief",
            "brief_writing",
            "briefDrafts",
            "briefWaiting",
            "Write a new brief?",
            "c.column === 'backlog' || c.column === 'context_ready'",
        ] {
            assert!(board.contains(need), "board.html lacks {need}");
        }
        for bad in ["confirm(", "alert(", "prompt("] {
            assert!(!board.contains(bad), "board.html must not call {bad}");
        }
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn new_card_uses_project_builder_keeps_explicit_agent_and_rejects_missing_builder() {
        let dir = agent::tests::tmp("roles-new-card");
        let proj_dir = dir.join("proj");
        let sub_dir = proj_dir.join("sub");
        let other_dir = dir.join("other");
        let empty_proj_dir = dir.join("empty-proj");
        for d in [&sub_dir, &other_dir, &empty_proj_dir] {
            fs::create_dir_all(d).unwrap();
        }
        let pfile = dir.join("projects.json");
        let mut store = projects::Store::default();
        projects::add(&mut store, "Proj", &proj_dir.display().to_string(), "").unwrap();
        store.projects[0].roles.builder = "builder/m".into();
        projects::add(&mut store, "Empty", &empty_proj_dir.display().to_string(), "").unwrap();
        fs::write(&pfile, serde_json::to_vec_pretty(&store).unwrap()).unwrap();

        let cfg_path = dir.join("agents.json");
        fs::write(
            &cfg_path,
            json!({"agents": [
                {"name": "other", "command": ["true"], "interactive": ["sh"], "models": [{"name": "m"}]},
                {"name": "builder", "command": ["true"], "interactive": ["sh"], "models": [{"name": "m"}]}
            ]})
            .to_string(),
        )
        .unwrap();

        let board = Arc::new(Board::load(dir.join("board.json"), "127.0.0.1:1"));
        let app = Arc::new(App {
            graph: serde_json::from_str(crate::DEFAULT_GRAPH).unwrap(),
            brain: crate::Brain::Dry(Duration::ZERO),
            run: Default::default(),
            files: agent::Files { config: cfg_path, log: dir.join("calls.jsonl") },
            usage: Default::default(),
            board: board.clone(),
            phone: Default::default(),
        });

        // omitted agent field uses the matching project's builder
        let req_omitted: NewReq = serde_json::from_value(json!({"task": "Use project builder", "folder": sub_dir.display().to_string()})).unwrap();
        let res_builder = new_card_with(app.clone(), req_omitted, &pfile).await;
        assert_eq!(res_builder.status(), StatusCode::OK);
        let body_builder = resp_json(res_builder).await;
        assert_eq!(body_builder["agent"].as_str(), Some("builder/m"));

        // explicit agent is kept even when the project has a builder
        let req_explicit: NewReq = serde_json::from_value(json!({"task": "Keep explicit pick", "agent": "other/m", "folder": proj_dir.display().to_string()})).unwrap();
        let res_explicit = new_card_with(app.clone(), req_explicit, &pfile).await;
        assert_eq!(res_explicit.status(), StatusCode::OK);
        let body_explicit = resp_json(res_explicit).await;
        assert_eq!(body_explicit["agent"].as_str(), Some("other/m"));

        let cards = board.cards();
        assert_eq!(cards.len(), 2);
        assert_eq!(cards[0].agent, "builder/m");
        assert_eq!(cards[1].agent, "other/m");

        // empty agent with no folder, unknown folder or project with no builder returns the 400 sentence
        for folder in [None, Some(other_dir.display().to_string()), Some(empty_proj_dir.display().to_string())] {
            let req = NewReq { task: "Need an agent".into(), agent: String::new(), folder: folder.clone(), session: false, model: None, profile: None, from: None, mode: None };
            let bad = new_card_with(app.clone(), req, &pfile).await;
            assert_eq!(bad.status(), StatusCode::BAD_REQUEST, "folder={folder:?}");
            let err = resp_json(bad).await;
            assert_eq!(err["error"].as_str(), Some("Pick an agent, or set the project's builder on the Projects page."));
        }

        let _ = fs::remove_dir_all(dir);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn card_created_on_project_builder_starts_on_it() {
        let dir = agent::tests::tmp("roles-builder-start");
        let proj_dir = dir.join("proj");
        fs::create_dir_all(&proj_dir).unwrap();
        let marker = dir.join("builder-started.bin");
        let pfile = dir.join("projects.json");
        let mut store = projects::Store::default();
        projects::add(&mut store, "Proj", &proj_dir.display().to_string(), "").unwrap();
        store.projects[0].roles.builder = "builder_standin/m".into();
        fs::write(&pfile, serde_json::to_vec_pretty(&store).unwrap()).unwrap();

        let cfg_path = dir.join("agents.json");
        let raw_cmd = ["sh".to_string(), "-c".to_string(), format!("stty raw -echo; sleep 1; printf ready; exec cat > '{}'", marker.display())];
        fs::write(
            &cfg_path,
            json!({"agents": [
                {"name": "decoy", "command": ["true"], "interactive": ["false"], "models": [{"name": "m"}]},
                {"name": "builder_standin", "command": ["true"], "interactive": raw_cmd, "models": [{"name": "m"}]}
            ]})
            .to_string(),
        )
        .unwrap();

        let board = Arc::new(Board::load(dir.join("board.json"), "127.0.0.1:1"));
        let app = Arc::new(App {
            graph: serde_json::from_str(crate::DEFAULT_GRAPH).unwrap(),
            brain: crate::Brain::Dry(Duration::ZERO),
            run: Default::default(),
            files: agent::Files { config: cfg_path, log: dir.join("calls.jsonl") },
            usage: Default::default(),
            board: board.clone(),
            phone: Default::default(),
        });

        let task = "Run on project builder";
        let req = NewReq { task: task.into(), agent: String::new(), folder: Some(proj_dir.display().to_string()), session: false, model: None, profile: None, from: None, mode: None };
        let created = new_card_with(app.clone(), req, &pfile).await;
        assert_eq!(created.status(), StatusCode::OK);
        let card = resp_json(created).await;
        let id = card["id"].as_str().unwrap().to_string();
        assert_eq!(card["agent"].as_str(), Some("builder_standin/m"));

        start_with(&app, &id, || Ok(PathBuf::new())).await.unwrap();
        let mut received = None;
        for _ in 0..500 {
            if let Ok(b) = fs::read(&marker) {
                if b.ends_with(b"\r") {
                    received = Some(b);
                    break;
                }
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        let raw = received.expect("stand-in builder terminal should write marker file");
        let stripped = raw.strip_suffix(b"\r").unwrap();
        let stripped = stripped.strip_prefix(b"\x1b[200~").and_then(|b| b.strip_suffix(b"\x1b[201~")).unwrap_or(stripped);
        assert_eq!(stripped, task.as_bytes());

        app.board.stop_all().await;
        let _ = fs::remove_dir_all(dir);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn lead_key_and_brief_writer_use_project_lead() {
        let dir = agent::tests::tmp("roles-lead-brief");
        let proj_dir = dir.join("proj");
        fs::create_dir_all(&proj_dir).unwrap();
        let pfile = dir.join("projects.json");
        let mut store = projects::Store::default();
        projects::add(&mut store, "Proj", &proj_dir.display().to_string(), "cargo test").unwrap();
        store.projects[0].roles.lead = "project_lead/m".into();
        fs::write(&pfile, serde_json::to_vec_pretty(&store).unwrap()).unwrap();

        let prompt_log = dir.join("lead-prompt.txt");
        let lead_script = dir.join("lead.sh");
        let reply = "Goal: use the project lead.\nFiles: src/board.rs\nDone when: tests pass.";
        crate::write_script(&lead_script, &format!("#!/bin/sh\nprintf '%s' \"$1\" > '{}'\nprintf '%s\\n' '{}'\n", prompt_log.display(), json!({"result": reply})));

        let cfg_path = dir.join("agents.json");
        fs::write(
            &cfg_path,
            json!({"agents": [
                {"name": "decoy", "command": ["false"], "interactive": ["sh"], "models": [{"name": "m"}]},
                {"name": "project_lead", "command": ["sh", lead_script], "interactive": ["sh"], "models": [{"name": "m"}]}
            ]})
            .to_string(),
        )
        .unwrap();

        let board = Arc::new(Board::load(dir.join("board.json"), "127.0.0.1:1"));
        let card = board.add("Build feature", "decoy/m", Some(proj_dir.display().to_string()), false);
        let app = Arc::new(App {
            graph: serde_json::from_str(crate::DEFAULT_GRAPH).unwrap(),
            brain: crate::Brain::Dry(Duration::ZERO),
            run: Default::default(),
            files: agent::Files { config: cfg_path, log: dir.join("calls.jsonl") },
            usage: Default::default(),
            board: board.clone(),
            phone: Default::default(),
        });

        assert_eq!(lead_key_in(&store, &card), "project_lead/m");
        assert_eq!(lead_key_in(&projects::Store::default(), &card), "");
        assert_eq!(lead_key(&app, &card), "");

        let res = write_brief_with(&app, &card.id, WriteBriefReq::default(), Some(&pfile)).await;
        assert_eq!(res.status(), StatusCode::ACCEPTED);
        let body = resp_json(res).await;
        assert_eq!(body["lead"].as_str(), Some("project_lead/m"));

        for _ in 0..100 {
            if !board.brief_writing(&card.id) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        assert!(!board.brief_writing(&card.id));
        let saved = board.cards().into_iter().next().unwrap();
        assert_eq!(saved.brief.as_deref(), Some(reply));
        assert!(fs::read_to_string(&prompt_log).unwrap().contains("Build feature"));

        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn projects_and_board_pages_have_roles_ui() {
        let web = FsPath::new(env!("CARGO_MANIFEST_DIR")).join("web");
        let projects = fs::read_to_string(web.join("projects.html")).unwrap();
        for need in [
            "Lead",
            "Builder",
            "none (pick each time)",
            "(no terminal command)",
            "Save roles",
            "/projects/roles",
            "The lead writes the brief for each task. The builder runs the task.",
            "'lead-' + p.id",
            "'builder-' + p.id",
            "syncRolesDirty",
            "is not in Your agents. Pick another one.",
        ] {
            assert!(projects.contains(need), "projects.html lacks {need}");
        }
        let board = board_src(&web);
        for need in ["Builder of this project.", "agent-role", "project.roles", "syncAgentRole", "is not in Your agents.", "shownProject", "Pick another one on the Projects page."] {
            assert!(board.contains(need), "board.html lacks {need}");
        }
        for page in [&projects, &board] {
            for bad in ["confirm(", "alert(", "prompt(", "command line agent"] {
                assert!(!page.contains(bad), "page must not contain {bad}");
            }
        }
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn an_agent_without_a_hook_gets_no_automatic_round() {
        let marker = std::env::temp_dir().join(format!("hiai-no-hook-{}", std::process::id()));
        let (r, pfile, b, id, wt, t) = running_card("auto-no-hook", &format!("touch {}", marker.display()), true);
        fs::write(FsPath::new(&wt).join("loose.txt"), "x").unwrap();
        // the quiet guess marks the card as waiting, as the watcher does; it is no turn end
        b.ask(&id, &[], false, Some(true), "quiet");
        b.turn_ended_with(&id, pfile, Duration::from_secs(5), Some(vec![])).await.unwrap();
        let c = b.cards().remove(0);
        assert!(c.idle && c.wait_by.as_deref() == Some("quiet") && !c.hooked);
        assert!(!marker.exists() && !b.check_running(&id) && c.check.is_none() && c.column == Column::Running && c.rounds == 0);
        assert!(work::worktree_dirty(&wt), "nothing was committed");
        // the card says so in one line
        assert!(board_src(&FsPath::new(env!("CARGO_MANIFEST_DIR")).join("web")).contains("so you start the check with Run check"));
        t.stop().await;
        let _ = fs::remove_dir_all(r);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn an_automatic_commit_on_another_branch_commits_nothing_and_says_so() {
        let (r, pfile, b, id, wt, t) = running_card("auto-other-branch", "echo ran", true);
        let w = FsPath::new(&wt);
        work::git(w, &["checkout", "-q", "-b", "elsewhere"]).unwrap();
        fs::write(w.join("loose.txt"), "x").unwrap();
        let before = work::head(w);
        turn_end(&b, &id, pfile, Duration::from_secs(5)).await;
        let c = b.cards().remove(0);
        let note = c.note.unwrap_or_default();
        assert!(note.contains("elsewhere") && note.contains("nothing was committed"), "{note}");
        assert!(!b.check_running(&id) && c.check.is_none() && work::head(w) == before && work::worktree_dirty(&wt));
        t.stop().await;
        let _ = fs::remove_dir_all(r);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn an_untracked_env_file_stays_out_of_the_automatic_commit_and_is_named() {
        let (r, pfile, b, id, wt, t) = running_card("auto-env", "echo fine", true);
        let w = FsPath::new(&wt);
        fs::write(w.join(".env"), "TOKEN=x\n").unwrap();
        fs::write(w.join("keep.txt"), "k\n").unwrap();
        turn_end(&b, &id, pfile, Duration::from_secs(20)).await;
        wait_for("the card moves to Review", || b.cards()[0].column == Column::Review).await;
        let tree = work::git(w, &["ls-tree", "-r", "--name-only", "HEAD"]).unwrap();
        assert!(tree.lines().any(|l| l == "keep.txt") && !tree.lines().any(|l| l == ".env"), "{tree}");
        let note = b.cards()[0].note.clone().unwrap_or_default();
        assert!(note.contains("Left out of the commit: .env"), "{note}");
        assert!(w.join(".env").is_file());
        t.stop().await;
        let _ = fs::remove_dir_all(r);
    }

    #[cfg(unix)]
    #[test]
    fn the_automatic_commit_waits_for_the_boards_git_lock() {
        let (r, _, _, b, _, wt, _) = review_card_repo("auto-git-lock", "");
        fs::write(FsPath::new(&wt).join("x.txt"), "x\n").unwrap();
        let guard = b.git_lock.lock().unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        let b2 = b.clone();
        let saver = std::thread::spawn(move || tx.send(b2.save_work(&wt, "Work", None).is_ok()).unwrap());
        assert!(rx.recv_timeout(Duration::from_millis(300)).is_err(), "it waits while a merge holds the lock");
        drop(guard);
        assert!(rx.recv_timeout(Duration::from_secs(30)).unwrap());
        saver.join().unwrap();
        let _ = fs::remove_dir_all(r);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn only_one_automatic_check_runs_at_a_time() {
        let release = std::env::temp_dir().join(format!("hiai-release-{}", std::process::id()));
        let _ = fs::remove_file(&release);
        let cmd = format!("touch started; while [ ! -f {} ]; do sleep 0.05; done", release.display());
        let (r, pfile, b, id1, wt1, t1) = running_card("auto-serial", &cmd, true);
        let rs = r.display().to_string();
        let t2 = work::make_tree(&rs, "c2").unwrap().unwrap();
        fs::write(FsPath::new(&t2.path).join("work2.txt"), "w\n").unwrap();
        let h2 = work::commit_all(&t2.path, "Work two").unwrap();
        let id2 = b.add("Second", "shell/default", Some(rs.clone()), false).id;
        b.edit(|cards| {
            let c = cards.iter_mut().find(|c| c.id == id2).unwrap();
            (c.column, c.worktree, c.branch, c.repo, c.base, c.head) = (Column::Running, Some(t2.path.clone()), Some(t2.branch.clone()), Some(rs), Some(t2.base.clone()), Some(h2));
        });
        let term2 = Term::spawn(&["cat".into()], Some(&t2.path), 1 << 16, |_| {}).unwrap();
        b.put_term(&id2, term2.clone());
        turn_end(&b, &id1, pfile.clone(), Duration::from_secs(60)).await;
        turn_end(&b, &id2, pfile, Duration::from_secs(60)).await;
        let (s1, s2) = (FsPath::new(&wt1).join("started"), FsPath::new(&t2.path).join("started"));
        wait_for("one check starts", || s1.exists() || s2.exists()).await;
        // the other one waits for its turn: it is on the card as running, and its command has not begun
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert!(s1.exists() != s2.exists(), "both checks ran at once");
        assert!(b.check_running(&id1) && b.check_running(&id2));
        fs::write(&release, "").unwrap();
        wait_for("both cards reach Review", || b.cards().iter().all(|c| c.column == Column::Review)).await;
        assert!(s1.exists() && s2.exists());
        t1.stop().await;
        term2.stop().await;
        let _ = fs::remove_file(&release);
        let _ = fs::remove_dir_all(r);
    }

    #[test]
    fn costs_read_a_record_again_only_when_its_file_changed() {
        let dir = agent::tests::tmp("costs-cache");
        let b = Board::load(dir.join("board.json"), "127.0.0.1:1");
        let f = dir.join("record.jsonl");
        fs::write(&f, "one\n").unwrap();
        let reads = std::cell::Cell::new(0);
        let read = || {
            reads.set(reads.get() + 1);
            Ok(session::Session::default())
        };
        for _ in 0..3 {
            b.cached_session("c", file_stamp(&f), false, read).unwrap();
        }
        assert_eq!(reads.get(), 1, "an unchanged file is read once");
        fs::write(&f, "one\ntwo\n").unwrap();
        b.cached_session("c", file_stamp(&f), false, read).unwrap();
        assert_eq!(reads.get(), 2);
        // no file to stamp: read each time, except a Hermes export, which costs a process and is kept for a while
        for _ in 0..2 {
            b.cached_session("d", None, false, read).unwrap();
        }
        assert_eq!(reads.get(), 4);
        for _ in 0..2 {
            b.cached_session("e", None, true, read).unwrap();
        }
        assert_eq!(reads.get(), 5);
        let _ = fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn the_costs_answer_is_kept_for_a_short_time() {
        let dir = agent::tests::tmp("costs-keep");
        let app = test_app(Arc::new(Board::load(dir.join("board.json"), "127.0.0.1:1")));
        assert_eq!(costs(State(app.clone())).await.status(), StatusCode::OK);
        let sentinel = json!({"cards": {}, "projects": [], "kept": true});
        app.board.costs_seen.lock().unwrap().answer = Some((Instant::now(), sentinel.clone()));
        assert_eq!(resp_json(costs(State(app.clone())).await).await, sentinel, "a second ask inside the window is not read again");
        app.board.costs_seen.lock().unwrap().answer = Some((Instant::now() - COSTS_KEEP - Duration::from_secs(1), sentinel.clone()));
        assert_ne!(resp_json(costs(State(app)).await).await, sentinel, "an old answer is read again");
        let _ = fs::remove_dir_all(dir);
    }

    /// a process is gone when it has no /proc entry or is only a zombie
    #[cfg(target_os = "linux")]
    fn gone(pid: &str) -> bool {
        fs::read_to_string(format!("/proc/{pid}/stat")).map_or(true, |t| t.rsplit(')').next().is_some_and(|r| r.trim_start().starts_with('Z')))
    }

    #[cfg(target_os = "linux")]
    async fn pid_in(file: &FsPath) -> String {
        wait_for("the command wrote its pid", || fs::read_to_string(file).is_ok_and(|t| !t.trim().is_empty())).await;
        fs::read_to_string(file).unwrap().trim().to_string()
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn a_preview_that_ignores_term_is_killed_and_a_leader_that_exits_takes_its_group_along() {
        let base = std::env::temp_dir().join(format!("hiai-pv-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(&base).unwrap();
        let words = || Some(vec![]);
        let pf = base.join("ignores");
        let (r, pfile, b, id) = preview_card_repo("preview-term", &format!("echo $$ > {}; trap '' TERM; exec sleep 60", pf.display()));
        b.start_preview_with(&id, &pfile, Duration::from_secs(60), words()).unwrap();
        let pid = pid_in(&pf).await;
        assert!(!gone(&pid));
        b.stop_preview(&id).await.unwrap();
        wait_for("the preview that ignores TERM is gone", || gone(&pid)).await;
        assert_eq!(b.preview_view(&id).unwrap()["state"], "ended");
        // the shell ends on its own and leaves a child behind: the child goes with the group
        let cf = base.join("child");
        let (r2, pfile2, b2, id2) = preview_card_repo("preview-leader", &format!("sleep 60 & echo $! > {}", cf.display()));
        b2.start_preview_with(&id2, &pfile2, Duration::from_secs(60), words()).unwrap();
        wait_for("the preview ends", || preview_state(&b2, &id2) == "ended").await;
        let child = pid_in(&cf).await;
        wait_for("the child is gone", || gone(&child)).await;
        for d in [r, r2, base] {
            let _ = fs::remove_dir_all(d);
        }
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn shutdown_with_a_live_preview_leaves_no_process() {
        let base = std::env::temp_dir().join(format!("hiai-pv-down-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(&base).unwrap();
        let (shell, child) = (base.join("shell"), base.join("child"));
        let cmd = format!("sleep 60 & echo $! > {}; echo $$ > {}; wait", child.display(), shell.display());
        let (r, pfile, b, id) = preview_card_repo("preview-down", &cmd);
        b.start_preview_with(&id, &pfile, Duration::from_secs(60), Some(vec![])).unwrap();
        let (s, c) = (pid_in(&shell).await, pid_in(&child).await);
        assert!(!gone(&s) && !gone(&c));
        b.stop_all().await;
        wait_for("no process of the preview is left", || gone(&s) && gone(&c)).await;
        for d in [r, base] {
            let _ = fs::remove_dir_all(d);
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_card_with_files_in_no_commit_asks_before_merge_and_before_removal_and_names_them() {
        let (r, pfile, _, b, id, wt, _) = review_card_repo("loose-files", "");
        fs::write(FsPath::new(&wt).join(".env"), "TOKEN=x\n").unwrap();
        fs::write(FsPath::new(&wt).join("odd\u{1b}[2Jname.txt"), "x\n").unwrap();
        let app = test_app(b.clone());
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        rt.block_on(async {
            // merge: it asks, names the files without control characters, and loses nothing yet
            let res = merge_card_with(&app, &id, &pfile, None).await;
            assert_eq!(res.status(), StatusCode::CONFLICT);
            let j = resp_json(res).await;
            let msg = j["error"].as_str().unwrap();
            assert!(j["needs_confirm"] == true && msg.contains(".env") && msg.contains("odd[2Jname.txt") && !msg.contains('\u{1b}') && msg.contains("copy them first"), "{msg}");
            assert!(FsPath::new(&wt).join(".env").is_file() && b.cards()[0].column == Column::Review);
            // removal: it asks the same, and with the force flag it goes
            let q = |f: bool| Query(if f { HashMap::from([("force".to_string(), "1".to_string())]) } else { HashMap::new() });
            let res = delete_card(State(app.clone()), Path(id.clone()), q(false)).await;
            assert_eq!(res.status(), StatusCode::CONFLICT);
            let msg = resp_json(res).await["error"].as_str().unwrap().to_string();
            assert!(msg.contains(".env") && msg.contains("copy them first"), "{msg}");
            // a confirmed merge goes through
            assert_eq!(merge_card_with(&app, &id, &pfile, j["error"].as_str()).await.status(), StatusCode::NO_CONTENT);
        });
        let _ = fs::remove_dir_all(r);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_card_from_a_named_older_commit_starts_its_worktree_at_that_commit() {
        let r = work::tests::repo("card-from");
        let rs = r.display().to_string();
        let first = work::head(&r).unwrap();
        fs::write(r.join("b.txt"), "two\n").unwrap();
        work::git(&r, &["add", "b.txt"]).unwrap();
        work::git(&r, &["commit", "-q", "-m", "second"]).unwrap();
        let second = work::head(&r).unwrap();
        assert_ne!(first, second);

        let cfg_dir = r.join(".hi-ai");
        fs::create_dir_all(&cfg_dir).unwrap();
        let cfg_path = cfg_dir.join("agents.json");
        fs::write(&cfg_path, r#"{"agents":[{"name":"sleeper","command":["sleep","5"],"interactive":["sleep","5"],"models":[{"name":"m"}]}]}"#).unwrap();
        let pfile = cfg_dir.join("projects.json");
        fs::write(&pfile, "{}").unwrap();
        let board = Arc::new(Board::load(cfg_dir.join("board.json"), "127.0.0.1:1"));
        let app = Arc::new(App {
            graph: serde_json::from_str(crate::DEFAULT_GRAPH).unwrap(),
            brain: crate::Brain::Dry(Duration::ZERO),
            run: Default::default(),
            files: agent::Files { config: cfg_path, log: cfg_dir.join("log.jsonl") },
            usage: Default::default(),
            board: board.clone(),
            phone: Default::default(),
        });

        for (folder, rev) in [(Some(rs.clone()), "--output=x"), (Some(rs.clone()), "no-such-commit"), (None, "HEAD")] {
            let req = NewReq { task: "Bad rev".into(), agent: "sleeper/m".into(), folder, session: false, model: None, profile: None, from: Some(rev.into()), mode: None };
            let bad = new_card_with(app.clone(), req, &pfile).await;
            assert_eq!(bad.status(), StatusCode::BAD_REQUEST);
            let msg = resp_json(bad).await["error"].as_str().unwrap().to_string();
            assert!(!msg.is_empty());
        }

        let req =
            NewReq { task: "Start from first".into(), agent: "sleeper/m".into(), folder: Some(rs.clone()), session: false, model: None, profile: None, from: Some(first[..7].into()), mode: None };
        let res = new_card_with(app.clone(), req, &pfile).await;
        assert_eq!(res.status(), StatusCode::OK);
        let body = resp_json(res).await;
        assert_eq!(body["from"].as_str(), Some(first.as_str()));
        let id = body["id"].as_str().unwrap().to_string();

        start_with(&app, &id, || Ok(PathBuf::new())).await.unwrap();
        let started = board.cards().into_iter().find(|c| c.id == id).unwrap();
        let wt = started.worktree.as_deref().unwrap();
        assert_eq!(started.base.as_deref(), Some(first.as_str()));
        assert_eq!(work::head(FsPath::new(wt)).as_deref(), Some(first.as_str()));
        assert!(!FsPath::new(wt).join("b.txt").exists());

        board.stop_all().await;
        let _ = fs::remove_dir_all(r);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_test_card_stays_off_the_board_and_cleans_up_on_remove_and_load() {
        let r = work::tests::repo("test-card");
        let rs = r.display().to_string();
        let first = work::head(&r).unwrap();
        let cfg_dir = r.join(".hi-ai");
        fs::create_dir_all(&cfg_dir).unwrap();
        let cfg_path = cfg_dir.join("agents.json");
        fs::write(&cfg_path, r#"{"agents":[{"name":"sleeper","command":["sleep","5"],"interactive":["sleep","5"],"models":[{"name":"m"}]}]}"#).unwrap();
        let board_path = cfg_dir.join("board.json");
        let board = Arc::new(Board::load(board_path.clone(), "127.0.0.1:1"));
        let app = Arc::new(App {
            graph: serde_json::from_str(crate::DEFAULT_GRAPH).unwrap(),
            brain: crate::Brain::Dry(Duration::ZERO),
            run: Default::default(),
            files: agent::Files { config: cfg_path, log: cfg_dir.join("log.jsonl") },
            usage: Default::default(),
            board: board.clone(),
            phone: Default::default(),
        });

        let normal = board.add("Normal card", "sleeper/m", Some(rs.clone()), false);
        let tc = board.add_test("run1", "Test card", "sleeper/m", &rs, None, &first);
        assert_eq!(tc.test.as_deref(), Some("run1"));
        assert_eq!(tc.from.as_deref(), Some(first.as_str()));

        start_with(&app, &tc.id, || Ok(PathBuf::new())).await.unwrap();
        board.stop_all().await;

        let started = board.cards().into_iter().find(|c| c.id == tc.id).unwrap();
        let wt = started.worktree.clone().unwrap();
        let branch = started.branch.clone().unwrap();
        assert!(FsPath::new(&wt).is_dir());
        assert!(board.term(&tc.id).is_some());
        assert!(board.tokens.lock().unwrap().contains_key(&tc.id));

        let st = resp_json(state(State(app.clone()), None).await).await;
        let ids: Vec<&str> = st["cards"].as_array().unwrap().iter().filter_map(|c| c["id"].as_str()).collect();
        assert_eq!(ids, vec![normal.id.as_str()]);

        let cs = resp_json(costs(State(app.clone())).await).await;
        assert!(!cs["cards"].as_object().unwrap().contains_key(&tc.id));

        let merge_res = merge_card(State(app.clone()), Path(tc.id.clone()), axum::body::Bytes::new()).await;
        assert_eq!(merge_res.status(), StatusCode::CONFLICT);
        assert_eq!(resp_json(merge_res).await["error"].as_str(), Some("A test card is never merged."));
        assert!(!work::git(&r, &["branch", "--list", &branch]).unwrap().trim().is_empty());

        let move_res = move_card(State(app.clone()), Path(tc.id.clone()), Json(MoveReq { column: Column::Done })).await;
        assert_eq!(move_res.status(), StatusCode::CONFLICT);
        assert_eq!(resp_json(move_res).await["error"].as_str(), Some("A test card belongs to its test run."));

        let start_res = start_card(State(app.clone()), Path(tc.id.clone())).await;
        assert_eq!(start_res.status(), StatusCode::CONFLICT);
        assert_eq!(resp_json(start_res).await["error"].as_str(), Some("A test card belongs to its test run."));

        let del_res = delete_card(State(app.clone()), Path(tc.id.clone()), Query(HashMap::new())).await;
        assert_eq!(del_res.status(), StatusCode::CONFLICT);
        assert_eq!(resp_json(del_res).await["error"].as_str(), Some("A test card belongs to its test run."));

        assert!(board.remove_test_card(&normal.id).is_err());
        board.remove_test_card(&tc.id).unwrap();
        assert!(!FsPath::new(&wt).exists());
        assert!(work::git(&r, &["branch", "--list", &branch]).unwrap().trim().is_empty());
        assert!(!board.cards().iter().any(|c| c.id == tc.id));
        assert!(board.term(&tc.id).is_none());
        assert!(!board.tokens.lock().unwrap().contains_key(&tc.id));

        // a restart drops left-over test cards and their worktrees
        let leftover = board.add_test("run2", "Leftover", "sleeper/m", &rs, None, &first);
        let t2 = work::make_tree_from(&rs, &leftover.id, Some(&first)).unwrap().unwrap();
        board.edit(|cards| {
            let c = cards.iter_mut().find(|c| c.id == leftover.id).unwrap();
            (c.column, c.worktree, c.branch, c.repo, c.base) = (Column::Running, Some(t2.path.clone()), Some(t2.branch.clone()), Some(t2.repo.clone()), Some(t2.base.clone()));
        });
        let reloaded = Board::load(board_path, "127.0.0.1:1");
        assert!(!FsPath::new(&t2.path).exists());
        assert!(work::git(&r, &["branch", "--list", &t2.branch]).unwrap().trim().is_empty());
        assert_eq!(reloaded.cards().iter().map(|c| c.id.as_str()).collect::<Vec<_>>(), vec![normal.id.as_str()]);

        let _ = fs::remove_dir_all(r);
    }

    /// agents.json for the usage tests: every agent runs `cat` in a terminal; `usage` is the person's own usage command
    #[cfg(unix)]
    fn usage_config(dir: &FsPath, agents: &[(&str, Option<&str>)]) -> PathBuf {
        let list: Vec<Value> = agents
            .iter()
            .map(|(n, u)| match u {
                Some(u) => json!({"name": n, "command": ["true"], "interactive": ["cat"], "usage": ["sh", "-c", format!("echo {u}")], "models": [{"name": "m"}]}),
                None => json!({"name": n, "command": ["true"], "interactive": ["cat"], "models": [{"name": "m"}]}),
            })
            .collect();
        let p = dir.join("agents.json");
        fs::write(&p, json!({ "agents": list }).to_string()).unwrap();
        p
    }

    #[cfg(unix)]
    fn usage_app(board: &Arc<Board>, cfg: PathBuf, dir: &FsPath) -> Arc<App> {
        board.set_config(cfg.clone());
        Arc::new(App {
            graph: serde_json::from_str(crate::DEFAULT_GRAPH).unwrap(),
            brain: crate::Brain::Dry(Duration::ZERO),
            run: Default::default(),
            files: agent::Files { config: cfg, log: dir.join("calls.jsonl") },
            usage: Default::default(),
            board: board.clone(),
            phone: Default::default(),
        })
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_card_does_not_start_on_stop_or_limit_hit_and_not_known_does_not_block() {
        let dir = agent::tests::tmp("usage-start");
        let proj_dir = dir.join("proj");
        fs::create_dir_all(&proj_dir).unwrap();
        let pfile = dir.join("projects.json");
        let mut store = projects::Store::default();
        projects::add(&mut store, "Proj", &proj_dir.display().to_string(), "").unwrap();
        fs::write(&pfile, serde_json::to_vec_pretty(&store).unwrap()).unwrap();
        let cfg = usage_config(&dir, &[("us_stop", Some("STOP")), ("us_hit", None), ("us_slow", Some("SLOW DOWN")), ("us_none", None)]);
        let board = Arc::new(Board::load(dir.join("board.json"), "127.0.0.1:1"));
        let app = usage_app(&board, cfg, &dir);
        let t0 = crate::usage::now();
        let folder = Some(proj_dir.display().to_string());
        let mk = |agent: &str| board.add("Task", agent, folder.clone(), false).id;

        // the person's own usage command says STOP: no start, the card says why, nothing waits for a reset
        let id = mk("us_stop/m");
        let (code, _) = start_at(&app, &id, &pfile, t0).await.unwrap_err();
        let c = board.cards().into_iter().find(|c| c.id == id).unwrap();
        assert_eq!((code, c.column, c.hold.is_none()), (StatusCode::CONFLICT, Column::Backlog, true));
        assert!(c.note.as_deref().is_some_and(|n| n.starts_with("Not started: STOP")), "{:?}", c.note);

        // a limit message with a reset: the card says when; with the project's switch on it also waits for the reset
        crate::usage::WATCH.note_hit("us_hit", crate::usage::Reset::In(600), t0);
        let id = mk("us_hit/m");
        assert!(start_at(&app, &id, &pfile, t0).await.is_err());
        let c = board.cards().into_iter().find(|c| c.id == id).unwrap();
        assert!(c.hold.is_none() && c.note.as_deref().is_some_and(|n| n.contains("resets in 10m")), "{:?}", c.note);
        store.projects[0].resume_on_reset = true;
        fs::write(&pfile, serde_json::to_vec_pretty(&store).unwrap()).unwrap();
        assert!(start_at(&app, &id, &pfile, t0).await.is_err());
        let c = board.cards().into_iter().find(|c| c.id == id).unwrap();
        assert_eq!(c.hold, Some(Hold { round: false, until: Some(t0 + 600) }));
        assert!(c.note.as_deref().is_some_and(|n| n.ends_with("It starts by itself then.")), "{:?}", c.note);

        // the fake clock moves: still held before the reset, started by itself after it
        follow_usage(&app, &pfile, t0 + 599).await;
        assert!(board.cards().iter().any(|c| c.id == id && c.hold.is_some() && c.column == Column::Backlog));
        follow_usage(&app, &pfile, t0 + 601).await;
        wait_board(&board, "the held card starts", || board.cards().iter().any(|c| c.id == id && c.column == Column::Running && c.hold.is_none()) && board.term(&id).is_some()).await;

        // slow down and not known start at once
        for a in ["us_slow/m", "us_none/m"] {
            let id = mk(a);
            start_at(&app, &id, &pfile, t0).await.unwrap_or_else(|e| panic!("{a} was refused: {:?}", e.1));
            wait_board(&board, "it runs", || board.cards().iter().any(|c| c.id == id && c.column == Column::Running) && board.term(&id).is_some()).await;
        }
        board.stop_all().await;
        let _ = fs::remove_dir_all(dir);
    }

    /// a card whose agent has hit its limit, with its failing check and a running stand-in terminal
    #[cfg(unix)]
    async fn paused_round(tag: &str, agent: &str, fallback: &str, agents: &[(&str, Option<&str>)]) -> (PathBuf, PathBuf, Arc<App>, Arc<Board>, String, Arc<Term>) {
        let (r, pfile, mut store, b, id, wt, _) = review_card_repo(tag, "echo nope; exit 1");
        store.projects[0].auto_rounds = true;
        store.projects[0].roles = projects::Roles { builder: agent.into(), fallback: fallback.into(), ..Default::default() };
        fs::write(&pfile, serde_json::to_vec_pretty(&store).unwrap()).unwrap();
        b.edit(|cards| {
            cards[0].column = Column::Running;
            cards[0].agent = agent.to_string();
        });
        // the same end as a real card's terminal: the exit moves the card out of Running
        let b2 = b.clone();
        let t = Term::spawn(&["cat".into()], Some(&wt), 1 << 16, move |_| b2.edit(|cards| cards[0].column = Column::Review)).unwrap();
        b.put_term(&id, t.clone());
        let app = usage_app(&b, usage_config(&r, agents), &r);
        (r, pfile, app, b, id, t)
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn automatic_rounds_pause_while_the_agent_is_stopped_and_go_on_at_the_reset() {
        let t0 = crate::usage::now();
        crate::usage::WATCH.note_hit("pz_main", crate::usage::Reset::In(600), t0);
        // a usable agent exists, but the project names no fallback: the round never goes to it
        let (r, pfile, app, b, id, t) = paused_round("usage-pause", "pz_main/m", "", &[("pz_main", None), ("pz_other", None)]).await;
        turn_end(&b, &id, pfile.clone(), Duration::from_secs(20)).await;
        wait_board(&b, "the round is held", || b.cards()[0].hold.is_some()).await;
        let c = b.cards().remove(0);
        assert_eq!((c.rounds, c.column, c.agent.as_str()), (0, Column::Running, "pz_main/m"));
        assert!(c.note.as_deref().is_some_and(|n| n.starts_with("Round paused: ") && n.ends_with("It goes on by itself.")), "{:?}", c.note);
        follow_usage(&app, &pfile, t0 + 300).await;
        let c = b.cards().remove(0);
        assert_eq!((c.rounds, c.agent.as_str(), c.hold.is_some()), (0, "pz_main/m", true), "still paused before the reset");
        assert!(!plain(&t.attach().0).contains("Round 1 of 3"));
        follow_usage(&app, &pfile, t0 + 601).await;
        let c = b.cards().remove(0);
        assert_eq!((c.rounds, c.hold.is_none(), c.note.is_none()), (1, true, true));
        wait_term_output(&t, "Round 1 of 3").await;
        b.stop_all().await;
        let _ = fs::remove_dir_all(r);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_paused_round_goes_to_the_named_fallback_only_when_its_usage_allows() {
        let t0 = crate::usage::now();
        crate::usage::WATCH.note_hit("pf_main", crate::usage::Reset::In(600), t0);
        crate::usage::WATCH.note_hit("pf_fb", crate::usage::Reset::In(50), t0);
        let agents = [("pf_main", None), ("pf_fb", None), ("pf_other", None)];
        let (r, pfile, app, b, id, _t) = paused_round("usage-fallback", "pf_main/m", "pf_fb/m", &agents).await;
        turn_end(&b, &id, pfile.clone(), Duration::from_secs(20)).await;
        wait_board(&b, "the round is held", || b.cards()[0].hold.is_some()).await;
        assert!(b.cards()[0].note.as_deref().is_some_and(|n| n.contains("pf_fb/m takes it when its usage allows")), "{:?}", b.cards()[0].note);
        // the fallback is stopped too: nothing moves
        follow_usage(&app, &pfile, t0 + 10).await;
        let c = b.cards().remove(0);
        assert_eq!((c.rounds, c.agent.as_str(), c.hold.is_some()), (0, "pf_main/m", true));
        // its limit ends first: the round goes to it, and to no other agent
        follow_usage(&app, &pfile, t0 + 60).await;
        wait_board(&b, "the fallback runs the card", || b.cards().iter().any(|c| c.agent == "pf_fb/m" && c.column == Column::Running) && b.term(&id).is_some_and(|t| t.exit_code().is_none())).await;
        let c = b.cards().remove(0);
        assert_eq!((c.rounds, c.hold.is_none()), (1, true));
        assert!(c.note.as_deref().is_some_and(|n| n.starts_with("Round 1 went to pf_fb/m")), "{:?}", c.note);
        let brief = c.brief.unwrap_or_default();
        assert!(brief.starts_with("Do work") && brief.contains("nope") && brief.contains("Round 1 of 3"), "{brief}");
        let recs = crate::record::list(&crate::record::file_of(&app.board.path));
        let proj = r.file_name().unwrap().to_str().unwrap();
        let round_where = format!("round {id}");
        let round_rec = recs.iter().find(|r| r["kind"] == "round").expect("round record");
        assert_eq!(
            (round_rec["where"].as_str(), round_rec["agent"].as_str(), round_rec["model"].as_str(), round_rec["project"].as_str(), round_rec["state"].as_str(), round_rec["text"].as_str()),
            (Some(round_where.as_str()), Some("pf_fb"), Some("m"), Some(proj), Some("sent"), Some(brief.as_str()))
        );
        b.stop_all().await;
        let _ = fs::remove_dir_all(r);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_paused_round_at_the_limit_sets_a_note_and_starts_no_fallback() {
        let t0 = crate::usage::now();
        crate::usage::WATCH.note_hit("pfl_main", crate::usage::Reset::In(600), t0);
        let agents = [("pfl_main", None), ("pfl_fb", None)];
        let (r, pfile, app, b, _id, _t) = paused_round("usage-fallback-limit", "pfl_main/m", "pfl_fb/m", &agents).await;
        b.edit(|cards| {
            cards[0].rounds = ROUND_LIMIT;
            cards[0].check = Some(CheckResult {
                ok: false,
                stopped: false,
                timed_out: false,
                exit: Some(1),
                ran_at: 1,
                duration_ms: 10,
                command: "echo nope; exit 1".into(),
                output: "nope".into(),
                after_round: ROUND_LIMIT,
                commit: None,
            });
            cards[0].hold = Some(Hold { round: true, until: Some(t0 + 600) });
            cards[0].note = Some("Round paused: limit hit. pfl_fb/m takes it when its usage allows.".into());
        });
        follow_usage(&app, &pfile, t0 + 10).await;
        let c = b.cards().remove(0);
        assert_eq!(c.agent, "pfl_main/m", "no fallback started");
        assert_eq!(c.hold, None, "hold cleared");
        assert_eq!(c.rounds, ROUND_LIMIT);
        assert_ne!(c.column, Column::Running);
        assert_eq!(c.note.as_deref(), Some("Round limit reached: the fallback builder cannot take another round. A person should look."));
        b.stop_all().await;
        let _ = fs::remove_dir_all(r);
    }

    #[test]
    fn with_mode_places_flags_right_after_program_and_keeps_task_last() {
        let v = |s: &[&str]| s.iter().map(|x| (*x).to_string()).collect::<Vec<_>>();
        for (bin, mode, want) in [
            ("claude", Some("plan"), vec!["claude", "--permission-mode", "plan", "--add-dir", "/tmp/files", "--settings", "{}", "fix bug"]),
            ("claude", Some("build"), vec!["claude", "--permission-mode", "acceptEdits", "--add-dir", "/tmp/files", "--settings", "{}", "fix bug"]),
            ("claude", Some("review"), vec!["claude", "--permission-mode", "plan", "--add-dir", "/tmp/files", "--settings", "{}", "fix bug"]),
            ("codex", Some("plan"), vec!["codex", "--sandbox", "read-only", "fix bug"]),
            ("codex", Some("build"), vec!["codex", "--sandbox", "workspace-write", "--ask-for-approval", "on-request", "fix bug"]),
            ("codex", Some("review"), vec!["codex", "--sandbox", "read-only", "fix bug"]),
            ("gemini", Some("plan"), vec!["gemini", "--approval-mode", "plan", "fix bug"]),
            ("gemini", Some("build"), vec!["gemini", "--approval-mode", "auto_edit", "fix bug"]),
            ("gemini", Some("review"), vec!["gemini", "--approval-mode", "plan", "fix bug"]),
            ("agy", Some("plan"), vec!["agy", "--mode", "plan", "-i", "fix bug"]),
            ("agy", Some("build"), vec!["agy", "--mode", "accept-edits", "-i", "fix bug"]),
            ("agy", Some("review"), vec!["agy", "--mode", "plan", "-i", "fix bug"]),
            ("pi", Some("plan"), vec!["pi", "--tools", "read,grep,find,ls", "fix bug"]),
            ("pi", Some("build"), vec!["pi", "fix bug"]),
            ("pi", Some("review"), vec!["pi", "--tools", "read,grep,find,ls", "fix bug"]),
            ("claude", None, vec!["claude", "--add-dir", "/tmp/files", "--settings", "{}", "fix bug"]),
            ("hermes", Some("plan"), vec!["hermes", "chat", "-q", "fix bug"]),
        ] {
            let mut cmd = match bin {
                "claude" => v(&["claude", "--add-dir", "/tmp/files", "--settings", "{}", "fix bug"]),
                "agy" => v(&["agy", "-i", "fix bug"]),
                "hermes" => v(&["hermes", "chat", "-q", "fix bug"]),
                _ => v(&[bin, "fix bug"]),
            };
            with_mode(&mut cmd, bin, mode);
            assert_eq!(cmd, want, "{bin} {mode:?}");
            assert_eq!(cmd.last().map(String::as_str), Some("fix bug"));
        }
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn new_card_validates_and_stores_working_mode() {
        let dir = agent::tests::tmp("working-mode");
        let pfile = dir.join("projects.json");
        fs::write(&pfile, "{}").unwrap();
        let cfg_path = dir.join("agents.json");
        fs::write(
            &cfg_path,
            json!({"agents": [
                {"name": "claude_stub", "command": ["true"], "interactive": ["claude"], "models": [{"name": "m"}]},
                {"name": "hermes_stub", "command": ["true"], "interactive": ["hermes"], "models": [{"name": "m"}]},
                {"name": "opencode_stub", "command": ["true"], "interactive": ["opencode"], "models": [{"name": "m"}]},
                {"name": "qwen_stub", "command": ["true"], "interactive": ["qwen"], "models": [{"name": "m"}]}
            ]})
            .to_string(),
        )
        .unwrap();

        let board = Arc::new(Board::load(dir.join("board.json"), "127.0.0.1:1"));
        let app = Arc::new(App {
            graph: serde_json::from_str(crate::DEFAULT_GRAPH).unwrap(),
            brain: crate::Brain::Dry(Duration::ZERO),
            run: Default::default(),
            files: agent::Files { config: cfg_path, log: dir.join("calls.jsonl") },
            usage: Default::default(),
            board: board.clone(),
            phone: Default::default(),
        });

        // valid mode is trimmed and stored on the card and in JSON
        let req = NewReq { task: "Plan work".into(), agent: "claude_stub/m".into(), folder: None, session: false, model: None, profile: None, from: None, mode: Some(" plan ".into()) };
        let res = new_card_with(app.clone(), req, &pfile).await;
        assert_eq!(res.status(), StatusCode::OK);
        let body = resp_json(res).await;
        assert_eq!(body["mode"].as_str(), Some("plan"));
        assert_eq!(board.cards()[0].mode.as_deref(), Some("plan"));

        // unknown mode is refused with 400
        let req_bad = NewReq { task: "Bad mode".into(), agent: "claude_stub/m".into(), folder: None, session: false, model: None, profile: None, from: None, mode: Some("yolo".into()) };
        let res_bad = new_card_with(app.clone(), req_bad, &pfile).await;
        assert_eq!(res_bad.status(), StatusCode::BAD_REQUEST);
        assert_eq!(resp_json(res_bad).await["error"].as_str(), Some("The mode must be plan, build or review."));

        // agents without start modes return 400 with their plain line
        for (agent_key, want_err) in [
            ("hermes_stub/m", "Hermes has no start mode. Inside the session /plan writes a plan."),
            ("opencode_stub/m", "opencode has no start mode. Inside the session Shift+Tab switches its agent."),
            ("qwen_stub/m", "hi.ai has not checked a start mode for Qwen Code."),
        ] {
            let req_none = NewReq { task: "No mode".into(), agent: agent_key.into(), folder: None, session: false, model: None, profile: None, from: None, mode: Some("plan".into()) };
            let res_none = new_card_with(app.clone(), req_none, &pfile).await;
            assert_eq!(res_none.status(), StatusCode::BAD_REQUEST, "{agent_key}");
            assert_eq!(resp_json(res_none).await["error"].as_str(), Some(want_err));
        }

        let _ = fs::remove_dir_all(dir);
    }

    /// the review batch of 16 Nov (Jo's own words): wording and controls that must not come back
    fn web_text(name: &str) -> String {
        fs::read_to_string(FsPath::new(env!("CARGO_MANIFEST_DIR")).join(name)).unwrap()
    }

    #[test]
    fn pages_never_again_say_as_usual_your_turn_or_review_in_another_agent() {
        for f in ["web/guide.js", "web/idea.html", "web/board.html", "web/menu.html", "web/turn.html", "web/lines.json", "docs/USING.md"] {
            let t = web_text(f);
            for bad in ["as usual", "Your turn", "your turn", "Review in another agent", "Still in the terminal itself"] {
                assert!(!t.contains(bad), "{f} says {bad} again");
            }
        }
        assert!(web_text("web/menu.html").contains(">Open tasks</a>"));
        assert!(web_text("web/idea.html").contains("'idea.review.btn', 'Review session'") && (web_text("web/board.html") + &web_text("web/deck.json")).contains("act('Review session'"));
    }

    #[test]
    fn nothing_claims_four_terminals_in_parallel() {
        for f in ["README.md", "tools/releases-readme.md", "docs/USING.md", "web/idea.html", "web/board.html", "web/index.html"] {
            let t = web_text(f).to_lowercase();
            for bad in ["up to four", "up to 4 ", "four ai agents", "four terminals", "4 terminals"] {
                assert!(!t.contains(bad), "{f} claims {bad}");
            }
        }
    }

    #[test]
    fn cockpit_terminal_has_no_close_button_and_every_tab_has_an_x_that_can_move() {
        let idea = web_text("web/idea.html");
        assert!(!idea.contains("h('button', '', 'Close')"), "the pane head has a Close button again");
        for need in ["'tabx'", "deckT('idea.close.tab', 'Close') + ' ' + label(c)", "hiaiTermClose(c.id", "draggable = true", "w.ondrop", "e.altKey", "'ArrowLeft'", "'hi.ai.ws.order'", "keep[0]"] {
            assert!(idea.contains(need), "idea.html lacks {need}");
        }
    }

    #[test]
    fn every_speak_button_is_a_microphone_icon_and_the_graph_prompt_has_one() {
        for f in ["web/idea.html", "web/board.html"] {
            assert!(!web_text(f).contains(">Speak</button>"), "{f} has a text Speak button");
        }
        let voice = web_text("web/voice.js");
        assert!(voice.contains("MIC_ICON") && voice.contains("'Speak'") && !voice.contains("b.textContent = recording"));
        let home = web_text("web/index.html");
        assert!(home.contains("id=\"speak\"") && home.contains("hiVoice(document.getElementById('speak'), document.getElementById('task-in')"));
    }

    #[test]
    fn cockpit_lists_the_open_tasks_above_its_terminals() {
        let idea = web_text("web/idea.html");
        assert!(idea.contains("id=\"otasks\"") && idea.contains("fetch('/turn.json')") && idea.contains("a.href = it.href"));
        assert!(idea.find("id=\"otasks\"").unwrap() < idea.find("aria-label=\"Terminals\"").unwrap());
    }

    #[test]
    fn idea_and_board_pages_have_modes_and_idea_box_ui() {
        let web = FsPath::new(env!("CARGO_MANIFEST_DIR")).join("web");
        let idea = fs::read_to_string(web.join("idea.html")).unwrap();
        let board = board_src(&web);
        for need in [
            "start as",
            "Standard",
            "reads and plans, changes nothing",
            "may edit files; asks before other risky actions",
            "read only, for checking someone",
            "Write or speak",
            "URLSearchParams(location.search).get('term')",
        ] {
            assert!(idea.contains(need), "idea.html lacks {need}");
        }
        for need in [
            "Start as",
            "Standard",
            "reads and plans, changes nothing",
            "may edit files; asks before other risky actions",
            "read only, for checking someone",
            "modechip",
            "'board.mode.word'",
            "Write or speak",
            "/idea?term=",
        ] {
            assert!(board.contains(need), "board.html lacks {need}");
        }
        for page in [&idea, &board] {
            for bad in ["confirm(", "alert(", "prompt("] {
                assert!(!page.contains(bad), "page must not call {bad}");
            }
        }
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn cancel_hold_clears_only_a_non_round_hold_and_its_not_started_note() {
        let dir = agent::tests::tmp("cancel-hold");
        let b = Arc::new(Board::load(dir.join("board.json"), "127.0.0.1:1"));
        let c1 = b.add("Held start", "claude/sonnet", None, false);
        let c2 = b.add("Paused round", "claude/sonnet", None, false);
        let c3 = b.add("Plain card", "claude/sonnet", None, false);
        b.edit(|cards| {
            cards[0].column = Column::ContextReady;
            cards[0].hold = Some(Hold { round: false, until: Some(9999) });
            cards[0].note = Some("Not started: STOP. It starts by itself then.".into());
            cards[1].column = Column::Running;
            cards[1].hold = Some(Hold { round: true, until: Some(9999) });
            cards[1].note = Some("Round paused: STOP.".into());
        });
        let app = test_app(b.clone());

        assert_eq!(cancel_hold(State(app.clone()), Path("missing".into())).await.status(), StatusCode::NOT_FOUND);
        assert_eq!(cancel_hold(State(app.clone()), Path(c3.id.clone())).await.status(), StatusCode::CONFLICT);
        let round_res = cancel_hold(State(app.clone()), Path(c2.id.clone())).await;
        assert_eq!(round_res.status(), StatusCode::CONFLICT);
        assert!(resp_json(round_res).await["error"].as_str().is_some_and(|e| !e.is_empty()));

        assert_eq!(cancel_hold(State(app.clone()), Path(c1.id.clone())).await.status(), StatusCode::NO_CONTENT);
        let reloaded = Board::load(dir.join("board.json"), "127.0.0.1:1");
        let cards = reloaded.cards();
        assert_eq!((cards[0].column, cards[0].hold.clone(), cards[0].note.as_deref()), (Column::ContextReady, None, None));
        assert_eq!((cards[1].hold.is_some(), cards[1].note.as_deref()), (true, Some("Round paused: STOP.")));

        // a note that did not start with "Not started" stays when the hold is cancelled
        b.edit(|cards| {
            cards[0].hold = Some(Hold { round: false, until: None });
            cards[0].note = Some("Keep this note.".into());
        });
        assert_eq!(cancel_hold(State(app), Path(c1.id)).await.status(), StatusCode::NO_CONTENT);
        let k = b.cards().into_iter().next().unwrap();
        assert_eq!((k.hold, k.note.as_deref()), (None, Some("Keep this note.")));

        let board_html = fs::read_to_string(FsPath::new(env!("CARGO_MANIFEST_DIR")).join("web/board.html")).unwrap();
        for need in ["Cancel the held start", "/cancel-hold", "c.hold && !c.hold.round"] {
            assert!(board_html.contains(need), "board.html lacks {need}");
        }
        let _ = fs::remove_dir_all(dir);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn send_and_sent_record_cockpit_send_and_sent_pastes_nothing() {
        let dir = agent::tests::tmp("send-record");
        let work_dir = dir.join("my-app");
        fs::create_dir_all(&work_dir).unwrap();
        let b = Arc::new(Board::load(dir.join("board.json"), "127.0.0.1:1"));
        let card = b.add("Do work", "claude/sonnet", Some(work_dir.display().to_string()), false);
        let t = Term::spawn(&["cat".into()], Some(&work_dir.display().to_string()), 4096, |_| {}).unwrap();
        b.put_term(&card.id, t.clone());
        let app = test_app(b.clone());

        assert_eq!(sent(State(app.clone()), Path(card.id.clone()), Json(SendReq { text: "   ".into() })).await.status(), StatusCode::BAD_REQUEST);
        assert_eq!(sent(State(app.clone()), Path(card.id.clone()), Json(SendReq { text: "x".repeat(MAX_TASK_CHARS + 1) })).await.status(), StatusCode::BAD_REQUEST);
        assert_eq!(sent(State(app.clone()), Path("missing".into()), Json(SendReq { text: "hi".into() })).await.status(), StatusCode::NOT_FOUND);

        // sent records without pasting into the terminal
        assert_eq!(sent(State(app.clone()), Path(card.id.clone()), Json(SendReq { text: "from bar".into() })).await.status(), StatusCode::NO_CONTENT);
        tokio::time::sleep(Duration::from_millis(80)).await;
        assert!(plain(&t.attach().0).is_empty(), "sent must paste nothing");

        // send pastes into the terminal and also writes a cockpit send record
        assert_eq!(send(State(app.clone()), Path(card.id.clone()), Json(SendReq { text: "go on".into() })).await.status(), StatusCode::NO_CONTENT);
        wait_for("cat echoed the send", || plain(&t.attach().0).contains("go on")).await;

        let recs = crate::record::list(&crate::record::file_of(&app.board.path));
        assert_eq!(recs.len(), 2);
        let send_where = format!("send {}", card.id);
        let folder = work_dir.display().to_string();
        assert_eq!(
            (
                recs[0]["kind"].as_str(),
                recs[0]["where"].as_str(),
                recs[0]["agent"].as_str(),
                recs[0]["model"].as_str(),
                recs[0]["project"].as_str(),
                recs[0]["folder"].as_str(),
                recs[0]["state"].as_str(),
                recs[0]["text"].as_str(),
            ),
            (Some("cockpit send"), Some(send_where.as_str()), Some("claude"), Some("sonnet"), Some("my-app"), Some(folder.as_str()), Some("sent"), Some("go on"))
        );
        assert_eq!(
            (
                recs[1]["kind"].as_str(),
                recs[1]["where"].as_str(),
                recs[1]["agent"].as_str(),
                recs[1]["model"].as_str(),
                recs[1]["project"].as_str(),
                recs[1]["folder"].as_str(),
                recs[1]["state"].as_str(),
                recs[1]["text"].as_str(),
            ),
            (Some("cockpit send"), Some(send_where.as_str()), Some("claude"), Some("sonnet"), Some("my-app"), Some(folder.as_str()), Some("sent"), Some("from bar"))
        );

        let board_html = fs::read_to_string(FsPath::new(env!("CARGO_MANIFEST_DIR")).join("web/board.html")).unwrap();
        assert!(board_html.contains("'/board/' + open + '/sent'") && board_html.contains("t.trim()"), "board.html reply onsubmit must fire /sent");

        t.stop().await;
        let _ = fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn save_task_validates_survives_reload_and_refuses_non_editable_cards() {
        let dir = agent::tests::tmp("task-save");
        let bfile = dir.join("board.json");
        let board = Arc::new(Board::load(bfile.clone(), "127.0.0.1:1"));
        let c_backlog = board.add("Original task", "shell/default", None, false);
        let c_ready = board.add("Ready task", "shell/default", None, false);
        let c_run = board.add("Running task", "shell/default", None, false);
        let c_rev = board.add("Review task", "shell/default", None, false);
        let c_done = board.add("Done task", "shell/default", None, false);
        let c_sess = board.add("", "shell/default", None, true);
        board.edit(|cs| {
            cs[0].brief = Some("Keep this brief.".into());
            cs[0].note = Some("Keep this note.".into());
            cs[1].column = Column::ContextReady;
            cs[2].column = Column::Running;
            cs[3].column = Column::Review;
            cs[4].column = Column::Done;
        });
        let app = test_app(board.clone());

        // empty, whitespace-only, control-only and too long get 400
        for bad in ["", "   \n\t ", "\x1b\0\x03", &"x".repeat(MAX_TASK_CHARS + 1)] {
            let r = save_task(State(app.clone()), Path(c_backlog.id.clone()), Json(BriefReq { text: bad.into() })).await;
            assert_eq!(r.status(), StatusCode::BAD_REQUEST, "save_task should reject {bad:?}");
        }
        assert_eq!(save_task(State(app.clone()), Path("missing".into()), Json(BriefReq { text: "x".into() })).await.status(), StatusCode::NOT_FOUND);

        // Backlog and ContextReady succeed, clean control characters, preserve brief/note, survive reload
        let r = save_task(State(app.clone()), Path(c_backlog.id.clone()), Json(BriefReq { text: "  Fix\x00 the\x1b bug\nwith tests  \r".into() })).await;
        assert_eq!(r.status(), StatusCode::NO_CONTENT);
        assert_eq!(save_task(State(app.clone()), Path(c_ready.id.clone()), Json(BriefReq { text: "Updated ready task".into() })).await.status(), StatusCode::NO_CONTENT);

        let reloaded = Board::load(bfile, "127.0.0.1:1");
        let cards = reloaded.cards();
        assert_eq!(cards[0].task, "Fix the bug\nwith tests");
        assert_eq!(cards[0].brief.as_deref(), Some("Keep this brief."));
        assert_eq!(cards[0].note.as_deref(), Some("Keep this note."));
        assert_eq!(cards[1].task, "Updated ready task");

        for bad_id in [&c_run.id, &c_rev.id, &c_done.id, &c_sess.id] {
            let r = save_task(State(app.clone()), Path(bad_id.clone()), Json(BriefReq { text: "Nope".into() })).await;
            assert_eq!(r.status(), StatusCode::CONFLICT, "save_task on {bad_id}");
        }

        let _ = fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn save_task_requires_write_guard_and_cookie() {
        let dir = agent::tests::tmp("task-guard");

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap().to_string();
        let routed_board = Arc::new(Board::load(dir.join("routed-board.json"), &addr));
        let rid = routed_board.add("Original", "shell/default", None, false).id;
        let router = crate::gated(crate::routes(test_app(routed_board.clone())), &addr);
        tokio::spawn(async move { axum::serve(listener, router).await });

        let base = format!("http://{addr}");
        let client = reqwest::Client::builder().no_proxy().build().unwrap();
        let page_res = client.get(format!("{base}/board")).send().await.unwrap();
        let cookie = page_res.headers()[header::SET_COOKIE].to_str().unwrap().split(';').next().unwrap().to_string();

        let path = format!("/board/{rid}/task");
        let no_cookie = client.post(format!("{base}{path}")).header(header::ORIGIN, &base).header(header::CONTENT_TYPE, "application/json").body(r#"{"text":"Changed"}"#).send().await.unwrap();
        assert_eq!(no_cookie.status(), reqwest::StatusCode::FORBIDDEN);

        let foreign_origin = client
            .post(format!("{base}{path}"))
            .header(header::COOKIE, &cookie)
            .header(header::ORIGIN, "http://evil.example")
            .header(header::CONTENT_TYPE, "application/json")
            .body(r#"{"text":"Changed"}"#)
            .send()
            .await
            .unwrap();
        assert_eq!(foreign_origin.status(), reqwest::StatusCode::FORBIDDEN);

        let ok = client
            .post(format!("{base}{path}"))
            .header(header::COOKIE, &cookie)
            .header(header::ORIGIN, &base)
            .header(header::CONTENT_TYPE, "application/json")
            .body(r#"{"text":"Changed"}"#)
            .send()
            .await
            .unwrap();
        assert_eq!(ok.status(), reqwest::StatusCode::NO_CONTENT);
        assert_eq!(routed_board.cards()[0].task, "Changed");

        let _ = fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn tasks_reads_and_sorts_claude_steps_skips_bad_files_and_marks_other_agents() {
        let dir = agent::tests::tmp("tasks-json");
        let proj_a = dir.join("proj-a");
        let proj_b = dir.join("proj-b");
        let claude_home = dir.join("claude-home");
        let user_home = dir.join("user-home");
        fs::create_dir_all(&proj_a).unwrap();
        fs::create_dir_all(&proj_b).unwrap();

        let cfg_path = dir.join("agents.json");
        fs::write(
            &cfg_path,
            json!({"agents": [
                {"name": "claude", "command": ["claude", "-p"], "interactive": ["claude"], "models": [{"name": "sonnet"}]},
                {"name": "hermes", "command": ["hermes"], "interactive": ["hermes"], "models": [{"name": "default"}]}
            ]})
            .to_string(),
        )
        .unwrap();

        let pfile = dir.join("projects.json");
        let mut store = projects::Store::default();
        projects::add(&mut store, "Alpha", &proj_a.display().to_string(), "").unwrap();
        projects::add(&mut store, "Beta", &proj_b.display().to_string(), "").unwrap();
        store.current = Some("alpha".into());
        fs::write(&pfile, serde_json::to_vec_pretty(&store).unwrap()).unwrap();

        let sid = "abc-123-def";
        let tdir = claude_home.join("tasks").join(sid);
        fs::create_dir_all(&tdir).unwrap();
        let long_subj = "s".repeat(350);
        fs::write(tdir.join("10.json"), json!({"id": "10", "subject": long_subj, "description": "d", "activeForm": "a", "status": "pending", "blocks": [], "blockedBy": []}).to_string()).unwrap();
        fs::write(tdir.join("2.json"), json!({"id": "2", "subject": "Second", "status": "in_progress"}).to_string()).unwrap();
        fs::write(tdir.join("1.json"), json!({"id": "1", "subject": "First", "status": "completed"}).to_string()).unwrap();
        fs::write(tdir.join("broken.json"), "{not json").unwrap();
        fs::write(tdir.join("missing.json"), json!({"id": "99"}).to_string()).unwrap();
        fs::write(tdir.join(".lock"), "lock").unwrap();

        // bad session id dir must never be read even if files exist there
        let bad_dir = claude_home.join("tasks").join("bad_id");
        fs::create_dir_all(&bad_dir).unwrap();
        fs::write(bad_dir.join("1.json"), json!({"id": "1", "subject": "Secret", "status": "pending"}).to_string()).unwrap();

        let board = Arc::new(Board::load(dir.join("board.json"), "127.0.0.1:1"));
        let pa = Some(proj_a.display().to_string());
        let pb = Some(proj_b.display().to_string());
        let c_backlog = board.add("Backlog task", "claude/sonnet", pa.clone(), false);
        let c_ready = board.add("Ready task", "claude/sonnet", pa.clone(), false);
        let c_run_steps = board.add("Running with steps", "claude/sonnet", pa.clone(), false);
        let c_done_none = board.add("Done no session", "claude/sonnet", pa.clone(), false);
        let c_bad_sid = board.add("Bad session id", "claude/sonnet", pa.clone(), false);
        let c_hermes = board.add("Hermes card", "hermes/default", pa.clone(), false);
        let _c_other_proj = board.add("Beta task", "claude/sonnet", pb, false);
        let _c_test = board.add_test("t1", "Test task", "claude/sonnet", &proj_a.display().to_string(), None, "HEAD");
        board.edit(|cs| {
            cs.iter_mut().find(|c| c.id == c_ready.id).unwrap().column = Column::ContextReady;
            let r = cs.iter_mut().find(|c| c.id == c_run_steps.id).unwrap();
            r.column = Column::Running;
            r.transcript = Some(format!("/tmp/projects/-x/{sid}.jsonl"));
            let d = cs.iter_mut().find(|c| c.id == c_done_none.id).unwrap();
            d.column = Column::Done;
            let b = cs.iter_mut().find(|c| c.id == c_bad_sid.id).unwrap();
            b.column = Column::Review;
            b.transcript = Some("/tmp/projects/-x/bad_id.jsonl".into());
            cs.iter_mut().find(|c| c.id == c_hermes.id).unwrap().column = Column::Running;
        });

        let app = Arc::new(App {
            graph: serde_json::from_str(crate::DEFAULT_GRAPH).unwrap(),
            brain: crate::Brain::Dry(Duration::ZERO),
            run: Default::default(),
            files: agent::Files { config: cfg_path, log: dir.join("calls.jsonl") },
            usage: Default::default(),
            board,
            phone: Default::default(),
        });

        let res = tasks_with(&app, &pfile, &claude_home, &user_home).await;
        assert_eq!(res.status(), StatusCode::OK);
        let body: Value = serde_json::from_slice(&axum::body::to_bytes(res.into_body(), 1 << 20).await.unwrap()).unwrap();
        let rows = body["tasks"].as_array().unwrap();
        assert_eq!(rows.len(), 6, "only alpha non-test cards are included: {rows:?}");
        assert!(!rows.iter().any(|r| r["task"] == "Beta task" || r["task"] == "Test task"));

        let by_id = |id: &str| rows.iter().find(|r| r["id"] == id).unwrap().clone();
        let rb = by_id(&c_backlog.id);
        assert_eq!(rb["column"], "backlog");
        assert_eq!(rb["done"], false);
        assert!(rb.get("steps").is_none() && rb.get("steps_none").is_none());

        let rr = by_id(&c_ready.id);
        assert_eq!(rr["column"], "context_ready");
        assert_eq!(rr["done"], false);
        assert!(rr.get("steps").is_none() && rr.get("steps_none").is_none());

        let rs = by_id(&c_run_steps.id);
        assert_eq!(rs["done"], false);
        assert!(rs.get("steps_none").is_none());
        let steps = rs["steps"].as_array().unwrap();
        assert_eq!(steps.len(), 3);
        assert_eq!((steps[0]["id"].as_str(), steps[0]["status"].as_str()), (Some("1"), Some("completed")));
        assert_eq!((steps[1]["id"].as_str(), steps[1]["status"].as_str()), (Some("2"), Some("in_progress")));
        assert_eq!(steps[2]["id"].as_str(), Some("10"));
        assert_eq!(steps[2]["subject"].as_str().unwrap().chars().count(), 300);

        let rd = by_id(&c_done_none.id);
        assert_eq!(rd["done"], true);
        assert_eq!(rd["steps_none"], "This card has no session yet.");
        assert!(rd.get("steps").is_none());

        let rbad = by_id(&c_bad_sid.id);
        assert_eq!(rbad["steps"].as_array().unwrap().len(), 0);

        let rhermes = by_id(&c_hermes.id);
        assert_eq!(rhermes["steps_none"], "hi.ai cannot read the task list of Hermes Agent yet.");

        // cap at 200 steps after numeric sort
        let many_sid = "many-205";
        let many_dir = claude_home.join("tasks").join(many_sid);
        fs::create_dir_all(&many_dir).unwrap();
        for i in 1..=210 {
            fs::write(many_dir.join(format!("{i}.json")), json!({"id": i.to_string(), "subject": format!("Step {i}"), "status": "pending"}).to_string()).unwrap();
        }
        app.board.edit(|cs| {
            cs.iter_mut().find(|c| c.id == c_run_steps.id).unwrap().transcript = Some(format!("/tmp/{many_sid}.jsonl"));
        });
        let res2 = tasks_with(&app, &pfile, &claude_home, &user_home).await;
        let body2: Value = serde_json::from_slice(&axum::body::to_bytes(res2.into_body(), 1 << 20).await.unwrap()).unwrap();
        let many_steps = body2["tasks"].as_array().unwrap().iter().find(|r| r["id"] == c_run_steps.id).unwrap()["steps"].as_array().unwrap();
        assert_eq!(many_steps.len(), 200);
        assert_eq!(many_steps[0]["id"], "1");
        assert_eq!(many_steps[199]["id"], "200");

        let _ = fs::remove_dir_all(dir);
    }

    fn write_file_at(path: &FsPath, text: &str, mtime: SystemTime) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
        fs::File::options().write(true).open(path).unwrap().set_modified(mtime).unwrap();
    }

    #[test]
    fn codex_steps_reads_latest_plan_and_skips_bad_or_unmatched_files() {
        let dir = agent::tests::tmp("codex-steps");
        let home = dir.join("home");
        let folder = "/tmp/repo-alpha";
        let created = 1_760_000_000i64;
        let at = |delta: i64| UNIX_EPOCH + Duration::from_secs(u64::try_from(created + delta).unwrap());

        // no file yet
        assert_eq!(session_steps_result(read_codex_steps(folder, created, &home)), (None, Some("No session file was found for this card yet.".into())));

        let sessions = home.join(".codex/sessions");
        // evil.jsonl ignored (name does not start with rollout-)
        write_file_at(&sessions.join("2026/11/15/evil.jsonl"), &json!({"payload": {"cwd": folder}}).to_string(), at(50));
        // wrong depth ignored (only 3 levels: YYYY/MM/DD)
        write_file_at(&sessions.join("2026/11/rollout-shallow.jsonl"), &json!({"payload": {"cwd": folder}}).to_string(), at(50));
        write_file_at(&sessions.join("2026/11/15/sub/rollout-deep.jsonl"), &json!({"payload": {"cwd": folder}}).to_string(), at(50));
        // older than created - 60 ignored
        write_file_at(
            &sessions.join("2026/11/14/rollout-old.jsonl"),
            &format!(
                "{}\n{}",
                json!({"payload": {"cwd": folder}}),
                json!({"payload": {"type": "function_call", "name": "update_plan", "arguments": {"plan": [{"step": "Old", "status": "pending"}]}}})
            ),
            at(-120),
        );
        // newer file for another cwd ignored
        write_file_at(
            &sessions.join("2026/11/15/rollout-other.jsonl"),
            &format!(
                "{}\n{}",
                json!({"payload": {"cwd": "/tmp/repo-beta"}}),
                json!({"payload": {"type": "function_call", "name": "update_plan", "arguments": {"plan": [{"step": "Wrong repo", "status": "pending"}]}}})
            ),
            at(40),
        );
        // matching cwd without plan gives second sentence
        let match_file = sessions.join("2026/11/15/rollout-noplan.jsonl");
        write_file_at(&match_file, &format!("{}\n", json!({"payload": {"cwd": format!("{folder}/")}})), at(10));
        assert_eq!(session_steps_result(read_codex_steps(folder, created, &home)), (None, Some("This session has no task list yet.".into())));

        // matching file with broken lines, earlier plan, latest plan, and 300-char cut
        let long_step = "x".repeat(340);
        let args_str_1 = json!({"plan": [{"step": "Old step", "status": "pending"}]}).to_string();
        let args_str_2 = json!({"plan": [
            {"step": "First", "status": "completed"},
            {"step": long_step, "status": "in_progress"},
            {"step": "Third", "status": "pending"}
        ], "explanation": "updated"})
        .to_string();
        let body = [
            json!({"payload": {"cwd": format!("{folder}/")}}).to_string(),
            "{broken json line".to_string(),
            json!({"payload": {"type": "function_call", "name": "update_plan", "arguments": args_str_1}}).to_string(),
            json!({"payload": {"type": "function_call", "name": "update_plan", "arguments": "{not json"}}).to_string(),
            json!({"payload": {"type": "function_call", "name": "update_plan", "arguments": args_str_2}}).to_string(),
        ]
        .join("\n");
        write_file_at(&sessions.join("2026/11/15/rollout-latest.jsonl"), &body, at(20));

        let (steps, none) = session_steps_result(read_codex_steps(folder, created, &home));
        assert!(none.is_none());
        let steps = steps.unwrap();
        assert_eq!(steps.len(), 3);
        assert_eq!(steps[0], TaskStep { id: "1".into(), subject: "First".into(), status: "completed".into() });
        assert_eq!(steps[1].id, "2");
        assert_eq!(steps[1].subject.chars().count(), 300);
        assert_eq!(steps[1].status, "in_progress");
        assert_eq!(steps[2], TaskStep { id: "3".into(), subject: "Third".into(), status: "pending".into() });

        // object arguments and 200 step cap
        let many: Vec<Value> = (1..=210).map(|i| json!({"step": format!("Step {i}"), "status": "pending"})).collect();
        let cap_body = format!("{}\n{}", json!({"payload": {"cwd": folder}}), json!({"payload": {"type": "function_call", "name": "update_plan", "arguments": {"plan": many}}}));
        write_file_at(&sessions.join("2026/11/15/rollout-cap.jsonl"), &cap_body, at(30));
        let (capped, _) = session_steps_result(read_codex_steps(folder, created, &home));
        let capped = capped.unwrap();
        assert_eq!(capped.len(), 200);
        assert_eq!(capped[0].id, "1");
        assert_eq!(capped[199].id, "200");

        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn gemini_steps_reads_json_and_jsonl_todos_and_caps_at_200() {
        let dir = agent::tests::tmp("gemini-steps");
        let home = dir.join("home");
        let folder = "/tmp/repo-gamma";
        let created = 1_760_000_000i64;
        let at = |delta: i64| UNIX_EPOCH + Duration::from_secs(u64::try_from(created + delta).unwrap());

        assert_eq!(session_steps_result(read_gemini_steps(folder, created, &home)), (None, Some("No session file was found for this card yet.".into())));

        // mismatched .project_root ignored
        let other = home.join(".gemini/tmp/proj-other");
        fs::create_dir_all(other.join("chats")).unwrap();
        fs::write(other.join(".project_root"), "/tmp/repo-other\n").unwrap();
        write_file_at(
            &other.join("chats/session-other.json"),
            &json!({"messages": [{"toolCalls": [{"name": "write_todos", "args": {"todos": [{"description": "Wrong", "status": "pending"}]}}]}]}).to_string(),
            at(100),
        );
        assert_eq!(session_steps_result(read_gemini_steps(folder, created, &home)), (None, Some("No session file was found for this card yet.".into())));

        let proj = home.join(".gemini/tmp/proj-gamma");
        fs::create_dir_all(proj.join("chats")).unwrap();
        fs::write(proj.join(".project_root"), format!("{folder}/\n")).unwrap();

        // evil name, too-old file, and > 20 MB sparse file skipped
        write_file_at(
            &proj.join("chats/evil.json"),
            &json!({"messages": [{"toolCalls": [{"name": "write_todos", "args": {"todos": [{"description": "Evil", "status": "pending"}]}}]}]}).to_string(),
            at(90),
        );
        write_file_at(
            &proj.join("chats/session-old.json"),
            &json!({"messages": [{"toolCalls": [{"name": "write_todos", "args": {"todos": [{"description": "Old", "status": "pending"}]}}]}]}).to_string(),
            at(-120),
        );
        let big = proj.join("chats/session-huge.json");
        let f = fs::File::create(&big).unwrap();
        f.set_len(MAX_GEMINI_FILE_BYTES + 1).unwrap();
        f.set_modified(at(90)).unwrap();

        // file with no write_todos gives second sentence
        write_file_at(&proj.join("chats/session-empty.json"), &json!({"messages": [{"content": "hi"}]}).to_string(), at(5));
        assert_eq!(session_steps_result(read_gemini_steps(folder, created, &home)), (None, Some("This session has no task list yet.".into())));

        // .json file: latest write_todos wins and cancelled passes through
        let long_desc = "g".repeat(320);
        let chat_json = json!({"messages": [
            {"toolCalls": [{"name": "write_todos", "args": {"todos": [{"description": "Early", "status": "pending"}]}}]},
            {"toolCalls": [{"name": "read_file", "args": {"path": "a"}}]},
            {"toolCalls": [{"name": "write_todos", "args": {"todos": [
                {"description": "Done step", "status": "completed"},
                {"description": "Dropped step", "status": "cancelled"},
                {"description": long_desc, "status": "in_progress"}
            ]}}]}
        ]});
        write_file_at(&proj.join("chats/session-1.json"), &chat_json.to_string(), at(10));
        let (steps, none) = session_steps_result(read_gemini_steps(folder, created, &home));
        assert!(none.is_none());
        let steps = steps.unwrap();
        assert_eq!(steps.len(), 3);
        assert_eq!(steps[0], TaskStep { id: "1".into(), subject: "Done step".into(), status: "completed".into() });
        assert_eq!(steps[1], TaskStep { id: "2".into(), subject: "Dropped step".into(), status: "cancelled".into() });
        assert_eq!(steps[2].id, "3");
        assert_eq!(steps[2].subject.chars().count(), 300);
        assert_eq!(steps[2].status, "in_progress");

        // .jsonl file: broken line skipped, message as a line itself, latest wins
        let chat_jsonl = [
            json!({"messages": [{"toolCalls": [{"name": "write_todos", "args": {"todos": [{"description": "First", "status": "pending"}]}}]}]}).to_string(),
            "{broken".to_string(),
            json!({"toolCalls": [{"name": "write_todos", "args": {"todos": [
                {"description": "From jsonl", "status": "in_progress"},
                {"description": "Cancelled jsonl", "status": "cancelled"}
            ]}}]})
            .to_string(),
        ]
        .join("\n");
        write_file_at(&proj.join("chats/session-2.jsonl"), &chat_jsonl, at(20));
        let (jsteps, _) = session_steps_result(read_gemini_steps(folder, created, &home));
        let jsteps = jsteps.unwrap();
        assert_eq!(
            jsteps,
            vec![TaskStep { id: "1".into(), subject: "From jsonl".into(), status: "in_progress".into() }, TaskStep { id: "2".into(), subject: "Cancelled jsonl".into(), status: "cancelled".into() },]
        );

        // 200 step cap
        let many: Vec<Value> = (1..=205).map(|i| json!({"description": format!("Todo {i}"), "status": "pending"})).collect();
        write_file_at(&proj.join("chats/session-cap.json"), &json!({"messages": [{"toolCalls": [{"name": "write_todos", "args": {"todos": many}}]}]}).to_string(), at(30));
        let (capped, _) = session_steps_result(read_gemini_steps(folder, created, &home));
        let capped = capped.unwrap();
        assert_eq!(capped.len(), 200);
        assert_eq!(capped[0].id, "1");
        assert_eq!(capped[199].id, "200");

        let _ = fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn tasks_with_reads_codex_and_gemini_and_keeps_unsupported_agents() {
        let dir = agent::tests::tmp("tasks-codex-gemini");
        let proj = dir.join("proj");
        let wt = dir.join("wt");
        let claude_home = dir.join("claude-home");
        let home = dir.join("home");
        fs::create_dir_all(&proj).unwrap();
        fs::create_dir_all(&wt).unwrap();

        let cfg_path = dir.join("agents.json");
        fs::write(
            &cfg_path,
            json!({"agents": [
                {"name": "codex", "command": ["codex"], "interactive": ["codex"], "models": [{"name": "default"}]},
                {"name": "gemini", "command": ["gemini"], "interactive": ["gemini"], "models": [{"name": "default"}]},
                {"name": "hermes", "command": ["hermes"], "interactive": ["hermes"], "models": [{"name": "default"}]},
                {"name": "opencode", "command": ["opencode"], "interactive": ["opencode"], "models": [{"name": "default"}]},
                {"name": "agy", "command": ["agy"], "interactive": ["agy"], "models": [{"name": "default"}]},
                {"name": "pi", "command": ["pi"], "interactive": ["pi"], "models": [{"name": "default"}]}
            ]})
            .to_string(),
        )
        .unwrap();

        let pfile = dir.join("projects.json");
        let mut store = projects::Store::default();
        projects::add(&mut store, "Proj", &proj.display().to_string(), "").unwrap();
        store.current = Some("proj".into());
        fs::write(&pfile, serde_json::to_vec_pretty(&store).unwrap()).unwrap();

        let board = Arc::new(Board::load(dir.join("board.json"), "127.0.0.1:1"));
        let pf = Some(proj.display().to_string());
        let c_codex = board.add("Codex wt", "codex/default", pf.clone(), false);
        let c_gemini = board.add("Gemini", "gemini/default", pf.clone(), false);
        let c_hermes = board.add("Hermes", "hermes/default", pf.clone(), false);
        let c_opencode = board.add("OpenCode", "opencode/default", pf.clone(), false);
        let c_agy = board.add("Agy", "agy/default", pf.clone(), false);
        let c_pi = board.add("Pi", "pi/default", pf, false);
        board.edit(|cs| {
            for c in cs.iter_mut() {
                c.column = Column::Running;
            }
            cs.iter_mut().find(|c| c.id == c_codex.id).unwrap().worktree = Some(wt.display().to_string());
        });

        let mtime = UNIX_EPOCH + Duration::from_secs(u64::try_from(c_codex.created).unwrap_or(0) + 5);
        write_file_at(
            &home.join(".codex/sessions/2026/11/15/rollout-1.jsonl"),
            &format!(
                "{}\n{}",
                json!({"payload": {"cwd": wt.display().to_string()}}),
                json!({"payload": {"type": "function_call", "name": "update_plan", "arguments": json!({"plan": [{"step": "Patch", "status": "in_progress"}]}).to_string()}})
            ),
            mtime,
        );
        let gproj = home.join(".gemini/tmp/p1");
        fs::create_dir_all(gproj.join("chats")).unwrap();
        fs::write(gproj.join(".project_root"), format!("{}\n", proj.display())).unwrap();
        write_file_at(
            &gproj.join("chats/session-1.json"),
            &json!({"messages": [{"toolCalls": [{"name": "write_todos", "args": {"todos": [{"description": "Check", "status": "cancelled"}]}}]}]}).to_string(),
            mtime,
        );

        let app = Arc::new(App {
            graph: serde_json::from_str(crate::DEFAULT_GRAPH).unwrap(),
            brain: crate::Brain::Dry(Duration::ZERO),
            run: Default::default(),
            files: agent::Files { config: cfg_path, log: dir.join("calls.jsonl") },
            usage: Default::default(),
            board,
            phone: Default::default(),
        });

        let res = tasks_with(&app, &pfile, &claude_home, &home).await;
        assert_eq!(res.status(), StatusCode::OK);
        let body: Value = serde_json::from_slice(&axum::body::to_bytes(res.into_body(), 1 << 20).await.unwrap()).unwrap();
        let rows = body["tasks"].as_array().unwrap();
        let by_id = |id: &str| rows.iter().find(|r| r["id"] == id).unwrap().clone();

        assert_eq!(by_id(&c_codex.id)["steps"][0]["subject"], "Patch");
        assert_eq!(by_id(&c_gemini.id)["steps"][0]["status"], "cancelled");
        assert_eq!(by_id(&c_hermes.id)["steps_none"], "hi.ai cannot read the task list of Hermes Agent yet.");
        assert_eq!(by_id(&c_opencode.id)["steps_none"], "hi.ai cannot read the task list of OpenCode yet.");
        assert_eq!(by_id(&c_agy.id)["steps_none"], "hi.ai cannot read the task list of Antigravity CLI yet.");
        assert_eq!(by_id(&c_pi.id)["steps_none"], "hi.ai cannot read the task list of Pi yet.");

        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn board_page_has_tasks_view() {
        let web = FsPath::new(env!("CARGO_MANIFEST_DIR")).join("web");
        let board = board_src(&web);
        for need in [
            ">Board<",
            ">Tasks<",
            "Edit task",
            "Remove card",
            "'Remove'",
            "'Edit'",
            "'Save'",
            "'Cancel'",
            "/board/tasks.json",
            "/task'",
            "/send'",
            "/delete'",
            "hiaiAsk(",
            "Do not do this step any more: ",
            "Change this step on your task list. It was: ",
            "Sent to the session.",
            "Changes reach a running session as one message.",
            "STEP_STATUS[s.status] || s.status",
            "'Done'",
            "'Pending'",
        ] {
            assert!(board.contains(need), "board.html lacks {need}");
        }
        for bad in ["confirm(", "alert(", "prompt("] {
            assert!(!board.contains(bad), "board.html must not call {bad}");
        }
        let has_hex = board.as_bytes().windows(4).any(|w| w[0] == b'#' && w[1..].iter().all(u8::is_ascii_hexdigit));
        assert!(!has_hex, "board.html must use CSS variables from ui.css, not hex colours");
        let guide = fs::read_to_string(web.join("guide.js")).unwrap();
        assert!(guide.contains("Switch to Tasks"), "guide.js should describe the Tasks view under /board");
    }
}
