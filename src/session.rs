//! What a Claude Code session spends, turn by turn, read from its own transcript (the JSONL file its hooks name).
//! Each answer's usage block gives the exact context size of that turn; the growth since the turn before is split
//! over what came in between (tool results, the person's messages, reminders) by their size in characters.

use serde::Serialize;
use serde_json::Value;
use std::{
    collections::{HashMap, HashSet},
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

#[derive(Serialize, Debug, Default)]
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
    let pick = ["file_path", "command", "pattern", "url", "query", "description", "skill", "prompt"];
    let s = pick.iter().find_map(|k| input[*k].as_str()).unwrap_or_default();
    let home = crate::budget::home_dir().display().to_string();
    let s = s.replace(&home, "~");
    if s.is_empty() {
        name.to_string()
    } else {
        short(&s, 70)
    }
}

/// Reads the transcript; lines that do not parse are skipped, so a file still being written is fine.
pub fn read(path: &Path) -> Result<Session, String> {
    let f = fs::File::open(path).map_err(|e| format!("cannot read the session file: {e}"))?;
    let mut s = Session { path: path.display().to_string(), ..Default::default() };
    // tool_use id -> (tool name, hint)
    let mut calls: HashMap<String, (String, String)> = HashMap::new();
    let mut pending: Vec<(String, String, usize)> = vec![];
    let mut seen: HashSet<String> = HashSet::new();
    let mut last_out = 0u64;
    for line in BufReader::new(f).lines().map_while(Result::ok) {
        let Ok(d) = serde_json::from_str::<Value>(&line) else { continue };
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
                        added.push(Added { what: what.clone(), detail: detail.clone(), tokens: (rest as f64 * *n as f64 / total as f64).round() as u64 });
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
    Ok(s)
}

/// where Claude Code keeps its transcripts
pub fn projects_dir() -> PathBuf {
    crate::budget::claude_home().join("projects")
}

/// only a .jsonl file under the agent's own projects folder may be read, whatever a hook claims
/// The file may not exist yet when the first hook names it, so its folder is checked.
pub fn allowed(p: &str) -> Option<PathBuf> {
    let p = Path::new(p);
    let dir = fs::canonicalize(p.parent()?).ok()?;
    let root = fs::canonicalize(projects_dir()).ok()?;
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

#[cfg(test)]
mod tests {
    use super::*;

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
}
