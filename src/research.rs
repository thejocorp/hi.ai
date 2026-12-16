//! The Research space (S102): researches made elsewhere (Perplexity, DeepSeek, a paper), kept once as a Markdown note in
//! the vault under research/<project>/, grouped by project. The same text reaches every agent a project uses as a short
//! index skill (title, one line, path) that is linked, never copied, into each agent's project skills folder (the S63
//! links); the agent reads the text with `hi-ai brain read <path>` or opens the file.

use crate::{agent, brain, notemeta, projects, proposal, skills};
use axum::{
    extract::Query,
    http::StatusCode,
    response::{IntoResponse, Response},
    Json,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
};

const MAX_CHARS: usize = 400_000;
const ALL: &str = "all";

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Entry {
    /// relative to the vault
    pub path: String,
    pub title: String,
    pub line: String,
    pub source: String,
    pub date: String,
    /// the project's name, or "all"
    pub project: String,
}

pub fn trash_dir() -> PathBuf {
    agent::state_dir().join("research-trash")
}

pub fn index_dir() -> PathBuf {
    agent::state_dir().join("research-index")
}

fn one(s: &str) -> String {
    notemeta::clean(&s.split_whitespace().collect::<Vec<_>>().join(" "))
}

fn clip(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        return s.to_string();
    }
    format!("{}...", s.chars().take(max).collect::<String>().trim_end())
}

fn slug(s: &str) -> String {
    let w: Vec<String> = s.to_lowercase().split(|c: char| !c.is_ascii_alphanumeric()).filter(|w| !w.is_empty()).take(8).map(String::from).collect();
    if w.is_empty() {
        "research".into()
    } else {
        w.join("-")
    }
}

/// (folder under research/, scope written in the note) for a project name or id; "all" or nothing means every project
pub fn resolve(store: &projects::Store, want: &str) -> Result<(String, String), String> {
    let want = want.trim();
    if want.is_empty() || want.eq_ignore_ascii_case(ALL) {
        return Ok((ALL.into(), ALL.into()));
    }
    match store.projects.iter().find(|p| p.id.eq_ignore_ascii_case(want) || p.name.eq_ignore_ascii_case(want)) {
        Some(p) => Ok((p.id.clone(), p.name.clone())),
        None => {
            let names: Vec<&str> = store.projects.iter().map(|p| p.name.as_str()).collect();
            Err(format!("No project called \"{want}\". Projects: {}. Or use all.", if names.is_empty() { "none yet".into() } else { names.join(", ") }))
        }
    }
}

fn entry(n: &brain::Note) -> Entry {
    let m = |k: &str| n.meta.get(k).cloned().unwrap_or_default();
    let stem = n.path.rsplit('/').next().unwrap_or("").trim_end_matches(".md").to_string();
    Entry {
        path: n.path.clone(),
        title: Some(m("title")).filter(|t| !t.is_empty()).or_else(|| Some(n.line.clone()).filter(|l| !l.is_empty())).unwrap_or(stem),
        line: n.line.clone(),
        source: m("source"),
        date: Some(m("date")).filter(|d| !d.is_empty()).unwrap_or_else(|| m("verified")),
        project: Some(m("scope")).filter(|s| !s.is_empty()).unwrap_or_else(|| ALL.into()),
    }
}

/// every note under research/, by project then newest first (notes that come from a report check are "all")
pub fn list(vault: &Path) -> Vec<Entry> {
    let mut v: Vec<Entry> = brain::Index::new(vault.to_path_buf()).notes.values().filter(|n| n.path.starts_with("research/")).map(entry).collect();
    v.sort_by(|a, b| a.project.to_lowercase().cmp(&b.project.to_lowercase()).then(b.date.cmp(&a.date)).then(a.path.cmp(&b.path)));
    v
}

fn of_project<'a>(all: &'a [Entry], name: &'a str) -> impl Iterator<Item = &'a Entry> {
    all.iter().filter(move |e| e.project.eq_ignore_ascii_case(name) || e.project == ALL)
}

/// Yes for the vault's own repository, as `proposal::answer` does it: commit only these paths when the vault is a git folder
fn commit(vault: &Path, paths: &[String], msg: &str) -> String {
    if !proposal::git(vault, &["rev-parse", "--is-inside-work-tree"]).is_ok_and(|s| s == "true") {
        return "saved".into();
    }
    let mut add = vec!["add", "-A", "--"];
    add.extend(paths.iter().map(String::as_str));
    let mut c = vec!["commit", "-q", "-m", msg, "--"];
    c.extend(paths.iter().map(String::as_str));
    match proposal::git(vault, &add).and_then(|_| proposal::git(vault, &c)) {
        Ok(_) => "saved and committed".into(),
        Err(e) => format!("saved, not committed: {e}"),
    }
}

pub struct New<'a> {
    pub title: &'a str,
    pub text: &'a str,
    /// where it came from, free text
    pub source: &'a str,
    /// the day it was made, YYYY-MM-DD; empty means today
    pub date: &'a str,
    pub project: &'a str,
}

/// the first sentence of the first plain paragraph, for the one line
fn first_line(body: &str, fallback: &str) -> String {
    let p =
        body.lines().map(str::trim).find(|l| !l.is_empty() && !l.starts_with('#') && !l.starts_with("```") && !l.starts_with('|')).map(|l| l.trim_start_matches(['-', '*', '>', ' '])).unwrap_or("");
    let s = one(p);
    let s = s.find(". ").map_or(s.as_str(), |i| &s[..=i]).to_string();
    if s.is_empty() {
        fallback.to_string()
    } else {
        clip(&s, 160)
    }
}

/// The note a research becomes (front matter, one line, overview; not stamped yet) and the free path it gets under
/// research/<project>/. Refuses a bad title, text, date or project before anything is written.
fn prepare(vault: &Path, store: &projects::Store, n: &New) -> Result<(String, String, String), String> {
    let title = one(n.title);
    if title.is_empty() || title.chars().count() > 200 {
        return Err("Give the research a title of 1 to 200 characters.".into());
    }
    let text = n.text.trim();
    if text.is_empty() || text.chars().count() > MAX_CHARS {
        return Err(format!("The text must be 1 to {MAX_CHARS} characters. PDF and Word files are not read yet: paste the text or save it as Markdown."));
    }
    let today = notemeta::today();
    let date = if n.date.trim().is_empty() { today.clone() } else { n.date.trim().to_string() };
    if notemeta::add_days(&date, 0).is_none() {
        return Err("The date must look like 2026-11-16.".into());
    }
    let (folder, scope) = resolve(store, n.project)?;
    // a dropped file may carry its own front matter; the note has one block only
    let body = if text.starts_with("---") { brain::front_matter_fields(text).1.trim() } else { text };
    let note = format!(
        "---\nline: {}\noverview: |\n  {}\ntitle: {title}\nkind: external\nsource: {}\ndate: {date}\nadded: {today}\nstatus: active\nscope: {}\n---\n\n{body}\n",
        first_line(body, &title),
        clip(&one(&body.lines().filter(|l| !l.trim_start().starts_with('#')).collect::<Vec<_>>().join(" ")), 600),
        one(n.source),
        notemeta::clean(&scope),
    );
    let base = format!("{date}-{}", slug(&title));
    let rel = (1..1000)
        .map(|k| if k == 1 { format!("research/{folder}/{base}.md") } else { format!("research/{folder}/{base}-{k}.md") })
        .find(|r| !vault.join(r).exists())
        .ok_or("Too many researches with this title.")?;
    Ok((rel, note, title))
}

/// The person's own add on the Research page: the note is written and committed at once.
pub fn add(vault: &Path, store: &projects::Store, n: &New) -> Result<Entry, String> {
    let (rel, note, title) = prepare(vault, store, n)?;
    let note = notemeta::stamp(&note, &notemeta::today());
    let file = vault.join(&rel);
    fs::create_dir_all(file.parent().unwrap_or(vault)).and_then(|_| fs::write(&file, &note)).map_err(|e| format!("Cannot write {}: {e}", file.display()))?;
    commit(vault, std::slice::from_ref(&rel), &format!("research: {title}"));
    list(vault).into_iter().find(|e| e.path == rel).ok_or_else(|| "The note was written but the brain does not list it.".into())
}

/// The way in for agents and scripts (`hi-ai research add`): the research becomes a proposal that waits for the person's
/// yes on the Brain page, like every other change to the vault; the yes writes, stamps and commits it. Returns the
/// proposal's id and the path the note gets. Only the vault folder itself is made when it is missing.
pub fn propose(vault: &Path, dir: &Path, store: &projects::Store, n: &New, why: &str, agent: &str) -> Result<(String, String), String> {
    let (rel, note, title) = prepare(vault, store, n)?;
    fs::create_dir_all(vault).map_err(|e| format!("Cannot make the vault {}: {e}", vault.display()))?;
    let why = if why.trim().is_empty() { format!("research: {title}") } else { why.trim().to_string() };
    let id = proposal::propose(dir, vault, &rel, &note, &why, agent, false)?;
    Ok((id, rel))
}

fn checked(vault: &Path, path: &str) -> Result<PathBuf, String> {
    let p = brain::safe(path)?;
    let f = vault.join(&p);
    if !p.starts_with("research/") || !p.ends_with(".md") || !f.is_file() {
        return Err("That is not a research in the vault.".into());
    }
    Ok(f)
}

/// the text of one research, without its front matter
pub fn read(vault: &Path, path: &str) -> Result<(Entry, String), String> {
    let f = checked(vault, path)?;
    let text = fs::read_to_string(&f).map_err(|e| e.to_string())?;
    let e = list(vault).into_iter().find(|e| e.path == path).ok_or("That research is not in the brain.")?;
    Ok((e, brain::front_matter_fields(&text).1.trim().to_string()))
}

/// the research moves to another project: the same file name in the other folder, the scope field changed, one commit
pub fn set_project(vault: &Path, store: &projects::Store, path: &str, project: &str) -> Result<Entry, String> {
    let f = checked(vault, path)?;
    let (folder, scope) = resolve(store, project)?;
    let name = path.rsplit('/').next().unwrap_or("");
    let rel = format!("research/{folder}/{name}");
    if rel == path {
        return list(vault).into_iter().find(|e| e.path == path).ok_or_else(|| "That research is not in the brain.".into());
    }
    if vault.join(&rel).exists() {
        return Err(format!("{rel} is already there."));
    }
    let text = notemeta::set_field(&fs::read_to_string(&f).map_err(|e| e.to_string())?, "scope", &scope)?;
    let to = vault.join(&rel);
    fs::create_dir_all(to.parent().unwrap_or(vault)).and_then(|_| fs::write(&to, text)).and_then(|_| fs::remove_file(&f)).map_err(|e| e.to_string())?;
    commit(vault, &[path.to_string(), rel.clone()], &format!("research: move {name} to {scope}"));
    list(vault).into_iter().find(|e| e.path == rel).ok_or_else(|| "The note moved but the brain does not list it.".into())
}

/// to the trash folder, never a hard delete; the vault's history keeps it too
pub fn remove(vault: &Path, trash: &Path, path: &str) -> Result<PathBuf, String> {
    let f = checked(vault, path)?;
    let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let to = trash.join(format!("{stamp}-{}", path.rsplit('/').next().unwrap_or("research.md")));
    fs::create_dir_all(trash).map_err(|e| format!("Cannot make {}: {e}", trash.display()))?;
    fs::copy(&f, &to).and_then(|_| fs::remove_file(&f)).map_err(|e| format!("Cannot move it to {}: {e}", to.display()))?;
    commit(vault, &[path.to_string()], &format!("research: remove {}", path.rsplit('/').next().unwrap_or("")));
    Ok(to)
}

// ---------- the index every agent of a project reads ----------

fn skill_text(name: &str, id: &str, vault: &Path, items: &[&Entry]) -> String {
    let mut s = format!(
        "---\nname: research-{id}\ndescription: Use when you start work on {} or need background: it lists the research collected for this project ({}), each with its path.\n---\n\n# Research for {name}\n\nCollected by hi.ai. The texts live in the vault ({}); this list is made by hi.ai and is always current. Search them with `hi-ai brain find <words>`, read one with `hi-ai brain read <path>`, or open the file.\n\n",
        one(name),
        items.len(),
        vault.display()
    );
    for e in items {
        let from = if e.source.is_empty() { String::new() } else { format!(", {}", e.source) };
        s.push_str(&format!("- **{}** ({}{from}): {}\n  `{}`\n", e.title, if e.date.is_empty() { "no date" } else { &e.date }, e.line, e.path));
    }
    s
}

fn state_row(real: &Path, p: &skills::Place) -> Value {
    let at = p.dir.join(real.file_name().unwrap_or_default());
    let same = fs::canonicalize(&at).ok().is_some_and(|a| fs::canonicalize(real).ok() == Some(a));
    json!({"agent": p.agent, "label": skills::label_of(p.agent), "state": if same { "linked" } else { "not linked" }})
}

/// Writes this project's index (nothing to list: takes it out again) and links it into each place; one row per agent.
/// A link is the S63 link: never over something that is there.
pub fn sync_project(root: &Path, vault: &Path, project: &projects::Project, all: &[Entry], places: &[skills::Place]) -> Vec<Value> {
    let items: Vec<&Entry> = of_project(all, &project.name).collect();
    let real = root.join(format!("research-{}", project.id));
    let mine: Vec<&skills::Place> = places.iter().filter(|p| p.scope == "project").collect();
    if items.is_empty() {
        for p in &mine {
            let _ = skills::unlink(&real, p);
        }
        let _ = fs::remove_dir_all(&real);
        return vec![];
    }
    let text = skill_text(&project.name, &project.id, vault, &items);
    if let Err(e) = crate::savefile::write(&real.join("SKILL.md"), &text) {
        return vec![json!({"agent": "shared", "label": skills::label_of("shared"), "state": "not linked", "why": format!("Cannot write the index: {e}")})];
    }
    mine.iter()
        .map(|p| {
            let mut row = state_row(&real, p);
            if row["state"] == "not linked" {
                if let Err(e) = skills::link(&real, p) {
                    row["why"] = json!(e);
                }
                row["state"] = state_row(&real, p)["state"].clone();
            }
            row
        })
        .collect()
}

/// the index of every project whose folder is on this computer; (project id, rows)
pub fn sync_all(vault: &Path, store: &projects::Store) -> Vec<(String, Vec<Value>)> {
    let all = list(vault);
    store
        .projects
        .iter()
        .filter(|p| projects::expand(&p.folder).is_dir())
        .map(|p| (p.id.clone(), sync_project(&index_dir(), vault, p, &all, &skills::places_for(Some(projects::expand(&p.folder))))))
        .collect()
}

/// after a change: every agent's index, then OpenViking when it is set up (only what changed); one line for the person
pub async fn after_change(vault: PathBuf, note: String) -> (String, Vec<(String, Vec<Value>)>) {
    let v2 = vault.clone();
    let rows = tokio::task::spawn_blocking(move || sync_all(&v2, &projects::load(&projects::path()))).await.unwrap_or_default();
    let sent = match crate::viking::from_env() {
        Some(v) => match crate::viking::sync(&v, &vault).await {
            Ok(s) => format!(" OpenViking: {}", s.trim()),
            Err(e) => format!(" Not sent to OpenViking ({e}). Run hi-ai brain sync."),
        },
        None => String::new(),
    };
    (format!("{note}.{sent}"), rows)
}

// ---------- the page ----------

async fn list_route() -> Response {
    let out = tokio::task::spawn_blocking(|| {
        let (vault, store) = (brain::vault_path(), projects::load(&projects::path()));
        let all = list(&vault);
        let agents: Vec<Value> = store
            .projects
            .iter()
            .filter(|p| projects::expand(&p.folder).is_dir() && of_project(&all, &p.name).next().is_some())
            .map(|p| {
                let real = index_dir().join(format!("research-{}", p.id));
                let rows: Vec<Value> = skills::places_for(Some(projects::expand(&p.folder))).iter().filter(|x| x.scope == "project").map(|x| state_row(&real, x)).collect();
                json!({"project": p.name, "agents": rows})
            })
            .collect();
        json!({"projects": store.projects.iter().map(|p| json!({"id": p.id, "name": p.name})).collect::<Vec<_>>(), "items": all, "indexes": agents})
    })
    .await
    .unwrap_or_default();
    Json(out).into_response()
}

async fn read_route(Query(q): Query<HashMap<String, String>>) -> Response {
    let path = q.get("path").cloned().unwrap_or_default();
    match tokio::task::spawn_blocking(move || read(&brain::vault_path(), &path)).await {
        Ok(Ok((e, text))) => Json(json!({"entry": e, "text": text})).into_response(),
        Ok(Err(e)) => (StatusCode::BAD_REQUEST, Json(json!({"error": e}))).into_response(),
        Err(_) => (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({"error": "The read failed."}))).into_response(),
    }
}

#[derive(Deserialize)]
pub struct Req {
    #[serde(default)]
    title: String,
    #[serde(default)]
    text: String,
    #[serde(default)]
    source: String,
    #[serde(default)]
    date: String,
    #[serde(default)]
    project: String,
    #[serde(default)]
    path: String,
}

async fn change(r: Req, what: &'static str) -> Response {
    let done = tokio::task::spawn_blocking(move || {
        let (vault, store) = (brain::vault_path(), projects::load(&projects::path()));
        match what {
            "add" => add(&vault, &store, &New { title: &r.title, text: &r.text, source: &r.source, date: &r.date, project: &r.project }).map(|e| format!("Kept as {}", e.path)),
            "move" => set_project(&vault, &store, &r.path, &r.project).map(|e| format!("Moved to {}", e.project)),
            _ => remove(&vault, &trash_dir(), &r.path).map(|t| format!("Removed. A copy is in {}", t.display())),
        }
    })
    .await;
    match done {
        Ok(Ok(note)) => {
            let (msg, indexes) = after_change(brain::vault_path(), note).await;
            Json(json!({"message": msg, "indexes": indexes.into_iter().map(|(p, r)| json!({"project": p, "agents": r})).collect::<Vec<_>>()})).into_response()
        }
        Ok(Err(e)) => (StatusCode::BAD_REQUEST, Json(json!({"error": e}))).into_response(),
        Err(_) => (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({"error": "The change failed."}))).into_response(),
    }
}

pub async fn add_route(Json(r): Json<Req>) -> Response {
    change(r, "add").await
}

async fn move_route(Json(r): Json<Req>) -> Response {
    change(r, "move").await
}

pub async fn remove_route(Json(r): Json<Req>) -> Response {
    change(r, "remove").await
}

// ---------- the command line ----------

const USAGE: &str = "usage: hi-ai research add <file.md|file.txt> --project <name|all> [--title T] [--source S] [--date YYYY-MM-DD] [--why W]\n       (a proposal: the note is kept after your yes on the Brain page)\n       hi-ai research list [--project <name|all>]";

fn flag(args: &[String], name: &str) -> Option<String> {
    args.iter().position(|a| a == name).and_then(|i| args.get(i + 1)).cloned()
}

pub async fn cli(args: &[String]) -> i32 {
    let (vault, store) = (brain::vault_path(), projects::load(&projects::path()));
    match args.first().map(String::as_str) {
        Some("add") => {
            let (Some(file), Some(project)) = (args.get(1).filter(|a| !a.starts_with("--")), flag(args, "--project")) else {
                eprintln!("{USAGE}");
                return 2;
            };
            if !file.ends_with(".md") && !file.ends_with(".txt") && !file.ends_with(".markdown") {
                eprintln!("Only .md and .txt files are read for now. PDF and Word files come later: save the text as Markdown first.");
                return 1;
            }
            let text = match fs::read_to_string(file) {
                Ok(t) => t,
                Err(e) => {
                    eprintln!("Cannot read {file}: {e}");
                    return 1;
                }
            };
            let heading = text.lines().find_map(|l| l.strip_prefix("# ")).map(str::to_string);
            let stem = Path::new(file).file_stem().map(|s| s.to_string_lossy().replace(['-', '_'], " ")).unwrap_or_default();
            let title = flag(args, "--title").or(heading).unwrap_or(stem);
            let n = New { title: &title, text: &text, source: &flag(args, "--source").unwrap_or_default(), date: &flag(args, "--date").unwrap_or_default(), project: &project };
            let agent = std::env::var("HI_AI_AGENT_NAME").unwrap_or_default();
            match propose(&vault, &proposal::dir(), &store, &n, &flag(args, "--why").unwrap_or_default(), &agent) {
                Ok((id, rel)) => {
                    println!("proposal {id} waits for a yes on the brain page; on a yes it is kept as {rel}");
                    0
                }
                Err(e) => {
                    eprintln!("{e}");
                    1
                }
            }
        }
        Some("list") => {
            let want = match flag(args, "--project").map(|p| resolve(&store, &p)) {
                Some(Ok((_, scope))) => Some(scope),
                Some(Err(e)) => {
                    eprintln!("{e}");
                    return 1;
                }
                None => None,
            };
            let all = list(&vault);
            let mut last = String::new();
            for e in all.iter().filter(|e| want.as_ref().is_none_or(|w| e.project.eq_ignore_ascii_case(w))) {
                if e.project != last {
                    println!("{}", e.project);
                    last = e.project.clone();
                }
                println!("  {} ({}{})\n    {}", e.title, e.date, if e.source.is_empty() { String::new() } else { format!(", {}", e.source) }, e.path);
            }
            if all.is_empty() {
                println!("No research yet. Add one: hi-ai research add <file> --project <name>");
            }
            0
        }
        _ => {
            eprintln!("{USAGE}");
            2
        }
    }
}

/// this module's routes; main.rs merges them into the listener, behind its doors
pub(crate) fn routes() -> axum::Router<std::sync::Arc<crate::App>> {
    use axum::routing::{get, post};
    axum::Router::new()
        .route("/research.json", get(list_route))
        .route("/research/read", get(read_route))
        .route("/research/add", post(add_route))
        .route("/research/move", post(move_route))
        .route("/research/remove", post(remove_route))
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Rig {
        vault: PathBuf,
        store: projects::Store,
        base: PathBuf,
    }

    fn rig(tag: &str) -> Rig {
        let base = agent::tests::tmp(&format!("research-{tag}"));
        let vault = base.join("vault");
        fs::create_dir_all(&vault).unwrap();
        let git = |a: &[&str]| {
            assert!(std::process::Command::new("git").arg("-C").arg(&vault).args(["-c", "user.name=t", "-c", "user.email=t@example.invalid"]).args(a).output().unwrap().status.success(), "{a:?}")
        };
        git(&["init", "-q"]);
        // the vault commits with its own name, so the test does not depend on the machine having one
        git(&["config", "user.name", "t"]);
        git(&["config", "user.email", "t@example.invalid"]);
        let mut store = projects::Store::default();
        for n in ["Alpha Web", "Beta CLI"] {
            let f = base.join(n.replace(' ', "-"));
            fs::create_dir_all(&f).unwrap();
            projects::add(&mut store, n, f.to_str().unwrap(), "").unwrap();
        }
        Rig { vault, store, base }
    }

    fn put(r: &Rig, title: &str, project: &str) -> Entry {
        let n = New { title, text: "Heat pumps beat boilers. More lines follow here.\n\n## Detail\nMore.", source: "Perplexity", date: "2026-11-10", project };
        add(&r.vault, &r.store, &n).unwrap()
    }

    fn places(r: &Rig, project: &str) -> Vec<skills::Place> {
        let f = r.base.join(project);
        skills::places(&r.base.join("home"), &r.base.join("claude"), &r.base.join("hermes"), Some(&f))
    }

    fn sync(r: &Rig, i: usize) -> Vec<Value> {
        let p = &r.store.projects[i];
        sync_project(&r.base.join("index"), &r.vault, p, &list(&r.vault), &places(r, p.folder.rsplit('/').next().unwrap()))
    }

    #[test]
    fn a_research_is_kept_once_under_its_project_with_front_matter_and_one_commit() {
        let r = rig("keep");
        let e = put(&r, "Heat pumps: a survey", "beta cli");
        assert_eq!(e.path, "research/beta-cli/2026-11-10-heat-pumps-a-survey.md");
        assert_eq!((e.project.as_str(), e.source.as_str(), e.date.as_str(), e.title.as_str()), ("Beta CLI", "Perplexity", "2026-11-10", "Heat pumps: a survey"));
        assert_eq!(e.line, "Heat pumps beat boilers.");
        let text = fs::read_to_string(r.vault.join(&e.path)).unwrap();
        assert!(
            text.starts_with("---\nline: Heat pumps beat boilers.\n")
                && text.contains("kind: external\n")
                && text.contains("verified: ")
                && text.contains("check_after: ")
                && text.contains("scope: Beta CLI\n"),
            "{text}"
        );
        let log = std::process::Command::new("git").arg("-C").arg(&r.vault).args(["log", "--format=%s"]).output().unwrap();
        assert_eq!(String::from_utf8_lossy(&log.stdout).trim(), "research: Heat pumps: a survey");
        assert_eq!(put(&r, "Heat pumps: a survey", "beta cli").path, "research/beta-cli/2026-11-10-heat-pumps-a-survey-2.md", "the same title again is a second note, not an overwrite");
    }

    #[test]
    fn a_research_from_the_command_line_waits_for_a_yes_before_it_is_kept() {
        let r = rig("propose");
        let dir = r.base.join("proposals");
        let n = New { title: "Heat pumps: a survey", text: "Heat pumps beat boilers. More lines follow here.", source: "Perplexity", date: "2026-11-10", project: "beta cli" };
        let (id, rel) = propose(&r.vault, &dir, &r.store, &n, "", "nyx").unwrap();
        assert_eq!(rel, "research/beta-cli/2026-11-10-heat-pumps-a-survey.md");
        assert!(!r.vault.join(&rel).exists() && list(&r.vault).is_empty(), "nothing in the vault before the yes");
        let waiting = proposal::list(&dir, &r.vault);
        assert_eq!(waiting.len(), 1, "one proposal waits");
        assert!(waiting[0].to_string().contains("research: Heat pumps: a survey") && waiting[0].to_string().contains("nyx"), "{}", waiting[0]);
        proposal::answer(&dir, &r.vault, &id, true).unwrap();
        let e = list(&r.vault).into_iter().find(|e| e.path == rel).expect("kept after the yes");
        assert_eq!((e.project.as_str(), e.source.as_str()), ("Beta CLI", "Perplexity"));
        let text = fs::read_to_string(r.vault.join(&rel)).unwrap();
        assert!(text.contains("kind: external\n") && text.contains("verified: ") && text.contains("check_after: "), "stamped at the yes: {text}");
        let (id2, _) = propose(&r.vault, &dir, &r.store, &New { title: "Second", ..n }, "my reason", "").unwrap();
        proposal::answer(&dir, &r.vault, &id2, false).unwrap();
        assert!(!r.vault.join("research/beta-cli/2026-11-10-second.md").exists(), "a no keeps nothing");
        assert!(propose(&r.vault, &dir, &r.store, &New { project: "gamma", ..n }, "", "").is_err(), "a bad project is refused before any proposal");
    }

    #[test]
    fn an_unknown_project_a_bad_date_and_an_empty_text_are_refused_and_write_nothing() {
        let r = rig("refuse");
        let base = New { title: "T", text: "Body.", source: "", date: "", project: "alpha web" };
        for (n, why) in [
            (New { project: "gamma", ..base }, "No project called"),
            (New { date: "16 Nov", ..base }, "2026-11-16"),
            (New { text: "  ", ..base }, "PDF and Word"),
            (New { title: " ", ..base }, "title"),
        ] {
            let e = add(&r.vault, &r.store, &n).unwrap_err();
            assert!(e.contains(why), "{e}");
        }
        assert!(!r.vault.join("research").exists());
    }

    #[test]
    fn a_dropped_file_with_its_own_front_matter_is_kept_with_one_block_only() {
        let r = rig("front");
        let n = New { title: "Own", text: "---\ntitle: Other\nscope: elsewhere\n---\n# Heading\nThe text.", source: "", date: "", project: "all" };
        let e = add(&r.vault, &r.store, &n).unwrap();
        let t = fs::read_to_string(r.vault.join(&e.path)).unwrap();
        assert_eq!(t.matches("\n---\n").count() + usize::from(t.starts_with("---\n")), 2, "{t}");
        assert!(t.contains("scope: all\n") && !t.contains("elsewhere") && t.contains("The text."), "{t}");
    }

    // skill links exist only on Unix (skills.rs), so the research skill reaches no agent on Windows
    #[cfg(unix)]
    #[test]
    fn an_agent_of_one_project_sees_only_its_own_and_the_all_projects_research() {
        let r = rig("scope");
        put(&r, "Alpha only", "Alpha Web");
        put(&r, "Beta only", "Beta CLI");
        put(&r, "For everyone", "all");
        let rows = sync(&r, 0);
        assert!(rows.len() == 3 && rows.iter().all(|x| x["state"] == "linked"), "{rows:?}");
        let alpha = fs::read_to_string(places(&r, "Alpha-Web")[4].dir.join("research-alpha-web/SKILL.md")).unwrap();
        assert!(alpha.contains("Alpha only") && alpha.contains("For everyone") && !alpha.contains("Beta only"), "{alpha}");
        assert!(alpha.contains("research/alpha-web/2026-11-10-alpha-only.md") && alpha.contains("hi-ai brain read"), "{alpha}");
        for p in places(&r, "Alpha-Web").iter().filter(|p| p.scope == "project") {
            let at = p.dir.join("research-alpha-web");
            assert!(fs::symlink_metadata(&at).unwrap().file_type().is_symlink(), "{} is a link, not a copy", at.display());
        }
        let beta = sync(&r, 1);
        assert!(beta.len() == 3, "{beta:?}");
        let b = fs::read_to_string(places(&r, "Beta-CLI")[4].dir.join("research-beta-cli/SKILL.md")).unwrap();
        assert!(b.contains("Beta only") && !b.contains("Alpha only"), "{b}");
    }

    #[test]
    fn the_index_skill_passes_hi_ais_own_skill_check() {
        let r = rig("check");
        put(&r, "One", "Alpha Web");
        sync(&r, 0);
        let c = crate::hygiene::check_skill(&r.base.join("index/research-alpha-web/SKILL.md"), "");
        assert!(c.problems.is_empty(), "{:?}", c.problems);
    }

    #[test]
    fn removing_a_research_leaves_every_index_and_goes_to_the_trash_folder_not_to_nothing() {
        let r = rig("remove");
        let a = put(&r, "Keep me", "Alpha Web");
        let b = put(&r, "Drop me", "Alpha Web");
        sync(&r, 0);
        let trash = remove(&r.vault, &r.base.join("trash"), &b.path).unwrap();
        assert!(!r.vault.join(&b.path).exists() && trash.is_file() && fs::read_to_string(&trash).unwrap().contains("Drop me"));
        sync(&r, 0);
        let s = fs::read_to_string(r.base.join("index/research-alpha-web/SKILL.md")).unwrap();
        assert!(s.contains("Keep me") && !s.contains("Drop me"), "{s}");
        remove(&r.vault, &r.base.join("trash"), &a.path).unwrap();
        assert!(sync(&r, 0).is_empty());
        for p in places(&r, "Alpha-Web").iter().filter(|p| p.scope == "project") {
            assert!(fs::symlink_metadata(p.dir.join("research-alpha-web")).is_err(), "the link is gone from {}", p.dir.display());
        }
        assert!(!r.base.join("index/research-alpha-web").exists());
    }

    #[test]
    fn a_path_outside_research_cannot_be_read_or_removed() {
        let r = rig("path");
        fs::write(r.vault.join("secret.md"), "x").unwrap();
        for bad in ["secret.md", "../x.md", "research/../secret.md", "research/none.md"] {
            assert!(read(&r.vault, bad).is_err() && remove(&r.vault, &r.base.join("trash"), bad).is_err(), "{bad}");
        }
        assert!(r.vault.join("secret.md").exists());
    }

    #[test]
    fn moving_a_research_to_another_project_changes_folder_scope_and_both_indexes() {
        let r = rig("move");
        let e = put(&r, "Wanderer", "Alpha Web");
        let m = set_project(&r.vault, &r.store, &e.path, "beta cli").unwrap();
        assert_eq!((m.path.as_str(), m.project.as_str()), ("research/beta-cli/2026-11-10-wanderer.md", "Beta CLI"));
        assert!(!r.vault.join(&e.path).exists());
        assert!(sync(&r, 0).is_empty());
        assert_eq!(sync(&r, 1).len(), 3);
        assert!(fs::read_to_string(r.base.join("index/research-beta-cli/SKILL.md")).unwrap().contains("Wanderer"));
    }
}
