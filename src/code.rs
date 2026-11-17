//! The code graph part: asks an installed codebase-memory-mcp (MIT) where a function is used.
//! It runs the tool's one-shot CLI with plain args, never through a shell. hi.ai keeps no index of its own.

use crate::budget::{estimate, thousands};
use serde::Serialize;
use serde_json::{json, Value};
use std::{
    collections::HashSet,
    io::Read,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::Mutex,
    time::{Duration, Instant},
};

const INDEX_TIMEOUT: Duration = Duration::from_secs(600);
const QUERY_TIMEOUT: Duration = Duration::from_secs(60);

pub const MISSING: &str = "The code graph tool is not installed. It is codebase-memory-mcp (MIT). Install only its binary, for example to ~/.local/bin, \
or set HI_AI_CODE_GRAPH to its path. Do not run its installer: it writes configs into your agents.";

pub const BUSY: &str = "Already indexing this repo.";

/// repos being indexed right now: two indexers on one repo would fight over its index
static INDEXING: Mutex<Option<HashSet<PathBuf>>> = Mutex::new(None);

struct Indexing(PathBuf);

impl Drop for Indexing {
    fn drop(&mut self) {
        if let Some(set) = INDEXING.lock().unwrap().as_mut() {
            set.remove(&self.0);
        }
    }
}

pub fn tool() -> String {
    std::env::var("HI_AI_CODE_GRAPH").ok().filter(|s| !s.is_empty()).unwrap_or_else(|| "codebase-memory-mcp".into())
}

#[derive(Debug, Clone, PartialEq)]
pub struct Hit {
    pub symbol: String,
    pub file: String,
    /// where the calling symbol starts; the graph does not keep the line of the call itself
    pub line: u64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Status {
    pub project: String,
    pub nodes: u64,
    pub edges: u64,
    pub state: String,
    pub indexed_at: String,
}

#[derive(Debug)]
pub struct Answer {
    pub hits: Vec<Hit>,
    /// tokens of this answer as text
    pub answer_tokens: u64,
    /// tokens of the files the callers live in, which an agent would otherwise open
    pub file_tokens: u64,
    pub files: usize,
}

/// Runs the tool with a time limit. Output on stdout only; the tool's log lines go to stderr.
fn run(tool: &str, args: &[&str], limit: Duration) -> Result<String, String> {
    let mut child = Command::new(tool).args(args).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().map_err(|e| {
        if e.kind() == std::io::ErrorKind::NotFound {
            MISSING.to_string()
        } else {
            format!("Cannot start the code graph tool: {e}")
        }
    })?;
    let mut out = child.stdout.take().ok_or("no output pipe")?;
    let reader = std::thread::spawn(move || {
        let mut s = String::new();
        let _ = out.read_to_string(&mut s);
        s
    });
    let start = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if start.elapsed() > limit => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!("The code graph tool took longer than {} seconds and was stopped.", limit.as_secs()));
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(50)),
            Err(e) => return Err(format!("Cannot wait for the code graph tool: {e}")),
        }
    }
    Ok(reader.join().unwrap_or_default())
}

fn run_json(tool: &str, args: &[&str], limit: Duration) -> Result<Value, String> {
    let out = run(tool, args, limit)?;
    let body = out.find('{').map_or("", |i| &out[i..]);
    let v: Value = serde_json::from_str(body).map_err(|_| format!("The code graph tool gave an answer hi.ai cannot read: {}", out.chars().take(200).collect::<String>()))?;
    match v.get("error").and_then(Value::as_str) {
        Some(e) => Err(format!("The code graph tool says: {e}")),
        None => Ok(v),
    }
}

/// A folder that exists, as an absolute path. It never starts with a dash, so it cannot pass for a flag.
pub fn repo_path(p: &str) -> Result<PathBuf, String> {
    if p.trim().is_empty() || p.contains('\0') {
        return Err("Give a repo folder.".into());
    }
    let c = Path::new(p.trim()).canonicalize().map_err(|_| format!("This folder does not exist: {p}"))?;
    if c.is_dir() {
        Ok(c)
    } else {
        Err(format!("This is not a folder: {p}"))
    }
}

/// Names go into a graph query, so only identifier characters pass.
pub fn valid_name(n: &str) -> bool {
    !n.is_empty() && n.len() <= 100 && n.chars().all(|c| c.is_alphanumeric() || c == '_')
}

/// Ok when the tool starts and names its version.
pub fn available(tool: &str) -> Result<(), String> {
    use crate::verify::{state_at, State};
    match state_at("codebase-memory-mcp", tool, &std::env::var_os("PATH").unwrap_or_default()) {
        Some(p) if p.state == State::Installed => Ok(()),
        Some(p) if p.state == State::Broken => Err(format!("{tool} is not working: {}.", p.error.unwrap_or_default())),
        _ => Err(MISSING.into()),
    }
}

pub fn index(tool: &str, repo: &Path) -> Result<Status, String> {
    let r = repo.to_str().ok_or("This folder name is not valid text.")?;
    if !INDEXING.lock().unwrap().get_or_insert_with(HashSet::new).insert(repo.to_path_buf()) {
        return Err(BUSY.into());
    }
    let _one = Indexing(repo.to_path_buf());
    run_json(tool, &["cli", "index_repository", "--repo-path", r], INDEX_TIMEOUT)?;
    status(tool, repo)?.ok_or_else(|| "The tool finished but lists no index for this folder.".into())
}

/// The tool's name for this folder's index, None when it has none. Each tool call costs about a second, so callers ask for what they need.
fn project_of(tool: &str, repo: &Path) -> Result<Option<String>, String> {
    let list = run_json(tool, &["cli", "list_projects", "--format", "json"], QUERY_TIMEOUT)?;
    Ok(list["projects"].as_array().and_then(|a| a.iter().find(|p| p["root_path"].as_str().is_some_and(|r| Path::new(r) == repo))).and_then(|p| p["name"].as_str()).map(String::from))
}

/// None when this folder has no index yet.
pub fn status(tool: &str, repo: &Path) -> Result<Option<Status>, String> {
    let Some(name) = project_of(tool, repo)? else { return Ok(None) };
    let name = name.as_str();
    let s = run_json(tool, &["cli", "index_status", "--project", name, "--format", "json"], QUERY_TIMEOUT)?;
    Ok(Some(Status {
        project: name.into(),
        nodes: s["nodes"].as_u64().unwrap_or(0),
        edges: s["edges"].as_u64().unwrap_or(0),
        state: s["status"].as_str().unwrap_or("unknown").into(),
        indexed_at: s["indexed_at"].as_str().unwrap_or("").into(),
    }))
}

fn parse_hits(v: &Value) -> Vec<Hit> {
    let num = |c: &Value| c.as_str().and_then(|s| s.parse().ok()).or(c.as_u64()).unwrap_or(0);
    let mut hits: Vec<Hit> =
        v["rows"].as_array().into_iter().flatten().filter_map(|r| Some(Hit { symbol: r.get(0)?.as_str()?.into(), file: r.get(1)?.as_str()?.into(), line: num(r.get(2)?) })).collect();
    hits.sort_by(|a, b| (&a.file, a.line).cmp(&(&b.file, b.line)));
    hits
}

/// Callers of `name`: every symbol with a CALLS edge to it. The graph holds calls the parser could see,
/// so a call inside a macro argument (format!, println!) can be missing.
pub fn where_used(tool: &str, repo: &Path, name: &str) -> Result<Answer, String> {
    if !valid_name(name) {
        return Err("A name has letters, digits and underscores only.".into());
    }
    let project = project_of(tool, repo)?.ok_or("This folder is not indexed yet. Index it first.")?;
    let q = format!("MATCH (a)-[:CALLS]->(b) WHERE b.name = \"{name}\" RETURN a.name, a.file_path, a.start_line");
    let v = run_json(tool, &["cli", "query_graph", "--project", &project, "--query", &q, "--format", "json"], QUERY_TIMEOUT)?;
    let hits = parse_hits(&v);
    let mut files: Vec<&str> = hits.iter().map(|h| h.file.as_str()).collect();
    files.dedup();
    let file_tokens = files.iter().map(|f| std::fs::metadata(repo.join(f)).map_or(0, |m| m.len().div_ceil(4))).sum();
    let answer_tokens = estimate(&render(name, &hits));
    Ok(Answer { files: files.len(), hits, answer_tokens, file_tokens })
}

/// plain words that name no code; a request's other words of four letters or more are looked up
const SKIP: &[&str] = &[
    "about", "after", "again", "also", "before", "better", "build", "change", "check", "could", "every", "enhance", "from", "further", "have", "improve", "into", "just", "like", "make", "more",
    "need", "only", "other", "over", "page", "properly", "really", "should", "some", "than", "that", "their", "them", "then", "there", "these", "they", "thing", "things", "this", "those", "through",
    "using", "want", "what", "when", "where", "which", "while", "with", "work", "would", "your", "please", "write", "find", "show", "able",
];

/// Words of a request that may name code: identifiers as written (snake_case, CamelCase, a::b) and plain words of four letters or more.
pub fn keywords(text: &str) -> Vec<String> {
    let mut out: Vec<String> = vec![];
    for raw in text.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == ':' || c == '.')) {
        let w = raw.rsplit([':', '.']).next().unwrap_or(raw).trim_matches('_');
        let code = w.contains('_') || (w.chars().skip(1).any(|c| c.is_ascii_uppercase()) && w.chars().any(|c| c.is_ascii_lowercase()));
        let plain = w.len() >= 4 && w.chars().all(|c| c.is_ascii_alphabetic()) && !SKIP.contains(&w.to_lowercase().as_str());
        if (code || plain) && valid_name(w) && !out.iter().any(|o| o.eq_ignore_ascii_case(w)) {
            out.push(if code { w.to_string() } else { w.to_lowercase() });
        }
    }
    out.truncate(8);
    out
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Edge {
    pub from: String,
    pub rel: String,
    pub to: String,
}

/// the symbols whose names hold the most of the words; whole-name matches first, then functions before types
fn rank(rows: &[(String, String)], words: &[String]) -> Vec<String> {
    let mut scored: Vec<(usize, bool, bool, &str)> = rows
        .iter()
        .map(|(name, label)| {
            let low = name.to_lowercase();
            let hits = words.iter().filter(|w| low.contains(&w.to_lowercase())).count();
            let whole = words.iter().any(|w| w.eq_ignore_ascii_case(name));
            (hits, whole, matches!(label.as_str(), "Function" | "Method"), name.as_str())
        })
        .filter(|s| s.0 > 0)
        .collect();
    scored.sort_by(|a, b| (b.1, b.0, b.2).cmp(&(a.1, a.0, a.2)).then_with(|| a.3.cmp(b.3)));
    let mut out: Vec<String> = vec![];
    for s in scored {
        if !out.iter().any(|o| o == s.3) {
            out.push(s.3.to_string());
        }
    }
    out.truncate(4);
    out
}

/// The dependency subgraph of a request: the symbols its words name, what calls them, what they call and import, and the types they use.
pub fn subgraph(tool: &str, repo: &Path, text: &str) -> Result<(Vec<String>, Vec<Edge>), String> {
    let project = project_of(tool, repo)?.ok_or("This folder is not indexed yet. Index it first.")?;
    let words = keywords(text);
    if words.is_empty() {
        return Ok((vec![], vec![]));
    }
    let q = |query: String| run_json(tool, &["cli", "query_graph", "--project", &project, "--query", &query, "--format", "json"], QUERY_TIMEOUT);
    let rows = |v: &Value| -> Vec<Vec<String>> {
        let cell = |c: &Value| c.as_str().map(String::from).unwrap_or_else(|| c.to_string());
        v["rows"].as_array().into_iter().flatten().filter_map(|r| r.as_array().map(|r| r.iter().map(cell).collect())).collect()
    };
    // the graph matches case as written, so both spellings of a word; words passed valid_name, so they are safe inside a query
    let mut alts = vec![];
    for w in &words {
        let mut c = w.chars();
        let up = c.next().map(|f| f.to_ascii_uppercase().to_string() + c.as_str()).unwrap_or_default();
        alts.push(format!("n.name CONTAINS \"{w}\""));
        if up != *w {
            alts.push(format!("n.name CONTAINS \"{up}\""));
        }
    }
    let found = q(format!("MATCH (n) WHERE n.label IN [\"Function\", \"Method\", \"Struct\", \"Class\", \"Enum\", \"Type\"] AND ({}) RETURN n.name, n.label LIMIT 80", alts.join(" OR ")))?;
    let pairs: Vec<(String, String)> = rows(&found).into_iter().filter_map(|r| Some((r.first()?.clone(), r.get(1)?.clone()))).collect();
    let names = rank(&pairs, &words);
    if names.is_empty() {
        return Ok((vec![], vec![]));
    }
    let list = names.iter().map(|n| format!("\"{n}\"")).collect::<Vec<_>>().join(", ");
    let calls = q(format!("MATCH (a)-[r:CALLS|IMPORTS]->(b) WHERE a.name IN [{list}] OR b.name IN [{list}] RETURN a.name, type(r), b.name LIMIT 60"))?;
    let types = q(format!("MATCH (a)-[r:USAGE]->(b) WHERE a.name IN [{list}] AND b.label IN [\"Struct\", \"Class\", \"Enum\", \"Type\"] RETURN a.name, type(r), b.name LIMIT 20"))?;
    let mut edges: Vec<Edge> = vec![];
    for r in rows(&calls).into_iter().chain(rows(&types)) {
        let [from, rel, to] = [0, 1, 2].map(|i| r.get(i).cloned().unwrap_or_default());
        let e = Edge { from, rel, to };
        if !e.from.is_empty() && !e.to.is_empty() && e.from != e.to && !edges.contains(&e) {
            edges.push(e);
        }
    }
    edges.truncate(24);
    Ok((names, edges))
}

/// the subgraph as typed edges, then the constraint the change must keep
pub fn render_subgraph(names: &[String], edges: &[Edge]) -> Vec<String> {
    let mut lines: Vec<String> = edges.iter().map(|e| format!("({}) --[{}]--> ({})", e.from, e.rel, e.to)).collect();
    let mut callers: Vec<&str> = edges.iter().filter(|e| e.rel == "CALLS" && names.contains(&e.to) && !names.contains(&e.from)).map(|e| e.from.as_str()).collect();
    callers.sort_unstable();
    callers.dedup();
    if !callers.is_empty() {
        lines.push(format!("Constraint: change {} without breaking {}.", names.join(", "), callers.join(", ")));
    }
    lines
}

pub fn render(name: &str, hits: &[Hit]) -> String {
    if hits.is_empty() {
        return format!("No callers of {name} in the graph.\n");
    }
    let mut s = format!("{name} is called from {} places:\n", hits.len());
    for h in hits {
        s += &format!("  {}:{}  {}\n", h.file, h.line, h.symbol);
    }
    s
}

pub fn answer_json(name: &str, a: &Answer) -> Value {
    json!({
        "name": name,
        "hits": a.hits.iter().map(|h| json!({"symbol": h.symbol, "file": h.file, "line": h.line})).collect::<Vec<_>>(),
        "answer_tokens": a.answer_tokens, "file_tokens": a.file_tokens, "files": a.files,
    })
}

pub fn status_json(s: &Option<Status>) -> Value {
    match s {
        Some(s) => json!({"indexed": true, "project": s.project, "nodes": s.nodes, "edges": s.edges, "state": s.state, "indexed_at": s.indexed_at}),
        None => json!({"indexed": false}),
    }
}

const HELP: &str = "Where is a function used, answered from a code graph. Needs codebase-memory-mcp (MIT).
  hi-ai code index <path>                 index a repo folder (up to 10 minutes)
  hi-ai code where <name> [--repo <path>] callers of a function, with file:line and the caller; the repo defaults to this folder
  hi-ai code status [--repo <path>]       the index status
  hi-ai code graph <words...> [--repo <path>] the dependency subgraph of a request: typed edges and what must not break
The line is where the calling function starts. A call inside a macro argument may be missing.";

/// `hi-ai code ...`: plain text for any agent's shell tool.
pub fn cli(args: &[String]) -> i32 {
    match cli_run(&tool(), args) {
        Ok(s) => {
            print!("{s}");
            0
        }
        Err(e) => {
            eprintln!("{e}");
            1
        }
    }
}

fn cli_run(tool: &str, args: &[String]) -> Result<String, String> {
    let mut repo = None;
    let mut rest = vec![];
    let mut it = args.iter().skip(1);
    while let Some(a) = it.next() {
        if a == "--repo" {
            repo = Some(it.next().ok_or("--repo needs a folder")?.clone());
        } else {
            rest.push(a.clone());
        }
    }
    let repo_of = |explicit: Option<String>| repo_path(&explicit.unwrap_or_else(|| ".".into()));
    match (args.first().map(String::as_str), rest.as_slice()) {
        (Some("index"), [p]) => {
            let s = index(tool, &repo_path(p)?)?;
            Ok(format!("Indexed {} nodes and {} edges ({}).\n", thousands(s.nodes), thousands(s.edges), s.state))
        }
        (Some("where"), [name]) => {
            let a = where_used(tool, &repo_of(repo)?, name)?;
            let saved =
                if a.hits.is_empty() { String::new() } else { format!("Answer {} tokens. The {} files it points to are {} tokens.\n", thousands(a.answer_tokens), a.files, thousands(a.file_tokens)) };
            Ok(render(name, &a.hits) + &saved)
        }
        (Some("graph"), words) if !words.is_empty() => {
            let (names, edges) = subgraph(tool, &repo_of(repo)?, &words.join(" "))?;
            Ok(if names.is_empty() { "No function or type in the graph matches those words.\n".into() } else { render_subgraph(&names, &edges).join("\n") + "\n" })
        }
        (Some("status"), []) => Ok(match status(tool, &repo_of(repo)?)? {
            Some(s) => format!("{}: {}, {} nodes, {} edges, indexed {}\n", s.project, s.state, thousands(s.nodes), thousands(s.edges), s.indexed_at),
            None => "Not indexed yet. Run: hi-ai code index <path>\n".into(),
        }),
        _ => Err(HELP.into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    const LIST: &str = r#"{"projects":[{"name":"tmp-proj","root_path":"ROOT","branch":"main"}],"total":1}"#;
    #[cfg(unix)]
    const STATUS: &str = r#"{"project":"tmp-proj","nodes":878,"edges":3006,"status":"ready","root_path":"ROOT","indexed_at":"2026-11-12T23:29:34Z"}"#;
    #[cfg(unix)]
    const ROWS: &str = r#"{"columns":["a.name","a.file_path","a.start_line"],"rows":[["run","src/b.rs","287"],["banner","src/a.rs","416"],["other","src/a.rs","12"]],"returned":3}"#;

    /// a fake tool: a shell script that prints recorded JSON for each tool name; the folder holds the files the hits point at
    #[cfg(unix)]
    fn fake(tag: &str) -> (PathBuf, String) {
        let d = std::env::temp_dir().join(format!("hiai-code-{tag}-{}", std::process::id()));
        std::fs::create_dir_all(d.join("src")).unwrap();
        std::fs::write(d.join("src/a.rs"), "x".repeat(400)).unwrap();
        std::fs::write(d.join("src/b.rs"), "x".repeat(40)).unwrap();
        let root = d.canonicalize().unwrap();
        let rs = root.to_str().unwrap();
        let script = format!(
            "#!/bin/sh\ncase \"$2\" in\nlist_projects) cat <<'E'\n{}\nE\n;;\nindex_status) cat <<'E'\n{}\nE\n;;\nquery_graph) cat <<'E'\n{ROWS}\nE\n;;\nindex_repository) echo '{{\"status\":\"indexed\"}}';;\n*) echo '{{\"error\":\"bad tool\"}}';;\nesac\n",
            LIST.replace("ROOT", rs),
            STATUS.replace("ROOT", rs)
        );
        let tool = d.join("fake.sh");
        crate::write_script(&tool, &script);
        (root, tool.to_str().unwrap().into())
    }

    #[cfg(unix)]
    #[test]
    fn parses_callers_sorted_by_file_and_line() {
        let (root, tool) = fake("parse");
        let a = where_used(&tool, &root, "thousands").unwrap();
        let got: Vec<_> = a.hits.iter().map(|h| (h.file.as_str(), h.line, h.symbol.as_str())).collect();
        assert_eq!(got, [("src/a.rs", 12, "other"), ("src/a.rs", 416, "banner"), ("src/b.rs", 287, "run")]);
        assert_eq!(a.files, 2);
        assert_eq!(a.file_tokens, 110);
        assert!(render("thousands", &a.hits).contains("src/a.rs:416  banner"));
    }

    #[test]
    fn a_request_becomes_names_then_typed_edges_with_a_constraint() {
        assert_eq!(keywords("enhance the music_library in art_lab::sound and the VoiceLab for SFX, please"), ["music_library", "sound", "VoiceLab"]);
        assert_eq!(keywords("make it work"), Vec::<String>::new());
        let rows = [("load_music", "Function"), ("MusicLibrary", "Struct"), ("music_library_add", "Function"), ("voice", "Field")].map(|(a, b)| (a.to_string(), b.to_string()));
        assert_eq!(rank(&rows, &["music".into(), "library".into()]), ["music_library_add", "MusicLibrary", "load_music"]);
        let e = |a: &str, r: &str, b: &str| Edge { from: a.into(), rel: r.into(), to: b.into() };
        let lines = render_subgraph(&["verify".into()], &[e("router", "CALLS", "verify"), e("verify", "CALLS", "read"), e("worker", "CALLS", "verify")]);
        assert_eq!(lines, ["(router) --[CALLS]--> (verify)", "(verify) --[CALLS]--> (read)", "(worker) --[CALLS]--> (verify)", "Constraint: change verify without breaking router, worker."]);
    }

    #[cfg(unix)]
    #[test]
    fn status_and_index() {
        let (root, tool) = fake("status");
        let s = status(&tool, &root).unwrap().unwrap();
        assert_eq!((s.nodes, s.edges, s.state.as_str()), (878, 3006, "ready"));
        assert_eq!(index(&tool, &root).unwrap(), s);
        assert!(status(&tool, Path::new("/nowhere")).unwrap().is_none());
        assert!(cli_run(&tool, &["status".into(), "--repo".into(), root.to_str().unwrap().into()]).unwrap().contains("878 nodes"));
    }

    #[cfg(unix)]
    #[test]
    fn a_second_index_of_the_same_repo_is_refused_while_one_runs() {
        let (root, _) = fake("busy");
        let slow = root.join("slow.sh");
        crate::write_script(&slow, "#!/bin/sh\nsleep 1\necho '{\"status\":\"indexed\"}'\n");
        let tool = slow.to_str().unwrap().to_string();
        let (t2, r2) = (tool.clone(), root.clone());
        let first = std::thread::spawn(move || index(&t2, &r2));
        std::thread::sleep(Duration::from_millis(300));
        assert_eq!(index(&tool, &root).unwrap_err(), BUSY);
        let _ = first.join();
        // the guard is released afterwards (this one fails for another reason, not for being busy)
        assert_ne!(index(&tool, &root).err().as_deref(), Some(BUSY));
    }

    #[test]
    fn missing_tool_says_how_to_install() {
        let e = where_used("/no/such/tool", Path::new("/tmp"), "x").unwrap_err();
        assert!(e.contains("MIT") && e.contains("only its binary"));
    }

    #[cfg(unix)]
    #[test]
    fn unreadable_output_is_an_error_not_a_panic() {
        let (root, _) = fake("junk");
        let junk = root.join("junk.sh");
        crate::write_script(&junk, "#!/bin/sh\necho nope\n");
        assert!(status(junk.to_str().unwrap(), &root).unwrap_err().contains("cannot read"));
    }

    #[test]
    fn names_and_paths_are_checked() {
        assert!(valid_name("thousands") && valid_name("_x9"));
        for bad in ["", "a b", "a\"b", "a) DETACH DELETE n //", "--help", &"x".repeat(101)] {
            assert!(!valid_name(bad), "{bad}");
        }
        assert!(repo_path("").is_err() && repo_path("/no/such/dir").is_err() && repo_path("/etc/hostname").is_err());
        #[cfg(unix)]
        {
            assert!(!repo_path("/tmp/../tmp").unwrap().to_str().unwrap().contains(".."));
            let (root, tool) = fake("safe");
            assert!(where_used(&tool, &root, "x\" RETURN 1 //").is_err());
            assert!(cli_run(&tool, &["where".into()]).unwrap_err().contains("hi-ai code"));
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_slow_tool_is_stopped() {
        let (root, _) = fake("slow");
        let slow = root.join("slow.sh");
        crate::write_script(&slow, "#!/bin/sh\nsleep 5\n");
        assert!(run(slow.to_str().unwrap(), &[], Duration::from_millis(200)).unwrap_err().contains("stopped"));
    }
}
