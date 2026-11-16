//! Projects: a name and a folder. The person sees their projects, swaps between them and makes a new one.
//! The title bar switches between them on every page; the board shows the tasks whose folder is inside the current
//! project's folder and fills that folder in for a new task. Kept in `$XDG_STATE_HOME/hi.ai/projects.json`.

use crate::{agent, board, App};
use axum::{
    extract::State,
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::{
    fs,
    path::{Path, PathBuf},
    sync::Arc,
};

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct Roles {
    #[serde(default)]
    pub lead: String,
    #[serde(default)]
    pub builder: String,
    /// the agent a round goes to while the builder's agent is stopped by its usage; only this one, never a guess
    #[serde(default)]
    pub fallback: String,
}

impl Roles {
    pub fn is_empty(&self) -> bool {
        self.lead.is_empty() && self.builder.is_empty() && self.fallback.is_empty()
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Project {
    pub id: String,
    pub name: String,
    pub folder: String,
    #[serde(default)]
    pub check_command: String,
    #[serde(default, skip_serializing_if = "Roles::is_empty")]
    pub roles: Roles,
    /// when the agent of a card stops, hi.ai runs the check by itself and sends a failure back (up to the round limit)
    #[serde(default)]
    pub auto_rounds: bool,
    /// when on, a card's builder runs once with its brief and exits; hi.ai then commits, checks and restarts it on a failure
    #[serde(default, skip_serializing_if = "is_false")]
    pub once_builders: bool,
    /// a card held back by its agent's usage starts by itself after the reset (off: it waits for the person)
    #[serde(default, skip_serializing_if = "is_false")]
    pub resume_on_reset: bool,
    /// the command that serves the card's change for a look; it gets its port in $PORT
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub preview_command: String,
}

fn is_false(b: &bool) -> bool {
    !*b
}

#[derive(Serialize, Deserialize, Default, Debug)]
pub struct Store {
    #[serde(default)]
    pub projects: Vec<Project>,
    /// the project the pages show; none means all
    #[serde(default)]
    pub current: Option<String>,
    /// a worktree of the current project the pages work in (S72); none means the project's own folder
    #[serde(default)]
    pub worktree: Option<String>,
}

pub(crate) fn path() -> PathBuf {
    agent::state_dir().join("projects.json")
}

pub fn load(p: &Path) -> Store {
    fs::read(p).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

fn save(p: &Path, s: &Store) -> Result<(), String> {
    let tmp = p.with_extension("json.tmp");
    fs::create_dir_all(p.parent().unwrap_or(Path::new(".")))
        .and_then(|_| fs::write(&tmp, serde_json::to_vec_pretty(s).unwrap_or_default()))
        .and_then(|_| fs::rename(&tmp, p))
        .map_err(|e| format!("Cannot save the projects: {e}"))
}

fn home() -> PathBuf {
    Some(crate::budget::home_dir()).filter(|h| !h.as_os_str().is_empty()).unwrap_or_else(|| PathBuf::from("/"))
}

/// "~/src/x" and "/home/ada/src/x" name the same folder (for a person called ada)
pub(crate) fn expand(f: &str) -> PathBuf {
    f.strip_prefix("~/").map_or_else(|| PathBuf::from(f), |r| home().join(r))
}

/// a short id from the name: lower case letters, digits and dashes
fn slug(name: &str, taken: &[Project]) -> String {
    let base: String = name.to_lowercase().chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect();
    let base = base.split('-').filter(|p| !p.is_empty()).collect::<Vec<_>>().join("-");
    let base = if base.is_empty() { "project".to_string() } else { base.chars().take(40).collect() };
    let mut id = base.clone();
    let mut n = 2;
    while taken.iter().any(|p| p.id == id) {
        id = format!("{base}-{n}");
        n += 1;
    }
    id
}

const MAX_CHECK_CHARS: usize = 1000;

/// trims a project check command; empty clears it
/// shortcut: single-line command up to 1000 characters, raise or add multi-line scripts if needed
pub fn validate_check(cmd: &str) -> Result<String, String> {
    validate_command(cmd, "check")
}

fn validate_command(cmd: &str, what: &str) -> Result<String, String> {
    let cmd = cmd.trim();
    if cmd.contains('\0') || cmd.contains('\n') || cmd.contains('\r') {
        return Err(format!("The {what} command must be on one line."));
    }
    if cmd.chars().count() > MAX_CHECK_CHARS {
        return Err(format!("The {what} command may be at most {MAX_CHECK_CHARS} characters."));
    }
    Ok(cmd.to_string())
}

/// adds a project with an optional saved check command; a folder that does not exist yet is made, so "new project" can start from nothing
pub fn add(s: &mut Store, name: &str, folder: &str, check_command: &str) -> Result<Project, String> {
    let name = name.trim();
    if name.is_empty() || name.chars().count() > 60 {
        return Err("Give the project a name of 1 to 60 characters.".into());
    }
    let folder = folder.trim().trim_end_matches(std::path::is_separator);
    if !Path::new(folder).is_absolute() && !folder.starts_with("~/") {
        return Err("The folder must be a full path, such as ~/src/my-app.".into());
    }
    let check_command = validate_check(check_command)?;
    let real = expand(folder);
    if s.projects.iter().any(|p| expand(&p.folder) == real) {
        return Err(format!("{folder} is already a project."));
    }
    fs::create_dir_all(&real).map_err(|e| format!("Cannot make the folder {folder}: {e}"))?;
    let p = Project {
        id: slug(name, &s.projects),
        name: name.into(),
        folder: real.display().to_string(),
        check_command,
        roles: Roles::default(),
        auto_rounds: false,
        once_builders: false,
        resume_on_reset: false,
        preview_command: String::new(),
    };
    s.projects.push(p.clone());
    s.current = Some(p.id.clone());
    Ok(p)
}

/// sets or clears the check command for one project
pub fn set_check(s: &mut Store, id: &str, check_command: &str) -> Result<(), String> {
    let cmd = validate_check(check_command)?;
    let Some(p) = s.projects.iter_mut().find(|p| p.id == id) else {
        return Err("There is no such project.".into());
    };
    p.check_command = cmd;
    Ok(())
}

/// finds the project a folder belongs to (deepest matching project root wins)
pub fn for_folder_in(s: &Store, folder: &Path) -> Option<Project> {
    s.projects
        .iter()
        .filter_map(|p| {
            let root = expand(&p.folder);
            (folder == root || folder.starts_with(&root)).then(|| (root.components().count(), p.clone()))
        })
        .max_by_key(|(depth, _)| *depth)
        .map(|(_, p)| p)
}

/// code folders on this computer that are not a project yet: clones (a .git folder) below ~/src, worktrees left out
fn found(s: &Store) -> Vec<serde_json::Value> {
    let mut repos = vec![];
    crate::conflicts::checkouts(&home().join("src"), 3, &mut repos);
    repos.sort();
    repos
        .into_iter()
        .filter(|r| r.join(".git").is_dir() && !s.projects.iter().any(|p| expand(&p.folder) == *r))
        .map(|r| json!({"name": r.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default(), "folder": r.display().to_string()}))
        .collect()
}

fn fail(code: StatusCode, e: impl Into<String>) -> Response {
    (code, Json(json!({"error": e.into()}))).into_response()
}

/// `here` is what every page works in: the current project, in the chosen worktree when there is one
fn view(s: &Store) -> serde_json::Value {
    let cur = s.current.as_deref().and_then(|c| s.projects.iter().find(|p| p.id == c));
    let trees = cur.map(|p| worktrees(&expand(&p.folder))).unwrap_or_default();
    let here = cur.map(|p| {
        let w = s.worktree.as_deref().filter(|w| trees.iter().skip(1).any(|t| t["folder"] == *w));
        json!({"id": p.id, "name": p.name, "folder": w.unwrap_or(&p.folder), "worktree": w, "check_command": p.check_command, "preview_command": p.preview_command, "roles": p.roles})
    });
    json!({"projects": s.projects, "current": s.current, "found": found(s), "worktrees": trees, "here": here})
}

/// the folder every page works in: the current project's own, or its chosen worktree; None when no project is picked
/// the project the checks look at: the one picked in the menu, else HI_AI_PROJECT, else the home folder
pub fn folder() -> PathBuf {
    here().or_else(|| std::env::var_os("HI_AI_PROJECT").map(PathBuf::from)).unwrap_or_else(crate::budget::home_dir)
}

pub fn here() -> Option<PathBuf> {
    here_named().map(|(_, p)| p)
}

/// the current project's display name and folder (or chosen worktree); None when no project is picked
pub fn here_named() -> Option<(String, PathBuf)> {
    let s = load(&path());
    let p = s.projects.iter().find(|p| s.current.as_deref() == Some(p.id.as_str()))?;
    let w = s.worktree.as_deref().filter(|w| worktrees(&expand(&p.folder)).iter().skip(1).any(|t| t["folder"] == *w));
    Some((p.name.clone(), w.map_or_else(|| expand(&p.folder), PathBuf::from)))
}

/// the checkouts of a git repo: its own folder first, then each linked worktree, with the branch
pub(crate) fn worktrees(folder: &Path) -> Vec<serde_json::Value> {
    let out = std::process::Command::new("git").arg("-C").arg(folder).args(["worktree", "list", "--porcelain"]).output();
    let Some(out) = out.ok().filter(|o| o.status.success()) else { return vec![] };
    let text = String::from_utf8_lossy(&out.stdout);
    text.split("\n\n")
        .filter_map(|b| {
            let path = b.lines().find_map(|l| l.strip_prefix("worktree "))?;
            let branch = b.lines().find_map(|l| l.strip_prefix("branch refs/heads/")).unwrap_or(if b.lines().any(|l| l == "detached") { "detached" } else { "" });
            Some(json!({"folder": path, "branch": branch}))
        })
        .collect()
}

pub async fn list(State(app): State<Arc<App>>, headers: HeaderMap) -> Response {
    if let Err(r) = board::guard_read(&app, &headers) {
        return r.into_response();
    }
    match tokio::task::spawn_blocking(|| view(&load(&path()))).await {
        Ok(v) => Json(v).into_response(),
        Err(_) => fail(StatusCode::INTERNAL_SERVER_ERROR, "Reading the projects failed."),
    }
}

#[derive(Deserialize)]
pub struct Req {
    #[serde(default)]
    id: String,
    #[serde(default)]
    name: String,
    #[serde(default)]
    folder: String,
    #[serde(default)]
    check_command: String,
}

/// one change at a time: add, switch, set check command or remove
fn change(what: &str, r: Req) -> Result<serde_json::Value, String> {
    change_in(&path(), what, r)
}

/// every read, change and write of the projects file runs under this lock, so two requests cannot overwrite each other
static FILE_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn change_in(p: &Path, what: &str, r: Req) -> Result<serde_json::Value, String> {
    let _one = FILE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut s = load(p);
    match what {
        "add" => {
            add(&mut s, &r.name, &r.folder, &r.check_command)?;
        }
        "check" => {
            set_check(&mut s, &r.id, &r.check_command)?;
        }
        "current" => {
            if !r.id.is_empty() && !s.projects.iter().any(|x| x.id == r.id) {
                return Err("There is no such project.".into());
            }
            // a worktree is chosen with its project; another project starts in its own folder
            s.worktree = None;
            if !r.folder.is_empty() {
                let p = s.projects.iter().find(|x| x.id == r.id).ok_or("Pick the project first.")?;
                if !worktrees(&expand(&p.folder)).iter().skip(1).any(|t| t["folder"] == r.folder.as_str()) {
                    return Err("That folder is not a worktree of this project.".into());
                }
                s.worktree = Some(r.folder.clone());
            }
            s.current = Some(r.id).filter(|i| !i.is_empty());
        }
        _ => {
            // removing a project forgets the entry only: its folder and its tasks stay
            s.projects.retain(|x| x.id != r.id);
            if s.current.as_deref() == Some(r.id.as_str()) {
                (s.current, s.worktree) = (None, None);
            }
        }
    }
    save(p, &s)?;
    Ok(view(&s))
}

async fn route(app: Arc<App>, headers: HeaderMap, what: &'static str, r: Req) -> Response {
    if let Err(r) = board::guard(&app, &headers) {
        return r.into_response();
    }
    match tokio::task::spawn_blocking(move || change(what, r)).await {
        Ok(Ok(v)) => Json(v).into_response(),
        Ok(Err(e)) => fail(StatusCode::BAD_REQUEST, e),
        Err(_) => fail(StatusCode::INTERNAL_SERVER_ERROR, "Changing the projects failed."),
    }
}

pub async fn add_route(State(app): State<Arc<App>>, headers: HeaderMap, Json(r): Json<Req>) -> Response {
    route(app, headers, "add", r).await
}

pub async fn check_route(State(app): State<Arc<App>>, headers: HeaderMap, Json(r): Json<Req>) -> Response {
    route(app, headers, "check", r).await
}

pub async fn current_route(State(app): State<Arc<App>>, headers: HeaderMap, Json(r): Json<Req>) -> Response {
    route(app, headers, "current", r).await
}

pub async fn remove_route(State(app): State<Arc<App>>, headers: HeaderMap, Json(r): Json<Req>) -> Response {
    route(app, headers, "remove", r).await
}

#[derive(Deserialize, Default)]
pub struct AutoReq {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub on: bool,
}

#[derive(Deserialize, Default)]
pub struct OnceReq {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub on: bool,
}

fn set_flag_in(proj_path: &Path, id: &str, apply: impl FnOnce(&mut Project)) -> Result<serde_json::Value, (StatusCode, String)> {
    let _one = FILE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut s = load(proj_path);
    let Some(p) = s.projects.iter_mut().find(|p| p.id == id) else {
        return Err((StatusCode::NOT_FOUND, "There is no such project.".into()));
    };
    apply(p);
    save(proj_path, &s).map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e))?;
    Ok(view(&s))
}

async fn set_flag_with(app: &Arc<App>, headers: &HeaderMap, proj_path: &Path, id: String, apply: impl FnOnce(&mut Project) + Send + 'static) -> Response {
    if let Err(r) = board::guard(app, headers) {
        return r.into_response();
    }
    let proj_path = proj_path.to_path_buf();
    match tokio::task::spawn_blocking(move || set_flag_in(&proj_path, &id, apply)).await {
        Ok(Ok(v)) => Json(v).into_response(),
        Ok(Err((code, e))) => fail(code, e),
        Err(_) => fail(StatusCode::INTERNAL_SERVER_ERROR, "Changing the projects failed."),
    }
}

#[cfg(test)]
fn set_auto_in(proj_path: &Path, r: &AutoReq) -> Result<serde_json::Value, (StatusCode, String)> {
    let on = r.on;
    set_flag_in(proj_path, &r.id, |p| p.auto_rounds = on)
}

pub async fn resume_route(State(app): State<Arc<App>>, headers: HeaderMap, Json(r): Json<AutoReq>) -> Response {
    let on = r.on;
    set_flag_with(&app, &headers, &path(), r.id, move |p| p.resume_on_reset = on).await
}

pub(crate) async fn set_auto_with(app: &Arc<App>, headers: &HeaderMap, r: AutoReq, proj_path: &Path) -> Response {
    let on = r.on;
    set_flag_with(app, headers, proj_path, r.id, move |p| p.auto_rounds = on).await
}

pub(crate) async fn set_once_with(app: &Arc<App>, headers: &HeaderMap, r: OnceReq, proj_path: &Path) -> Response {
    let on = r.on;
    set_flag_with(app, headers, proj_path, r.id, move |p| p.once_builders = on).await
}

#[derive(Deserialize, Default)]
pub struct PreviewReq {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub preview_command: String,
}

fn set_preview_in(proj_path: &Path, r: &PreviewReq) -> Result<serde_json::Value, (StatusCode, String)> {
    let cmd = validate_command(&r.preview_command, "preview").map_err(|e| (StatusCode::BAD_REQUEST, e))?;
    let _one = FILE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut s = load(proj_path);
    let Some(p) = s.projects.iter_mut().find(|p| p.id == r.id) else {
        return Err((StatusCode::NOT_FOUND, "There is no such project.".into()));
    };
    p.preview_command = cmd;
    save(proj_path, &s).map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e))?;
    Ok(view(&s))
}

pub(crate) async fn set_preview_with(app: &Arc<App>, headers: &HeaderMap, r: PreviewReq, proj_path: &Path) -> Response {
    if let Err(r) = board::guard(app, headers) {
        return r.into_response();
    }
    let proj_path = proj_path.to_path_buf();
    match tokio::task::spawn_blocking(move || set_preview_in(&proj_path, &r)).await {
        Ok(Ok(v)) => Json(v).into_response(),
        Ok(Err((code, e))) => fail(code, e),
        Err(_) => fail(StatusCode::INTERNAL_SERVER_ERROR, "Changing the projects failed."),
    }
}

pub async fn preview_route(State(app): State<Arc<App>>, headers: HeaderMap, Json(r): Json<PreviewReq>) -> Response {
    set_preview_with(&app, &headers, r, &path()).await
}

pub async fn auto_route(State(app): State<Arc<App>>, headers: HeaderMap, Json(r): Json<AutoReq>) -> Response {
    set_auto_with(&app, &headers, r, &path()).await
}

pub async fn once_route(State(app): State<Arc<App>>, headers: HeaderMap, Json(r): Json<OnceReq>) -> Response {
    set_once_with(&app, &headers, r, &path()).await
}

const MAX_ROLE_CHARS: usize = 200;

#[derive(Deserialize, Default)]
pub struct RolesReq {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub lead: String,
    #[serde(default)]
    pub builder: String,
    #[serde(default)]
    pub fallback: String,
}

fn validate_role_key(raw: &str) -> Result<String, String> {
    if raw.chars().any(|c| c.is_control()) {
        return Err("The agent name cannot contain control characters.".into());
    }
    let key = raw.trim();
    if key.chars().count() > MAX_ROLE_CHARS {
        return Err(format!("The agent name may be at most {MAX_ROLE_CHARS} characters."));
    }
    Ok(key.to_string())
}

fn set_roles_in(proj_path: &Path, cfg_path: &Path, r: RolesReq) -> Result<serde_json::Value, (StatusCode, String)> {
    let _one = FILE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut s = load(proj_path);
    let Some(idx) = s.projects.iter().position(|p| p.id == r.id) else {
        return Err((StatusCode::NOT_FOUND, "There is no such project.".into()));
    };
    let lead = validate_role_key(&r.lead).map_err(|e| (StatusCode::BAD_REQUEST, e))?;
    let builder = validate_role_key(&r.builder).map_err(|e| (StatusCode::BAD_REQUEST, e))?;
    let fallback = validate_role_key(&r.fallback).map_err(|e| (StatusCode::BAD_REQUEST, e))?;
    if !fallback.is_empty() && fallback == builder {
        return Err((StatusCode::BAD_REQUEST, "The fallback must be another agent than the builder.".into()));
    }
    if !lead.is_empty() || !builder.is_empty() || !fallback.is_empty() {
        let cfg = agent::Config::load(cfg_path).map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e))?;
        if !lead.is_empty() {
            cfg.resolve(&lead).map_err(|e| (StatusCode::BAD_REQUEST, e))?;
        }
        if !builder.is_empty() {
            cfg.resolve_interactive(&builder).map_err(|e| (StatusCode::BAD_REQUEST, e))?;
        }
        if !fallback.is_empty() {
            cfg.resolve_interactive(&fallback).map_err(|e| (StatusCode::BAD_REQUEST, e))?;
        }
    }
    s.projects[idx].roles = Roles { lead, builder, fallback };
    save(proj_path, &s).map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e))?;
    Ok(view(&s))
}

pub(crate) async fn set_roles_with(app: &Arc<App>, headers: &HeaderMap, r: RolesReq, proj_path: &Path) -> Response {
    if let Err(r) = board::guard(app, headers) {
        return r.into_response();
    }
    let proj_path = proj_path.to_path_buf();
    let cfg_path = app.files.config.clone();
    match tokio::task::spawn_blocking(move || set_roles_in(&proj_path, &cfg_path, r)).await {
        Ok(Ok(v)) => Json(v).into_response(),
        Ok(Err((code, e))) => fail(code, e),
        Err(_) => fail(StatusCode::INTERNAL_SERVER_ERROR, "Changing the projects failed."),
    }
}

pub async fn roles_route(State(app): State<Arc<App>>, headers: HeaderMap, Json(r): Json<RolesReq>) -> Response {
    set_roles_with(&app, &headers, r, &path()).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn automatic_rounds_are_off_by_default_switch_per_project_and_sit_behind_the_guard() {
        let root = agent::tests::tmp("proj-auto");
        let store_path = root.join("projects.json");
        // a project saved before the setting existed counts as off
        fs::write(&store_path, r#"{"projects":[{"id":"old","name":"Old","folder":"/x","check_command":"true"}]}"#).unwrap();
        assert!(!load(&store_path).projects[0].auto_rounds);
        let app = Arc::new(App {
            graph: serde_json::from_str(crate::DEFAULT_GRAPH).unwrap(),
            brain: crate::Brain::Dry(std::time::Duration::ZERO),
            run: Default::default(),
            files: agent::Files { config: PathBuf::from("/nonexistent/agents.json"), log: PathBuf::from("/nonexistent/log") },
            usage: Default::default(),
            board: Arc::new(board::Board::load(root.join("board.json"), "127.0.0.1:1")),
            phone: Default::default(),
        });
        let on = || AutoReq { id: "old".into(), on: true };
        assert_eq!(set_auto_with(&app, &HeaderMap::new(), on(), &store_path).await.status(), StatusCode::FORBIDDEN);
        assert!(!load(&store_path).projects[0].auto_rounds, "a refused request changes nothing");
        let mut own = HeaderMap::new();
        own.insert(axum::http::header::ORIGIN, "http://127.0.0.1:1".parse().unwrap());
        assert_eq!(set_auto_with(&app, &own, AutoReq { id: "nope".into(), on: true }, &store_path).await.status(), StatusCode::NOT_FOUND);
        assert_eq!(set_auto_with(&app, &own, on(), &store_path).await.status(), StatusCode::OK);
        assert!(load(&store_path).projects[0].auto_rounds);
        assert_eq!(set_auto_with(&app, &own, AutoReq { id: "old".into(), on: false }, &store_path).await.status(), StatusCode::OK);
        assert!(!load(&store_path).projects[0].auto_rounds);
        let _ = fs::remove_dir_all(root);
    }

    #[tokio::test]
    async fn the_preview_command_is_stored_per_project_checked_and_behind_the_guard() {
        let root = agent::tests::tmp("proj-preview");
        let store_path = root.join("projects.json");
        fs::write(&store_path, r#"{"projects":[{"id":"p","name":"P","folder":"/x"}]}"#).unwrap();
        let app = Arc::new(App {
            graph: serde_json::from_str(crate::DEFAULT_GRAPH).unwrap(),
            brain: crate::Brain::Dry(std::time::Duration::ZERO),
            run: Default::default(),
            files: agent::Files { config: PathBuf::from("/nonexistent/agents.json"), log: PathBuf::from("/nonexistent/log") },
            usage: Default::default(),
            board: Arc::new(board::Board::load(root.join("board.json"), "127.0.0.1:1")),
            phone: Default::default(),
        });
        let req = |id: &str, c: &str| PreviewReq { id: id.into(), preview_command: c.into() };
        assert_eq!(set_preview_with(&app, &HeaderMap::new(), req("p", "x"), &store_path).await.status(), StatusCode::FORBIDDEN);
        let mut own = HeaderMap::new();
        own.insert(axum::http::header::ORIGIN, "http://127.0.0.1:1".parse().unwrap());
        assert_eq!(set_preview_with(&app, &own, req("nope", "x"), &store_path).await.status(), StatusCode::NOT_FOUND);
        assert_eq!(set_preview_with(&app, &own, req("p", "a\nb"), &store_path).await.status(), StatusCode::BAD_REQUEST);
        assert_eq!(set_preview_with(&app, &own, req("p", &"x".repeat(MAX_CHECK_CHARS + 1)), &store_path).await.status(), StatusCode::BAD_REQUEST);
        assert_eq!(load(&store_path).projects[0].preview_command, "");
        assert_eq!(set_preview_with(&app, &own, req("p", "  npm run dev -- --port $PORT  "), &store_path).await.status(), StatusCode::OK);
        assert_eq!(load(&store_path).projects[0].preview_command, "npm run dev -- --port $PORT");
        assert_eq!(set_preview_with(&app, &own, req("p", "  "), &store_path).await.status(), StatusCode::OK);
        assert_eq!(load(&store_path).projects[0].preview_command, "");
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn a_repo_lists_its_own_folder_first_then_each_worktree_with_its_branch() {
        let d = crate::agent::tests::tmp("worktrees");
        let git = |a: &[&str]| assert!(std::process::Command::new("git").arg("-C").arg(&d).args(a).output().unwrap().status.success(), "{a:?}");
        git(&["init", "-q", "-b", "main"]);
        git(&["-c", "user.name=t", "-c", "user.email=t@example.invalid", "commit", "-q", "--allow-empty", "-m", "start"]);
        let wt = d.join("wt-a");
        git(&["worktree", "add", "-q", "-b", "slice-a", wt.to_str().unwrap()]);
        let t = worktrees(&d);
        assert_eq!(t.len(), 2, "{t:?}");
        assert_eq!((t[0]["branch"].as_str(), t[1]["branch"].as_str()), (Some("main"), Some("slice-a")));
        assert!(t[1]["folder"].as_str().unwrap().ends_with("wt-a"));
        // a folder that is no repo has none, so the page shows no worktree list
        assert!(worktrees(&d.join("nope")).is_empty());
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn a_new_project_gets_its_folder_a_free_id_and_becomes_current() {
        let root = std::env::temp_dir().join(format!("hiai-proj-{}", std::process::id()));
        let mut s = Store::default();
        let a = add(&mut s, "Paint Shop", &root.join("paint-shop").display().to_string(), "").unwrap();
        assert_eq!((a.id.as_str(), s.current.as_deref()), ("paint-shop", Some("paint-shop")));
        let b = add(&mut s, "Paint  Shop!", &root.join("new/health").display().to_string(), "").unwrap();
        assert_eq!(b.id, "paint-shop-2");
        assert!(root.join("new/health").is_dir(), "a new project's folder is made");
        assert!(add(&mut s, "Again", &format!("{}/", root.join("paint-shop").display()), "").unwrap_err().contains("already a project"));
        assert!(add(&mut s, "", "/tmp", "").is_err() && add(&mut s, "Rel", "src/x", "").is_err());
        let p = root.join("projects.json");
        save(&p, &s).unwrap();
        assert_eq!(load(&p).projects, s.projects);
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn check_command_is_stored_per_project_and_survives_reload() {
        let root = agent::tests::tmp("proj-check");
        let store_path = root.join("projects.json");
        let a_dir = root.join("alpha");
        let b_dir = root.join("alpha/nested");

        let v = change_in(&store_path, "add", Req { id: String::new(), name: "Alpha".into(), folder: a_dir.display().to_string(), check_command: "  cargo test  ".into() }).unwrap();
        assert_eq!(v["here"]["check_command"].as_str(), Some("cargo test"));
        change_in(&store_path, "add", Req { id: String::new(), name: "Nested".into(), folder: b_dir.display().to_string(), check_command: String::new() }).unwrap();
        change_in(&store_path, "check", Req { id: "nested".into(), name: String::new(), folder: String::new(), check_command: "npm test".into() }).unwrap();

        let reloaded = load(&store_path);
        assert_eq!(reloaded.projects.len(), 2);
        assert_eq!(reloaded.projects[0].check_command, "cargo test");
        assert_eq!(reloaded.projects[1].check_command, "npm test");
        assert_eq!(for_folder_in(&reloaded, &b_dir.join("sub")).unwrap().id, "nested");
        assert_eq!(for_folder_in(&reloaded, &a_dir).unwrap().id, "alpha");

        change_in(&store_path, "check", Req { id: "nested".into(), name: String::new(), folder: String::new(), check_command: "   ".into() }).unwrap();
        assert_eq!(load(&store_path).projects[1].check_command, "");

        assert!(validate_check("echo ok\necho more").is_err());
        assert!(validate_check(&"x".repeat(MAX_CHECK_CHARS + 1)).is_err());
        let _ = fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn check_route_requires_write_guard() {
        let root = agent::tests::tmp("proj-check-guard");
        let app = Arc::new(App {
            graph: serde_json::from_str(crate::DEFAULT_GRAPH).unwrap(),
            brain: crate::Brain::Dry(std::time::Duration::ZERO),
            run: Default::default(),
            files: agent::Files { config: PathBuf::from("/nonexistent/agents.json"), log: PathBuf::from("/nonexistent/log") },
            usage: Default::default(),
            board: Arc::new(board::Board::load(root.join("board.json"), "127.0.0.1:1")),
            phone: Default::default(),
        });
        let req = || Req { id: "no-such-project-for-test".into(), name: String::new(), folder: String::new(), check_command: "true".into() };

        assert_eq!(check_route(State(app.clone()), HeaderMap::new(), Json(req())).await.status(), StatusCode::FORBIDDEN);
        let mut foreign = HeaderMap::new();
        foreign.insert(axum::http::header::ORIGIN, "http://evil.example".parse().unwrap());
        assert_eq!(check_route(State(app.clone()), foreign, Json(req())).await.status(), StatusCode::FORBIDDEN);

        let mut own = HeaderMap::new();
        own.insert(axum::http::header::ORIGIN, "http://127.0.0.1:1".parse().unwrap());
        let ok_res = check_route(State(app), own, Json(req())).await;
        assert_eq!(ok_res.status(), StatusCode::BAD_REQUEST, "valid origin should pass the guard and reach project validation");
        let _ = fs::remove_dir_all(&root);
    }

    fn test_app(root: &Path, cfg_path: PathBuf, addr: &str) -> Arc<App> {
        Arc::new(App {
            graph: serde_json::from_str(crate::DEFAULT_GRAPH).unwrap(),
            brain: crate::Brain::Dry(std::time::Duration::ZERO),
            run: Default::default(),
            files: agent::Files { config: cfg_path, log: root.join("calls.jsonl") },
            usage: Default::default(),
            board: Arc::new(board::Board::load(root.join("board.json"), addr)),
            phone: Default::default(),
        })
    }

    fn own_origin() -> HeaderMap {
        let mut h = HeaderMap::new();
        h.insert(axum::http::header::ORIGIN, "http://127.0.0.1:1".parse().unwrap());
        h
    }

    async fn resp_json(res: Response) -> serde_json::Value {
        serde_json::from_slice(&axum::body::to_bytes(res.into_body(), 1 << 16).await.unwrap()).unwrap()
    }

    #[test]
    fn writers_of_the_projects_file_do_not_overwrite_each_other() {
        let root = std::env::temp_dir().join(format!("hiai-projects-lock-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        let store = root.join("projects.json");
        let threads: Vec<_> = (0..8)
            .map(|i| {
                let (store, dir) = (store.clone(), root.join(format!("p{i}")));
                std::thread::spawn(move || {
                    change_in(&store, "add", Req { id: String::new(), name: format!("P{i}"), folder: dir.display().to_string(), check_command: String::new() }).unwrap();
                })
            })
            .collect();
        for t in threads {
            t.join().unwrap();
        }
        assert_eq!(load(&store).projects.len(), 8, "every add survives");
        let _ = fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn roles_are_saved_reloaded_and_cleared_and_old_files_load() {
        let root = agent::tests::tmp("proj-roles-save");
        let proj_path = root.join("projects.json");
        let repo_dir = root.join("app");
        fs::create_dir_all(&repo_dir).unwrap();

        // an old file without a roles field loads cleanly and omits roles when re-saved empty
        let old_json = json!({"projects": [{"id": "app", "name": "App", "folder": repo_dir.display().to_string()}], "current": "app"});
        fs::write(&proj_path, serde_json::to_vec_pretty(&old_json).unwrap()).unwrap();
        let old = load(&proj_path);
        assert_eq!(old.projects[0].roles, Roles::default());
        assert!(!serde_json::to_string(&old.projects[0]).unwrap().contains("\"roles\""));

        let cfg_path = root.join("agents.json");
        fs::write(
            &cfg_path,
            json!({"agents": [
                {"name": "lead_only", "command": ["true"], "models": [{"name": "m"}]},
                {"name": "full", "command": ["true"], "interactive": ["sh"], "models": [{"name": "m"}]}
            ]})
            .to_string(),
        )
        .unwrap();
        let app = test_app(&root, cfg_path, "127.0.0.1:1");

        let res = set_roles_with(&app, &own_origin(), RolesReq { id: "app".into(), lead: "lead_only/m".into(), builder: "full/m".into(), ..Default::default() }, &proj_path).await;
        assert_eq!(res.status(), StatusCode::OK);
        let body = resp_json(res).await;
        assert_eq!(body["projects"][0]["roles"]["lead"].as_str(), Some("lead_only/m"));
        assert_eq!(body["projects"][0]["roles"]["builder"].as_str(), Some("full/m"));
        assert_eq!(body["here"]["roles"]["builder"].as_str(), Some("full/m"));

        let reloaded = load(&proj_path);
        assert_eq!(reloaded.projects[0].roles, Roles { lead: "lead_only/m".into(), builder: "full/m".into(), ..Default::default() });

        // clearing both roles leaves the saved file without roles again
        let cleared = set_roles_with(&app, &own_origin(), RolesReq { id: "app".into(), lead: String::new(), builder: String::new(), ..Default::default() }, &proj_path).await;
        assert_eq!(cleared.status(), StatusCode::OK);
        let after = load(&proj_path);
        assert_eq!(after.projects[0].roles, Roles::default());
        assert!(!fs::read_to_string(&proj_path).unwrap().contains("\"roles\""));

        let _ = fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn roles_validation_rejects_bad_keys_no_terminal_and_unknown_project() {
        let root = agent::tests::tmp("proj-roles-bad");
        let proj_path = root.join("projects.json");
        let app_dir = root.join("app");
        change_in(&proj_path, "add", Req { id: String::new(), name: "App".into(), folder: app_dir.display().to_string(), check_command: String::new() }).unwrap();

        let cfg_path = root.join("agents.json");
        fs::write(
            &cfg_path,
            json!({"agents": [
                {"name": "lead_only", "command": ["true"], "models": [{"name": "m"}]},
                {"name": "full", "command": ["true"], "interactive": ["sh"], "models": [{"name": "m"}]}
            ]})
            .to_string(),
        )
        .unwrap();
        let app = test_app(&root, cfg_path, "127.0.0.1:1");

        let ok = set_roles_with(&app, &own_origin(), RolesReq { id: "app".into(), lead: "lead_only/m".into(), builder: "full/m".into(), ..Default::default() }, &proj_path).await;
        assert_eq!(ok.status(), StatusCode::OK);

        // unknown project -> 404
        let missing = set_roles_with(&app, &own_origin(), RolesReq { id: "missing".into(), lead: "lead_only/m".into(), builder: "full/m".into(), ..Default::default() }, &proj_path).await;
        assert_eq!(missing.status(), StatusCode::NOT_FOUND);

        // bad keys, control chars, >200 chars, and builder without a terminal command -> 400 and nothing saved
        let long_key = format!("full/{}", "a".repeat(MAX_ROLE_CHARS));
        for (lead, builder) in [
            ("unknown/m", "full/m"),
            ("lead_only/m", "unknown/m"),
            ("noslash", "full/m"),
            ("lead_only/m", "lead_only/m"),
            ("lead_only/m\n", "full/m"),
            ("lead_only/m", "full/m\x07"),
            (long_key.as_str(), "full/m"),
        ] {
            let bad = set_roles_with(&app, &own_origin(), RolesReq { id: "app".into(), lead: lead.into(), builder: builder.into(), ..Default::default() }, &proj_path).await;
            assert_eq!(bad.status(), StatusCode::BAD_REQUEST, "expected 400 for lead={lead:?}, builder={builder:?}");
        }

        let unchanged = load(&proj_path);
        assert_eq!(unchanged.projects[0].roles, Roles { lead: "lead_only/m".into(), builder: "full/m".into(), ..Default::default() });

        let _ = fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn roles_route_requires_write_guard() {
        let root = agent::tests::tmp("proj-roles-guard");
        let app = test_app(&root, PathBuf::from("/nonexistent/agents.json"), "127.0.0.1:1");
        let req = || RolesReq { id: "no-such-project-for-test".into(), lead: String::new(), builder: String::new(), ..Default::default() };

        assert_eq!(roles_route(State(app.clone()), HeaderMap::new(), Json(req())).await.status(), StatusCode::FORBIDDEN);
        let mut foreign = HeaderMap::new();
        foreign.insert(axum::http::header::ORIGIN, "http://evil.example".parse().unwrap());
        assert_eq!(roles_route(State(app.clone()), foreign, Json(req())).await.status(), StatusCode::FORBIDDEN);

        let own_res = roles_route(State(app), own_origin(), Json(req())).await;
        assert_eq!(own_res.status(), StatusCode::NOT_FOUND, "valid origin passes guard and reaches project lookup");

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap().to_string();
        let routed_app = test_app(&root, PathBuf::from("/nonexistent/agents.json"), &addr);
        let router = crate::gated(crate::routes(routed_app), &addr);
        tokio::spawn(async move { axum::serve(listener, router).await });

        let base = format!("http://{addr}");
        let client = reqwest::Client::builder().no_proxy().build().unwrap();
        let page_res = client.get(format!("{base}/projects")).send().await.unwrap();
        let cookie = page_res.headers()[axum::http::header::SET_COOKIE].to_str().unwrap().split(';').next().unwrap().to_string();

        let no_cookie = client
            .post(format!("{base}/projects/roles"))
            .header(axum::http::header::ORIGIN, &base)
            .header(axum::http::header::CONTENT_TYPE, "application/json")
            .body(r#"{"id":"no-such-project-for-test","lead":"","builder":""}"#)
            .send()
            .await
            .unwrap();
        assert_eq!(no_cookie.status(), reqwest::StatusCode::FORBIDDEN);

        let foreign_origin = client
            .post(format!("{base}/projects/roles"))
            .header(axum::http::header::COOKIE, &cookie)
            .header(axum::http::header::ORIGIN, "http://evil.example")
            .header(axum::http::header::CONTENT_TYPE, "application/json")
            .body(r#"{"id":"no-such-project-for-test","lead":"","builder":""}"#)
            .send()
            .await
            .unwrap();
        assert_eq!(foreign_origin.status(), reqwest::StatusCode::FORBIDDEN);

        let valid = client
            .post(format!("{base}/projects/roles"))
            .header(axum::http::header::COOKIE, &cookie)
            .header(axum::http::header::ORIGIN, &base)
            .header(axum::http::header::CONTENT_TYPE, "application/json")
            .body(r#"{"id":"no-such-project-for-test","lead":"","builder":""}"#)
            .send()
            .await
            .unwrap();
        assert_eq!(valid.status(), reqwest::StatusCode::NOT_FOUND);

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_project_without_auto_rounds_and_a_new_project_read_as_off_and_set_auto_in_toggles() {
        let root = agent::tests::tmp("proj-auto-default");
        let store_path = root.join("projects.json");
        fs::create_dir_all(&root).unwrap();
        fs::write(&store_path, r#"{"projects":[{"id":"old","name":"Old","folder":"/x"}]}"#).unwrap();
        assert!(!load(&store_path).projects[0].auto_rounds);

        let mut s = load(&store_path);
        let added = add(&mut s, "New", &root.join("new-app").display().to_string(), "").unwrap();
        assert!(!added.auto_rounds);
        save(&store_path, &s).unwrap();
        assert!(!load(&store_path).projects[1].auto_rounds);

        set_auto_in(&store_path, &AutoReq { id: added.id.clone(), on: true }).unwrap();
        assert!(load(&store_path).projects[1].auto_rounds);
        set_auto_in(&store_path, &AutoReq { id: added.id, on: false }).unwrap();
        assert!(!load(&store_path).projects[1].auto_rounds);

        let _ = fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn once_builders_defaults_to_off_and_route_switches_it_under_guard() {
        let root = agent::tests::tmp("proj-once");
        let store_path = root.join("projects.json");
        fs::create_dir_all(&root).unwrap();
        // stored without once_builders: reads as off and omits the false field when saved
        fs::write(&store_path, r#"{"projects":[{"id":"old","name":"Old","folder":"/x","check_command":"true"}]}"#).unwrap();
        let loaded = load(&store_path);
        assert!(!loaded.projects[0].once_builders);
        assert!(!serde_json::to_string(&loaded.projects[0]).unwrap().contains("\"once_builders\""));

        let app = test_app(&root, PathBuf::from("/nonexistent/agents.json"), "127.0.0.1:1");
        let req = |id: &str, on: bool| OnceReq { id: id.into(), on };
        assert_eq!(set_once_with(&app, &HeaderMap::new(), req("old", true), &store_path).await.status(), StatusCode::FORBIDDEN);
        let mut foreign = HeaderMap::new();
        foreign.insert(axum::http::header::ORIGIN, "http://evil.example".parse().unwrap());
        assert_eq!(set_once_with(&app, &foreign, req("old", true), &store_path).await.status(), StatusCode::FORBIDDEN);
        assert!(!load(&store_path).projects[0].once_builders, "a refused request changes nothing");

        assert_eq!(set_once_with(&app, &own_origin(), req("nope", true), &store_path).await.status(), StatusCode::NOT_FOUND);
        let on_res = set_once_with(&app, &own_origin(), req("old", true), &store_path).await;
        assert_eq!(on_res.status(), StatusCode::OK);
        assert_eq!(resp_json(on_res).await["projects"][0]["once_builders"].as_bool(), Some(true));
        assert!(load(&store_path).projects[0].once_builders);

        let off_res = set_once_with(&app, &own_origin(), req("old", false), &store_path).await;
        assert_eq!(off_res.status(), StatusCode::OK);
        assert!(!load(&store_path).projects[0].once_builders);
        assert!(!fs::read_to_string(&store_path).unwrap().contains("\"once_builders\""));

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap().to_string();
        let routed_app = test_app(&root, PathBuf::from("/nonexistent/agents.json"), &addr);
        let router = crate::gated(crate::routes(routed_app), &addr);
        tokio::spawn(async move { axum::serve(listener, router).await });

        let base = format!("http://{addr}");
        let client = reqwest::Client::builder().no_proxy().build().unwrap();
        let page_res = client.get(format!("{base}/projects")).send().await.unwrap();
        let cookie = page_res.headers()[axum::http::header::SET_COOKIE].to_str().unwrap().split(';').next().unwrap().to_string();
        let valid = client
            .post(format!("{base}/projects/once"))
            .header(axum::http::header::COOKIE, &cookie)
            .header(axum::http::header::ORIGIN, &base)
            .header(axum::http::header::CONTENT_TYPE, "application/json")
            .body(r#"{"id":"no-such-project-for-test","on":true}"#)
            .send()
            .await
            .unwrap();
        assert_eq!(valid.status(), reqwest::StatusCode::NOT_FOUND);

        let _ = fs::remove_dir_all(&root);
    }
}
