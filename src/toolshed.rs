//! S63: Eigenwise Toolshed (github.com/Eigenwise/eigenwise-toolshed, MIT) as an optional set of Claude Code plugins.
//! hi.ai copies none of its code. It reads the marketplace's plugin list, asks Claude Code what each plugin brings
//! and costs (`claude plugin details`, which knows installed plugins only; one not installed is read from the
//! marketplace's own copy with --plugin-dir, which installs nothing), and installs one only after the person's yes.
//! Read from Claude Code 2.1.325's --help and output on 14 Nov 2026.

use crate::{board, App};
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
    process::Command,
    sync::Arc,
};

const MARKET: &str = "eigenwise-toolshed";
const SOURCE: &str = "Eigenwise/eigenwise-toolshed";

/// where a Toolshed plugin meets something hi.ai already has (the four pairs Jo named, 14 Nov)
const OVERLAP: &[(&str, &str)] = &[
    ("codebase-mapper", "Meets hi.ai's code graph (Code page): that one answers where code is used when asked; this one writes map documents the agent reads at every start."),
    ("live-rules", "Meets hi.ai's rules (this page): those are hooks the agent cannot skip; live-rules puts written rules into the agent's context as it works."),
    ("sidequest", "Meets Plan & Board: two boards for the same work. Pick one per project."),
    ("observability", "Meets hi.ai's token views (start load page), which read Claude Code's own session logs; this one keeps a ledger of its own per project."),
];

fn claude(args: &[&str]) -> Command {
    let mut c = Command::new("claude");
    c.args(args).stdin(std::process::Stdio::null());
    c
}

/// the marketplace's folder, from Claude Code's own list; None until the marketplace is added
fn market_dir(claude_home: &Path) -> Option<PathBuf> {
    let t = fs::read_to_string(claude_home.join("plugins/known_marketplaces.json")).ok()?;
    let v: Value = serde_json::from_str(&t).ok()?;
    v[MARKET]["installLocation"].as_str().map(PathBuf::from)
}

/// (name, folder inside the marketplace or None, description) for each plugin the marketplace lists
fn listed(dir: &Path) -> Vec<(String, Option<PathBuf>, String)> {
    let v: Value = fs::read_to_string(dir.join(".claude-plugin/marketplace.json")).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
    let root = fs::canonicalize(dir).unwrap_or_else(|_| dir.to_path_buf());
    v["plugins"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|p| {
            let name = p["name"].as_str().filter(|n| !n.is_empty() && n.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_'))?;
            // a source outside the marketplace's own folder (or one fetched from elsewhere) is not read
            let folder = p["source"].as_str().and_then(|s| fs::canonicalize(root.join(s)).ok()).filter(|f| f.starts_with(&root));
            Some((name.to_string(), folder, p["description"].as_str().unwrap_or_default().to_string()))
        })
        .collect()
}

/// the Toolshed plugins Claude Code has installed: name -> (on, version)
fn installed() -> Vec<(String, bool, String)> {
    let out = crate::setup::output_within(claude(&["plugin", "list", "--json"]), 30);
    let v: Value = out.and_then(|o| serde_json::from_slice(&o.stdout).ok()).unwrap_or_default();
    v.as_array()
        .into_iter()
        .flatten()
        .filter_map(|p| {
            let name = p["id"].as_str()?.strip_suffix(&format!("@{MARKET}"))?;
            Some((name.to_string(), p["enabled"] == true, p["version"].as_str().unwrap_or_default().to_string()))
        })
        .collect()
}

/// "~841", "< 20", "~8.7k" as a number of tokens
fn tokens(s: &str) -> Option<u64> {
    let s = s.trim().trim_start_matches(['~', '<']).trim();
    let (n, k) = s.strip_suffix('k').map_or((s, 1.0), |n| (n, 1000.0));
    n.trim().parse::<f64>().ok().map(|n| (n * k).round() as u64)
}

/// what `claude plugin details` prints, as facts
// shortcut: Claude Code prints details as text only (no --json in 2.1.325); a changed layout reads as "not known" until it has --json
fn parse_details(text: &str) -> Value {
    let mut v = json!({});
    for line in text.lines().map(str::trim) {
        for (label, key) in [("Skills", "skills"), ("Agents", "agents"), ("Hooks", "hooks"), ("MCP servers", "tool_servers"), ("LSP servers", "lsp")] {
            let Some(rest) = line.strip_prefix(label).and_then(|r| r.strip_prefix(" (")) else { continue };
            let Some((n, names)) = rest.split_once(')') else { continue };
            // the names end where Claude Code's own note in brackets begins
            let names = names.split("  (").next().unwrap_or_default().trim();
            let list: Vec<&str> = names.split(", ").filter(|s| !s.is_empty()).collect();
            v[key] = json!({"count": n.parse::<u64>().unwrap_or(list.len() as u64), "names": list});
        }
        if let Some(rest) = line.strip_prefix("Always-on:") {
            v["always_on"] = json!(tokens(rest.split("tok").next().unwrap_or_default()));
        }
    }
    v
}

fn details(name: &str, folder: Option<&Path>, is_installed: bool) -> Value {
    let c = if is_installed {
        claude(&["plugin", "details", &format!("{name}@{MARKET}")])
    } else if let Some(f) = folder {
        let mut c = claude(&["--plugin-dir"]);
        c.arg(f).args(["plugin", "details", name]);
        c
    } else {
        return json!({});
    };
    crate::setup::output_within(c, 30).filter(|o| o.status.success()).map_or(json!({}), |o| parse_details(&String::from_utf8_lossy(&o.stdout)))
}

pub fn state(claude_home: &Path, path: &std::ffi::OsStr) -> Value {
    if crate::setup::on_path("claude", path).is_none() {
        return json!({"claude": false});
    }
    let Some(dir) = market_dir(claude_home) else { return json!({"claude": true, "market": false, "source": SOURCE}) };
    let have = installed();
    let list = listed(&dir);
    let rows: Vec<Value> = std::thread::scope(|s| {
        let jobs: Vec<_> = list
            .iter()
            .map(|(name, folder, desc)| {
                let inst = have.iter().find(|(n, ..)| n == name);
                s.spawn(move || {
                    let mut d = details(name, folder.as_deref(), inst.is_some());
                    d["name"] = json!(name);
                    d["description"] = json!(desc);
                    d["installed"] = json!(inst.is_some());
                    d["on"] = json!(inst.is_some_and(|i| i.1));
                    d["version"] = json!(inst.map(|i| i.2.as_str()));
                    d["overlap"] = json!(OVERLAP.iter().find(|(n, _)| n == name).map(|o| o.1));
                    d
                })
            })
            .collect();
        jobs.into_iter().filter_map(|j| j.join().ok()).collect()
    });
    json!({"claude": true, "market": true, "source": SOURCE, "plugins": rows})
}

/// Claude Code's answer as a note: the human line, or the JSON line's message
fn said(o: &std::process::Output) -> String {
    let out = String::from_utf8_lossy(&o.stdout);
    let last = out.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or_default();
    let msg = serde_json::from_str::<Value>(last).ok().and_then(|v| v["message"].as_str().map(String::from)).unwrap_or_else(|| last.to_string());
    // Claude Code's message carries its progress lines too; the last one is the answer
    let msg = msg.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or_default().trim().to_string();
    let err = String::from_utf8_lossy(&o.stderr);
    if msg.is_empty() {
        err.trim().to_string()
    } else {
        msg
    }
}

fn run(c: Command) -> Result<String, String> {
    match crate::setup::output_within(c, 180) {
        Some(o) if o.status.success() => Ok(said(&o)),
        Some(o) => Err(format!("Claude Code said: {}", said(&o))),
        None => Err("Claude Code did not answer within three minutes.".into()),
    }
}

fn answer(r: Result<String, String>) -> Response {
    match r {
        Ok(note) => Json(json!({"note": note})).into_response(),
        Err(e) => (StatusCode::BAD_REQUEST, Json(json!({"error": e}))).into_response(),
    }
}

pub async fn list(State(app): State<Arc<App>>, headers: HeaderMap) -> Response {
    if let Err(e) = board::guard_read(&app, &headers) {
        return e.into_response();
    }
    let path = std::env::var_os("PATH").unwrap_or_default();
    Json(tokio::task::spawn_blocking(move || state(&crate::budget::claude_home(), &path)).await.unwrap_or_default()).into_response()
}

/// adds the marketplace (Claude Code fetches it from GitHub), after the person's yes on the page
pub async fn add(State(app): State<Arc<App>>, headers: HeaderMap) -> Response {
    if let Err(e) = board::guard(&app, &headers) {
        return e.into_response();
    }
    answer(tokio::task::spawn_blocking(|| run(claude(&["plugin", "marketplace", "add", SOURCE, "--json"]))).await.unwrap_or_else(|e| Err(e.to_string())))
}

#[derive(serde::Deserialize)]
pub struct Pick {
    plugin: String,
}

/// installs one plugin the marketplace lists, after the person saw its cost and said yes
pub async fn install(State(app): State<Arc<App>>, headers: HeaderMap, Json(p): Json<Pick>) -> Response {
    if let Err(e) = board::guard(&app, &headers) {
        return e.into_response();
    }
    answer(
        tokio::task::spawn_blocking(move || {
            let dir = market_dir(&crate::budget::claude_home()).ok_or("Add the Toolshed's list first.")?;
            if !listed(&dir).iter().any(|(n, ..)| *n == p.plugin) {
                return Err("The Toolshed lists no plugin of that name.".to_string());
            }
            // no --yes: a plugin that wants a command run first is refused by Claude Code, and the person sees why
            run(claude(&["plugin", "install", &format!("{}@{MARKET}", p.plugin), "--json"]))
        })
        .await
        .unwrap_or_else(|e| Err(e.to_string())),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plugin_details_read_as_facts_and_only_the_marketplaces_own_folders() {
        // Claude Code 2.1.325's own output for sidequest, cut short
        let text = "sidequest 6.9.1\n  Description: A local work board.\n\nComponent inventory\n  Skills (5)  board, groom, sidequest, user-story, verify-discipline\n  Agents (19)  sidequest-exec-readonly-low, sidequest-exec-max\n  Hooks (11)  WorktreeCreate, Stop  (harness-only — no model context cost)\n  MCP servers (1)  board  (tool schemas resolved at runtime; not counted)\n  LSP servers (0)\n\nProjected token cost\n  Always-on:   ~841 tok   added to every session\n";
        let d = parse_details(text);
        assert_eq!(d["skills"]["count"], 5);
        assert_eq!(d["skills"]["names"][4], "verify-discipline");
        assert_eq!(d["agents"]["count"], 19);
        assert_eq!(d["hooks"]["names"], json!(["WorktreeCreate", "Stop"]));
        assert_eq!(d["tool_servers"]["names"], json!(["board"]));
        assert_eq!(d["lsp"]["count"], 0);
        assert_eq!(d["always_on"], 841);
        assert_eq!((tokens("~8.7k"), tokens("< 20"), tokens("x")), (Some(8700), Some(20), None));
        let m = crate::agent::tests::tmp("toolshed");
        fs::create_dir_all(m.join(".claude-plugin")).unwrap();
        fs::create_dir_all(m.join("plugins/a")).unwrap();
        fs::write(
            m.join(".claude-plugin/marketplace.json"),
            r#"{"plugins":[{"name":"a","source":"./plugins/a","description":"A."},{"name":"b","source":"../.."},{"name":"../c"},{"name":"d","source":{"source":"github"}}]}"#,
        )
        .unwrap();
        let l = listed(&m);
        assert_eq!(l.iter().map(|p| p.0.as_str()).collect::<Vec<_>>(), ["a", "b", "d"], "a name with a path in it is left out");
        assert!(l[0].1.is_some() && l[1].1.is_none() && l[2].1.is_none(), "only folders inside the marketplace are read");
        let home = m.join("home");
        fs::create_dir_all(home.join("plugins")).unwrap();
        assert!(market_dir(&home).is_none());
        fs::write(home.join("plugins/known_marketplaces.json"), json!({MARKET: {"installLocation": m.display().to_string()}}).to_string()).unwrap();
        assert_eq!(market_dir(&home).unwrap(), m);
        let _ = fs::remove_dir_all(&m);
    }
}
