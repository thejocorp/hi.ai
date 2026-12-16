//! The brain: a vault of Markdown notes read in tiers. L0 one line, L1 overview, L2 the full text.
//! Read only. The vault is the truth and lives in git; a change goes in as a proposal and waits for a yes (proposal.rs).

use crate::{
    agent::state_dir,
    budget::{estimate, thousands},
    idea::words,
};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, BTreeSet, HashSet},
    fs,
    io::Write,
    path::{Path, PathBuf},
    process::Command,
    sync::Mutex,
    time::{SystemTime, UNIX_EPOCH},
};

const OVERVIEW_CHARS: usize = 600;

/// Every deep research goes to the vault under research/ as a proposal, like any other change: the vault is the person's
/// own repository and waits for a yes on the Brain page. The note gets the vault's front matter (one line, overview) and
/// the fields of a claim from outside (kind external, a source, the dates). The same day and title again gets -2, -3.
/// Returns the path it would have in the vault and the proposal's id. Only the vault folder itself is made when it is missing.
pub fn save_research(dir: &Path, vault: &Path, title: &str, overview: &str, body: &str) -> Result<(String, String), String> {
    let one = |s: &str| s.split_whitespace().collect::<Vec<_>>().join(" ");
    let day = crate::notemeta::today();
    let words: Vec<String> = title.to_lowercase().split(|c: char| !c.is_ascii_alphanumeric()).filter(|w| !w.is_empty()).take(8).map(String::from).collect();
    let slug = if words.is_empty() { "research".to_string() } else { words.join("-") };
    fs::create_dir_all(vault).map_err(|e| format!("cannot make {}: {e}", vault.display()))?;
    let name = (1..1000)
        .map(|n| if n == 1 { format!("{day}-{slug}.md") } else { format!("{day}-{slug}-{n}.md") })
        .find(|n| !vault.join("research").join(n).exists())
        .ok_or("too many notes with this name")?;
    let text = format!(
        "---\nline: {}\noverview: |\n  {}\nkind: external\nsource: hi.ai deep research\nstatus: active\nscope: all\n---\n\n{}\n",
        crate::notemeta::clean(&one(title)),
        crate::notemeta::clean(&one(overview)),
        body.trim()
    );
    let rel = format!("research/{name}");
    let id = crate::proposal::propose(dir, vault, &rel, &text, &format!("research: {}", one(title)), "hi.ai research", false)?;
    Ok((rel, id))
}

/// save_research; one line on what happened, and whether the note was queued
pub async fn keep_research(vault: &Path, title: &str, overview: &str, body: &str) -> (bool, String) {
    match save_research(&crate::proposal::dir(), vault, title, overview, body) {
        Ok((rel, _)) => (true, format!("Proposed to the vault as {rel}. It waits for your yes on the Brain page.")),
        Err(e) => (false, format!("Not kept in the vault: {e}")),
    }
}
const GUIDE: &str = "The vault is a folder of notes. Each note has three tiers: L0 one line, L1 an overview, L2 the full text.
Start with ls, then overview. Read the full file only when the overview is not enough.
  hi-ai brain ls [folder]       every note with its one line and token counts per tier
  hi-ai brain find <words> [--all-projects]      notes whose one line or overview match, then notes whose text matches
  hi-ai brain overview <path>   the one line and the overview
  hi-ai brain read <path>       the full text
  hi-ai brain raw <path>        the file as stored, with its front matter. Start a proposal from this, so the one line and overview survive
  hi-ai brain propose <path> --why \"<reason>\" [--kind <kind>] [--checked]   new full text of a note on stdin; add --delete with empty stdin to remove it.
                                kind is preference, decision, fact, observation, external, guess or handoff. Dates are stamped at the yes only when the proposal sets or changes the kind, or you add --checked to say you checked the note again; an edit alone does not make a note checked
  hi-ai brain sync              copy the vault into OpenViking, only notes that changed (needs HI_AI_VIKING and HI_AI_VIKING_KEY)
Paths are relative to the vault. Every use is logged. With HI_AI_VIKING set, ls, find, overview and read ask OpenViking.
A note can carry kind, verified, check_after, source, status (active or superseded), superseded_by, scope (a project or all), valid_until (a date after which it is old), source_file with source_hash (a file in the vault it was checked against) and depends_on (note paths, comma separated). A warning line comes before a note that is past its check date, a claim from outside or a guess. A handoff note (kind handoff, with valid_until) has ## Done, ## Failed, ## Open and ## Not checked parts; only Done lines with proof (a commit id, path:line or a command in backticks) may be stated as done.
Never write into the vault yourself. To add, change or delete a note, propose it. It waits for a yes on the brain page.";

#[derive(Clone, Debug)]
pub struct Note {
    pub path: String,
    pub line: String,
    pub line_derived: bool,
    pub overview: String,
    pub overview_derived: bool,
    pub body: String,
    /// the other front matter fields: kind, verified, check_after, source, status, superseded_by, scope, valid_until, source_file, source_hash, depends_on
    pub meta: crate::notemeta::Fields,
    /// what the index found around the note on the last refresh (see note_checks); read at every warning
    pub checks: Vec<String>,
    stamp: (SystemTime, u64),
}

impl Note {
    pub fn t0(&self) -> u64 {
        estimate(&self.line)
    }
    pub fn t1(&self) -> u64 {
        estimate(&self.overview)
    }
    pub fn t2(&self) -> u64 {
        estimate(&self.body)
    }
    /// the one line that goes before this note for an agent: old, can change or a guess
    pub fn warning(&self) -> Option<String> {
        crate::notemeta::warning(&self.meta, &crate::notemeta::today(), &self.checks)
    }
    /// the same for the Brain page, which also marks a note nobody has checked
    pub fn page_warning(&self) -> Option<String> {
        crate::notemeta::page_warning(&self.meta, &crate::notemeta::today(), &self.checks)
    }
}

/// `---` block (LF or CRLF) with `key: value` lines; `key: |` or `>` (also with - or +) takes the indented lines below it, joined by spaces. Returns (line, overview, body).
pub(crate) fn front_matter(text: &str) -> (Option<String>, Option<String>, &str) {
    let (mut f, body) = front_matter_fields(text);
    (f.remove("line").filter(|v| !v.is_empty()), f.remove("overview").filter(|v| !v.is_empty()), body)
}

/// Every `key: value` of the front matter (values without control characters) and the body.
pub(crate) fn front_matter_fields(text: &str) -> (crate::notemeta::Fields, &str) {
    let Some(rest) = text.strip_prefix("---\n").or_else(|| text.strip_prefix("---\r\n")) else {
        return (Default::default(), text);
    };
    let mut end = None;
    let mut pos = 0;
    for l in rest.split_inclusive('\n') {
        if l.trim_end() == "---" {
            end = Some((pos, pos + l.len()));
            break;
        }
        pos += l.len();
    }
    let Some((block_end, end)) = end else { return (Default::default(), text) };
    let block = &rest[..block_end];
    let mut fields = crate::notemeta::Fields::new();
    let mut lines = block.lines().peekable();
    while let Some(l) = lines.next() {
        let Some((k, v)) = l.split_once(':') else { continue };
        let v = v.trim();
        let val = if ["|", "|-", "|+", ">", ">-", ">+"].contains(&v) {
            let mut parts = vec![];
            while let Some(n) = lines.peek() {
                if n.starts_with(' ') || n.starts_with('\t') || n.is_empty() {
                    parts.push(lines.next().unwrap().trim().to_string());
                } else {
                    break;
                }
            }
            parts.join(" ").trim().to_string()
        } else {
            v.trim_matches(|c| c == '"' || c == '\'').to_string()
        };
        let k = k.trim().to_string();
        let val = crate::notemeta::clean(&val);
        // kind and status are read without regard to case; an empty kind is no kind
        let val = if k == "kind" || k == "status" { val.trim().to_lowercase() } else { val };
        if (k == "kind" || k == "status") && val.is_empty() {
            continue;
        }
        fields.insert(k, val);
    }
    (fields, &rest[end..])
}

fn cut(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        return s.to_string();
    }
    let t: String = s.chars().take(max).collect();
    format!("{}...", t.trim_end())
}

pub(crate) fn parse(path: &str, text: &str, stamp: (SystemTime, u64)) -> Note {
    let (mut meta, body) = front_matter_fields(text);
    let (line_given, overview_given) = (meta.remove("line").filter(|v| !v.is_empty()), meta.remove("overview").filter(|v| !v.is_empty()));
    let body = body.trim().replace("\r\n", "\n");
    // the one-line and overview forms cut from the text get the cleaning the fields get (a tab is a space)
    let one = |s: String| crate::notemeta::clean(&s.replace('\t', " "));
    let heading = body.lines().find_map(|l| l.strip_prefix('#')).map(|h| h.trim_start_matches('#').trim().to_string());
    let prose: Vec<&str> = body.split("\n\n").map(str::trim).filter(|p| !p.is_empty() && !p.starts_with('#')).collect();
    let derived_line = heading.filter(|h| !h.is_empty()).or_else(|| {
        let first = prose.first()?;
        let end = first.find(". ").map_or(first.len(), |i| i + 1);
        Some(cut(&first[..end].replace('\n', " "), 120))
    });
    let mut gathered = String::new();
    for p in &prose {
        if gathered.chars().count() >= OVERVIEW_CHARS {
            break;
        }
        gathered.push_str(&p.replace('\n', " "));
        gathered.push(' ');
    }
    let mark = if meta.get("status").is_some_and(|s| s.eq_ignore_ascii_case("superseded")) {
        match meta.get("superseded_by").map(|b| crate::notemeta::clean(b)).filter(|b| !b.is_empty()) {
            Some(b) => format!("[SUPERSEDED, now {b}] "),
            None => "[SUPERSEDED] ".to_string(),
        }
    } else {
        String::new()
    };
    let line = line_given.clone().or(derived_line.map(one)).unwrap_or_else(|| path.to_string());
    let overview = overview_given.clone().unwrap_or_else(|| one(cut(gathered.trim(), OVERVIEW_CHARS)));
    Note {
        path: path.to_string(),
        line_derived: line_given.is_none(),
        line: format!("{mark}{line}"),
        overview_derived: overview_given.is_none(),
        overview: format!("{mark}{overview}"),
        body: format!("{mark}{body}"),
        meta,
        checks: vec![],
        stamp,
    }
}

pub struct Index {
    pub root: PathBuf,
    pub notes: BTreeMap<String, Note>,
    /// notes marked `status: superseded`: path -> the note that replaces it (empty when the note names none).
    /// They are not in `notes`, so no search, list, context block or index offers them.
    pub superseded: BTreeMap<String, String>,
}

/// The checks that need the vault around a note: its source file no longer has the hash the note was checked against
/// (a missing file counts as changed), and a note it depends on was replaced or is gone.
fn note_checks(root: &Path, f: &crate::notemeta::Fields, body: &str, known: &HashSet<String>, replaced: &HashSet<String>) -> Vec<String> {
    let mut out = vec![];
    if crate::notemeta::kind_of(f) == Some("handoff") {
        out.extend(handoff_checks(body));
    }
    if let Some(want) = f.get("source_hash").filter(|h| !h.is_empty()) {
        let now = f.get("source_file").and_then(|p| safe(p).ok()).and_then(|p| crate::local::sha256_file(&root.join(p)).ok());
        if !now.is_some_and(|h| h.eq_ignore_ascii_case(want)) {
            out.push("the source file changed since this note was checked".to_string());
        }
    }
    for dep in f.get("depends_on").into_iter().flat_map(|d| d.split(',')).map(str::trim).filter(|d| !d.is_empty()) {
        if !safe(dep).is_ok_and(|p| known.contains(&p) && !replaced.contains(&p)) {
            out.push(format!("needs a re-check, it depends on {dep}, which changed or is gone"));
        }
    }
    out
}

/// a handoff note: it needs a Done or Open part, and each Done line needs proof
fn handoff_checks(body: &str) -> Vec<String> {
    let mut out = vec![];
    if !body.lines().any(|l| matches!(l.trim_end(), "## Done" | "## Open")) {
        out.push("not a handoff: no Done or Open part".to_string());
    }
    let unproven = done_lines(body).into_iter().filter(|l| !has_proof(l)).count();
    if unproven > 0 {
        out.push(format!("{unproven} done line{} without proof", if unproven == 1 { "" } else { "s" }));
    }
    out
}

/// the list lines under the `## Done` heading, up to the next heading
fn done_lines(body: &str) -> Vec<&str> {
    let mut inside = false;
    let mut out = vec![];
    for l in body.lines() {
        if l.starts_with("## ") || l.starts_with("# ") {
            inside = l.trim_end() == "## Done";
        } else if inside && (l.starts_with("- ") || l.starts_with("* ")) {
            out.push(l);
        }
    }
    out
}

/// a commit id (7 to 40 hex characters as a word), a path:line, or a command in backticks
fn has_proof(line: &str) -> bool {
    let is_commit = |w: &str| (7..=40).contains(&w.len()) && w.bytes().all(|b| b.is_ascii_hexdigit());
    let is_path_line = |w: &str| w.rsplit_once(':').is_some_and(|(path, n)| (path.contains('/') || path.contains('.')) && !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()));
    let words: Vec<&str> = line.split_whitespace().map(|w| w.trim_matches(|c: char| "`()[],;".contains(c))).collect();
    let command = line.matches('`').count() >= 2 && line.split('`').nth(1).is_some_and(|c| !c.trim().is_empty());
    command || words.iter().any(|w| is_commit(w) || is_path_line(w))
}

/// what a reader is told instead of a superseded note; `by` is a checked replacement or empty
pub fn superseded_msg(path: &str, by: &str) -> String {
    if by.is_empty() {
        format!("'{path}' is superseded and no replacement is named. Try: hi-ai brain find <words>")
    } else {
        format!("'{path}' is superseded. Read its replacement: hi-ai brain read {by}")
    }
}

pub fn vault_path() -> PathBuf {
    match std::env::var("HI_AI_VAULT") {
        Ok(v) if !v.is_empty() => PathBuf::from(v),
        _ => match std::env::var("XDG_DATA_HOME") {
            Ok(v) if !v.is_empty() => PathBuf::from(v),
            _ => crate::budget::home_dir().join(".local/share"),
        }
        .join("hi.ai/vault"),
    }
}

fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(rd) = fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let p = e.path();
        if e.file_name().to_string_lossy().starts_with('.') {
            continue;
        }
        match e.file_type() {
            Ok(t) if t.is_dir() => walk(&p, out),
            Ok(t) if t.is_file() && p.extension().is_some_and(|x| x == "md") => out.push(p),
            _ => {}
        }
    }
}

impl Index {
    pub fn new(root: PathBuf) -> Self {
        let mut i = Index { root, notes: BTreeMap::new(), superseded: BTreeMap::new() };
        i.refresh();
        i
    }

    /// Re-reads only files whose time or size changed, and drops deleted ones.
    // shortcut: checked on request, not watched; a file watcher when the vault gets large
    pub fn refresh(&mut self) {
        let mut files = vec![];
        walk(&self.root, &mut files);
        let mut seen = HashSet::new();
        for f in files {
            let Ok(rel) = f.strip_prefix(&self.root) else { continue };
            let rel = rel.to_string_lossy().replace('\\', "/");
            let Ok(meta) = fs::metadata(&f) else { continue };
            let stamp = (meta.modified().unwrap_or(UNIX_EPOCH), meta.len());
            seen.insert(rel.clone());
            if self.notes.get(&rel).is_some_and(|n| n.stamp == stamp) {
                continue;
            }
            if let Ok(text) = fs::read_to_string(&f) {
                let n = parse(&rel, &text, stamp);
                // shortcut: a superseded note is read again on every refresh; keep its stamp when there are many
                if n.meta.get("status").is_some_and(|s| s == "superseded") {
                    self.notes.remove(&rel);
                    self.superseded.insert(rel.clone(), n.meta.get("superseded_by").cloned().unwrap_or_default());
                } else {
                    self.superseded.remove(&rel);
                    self.notes.insert(rel.clone(), n);
                }
            }
        }
        self.notes.retain(|k, _| seen.contains(k));
        self.superseded.retain(|k, _| seen.contains(k));
        // made on every refresh, not only when a note changed: a source file or a replaced dependency can change alone
        let known: HashSet<String> = self.notes.keys().cloned().collect();
        let replaced: HashSet<String> = self.superseded.keys().cloned().collect();
        let root = self.root.clone();
        for n in self.notes.values_mut() {
            n.checks = note_checks(&root, &n.meta, &n.body, &known, &replaced);
        }
    }

    /// folder -> its one line: the line of README.md or index.md, else the note count
    pub fn folders(&self) -> BTreeMap<String, String> {
        let mut dirs: BTreeSet<String> = BTreeSet::new();
        for p in self.notes.keys() {
            let mut parts: Vec<&str> = p.split('/').collect();
            parts.pop();
            for i in 1..=parts.len() {
                dirs.insert(parts[..i].join("/"));
            }
        }
        dirs.into_iter()
            .map(|d| {
                let own = ["README.md", "index.md"].iter().find_map(|n| self.notes.get(&format!("{d}/{n}")));
                let count = self.notes.keys().filter(|p| p.starts_with(&format!("{d}/"))).count();
                let line = own.map_or_else(|| format!("{count} notes"), |n| n.line.clone());
                (d, line)
            })
            .collect()
    }

    /// The active note that replaces a superseded one: the note it names, or the end of a chain of replacements (at most
    /// 8 steps). Empty, meaning "no replacement named", when the name is not a safe note name, the note is missing, is the
    /// note itself, a chain runs in a circle or ends in a superseded note. The name comes from a note's text: untrusted.
    pub fn replacement(&self, path: &str) -> String {
        let (mut cur, mut seen) = (path.to_string(), vec![path.to_string()]);
        for _ in 0..8 {
            let Some(by) = self.superseded.get(&cur) else { return String::new() };
            let Ok(b) = safe(by) else { return String::new() };
            if !b.ends_with(".md") || b.chars().any(char::is_whitespace) || seen.contains(&b) {
                return String::new();
            }
            if self.notes.contains_key(&b) {
                return b;
            }
            if !self.superseded.contains_key(&b) {
                return String::new();
            }
            seen.push(b.clone());
            cur = b;
        }
        String::new()
    }

    fn note(&self, path: &str) -> Result<&Note, String> {
        let p = safe(path)?;
        if self.superseded.contains_key(&p) {
            return Err(superseded_msg(&p, &self.replacement(&p)));
        }
        self.notes.get(&p).ok_or_else(|| format!("no note '{p}'. Try: hi-ai brain ls"))
    }
}

/// A path inside the vault: relative, no "..", no absolute part.
pub fn safe(path: &str) -> Result<String, String> {
    let p = path.trim().trim_end_matches('/');
    if Path::new(p).is_absolute() || p.split(['/', '\\']).any(|c| c == "..") {
        return Err(format!("refused: '{path}' is outside the vault. Use a path relative to the vault."));
    }
    Ok(p.trim_start_matches("./").to_string())
}

pub(crate) fn score_docs(docs: &[Vec<String>], query: &[String]) -> Vec<f64> {
    let avg = (docs.iter().map(Vec::len).sum::<usize>() as f64 / docs.len().max(1) as f64).max(1.0);
    let n = docs.len() as f64;
    let mut out = vec![0.0; docs.len()];
    for q in query {
        let df = docs.iter().filter(|d| d.contains(q)).count() as f64;
        let idf = ((n - df + 0.5) / (df + 0.5) + 1.0).ln();
        for (i, d) in docs.iter().enumerate() {
            let tf = d.iter().filter(|w| *w == q).count() as f64;
            if tf > 0.0 {
                out[i] += idf * tf * 2.2 / (tf + 1.2 * (0.25 + 0.75 * d.len() as f64 / avg));
            }
        }
    }
    out
}

/// Notes matching in the one line or overview first (BM25, line counted twice), then notes matching only in the text.
/// A hit holds at least half of the query's words, so one common word alone ("loop") is no hit and the answer can be
/// "no note matches" instead of noise (research of 20 Nov 2026: a relevance floor beats guessing).
pub fn find<'a>(idx: &'a Index, q: &str) -> Vec<(&'a Note, bool)> {
    let query: Vec<String> = words(q);
    let distinct: BTreeSet<&String> = query.iter().collect();
    let needed = distinct.len().div_ceil(2);
    let notes: Vec<&Note> = idx.notes.values().collect();
    let head: Vec<Vec<String>> = notes.iter().map(|n| words(&format!("{0} {0} {1}", n.line, n.overview))).collect();
    let body: Vec<Vec<String>> = notes.iter().map(|n| words(&n.body)).collect();
    let (hs, bs) = (score_docs(&head, &query), score_docs(&body, &query));
    let covered = |i: usize| distinct.iter().filter(|w| head[i].contains(w) || body[i].contains(w)).count();
    let mut hits: Vec<(f64, f64, &Note)> = notes.iter().enumerate().filter(|(i, _)| (hs[*i] > 0.0 || bs[*i] > 0.0) && covered(*i) >= needed).map(|(i, n)| (hs[i], bs[i], *n)).collect();
    hits.sort_by(|a, b| (b.0 > 0.0).cmp(&(a.0 > 0.0)).then(b.0.total_cmp(&a.0)).then(b.1.total_cmp(&a.1)).then_with(|| a.2.path.cmp(&b.2.path)));
    hits.into_iter().map(|(h, _, n)| (n, h > 0.0)).collect()
}

pub fn log_path() -> PathBuf {
    state_dir().join("brain-reads.jsonl")
}

pub(crate) fn log(file: &Path, cmd: &str, path: &str, tier: &str) {
    let t = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
    if let Some(dir) = file.parent() {
        let _ = fs::create_dir_all(dir);
    }
    if let Ok(mut f) = fs::OpenOptions::new().create(true).append(true).open(file) {
        let _ = writeln!(f, "{}", json!({"t": t, "cmd": cmd, "path": path, "tier": tier}));
    }
}

/// the names the asking agent's project goes by: the folder in HI_AI_PROJECT, else the project hi.ai has open
fn asking_projects() -> Vec<String> {
    let mut v: Vec<String> = std::env::var_os("HI_AI_PROJECT").and_then(|p| Path::new(&p).file_name().map(|n| n.to_string_lossy().into_owned())).into_iter().collect();
    if v.is_empty() {
        v.extend(crate::projects::here_named().map(|(n, _)| n));
    }
    v
}

/// Keeps the hits of this project or of all projects; the second number is how many were left out. A note with no scope
/// or `scope: all` is everyone's. With no known project nothing is left out: hi.ai cannot say what belongs elsewhere.
pub fn scoped<'a>(hits: Vec<(&'a Note, bool)>, projects: &[String], all: bool) -> (Vec<(&'a Note, bool)>, usize) {
    let mine = |n: &Note| all || projects.is_empty() || n.meta.get("scope").is_none_or(|s| s.is_empty() || s.eq_ignore_ascii_case("all") || projects.iter().any(|p| p.eq_ignore_ascii_case(s)));
    let total = hits.len();
    let kept: Vec<_> = hits.into_iter().filter(|(n, _)| mine(n)).collect();
    let left = total - kept.len();
    (kept, left)
}

/// a warning as the line before a note's text, with a blank line after it; nothing when there is none
pub fn warn_line(w: Option<String>) -> String {
    w.map_or(String::new(), |w| format!("{w}\n\n"))
}

/// One `hi-ai brain` command. Plain text out, one log line per use.
pub fn run(idx: &Index, args: &[String], logfile: &Path) -> Result<String, String> {
    let cmd = args.first().map_or("help", String::as_str);
    let arg = args[1.min(args.len())..].join(" ");
    match cmd {
        "help" => Ok(GUIDE.to_string()),
        "ls" => {
            let folder = if arg.is_empty() { String::new() } else { safe(&arg)? };
            let under = |p: &str| folder.is_empty() || p.starts_with(&format!("{folder}/"));
            let mut out = String::new();
            for (d, line) in idx.folders().iter().filter(|(d, _)| under(&format!("{d}/"))) {
                out += &format!("{d}/  {line}\n");
            }
            for n in idx.notes.values().filter(|n| under(&n.path)) {
                out += &format!("{}  {}  (tokens L0 {}, L1 {}, L2 {})\n", n.path, n.line, n.t0(), n.t1(), thousands(n.t2()));
            }
            if out.is_empty() {
                return Err(format!("nothing under '{folder}'"));
            }
            log(logfile, "ls", &folder, "L0");
            Ok(out)
        }
        "overview" => {
            let n = idx.note(&arg)?;
            log(logfile, "overview", &n.path, "L1");
            Ok(format!("{}\n{}L0: {}\nL1: {}\n(full text: {} tokens, hi-ai brain read {})\n", n.path, warn_line(n.warning()), n.line, n.overview, thousands(n.t2()), n.path))
        }
        "read" => {
            let n = idx.note(&arg)?;
            log(logfile, "read", &n.path, "L2");
            Ok(format!("{}{}\n", warn_line(n.warning()), n.body))
        }
        "raw" => {
            let n = idx.note(&arg)?;
            log(logfile, "raw", &n.path, "L2");
            fs::read_to_string(idx.root.join(&n.path)).map_err(|e| e.to_string())
        }
        "find" if !arg.is_empty() => {
            let words: Vec<&str> = arg.split_whitespace().filter(|w| *w != "--all-projects").collect();
            let all = words.len() < arg.split_whitespace().count();
            let q = words.join(" ");
            let (hits, other) = scoped(find(idx, &q), &asking_projects(), all);
            log(logfile, "find", &q, "L0+L1");
            let note = if other > 0 { format!("{other} note(s) of other projects not shown; add --all-projects to see them\n") } else { String::new() };
            if hits.is_empty() {
                return Ok(format!("no note matches\n{note}"));
            }
            let list: String = hits
                .iter()
                .take(8)
                .map(|(n, head)| format!("{}  {}  [{}]{}\n", n.path, n.line, if *head { "line or overview" } else { "text only" }, n.warning().map_or(String::new(), |w| format!("  {w}"))))
                .collect();
            Ok(list + &note)
        }
        _ => Err(format!("usage: hi-ai brain ls [folder] | find <words> | overview <path> | read <path> | raw <path> | propose <path> --why <reason> | help\n{GUIDE}")),
    }
}

/// `hi-ai brain ...` from a shell; returns the exit code.
pub fn cli(args: &[String]) -> i32 {
    if args.first().is_some_and(|a| a == "propose") {
        return propose_cli(&args[1..]);
    }
    let idx = Index::new(vault_path());
    match run(&idx, args, &log_path()) {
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

fn propose_cli(args: &[String]) -> i32 {
    let (mut path, mut why, mut delete, mut kind, mut checked) = (None, String::new(), false, None, false);
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--why" => why = it.next().cloned().unwrap_or_default(),
            "--delete" => delete = true,
            "--kind" => kind = it.next().cloned(),
            "--checked" => checked = true,
            _ => path = Some(a.clone()),
        }
    }
    let mut text = String::new();
    let r = path.ok_or_else(|| "usage: hi-ai brain propose <path> --why \"<reason>\" [--delete]  (new text on stdin)".to_string()).and_then(|p| {
        std::io::Read::read_to_string(&mut std::io::stdin(), &mut text).map_err(|e| e.to_string())?;
        if let Some(k) = &kind {
            crate::notemeta::days_for(k).ok_or_else(|| format!("unknown kind '{k}'. Use preference, decision, fact, observation, external, guess or handoff."))?;
            text = crate::notemeta::set_field(&text, "kind", k)?;
        }
        let agent = std::env::var("HI_AI_AGENT_NAME").unwrap_or_default();
        let send = if checked { crate::proposal::propose_checked } else { crate::proposal::propose };
        send(&crate::proposal::dir(), &vault_path(), &p, &text, &why, &agent, delete)
    });
    match r {
        Ok(id) => {
            println!("proposal {id} waits for a yes on the brain page");
            0
        }
        Err(e) => {
            eprintln!("{e}");
            1
        }
    }
}

/// What the backfill does with the notes that have no kind: the new text per note it can change, and the notes it
/// leaves alone with one line on why (a note whose front matter is broken is left for the person to fix by hand).
/// (path, text) per note to change, (path, why) per note skipped
pub type Plan = (Vec<(String, String)>, Vec<(String, String)>);

pub fn backfill_plan(idx: &Index) -> Plan {
    let (mut items, mut skipped) = (vec![], vec![]);
    for note in idx.notes.values().filter(|n| !n.meta.contains_key("kind")) {
        let text = match fs::read_to_string(idx.root.join(&note.path)) {
            Ok(t) => t,
            Err(e) => {
                skipped.push((note.path.clone(), format!("it cannot be read ({e})")));
                continue;
            }
        };
        let text =
            [("kind", "observation"), ("status", "active"), ("scope", "all")].iter().try_fold(text, |t, (k, v)| if note.meta.contains_key(*k) { Ok(t) } else { crate::notemeta::set_field(&t, k, v) });
        match text {
            Ok(t) => items.push((note.path.clone(), t)),
            Err(_) => skipped.push((note.path.clone(), "its front matter is never closed with ---".into())),
        }
    }
    (items, skipped)
}

/// ONE proposal for every note that has no kind, one yes for all: kind observation (the shortest check time),
/// status active, scope all, and no dates: "not checked yet", because nobody checked them. A better kind is set per
/// note afterwards with propose --kind. Returns how many notes it covers (0 when there is nothing to do or a proposal
/// already waits) and the notes it skipped, each with why.
pub fn backfill(dir: &Path, root: &Path) -> Result<(usize, Vec<(String, String)>), String> {
    let idx = Index::new(root.to_path_buf());
    if crate::proposal::list(dir, root).iter().any(|p| p["kind"] == "batch") {
        return Ok((0, vec![]));
    }
    let (items, skipped) = backfill_plan(&idx);
    if items.is_empty() {
        return Ok((0, skipped));
    }
    let n = items.len();
    crate::proposal::propose_batch(dir, root, &items, "note fields for notes that have none", "hi.ai")?;
    Ok((n, skipped))
}

static INDEX: Mutex<Option<Index>> = Mutex::new(None);

fn git(root: &Path, args: &[&str]) -> Option<String> {
    let (ok, out, _) = crate::notemeta::run_limited(Command::new("git").arg("-C").arg(root).args(args), 5)?;
    ok.then(|| out.trim().to_string())
}

/// (is a git repo, its last commit), asked with a time limit
fn vault_git(root: &Path) -> (bool, Option<String>) {
    let is_git = git(root, &["rev-parse", "--is-inside-work-tree"]).is_some_and(|s| s == "true");
    (is_git, if is_git { git(root, &["log", "-1", "--format=%h %s (%cr)"]) } else { None })
}

pub fn state() -> Value {
    let root = vault_path();
    // the git calls wait on a child process, so they run before the index is locked
    let (is_git, commit) = vault_git(&root);
    let mut g = INDEX.lock().unwrap_or_else(|e| e.into_inner());
    if g.as_ref().is_none_or(|i| i.root != root) {
        *g = Some(Index::new(root.clone()));
    }
    let idx = g.as_mut().unwrap();
    idx.refresh();
    let notes: Vec<Value> =
        idx.notes.values().map(|n| json!({"path": n.path, "line": n.line, "t0": n.t0(), "t1": n.t1(), "t2": n.t2(), "derived": n.line_derived || n.overview_derived, "warn": n.page_warning(), "unchecked": crate::notemeta::unchecked(&n.meta)})).collect();
    let (short, full) = idx.notes.values().fold((0, 0), |(s, f), n| (s + n.t0() + n.t1(), f + n.t2()));
    let reads: Vec<Value> = fs::read_to_string(log_path()).unwrap_or_default().lines().rev().take(15).filter_map(|l| serde_json::from_str(l).ok()).collect();
    // the button's number counts only the notes the backfill will change; the others are named
    let (todo, skipped) = backfill_plan(idx);
    let skipped: Vec<Value> = skipped.into_iter().map(|(path, why)| json!({"path": path, "why": why})).collect();
    json!({"backend": {"name": "local vault"}, "vault": root, "exists": root.is_dir(), "git": is_git, "commit": commit, "notes": notes, "unchecked": todo.len(), "skipped": skipped, "short": short, "full": full, "reads": reads, "superseded": idx.superseded.keys().map(|p| json!({"path": p, "by": idx.replacement(p)})).collect::<Vec<_>>(), "proposals": crate::proposal::list(&crate::proposal::dir(), &root)})
}

/// One note's levels for the Brain page, without writing to the agent reads log; refuses paths outside the vault.
pub fn note(idx: &Index, path: &str) -> Result<Value, String> {
    let n = idx.note(path)?;
    Ok(json!({"line": n.line, "overview": n.overview, "body": n.body, "warning": n.page_warning()}))
}

pub fn note_at(path: &str) -> Result<Value, String> {
    let p = safe(path)?;
    let root = vault_path();
    let mut g = INDEX.lock().unwrap_or_else(|e| e.into_inner());
    if g.as_ref().is_none_or(|i| i.root != root) {
        *g = Some(Index::new(root));
    }
    let idx = g.as_mut().unwrap();
    idx.refresh();
    note(idx, &p)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("hiai-brain-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    fn args(s: &str) -> Vec<String> {
        s.split_whitespace().map(String::from).collect()
    }

    #[test]
    fn research_is_proposed_not_written_and_carries_the_fields_of_a_claim_from_outside() {
        let v = crate::agent::tests::tmp("keep-research");
        let st = v.join("state");
        let vault = v.join("vault");
        let git = |a: &[&str]| assert!(Command::new("git").arg("-C").arg(&vault).args(a).output().unwrap().status.success(), "{a:?}");
        fs::create_dir_all(&vault).unwrap();
        git(&["init", "-q"]);
        git(&["-c", "user.name=t", "-c", "user.email=t@example.invalid", "commit", "-q", "--allow-empty", "-m", "start"]);
        let (a, id) = save_research(&st, &vault, "Is: CPU dictation good enough?", "Checked by hi.ai.\nTwo lines.", "# Body\n\nText.").unwrap();
        assert!(a.starts_with("research/") && a.ends_with("-is-cpu-dictation-good-enough.md"), "{a}");
        assert!(!vault.join("research").exists(), "nothing is written before a yes");
        assert_eq!(fs::read_dir(&vault).unwrap().flatten().filter(|e| e.file_name() != ".git").count(), 0);
        assert!(crate::proposal::answer(&st, &vault, &id, true).unwrap().contains("committed"));
        let text = fs::read_to_string(vault.join(&a)).unwrap();
        let (line, overview, body) = front_matter(&text);
        assert_eq!((line.as_deref(), overview.as_deref()), (Some("Is: CPU dictation good enough?"), Some("Checked by hi.ai. Two lines.")));
        assert!(body.contains("# Body"));
        let n = parse(&a, &text, (UNIX_EPOCH, 1));
        assert_eq!(n.meta.get("kind").map(String::as_str), Some("external"));
        assert_eq!(n.meta.get("verified"), Some(&crate::notemeta::today()));
        assert!(n.meta.contains_key("check_after") && n.meta.contains_key("source"));
        // the same day and title again gets -2, never an overwrite
        let (b, _) = save_research(&st, &vault, "Is: CPU dictation good enough?", "Again.", "Other.").unwrap();
        assert_eq!(b, a.replace(".md", "-2.md"));
        let _ = fs::remove_dir_all(&v);
    }

    fn old_note(kind: &str, verified: &str, check_after: &str) -> String {
        format!(
            "---\nline: Old claim.\noverview: Says a model is subscription only.\nkind: {kind}\nverified: {verified}\ncheck_after: {check_after}\n---\n# Claim\n\nThe model is subscription only.\n"
        )
    }

    #[test]
    fn reading_an_expired_note_puts_the_warning_line_before_it_on_every_command() {
        let v = tmp("warn");
        fs::write(v.join("a.md"), old_note("fact", "2026-01-01", "2026-01-15")).unwrap();
        fs::write(v.join("b.md"), old_note("preference", &crate::notemeta::today(), "2099-01-01")).unwrap();
        fs::write(v.join("c.md"), "---\nline: Maybe.\nkind: guess\n---\nPerhaps.\n").unwrap();
        let idx = Index::new(v.clone());
        let log = v.join("log.jsonl");
        let r = |c: &str| run(&idx, &args(c), &log).unwrap();
        for c in ["read a.md", "overview a.md"] {
            let out = r(c);
            assert!(out.contains("Warning: old: checked 2026-01-01, due again 2026-01-15.") && out.find("Warning").unwrap() < out.find("subscription").unwrap(), "{c}: {out}");
        }
        assert!(r("find subscription").contains("a.md  Old claim.  [line or overview]  Warning: old: checked 2026-01-01"));
        assert!(r("read c.md").starts_with("Warning: a guess, not a source."));
        assert!(!r("read b.md").contains("Warning"), "a fresh preference needs none");
        fs::write(v.join("d.md"), "# Plain\n\nNo fields.\n").unwrap();
        let mut idx = idx;
        idx.refresh();
        assert!(run(&idx, &args("read d.md"), &log).unwrap().starts_with("Warning: not checked yet."), "a note with no fields is marked for an agent");
        assert!(note(&idx, "a.md").unwrap()["warning"].as_str().unwrap().starts_with("Warning: old"));
        assert!(note(&idx, "b.md").unwrap()["warning"].is_null());
        let _ = fs::remove_dir_all(&v);
    }

    #[test]
    fn a_superseded_note_carries_the_mark_in_its_line_overview_and_text() {
        let n = parse("a.md", "---\nline: Use SQLite\noverview: Old way.\nstatus: superseded\nsuperseded_by: b.md\n---\nSQLite text.\n", (UNIX_EPOCH, 1));
        for t in [&n.line, &n.overview, &n.body] {
            assert!(t.starts_with("[SUPERSEDED, now b.md] "), "{t}");
        }
        let plain = parse("a.md", "---\nline: Use Dolt\n---\nDolt.\n", (UNIX_EPOCH, 1));
        assert_eq!((plain.line.as_str(), plain.body.as_str()), ("Use Dolt", "Dolt."));
    }

    #[test]
    fn a_warning_value_from_a_note_cannot_carry_control_characters() {
        let n = parse("a.md", "---\nkind: fact\ncheck_after: 2020-01-01\nverified: 2019-12-01\u{1b}[2J\n---\nx\n", (UNIX_EPOCH, 1));
        let w = n.page_warning().unwrap();
        assert!(!w.chars().any(char::is_control), "{w:?}");
    }

    #[test]
    fn backfill_makes_one_proposal_for_all_old_notes_with_no_dates_and_writes_nothing_until_the_yes() {
        let v = tmp("backfill");
        let (vault, st) = (v.join("vault"), v.join("state"));
        fs::create_dir_all(&vault).unwrap();
        let git = |a: &[&str]| assert!(Command::new("git").arg("-C").arg(&vault).args(["-c", "user.name=t", "-c", "user.email=t@example.invalid"]).args(a).output().unwrap().status.success(), "{a:?}");
        git(&["init", "-q"]);
        for i in 0..19 {
            fs::write(vault.join(format!("old{i}.md")), format!("# Old {i}\n\nText.\n")).unwrap();
        }
        fs::write(vault.join("done.md"), old_note("fact", "2026-11-01", "2026-11-15")).unwrap();
        git(&["add", "."]);
        git(&["commit", "-q", "-m", "start"]);
        let before = fs::read(vault.join("old0.md")).unwrap();
        assert_eq!(backfill(&st, &vault).unwrap(), (19, vec![]), "only the notes without a kind");
        assert_eq!(backfill(&st, &vault).unwrap().0, 0, "a second run does not queue it again");
        let l = crate::proposal::list(&st, &vault);
        assert_eq!((l.len(), l[0]["count"].clone()), (1, json!(19)), "one proposal, one yes");
        assert_eq!(fs::read(vault.join("old0.md")).unwrap(), before);
        crate::proposal::answer(&st, &vault, l[0]["id"].as_str().unwrap(), true).unwrap();
        let n = parse("old0.md", &fs::read_to_string(vault.join("old0.md")).unwrap(), (UNIX_EPOCH, 1));
        assert_eq!(n.meta.get("kind").map(String::as_str), Some("observation"));
        assert_eq!(n.meta.get("status").map(String::as_str), Some("active"));
        assert!(!n.meta.contains_key("verified") && !n.meta.contains_key("check_after"), "nobody checked these notes");
        assert_eq!(n.warning().unwrap(), "Warning: not checked yet.", "an agent is told nobody checked a backfilled note");
        assert!(n.body.contains("Text."));
        let _ = fs::remove_dir_all(&v);
    }

    #[test]
    fn a_backfilled_note_reaches_every_agent_read_marked_not_checked() {
        let v = tmp("quiet");
        fs::write(v.join("a.md"), "---\nline: Backfilled.\nkind: observation\nstatus: active\nscope: all\n---\nText.\n").unwrap();
        let idx = Index::new(v.clone());
        let log = v.join("log.jsonl");
        for c in ["read a.md", "overview a.md", "find backfilled"] {
            let out = run(&idx, &args(c), &log).unwrap();
            assert!(out.contains("Warning: not checked yet."), "{c}: {out}");
        }
        assert_eq!(idx.notes["a.md"].page_warning().unwrap(), "Warning: not checked yet.");
        let _ = fs::remove_dir_all(&v);
    }

    #[test]
    fn the_backfill_counts_only_what_it_will_touch_and_names_the_notes_it_skips() {
        let v = tmp("skip");
        let (vault, st) = (v.join("vault"), v.join("state"));
        fs::create_dir_all(&vault).unwrap();
        fs::write(vault.join("good.md"), "# Good\n\nText.\n").unwrap();
        fs::write(vault.join("broken.md"), "---\nline: never closed\n\n# Broken\n").unwrap();
        let (items, skipped) = backfill_plan(&Index::new(vault.clone()));
        assert_eq!(items.len(), 1);
        assert_eq!(skipped, vec![("broken.md".to_string(), "its front matter is never closed with ---".to_string())]);
        let (n, skipped) = backfill(&st, &vault).unwrap();
        assert_eq!((n, skipped.len()), (1, 1));
        // only broken notes: nothing to propose, and the answer still names them
        fs::remove_file(vault.join("good.md")).unwrap();
        let _ = fs::remove_dir_all(&st);
        let (n, skipped) = backfill(&st, &vault).unwrap();
        assert_eq!((n, skipped.len()), (0, 1));
        let _ = fs::remove_dir_all(&v);
    }

    #[test]
    fn the_git_facts_of_the_vault_come_from_limited_calls() {
        let v = tmp("vgit");
        assert_eq!(vault_git(&v), (false, None));
        let g = |a: &[&str]| assert!(Command::new("git").arg("-C").arg(&v).args(["-c", "user.name=t", "-c", "user.email=t@example.invalid"]).args(a).output().unwrap().status.success());
        g(&["init", "-q"]);
        g(&["commit", "-q", "--allow-empty", "-m", "start"]);
        let (is_git, commit) = vault_git(&v);
        assert!(is_git && commit.unwrap().contains("start"));
        let _ = fs::remove_dir_all(&v);
    }

    #[test]
    fn the_one_line_and_overview_cut_from_the_text_have_no_control_characters() {
        let n = parse("a.md", "# Title\u{1b}[2J\n\nFirst\u{7}\tpart.\u{9b}\n", (UNIX_EPOCH, 1));
        assert_eq!(n.line, "Title[2J");
        assert_eq!(n.overview, "First part.");
        let n = parse("b.md", "Plain\u{1b}]0;x\u{7} line. More.\n", (UNIX_EPOCH, 1));
        assert!(!n.line.chars().chain(n.overview.chars()).any(char::is_control), "{:?} {:?}", n.line, n.overview);
    }

    #[test]
    fn kind_and_status_are_read_trimmed_without_regard_to_case_and_empty_means_none() {
        let n = parse("a.md", "---\nkind:  Guess \nstatus: SUPERSEDED\n---\nx\n", (UNIX_EPOCH, 1));
        assert_eq!((n.meta["kind"].as_str(), n.meta["status"].as_str()), ("guess", "superseded"));
        let n = parse("b.md", "---\nkind:\n---\nx\n", (UNIX_EPOCH, 1));
        assert!(!n.meta.contains_key("kind") && crate::notemeta::unchecked(&n.meta));
        for spelling in ["Guess", "GUESS", " guess "] {
            let d = tmp("case");
            fs::write(d.join("a.md"), format!("---\nline: L\nkind: {spelling}\n---\nx\n")).unwrap();
            assert_eq!(Index::new(d.clone()).notes["a.md"].warning().unwrap(), "Warning: a guess, not a source.", "{spelling:?}");
            let _ = fs::remove_dir_all(&d);
        }
        let d = tmp("case-sup");
        fs::write(d.join("a.md"), "---\nstatus: Superseded\n---\nx\n").unwrap();
        assert!(Index::new(d.clone()).notes.is_empty());
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn front_matter_with_a_block_overview() {
        let n = parse("a.md", "---\nline: \"One line.\"\noverview: |\n  First part\n  second part.\nother: x\n---\n# Title\n\nBody text.\n", (UNIX_EPOCH, 1));
        assert_eq!(n.line, "One line.");
        assert_eq!(n.overview, "First part second part.");
        assert!(!n.line_derived && !n.overview_derived);
        assert_eq!(n.body, "# Title\n\nBody text.");
    }

    #[test]
    fn front_matter_reads_crlf_and_every_block_marker() {
        for m in ["|", "|-", "|+", ">", ">-"] {
            let t = format!("---\r\nline: \"One line.\"\r\noverview: {m}\r\n  First part\r\n  second part.\r\nother: x\r\n---\r\n# Title\r\n");
            let (line, overview, body) = front_matter(&t);
            assert_eq!((line.as_deref(), overview.as_deref(), body), (Some("One line."), Some("First part second part."), "# Title\r\n"), "{m}");
        }
    }

    #[test]
    fn missing_tiers_fall_back_and_are_marked() {
        let n = parse("a.md", "# Why SQLite\n\nWe use one file. It is simple.\n\nSecond paragraph here.\n", (UNIX_EPOCH, 1));
        assert_eq!(n.line, "Why SQLite");
        assert!(n.line_derived && n.overview_derived);
        assert_eq!(n.overview, "We use one file. It is simple. Second paragraph here.");
        let n = parse("b.md", "No heading. More words.\n", (UNIX_EPOCH, 1));
        assert_eq!(n.line, "No heading.");
    }

    #[test]
    fn the_index_follows_changed_and_deleted_files() {
        let d = tmp("idx");
        fs::write(d.join("a.md"), "---\nline: first\n---\nx").unwrap();
        fs::write(d.join("b.md"), "# B\n\nbee").unwrap();
        let mut i = Index::new(d.clone());
        assert_eq!(i.notes.len(), 2);
        fs::write(d.join("a.md"), "---\nline: second one\n---\nxyz").unwrap();
        fs::remove_file(d.join("b.md")).unwrap();
        i.refresh();
        assert_eq!(i.notes.len(), 1);
        assert_eq!(i.notes["a.md"].line, "second one");
    }

    #[test]
    fn paths_outside_the_vault_are_refused() {
        let d = tmp("safe");
        fs::write(d.join("a.md"), "hi").unwrap();
        let i = Index::new(d.clone());
        let log = d.join("log.jsonl");
        for bad in ["../x.md", "/etc/passwd", "a/../../x", "..\\x"] {
            assert!(run(&i, &["read".into(), bad.into()], &log).is_err(), "{bad}");
        }
        assert!(!log.exists());
    }

    #[test]
    fn reading_a_note_for_the_page_refuses_paths_outside_the_vault_and_writes_no_log() {
        let d = tmp("page-note");
        fs::write(d.join("a.md"), "---\nline: One\noverview: Two\n---\nThree").unwrap();
        let i = Index::new(d.clone());
        for bad in ["../x.md", "/etc/passwd", "a/../../x", "..\\x"] {
            assert!(note(&i, bad).is_err(), "{bad}");
        }
        assert_eq!(
            note(&i, "a.md").unwrap(),
            json!({"line": "One", "overview": "Two", "body": "Three", "warning": crate::notemeta::page_warning(&Default::default(), &crate::notemeta::today(), &[])})
        );
    }

    #[test]
    fn the_read_log_records_tiers() {
        let d = tmp("log");
        fs::create_dir_all(d.join("sub")).unwrap();
        fs::write(d.join("sub/a.md"), "# A\n\ntext about apples").unwrap();
        let i = Index::new(d.clone());
        let log = d.join("state/reads.jsonl");
        run(&i, &args("ls"), &log).unwrap();
        run(&i, &args("overview sub/a.md"), &log).unwrap();
        run(&i, &args("read sub/a.md"), &log).unwrap();
        let tiers: Vec<String> = fs::read_to_string(&log).unwrap().lines().map(|l| serde_json::from_str::<Value>(l).unwrap()["tier"].as_str().unwrap().to_string()).collect();
        assert_eq!(tiers, ["L0", "L1", "L2"]);
        assert!(run(&i, &args("ls"), &log).unwrap().contains("sub/  1 notes"));
        fs::write(d.join("sub/b.md"), "---\nline: L\n---\nbody").unwrap();
        assert_eq!(run(&Index::new(d.clone()), &args("raw sub/b.md"), &log).unwrap(), "---\nline: L\n---\nbody");
    }

    #[test]
    fn find_leaves_out_a_note_that_holds_only_one_of_three_words() {
        let d = tmp("floor");
        fs::write(d.join("loop.md"), "---\nline: Studio playback\n---\nThe song can loop.").unwrap();
        fs::write(d.join("guard.md"), "---\nline: Loop guard\n---\nA cron cap.").unwrap();
        let i = Index::new(d.clone());
        let paths: Vec<&str> = find(&i, "loop guard cron").iter().map(|(n, _)| n.path.as_str()).collect();
        assert_eq!(paths, ["guard.md"]);
        assert_eq!(run(&i, &args("find cron loop guard"), &d.join("log.jsonl")).unwrap().lines().count(), 1);
        assert_eq!(run(&i, &args("find tape loop dub"), &d.join("log.jsonl")).unwrap(), "no note matches\n");
    }

    #[test]
    fn find_ranks_an_overview_match_above_a_body_mention() {
        let d = tmp("find");
        fs::write(d.join("body.md"), "---\nline: Other\noverview: Something unrelated.\n---\nA long note that mentions caching once in passing.").unwrap();
        fs::write(d.join("over.md"), "---\nline: Cache rules\noverview: How the cache expires.\n---\nsomething else").unwrap();
        let i = Index::new(d);
        let hits = find(&i, "cache caching");
        assert_eq!(hits[0].0.path, "over.md");
        assert!(hits[0].1);
        assert_eq!(hits[1].0.path, "body.md");
        assert!(!hits[1].1);
    }

    fn superseded_pair(d: &Path) {
        fs::write(d.join("model-old.md"), "---\nline: The model is subscription only\nstatus: superseded\nsuperseded_by: model-new.md\nkind: fact\n---\nThe model is subscription only.\n").unwrap();
        fs::write(d.join("model-new.md"), "---\nline: The model weights are public\nstatus: active\nkind: fact\n---\nThe model weights are public, the model is no longer subscription only.\n")
            .unwrap();
    }

    #[test]
    fn a_superseded_note_is_left_out_of_every_listing_and_its_replacement_is_named() {
        let d = tmp("superseded");
        superseded_pair(&d);
        let i = Index::new(d.clone());
        let log = d.join("log.jsonl");
        let found = run(&i, &args("find subscription model"), &log).unwrap();
        assert!(found.contains("model-new.md") && !found.contains("model-old.md"), "{found}");
        let ls = run(&i, &args("ls"), &log).unwrap();
        assert!(ls.contains("model-new.md") && !ls.contains("model-old.md"), "{ls}");
        for c in ["read model-old.md", "overview model-old.md", "raw model-old.md"] {
            assert_eq!(run(&i, &args(c), &log).unwrap_err(), "'model-old.md' is superseded. Read its replacement: hi-ai brain read model-new.md", "{c}");
        }
        assert!(note(&i, "model-old.md").is_err());
        // the person marks a note active again: it is back
        fs::write(d.join("model-old.md"), "---\nline: The model is subscription only\nstatus: active\n---\nx\n").unwrap();
        let mut i = i;
        i.refresh();
        assert!(i.notes.contains_key("model-old.md") && i.superseded.is_empty());
        let _ = fs::remove_dir_all(&d);
    }

    fn sup(by: &str) -> String {
        format!("---\nstatus: superseded\nsuperseded_by: {by}\n---\nold\n")
    }

    #[test]
    fn a_replacement_is_a_safe_name_of_an_active_note_followed_to_the_end_of_its_chain() {
        let d = tmp("replace");
        fs::write(d.join("new.md"), "---\nline: New\n---\nnew\n").unwrap();
        for (name, by) in [("a.md", "new.md"), ("chain1.md", "chain2.md"), ("chain2.md", "new.md")] {
            fs::write(d.join(name), sup(by)).unwrap();
        }
        let i = Index::new(d.clone());
        assert_eq!(i.replacement("a.md"), "new.md");
        assert_eq!(i.replacement("chain1.md"), "new.md", "a chain is followed to its active end");
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn no_replacement_is_named_for_an_unsafe_name_a_missing_note_itself_a_circle_a_superseded_end_or_a_long_chain() {
        let d = tmp("noreplace");
        fs::write(d.join("new.md"), "---\nline: New\n---\nnew\n").unwrap();
        let cases = [
            ("up.md", "../x.md"),
            ("abs.md", "/etc/passwd.md"),
            ("ws.md", "new .md"),
            ("ext.md", "new.txt"),
            ("missing.md", "nothing.md"),
            ("me.md", "me.md"),
            ("c1.md", "c2.md"),
            ("c2.md", "c1.md"),
            ("end1.md", "end2.md"),
            ("end2.md", "end2gone.md"),
            ("empty.md", ""),
        ];
        for (name, by) in cases {
            fs::write(d.join(name), sup(by)).unwrap();
        }
        for n in 0..10 {
            fs::write(d.join(format!("long{n}.md")), sup(&format!("long{}.md", n + 1))).unwrap();
        }
        fs::write(d.join("long10.md"), sup("new.md")).unwrap();
        let i = Index::new(d.clone());
        for (name, _) in cases {
            assert_eq!(i.replacement(name), "", "{name}");
        }
        assert_eq!(i.replacement("long0.md"), "", "more than 8 steps");
        assert_eq!(i.replacement("long5.md"), "new.md");
        let msg = run(&i, &args("read me.md"), &d.join("l.jsonl")).unwrap_err();
        assert_eq!(msg, "'me.md' is superseded and no replacement is named. Try: hi-ai brain find <words>");
        let _ = fs::remove_dir_all(&d);
    }

    /// the warning line a handoff note gets on a refresh (no vault around it, so no source or dependency checks)
    fn handoff_warning(fields: &[(&str, &str)], body: &str) -> Option<String> {
        let f: crate::notemeta::Fields = fields.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
        let checks = note_checks(Path::new("."), &f, body, &HashSet::new(), &HashSet::new());
        crate::notemeta::warning(&f, "2026-11-17", &checks)
    }

    #[test]
    fn a_complete_proven_handoff_in_date_gives_no_warning() {
        let body = "## Done\n- Built the parser, commit 9f4a21c\n\n## Open\n- Ship it\n";
        assert_eq!(handoff_warning(&[("kind", "handoff"), ("valid_until", "2099-01-01")], body), None);
    }

    #[test]
    fn a_done_line_without_proof_is_counted() {
        let fields = [("kind", "handoff"), ("valid_until", "2099-01-01")];
        let one = "## Done\n- Built it, commit 9f4a21c\n- Looks good now\n";
        assert_eq!(handoff_warning(&fields, one).unwrap(), "Warning: 1 done line without proof.");
        let two = "## Done\n- Looks good now\n- Also fine\n- Built it, commit 9f4a21c\n";
        assert_eq!(handoff_warning(&fields, two).unwrap(), "Warning: 2 done lines without proof.");
    }

    #[test]
    fn each_proof_form_counts_as_proof() {
        let fields = [("kind", "handoff"), ("valid_until", "2099-01-01")];
        for line in ["- commit 9f4a21c is in master", "- see src/brain.rs:12 for the check", "- ran `cargo test -q`, it passed"] {
            assert_eq!(handoff_warning(&fields, &format!("## Done\n{line}\n")), None, "{line}");
        }
    }

    #[test]
    fn a_handoff_without_valid_until_warns() {
        assert_eq!(handoff_warning(&[("kind", "handoff")], "## Done\n- ran `cargo test -q`\n").unwrap(), "Warning: a handoff without valid_until.");
    }

    #[test]
    fn a_handoff_is_not_a_checked_fact_so_it_never_says_not_checked_yet() {
        let w = handoff_warning(&[("kind", "handoff"), ("valid_until", "2099-01-01")], "## Done\n- nothing proven\n").unwrap();
        assert_eq!(w, "Warning: 1 done line without proof.");
        assert!(!w.contains("not checked yet") && !w.contains("old:"));
    }

    #[test]
    fn a_note_that_is_not_a_handoff_with_a_done_heading_is_unchanged() {
        let f: crate::notemeta::Fields = [("kind", "fact"), ("verified", "2026-11-10"), ("check_after", "2026-12-30")].iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
        let body = "## Done\n- nothing proven\n";
        assert!(note_checks(Path::new("."), &f, body, &HashSet::new(), &HashSet::new()).is_empty());
        assert_eq!(crate::notemeta::warning(&f, "2026-11-17", &[]), None);
    }
}
