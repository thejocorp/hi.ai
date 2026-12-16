//! What a Claude Code session spends, turn by turn, read from its own transcript (the JSONL file its hooks name).
//! Each answer's usage block gives the exact context size of that turn; the growth since the turn before is split
//! over what came in between (tool results, the person's messages, reminders) by their size in characters.

use serde::Serialize;
use serde_json::{json, Value};
use std::{
    collections::{HashMap, HashSet, VecDeque},
    fs,
    io::{BufRead, BufReader},
    path::{Path, PathBuf},
};

/// one piece that entered the context between two answers
#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct Added {
    /// "Read", "Bash", "your message", "reminders and hooks", "the agent's own reply"
    pub what: String,
    /// a short hint: the file, the command, the first words
    pub detail: String,
    pub tokens: u64,
}

#[derive(Serialize, Clone, Debug, Default)]
pub struct Turn {
    pub n: usize,
    pub time: String,
    /// everything the model read for this answer
    pub context: u64,
    pub cache_read: u64,
    pub cache_new: u64,
    pub fresh: u64,
    pub output: u64,
    /// the context shrank: a compaction or a cleared session
    pub shrank: bool,
    pub added: Vec<Added>,
}

#[derive(Serialize, Debug, Default, Clone)]
pub struct Session {
    pub path: String,
    pub turns: Vec<Turn>,
    pub context_now: u64,
    pub peak: u64,
    pub output: u64,
    pub cache_read: u64,
    pub cache_new: u64,
    pub fresh: u64,
    /// what came in, summed by kind, biggest first
    pub by_kind: Vec<(String, u64)>,
    /// the biggest single pieces
    pub biggest: Vec<Added>,
    /// set when the numbers per turn are estimated, not the agent's own
    #[serde(skip_serializing_if = "Option::is_none")]
    pub estimated: Option<String>,
    /// the model of the last answer, as the agent itself recorded it
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    /// that model runs on this computer
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub local: bool,
    /// the context window of the session's model, when known
    #[serde(skip_serializing_if = "Option::is_none")]
    pub window: Option<u64>,
}

fn chars(v: &Value) -> usize {
    match v {
        Value::String(s) => s.chars().count(),
        Value::Array(a) => a.iter().map(chars).sum(),
        // a picture: about 1,600 tokens in the agent's own count, so about 4,000 characters of weight
        Value::Object(o) if o.get("type").and_then(Value::as_str) == Some("image") => 4000,
        Value::Object(o) => o.get("text").or(o.get("content")).map_or(0, chars),
        _ => 0,
    }
}

fn short(s: &str, n: usize) -> String {
    let one: String = s.split_whitespace().collect::<Vec<_>>().join(" ");
    if one.chars().count() > n {
        one.chars().take(n - 1).collect::<String>() + "…"
    } else {
        one
    }
}

/// the input of a tool call in a few words: a path, a command, a pattern; a home folder becomes ~
fn hint(name: &str, input: &Value) -> String {
    // Claude Code's names, then agy's
    let pick = ["file_path", "command", "pattern", "url", "query", "description", "skill", "prompt", "Path", "CommandLine"];
    let s = pick.iter().find_map(|k| input[*k].as_str()).unwrap_or_default();
    let home = crate::budget::home_dir().display().to_string();
    let s = s.replace(&home, "~");
    if s.is_empty() {
        name.to_string()
    } else {
        short(&s, 70)
    }
}

/// the lines of a JSONL file that parse; a file still being written is fine
fn lines(path: &Path) -> Result<impl Iterator<Item = Value>, String> {
    let f = fs::File::open(path).map_err(|e| format!("cannot read the session file: {e}"))?;
    Ok(BufReader::new(f).lines().map_while(Result::ok).filter_map(|l| serde_json::from_str::<Value>(&l).ok()))
}

/// Reads a Claude Code transcript.
pub fn read(path: &Path) -> Result<Session, String> {
    Ok(from_lines(path, lines(path)?))
}

/// agy's (Antigravity CLI's) own folder; a conversation's transcript is under brain/<id>
pub(crate) fn agy_home() -> PathBuf {
    crate::budget::home_dir().join(".gemini/antigravity-cli")
}

/// the transcript of the conversation an agy run talks in, named in its own log (hi.ai starts each agy terminal with
/// --log-file): the last one, so a new conversation in the same run is followed
pub fn agy_transcript(log: &Path) -> Option<PathBuf> {
    agy_transcript_in(log, &agy_home())
}

pub fn agy_transcript_in(log: &Path, home: &Path) -> Option<PathBuf> {
    let text = fs::read_to_string(log).ok()?;
    let (_, after) = text.rsplit_once("cascade_id:")?;
    let id = after.get(..36)?;
    id.chars().all(|c| c.is_ascii_hexdigit() || c == '-').then(|| home.join("brain").join(id).join(".system_generated/logs/transcript_full.jsonl"))
}

/// one step of agy's transcript in Claude Code's shape, so one reader serves both: an answer carries its usage
/// (input_tokens is the part not read from the cache), and the outputs after it belong to its calls in order
fn agy_step(d: &Value, open: &mut VecDeque<String>) -> Option<Value> {
    let step = d["step_index"].as_u64().unwrap_or(0);
    match d["type"].as_str()? {
        "USER_INPUT" => Some(json!({"type": "user", "message": {"content": d["content"]}})),
        "PLANNER_RESPONSE" => {
            open.clear();
            let uses: Vec<Value> = d["tool_calls"]
                .as_array()
                .into_iter()
                .flatten()
                .enumerate()
                .map(|(k, c)| {
                    open.push_back(format!("{step}-{k}"));
                    json!({"type": "tool_use", "id": format!("{step}-{k}"), "name": c["name"], "input": c["args"]})
                })
                .collect();
            let usage = json!({"input_tokens": d["input_tokens"], "cache_read_input_tokens": d["cache_read_tokens"], "output_tokens": d["output_tokens"]});
            Some(json!({"type": "assistant", "timestamp": d["created_at"], "message": {"id": format!("agy-{step}"), "model": d["model"], "content": uses, "usage": usage}}))
        }
        "GENERIC" => Some(json!({"type": "user", "message": {"content": [{"type": "tool_result", "tool_use_id": open.pop_front(), "content": d["content"]}]}})),
        _ => None,
    }
}

pub fn read_agy(path: &Path) -> Result<Session, String> {
    let mut open = VecDeque::new();
    let mut s = from_lines(path, lines(path)?.filter_map(move |d| agy_step(&d, &mut open)));
    s.window = s.model.as_deref().and_then(crate::catalog::agy_window);
    Ok(s)
}

/// a Hermes session as `hermes sessions export` writes it. Hermes keeps exact totals per session but not the prompt
/// size of each call: each answer is sized from the text before it (4 characters a token), plus an even share of what
/// its exact input total holds beyond that text (the tool definitions, sent in no text field); the totals are its own
pub fn from_hermes(v: &Value) -> Session {
    let args = |m: &Value| m["tool_calls"].as_array().into_iter().flatten().map(|c| chars(&c["function"]["arguments"])).sum::<usize>();
    let mut seen = v["system_prompt"].as_str().map_or(0, |s| s.chars().count());
    let mut out = vec![];
    for (i, m) in v["messages"].as_array().into_iter().flatten().enumerate() {
        let size = chars(&m["content"]) + args(m);
        match m["role"].as_str().unwrap_or("") {
            "user" => out.push(json!({"type": "user", "message": {"content": m["content"]}})),
            "tool" => out.push(json!({"type": "user", "message": {"content": [{"type": "tool_result", "tool_use_id": m["tool_call_id"], "content": m["content"]}]}})),
            "assistant" => {
                let uses: Vec<Value> = m["tool_calls"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|c| {
                        let input = c["function"]["arguments"].as_str().and_then(|a| serde_json::from_str::<Value>(a).ok()).unwrap_or_default();
                        json!({"type": "tool_use", "id": c["id"], "name": c["function"]["name"], "input": input})
                    })
                    .collect();
                out.push(json!({"type": "assistant", "message": {"id": format!("h{i}"), "content": uses, "usage": {"input_tokens": seen / 4, "output_tokens": size / 4}}}));
            }
            _ => {}
        }
        seen += size;
    }
    let n = |k: &str| v[k].as_u64().unwrap_or(0);
    let mut calls: Vec<&mut Value> = out.iter_mut().filter(|e| e["type"] == "assistant").map(|e| &mut e["message"]["usage"]["input_tokens"]).collect();
    let sized: u64 = calls.iter().filter_map(|t| t.as_u64()).sum();
    let count = Some(n("api_call_count")).filter(|&c| c > 0).unwrap_or(calls.len() as u64).max(1);
    let hidden = (n("input_tokens") + n("cache_read_tokens") + n("cache_write_tokens")).saturating_sub(sized) / count;
    for t in calls.iter_mut() {
        **t = json!(t.as_u64().unwrap_or(0) + hidden);
    }
    let mut s = from_lines(Path::new(v["id"].as_str().unwrap_or("hermes")), out.into_iter());
    (s.fresh, s.output, s.cache_read, s.cache_new) = (n("input_tokens"), n("output_tokens"), n("cache_read_tokens"), n("cache_write_tokens"));
    s.model = v["model"].as_str().filter(|m| !m.is_empty()).map(String::from);
    s.local = v["billing_base_url"].as_str().is_some_and(crate::board::on_this_computer);
    let anchor = &v["model_config"]["_usage_anchor"];
    if let Some(p) = anchor["prompt_tokens"].as_u64() {
        let sum = p.saturating_add(anchor["completion_tokens"].as_u64().unwrap_or(0));
        if sum > 0 {
            s.context_now = sum;
            s.peak = s.peak.max(sum);
        }
    }
    s.estimated = Some(
        "Hermes keeps exact totals per session but not the size of each turn: each turn is estimated from its length, plus an even share of what Hermes counted beyond the text (its tool list)."
            .into(),
    );
    s
}

/// the Hermes session in one terminal. Hermes writes a record per terminal, keyed by its tty
/// (<HERMES_HOME>/terminal-sessions/tty-dev-pts-3, its "per-terminal continue"); the record names the session, and
/// `hermes sessions export --session-id` gives it even while it runs (its filtered export and its list leave open
/// sessions out). The record counts only when it was written after `since` (the pane's start) in `folder`, since a
/// tty number is used again by later terminals.
/// A pane on a profile (`hermes -p`) keeps both in that profile's home; without one, Hermes uses its sticky default.
pub fn hermes(program: &str, profile: Option<&str>, tty: &Path, folder: &Path, since: i64) -> Result<Option<Session>, String> {
    let Some(v) = hermes_raw(program, profile, tty, folder, since, false)? else {
        return Ok(None);
    };
    let mut s = from_hermes(&v);
    if let (Some(base), Some(model)) = (v["billing_base_url"].as_str(), s.model.as_deref()) {
        s.window = crate::board::models_window(base, model);
    }
    Ok(Some(s))
}

/// exports the raw Hermes session JSON for this terminal; `fresh` skips the short cache used by 4 s polling
pub fn hermes_raw(program: &str, profile: Option<&str>, tty: &Path, folder: &Path, since: i64, fresh: bool) -> Result<Option<Value>, String> {
    use std::{
        sync::{Mutex, OnceLock},
        time::{Duration, Instant},
    };
    let root = hermes_root();
    let profile = profile.map(String::from).unwrap_or_else(|| hermes_profiles(&root).1);
    let home = if profile == "default" { root } else { root.join("profiles").join(&profile) };
    let Some(id) = hermes_id(&home, tty, folder, since) else {
        return Ok(None);
    };
    type Seen = HashMap<String, (Instant, Option<Value>)>;
    static CACHE: OnceLock<Mutex<Seen>> = OnceLock::new();
    let cache = CACHE.get_or_init(Default::default);
    // one export takes about a second; the page asks every 4 s
    if !fresh {
        if let Some((_, v)) = cache.lock().unwrap().get(&id).filter(|(at, _)| at.elapsed() < Duration::from_secs(10)) {
            return Ok(v.clone());
        }
    }
    let mut c = std::process::Command::new(program);
    c.args(["-p", &profile, "sessions", "export", "--format", "jsonl", "--session-id", &id, "-"]);
    c.stdin(std::process::Stdio::null()).stderr(std::process::Stdio::null());
    let out = crate::setup::output_within(c, 20).ok_or("Hermes did not export its session within 20 s.")?;
    let v = String::from_utf8_lossy(&out.stdout).lines().find_map(|l| serde_json::from_str::<Value>(l).ok()).filter(|v| v["message_count"].as_u64().unwrap_or(0) > 0);
    cache.lock().unwrap().insert(id, (Instant::now(), v.clone()));
    Ok(v)
}

/// Hermes's own folder: $HERMES_HOME, else ~/.hermes
// shortcut: a HERMES_HOME that is itself a profile's folder is taken as the root; upgrade when hi.ai runs under one
pub fn hermes_root() -> PathBuf {
    std::env::var_os("HERMES_HOME").map(PathBuf::from).unwrap_or_else(|| crate::budget::home_dir().join(".hermes"))
}

/// Hermes's profiles as `hermes profile list` shows them, and the one it uses when none is named (its sticky default):
/// "default", then each folder in <root>/profiles with a valid name, one of Hermes's identity files and no mark in
/// profiles/.deleted. The rules are those of Hermes Agent 0.23's hermes_constants.py, read on 14 Nov 2026.
pub fn hermes_profiles(root: &Path) -> (Vec<String>, String) {
    const MARKS: [&str; 6] = ["config.yaml", ".env", "SOUL.md", "profile.yaml", "auth.json", "state.db"];
    // Hermes's ^[a-z0-9][a-z0-9_-]{0,63}$
    let valid = |n: &str| n.len() <= 64 && n.chars().enumerate().all(|(i, c)| c.is_ascii_lowercase() || c.is_ascii_digit() || (i > 0 && (c == '_' || c == '-')));
    let dir = root.join("profiles");
    let mut names: Vec<String> = fs::read_dir(&dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|n| n != "default" && !n.is_empty() && valid(n) && !dir.join(".deleted").join(n).exists())
        .filter(|n| MARKS.iter().any(|m| dir.join(n).join(m).is_file() || dir.join(n).join(m).is_symlink()))
        .collect();
    names.sort();
    names.insert(0, "default".into());
    let sticky = fs::read_to_string(root.join("active_profile")).ok().map(|s| s.trim().to_string()).filter(|s| names.contains(s));
    (names, sticky.unwrap_or_else(|| "default".into()))
}

/// the session named in Hermes's record for this terminal, when it was written after `since` in `folder`
fn hermes_id(home: &Path, tty: &Path, folder: &Path, since: i64) -> Option<String> {
    let key: String = tty.to_string_lossy().trim_matches('/').chars().map(|c| if c.is_ascii_alphanumeric() || "._-".contains(c) { c } else { '-' }).collect();
    let note: Value = serde_json::from_str(&fs::read_to_string(home.join("terminal-sessions").join(format!("tty-{key}"))).ok()?).ok()?;
    let same = |a: &Path, b: &Path| a == b || fs::canonicalize(a).ok().zip(fs::canonicalize(b).ok()).is_some_and(|(a, b)| a == b);
    let fresh = note["ts"].as_f64().is_some_and(|t| t >= since as f64 - 5.0) && note["cwd"].as_str().is_some_and(|c| same(Path::new(c), folder));
    note["session_id"].as_str().filter(|id| fresh && !id.is_empty() && !id.starts_with('-')).map(String::from)
}

fn from_lines(path: &Path, lines: impl Iterator<Item = Value>) -> Session {
    let mut s = Session { path: path.display().to_string(), ..Default::default() };
    // tool_use id -> (tool name, hint)
    let mut calls: HashMap<String, (String, String)> = HashMap::new();
    let mut pending: Vec<(String, String, usize)> = vec![];
    let mut seen: HashSet<String> = HashSet::new();
    let mut last_out = 0u64;
    for d in lines {
        if d["isSidechain"] == true {
            continue;
        }
        match d["type"].as_str().unwrap_or("") {
            "user" => match &d["message"]["content"] {
                Value::String(t) if d["isMeta"] != true => pending.push(("your message".into(), short(t, 70), t.chars().count())),
                Value::String(t) => pending.push(("reminders and hooks".into(), short(t, 70), t.chars().count())),
                Value::Array(items) => {
                    for it in items {
                        match it["type"].as_str().unwrap_or("") {
                            "tool_result" => {
                                let id = it["tool_use_id"].as_str().unwrap_or_default();
                                let (name, h) = calls.get(id).cloned().unwrap_or(("a tool".into(), String::new()));
                                pending.push((name, h, chars(&it["content"])));
                            }
                            "text" => {
                                let t = it["text"].as_str().unwrap_or_default();
                                let what = if t.starts_with('<') { "reminders and hooks" } else { "your message" };
                                pending.push((what.into(), short(t, 70), t.chars().count()));
                            }
                            "image" => pending.push(("a picture".into(), String::new(), 4000)),
                            _ => {}
                        }
                    }
                }
                _ => {}
            },
            "attachment" => {
                let n = chars(&d["rendered"]);
                if n > 0 {
                    let kind = d["attachment"]["type"].as_str().unwrap_or("note").replace('_', " ");
                    pending.push(("reminders and hooks".into(), kind, n));
                }
            }
            "assistant" => {
                let m = &d["message"];
                for it in m["content"].as_array().into_iter().flatten().filter(|i| i["type"] == "tool_use") {
                    let name = it["name"].as_str().unwrap_or("a tool").to_string();
                    let h = hint(&name, &it["input"]);
                    calls.insert(it["id"].as_str().unwrap_or_default().to_string(), (name, h));
                }
                let id = m["id"].as_str().unwrap_or_default().to_string();
                let u = &m["usage"];
                let get = |k: &str| u[k].as_u64().unwrap_or(0);
                if id.is_empty() || u.is_null() {
                    continue;
                }
                // Claude Code marks its own made-up answers "<synthetic>"
                if let Some(x) = m["model"].as_str().filter(|x| !x.is_empty() && !x.starts_with('<')) {
                    s.model = Some(x.to_string());
                }
                if !seen.insert(id) {
                    // the same answer in several lines: the last one has the final output count
                    if let Some(t) = s.turns.last_mut() {
                        t.output = t.output.max(get("output_tokens"));
                        last_out = t.output;
                    }
                    continue;
                }
                let (fresh, read, new) = (get("input_tokens"), get("cache_read_input_tokens"), get("cache_creation_input_tokens"));
                let context = fresh + read + new;
                let before = s.turns.last().map(|t| t.context);
                let shrank = before.is_some_and(|b| context < b);
                let grew = match before {
                    Some(b) if !shrank => context - b,
                    _ => context,
                };
                let mut added = vec![];
                // the reply before this turn is part of what grew, at its exact count
                let own = if before.is_some() && !shrank { last_out.min(grew) } else { 0 };
                if own > 0 {
                    added.push(Added { what: "the agent's own reply".into(), detail: String::new(), tokens: own });
                }
                let rest = grew - own;
                let total: usize = pending.iter().map(|p| p.2).sum();
                if before.is_none() || shrank {
                    // the first turn (and a turn after compaction) holds the whole start: tools, rules, skills, the message
                    let what = if shrank { "after compaction" } else { "start load" };
                    added.push(Added { what: what.into(), detail: "tools, rules, skills and hooks; see Start load".into(), tokens: rest });
                } else if total > 0 {
                    for (what, detail, n) in pending.iter().filter(|p| p.2 > 0) {
                        added.push(Added { what: what.clone(), detail: detail.clone(), tokens: crate::round_to_u64(rest as f64 * *n as f64 / total as f64) });
                    }
                } else if rest > 0 {
                    added.push(Added { what: "other".into(), detail: String::new(), tokens: rest });
                }
                pending.clear();
                let out = get("output_tokens");
                last_out = out;
                s.turns.push(Turn {
                    n: s.turns.len() + 1,
                    time: d["timestamp"].as_str().unwrap_or_default().to_string(),
                    context,
                    cache_read: read,
                    cache_new: new,
                    fresh,
                    output: out,
                    shrank,
                    added,
                });
            }
            _ => {}
        }
    }
    s.context_now = s.turns.last().map_or(0, |t| t.context);
    s.peak = s.turns.iter().map(|t| t.context).max().unwrap_or(0);
    s.output = s.turns.iter().map(|t| t.output).sum();
    s.cache_read = s.turns.iter().map(|t| t.cache_read).sum();
    s.cache_new = s.turns.iter().map(|t| t.cache_new).sum();
    s.fresh = s.turns.iter().map(|t| t.fresh).sum();
    let mut kinds: HashMap<String, u64> = HashMap::new();
    let mut all: Vec<Added> = vec![];
    for a in s.turns.iter().flat_map(|t| &t.added) {
        *kinds.entry(a.what.clone()).or_default() += a.tokens;
        all.push(a.clone());
    }
    s.by_kind = kinds.into_iter().collect();
    s.by_kind.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    all.retain(|a| a.what != "start load" && a.what != "after compaction");
    all.sort_by_key(|a| std::cmp::Reverse(a.tokens));
    all.truncate(8);
    s.biggest = all;
    s
}

/// where Claude Code keeps its transcripts
pub fn projects_dir() -> PathBuf {
    crate::budget::claude_home().join("projects")
}

/// only a .jsonl file under the agent's own projects folder may be read, whatever a hook claims
/// The file may not exist yet when the first hook names it, so its folder is checked.
pub fn allowed(p: &str) -> Option<PathBuf> {
    allowed_in(p, &projects_dir())
}

pub fn allowed_in(p: &str, projects_root: &Path) -> Option<PathBuf> {
    let p = Path::new(p);
    let dir = fs::canonicalize(p.parent()?).ok()?;
    let root = fs::canonicalize(projects_root).ok()?;
    let name = p.file_name()?;
    (dir.starts_with(&root) && p.extension().is_some_and(|x| x == "jsonl")).then(|| dir.join(name))
}

/// the newest transcript of any project: the session the person works in right now
pub fn newest() -> Option<PathBuf> {
    let mut best: Option<(std::time::SystemTime, PathBuf)> = None;
    for d in fs::read_dir(projects_dir()).ok()?.flatten() {
        for f in fs::read_dir(d.path()).into_iter().flatten().flatten() {
            let p = f.path();
            if p.extension().is_some_and(|x| x == "jsonl") {
                if let Ok(t) = f.metadata().and_then(|m| m.modified()) {
                    if best.as_ref().is_none_or(|b| t > b.0) {
                        best = Some((t, p));
                    }
                }
            }
        }
    }
    best.map(|b| b.1)
}

const MAX_RESULT_LINES: usize = 6;
const MAX_RESULT_CHARS: usize = 600;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Speaker {
    You,
    Agent,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Entry {
    Say { who: Speaker, text: String },
    ToolCall { name: String, input: String },
    ToolResult { name: String, text: String },
}

fn message_text(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Array(items) => {
            let parts: Vec<&str> = items
                .iter()
                .filter_map(|it| match it["type"].as_str() {
                    Some("text") | None => it["text"].as_str().or_else(|| it.as_str()),
                    Some("image") => Some("[image]"),
                    _ => None,
                })
                .collect();
            parts.join("\n")
        }
        _ => String::new(),
    }
}

fn result_text(v: &Value) -> String {
    let t = message_text(v);
    if !t.is_empty() || v.is_null() || v.is_string() || v.is_array() {
        t
    } else {
        v.to_string()
    }
}

fn is_internal_user_text(t: &str) -> bool {
    let t = t.trim_start();
    t.starts_with("<system-reminder") || t.starts_with("<local-command") || t.starts_with("<command-")
}

fn tool_input_raw(input: &Value) -> String {
    let pick =
        ["file_path", "path", "command", "pattern", "url", "query", "description", "skill", "prompt", "Path", "CommandLine", "TargetFile", "AbsolutePath", "DirectoryPath", "SearchDirectory", "Query"];
    let s = pick
        .iter()
        .find_map(|k| input[*k].as_str().filter(|v| !v.is_empty()).map(String::from))
        .or_else(|| input.as_object().and_then(|o| o.values().find_map(|v| v.as_str().filter(|s| !s.is_empty()).map(String::from))))
        .or_else(|| input.as_str().filter(|s| !s.is_empty()).map(String::from))
        .unwrap_or_else(|| match input {
            Value::Null => String::new(),
            Value::Object(o) if o.is_empty() => String::new(),
            other => other.to_string(),
        });
    let home = crate::budget::home_dir().display().to_string();
    let s = if home.is_empty() { s } else { s.replace(&home, "~") };
    short(&s, 100)
}

fn line_flagged(line: &str, words: &[String]) -> bool {
    if crate::rules::looks_like_key(line) {
        return true;
    }
    if words.is_empty() {
        return false;
    }
    let low = line.to_lowercase();
    words.iter().any(|w| low.contains(w.as_str()))
}

/// drops lines that the repo's leak rules would flag, including PEM private key blocks
pub(crate) fn sanitize_text(text: &str, words: &[String]) -> String {
    let mut out = Vec::new();
    let mut in_key_block = false;
    for line in text.lines() {
        if line.contains("-----BEGIN ") && line.contains("PRIVATE KEY-----") {
            in_key_block = true;
            continue;
        }
        if in_key_block {
            if line.contains("-----END ") && line.contains("PRIVATE KEY-----") {
                in_key_block = false;
            }
            continue;
        }
        if line_flagged(line, words) {
            continue;
        }
        out.push(line);
    }
    out.join("\n")
}

/// cuts a long tool result to a few lines and notes how much was left out
fn cut_result(text: &str) -> (String, Option<String>) {
    let trimmed = text.trim_end_matches(['\n', '\r']);
    if trimmed.is_empty() {
        return (String::new(), None);
    }
    let lines: Vec<&str> = trimmed.lines().collect();
    let total_lines = lines.len();
    let total_chars = trimmed.chars().count();
    let mut kept = String::new();
    let mut shown_lines = 0usize;
    for l in &lines {
        if shown_lines >= MAX_RESULT_LINES {
            break;
        }
        let add_sep = usize::from(!kept.is_empty());
        let l_chars = l.chars().count();
        let cur_chars = kept.chars().count();
        if cur_chars + add_sep + l_chars > MAX_RESULT_CHARS {
            let room = MAX_RESULT_CHARS.saturating_sub(cur_chars + add_sep);
            if room > 0 {
                if !kept.is_empty() {
                    kept.push('\n');
                }
                kept.extend(l.chars().take(room));
                shown_lines += 1;
            }
            break;
        }
        if !kept.is_empty() {
            kept.push('\n');
        }
        kept.push_str(l);
        shown_lines += 1;
    }
    let shown_chars = kept.chars().count();
    if shown_chars >= total_chars && shown_lines >= total_lines {
        return (trimmed.to_string(), None);
    }
    let left_lines = total_lines.saturating_sub(shown_lines);
    let left_chars = total_chars.saturating_sub(shown_chars);
    let note = if left_lines > 0 {
        let unit = if left_lines == 1 { "line" } else { "lines" };
        format!("({left_lines} more {unit}, {left_chars} characters left out)")
    } else {
        format!("({left_chars} characters left out)")
    };
    (kept, Some(note))
}

fn fence(text: &str) -> String {
    let max_run = text.split(|c: char| c != '`').map(str::len).max().unwrap_or(0);
    "`".repeat(max_run.max(2) + 1)
}

fn entries_from_claude(lines: impl Iterator<Item = Value>) -> Vec<Entry> {
    let mut out = Vec::new();
    let mut calls: HashMap<String, String> = HashMap::new();
    let mut seen_tools: HashSet<String> = HashSet::new();
    let mut last_assistant_id: Option<String> = None;
    let mut last_text: Option<String> = None;

    for d in lines {
        if d["isSidechain"] == true {
            continue;
        }
        match d["type"].as_str().unwrap_or("") {
            "user" => {
                last_assistant_id = None;
                last_text = None;
                if d["isMeta"] == true {
                    continue;
                }
                match &d["message"]["content"] {
                    Value::String(t) => {
                        if !t.trim().is_empty() && !is_internal_user_text(t) {
                            out.push(Entry::Say { who: Speaker::You, text: t.clone() });
                        }
                    }
                    Value::Array(items) => {
                        let mut said = Vec::new();
                        let flush_said = |said: &mut Vec<String>, out: &mut Vec<Entry>| {
                            if !said.is_empty() {
                                let joined = said.join("\n");
                                if !joined.trim().is_empty() {
                                    out.push(Entry::Say { who: Speaker::You, text: joined });
                                }
                                said.clear();
                            }
                        };
                        for it in items {
                            match it["type"].as_str().unwrap_or("") {
                                "text" => {
                                    let t = it["text"].as_str().unwrap_or_default();
                                    if !t.trim().is_empty() && !is_internal_user_text(t) {
                                        said.push(t.to_string());
                                    }
                                }
                                "image" => said.push("[image]".into()),
                                "tool_result" => {
                                    flush_said(&mut said, &mut out);
                                    let id = it["tool_use_id"].as_str().unwrap_or_default();
                                    let name = calls.get(id).cloned().unwrap_or_else(|| "tool".into());
                                    let text = result_text(&it["content"]);
                                    out.push(Entry::ToolResult { name, text });
                                }
                                _ => {}
                            }
                        }
                        flush_said(&mut said, &mut out);
                    }
                    _ => {}
                }
            }
            "assistant" => {
                let m = &d["message"];
                let msg_id = m["id"].as_str().unwrap_or_default();
                let same_msg = !msg_id.is_empty() && last_assistant_id.as_deref() == Some(msg_id);
                match &m["content"] {
                    Value::String(t) => {
                        if !t.trim().is_empty() && !(same_msg && last_text.as_deref() == Some(t.as_str())) {
                            out.push(Entry::Say { who: Speaker::Agent, text: t.clone() });
                            last_text = Some(t.clone());
                        }
                    }
                    Value::Array(items) => {
                        for it in items {
                            match it["type"].as_str().unwrap_or("") {
                                "text" => {
                                    let t = it["text"].as_str().unwrap_or_default();
                                    if !t.trim().is_empty() && !(same_msg && last_text.as_deref() == Some(t)) {
                                        out.push(Entry::Say { who: Speaker::Agent, text: t.to_string() });
                                        last_text = Some(t.to_string());
                                    }
                                }
                                "tool_use" => {
                                    let tid = it["id"].as_str().unwrap_or_default();
                                    if !tid.is_empty() && !seen_tools.insert(tid.to_string()) {
                                        continue;
                                    }
                                    let name = it["name"].as_str().unwrap_or("tool").to_string();
                                    if !tid.is_empty() {
                                        calls.insert(tid.to_string(), name.clone());
                                    }
                                    out.push(Entry::ToolCall { name, input: tool_input_raw(&it["input"]) });
                                    last_text = None;
                                }
                                _ => {}
                            }
                        }
                    }
                    _ => {}
                }
                if !msg_id.is_empty() {
                    last_assistant_id = Some(msg_id.to_string());
                }
            }
            _ => {}
        }
    }
    out
}

fn entries_from_agy(lines: impl Iterator<Item = Value>) -> Vec<Entry> {
    let mut out = Vec::new();
    let mut open: VecDeque<String> = VecDeque::new();
    for d in lines {
        match d["type"].as_str().unwrap_or("") {
            "USER_INPUT" => {
                open.clear();
                let text = message_text(&d["content"]);
                if !text.trim().is_empty() {
                    out.push(Entry::Say { who: Speaker::You, text });
                }
            }
            "PLANNER_RESPONSE" => {
                open.clear();
                let text = message_text(&d["content"]);
                if !text.trim().is_empty() {
                    out.push(Entry::Say { who: Speaker::Agent, text });
                }
                for c in d["tool_calls"].as_array().into_iter().flatten() {
                    let name = c["name"].as_str().unwrap_or("tool").to_string();
                    open.push_back(name.clone());
                    out.push(Entry::ToolCall { name, input: tool_input_raw(&c["args"]) });
                }
            }
            "GENERIC" => {
                let name = open.pop_front().unwrap_or_else(|| "tool".into());
                let text = result_text(&d["content"]);
                out.push(Entry::ToolResult { name, text });
            }
            _ => {}
        }
    }
    out
}

fn entries_from_hermes(v: &Value) -> Vec<Entry> {
    let mut out = Vec::new();
    let mut calls: HashMap<String, String> = HashMap::new();
    for m in v["messages"].as_array().into_iter().flatten() {
        match m["role"].as_str().unwrap_or("") {
            "user" => {
                let text = message_text(&m["content"]);
                if !text.trim().is_empty() {
                    out.push(Entry::Say { who: Speaker::You, text });
                }
            }
            "assistant" => {
                let text = message_text(&m["content"]);
                if !text.trim().is_empty() {
                    out.push(Entry::Say { who: Speaker::Agent, text });
                }
                for c in m["tool_calls"].as_array().into_iter().flatten() {
                    let name = c["function"]["name"].as_str().or_else(|| c["name"].as_str()).unwrap_or("tool").to_string();
                    let id = c["id"].as_str().unwrap_or_default();
                    if !id.is_empty() {
                        calls.insert(id.to_string(), name.clone());
                    }
                    let args = match &c["function"]["arguments"] {
                        Value::String(s) => serde_json::from_str::<Value>(s).unwrap_or_else(|_| Value::String(s.clone())),
                        other => other.clone(),
                    };
                    out.push(Entry::ToolCall { name, input: tool_input_raw(&args) });
                }
            }
            "tool" => {
                let id = m["tool_call_id"].as_str().unwrap_or_default();
                let name = m["tool_name"].as_str().map(String::from).or_else(|| calls.get(id).cloned()).unwrap_or_else(|| "tool".into());
                let text = result_text(&m["content"]);
                out.push(Entry::ToolResult { name, text });
            }
            _ => {}
        }
    }
    out
}

fn render_conversation(entries: &[Entry], words: &[String]) -> Option<String> {
    let mut out = String::new();
    let mut cur_speaker: Option<Speaker> = None;
    let mut any = false;

    let ensure_speaker = |who: Speaker, cur: &mut Option<Speaker>, out: &mut String| {
        if *cur != Some(who) {
            if !out.is_empty() && !out.ends_with("\n\n") {
                out.push('\n');
            }
            out.push_str(match who {
                Speaker::You => "### You\n\n",
                Speaker::Agent => "### Agent\n\n",
            });
            *cur = Some(who);
        }
    };

    for entry in entries {
        match entry {
            Entry::Say { who, text } => {
                let clean = sanitize_text(text, words);
                let clean = clean.trim();
                if clean.is_empty() {
                    continue;
                }
                ensure_speaker(*who, &mut cur_speaker, &mut out);
                if !out.ends_with("\n\n") {
                    out.push('\n');
                }
                out.push_str(clean);
                out.push_str("\n\n");
                any = true;
            }
            Entry::ToolCall { name, input } => {
                if line_flagged(name, words) {
                    continue;
                }
                let clean_input = if input.is_empty() || line_flagged(input, words) { String::new() } else { input.clone() };
                ensure_speaker(Speaker::Agent, &mut cur_speaker, &mut out);
                if clean_input.is_empty() {
                    out.push_str(&format!("- {name}\n"));
                } else {
                    out.push_str(&format!("- {name}: {clean_input}\n"));
                }
                any = true;
            }
            Entry::ToolResult { name, text } => {
                cur_speaker = None;
                let clean_name = if line_flagged(name, words) { "tool" } else { name.as_str() };
                let clean = sanitize_text(text, words);
                let (shown, note) = cut_result(&clean);
                if !out.is_empty() && !out.ends_with("\n\n") {
                    out.push('\n');
                }
                if shown.is_empty() {
                    out.push_str(&format!("Tool result ({clean_name}): (empty)\n\n"));
                } else {
                    let f = fence(&shown);
                    out.push_str(&format!("Tool result ({clean_name}):\n\n{f}text\n{shown}\n{f}\n"));
                    if let Some(n) = note {
                        out.push_str(&format!("{n}\n"));
                    }
                    out.push('\n');
                }
                any = true;
            }
        }
    }
    any.then(|| format!("## Conversation\n\n{}", out.trim_end()))
}

/// exports a Claude Code transcript as the Conversation Markdown section
pub fn export_claude(path: &Path, words: &[String]) -> Result<Option<String>, String> {
    Ok(render_conversation(&entries_from_claude(lines(path)?), words))
}

/// exports an agy transcript as the Conversation Markdown section
pub fn export_agy(path: &Path, words: &[String]) -> Result<Option<String>, String> {
    Ok(render_conversation(&entries_from_agy(lines(path)?), words))
}

/// exports a Hermes session JSON as the Conversation Markdown section
pub fn export_hermes(v: &Value, words: &[String]) -> Option<String> {
    render_conversation(&entries_from_hermes(v), words)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_model_is_the_one_the_agent_recorded_and_profiles_are_listed_as_hermes_does() {
        // Claude Code: the last real answer's model; its own "<synthetic>" lines do not count
        let answer = |id: &str, model: &str| json!({"type": "assistant", "message": {"id": id, "model": model, "content": [], "usage": {"input_tokens": 10}}});
        let s = from_lines(Path::new("t"), [answer("m1", "model-b"), answer("m2", "model-a"), answer("m3", "<synthetic>")].into_iter());
        assert_eq!((s.model.as_deref(), s.local), (Some("model-a"), false));
        // Hermes: its session's model and the address it was billed at
        let h = |base: &str| from_hermes(&json!({"id": "h", "model": "model-a", "billing_base_url": base, "messages": []}));
        assert!(h("http://127.0.0.1:8080/v1").local && h("http://[::1]:8080/v1").local && h("http://localhost:1/v1").local);
        assert!(!h("https://api.example.com/v1").local && !h("http://10.0.0.2:8080/v1").local && !h("").local);
        assert_eq!(h("").model.as_deref(), Some("model-a"));
        // profiles: a marked folder counts; one without Hermes's files, a deleted one and a bad name do not
        let root = std::env::temp_dir().join(format!("hi-ai-hermes-profiles-{}", std::process::id()));
        let p = root.join("profiles");
        for n in ["worker", "a-b_2", "ghost", "old", "Bad", ".deleted/old"] {
            fs::create_dir_all(p.join(n)).unwrap();
        }
        for f in ["worker/config.yaml", "a-b_2/state.db", "old/config.yaml", "Bad/config.yaml"] {
            fs::write(p.join(f), "").unwrap();
        }
        assert_eq!(hermes_profiles(&root), (vec!["default".to_string(), "a-b_2".into(), "worker".into()], "default".into()));
        fs::write(root.join("active_profile"), "worker\n").unwrap();
        assert_eq!(hermes_profiles(&root).1, "worker", "the sticky default");
        fs::write(root.join("active_profile"), "old").unwrap();
        assert_eq!(hermes_profiles(&root).1, "default", "a deleted profile is not the sticky one");
        assert_eq!(hermes_profiles(&root.join("none")), (vec!["default".to_string()], "default".into()));
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn turns_split_their_growth_over_what_came_in() {
        let dir = std::env::temp_dir().join(format!("hi-ai-session-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let f = dir.join("s.jsonl");
        let lines = [
            r#"{"type":"user","message":{"role":"user","content":"fix the bug"}}"#,
            r#"{"type":"assistant","timestamp":"t1","message":{"id":"m1","content":[{"type":"tool_use","id":"u1","name":"Read","input":{"file_path":"/x/src/a.rs"}}],"usage":{"input_tokens":2,"cache_read_input_tokens":0,"cache_creation_input_tokens":998,"output_tokens":50}}}"#,
            r#"{"type":"assistant","timestamp":"t1","message":{"id":"m1","content":[],"usage":{"input_tokens":2,"cache_read_input_tokens":0,"cache_creation_input_tokens":998,"output_tokens":60}}}"#,
            r#"{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"u1","content":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"}]}}"#,
            r#"{"type":"attachment","attachment":{"type":"todo_reminder"},"rendered":"bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb"}"#,
            "not json, a line still being written",
            r#"{"type":"assistant","isSidechain":true,"message":{"id":"side","content":[],"usage":{"input_tokens":5000}}}"#,
            r#"{"type":"assistant","timestamp":"t2","message":{"id":"m2","content":[],"usage":{"input_tokens":1,"cache_read_input_tokens":1000,"cache_creation_input_tokens":209,"output_tokens":5}}}"#,
            r#"{"type":"assistant","timestamp":"t3","message":{"id":"m3","content":[],"usage":{"input_tokens":1,"cache_read_input_tokens":0,"cache_creation_input_tokens":300,"output_tokens":5}}}"#,
        ];
        fs::write(&f, lines.join("\n")).unwrap();
        let s = read(&f).unwrap();
        assert_eq!(s.turns.len(), 3, "one turn per answer, sidechains left out");
        assert_eq!(s.turns[0].context, 1000);
        assert_eq!(s.turns[0].output, 60, "the last line of an answer has its final output");
        let t = &s.turns[1];
        assert_eq!(t.context, 1210);
        // 210 grew: 60 the reply, 150 split 2:1 between the read (100 chars) and the reminder (50 chars)
        assert_eq!(t.added[0], Added { what: "the agent's own reply".into(), detail: String::new(), tokens: 60 });
        assert_eq!(t.added[1].what, "Read");
        assert_eq!(t.added[1].detail, "/x/src/a.rs");
        assert_eq!(t.added[1].tokens, 100);
        assert_eq!(t.added[2].tokens, 50);
        assert!(s.turns[2].shrank, "a smaller context is a compaction");
        assert_eq!((s.context_now, s.peak), (301, 1210));
        assert_eq!(s.biggest[0].what, "Read");
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn agy_and_hermes_sessions_read_like_claude_codes() {
        let dir = std::env::temp_dir().join(format!("hi-ai-session-agy-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        // agy: exact usage per answer; its tool outputs follow in the order of the calls
        let step = |v: Value| v.to_string();
        let f = dir.join("t.jsonl");
        let lines = [
            step(json!({"type": "USER_INPUT", "step_index": 0, "content": "fix it"})),
            step(
                json!({"type": "PLANNER_RESPONSE", "step_index": 1, "input_tokens": 1000, "cache_read_tokens": 0, "output_tokens": 50, "tool_calls": [{"name": "read_file", "args": {"Path": "/x/a.rs"}}, {"name": "run_command", "args": {"CommandLine": "cargo test"}}]}),
            ),
            step(json!({"type": "GENERIC", "step_index": 2, "content": "a".repeat(400)})),
            step(json!({"type": "GENERIC", "step_index": 3, "content": "b".repeat(1200)})),
            step(json!({"type": "PLANNER_RESPONSE", "step_index": 4, "input_tokens": 200, "cache_read_tokens": 1000, "output_tokens": 30, "tool_calls": []})),
        ];
        fs::write(&f, lines.join("\n")).unwrap();
        let s = read_agy(&f).unwrap();
        assert_eq!((s.turns.len(), s.context_now, s.fresh, s.cache_read, s.output), (2, 1200, 1200, 1000, 80));
        let kind = |k: &str| s.by_kind.iter().find(|x| x.0 == k).map_or(0, |x| x.1);
        assert_eq!((kind("the agent's own reply"), kind("read_file"), kind("run_command")), (50, 38, 113), "{:?}", s.by_kind);
        assert_eq!(s.biggest[0].detail, "cargo test");
        assert!(s.estimated.is_none());
        // the conversation comes from agy's own log: the last one named, and only a real id
        let log = dir.join("agy.log");
        fs::write(&log, "x cascade_id:0d4a1c2e-1111-2222-3333-444455556666 y\nz cascade_id:f7011abd-2fec-4334-822d-afe4675e2a34 cascade_send").unwrap();
        assert!(agy_transcript(&log).unwrap().ends_with("brain/f7011abd-2fec-4334-822d-afe4675e2a34/.system_generated/logs/transcript_full.jsonl"));
        fs::write(&log, "cascade_id:../../../../etc/passwd/aaaaaaaaaaaaaaaaaaaaaaaaaaa").unwrap();
        assert!(agy_transcript(&log).is_none());
        // Hermes: its exact totals, the turns sized from the text and marked as an estimate
        let h = json!({"id": "local-1", "system_prompt": "s".repeat(4000), "input_tokens": 2600, "output_tokens": 40, "cache_read_tokens": 5, "cache_write_tokens": 7, "messages": [
            {"role": "user", "content": "run echo"},
            {"role": "assistant", "content": null, "tool_calls": [{"id": "call_1", "function": {"name": "terminal", "arguments": "{\"command\": \"echo hi\"}"}}]},
            {"role": "tool", "tool_call_id": "call_1", "tool_name": "terminal", "content": "x".repeat(800)},
            {"role": "assistant", "content": "done"}]});
        let s = from_hermes(&h);
        // 1002 and 1207 from the text, 2612 counted: 201 more per call
        assert_eq!((s.turns.len(), s.turns[0].context, s.turns[1].context, s.fresh, s.output, s.cache_read, s.cache_new), (2, 1203, 1408, 2600, 40, 5, 7));
        assert!(s.estimated.is_some());
        // a real run on 14 Nov: one call, 14,277 tokens in, the text alone gave 4,524; the rest is the tool list
        let one = json!({"id": "local-2", "system_prompt": "s".repeat(18052), "input_tokens": 14277, "output_tokens": 30, "api_call_count": 1, "messages": [
            {"role": "user", "content": "say hi"}, {"role": "assistant", "content": "hi"}]});
        let t = from_hermes(&one);
        assert_eq!((t.turns.len(), t.context_now, t.by_kind.iter().find(|x| x.0 == "start load").map(|x| x.1)), (1, 14277, Some(14277)), "{:?}", t.by_kind);
        assert_eq!((s.biggest[0].what.as_str(), s.biggest[0].detail.as_str()), ("terminal", "echo hi"));
        // the terminal's record names the session, only when written after the pane started, in its folder
        fs::create_dir_all(dir.join("terminal-sessions")).unwrap();
        fs::write(dir.join("terminal-sessions/tty-dev-pts-7"), json!({"session_id": "local-abc", "cwd": dir, "ts": 1000.5}).to_string()).unwrap();
        let tty = Path::new("/dev/pts/7");
        assert_eq!(hermes_id(&dir, tty, &dir, 1000).as_deref(), Some("local-abc"));
        assert_eq!(hermes_id(&dir, tty, &dir, 2000), None, "an older terminal on the same tty");
        assert_eq!(hermes_id(&dir, tty, Path::new("/elsewhere"), 1000), None, "another folder");
        assert_eq!(hermes_id(&dir, Path::new("/dev/pts/8"), &dir, 1000), None);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn conversation_exports_turns_in_order_cuts_results_and_skips_secrets() {
        let dir = std::env::temp_dir().join(format!("hi-ai-export-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let words = vec!["bluefjord".to_string()];
        // built at run time so this test holds no key shape for leak-guard
        let fake_key = format!("sk-ant-{}", "a1B2".repeat(8));
        let pem_begin = format!("-----BEGIN RSA {}-----", "PRIVATE KEY");
        let pem_end = format!("-----END RSA {}-----", "PRIVATE KEY");
        let long_lines: String = (1..=10).map(|i| format!("line {i}")).collect::<Vec<_>>().join("\n");

        // 1. Claude Code: order of turns, streaming merge, sidechain/meta skipped, tool call, cut result, secrets skipped
        let claude_file = dir.join("claude.jsonl");
        let claude_lines = [
            json!({"type": "user", "isMeta": true, "message": {"content": "hidden meta prompt"}}).to_string(),
            json!({"type": "user", "message": {"content": format!("fix the bug\nAPI_KEY={fake_key}")}}).to_string(),
            json!({"type": "assistant", "isSidechain": true, "message": {"id": "side", "content": [{"type": "text", "text": "sidechain secret"}]}}).to_string(),
            json!({"type": "assistant", "message": {"id": "m1", "content": [{"type": "thinking", "thinking": "hmm"}, {"type": "text", "text": "Let me check."}]}}).to_string(),
            json!({"type": "assistant", "message": {"id": "m1", "content": [{"type": "tool_use", "id": "u1", "name": "Read", "input": {"file_path": "/x/a.rs"}}]}}).to_string(),
            json!({"type": "assistant", "message": {"id": "m1", "content": []}}).to_string(),
            json!({"type": "user", "message": {"content": [{"type": "tool_result", "tool_use_id": "u1", "content": format!("{long_lines}\n{pem_begin}\nsecretbody\n{pem_end}\nBlueFjord secret")}]}})
                .to_string(),
            json!({"type": "assistant", "message": {"id": "m2", "content": [{"type": "text", "text": "Fixed it."}]}}).to_string(),
        ];
        fs::write(&claude_file, claude_lines.join("\n")).unwrap();
        let md = export_claude(&claude_file, &words).unwrap().unwrap();
        assert!(md.starts_with("## Conversation\n\n"));
        assert!(!md.contains(&fake_key) && !md.contains("secretbody") && !md.contains("BlueFjord") && !md.contains("hidden meta") && !md.contains("sidechain"));
        let p_you = md.find("### You").unwrap();
        let p_agent1 = md.find("### Agent").unwrap();
        let p_tool = md.find("- Read: /x/a.rs").unwrap();
        let p_res = md.find("Tool result (Read):").unwrap();
        let p_cut = md.find("(4 more lines,").unwrap();
        let p_done = md.find("Fixed it.").unwrap();
        assert!(p_you < p_agent1 && p_agent1 < p_tool && p_tool < p_res && p_res < p_cut && p_cut < p_done, "{md}");
        assert!(md.contains("line 6") && !md.contains("line 7"), "long tool result is cut after 6 lines: {md}");
        // empty Claude transcript -> None
        let empty = dir.join("empty.jsonl");
        fs::write(&empty, "").unwrap();
        assert_eq!(export_claude(&empty, &words).unwrap(), None);
        assert!(export_claude(&dir.join("missing.jsonl"), &words).is_err());

        // 2. agy: USER_INPUT, PLANNER_RESPONSE (text + tool_calls), GENERIC (cut result)
        let agy_file = dir.join("agy.jsonl");
        let agy_lines = [
            json!({"type": "USER_INPUT", "step_index": 0, "content": "run tests"}).to_string(),
            json!({"type": "PLANNER_RESPONSE", "step_index": 1, "content": "Running now.", "tool_calls": [{"name": "run_command", "args": {"CommandLine": "cargo test"}}]}).to_string(),
            json!({"type": "GENERIC", "step_index": 2, "content": format!("{long_lines}\nTOKEN={fake_key}")}).to_string(),
            json!({"type": "PLANNER_RESPONSE", "step_index": 3, "content": "All passed.", "tool_calls": []}).to_string(),
        ];
        fs::write(&agy_file, agy_lines.join("\n")).unwrap();
        let agy_md = export_agy(&agy_file, &words).unwrap().unwrap();
        assert!(!agy_md.contains(&fake_key));
        let a_you = agy_md.find("run tests").unwrap();
        let a_say = agy_md.find("Running now.").unwrap();
        let a_call = agy_md.find("- run_command: cargo test").unwrap();
        let a_res = agy_md.find("Tool result (run_command):").unwrap();
        let a_cut = agy_md.find("(4 more lines,").unwrap();
        let a_end = agy_md.find("All passed.").unwrap();
        assert!(a_you < a_say && a_say < a_call && a_call < a_res && a_res < a_cut && a_cut < a_end, "{agy_md}");

        // 3. Hermes: user, assistant tool_calls, long single-line tool result, assistant reply, secret skipped
        let hermes_v = json!({
            "id": "local-1",
            "messages": [
                {"role": "user", "content": "check status"},
                {"role": "assistant", "content": null, "tool_calls": [{"id": "c1", "function": {"name": "terminal", "arguments": "{\"command\": \"git status\"}"}}]},
                {"role": "tool", "tool_call_id": "c1", "tool_name": "terminal", "content": format!("{}\n{}", "x".repeat(800), fake_key)},
                {"role": "assistant", "content": "Clean."}
            ]
        });
        let h_md = export_hermes(&hermes_v, &words).unwrap();
        assert!(!h_md.contains(&fake_key));
        let h_you = h_md.find("check status").unwrap();
        let h_call = h_md.find("- terminal: git status").unwrap();
        let h_res = h_md.find("Tool result (terminal):").unwrap();
        let h_cut = h_md.find("(200 characters left out)").unwrap();
        let h_end = h_md.find("Clean.").unwrap();
        assert!(h_you < h_call && h_call < h_res && h_res < h_cut && h_cut < h_end, "{h_md}");
        assert_eq!(export_hermes(&json!({"id": "local-empty", "messages": []}), &words), None);

        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn conversation_record_selection_ignores_other_sessions_in_same_folder() {
        let dir = std::env::temp_dir().join(format!("hi-ai-export-pick-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();

        // Claude: two sessions in the same project folder; allowed_in checks only the named file and never picks the other
        let proj = dir.join("claude/projects/-work");
        fs::create_dir_all(&proj).unwrap();
        let s1 = proj.join("s1.jsonl");
        let s2 = proj.join("s2.jsonl");
        fs::write(&s1, json!({"type": "user", "message": {"content": "from session 1"}}).to_string()).unwrap();
        fs::write(&s2, json!({"type": "user", "message": {"content": "from session 2"}}).to_string()).unwrap();
        let picked = allowed_in(s1.to_str().unwrap(), &dir.join("claude/projects")).unwrap();
        assert_eq!(picked, fs::canonicalize(&s1).unwrap());
        let md = export_claude(&picked, &[]).unwrap().unwrap();
        assert!(md.contains("from session 1") && !md.contains("from session 2"));
        assert_eq!(allowed_in(dir.join("outside.jsonl").to_str().unwrap(), &dir.join("claude/projects")), None);

        // agy: two conversations under the same brain folder; the terminal log picks only its own cascade_id
        let agy_root = dir.join("agy");
        let id1 = "11111111-1111-1111-1111-111111111111";
        let id2 = "22222222-2222-2222-2222-222222222222";
        for (id, msg) in [(id1, "agy one"), (id2, "agy two")] {
            let p = agy_root.join("brain").join(id).join(".system_generated/logs");
            fs::create_dir_all(&p).unwrap();
            fs::write(p.join("transcript_full.jsonl"), json!({"type": "USER_INPUT", "step_index": 0, "content": msg}).to_string()).unwrap();
        }
        let log1 = dir.join("card1.log");
        fs::write(&log1, format!("cascade_id:{id1} ok")).unwrap();
        let p1 = agy_transcript_in(&log1, &agy_root).unwrap();
        let md1 = export_agy(&p1, &[]).unwrap().unwrap();
        assert!(md1.contains("agy one") && !md1.contains("agy two"));
        assert_eq!(agy_transcript_in(&dir.join("no-log.log"), &agy_root), None);

        // Hermes: another session in the same folder on another tty (or older) is never used
        let h_root = dir.join("hermes");
        let work = dir.join("proj");
        fs::create_dir_all(h_root.join("terminal-sessions")).unwrap();
        fs::create_dir_all(&work).unwrap();
        fs::write(h_root.join("terminal-sessions/tty-dev-pts-9"), json!({"session_id": "other-session", "cwd": work, "ts": 5000.0}).to_string()).unwrap();
        assert_eq!(hermes_id(&h_root, Path::new("/dev/pts/10"), &work, 1000), None);
        fs::write(h_root.join("terminal-sessions/tty-dev-pts-10"), json!({"session_id": "old-session", "cwd": work, "ts": 900.0}).to_string()).unwrap();
        assert_eq!(hermes_id(&h_root, Path::new("/dev/pts/10"), &work, 1000), None);

        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn hermes_anchor_count_sets_context_now_and_falls_back_to_estimate() {
        let with_anchor = json!({
            "id": "h1",
            "model": "q",
            "input_tokens": 5000,
            "output_tokens": 50,
            "model_config": {"_usage_anchor": {"prompt_tokens": 3666, "completion_tokens": 9}},
            "messages": [{"role": "user", "content": "hi"}, {"role": "assistant", "content": "hello"}]
        });
        let s = from_hermes(&with_anchor);
        assert_eq!(s.context_now, 3675);
        assert!(s.window.is_none());
        assert!(serde_json::to_value(&s).unwrap().get("window").is_none());

        let without_anchor = json!({
            "id": "h2",
            "model": "q",
            "input_tokens": 2000,
            "output_tokens": 20,
            "messages": [{"role": "user", "content": "hi"}, {"role": "assistant", "content": "hello"}]
        });
        let est = from_hermes(&without_anchor);
        assert_eq!(est.context_now, 2000);
    }

    #[test]
    fn agy_session_sets_model_and_window_from_table() {
        let dir = std::env::temp_dir().join(format!("hi-ai-session-agy-win-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let f = dir.join("agy.jsonl");
        let lines = [
            json!({"type": "USER_INPUT", "step_index": 0, "content": "hi"}).to_string(),
            json!({"type": "PLANNER_RESPONSE", "step_index": 1, "model": "gemini-3.8-flash-low", "input_tokens": 11747, "cache_read_tokens": 0, "output_tokens": 20, "tool_calls": []}).to_string(),
        ];
        fs::write(&f, lines.join("\n")).unwrap();
        let s = read_agy(&f).unwrap();
        assert_eq!(s.model.as_deref(), Some("gemini-3.8-flash-low"));
        assert_eq!(s.context_now, 11747);
        assert_eq!(s.window, Some(1_048_576));

        let unknown = dir.join("agy-unknown.jsonl");
        let lines = [
            json!({"type": "USER_INPUT", "step_index": 0, "content": "hi"}).to_string(),
            json!({"type": "PLANNER_RESPONSE", "step_index": 1, "model": "unknown-model", "input_tokens": 500, "cache_read_tokens": 100, "output_tokens": 10, "tool_calls": []}).to_string(),
        ];
        fs::write(&unknown, lines.join("\n")).unwrap();
        let u = read_agy(&unknown).unwrap();
        assert_eq!(u.model.as_deref(), Some("unknown-model"));
        assert_eq!(u.context_now, 600);
        assert_eq!(u.window, None);

        fs::remove_dir_all(&dir).unwrap();
    }
}
