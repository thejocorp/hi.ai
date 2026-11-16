//! The slice ledger of loop engineering (Plan, Slice, Execute, Verify): per project folder, slices with a goal, the files
//! they touch and a check command that must exit 0. hi.ai runs the check itself in a terminal and records the result, so
//! a slice is done when its check says so, and two failed checks in a row call for a fresh session instead of a third try.

use crate::{agent::state_dir, board, term, App};
use axum::{
    extract::{Query, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

const MAX_ROWS: usize = 100;
const MAX_FIELD: usize = 2000;
/// failed checks in a row after which the page asks for a fresh session
pub const STRIKES: u32 = 2;

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Row {
    pub id: u64,
    pub goal: String,
    #[serde(default)]
    pub files: String,
    #[serde(default)]
    pub verify: String,
    /// open, running, passed or failed
    #[serde(default)]
    pub status: String,
    /// failed checks since the last pass
    #[serde(default)]
    pub fails: u32,
}

type Book = BTreeMap<String, Vec<Row>>;

/// one writer at a time: the page saves while a check's end may record its result
static LOCK: Mutex<()> = Mutex::new(());

fn path() -> PathBuf {
    state_dir().join("ledger.json")
}

fn load(p: &Path) -> Book {
    fs::read_to_string(p).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
}

fn store(p: &Path, b: &Book) -> Result<(), String> {
    fs::create_dir_all(p.parent().unwrap_or(p)).map_err(|e| e.to_string())?;
    let tmp = p.with_extension("json.tmp");
    fs::write(&tmp, serde_json::to_vec_pretty(b).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
    fs::rename(&tmp, p).map_err(|e| e.to_string())
}

/// a check's end: passed clears the strikes, anything else adds one
pub fn record(folder: &str, id: u64, code: i32) {
    record_at(&path(), folder, id, code)
}

fn record_at(p: &Path, folder: &str, id: u64, code: i32) {
    let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut b = load(p);
    if let Some(r) = b.get_mut(folder).and_then(|rows| rows.iter_mut().find(|r| r.id == id)) {
        (r.status, r.fails) = if code == 0 { ("passed".into(), 0) } else { ("failed".into(), r.fails + 1) };
        let _ = store(p, &b);
    }
}

fn check(rows: &[Row]) -> Result<(), String> {
    if rows.len() > MAX_ROWS {
        return Err(format!("At most {MAX_ROWS} slices per project."));
    }
    if rows.iter().any(|r| [&r.goal, &r.files, &r.verify].iter().any(|f| f.chars().count() > MAX_FIELD)) {
        return Err(format!("A field is longer than {MAX_FIELD} characters."));
    }
    let mut ids: Vec<u64> = rows.iter().map(|r| r.id).collect();
    ids.sort_unstable();
    ids.dedup();
    if ids.len() != rows.len() {
        return Err("Two slices have the same id.".into());
    }
    Ok(())
}

fn err(code: StatusCode, msg: &str) -> Response {
    (code, Json(json!({"error": msg}))).into_response()
}

#[derive(Deserialize)]
pub struct Where {
    #[serde(default)]
    folder: String,
}

pub async fn get_rows(State(app): State<Arc<App>>, headers: HeaderMap, Query(q): Query<Where>) -> Response {
    if let Err(e) = board::guard_read(&app, &headers) {
        return e.into_response();
    }
    settle(&app.board, &load(&path()).remove(&q.folder).unwrap_or_default()).await;
    Json(json!({"rows": load(&path()).remove(&q.folder).unwrap_or_default(), "strikes": STRIKES})).into_response()
}

/// a check's end reaches the page before its result is written (the terminal reports the exit first), so a read waits for that write
async fn settle(board: &board::Board, rows: &[Row]) {
    for r in rows.iter().filter(|r| r.status == "running") {
        if let Some(t) = board.term(&format!("check-{}", r.id)).filter(|t| t.exit_code().is_some()) {
            let _ = tokio::time::timeout(std::time::Duration::from_secs(5), t.wait_done()).await;
        }
    }
}

/// the server owns a slice's check state, since a check can end while the page holds an older copy; a changed check command starts it over
fn keep_check_state(old: &[Row], mut r: Row) -> Row {
    if let Some(o) = old.iter().find(|o| o.id == r.id) {
        if o.verify == r.verify {
            (r.status, r.fails) = (o.status.clone(), o.fails);
        } else if o.status == "running" {
            r.status = o.status.clone();
        }
    }
    r
}

#[derive(Deserialize)]
pub struct Save {
    #[serde(default)]
    folder: String,
    rows: Vec<Row>,
}

pub async fn save(State(app): State<Arc<App>>, headers: HeaderMap, Json(s): Json<Save>) -> Response {
    if let Err(e) = board::guard(&app, &headers) {
        return e.into_response();
    }
    if let Err(e) = check(&s.rows) {
        return err(StatusCode::BAD_REQUEST, &e);
    }
    let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut b = load(&path());
    let old = b.remove(&s.folder).unwrap_or_default();
    let rows: Vec<Row> = s.rows.into_iter().map(|r| keep_check_state(&old, r)).collect();
    if !rows.is_empty() {
        b.insert(s.folder.clone(), rows.clone());
    }
    match store(&path(), &b) {
        Ok(()) => Json(json!({"rows": rows})).into_response(),
        Err(e) => err(StatusCode::INTERNAL_SERVER_ERROR, &e),
    }
}

#[derive(Deserialize)]
pub struct Run {
    folder: String,
    id: u64,
}

/// runs a slice's saved check in a hi.ai terminal in the project folder; the request only picks the slice
pub async fn verify(State(app): State<Arc<App>>, headers: HeaderMap, Json(r): Json<Run>) -> Response {
    if let Err(e) = board::guard(&app, &headers) {
        return e.into_response();
    }
    if r.folder.is_empty() || !std::path::Path::new(&r.folder).is_dir() {
        return err(StatusCode::BAD_REQUEST, "Pick a project first, so the check runs in its folder.");
    }
    let tid = format!("check-{}", r.id);
    if app.board.term(&tid).is_some_and(|t| t.exit_code().is_none()) {
        return Json(json!({"term": tid})).into_response();
    }
    let cmd = {
        let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let mut b = load(&path());
        let Some(row) = b.get_mut(&r.folder).and_then(|rows| rows.iter_mut().find(|x| x.id == r.id)) else {
            return err(StatusCode::NOT_FOUND, "That slice is not in the ledger. Reload the page.");
        };
        if row.verify.trim().is_empty() {
            return err(StatusCode::BAD_REQUEST, "This slice has no check command yet.");
        }
        row.status = "running".into();
        let cmd = row.verify.clone();
        if let Err(e) = store(&path(), &b) {
            return err(StatusCode::INTERNAL_SERVER_ERROR, &e);
        }
        cmd
    };
    let (folder, id) = (r.folder.clone(), r.id);
    match term::Term::spawn_env(&["sh".into(), "-c".into(), cmd], Some(&r.folder), &[], term::RING_CAP, move |code| record(&folder, id, code)) {
        Ok(t) => {
            app.board.put_term(&tid, t);
            Json(json!({"term": tid})).into_response()
        }
        Err(e) => {
            record(&r.folder, r.id, -1);
            err(StatusCode::BAD_REQUEST, &e)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_check_passes_clears_strikes_and_fails_count_up() {
        let d = std::env::temp_dir().join(format!("hiai-ledger-{}", std::process::id()));
        let p = d.join("ledger.json");
        let row = |id, goal: &str| Row { id, goal: goal.into(), verify: "true".into(), status: "open".into(), ..Default::default() };
        store(&p, &Book::from([("/p".to_string(), vec![row(1, "a"), row(2, "b")])])).unwrap();
        record_at(&p, "/p", 2, 1);
        record_at(&p, "/p", 2, 101);
        assert_eq!(load(&p)["/p"][1].fails, 2);
        assert_eq!(load(&p)["/p"][1].status, "failed");
        record_at(&p, "/p", 2, 0);
        assert_eq!((load(&p)["/p"][1].status.as_str(), load(&p)["/p"][1].fails), ("passed", 0));
        record_at(&p, "/other", 2, 1); // a folder without a ledger stays untouched
        assert!(!load(&p).contains_key("/other"));
        assert!(check(&[row(1, "a"), row(1, "b")]).is_err());
        assert!(check(&[Row { goal: "x".repeat(MAX_FIELD + 1), ..row(3, "") }]).is_err());
        fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn a_page_copy_from_before_the_check_ended_keeps_the_result_and_a_new_command_starts_over() {
        let row = |status: &str, fails, verify: &str| Row { id: 1, goal: "a".into(), verify: verify.into(), status: status.into(), fails, ..Default::default() };
        let old = [row("failed", 2, "make test")];
        let kept = keep_check_state(&old, Row { goal: "a, renamed".into(), ..row("running", 0, "make test") });
        assert_eq!((kept.status.as_str(), kept.fails, kept.goal.as_str()), ("failed", 2, "a, renamed"));
        let fresh = keep_check_state(&old, row("open", 0, "make check"));
        assert_eq!((fresh.status.as_str(), fresh.fails), ("open", 0));
        assert_eq!(keep_check_state(&[row("running", 1, "make test")], row("open", 0, "make check")).status, "running");
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_read_after_a_check_ended_waits_until_its_result_is_written() {
        let b = board::Board::load(std::env::temp_dir().join(format!("hiai-ledger-settle-{}/board.json", std::process::id())), "127.0.0.1:1");
        let written = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let w = written.clone();
        let t = term::Term::spawn_env(&["true".into()], None, &[], term::RING_CAP, move |_| {
            std::thread::sleep(std::time::Duration::from_millis(400));
            w.store(true, std::sync::atomic::Ordering::SeqCst);
        })
        .unwrap();
        b.put_term("check-9", t.clone());
        while t.exit_code().is_none() {
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        settle(&b, &[Row { id: 9, status: "running".into(), ..Default::default() }]).await;
        assert!(written.load(std::sync::atomic::Ordering::SeqCst), "the read went ahead before the check's result was written");
    }
}
