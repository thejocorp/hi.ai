//! The Brain card in Setup (S88): how agents read the person's notes. The pick is saved in brain.json and followed:
//! with "notes only" hi.ai does not use OpenViking even when it is set up. Picking downloads and starts nothing.

use crate::{agent::config_dir, board, App};
use axum::{
    extract::State,
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use serde::Deserialize;
use serde_json::{json, Value};
use std::{fs, path::Path, sync::Arc};

/// memory below which search by meaning is not recommended: OpenViking, its embedding model and the writer run together.
// shortcut: an estimate, not measured on a small computer; measure it when one is at hand
const MEANING_MIN_RAM_GB: f64 = 12.0;

/// the choices a person can pick; "other" is listed but not offered
const OFFERED: [&str; 2] = ["notes", "meaning"];

/// the saved pick, when it is one of the offered ones
pub fn read(file: &Path) -> Option<String> {
    let v: Value = serde_json::from_slice(&fs::read(file).ok()?).ok()?;
    v["choice"].as_str().filter(|c| OFFERED.contains(c)).map(String::from)
}

pub fn pick() -> Option<String> {
    read(&config_dir().join("brain.json"))
}

pub fn save(file: &Path, choice: &str) -> Result<(), String> {
    if !OFFERED.contains(&choice) {
        return Err("That choice is not offered.".into());
    }
    let dir = file.parent().ok_or("no folder for the choice")?;
    fs::create_dir_all(dir).map_err(|e| format!("cannot write {}: {e}", dir.display()))?;
    let tmp = file.with_extension("json.tmp");
    fs::write(&tmp, json!({"choice": choice}).to_string()).map_err(|e| e.to_string())?;
    fs::rename(&tmp, file).map_err(|e| {
        let _ = fs::remove_file(&tmp);
        e.to_string()
    })
}

/// whether hi.ai may use OpenViking: not when the person picked notes only
pub fn allows_viking(pick: Option<&str>) -> bool {
    pick != Some("notes")
}

/// "meaning" only when OpenViking is set up and answers and the memory allows it, else "notes"
pub fn recommend(ram_gb: Option<f64>, viking_up: bool) -> &'static str {
    if viking_up && ram_gb.is_some_and(|r| r >= MEANING_MIN_RAM_GB) {
        "meaning"
    } else {
        "notes"
    }
}

/// why the recommended choice is recommended, in one line for the page
pub fn reason(ram_gb: Option<f64>, viking_up: bool) -> String {
    match (recommend(ram_gb, viking_up), ram_gb) {
        ("meaning", Some(ram)) => format!("This computer has {ram} GB of memory and OpenViking answers here."),
        (_, Some(ram)) if viking_up && ram < MEANING_MIN_RAM_GB => format!("This computer has {ram} GB of memory. Search by meaning needs {MEANING_MIN_RAM_GB} GB, so notes only is kept."),
        (_, Some(_)) if !viking_up => "OpenViking is not set up or does not answer yet, so notes only is kept.".to_string(),
        _ => "The memory of this computer is not known, so notes only is kept.".to_string(),
    }
}

/// other memory tools and why each is not offered yet. From a research report of 15 Nov 2026: a claim, not tested by hi.ai.
const OTHERS: [(&str, &str); 5] = [
    ("Basic Memory", "Closest to hi.ai: local Markdown notes with a search index. AGPL-3.0, and it only warns about old notes, it does not handle them."),
    ("Mem0", "Needs a database server, and sends text to a cloud model unless you change its settings. It only adds notes, so old and new claims stay side by side."),
    ("Letta", "Keeps notes in git as Markdown, but needs a model call to tidy them, and has no expiry for a note."),
    ("Graphiti", "Tracks when a claim was true, but needs a graph database and a model call for every write."),
    ("Cognee", "Needs a graph database and a vector database; without a model its summaries are a demo."),
];

/// The three choices with what each needs and what leaves the computer. `viking`: None when OpenViking is not set up,
/// Some(true) when it answers. `embed`: the embedding model this computer would use (name, size in MB).
pub fn options(ram_gb: Option<f64>, writer: bool, viking: Option<bool>, embed: (&str, u64), pick: Option<&str>) -> Value {
    let (embed_name, embed_mb) = embed;
    json!({
        "ram_gb": ram_gb, "choice": pick, "recommended": recommend(ram_gb, viking == Some(true)), "reason": reason(ram_gb, viking == Some(true)),
        "meaning_needs": (recommend(ram_gb, viking == Some(true)) != "meaning").then_some("Search by meaning needs OpenViking running here and answering, and enough memory. It is recommended once it is."),
        "options": [
            {"id": "notes", "name": "Notes only", "offered": true,
             "about": "The Markdown vault: agents read the notes in your vault folder, and the search index finds them by the words in them. The vault is a git repository, so every change is kept.",
             "needs": [],
             "leaves": "Nothing leaves this computer."},
            {"id": "meaning", "name": "Notes and search by meaning", "offered": true,
             "about": "The vault and its search index, with OpenViking beside them. OpenViking adds a one line summary of each note and finds notes by meaning, also when they use other words.",
             "needs": [
                 format!("OpenViking on this computer, open source under AGPL-3.0, run unmodified. {}", match viking { None => "Not set up yet: install it below with one click, after the embedding model.", Some(true) => "It answers now.", Some(false) => "It is set up but does not answer." }),
                 format!("An embedding model: {embed_name}, {embed_mb} MB."),
                 format!("A writer for the short line of each note: the local model when it fits, one of your model servers, or none, picked once OpenViking is installed; without one, search still works but results come without short lines. {}", if writer { "A model server is set up." } else { "None is set up yet." }),
             ],
             "leaves": "With models on this computer, nothing leaves it. A cloud model for the summaries or the embeddings would receive the text of your notes.",
             "ready": viking == Some(true)},
            {"id": "other", "name": "Other memory tools", "offered": false,
             "about": "In development. More memory tools will be added beside OpenViking.",
             "needs": [], "leaves": "",
             "tools": OTHERS.iter().map(|(n, why)| json!({"name": n, "why": why})).collect::<Vec<_>>()},
        ]
    })
}

async fn current(app: &App) -> Value {
    let ram = crate::setup::memory_bytes().map(|b| (b / 1_073_741_824.0 * 10.0).round() / 10.0);
    let writer = crate::idea::enhance_on(&app.files);
    let viking = match crate::viking::configured() {
        Some(v) => Some(v.healthy().await),
        None => None,
    };
    let cat = crate::local::catalog();
    let want = crate::local::embed_pick(ram);
    let model = cat["brain_embed"]["models"].as_array().and_then(|m| m.iter().find(|m| m["id"] == want)).cloned().unwrap_or_default();
    let (name, mb) = (model["name"].as_str().unwrap_or(want).to_string(), (model["size_gb"].as_f64().unwrap_or(0.0) * 1000.0).round() as u64);
    options(ram, writer, viking, (&name, mb), pick().as_deref())
}

pub async fn options_route(State(app): State<Arc<App>>, headers: HeaderMap) -> Response {
    if let Err(r) = board::guard_read(&app, &headers) {
        return r.into_response();
    }
    Json(current(&app).await).into_response()
}

#[derive(Deserialize)]
pub struct Choose {
    choice: String,
}

pub async fn choose(State(app): State<Arc<App>>, headers: HeaderMap, Json(r): Json<Choose>) -> Response {
    if let Err(e) = board::guard(&app, &headers) {
        return e.into_response();
    }
    let bad = |e: &str| (StatusCode::BAD_REQUEST, Json(json!({"error": e}))).into_response();
    if r.choice == "other" {
        return bad("Other memory tools are not offered yet.");
    }
    let file = config_dir().join("brain.json");
    let choice = r.choice.clone();
    match tokio::task::spawn_blocking(move || save(&file, &choice)).await {
        Ok(Ok(())) => Json(current(&app).await).into_response(),
        Ok(Err(e)) => bad(&e),
        Err(_) => (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({"error": "The choice could not be saved."}))).into_response(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn two_computers_get_different_recommendations_and_meaning_needs_an_index_that_answers() {
        // this desktop with OpenViking answering, and a computer limited to 8 GB
        assert_eq!(recommend(Some(16.0), true), "meaning");
        assert_eq!(recommend(Some(8.0), true), "notes");
        assert_eq!(recommend(Some(64.0), false), "notes", "OpenViking is not set up or does not answer");
        assert_eq!(recommend(None, true), "notes", "memory unknown");
        let a = options(Some(16.0), true, Some(true), ("BGE Base English v1.5", 118), None);
        let b = options(Some(8.0), true, Some(true), ("BGE Small English v1.5", 37), None);
        let c = options(Some(16.0), true, None, ("BGE Base English v1.5", 118), None);
        assert_eq!((a["recommended"].as_str(), b["recommended"].as_str(), c["recommended"].as_str()), (Some("meaning"), Some("notes"), Some("notes")));
        assert!(a["meaning_needs"].is_null() && c["meaning_needs"].as_str().unwrap().contains("OpenViking running"));
    }

    #[test]
    fn the_recommended_choice_says_why() {
        assert!(reason(Some(16.0), true).starts_with("This computer has 16 GB"));
        assert!(reason(Some(8.0), true).contains("Search by meaning needs 12 GB"));
        assert!(reason(Some(16.0), false).contains("not set up or does not answer"));
        assert!(reason(None, true).contains("not known"));
        assert_eq!(options(Some(8.0), true, Some(true), ("BGE Small English v1.5", 37), None)["reason"], reason(Some(8.0), true));
    }

    #[test]
    fn each_choice_says_what_it_needs_and_what_leaves_and_other_tools_are_not_offered() {
        let o = options(Some(16.0), false, Some(true), ("BGE Base English v1.5", 118), Some("notes"));
        let list = o["options"].as_array().unwrap();
        assert_eq!(list.iter().map(|x| x["id"].as_str().unwrap()).collect::<Vec<_>>(), ["notes", "meaning", "other"]);
        assert_eq!(list[0]["leaves"], "Nothing leaves this computer.");
        let needs = list[1]["needs"].as_array().unwrap().iter().map(|n| n.as_str().unwrap()).collect::<Vec<_>>().join(" ");
        assert!(needs.contains("118 MB") && needs.contains("It answers now.") && needs.contains("None is set up yet."), "{needs}");
        assert_eq!(list[1]["ready"], true, "OpenViking answers; the writer is optional");
        assert!(list[2]["offered"] == false && list[2]["tools"].as_array().unwrap().len() == 5);
        assert!(list[0]["needs"].as_array().unwrap().is_empty(), "notes only needs nothing, so it shows no needs line");
        assert_eq!(o["choice"], "notes");
    }

    #[test]
    fn the_pick_is_read_back_and_decides_whether_openviking_is_used() {
        let d = crate::agent::tests::tmp("brainchoice");
        let f = d.join("cfg/brain.json");
        assert_eq!(read(&f), None);
        assert!(allows_viking(read(&f).as_deref()), "no pick keeps the old behaviour");
        save(&f, "notes").unwrap();
        assert_eq!(read(&f).as_deref(), Some("notes"));
        assert!(!allows_viking(read(&f).as_deref()));
        save(&f, "meaning").unwrap();
        assert_eq!(read(&f).as_deref(), Some("meaning"));
        assert!(allows_viking(read(&f).as_deref()));
        assert!(save(&f, "other").is_err() && save(&f, "../x").is_err());
        fs::write(&f, r#"{"choice": "other"}"#).unwrap();
        assert_eq!(read(&f), None, "a hand edited file cannot pick what is not offered");
        let _ = fs::remove_dir_all(&d);
    }
}
