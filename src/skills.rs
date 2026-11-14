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
    extract::State,
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use serde_json::{json, Value};
use std::{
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
    let home = crate::budget::home_dir();
    let hermes = std::env::var_os("HERMES_HOME").map_or_else(|| home.join(".hermes"), PathBuf::from);
    let project = crate::projects::here();
    let path = std::env::var_os("PATH").unwrap_or_default();
    let mut v = places(&home, &crate::budget::claude_home(), &hermes, project.as_deref());
    // an agent that is not here gets no place: no link into a Hermes that is not installed
    v.retain(|p| p.agent == "shared" || p.dir.exists() || crate::setup::on_path(p.agent, &path).is_some());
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
    Err("Skill links work on Linux and macOS for now.".into())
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

pub async fn list(State(app): State<Arc<App>>, headers: HeaderMap) -> Response {
    if let Err(e) = board::guard_read(&app, &headers) {
        return e.into_response();
    }
    let (places, skills) = tokio::task::spawn_blocking(|| {
        let pl = places_default();
        let shown: Vec<Value> = pl.iter().map(|p| json!({"key": p.key(), "agent": p.agent, "scope": p.scope, "dir": p.dir.display().to_string()})).collect();
        (shown, scan(&pl))
    })
    .await
    .unwrap_or_default();
    Json(json!({"places": places, "skills": skills})).into_response()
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

#[cfg(all(test, unix))]
mod tests {
    use super::*;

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
        let _ = fs::remove_dir_all(&d);
    }
}
