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

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Project {
    pub id: String,
    pub name: String,
    pub folder: String,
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

fn path() -> PathBuf {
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

/// adds a project; a folder that does not exist yet is made, so "new project" can start from nothing
pub fn add(s: &mut Store, name: &str, folder: &str) -> Result<Project, String> {
    let name = name.trim();
    if name.is_empty() || name.chars().count() > 60 {
        return Err("Give the project a name of 1 to 60 characters.".into());
    }
    let folder = folder.trim().trim_end_matches(std::path::is_separator);
    if !Path::new(folder).is_absolute() && !folder.starts_with("~/") {
        return Err("The folder must be a full path, such as ~/src/my-app.".into());
    }
    let real = expand(folder);
    if s.projects.iter().any(|p| expand(&p.folder) == real) {
        return Err(format!("{folder} is already a project."));
    }
    fs::create_dir_all(&real).map_err(|e| format!("Cannot make the folder {folder}: {e}"))?;
    let p = Project { id: slug(name, &s.projects), name: name.into(), folder: real.display().to_string() };
    s.projects.push(p.clone());
    s.current = Some(p.id.clone());
    Ok(p)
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
        json!({"id": p.id, "name": p.name, "folder": w.unwrap_or(&p.folder), "worktree": w})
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
}

/// one change at a time: add, switch or remove
fn change(what: &str, r: Req) -> Result<serde_json::Value, String> {
    let p = path();
    let mut s = load(&p);
    match what {
        "add" => {
            add(&mut s, &r.name, &r.folder)?;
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
    save(&p, &s)?;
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

pub async fn current_route(State(app): State<Arc<App>>, headers: HeaderMap, Json(r): Json<Req>) -> Response {
    route(app, headers, "current", r).await
}

pub async fn remove_route(State(app): State<Arc<App>>, headers: HeaderMap, Json(r): Json<Req>) -> Response {
    route(app, headers, "remove", r).await
}

#[cfg(test)]
mod tests {
    use super::*;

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
        let a = add(&mut s, "Paint Shop", &root.join("paint-shop").display().to_string()).unwrap();
        assert_eq!((a.id.as_str(), s.current.as_deref()), ("paint-shop", Some("paint-shop")));
        let b = add(&mut s, "Paint  Shop!", &root.join("new/health").display().to_string()).unwrap();
        assert_eq!(b.id, "paint-shop-2");
        assert!(root.join("new/health").is_dir(), "a new project's folder is made");
        assert!(add(&mut s, "Again", &format!("{}/", root.join("paint-shop").display())).unwrap_err().contains("already a project"));
        assert!(add(&mut s, "", "/tmp").is_err() && add(&mut s, "Rel", "src/x").is_err());
        let p = root.join("projects.json");
        save(&p, &s).unwrap();
        assert_eq!(load(&p).projects, s.projects);
        fs::remove_dir_all(&root).unwrap();
    }
}
