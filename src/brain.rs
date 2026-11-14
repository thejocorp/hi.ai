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

/// Jo's rule (14 Nov): every deep research is kept in the vault under research/ and reaches OpenViking.
/// The note gets the vault's front matter (one line, overview); the same day and title again gets -2, -3, never an
/// overwrite. Committed when the vault is a git repo; brain-to-vm pushes it. Returns the path in the vault and
/// whether it was committed.
pub fn save_research(vault: &Path, title: &str, overview: &str, body: &str) -> Result<(String, bool), String> {
    let one = |s: &str| s.split_whitespace().collect::<Vec<_>>().join(" ");
    let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64);
    let day = crate::calls::iso(now).chars().take(10).collect::<String>();
    let words: Vec<String> = title.to_lowercase().split(|c: char| !c.is_ascii_alphanumeric()).filter(|w| !w.is_empty()).take(8).map(String::from).collect();
    let slug = if words.is_empty() { "research".to_string() } else { words.join("-") };
    let dir = vault.join("research");
    fs::create_dir_all(&dir).map_err(|e| format!("cannot make {}: {e}", dir.display()))?;
    let name = (1..1000).map(|n| if n == 1 { format!("{day}-{slug}.md") } else { format!("{day}-{slug}-{n}.md") }).find(|n| !dir.join(n).exists()).ok_or("too many notes with this name")?;
    let text = format!("---\nline: {}\noverview: |\n  {}\n---\n\n{}\n", one(title), one(overview), body.trim());
    fs::write(dir.join(&name), text).map_err(|e| format!("cannot write {name}: {e}"))?;
    let rel = format!("research/{name}");
    let git = |args: &[&str]| Command::new("git").arg("-C").arg(vault).args(args).output().is_ok_and(|o| o.status.success());
    let committed = git(&["rev-parse", "--is-inside-work-tree"]) && git(&["add", "--", &rel]) && git(&["commit", "-q", "-m", &format!("research: {}", one(title)), "--", &rel]);
    Ok((rel, committed))
}

/// save_research, then OpenViking gets the vault when it is set up; one line on what happened, and whether it was saved
pub async fn keep_research(vault: &Path, title: &str, overview: &str, body: &str) -> (bool, String) {
    let (rel, committed) = match save_research(vault, title, overview, body) {
        Ok(x) => x,
        Err(e) => return (false, format!("Not kept in the vault: {e}")),
    };
    let synced = match crate::viking::from_env() {
        Some(v) => match crate::viking::put(&v, vault, &rel).await {
            Ok(_) => ", and OpenViking has it".to_string(),
            Err(e) => format!(", but OpenViking did not take it ({e})"),
        },
        None => String::new(),
    };
    (true, format!("Kept in the vault as {rel}{}{synced}.", if committed { ", committed" } else { "" }))
}
const GUIDE: &str = "The vault is a folder of notes. Each note has three tiers: L0 one line, L1 an overview, L2 the full text.
Start with ls, then overview. Read the full file only when the overview is not enough.
  hi-ai brain ls [folder]       every note with its one line and token counts per tier
  hi-ai brain find <words>      notes whose one line or overview match, then notes whose text matches
  hi-ai brain overview <path>   the one line and the overview
  hi-ai brain read <path>       the full text
  hi-ai brain raw <path>        the file as stored, with its front matter. Start a proposal from this, so the one line and overview survive
  hi-ai brain propose <path> --why \"<reason>\"   new full text of a note on stdin; add --delete with empty stdin to remove it
  hi-ai brain sync              copy the vault into OpenViking, only notes that changed (needs HI_AI_VIKING and HI_AI_VIKING_KEY)
Paths are relative to the vault. Every use is logged. With HI_AI_VIKING set, ls, find, overview and read ask OpenViking.
Never write into the vault yourself. To add, change or delete a note, propose it. It waits for a yes on the brain page.";

#[derive(Clone, Debug)]
pub struct Note {
    pub path: String,
    pub line: String,
    pub line_derived: bool,
    pub overview: String,
    pub overview_derived: bool,
    pub body: String,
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
}

/// `---` block (LF or CRLF) with `key: value` lines; `key: |` or `>` (also with - or +) takes the indented lines below it, joined by spaces. Returns (line, overview, body).
pub(crate) fn front_matter(text: &str) -> (Option<String>, Option<String>, &str) {
    let Some(rest) = text.strip_prefix("---\n").or_else(|| text.strip_prefix("---\r\n")) else {
        return (None, None, text);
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
    let Some((block_end, end)) = end else { return (None, None, text) };
    let block = &rest[..block_end];
    let (mut line, mut overview) = (None, None);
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
        match k.trim() {
            "line" if !val.is_empty() => line = Some(val),
            "overview" if !val.is_empty() => overview = Some(val),
            _ => {}
        }
    }
    (line, overview, &rest[end..])
}

fn cut(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        return s.to_string();
    }
    let t: String = s.chars().take(max).collect();
    format!("{}...", t.trim_end())
}

pub(crate) fn parse(path: &str, text: &str, stamp: (SystemTime, u64)) -> Note {
    let (line, overview, body) = front_matter(text);
    let body = body.trim().replace("\r\n", "\n");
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
    Note {
        path: path.to_string(),
        line_derived: line.is_none(),
        line: line.or(derived_line).unwrap_or_else(|| path.to_string()),
        overview_derived: overview.is_none(),
        overview: overview.unwrap_or_else(|| cut(gathered.trim(), OVERVIEW_CHARS)),
        body,
        stamp,
    }
}

pub struct Index {
    pub root: PathBuf,
    pub notes: BTreeMap<String, Note>,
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
        let mut i = Index { root, notes: BTreeMap::new() };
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
                self.notes.insert(rel.clone(), parse(&rel, &text, stamp));
            }
        }
        self.notes.retain(|k, _| seen.contains(k));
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

    fn note(&self, path: &str) -> Result<&Note, String> {
        let p = safe(path)?;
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
pub fn find<'a>(idx: &'a Index, q: &str) -> Vec<(&'a Note, bool)> {
    let query: Vec<String> = words(q);
    let notes: Vec<&Note> = idx.notes.values().collect();
    let head: Vec<Vec<String>> = notes.iter().map(|n| words(&format!("{0} {0} {1}", n.line, n.overview))).collect();
    let body: Vec<Vec<String>> = notes.iter().map(|n| words(&n.body)).collect();
    let (hs, bs) = (score_docs(&head, &query), score_docs(&body, &query));
    let mut hits: Vec<(f64, f64, &Note)> = notes.iter().enumerate().filter(|(i, _)| hs[*i] > 0.0 || bs[*i] > 0.0).map(|(i, n)| (hs[i], bs[i], *n)).collect();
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
            Ok(format!("{}\nL0: {}\nL1: {}\n(full text: {} tokens, hi-ai brain read {})\n", n.path, n.line, n.overview, thousands(n.t2()), n.path))
        }
        "read" => {
            let n = idx.note(&arg)?;
            log(logfile, "read", &n.path, "L2");
            Ok(format!("{}\n", n.body))
        }
        "raw" => {
            let n = idx.note(&arg)?;
            log(logfile, "raw", &n.path, "L2");
            fs::read_to_string(idx.root.join(&n.path)).map_err(|e| e.to_string())
        }
        "find" if !arg.is_empty() => {
            let hits = find(idx, &arg);
            log(logfile, "find", &arg, "L0+L1");
            if hits.is_empty() {
                return Ok("no note matches\n".into());
            }
            Ok(hits.iter().take(8).map(|(n, head)| format!("{}  {}  [{}]\n", n.path, n.line, if *head { "line or overview" } else { "text only" })).collect())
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
    let (mut path, mut why, mut delete) = (None, String::new(), false);
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--why" => why = it.next().cloned().unwrap_or_default(),
            "--delete" => delete = true,
            _ => path = Some(a.clone()),
        }
    }
    let mut text = String::new();
    let r = path.ok_or_else(|| "usage: hi-ai brain propose <path> --why \"<reason>\" [--delete]  (new text on stdin)".to_string()).and_then(|p| {
        std::io::Read::read_to_string(&mut std::io::stdin(), &mut text).map_err(|e| e.to_string())?;
        let agent = std::env::var("HI_AI_AGENT_NAME").unwrap_or_default();
        crate::proposal::propose(&crate::proposal::dir(), &vault_path(), &p, &text, &why, &agent, delete)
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

static INDEX: Mutex<Option<Index>> = Mutex::new(None);

fn git(root: &Path, args: &[&str]) -> Option<String> {
    let o = Command::new("git").arg("-C").arg(root).args(args).output().ok()?;
    o.status.success().then(|| String::from_utf8_lossy(&o.stdout).trim().to_string())
}

pub fn state() -> Value {
    let root = vault_path();
    let mut g = INDEX.lock().unwrap_or_else(|e| e.into_inner());
    if g.as_ref().is_none_or(|i| i.root != root) {
        *g = Some(Index::new(root.clone()));
    }
    let idx = g.as_mut().unwrap();
    idx.refresh();
    let is_git = git(&root, &["rev-parse", "--is-inside-work-tree"]).is_some_and(|s| s == "true");
    let commit = if is_git { git(&root, &["log", "-1", "--format=%h %s (%cr)"]) } else { None };
    let notes: Vec<Value> = idx.notes.values().map(|n| json!({"path": n.path, "line": n.line, "t0": n.t0(), "t1": n.t1(), "t2": n.t2(), "derived": n.line_derived || n.overview_derived})).collect();
    let (short, full) = idx.notes.values().fold((0, 0), |(s, f), n| (s + n.t0() + n.t1(), f + n.t2()));
    let reads: Vec<Value> = fs::read_to_string(log_path()).unwrap_or_default().lines().rev().take(15).filter_map(|l| serde_json::from_str(l).ok()).collect();
    json!({"backend": {"name": "local vault"}, "vault": root, "exists": root.is_dir(), "git": is_git, "commit": commit, "notes": notes, "short": short, "full": full, "reads": reads, "proposals": crate::proposal::list(&crate::proposal::dir(), &root)})
}

/// One note's levels for the Brain page, without writing to the agent reads log; refuses paths outside the vault.
pub fn note(idx: &Index, path: &str) -> Result<Value, String> {
    let n = idx.note(path)?;
    Ok(json!({"line": n.line, "overview": n.overview, "body": n.body}))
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
    fn research_is_kept_in_the_vault_with_its_front_matter_never_over_another() {
        let v = crate::agent::tests::tmp("keep-research");
        let git = |a: &[&str]| assert!(Command::new("git").arg("-C").arg(&v).args(a).output().unwrap().status.success(), "{a:?}");
        git(&["init", "-q"]);
        git(&["-c", "user.name=t", "-c", "user.email=t@example.invalid", "commit", "-q", "--allow-empty", "-m", "start"]);
        let (a, _) = save_research(&v, "Is: CPU dictation good enough?", "Checked by hi.ai.\nTwo lines.", "# Body\n\nText.").unwrap();
        let (b, _) = save_research(&v, "Is: CPU dictation good enough?", "Again.", "Other.").unwrap();
        assert!(a.starts_with("research/") && a.ends_with("-is-cpu-dictation-good-enough.md"), "{a}");
        assert_eq!(b, a.replace(".md", "-2.md"));
        let text = fs::read_to_string(v.join(&a)).unwrap();
        let (line, overview, body) = front_matter(&text);
        assert_eq!((line.as_deref(), overview.as_deref()), (Some("Is: CPU dictation good enough?"), Some("Checked by hi.ai. Two lines.")));
        assert!(body.contains("# Body"));
        let _ = fs::remove_dir_all(&v);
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
        assert_eq!(note(&i, "a.md").unwrap(), json!({"line": "One", "overview": "Two", "body": "Three"}));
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
}
