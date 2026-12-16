//! The record of requests (S94): every request that hi.ai sends to an agent or a model, one record each, kept in
//! requests.jsonl next to the call log in the person's own state folder. A record says what was sent (text and
//! where), to which agent and model, its state (waiting, running, sent, done, failed), the seconds it took, the
//! tokens when the agent told them (unknown stays null, never zero) and the error when it failed.
//! A record is a line when it begins and a short line for each change; reading folds the lines by id.
//! Text goes through the same leak rules as a check's output: lines with a key or a private word are dropped.

use serde_json::{json, Map, Value};
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
    sync::OnceLock,
    time::{Instant, SystemTime, UNIX_EPOCH},
};

const FILE: &str = "requests.jsonl";
const OLD: &str = "requests.1.jsonl";
const MAX_TEXT: usize = 2000;
const MAX_ERR: usize = 300;
/// the page shows this many, newest first
const SHOWN: usize = 500;
/// shortcut: one older file (requests.1.jsonl) is kept and not shown, the one before it is dropped; upgrade to paging when a person wants more history
const ROTATE_AT: u64 = 4 << 20;

/// where the records of a person's hi.ai live, by the call log's folder
pub fn file_of(log: &Path) -> PathBuf {
    log.with_file_name(FILE)
}

fn now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(0))
}

/// when this hi.ai started: a record that still runs from before is one that never ended
fn started() -> i64 {
    static S: OnceLock<i64> = OnceLock::new();
    *S.get_or_init(now)
}

fn clean(text: &str, max: usize) -> String {
    let kept = crate::session::sanitize_text(text, &crate::rules::private_words());
    let kept = kept.trim();
    if kept.chars().count() > max {
        format!("{}...", kept.chars().take(max).collect::<String>())
    } else {
        kept.to_string()
    }
}

fn append(path: &Path, line: &Value) {
    if let Some(dir) = path.parent() {
        let _ = fs::create_dir_all(dir);
    }
    if fs::metadata(path).is_ok_and(|m| m.len() > ROTATE_AT) {
        let _ = fs::rename(path, path.with_file_name(OLD));
    }
    let mut o = fs::OpenOptions::new();
    o.create(true).append(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut o, 0o600); // the file holds prompt text
    if let Ok(mut f) = o.open(path) {
        let _ = writeln!(f, "{line}");
    }
}

/// what a request is, by the place that sent it
pub fn kind_of(who: &str) -> &'static str {
    match who.split_whitespace().next().unwrap_or("") {
        "idea" => "idea prompt",
        "enhance" => "enhance",
        "skills" => "skill check",
        "review" => "review",
        "send" => "cockpit send",
        "typed" => "typed in terminal",
        "start" => "card start",
        "round" => "round",
        "brief" => "brief",
        "brain" => "brain",
        "report" => "report",
        "research" => "research",
        "setup" => "setup",
        _ => "graph step",
    }
}

/// one request that runs now; `end` closes it
pub struct Rec {
    path: PathBuf,
    id: String,
    t0: Instant,
    /// set when the record reached a last state; a Rec dropped before that (its request was cancelled) is closed as failed
    over: std::cell::Cell<bool>,
}

/// a request begins. `who` names the sender ("idea", "review c3"), `folder` the project folder when there is one
pub fn begin(path: &Path, who: &str, agent: &str, model: &str, folder: Option<&str>, text: &str, state: &str) -> Rec {
    static N: AtomicU64 = AtomicU64::new(0);
    started();
    let at = now();
    let id = format!("{at}-{}", N.fetch_add(1, Ordering::Relaxed));
    let project = folder.and_then(|f| Path::new(f.trim_end_matches('/')).file_name()).map(|n| n.to_string_lossy().into_owned());
    append(
        path,
        &json!({"id": id, "at": at, "kind": kind_of(who), "where": who, "agent": agent, "model": model, "project": project, "folder": folder,
            "text": clean(text, MAX_TEXT), "state": state}),
    );
    Rec { path: path.to_path_buf(), id, t0: Instant::now(), over: std::cell::Cell::new(state == "sent") }
}

impl Rec {
    pub fn state(&self, state: &str) {
        self.over.set(state == "sent");
        append(&self.path, &json!({"id": self.id, "state": state}));
    }

    /// the end: the seconds it took, the tokens when known, the error when it failed
    pub fn end(self, result: Result<(), &str>, tokens: (Option<u64>, Option<u64>)) {
        self.end_cached(result, tokens, None);
    }

    /// like `end`, with the prompt tokens the server read from its cache, when it says so. The time to the first token is
    /// not kept: no request here is streamed, so it cannot be told (shortcut: add it when a path streams).
    pub fn end_cached(self, result: Result<(), &str>, tokens: (Option<u64>, Option<u64>), cached: Option<u64>) {
        self.over.set(true);
        let mut line = json!({"id": self.id, "secs": (self.t0.elapsed().as_secs_f64() * 10.0).round() / 10.0, "in_tokens": tokens.0, "out_tokens": tokens.1, "cached_tokens": cached});
        match result {
            Ok(()) => line["state"] = json!("done"),
            Err(e) => (line["state"], line["error"]) = (json!("failed"), json!(clean(e, MAX_ERR))),
        }
        append(&self.path, &line);
    }
}

impl Drop for Rec {
    fn drop(&mut self) {
        if !self.over.get() {
            append(&self.path, &json!({"id": self.id, "state": "failed", "error": "Cancelled before it ended.", "secs": (self.t0.elapsed().as_secs_f64() * 10.0).round() / 10.0}));
        }
    }
}

/// a card's agent key as agent and model, as `agent::Config::resolve_with` reads it: `cli/<bin>` is the
/// directory's agent `<bin>` with its default model, any other key is `agent/model`
// shortcut: a person's own agent named "cli" makes resolve_with read `cli/x` as that agent, the record still says x; pass the config in if such an agent appears
pub fn split_agent_model(key: &str) -> (&str, &str) {
    if let Some(bin) = key.strip_prefix("cli/") {
        return (bin, "default");
    }
    key.split_once('/').unwrap_or((key, ""))
}

fn last_sent() -> &'static std::sync::Mutex<(String, i64)> {
    static L: OnceLock<std::sync::Mutex<(String, i64)>> = OnceLock::new();
    L.get_or_init(Default::default)
}

/// a line a person typed into a terminal. The bar's reply is recorded by its own route and then typed through the
/// same socket, so a line equal to the last record of the last 10 seconds is not recorded twice.
pub fn typed(path: &Path, id: &str, agent_model: &str, folder: Option<&str>, line: &str) {
    let line = line.trim();
    if line.is_empty() {
        return;
    }
    let dup = {
        let l = last_sent().lock().unwrap_or_else(|e| e.into_inner());
        l.0 == line && now() - l.1 < 10
    };
    if !dup {
        sent(path, &format!("typed {id}"), agent_model, folder, line);
    }
}

/// follows the keys a person types into a terminal and gives back each finished line (Enter). Escape sequences
/// (arrows, paste marks) are skipped, Backspace edits, Ctrl+C or Ctrl+U drop the line.
/// shortcut: a line edited with arrows or Ctrl+W is recorded as typed, not as the agent saw it; upgrade if that matters.
#[derive(Default)]
pub struct LineTap {
    buf: String,
    esc: u8,
}

impl LineTap {
    pub fn feed(&mut self, keys: &str) -> Vec<String> {
        let mut out = vec![];
        for c in keys.chars() {
            match (self.esc, c) {
                (1, '[') => self.esc = 2,
                (1, _) => self.esc = 0,
                (2, '\u{40}'..='\u{7e}') => self.esc = 0,
                (2, _) => {}
                (_, '\x1b') => self.esc = 1,
                (_, '\r' | '\n') => out.push(std::mem::take(&mut self.buf)),
                (_, '\x7f' | '\x08') => {
                    self.buf.pop();
                }
                (_, '\x03' | '\x15') => self.buf.clear(),
                (_, c) if !c.is_control() && self.buf.len() < 4000 => self.buf.push(c),
                _ => {}
            }
        }
        out
    }
}

/// a text put into a running terminal: the state is "sent", because what the agent does next is not told
pub fn sent(path: &Path, who: &str, agent_model: &str, folder: Option<&str>, text: &str) {
    *last_sent().lock().unwrap_or_else(|e| e.into_inner()) = (text.trim().to_string(), now());
    let (agent, model) = split_agent_model(agent_model);
    begin(path, who, agent, model, folder, text, "sent");
}

/// the records, newest first, one per id; one that still ran when this hi.ai started is shown as failed
pub fn list(path: &Path) -> Vec<Value> {
    let text = fs::read_to_string(path).unwrap_or_default();
    let mut order: Vec<String> = vec![];
    let mut by: std::collections::HashMap<String, Map<String, Value>> = Default::default();
    for l in text.lines() {
        let Ok(Value::Object(o)) = serde_json::from_str::<Value>(l) else { continue };
        let Some(id) = o.get("id").and_then(Value::as_str).map(String::from) else { continue };
        if !by.contains_key(&id) {
            order.push(id.clone());
        }
        by.entry(id).or_default().extend(o);
    }
    order
        .iter()
        .rev()
        .take(SHOWN)
        .filter_map(|id| by.remove(id))
        .map(|mut r| {
            let live = matches!(r.get("state").and_then(Value::as_str), Some("waiting" | "running"));
            if live && r.get("at").and_then(Value::as_i64).unwrap_or(0) < started() {
                r.insert("state".into(), json!("failed"));
                r.insert("error".into(), json!("hi.ai stopped before this ended."));
            }
            Value::Object(r)
        })
        .collect()
}

/// removes `requests.jsonl` and `requests.1.jsonl`, returning how many records were shown before the clear.
/// A request still running when clear runs writes its later lines again into a new file.
// shortcut: a running request is not cancelled by clear, upgrade when a person asks for it
pub fn clear(path: &Path) -> usize {
    let n = list(path).len();
    for f in [path.to_path_buf(), path.with_file_name(OLD)] {
        let _ = fs::remove_file(f);
    }
    n
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_request_is_one_record_with_its_state_and_never_a_made_up_zero() {
        let d = std::env::temp_dir().join(format!("hiai-record-{}", std::process::id()));
        let f = file_of(&d.join("agent-calls.jsonl"));
        // built here so the leak guard does not flag this file
        let key = format!("sk-{}", "abcdefghijklmnopqrstuvwxyz0123");
        let a = begin(&f, "idea", "claude", "sonnet", Some("/work/my-app/"), &format!("make a plan\nkey {key}\nthanks"), "waiting");
        a.state("running");
        a.end(Ok(()), (Some(12), None));
        let b = begin(&f, "review c3", "gemini", "", None, "look", "running");
        b.end(Err("The agent stopped with exit status: 1"), (None, None));
        sent(&f, "send c3", "claude/sonnet", Some("/work/my-app"), "go on");
        let all = list(&f);
        assert_eq!(all.len(), 3);
        assert_eq!((all[0]["state"].as_str(), all[0]["kind"].as_str()), (Some("sent"), Some("cockpit send")));
        assert_eq!((all[1]["state"].as_str(), all[1]["error"].as_str()), (Some("failed"), Some("The agent stopped with exit status: 1")));
        assert!(all[1]["in_tokens"].is_null() && all[1]["out_tokens"].is_null());
        assert_eq!((all[2]["state"].as_str(), all[2]["project"].as_str(), all[2]["in_tokens"].as_u64()), (Some("done"), Some("my-app"), Some(12)));
        assert!(all[2]["out_tokens"].is_null(), "unknown stays unknown");
        let c = begin(&f, "enhance", "srv", "m", None, "t", "running");
        c.end_cached(Ok(()), (Some(900), Some(5)), Some(800));
        assert_eq!(list(&f)[0]["cached_tokens"].as_u64(), Some(800));
        assert!(list(&f)[1]["cached_tokens"].is_null(), "unknown stays unknown");
        let text = all[2]["text"].as_str().unwrap();
        assert!(text.contains("make a plan") && text.contains("thanks") && !text.contains(&key), "{text}");
        // a record that still ran in an earlier hi.ai is failed, not running
        append(&f, &json!({"id": "old", "at": 5, "state": "running"}));
        assert_eq!(list(&f)[0]["state"], "failed");
        // a request dropped before its end (the page was closed) is failed, not running for ever
        drop(begin(&f, "enhance", "claude", "", None, "x", "running"));
        let l = list(&f);
        assert_eq!((l[0]["state"].as_str(), l[0]["error"].as_str()), (Some("failed"), Some("Cancelled before it ended.")));
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn every_sender_has_a_kind() {
        assert_eq!(["idea", "enhance", "review c1", "send c1", "start c1", "round c1", "n7"].map(kind_of), ["idea prompt", "enhance", "review", "cockpit send", "card start", "round", "graph step"]);
    }

    #[cfg(unix)]
    #[test]
    fn record_file_is_created_with_mode_0600() {
        use std::os::unix::fs::PermissionsExt;
        let d = std::env::temp_dir().join(format!("hiai-record-mode-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        let f = file_of(&d.join("agent-calls.jsonl"));
        begin(&f, "idea", "claude", "", None, "hello", "sent");
        assert_eq!(fs::metadata(&f).unwrap().permissions().mode() & 0o777, 0o600);
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn a_cli_agent_key_is_recorded_as_its_agent_not_cli() {
        let d = std::env::temp_dir().join(format!("hiai-record-cli-{}", std::process::id()));
        let f = file_of(&d.join("agent-calls.jsonl"));
        sent(&f, "send c1", "cli/claude", None, "go");
        let r = &list(&f)[0];
        assert_eq!((r["agent"].as_str(), r["model"].as_str()), (Some("claude"), Some("default")));
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn an_agent_model_key_is_recorded_split_at_the_first_slash() {
        let d = std::env::temp_dir().join(format!("hiai-record-am-{}", std::process::id()));
        let f = file_of(&d.join("agent-calls.jsonl"));
        sent(&f, "send c1", "big/qwen-3.5-4b", None, "go");
        let r = &list(&f)[0];
        assert_eq!((r["agent"].as_str(), r["model"].as_str()), (Some("big"), Some("qwen-3.5-4b")));
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn typed_lines_follow_enter_backspace_paste_marks_and_arrows() {
        let mut t = LineTap::default();
        assert!(t.feed("helx\x7flo \x1b[A\x1b[200~wor").is_empty());
        assert_eq!(t.feed("ld\x1b[201~\r"), vec!["hello world"]);
        assert_eq!(t.feed("oops\x03fine\rtwo\rthree"), vec!["fine", "two"]);
        assert_eq!(t.feed("\r"), vec!["three"]);
        let d = std::env::temp_dir().join(format!("hiai-record-typed-{}", std::process::id()));
        let f = file_of(&d.join("agent-calls.jsonl"));
        typed(&f, "c1", "claude/sonnet", None, "from the bar");
        typed(&f, "c1", "claude/sonnet", None, "  ");
        sent(&f, "send c1", "claude/sonnet", None, "same text");
        typed(&f, "c1", "claude/sonnet", None, "same text");
        let all = list(&f);
        assert_eq!(all.len(), 2, "empty and just-sent lines are not recorded again");
        assert_eq!(all.iter().filter(|r| r["kind"] == "typed in terminal").count(), 1);
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn a_lone_agent_key_is_recorded_with_no_model() {
        let d = std::env::temp_dir().join(format!("hiai-record-lone-{}", std::process::id()));
        let f = file_of(&d.join("agent-calls.jsonl"));
        sent(&f, "send c1", "solo", None, "go");
        let r = &list(&f)[0];
        assert_eq!((r["agent"].as_str(), r["model"].as_str()), (Some("solo"), Some("")));
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn clear_removes_both_record_files_and_empties_list() {
        let d = std::env::temp_dir().join(format!("hiai-record-clear-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        let f = file_of(&d.join("agent-calls.jsonl"));
        let old = f.with_file_name(OLD);
        sent(&f, "send c1", "claude/sonnet", None, "first");
        sent(&f, "idea", "claude/sonnet", None, "second");
        fs::write(&old, "{}\n").unwrap();
        assert_eq!(clear(&f), 2);
        assert!(list(&f).is_empty());
        assert!(!f.exists());
        assert!(!old.exists());
        assert_eq!(clear(&f), 0);
        let _ = fs::remove_dir_all(&d);
    }
}
