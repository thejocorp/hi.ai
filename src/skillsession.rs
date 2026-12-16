//! S132: which skills one Claude Code session loaded, how each came in (the agent picked it, the person typed it),
//! what each cost, whether hi.ai's usage watch rule was added and why, and the start load against the watch's cap.
//! Read from the session log only; nothing is sent anywhere.

use crate::budget::{estimate, Session};
use axum::{
    extract::Query,
    http::StatusCode,
    response::{IntoResponse, Response},
    Json,
};
use serde::{de::IgnoredAny, Deserialize, Serialize};
use serde_json::json;
use std::{
    fs,
    io::{BufRead, BufReader},
    path::Path,
};

const SKILL_BODY: &str = "Base directory for this skill: ";
const WATCH_MARK: &str = "Usage watch. hi.ai adds this because ";

#[derive(Deserialize)]
#[serde(untagged)]
enum Content {
    Text(String),
    Blocks(Vec<Block>),
    Strings(Vec<String>),
    Other(IgnoredAny),
}

impl Content {
    fn text(&self) -> String {
        match self {
            Self::Text(t) => t.clone(),
            Self::Blocks(b) => b.iter().filter_map(|b| b.text.as_deref()).collect::<Vec<_>>().join("\n"),
            Self::Strings(s) => s.join("\n"),
            Self::Other(_) => String::new(),
        }
    }
}

#[derive(Deserialize)]
struct Block {
    #[serde(default)]
    text: Option<String>,
}

#[derive(Deserialize)]
struct Message {
    #[serde(default)]
    content: Option<Content>,
}

#[derive(Deserialize)]
struct Attachment {
    #[serde(rename = "type", default)]
    kind: String,
    #[serde(default)]
    names: Vec<IgnoredAny>,
    #[serde(rename = "skillCount", default)]
    skill_count: Option<usize>,
    #[serde(default)]
    content: Option<Content>,
}

#[derive(Deserialize)]
struct Line {
    #[serde(rename = "type", default)]
    kind: String,
    #[serde(rename = "isMeta", default)]
    meta: Option<bool>,
    #[serde(rename = "sourceToolUseID", default)]
    source: Option<String>,
    #[serde(default)]
    attachment: Option<Attachment>,
    #[serde(default)]
    message: Option<Message>,
}

#[derive(Serialize, Debug, PartialEq)]
pub struct Loaded {
    pub name: String,
    /// "agent": it picked the skill from its one line; "typed": the person typed /name
    pub how: &'static str,
    pub tokens: u64,
    pub times: usize,
}

#[derive(Serialize, Debug, Default, PartialEq)]
pub struct Read {
    /// skills listed by name and one line at the start
    pub listed: Option<usize>,
    pub skills: Vec<Loaded>,
    /// why the usage watch rule went in, when it did
    pub watch: Option<String>,
}

pub fn read(path: &Path) -> Read {
    let mut r = Read::default();
    let Ok(file) = fs::File::open(path) else { return r };
    for line in BufReader::new(file).lines().map_while(Result::ok) {
        let Ok(l) = serde_json::from_str::<Line>(&line) else { continue };
        if let Some(a) = &l.attachment {
            match a.kind.as_str() {
                "skill_listing" => r.listed = Some(a.skill_count.unwrap_or(a.names.len())),
                "hook_additional_context" => {
                    let text = a.content.as_ref().map(Content::text).unwrap_or_default();
                    if let Some(rest) = text.split_once(WATCH_MARK).map(|(_, r)| r) {
                        r.watch = rest.split_once(". ").map(|(why, _)| why.to_string());
                    }
                }
                _ => {}
            }
        }
        let text = l.message.as_ref().and_then(|m| m.content.as_ref()).map(Content::text).unwrap_or_default();
        if l.kind != "user" || l.meta != Some(true) || !text.starts_with(SKILL_BODY) {
            continue;
        }
        let folder = text[SKILL_BODY.len()..].lines().next().unwrap_or_default();
        let name = folder.trim_end_matches('/').rsplit('/').next().unwrap_or(folder).to_string();
        let how = if l.source.is_some() { "agent" } else { "typed" };
        match r.skills.iter_mut().find(|s| s.name == name && s.how == how) {
            Some(s) => (s.tokens, s.times) = (s.tokens + estimate(&text), s.times + 1),
            None => r.skills.push(Loaded { name, how, tokens: estimate(&text), times: 1 }),
        }
    }
    r.skills.sort_by_key(|s| std::cmp::Reverse(s.tokens));
    r
}

#[derive(Deserialize)]
struct Q {
    #[serde(default)]
    session: String,
}

async fn session_route(Query(q): Query<Q>) -> Response {
    let wanted = q.session.clone();
    let found = tokio::task::spawn_blocking(move || {
        let sessions: Vec<Session> = crate::budget::sessions(&crate::budget::claude_home());
        sessions.into_iter().find(|s| wanted.is_empty() || s.id.starts_with(&wanted)).map(|s| {
            let r = read(&s.path);
            (s, r)
        })
    })
    .await
    .ok()
    .flatten();
    let Some((s, found)) = found else {
        let none = json!({"session": null, "error": "No Claude Code session log was found."});
        // no log yet on a new computer is a state; a named session that is not there is a missing thing
        return if q.session.is_empty() { Json(none).into_response() } else { (StatusCode::NOT_FOUND, Json(none)).into_response() };
    };
    let cap = u64::from(crate::skillwatch::load().cap) * 1000;
    Json(json!({"session": s, "cap": cap, "over": cap > 0 && s.start > cap, "listed": found.listed, "skills": found.skills, "watch": found.watch})).into_response()
}

/// this module's routes; main.rs merges them into the listener, behind its doors
pub(crate) fn routes() -> axum::Router<std::sync::Arc<crate::App>> {
    axum::Router::new().route("/skills/session.json", axum::routing::get(session_route))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_session_log_tells_which_skills_loaded_how_and_why_the_watch_came_in() {
        let d = crate::agent::tests::tmp("skillsession");
        let log = d.join("s.jsonl");
        let body = |src: Option<&str>, name: &str| {
            json!({"type": "user", "isMeta": true, "sourceToolUseID": src, "message": {"content": [{"type": "text", "text": format!("{SKILL_BODY}/home/x/.claude/skills/{name}\n\n# {name}\n{}", "word ".repeat(80))}]}}).to_string()
        };
        let lines = [
            json!({"type": "attachment", "attachment": {"type": "skill_listing", "names": ["a", "b"], "skillCount": 42}}).to_string(),
            json!({"type": "attachment", "attachment": {"type": "hook_additional_context", "content": [format!("{WATCH_MARK}this session starts a helper agent. Check the usage")]}}).to_string(),
            json!({"type": "assistant", "message": {"content": [{"type": "tool_use", "name": "Bash", "input": {"command": "ls"}}]}}).to_string(),
            body(Some("toolu_1"), "session-peek"),
            body(Some("toolu_2"), "session-peek"),
            body(None, "handoff"),
            json!({"type": "user", "message": {"content": format!("{SKILL_BODY}typed by the person, not a skill")}}).to_string(),
            "not json".into(),
        ];
        fs::write(&log, lines.join("\n")).unwrap();
        let r = read(&log);
        assert_eq!(r.listed, Some(42));
        assert_eq!(r.watch.as_deref(), Some("this session starts a helper agent"));
        let names: Vec<(&str, &str, usize)> = r.skills.iter().map(|s| (s.name.as_str(), s.how, s.times)).collect();
        assert_eq!(names, [("session-peek", "agent", 2), ("handoff", "typed", 1)]);
        assert!(r.skills[0].tokens > r.skills[1].tokens && r.skills[1].tokens > 80);
        assert_eq!(read(&d.join("missing.jsonl")), Read::default());
    }
}
