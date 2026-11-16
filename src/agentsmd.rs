//! S63: the project's AGENTS.md, edited on Skills & Hooks, and the end of session question. hi.ai asks the agent in a
//! pane "What one line in AGENTS.md would have prevented the mistake you made today?", reads the answer from the
//! agent's own transcript (Claude Code reports it through its hooks), and adds the line only after the person's yes.

use crate::{board, App};
use axum::{
    extract::{Path as UrlPath, Query, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
    sync::Arc,
};

/// the question hi.ai asks the agent, then the one rule that lets hi.ai read the answer
const QUESTION: &str = "What one line in AGENTS.md would have prevented the mistake you made today?";
const ASK: &str = "What one line in AGENTS.md would have prevented the mistake you made today? Answer with that one line only, or with the word none.";

fn file(folder: &Path) -> PathBuf {
    folder.join("AGENTS.md")
}

/// picks the root rules filename for `agent` from the places settings or catalogue (never trusts user input as a path)
pub fn rules_for_agent(agent: Option<&str>) -> (String, bool, Option<String>) {
    let Some(bin) = agent.filter(|s| !s.is_empty()) else {
        return ("AGENTS.md".into(), true, None);
    };
    let places = crate::catalog::resolved_places(bin);
    let cat = crate::catalog::find(bin);
    let agent_name = cat.as_ref().map(|c| c.name.to_string()).or_else(|| Some(bin.to_string()));
    let Some(raw) = places.rules else {
        return ("AGENTS.md".into(), false, agent_name);
    };
    let name = raw.split(" and ").flat_map(|p| p.split(" or ")).map(str::trim).find(|p| !p.is_empty() && !p.contains('/') && !p.contains('*') && !p.contains(' ')).unwrap_or("AGENTS.md").to_string();
    (name, true, agent_name)
}

/// replaces the file in one step, so an agent reading it never sees half of it
fn write(path: &Path, text: &str) -> Result<(), String> {
    let tmp = path.with_extension("md.hi-ai.tmp");
    fs::write(&tmp, text).and_then(|_| fs::rename(&tmp, path)).map_err(|e| {
        let _ = fs::remove_file(&tmp);
        format!("Cannot write {}: {e}", path.display())
    })
}

/// the whole file, only while it is still what the person opened
pub fn save_for(folder: &Path, agent: Option<&str>, text: &str, seen: &str) -> Result<PathBuf, String> {
    let (name, _, _) = rules_for_agent(agent);
    let path = folder.join(&name);
    if fs::read_to_string(&path).unwrap_or_default() != seen {
        return Err(format!("{name} changed since you opened it. Load it again; your text stays in the box until then."));
    }
    write(&path, text)?;
    Ok(path)
}

/// the whole file, only while it is still what the person opened
#[cfg(test)]
pub fn save(folder: &Path, text: &str, seen: &str) -> Result<PathBuf, String> {
    save_for(folder, None, text, seen)
}

/// the checks of one line of rules text: the same for a new line and for an edited one
fn clean_line(line: &str) -> Result<String, String> {
    let line = line.trim().trim_start_matches(['-', '*']).trim();
    if line.is_empty() || line.eq_ignore_ascii_case("none") {
        return Err("There is no line to add.".into());
    }
    if line.contains(['\n', '\r']) || line.chars().count() > 400 {
        return Err("Add one line of at most 400 characters.".into());
    }
    Ok(line.to_string())
}

/// one line at the end, as a list item
pub fn add_line(folder: &Path, line: &str) -> Result<PathBuf, String> {
    let line = clean_line(line)?;
    let path = file(folder);
    let mut text = fs::read_to_string(&path).unwrap_or_default();
    if !text.is_empty() && !text.ends_with('\n') {
        text.push('\n');
    }
    text.push_str(&format!("- {line}\n"));
    write(&path, &text)?;
    Ok(path)
}

/// one rule line changed in place (the line at index `at`): only while the file is still what the person opened
pub fn edit_line(folder: &Path, agent: Option<&str>, at: usize, line: &str, seen: &str) -> Result<(PathBuf, String), String> {
    let (name, _, _) = rules_for_agent(agent);
    let path = folder.join(&name);
    let text = fs::read_to_string(&path).unwrap_or_default();
    if text != seen {
        return Err(format!("{name} changed since you opened it. Load it again; your text stays in the box until then."));
    }
    let line = clean_line(line)?;
    let mut lines: Vec<String> = text.split_inclusive('\n').map(String::from).collect();
    match lines.get(at) {
        Some(old) if old.trim_start().starts_with(['-', '*']) => {}
        _ => return Err("Only a rule line, one that starts with a dash, can be changed here.".into()),
    }
    lines[at] = format!("- {line}\n");
    let new = lines.concat();
    write(&path, &new)?;
    Ok((path, new))
}

#[derive(serde::Deserialize)]
pub struct LineEditReq {
    at: usize,
    text: String,
    seen: String,
    agent: Option<String>,
}

pub async fn put_line(State(app): State<Arc<App>>, headers: HeaderMap, Json(r): Json<LineEditReq>) -> Response {
    if let Err(e) = board::guard(&app, &headers) {
        return e.into_response();
    }
    match edit_line(&crate::projects::folder(), r.agent.as_deref(), r.at, &r.text, &r.seen) {
        Ok((p, text)) => Json(json!({"path": p.display().to_string(), "text": text})).into_response(),
        Err(e) => fail(StatusCode::CONFLICT, e),
    }
}

/// the text parts of a transcript message: a string, or the "text" items of a list (tool results are not text)
fn text_of(c: &Value) -> String {
    match c {
        Value::String(s) => s.clone(),
        Value::Array(a) => a.iter().filter(|i| i["type"] == "text").filter_map(|i| i["text"].as_str()).collect::<Vec<_>>().join("\n"),
        _ => String::new(),
    }
}

/// the agent's answer to the newest question in a Claude Code transcript: the last line of the last text it wrote
/// after it, until the person writes something else
fn answer_in(transcript: &str) -> Option<String> {
    let (mut after, mut answer) = (false, None);
    for v in transcript.lines().filter_map(|l| serde_json::from_str::<Value>(l).ok()) {
        let text = text_of(&v["message"]["content"]);
        match v["type"].as_str() {
            Some("user") if text.contains(QUESTION) => (after, answer) = (true, None),
            Some("user") if !text.trim().is_empty() => after = false,
            Some("assistant") if after => {
                if let Some(l) = text.lines().rev().map(str::trim).find(|l| !l.is_empty()) {
                    answer = Some(l.trim_matches(['`', '"', '*']).trim().to_string());
                }
            }
            _ => {}
        }
    }
    answer
}

fn fail(code: StatusCode, msg: impl Into<String>) -> Response {
    (code, Json(json!({"error": msg.into()}))).into_response()
}

pub async fn get(State(app): State<Arc<App>>, headers: HeaderMap, Query(q): Query<HashMap<String, String>>) -> Response {
    if let Err(e) = board::guard_read(&app, &headers) {
        return e.into_response();
    }
    let (filename, agent_reads, agent_name) = rules_for_agent(q.get("agent").map(String::as_str));
    let path = crate::projects::folder().join(&filename);
    let text = fs::read_to_string(&path).ok();
    Json(json!({
        "path": path.display().to_string(),
        "filename": filename,
        "agent_reads": agent_reads,
        "agent_name": agent_name,
        "exists": text.is_some(),
        "text": text.unwrap_or_default(),
        "max": crate::hygiene::RULES_MAX,
    }))
    .into_response()
}

#[derive(serde::Deserialize)]
pub struct SaveReq {
    text: String,
    seen: String,
    #[serde(default)]
    agent: Option<String>,
}

pub async fn put(State(app): State<Arc<App>>, headers: HeaderMap, Json(r): Json<SaveReq>) -> Response {
    if let Err(e) = board::guard(&app, &headers) {
        return e.into_response();
    }
    match save_for(&crate::projects::folder(), r.agent.as_deref(), &r.text, &r.seen) {
        Ok(p) => Json(json!({"path": p.display().to_string()})).into_response(),
        Err(e) => fail(StatusCode::CONFLICT, e),
    }
}

fn card_of(app: &App, id: &str) -> Option<board::Card> {
    app.board.cards().into_iter().find(|c| c.id == id)
}

/// types the question into the card's terminal
pub async fn ask(State(app): State<Arc<App>>, UrlPath(id): UrlPath<String>, headers: HeaderMap) -> Response {
    if let Err(e) = board::guard(&app, &headers) {
        return e.into_response();
    }
    if card_of(&app, &id).is_none() {
        return fail(StatusCode::NOT_FOUND, "No such card.");
    }
    match app.board.term(&id).filter(|t| t.exit_code().is_none()) {
        Some(t) => {
            board::paste(&t, ASK).await;
            StatusCode::NO_CONTENT.into_response()
        }
        None => fail(StatusCode::CONFLICT, "That terminal has ended."),
    }
}

/// the answer so far: {answer, done} from the transcript, or {transcript: false} for an agent that reports none
pub async fn lesson(State(app): State<Arc<App>>, UrlPath(id): UrlPath<String>, headers: HeaderMap) -> Response {
    if let Err(e) = board::guard_read(&app, &headers) {
        return e.into_response();
    }
    let Some(c) = card_of(&app, &id) else { return fail(StatusCode::NOT_FOUND, "No such card.") };
    let folder = c.folder.as_deref().map(crate::projects::expand);
    let answer = c.transcript.as_deref().and_then(crate::session::allowed).and_then(|p| fs::read_to_string(p).ok()).and_then(|t| answer_in(&t));
    Json(json!({
        "transcript": c.transcript.is_some(),
        "file": folder.map(|f| file(&f).display().to_string()),
        "answer": answer,
        // the turn ended: Claude Code's Stop hook marks the card idle
        "done": c.idle && answer.is_some(),
    }))
    .into_response()
}

#[derive(serde::Deserialize)]
pub struct LineReq {
    line: String,
}

pub async fn add(State(app): State<Arc<App>>, UrlPath(id): UrlPath<String>, headers: HeaderMap, Json(r): Json<LineReq>) -> Response {
    if let Err(e) = board::guard(&app, &headers) {
        return e.into_response();
    }
    let Some(c) = card_of(&app, &id) else { return fail(StatusCode::NOT_FOUND, "No such card.") };
    let Some(folder) = c.folder.as_deref().map(crate::projects::expand) else { return fail(StatusCode::BAD_REQUEST, "This terminal has no project folder.") };
    match add_line(&folder, &r.line) {
        Ok(p) => Json(json!({"path": p.display().to_string()})).into_response(),
        Err(e) => fail(StatusCode::BAD_REQUEST, e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_lesson_is_read_from_the_answer_and_added_only_as_one_line() {
        let q = |t: &str| json!({"type": "user", "message": {"content": t}}).to_string();
        let a = |t: &str| json!({"type": "assistant", "message": {"content": [{"type": "text", "text": t}]}}).to_string();
        let tool = json!({"type": "user", "message": {"content": [{"type": "tool_result", "content": "ok"}]}}).to_string();
        let log = [q("fix it"), a("Done."), q(ASK), a("Thinking."), tool.clone(), a("Here it is:\n`Run cargo test before you say done.`")].join("\n");
        assert_eq!(answer_in(&log).as_deref(), Some("Run cargo test before you say done."));
        assert_eq!(answer_in(&[q("fix it"), a("Done.")].join("\n")), None, "no question, no answer");
        assert_eq!(answer_in(&[q(ASK), a("x"), q("something else"), a("y")].join("\n")).as_deref(), Some("x"), "the person moved on");
        let d = crate::agent::tests::tmp("agentsmd");
        assert!(add_line(&d, "none").is_err() && add_line(&d, "a\nb").is_err() && !file(&d).exists());
        fs::write(file(&d), "# Rules\n- Keep it short.").unwrap();
        add_line(&d, "- Run cargo test before you say done.").unwrap();
        assert_eq!(fs::read_to_string(file(&d)).unwrap(), "# Rules\n- Keep it short.\n- Run cargo test before you say done.\n");
        let now = fs::read_to_string(file(&d)).unwrap();
        assert!(save(&d, "x", "an older text").unwrap_err().contains("changed since"));
        save(&d, "# Rules\n", &now).unwrap();
        assert_eq!(fs::read_to_string(file(&d)).unwrap(), "# Rules\n");
        assert!(!d.join("AGENTS.md.hi-ai.tmp").exists());
        assert_eq!(rules_for_agent(Some("claude")), ("CLAUDE.md".to_string(), true, Some("Claude Code".to_string())));
        assert_eq!(rules_for_agent(Some("gemini")), ("GEMINI.md".to_string(), true, Some("Gemini CLI".to_string())));
        assert_eq!(rules_for_agent(Some("hermes")), ("AGENTS.md".to_string(), true, Some("Hermes Agent".to_string())));
        assert_eq!(rules_for_agent(Some("aider")), ("AGENTS.md".to_string(), false, Some("Aider".to_string())));
        save_for(&d, Some("claude"), "# Claude\n", "").unwrap();
        assert_eq!(fs::read_to_string(d.join("CLAUDE.md")).unwrap(), "# Claude\n");
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn an_edited_rule_line_gets_the_checks_of_a_new_line_and_only_that_line_changes() {
        // Jo, 16 Nov: rules could not be edited, only switched; a line is now edited in place
        let d = crate::agent::tests::tmp("agentsmd-edit");
        fs::write(file(&d), "# Rules\n- Keep it short.\n- Run cargo test.\n").unwrap();
        let seen = fs::read_to_string(file(&d)).unwrap();
        assert!(edit_line(&d, None, 1, "a\nb", &seen).is_err(), "two lines are refused");
        assert!(edit_line(&d, None, 1, "  ", &seen).is_err(), "an empty line is refused");
        assert!(edit_line(&d, None, 1, &"x".repeat(401), &seen).is_err(), "more than 400 characters is refused");
        assert!(edit_line(&d, None, 0, "Changed.", &seen).is_err(), "a heading is not a rule line");
        assert!(edit_line(&d, None, 9, "Changed.", &seen).is_err(), "a line that is not there is refused");
        assert!(edit_line(&d, None, 1, "Changed.", "an older text").unwrap_err().contains("changed since"));
        let (_, now) = edit_line(&d, None, 1, "- Keep it very short.", &seen).unwrap();
        assert_eq!(now, "# Rules\n- Keep it very short.\n- Run cargo test.\n");
        assert_eq!(fs::read_to_string(file(&d)).unwrap(), now);
        let _ = fs::remove_dir_all(&d);
    }
}
