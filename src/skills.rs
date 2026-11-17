//! S63: one list of the skills every agent here can load, and a link (never a copy) to give one agent another's
//! skill. The places, read on this computer and in Hermes's --help on 14 Nov 2026: the shared folder ~/.agents/skills
//! (where skills several agents use live; Claude Code and Hermes link to it), Claude Code's skills folder, Hermes's
//! $HERMES_HOME/skills (skills sit in category folders there), and the same three inside the project. Hermes loads a
//! project's skills only after `hermes skills trust`.

use crate::{
    board,
    budget::{find, front, is_skill},
    App,
};
use axum::{
    extract::{Query, State},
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

pub struct Place {
    /// "shared", "claude" or "hermes"
    pub agent: &'static str,
    /// "you" or "project"
    pub scope: &'static str,
    pub dir: PathBuf,
}

impl Place {
    pub fn key(&self) -> String {
        format!("{}/{}", self.agent, self.scope)
    }
}

pub fn places(home: &Path, claude: &Path, hermes: &Path, project: Option<&Path>) -> Vec<Place> {
    let mut v = vec![
        Place { agent: "shared", scope: "you", dir: home.join(".agents/skills") },
        Place { agent: "claude", scope: "you", dir: claude.join("skills") },
        Place { agent: "hermes", scope: "you", dir: hermes.join("skills") },
    ];
    if let Some(p) = project.filter(|p| *p != home) {
        for (agent, rel) in [("shared", ".agents/skills"), ("claude", ".claude/skills"), ("hermes", ".hermes/skills")] {
            v.push(Place { agent, scope: "project", dir: p.join(rel) });
        }
    }
    v
}

pub fn places_default() -> Vec<Place> {
    places_for(crate::projects::here())
}

/// the places of every agent that is here, and the project's own when one is given
pub fn places_for(project: Option<PathBuf>) -> Vec<Place> {
    let home = crate::budget::home_dir();
    let hermes = std::env::var_os("HERMES_HOME").map_or_else(|| home.join(".hermes"), PathBuf::from);
    let path = std::env::var_os("PATH").unwrap_or_default();
    let mut v = places(&home, &crate::budget::claude_home(), &hermes, project.as_deref());
    let (custom_places, _) = crate::catalog::load_places(&crate::catalog::places_path());
    for c in crate::catalog::all() {
        let rel_opt = custom_places.get(c.bin).and_then(|p| p.skills.as_deref()).or(c.skills);
        let Some(rel) = rel_opt else { continue };
        if matches!(c.bin, "claude" | "hermes") || rel == ".agents/skills" {
            continue;
        }
        if let Some(sub) = rel.strip_prefix("~/") {
            v.push(Place { agent: c.bin, scope: "you", dir: home.join(sub) });
        } else {
            v.push(Place { agent: c.bin, scope: "you", dir: home.join(rel) });
            if let Some(p) = project.as_deref().filter(|p| *p != home) {
                v.push(Place { agent: c.bin, scope: "project", dir: p.join(rel) });
            }
        }
    }
    // an agent that is not here gets no place: no link into an agent that is not installed
    v.retain(|p| p.agent == "shared" || p.dir.exists() || crate::verify::installed(p.agent, &path));
    v
}

/// a link somewhere between the place's folder and the skill folder: the agent reaches it through a link
fn through_link(place: &Path, dir: &Path) -> bool {
    dir.ancestors().take_while(|a| *a != place).any(|a| fs::symlink_metadata(a).is_ok_and(|m| m.file_type().is_symlink()))
}

/// every skill folder (one with a SKILL.md) by its real folder, with how each place reaches it: "here" (the folder
/// itself) or "link"; a second folder of the same name is a copy and is counted
pub fn scan(places: &[Place]) -> Vec<Value> {
    let mut rows: Vec<(PathBuf, Value)> = vec![];
    for pl in places {
        let mut files = vec![];
        find(&pl.dir, 3, &is_skill, &mut files);
        for f in files {
            let Some(dir) = f.parent() else { continue };
            let real = fs::canonicalize(dir).unwrap_or_else(|_| dir.to_path_buf());
            let how = if through_link(&pl.dir, dir) { "link" } else { "here" };
            let i = match rows.iter().position(|(r, _)| *r == real) {
                Some(i) => i,
                None => {
                    let text = fs::read_to_string(real.join("SKILL.md")).unwrap_or_default();
                    let (_, desc) = front(&text);
                    let name = real.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                    let problems = crate::hygiene::check_skill(&real.join("SKILL.md"), "").problems;
                    rows.push((real.clone(), json!({"name": name, "description": desc.unwrap_or_default(), "real": real.display().to_string(), "problems": problems, "at": {}})));
                    rows.len() - 1
                }
            };
            rows[i].1["at"][pl.key()] = json!(how);
        }
    }
    let mut out: Vec<Value> = rows.into_iter().map(|(_, v)| v).collect();
    for i in 0..out.len() {
        let copies = out.iter().filter(|o| o["name"] == out[i]["name"]).count() - 1;
        out[i]["copies"] = json!(copies);
    }
    out.sort_by(|a, b| a["name"].as_str().cmp(&b["name"].as_str()).then(a["real"].as_str().cmp(&b["real"].as_str())));
    out
}

/// links a skill folder into a place under its own name; never over anything that is there, read back after
pub fn link(real: &Path, to: &Place) -> Result<PathBuf, String> {
    let name = real.file_name().ok_or("That is not a skill folder.")?;
    if !real.join("SKILL.md").is_file() {
        return Err("That is not a skill folder.".into());
    }
    let at = to.dir.join(name);
    if fs::symlink_metadata(&at).is_ok() {
        return Err(format!("{} already has something called {}; hi.ai leaves it as it is.", to.dir.display(), name.to_string_lossy()));
    }
    fs::create_dir_all(&to.dir).map_err(|e| format!("Cannot create {}: {e}", to.dir.display()))?;
    make_link(real, &at)?;
    if fs::canonicalize(&at).ok().as_deref() != fs::canonicalize(real).ok().as_deref() {
        let _ = fs::remove_file(&at);
        return Err("The link did not lead to the skill, so hi.ai took it out again.".into());
    }
    Ok(at)
}

#[cfg(unix)]
fn make_link(real: &Path, at: &Path) -> Result<(), String> {
    std::os::unix::fs::symlink(real, at).map_err(|e| format!("Cannot make the link {}: {e}", at.display()))
}

// shortcut: Windows makes folder links only with Developer Mode or as administrator; add it with S65's Windows work
#[cfg(not(unix))]
fn make_link(_: &Path, _: &Path) -> Result<(), String> {
    Err("Skill links work on Linux for now.".into())
}

/// takes out a link in a place's folder that leads to `real`; a real folder or a file is never removed
pub fn unlink(real: &Path, from: &Place) -> Result<PathBuf, String> {
    let name = real.file_name().ok_or("That is not a skill folder.")?;
    let at = from.dir.join(name);
    let is_link = fs::symlink_metadata(&at).is_ok_and(|m| m.file_type().is_symlink());
    if !is_link || fs::canonicalize(&at).ok().as_deref() != fs::canonicalize(real).ok().as_deref() {
        return Err(format!("{} is not a link to this skill, so hi.ai leaves it.", at.display()));
    }
    fs::remove_file(&at).map_err(|e| format!("Cannot take out the link {}: {e}", at.display()))?;
    Ok(at)
}

fn answer(r: Result<PathBuf, String>) -> Response {
    match r {
        Ok(at) => Json(json!({"at": at.display().to_string()})).into_response(),
        Err(e) => (StatusCode::BAD_REQUEST, Json(json!({"error": e}))).into_response(),
    }
}

pub(crate) fn label_of(agent: &str) -> &'static str {
    if agent == "shared" {
        "Shared folder"
    } else {
        crate::catalog::find(agent).map_or("Agent", |c| c.name)
    }
}

pub fn note_for(agent: Option<&str>, has_hermes: bool) -> Option<String> {
    if let Some(bin) = agent.filter(|s| !s.is_empty()) {
        let (custom_places, _) = crate::catalog::load_places(&crate::catalog::places_path());
        let custom_skills = custom_places.get(bin).and_then(|p| p.skills.as_deref());
        if let Some(c) = crate::catalog::find(bin) {
            if c.bin == "hermes" {
                return Some("Hermes loads a project's skills only after `hermes skills trust`.".into());
            }
            let eff_skills = custom_skills.or(c.skills);
            if eff_skills.is_none() {
                return Some(format!("hi.ai does not know where {} keeps its skills. Add it in agent-places.json.", c.name));
            }
            if eff_skills == Some(".agents/skills") {
                return Some(format!("{} reads skills from the shared folder.", c.name));
            }
            return None;
        } else if let Some(skills) = custom_skills {
            if skills == ".agents/skills" {
                return Some(format!("{bin} reads skills from the shared folder."));
            }
            return None;
        } else {
            return Some(format!("hi.ai does not know where {bin} keeps its skills. Add it in agent-places.json."));
        }
    }
    if has_hermes {
        Some("Hermes loads a project's skills only after `hermes skills trust`.".into())
    } else {
        None
    }
}

/// the one skill that sends an agent to the brain: written once into the shared folder, never over something there
const BRAIN_SKILL: &str = include_str!("../data/hi-ai-brain/SKILL.md");

/// Where the brain skill stands for each agent's own skills folder ("you" scope); with `apply` it first writes the
/// skill into the shared folder and links it where it is not yet. Each row: agent, label, state "linked" or "not linked", why when it failed.
pub fn brain_rows(pl: &[Place], apply: bool) -> Vec<Value> {
    let Some(shared) = pl.iter().find(|p| p.agent == "shared" && p.scope == "you") else { return vec![] };
    let real = shared.dir.join("hi-ai-brain");
    if apply && !real.join("SKILL.md").is_file() {
        if let Err(e) = fs::create_dir_all(&real).and_then(|_| fs::write(real.join("SKILL.md"), BRAIN_SKILL)) {
            return vec![json!({"agent": "shared", "label": label_of("shared"), "state": "not linked", "why": format!("Cannot write the skill: {e}")})];
        }
    }
    let same = |at: &Path| fs::canonicalize(at).ok().is_some_and(|a| fs::canonicalize(&real).ok() == Some(a));
    // codex, agy, pi and opencode read the shared folder itself, so it is a row of its own even when no other agent is here
    let shared_row = json!({"agent": "shared", "label": label_of("shared"), "state": if real.join("SKILL.md").is_file() { "linked" } else { "not linked" }, "why": null});
    std::iter::once(shared_row)
        .chain(pl.iter().filter(|p| p.agent != "shared" && p.scope == "you").map(|p| {
            let at = p.dir.join("hi-ai-brain");
            let mut why = None;
            if apply && !same(&at) {
                why = link(&real, p).err();
            }
            json!({"agent": p.agent, "label": label_of(p.agent), "state": if same(&at) { "linked" } else { "not linked" }, "why": why})
        }))
        .collect()
}

pub async fn brain_status(State(app): State<Arc<App>>, headers: HeaderMap) -> Response {
    if let Err(e) = board::guard_read(&app, &headers) {
        return e.into_response();
    }
    Json(json!({"agents": tokio::task::spawn_blocking(|| brain_rows(&places_default(), false)).await.unwrap_or_default()})).into_response()
}

pub async fn brain_connect(State(app): State<Arc<App>>, headers: HeaderMap) -> Response {
    if let Err(e) = board::guard(&app, &headers) {
        return e.into_response();
    }
    Json(json!({"agents": tokio::task::spawn_blocking(|| brain_rows(&places_default(), true)).await.unwrap_or_default()})).into_response()
}

pub async fn list(State(app): State<Arc<App>>, headers: HeaderMap, Query(q): Query<HashMap<String, String>>) -> Response {
    if let Err(e) = board::guard_read(&app, &headers) {
        return e.into_response();
    }
    let agent = q.get("agent").cloned();
    let (places, skills, note) = tokio::task::spawn_blocking(move || {
        let pl = places_default();
        let off = switched_off(&claude_settings());
        let has_hermes = pl.iter().any(|p| p.agent == "hermes");
        let shown: Vec<Value> = pl.iter().map(|p| json!({"key": p.key(), "agent": p.agent, "label": label_of(p.agent), "scope": p.scope, "dir": p.dir.display().to_string()})).collect();
        let note = note_for(agent.as_deref(), has_hermes);
        let mut rows = scan(&pl);
        for r in rows.iter_mut() {
            // a switch only where Claude Code loads the skill: no dead switches
            r["switch"] = json!(r["at"].as_object().is_some_and(|a| a.keys().any(|k| k.starts_with("claude/"))));
            r["on"] = json!(!off.iter().any(|o| r["name"] == *o));
        }
        (shown, rows, note)
    })
    .await
    .unwrap_or_default();
    Json(json!({"places": places, "skills": skills, "note": note})).into_response()
}

/// Claude Code's own setting for a skill's state: `skillOverrides` in its settings.json (name to "off", "name-only", ...)
pub fn claude_settings() -> PathBuf {
    crate::budget::claude_home().join("settings.json")
}

pub fn switched_off(file: &Path) -> Vec<String> {
    let v: Value = fs::read_to_string(file).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or(Value::Null);
    v["skillOverrides"].as_object().into_iter().flatten().filter(|(_, s)| *s == "off").map(|(k, _)| k.clone()).collect()
}

/// off writes `"off"` for the skill, on takes that entry out; every other key and other override stays; the file as it was is kept once in `.hi-ai.bak`
pub fn set_switch(file: &Path, name: &str, on: bool) -> Result<(), String> {
    let text = fs::read_to_string(file).ok();
    let mut v: Value = match &text {
        Some(t) => serde_json::from_str(t).map_err(|_| "Claude Code's settings file is not valid JSON, so hi.ai leaves it alone.")?,
        None => json!({}),
    };
    let o = v.as_object_mut().ok_or("Claude Code's settings file is not a JSON object, so hi.ai leaves it alone.")?;
    if on {
        if let Some(m) = o.get_mut("skillOverrides").and_then(Value::as_object_mut) {
            if m.get(name).is_some_and(|s| s == "off") {
                m.remove(name);
            }
        }
    } else {
        o.entry("skillOverrides").or_insert_with(|| json!({}));
        o["skillOverrides"][name] = json!("off");
    }
    let bak = file.with_extension("json.hi-ai.bak");
    if let (Some(t), false) = (&text, bak.exists()) {
        fs::write(&bak, t).map_err(|e| format!("Cannot keep the old settings: {e}"))?;
    }
    let tmp = file.with_extension("json.hi-ai.tmp");
    let out = serde_json::to_string_pretty(&v).map_err(|e| e.to_string())? + "\n";
    fs::write(&tmp, out).and_then(|_| fs::rename(&tmp, file)).map_err(|e| format!("Cannot write {}: {e}", file.display()))
}

#[derive(serde::Deserialize)]
pub struct SwitchReq {
    real: String,
    on: bool,
}

pub async fn switch_route(State(app): State<Arc<App>>, headers: HeaderMap, Json(r): Json<SwitchReq>) -> Response {
    if let Err(e) = board::guard(&app, &headers) {
        return e.into_response();
    }
    let res = tokio::task::spawn_blocking(move || {
        let rows = scan(&places_default());
        let row =
            rows.iter().find(|s| s["real"] == r.real && s["at"].as_object().is_some_and(|a| a.keys().any(|k| k.starts_with("claude/")))).ok_or("hi.ai switches only the skills Claude Code loads.")?;
        let name = row["name"].as_str().unwrap_or_default().to_string();
        set_switch(&claude_settings(), &name, r.on).map(|_| name)
    })
    .await
    .unwrap_or_else(|e| Err(e.to_string()));
    match res {
        Ok(name) => Json(json!({"name": name, "on": r.on})).into_response(),
        Err(e) => (StatusCode::BAD_REQUEST, Json(json!({"error": e}))).into_response(),
    }
}

#[derive(serde::Deserialize)]
pub struct LinkReq {
    real: String,
    place: String,
}

/// the request names a skill hi.ai lists and one of its places; nothing else can be linked or unlinked
fn checked(r: &LinkReq) -> Result<(PathBuf, Place), String> {
    let mut pl = places_default();
    if !scan(&pl).iter().any(|s| s["real"] == r.real) {
        return Err("hi.ai links only the skills it lists.".into());
    }
    let i = pl.iter().position(|p| p.key() == r.place).ok_or("hi.ai does not know that place.")?;
    Ok((PathBuf::from(&r.real), pl.swap_remove(i)))
}

pub async fn link_route(State(app): State<Arc<App>>, headers: HeaderMap, Json(r): Json<LinkReq>) -> Response {
    if let Err(e) = board::guard(&app, &headers) {
        return e.into_response();
    }
    answer(tokio::task::spawn_blocking(move || checked(&r).and_then(|(real, to)| link(&real, &to))).await.unwrap_or_else(|e| Err(e.to_string())))
}

pub async fn unlink_route(State(app): State<Arc<App>>, headers: HeaderMap, Json(r): Json<LinkReq>) -> Response {
    if let Err(e) = board::guard(&app, &headers) {
        return e.into_response();
    }
    answer(tokio::task::spawn_blocking(move || checked(&r).and_then(|(real, from)| unlink(&real, &from))).await.unwrap_or_else(|e| Err(e.to_string())))
}

const TRIGGER_SYSTEM: &str = "You pick skills for a coding agent. Like the agent, you see only each skill's name and description. Answer only in the format asked for.";

/// every listed skill by name and description alone (cut where the agent cuts it), and the sample tasks
fn trigger_prompt(skills: &[Value], tasks: &[String]) -> String {
    let mut seen = std::collections::HashSet::new();
    let list: Vec<String> = skills
        .iter()
        .filter(|s| seen.insert(s["name"].as_str().unwrap_or_default().to_string()))
        .map(|s| format!("- {}: {}", s["name"].as_str().unwrap_or_default(), s["description"].as_str().unwrap_or_default().chars().take(crate::hygiene::DESC_MAX).collect::<String>()))
        .collect();
    let numbered: Vec<String> = tasks.iter().enumerate().map(|(i, t)| format!("{}. {t}", i + 1)).collect();
    format!(
        "These are the skills the agent can load:\n{}\n\nFor each task below, name the one skill the agent would load for it, or none. Answer only with JSON, one entry per task in order: {{\"picks\": [\"<skill name or none>\"]}}\n\nTasks:\n{}",
        list.join("\n"),
        numbered.join("\n")
    )
}

/// {"picks": [...]} as picks in task order; none, or a task the writer skipped, is None
fn picks(answer: &Value, n: usize) -> Vec<Option<String>> {
    let list = answer["picks"].as_array();
    (0..n)
        .map(|i| list.and_then(|l| l.get(i)).and_then(Value::as_str).map(|s| s.trim().trim_matches('`').trim()).filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("none")).map(String::from))
        .collect()
}

#[derive(serde::Deserialize)]
pub struct TriggerReq {
    real: String,
    tasks: Vec<String>,
}

/// asks the person's writer (the idea box's) which skill it would load for each sample task, from the descriptions alone
pub async fn trigger(State(app): State<Arc<App>>, headers: HeaderMap, Json(r): Json<TriggerReq>) -> Response {
    if let Err(e) = board::guard(&app, &headers) {
        return e.into_response();
    }
    let tasks: Vec<String> = r.tasks.iter().map(|t| t.trim().to_string()).filter(|t| !t.is_empty()).collect();
    if tasks.is_empty() || tasks.len() > 5 || tasks.iter().any(|t| t.chars().count() > 300 || t.contains('\n')) {
        return (StatusCode::BAD_REQUEST, Json(json!({"error": "Write one to five sample tasks, one per line, each under 300 characters."}))).into_response();
    }
    let skills = tokio::task::spawn_blocking(|| scan(&places_default())).await.unwrap_or_default();
    let Some(name) = skills.iter().find(|s| s["real"] == r.real).and_then(|s| s["name"].as_str()).map(String::from) else {
        return (StatusCode::BAD_REQUEST, Json(json!({"error": "hi.ai tests only the skills it lists."}))).into_response();
    };
    let answer = match crate::idea::ask_json(TRIGGER_SYSTEM, &trigger_prompt(&skills, &tasks), "skills", &app.files).await {
        Ok(Some(a)) => a,
        Ok(None) => return (StatusCode::BAD_REQUEST, Json(json!({"error": "Pick who answers first: on Setup, Connections, Idea box (your own agent or a model server)."}))).into_response(),
        Err(e) => return (StatusCode::BAD_GATEWAY, Json(json!({"error": e}))).into_response(),
    };
    let rows: Vec<Value> = tasks.iter().zip(picks(&answer, tasks.len())).map(|(t, p)| json!({"task": t, "hit": p.as_deref() == Some(name.as_str()), "picked": p})).collect();
    Json(json!({"rows": rows, "others": skills.len().saturating_sub(1)})).into_response()
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn the_brain_skill_is_written_once_and_linked_for_each_agent_and_a_status_call_writes_nothing() {
        let d = crate::agent::tests::tmp("brainskill");
        let home = d.join("home");
        let pl = places(&home, &home.join(".claude"), &home.join(".hermes"), None);
        let before = brain_rows(&pl, false);
        assert!(before.iter().all(|r| r["state"] == "not linked") && !home.join(".agents").exists(), "{before:?}");
        let rows = brain_rows(&pl, true);
        assert_eq!(rows.iter().map(|r| r["agent"].as_str().unwrap()).collect::<Vec<_>>(), ["shared", "claude", "hermes"]);
        assert!(rows.iter().all(|r| r["state"] == "linked"), "{rows:?}");
        let text = fs::read_to_string(home.join(".claude/skills/hi-ai-brain/SKILL.md")).unwrap();
        assert!(text.contains("hi-ai brain find") && text.lines().nth(2).unwrap().len() < 200, "short description");
        assert!(fs::symlink_metadata(home.join(".hermes/skills/hi-ai-brain")).unwrap().file_type().is_symlink());
        assert_eq!(brain_rows(&pl, true), rows, "a second call changes nothing");
        // something else called hi-ai-brain is left alone and named
        fs::remove_file(home.join(".hermes/skills/hi-ai-brain")).unwrap();
        fs::create_dir_all(home.join(".hermes/skills/hi-ai-brain")).unwrap();
        let rows = brain_rows(&pl, true);
        assert!(rows[2]["state"] == "not linked" && rows[2]["why"].as_str().unwrap().contains("leaves it"), "{rows:?}");
    }

    /// codex, agy, pi and opencode read ~/.agents/skills itself: with none of claude or hermes here the page still offers Connect
    #[test]
    fn the_brain_skill_can_be_connected_when_only_shared_folder_agents_are_here() {
        let home = crate::agent::tests::tmp("brainshared").join("home");
        let pl = vec![Place { agent: "shared", scope: "you", dir: home.join(".agents/skills") }];
        assert_eq!(brain_rows(&pl, false)[0]["state"], "not linked");
        assert_eq!(brain_rows(&pl, true)[0]["state"], "linked");
        assert!(home.join(".agents/skills/hi-ai-brain/SKILL.md").is_file());
    }

    #[test]
    fn the_switch_writes_only_its_own_override_keeps_the_rest_and_survives_a_reread() {
        let d = std::env::temp_dir().join(format!("hiai-sw-{}", std::process::id()));
        fs::create_dir_all(&d).unwrap();
        let f = d.join("settings.json");
        fs::write(&f, r#"{"theme":"dark","skillOverrides":{"docx":"name-only"}}"#).unwrap();
        set_switch(&f, "game-recon", false).unwrap();
        assert_eq!(switched_off(&f), ["game-recon"]);
        let v: Value = serde_json::from_str(&fs::read_to_string(&f).unwrap()).unwrap();
        assert_eq!((v["theme"].clone(), v["skillOverrides"]["docx"].clone()), (json!("dark"), json!("name-only")));
        assert!(d.join("settings.json.hi-ai.bak").is_file());
        set_switch(&f, "game-recon", true).unwrap();
        set_switch(&f, "docx", true).unwrap(); // not ours: name-only stays
        assert!(switched_off(&f).is_empty());
        assert_eq!(serde_json::from_str::<Value>(&fs::read_to_string(&f).unwrap()).unwrap()["skillOverrides"]["docx"], "name-only");
        fs::write(&f, "[1]").unwrap();
        assert!(set_switch(&f, "x", false).is_err());
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn a_skill_shows_where_each_agent_has_it_and_links_never_copy() {
        let d = crate::agent::tests::tmp("skills");
        let (home, proj) = (d.join("home"), d.join("proj"));
        let pl = places(&home, &home.join(".claude"), &home.join(".hermes"), Some(&proj));
        let shared = home.join(".agents/skills/game-recon");
        fs::create_dir_all(&shared).unwrap();
        fs::write(shared.join("SKILL.md"), "---\nname: game-recon\ndescription: Use when a game is to be modded.\n---\nbody\n").unwrap();
        // Hermes keeps its own skills in category folders
        let own = home.join(".hermes/skills/creative/manim-video");
        fs::create_dir_all(&own).unwrap();
        fs::write(own.join("SKILL.md"), "---\ndescription: Animations.\n---\n").unwrap();
        // a copy of game-recon in Claude Code's folder: same name, another folder
        let copy = home.join(".claude/skills/game-recon");
        fs::create_dir_all(&copy).unwrap();
        fs::write(copy.join("SKILL.md"), "---\ndescription: Use when a game is to be modded.\n---\n").unwrap();
        let rows = scan(&pl);
        assert_eq!(rows.len(), 3, "{rows:?}");
        let gr: Vec<&Value> = rows.iter().filter(|r| r["name"] == "game-recon").collect();
        assert!(gr.iter().all(|r| r["copies"] == 1));
        let manim = rows.iter().find(|r| r["name"] == "manim-video").unwrap();
        assert_eq!(manim["at"], json!({"hermes/you": "here"}));
        assert!(!manim["problems"].as_array().unwrap().is_empty(), "not a trigger line");
        // link the shared one into Hermes: a link, found as one, and it never goes over a name that is there
        let hermes = pl.iter().find(|p| p.key() == "hermes/you").unwrap();
        let at = link(&shared, hermes).unwrap();
        assert!(fs::symlink_metadata(&at).unwrap().file_type().is_symlink());
        let row = scan(&pl).into_iter().find(|r| r["real"] == fs::canonicalize(&shared).unwrap().display().to_string()).unwrap();
        assert_eq!(row["at"], json!({"shared/you": "here", "hermes/you": "link"}));
        assert!(link(&shared, hermes).unwrap_err().contains("already has"));
        let claude = pl.iter().find(|p| p.key() == "claude/you").unwrap();
        assert!(link(&shared, claude).unwrap_err().contains("already has"), "the copy stays");
        assert!(unlink(&copy, claude).unwrap_err().contains("not a link"), "a real folder is never removed");
        unlink(&shared, hermes).unwrap();
        assert!(!at.exists() && shared.join("SKILL.md").exists());
        assert!(link(&d, hermes).is_err(), "only skill folders");
        // the trigger test: every skill once by its description, and the model's lines read back in task order
        let p = trigger_prompt(&scan(&pl), &["Mod Factorio".into(), "Write a poem".into()]);
        assert_eq!(p.matches("- game-recon: ").count(), 1, "a copy is listed once");
        assert!(p.contains("- manim-video: Animations.") && p.ends_with("1. Mod Factorio\n2. Write a poem"));
        assert_eq!(picks(&json!({"picks": ["`game-recon`", "none", "extra"]}), 2), [Some("game-recon".to_string()), None]);
        assert_eq!(picks(&json!({"other": 1}), 1), [None]);
        assert!(note_for(Some("aider"), false).unwrap().contains("hi.ai does not know where Aider keeps its skills"));
        assert!(note_for(Some("aider"), false).unwrap().contains("agent-places.json"));
        assert!(note_for(Some("hermes"), false).unwrap().contains("hermes skills trust"));
        assert!(note_for(Some("agy"), false).unwrap().contains("shared folder"));
        assert!(note_for(Some("claude"), false).is_none());
        let _ = fs::remove_dir_all(&d);
    }
}
