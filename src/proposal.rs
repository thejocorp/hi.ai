//! Proposals: an agent's change to the vault waits here until a person says yes. The vault is never written before that.

use crate::{agent::state_dir, brain::safe};
use serde_json::{json, Value};
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
    sync::atomic::{AtomicU32, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};

const DIFF_CAP: usize = 2000;

pub fn dir() -> PathBuf {
    state_dir().join("proposals")
}

/// shortcut: FNV-1a detects a changed file, it is not a defence against a forged one; a real hash when proposals cross a trust boundary
pub(crate) fn hash(bytes: &[u8]) -> String {
    let h = bytes.iter().fold(0xcbf29ce484222325u64, |h, b| (h ^ *b as u64).wrapping_mul(0x100000001b3));
    format!("{h:016x}")
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// A proposal path: safe, a .md file, no hidden folder (the index skips them and .git must stay out).
fn md_path(root: &Path, path: &str) -> Result<String, String> {
    let p = safe(path)?;
    if !p.ends_with(".md") || p.split('/').any(|c| c.is_empty() || c.starts_with('.')) {
        return Err(format!("refused: '{path}' is not a Markdown note. Propose a .md file inside the vault."));
    }
    inside(root, &p)?;
    Ok(p)
}

/// A symlinked folder (or note) must not lead out of the vault: the nearest part of the path that exists, with links resolved, stays under the vault's real path.
fn inside(root: &Path, path: &str) -> Result<(), String> {
    let refuse = || format!("refused: '{path}' leads outside the vault through a link.");
    let real_root = root.canonicalize().map_err(|e| format!("cannot read the vault: {e}"))?;
    let mut p = root.join(path);
    // a dangling link still counts as existing, and then fails to resolve
    while p.symlink_metadata().is_err() {
        if !p.pop() {
            return Err(refuse());
        }
    }
    let real = p.canonicalize().map_err(|_| refuse())?;
    if real.starts_with(&real_root) {
        Ok(())
    } else {
        Err(refuse())
    }
}

fn current(root: &Path, path: &str) -> Option<Vec<u8>> {
    inside(root, path).ok()?;
    fs::read(root.join(path)).ok()
}

/// 4 random bytes from the system, as 8 hex characters
fn random8() -> String {
    let mut b = [0u8; 4];
    let _ = crate::board::random(&mut b);
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/// How a proposal is stamped: with verified = the day of the yes and check_after from the kind.
#[derive(PartialEq, Clone, Copy)]
enum Stamp {
    /// only when the proposal sets or changes the note's kind: an edit alone does not make a note checked
    WhenKindChanges,
    /// the proposer says the note was checked again
    Checked,
}

/// A proposal for a note. An edit leaves the dates alone; setting or changing the kind stamps them.
pub fn propose(dir: &Path, root: &Path, path: &str, text: &str, why: &str, agent: &str, delete: bool) -> Result<String, String> {
    queue(dir, root, path, text, (why, agent), delete, Stamp::WhenKindChanges)
}

/// A proposal that says the note was checked again: the dates are stamped at the yes.
pub fn propose_checked(dir: &Path, root: &Path, path: &str, text: &str, why: &str, agent: &str, delete: bool) -> Result<String, String> {
    queue(dir, root, path, text, (why, agent), delete, Stamp::Checked)
}

fn kind_in(text: &str) -> Option<&'static str> {
    crate::notemeta::kind_of(&crate::brain::front_matter_fields(text).0)
}

/// ONE proposal that changes several notes with one yes (the fields for old notes). Never stamped: the texts are written as shown.
pub fn propose_batch(dir: &Path, root: &Path, items: &[(String, String)], why: &str, agent: &str) -> Result<String, String> {
    if items.is_empty() || why.trim().is_empty() {
        return Err("a batch needs notes and a reason".into());
    }
    let mut v = vec![];
    for (path, text) in items {
        let path = md_path(root, path)?;
        let base = current(root, &path).as_deref().map(hash).unwrap_or_default();
        v.push(json!({"path": path, "text": text, "base": base}));
    }
    store(dir, json!({"path": "", "kind": "batch", "items": v, "why": why.trim(), "agent": agent, "stamp": false, "base": ""}))
}

/// writes the proposal file under a new id
fn store(dir: &Path, mut p: Value) -> Result<String, String> {
    static N: AtomicU32 = AtomicU32::new(0);
    let ms = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis());
    // the process id and random bytes keep two processes in one millisecond apart
    let id = format!("{ms:x}{:x}{}{:02x}", std::process::id(), random8(), N.fetch_add(1, Ordering::Relaxed) % 256);
    p["id"] = json!(id);
    p["t"] = json!(now());
    fs::create_dir_all(dir).map_err(|e| format!("cannot write {}: {e}", dir.display()))?;
    fs::write(dir.join(format!("{id}.json")), p.to_string()).map_err(|e| e.to_string())?;
    Ok(id)
}

fn queue(dir: &Path, root: &Path, path: &str, text: &str, (why, agent): (&str, &str), delete: bool, how: Stamp) -> Result<String, String> {
    let path = md_path(root, path)?;
    if why.trim().is_empty() {
        return Err("give a reason: --why \"<reason>\"".into());
    }
    let old = current(root, &path);
    let stamp = !delete
        && match how {
            Stamp::Checked => true,
            Stamp::WhenKindChanges => kind_in(text).is_some() && kind_in(text) != old.as_deref().and_then(|o| kind_in(&String::from_utf8_lossy(o))),
        };
    let text = &if stamp { crate::notemeta::stamp(text, &crate::notemeta::today()) } else { text.to_string() };
    let kind = match (&old, delete) {
        (None, true) => return Err(format!("no note '{path}' to delete")),
        (Some(_), true) => "delete",
        (None, false) => "new",
        (Some(o), false) if o == text.as_bytes() => return Err(format!("'{path}' already has this text")),
        (Some(_), false) => "change",
    };
    if kind != "delete" && text.trim().is_empty() {
        return Err("empty text. To propose a delete, add --delete.".into());
    }
    store(
        dir,
        json!({"path": path, "kind": kind, "text": if delete { "" } else { text }, "why": why.trim(),
        "agent": agent, "stamp": stamp, "checked": !delete && how == Stamp::Checked, "base": old.as_deref().map(hash).unwrap_or_default()}),
    )
}

/// Line diff by longest common subsequence: (' ' | '+' | '-', line).
// shortcut: O(n*m) memory, so past DIFF_CAP lines a side the diff is all removed then all added; Myers when notes get that long
pub fn diff(old: &str, new: &str) -> Vec<(char, String)> {
    let (a, b): (Vec<&str>, Vec<&str>) = (old.lines().collect(), new.lines().collect());
    if a.len() > DIFF_CAP || b.len() > DIFF_CAP {
        return a.iter().map(|l| ('-', l.to_string())).chain(b.iter().map(|l| ('+', l.to_string()))).collect();
    }
    let (n, m) = (a.len(), b.len());
    let mut t = vec![vec![0u32; m + 1]; n + 1];
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            t[i][j] = if a[i] == b[j] { t[i + 1][j + 1] + 1 } else { t[i + 1][j].max(t[i][j + 1]) };
        }
    }
    let (mut i, mut j, mut out) = (0, 0, vec![]);
    while i < n || j < m {
        if i < n && j < m && a[i] == b[j] {
            out.push((' ', a[i].to_string()));
            i += 1;
            j += 1;
        } else if i < n && (j == m || t[i + 1][j] >= t[i][j + 1]) {
            out.push(('-', a[i].to_string()));
            i += 1;
        } else {
            out.push(('+', b[j].to_string()));
            j += 1;
        }
    }
    out
}

fn load(dir: &Path, id: &str) -> Result<Value, String> {
    if id.is_empty() || !id.chars().all(|c| c.is_ascii_alphanumeric()) {
        return Err("unknown proposal".into());
    }
    let s = fs::read_to_string(dir.join(format!("{id}.json"))).map_err(|_| "unknown proposal. It may be answered already.".to_string())?;
    serde_json::from_str(&s).map_err(|e| e.to_string())
}

/// the notes a proposal covers: (path, text as it will be written, hash of the file it was made from)
fn parts(p: &Value) -> Vec<(String, String, String)> {
    let s = |v: &Value| v.as_str().unwrap_or("").to_string();
    if p["kind"] == "batch" {
        p["items"].as_array().into_iter().flatten().map(|i| (s(&i["path"]), s(&i["text"]), s(&i["base"]))).collect()
    } else {
        vec![(s(&p["path"]), s(&p["text"]), s(&p["base"]))]
    }
}

fn is_stale(root: &Path, p: &Value) -> bool {
    parts(p).iter().any(|(path, _, base)| current(root, path).as_deref().map(hash).unwrap_or_default() != *base)
}

/// The text of a note as it will be written at the yes: with the dates of that day when the proposal stamps them
fn as_written(p: &Value, text: &str) -> String {
    if p["stamp"] == true {
        crate::notemeta::stamp(text, &crate::notemeta::today())
    } else {
        text.to_string()
    }
}

/// Open proposals, oldest first, each with its diff against the files as they are now, shown as they will be written.
pub fn list(dir: &Path, root: &Path) -> Vec<Value> {
    let mut v: Vec<Value> = fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == "json"))
        .filter_map(|e| serde_json::from_str::<Value>(&fs::read_to_string(e.path()).ok()?).ok())
        .collect();
    v.sort_by_key(|p| p["t"].as_u64().unwrap_or(0));
    // an agent that rewrote the note from `brain read` loses the tiers; say so before the yes
    let tiers = |t: &str| {
        let (l, o, _) = crate::brain::front_matter(t);
        l.is_some() || o.is_some()
    };
    for p in &mut v {
        let (mut d, mut drops) = (vec![], false);
        let many = p["kind"] == "batch";
        for (path, text, _) in parts(p) {
            let old = current(root, &path).map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default();
            let new = as_written(p, &text);
            if many {
                d.push(json!([" ", format!("== {path}")]));
            }
            d.extend(diff(&old, &new).into_iter().filter(|(c, _)| !many || *c != ' ').map(|(c, l)| json!([c.to_string(), l])));
            drops |= p["kind"] == "change" && tiers(&old) && !tiers(&new);
        }
        p["stale"] = json!(is_stale(root, p));
        p["drops_tiers"] = json!(drops);
        p["count"] = json!(parts(p).len());
        p["diff"] = json!(d);
        if let Some(o) = p.as_object_mut() {
            o.remove("text");
            o.remove("items");
        }
    }
    v
}

pub(crate) fn git(root: &Path, args: &[&str]) -> Result<String, String> {
    let mut c = Command::new("git");
    c.arg("-C").arg(root).args(args);
    // a git that hangs is ended after a minute
    match crate::notemeta::run_limited(&mut c, 60) {
        Some((true, out, _)) => Ok(out.trim().to_string()),
        Some((false, _, err)) => Err(err.trim().to_string()),
        None => Err("git did not answer in time".into()),
    }
}

fn archive(dir: &Path, mut p: Value, outcome: &str) -> Result<(), String> {
    let id = p["id"].as_str().unwrap_or("").to_string();
    p["outcome"] = json!(outcome);
    p["answered"] = json!(now());
    fs::create_dir_all(dir.join("done")).map_err(|e| e.to_string())?;
    fs::write(dir.join("done").join(format!("{id}.json")), p.to_string()).map_err(|e| e.to_string())?;
    fs::remove_file(dir.join(format!("{id}.json"))).map_err(|e| e.to_string())
}

/// Yes writes the notes (and commits them when the vault is a git repo, as one commit), No drops the proposal. Either way it is archived.
pub fn answer(dir: &Path, root: &Path, id: &str, yes: bool) -> Result<String, String> {
    let p = load(dir, id)?;
    if !yes {
        archive(dir, p, "rejected")?;
        return Ok("Rejected. The vault is unchanged.".into());
    }
    if is_stale(root, &p) {
        return Err("This note changed after the proposal. The yes is refused. Answer No and ask for a new proposal.".into());
    }
    let mut paths = vec![];
    for (path, text, _) in parts(&p) {
        let path = md_path(root, &path)?;
        let file = root.join(&path);
        if p["kind"] == "delete" {
            fs::remove_file(&file).map_err(|e| e.to_string())?;
        } else {
            let tmp = file.with_file_name(format!(".proposal-{id}.tmp"));
            fs::create_dir_all(file.parent().unwrap_or(root)).map_err(|e| e.to_string())?;
            fs::write(&tmp, as_written(&p, &text)).map_err(|e| e.to_string())?;
            fs::rename(&tmp, &file).map_err(|e| {
                let _ = fs::remove_file(&tmp);
                e.to_string()
            })?;
        }
        paths.push(path);
    }
    let mut outcome = "applied".to_string();
    if git(root, &["rev-parse", "--is-inside-work-tree"]).is_ok_and(|s| s == "true") {
        let msg = format!("brain: {}", p["why"].as_str().unwrap_or(""));
        let mut add = vec!["add", "--"];
        add.extend(paths.iter().map(String::as_str));
        let mut commit = vec!["commit", "-m", &msg, "--"];
        commit.extend(paths.iter().map(String::as_str));
        outcome = match git(root, &add).and_then(|_| git(root, &commit)) {
            Ok(_) => "applied and committed".into(),
            Err(e) => format!("applied, not committed: {e}"),
        };
    }
    archive(dir, p, &outcome)?;
    Ok(format!("Done: {outcome}."))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(root: &Path, args: &[&str]) -> String {
        git(root, args).unwrap()
    }

    /// (state dir, vault) with two notes and one commit
    fn setup(tag: &str) -> (PathBuf, PathBuf) {
        let base = std::env::temp_dir().join(format!("hiai-prop-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let root = base.join("vault");
        fs::create_dir_all(root.join("ops")).unwrap();
        fs::write(root.join("ops/backup.md"), "# Backup\n\nRuns nightly.\nKept 7 days.\n").unwrap();
        fs::write(root.join("other.md"), "# Other\n").unwrap();
        run(&root, &["init", "-q"]);
        run(&root, &["config", "core.autocrlf", "false"]);
        run(&root, &["config", "user.name", "Tester"]);
        run(&root, &["config", "user.email", "t@example.com"]);
        run(&root, &["add", "."]);
        run(&root, &["commit", "-q", "-m", "start"]);
        (base.join("state"), root)
    }

    fn snap(root: &Path) -> (String, String) {
        (run(root, &["rev-parse", "HEAD"]), run(root, &["status", "--porcelain"]))
    }

    #[cfg(unix)]
    #[test]
    fn a_symlinked_folder_cannot_lead_out_of_the_vault() {
        let (st, root) = setup("link");
        let outside = root.parent().unwrap().join("outside");
        fs::create_dir_all(&outside).unwrap();
        fs::write(outside.join("secret.md"), "private\n").unwrap();
        std::os::unix::fs::symlink(&outside, root.join("link")).unwrap();
        // read and propose both refuse
        assert!(propose(&st, &root, "link/secret.md", "x\n", "why", "coder", false).unwrap_err().contains("outside the vault"));
        assert!(propose(&st, &root, "link/new.md", "x\n", "why", "coder", false).is_err());
        // a folder that turns into a link after the proposal: the yes writes nothing outside
        let id = propose(&st, &root, "later/new.md", "x\n", "why", "coder", false).unwrap();
        std::os::unix::fs::symlink(&outside, root.join("later")).unwrap();
        assert!(answer(&st, &root, &id, true).is_err());
        assert!(!outside.join("new.md").exists());
        assert_eq!(fs::read_to_string(outside.join("secret.md")).unwrap(), "private\n");
    }

    #[test]
    fn quick_proposals_get_different_ids_that_carry_the_process() {
        let (st, root) = setup("ids");
        let a = propose(&st, &root, "n1.md", "a\n", "why", "coder", false).unwrap();
        let b = propose(&st, &root, "n2.md", "b\n", "why", "coder", false).unwrap();
        assert_ne!(a, b);
        assert!(a.contains(&format!("{:x}", std::process::id())) && a.chars().all(|c| c.is_ascii_alphanumeric()));
    }

    const NEW: &str = "# Backup\n\nRuns hourly.\nKept 7 days.\n";

    #[test]
    fn a_proposal_leaves_the_vault_alone() {
        let (st, root) = setup("a");
        let before = fs::read(root.join("ops/backup.md")).unwrap();
        let s = snap(&root);
        let id = propose(&st, &root, "ops/backup.md", NEW, "hourly now", "coder", false).unwrap();
        assert_eq!(fs::read(root.join("ops/backup.md")).unwrap(), before);
        assert_eq!(snap(&root), s);
        assert_eq!(s.1, "");
        let l = list(&st, &root);
        assert_eq!((l.len(), l[0]["id"].as_str().unwrap(), l[0]["kind"].as_str().unwrap(), l[0]["agent"].as_str().unwrap()), (1, id.as_str(), "change", "coder"));
        assert_eq!(l[0]["stale"], false);
    }

    #[test]
    fn yes_writes_one_commit_with_only_that_path() {
        let (st, root) = setup("b");
        fs::write(root.join("other.md"), "# Other\nstaged edit\n").unwrap();
        run(&root, &["add", "other.md"]);
        let id = propose(&st, &root, "ops/backup.md", NEW, "hourly now", "", false).unwrap();
        let n = run(&root, &["rev-list", "--count", "HEAD"]);
        answer(&st, &root, &id, true).unwrap();
        assert_eq!(fs::read_to_string(root.join("ops/backup.md")).unwrap(), NEW);
        assert_eq!(run(&root, &["rev-list", "--count", "HEAD"]).parse::<u32>().unwrap(), n.parse::<u32>().unwrap() + 1);
        assert_eq!(run(&root, &["show", "--name-only", "--format=%s%n%b", "HEAD"]).trim(), "brain: hourly now\n\n\nops/backup.md");
        assert_eq!(run(&root, &["status", "--porcelain"]), "M  other.md");
        assert!(list(&st, &root).is_empty());
        assert!(st.join("done").join(format!("{id}.json")).exists());
        assert!(!fs::read_dir(root.join("ops")).unwrap().any(|e| e.unwrap().file_name().to_string_lossy().contains("tmp")));
    }

    #[test]
    fn a_change_that_drops_the_tiers_is_flagged() {
        let (st, root) = setup("t");
        fs::write(root.join("ops/backup.md"), "---\nline: Backups run nightly.\n---\n# Backup\n\nRuns nightly.\n").unwrap();
        propose(&st, &root, "ops/backup.md", NEW, "plain text", "", false).unwrap();
        propose(&st, &root, "ops/backup.md", "---\nline: Backups run hourly.\n---\n# Backup\n\nRuns hourly.\n", "kept", "", false).unwrap();
        let l = list(&st, &root);
        let flag = |why: &str| l.iter().find(|p| p["why"] == why).unwrap()["drops_tiers"].clone();
        assert_eq!((flag("plain text"), flag("kept")), (json!(true), json!(false)));
    }

    #[test]
    fn no_leaves_the_vault_unchanged() {
        let (st, root) = setup("c");
        let s = snap(&root);
        let id = propose(&st, &root, "new/idea.md", "# Idea\n", "a new note", "", false).unwrap();
        answer(&st, &root, &id, false).unwrap();
        assert_eq!(snap(&root), s);
        assert!(!root.join("new").exists());
        assert!(list(&st, &root).is_empty());
        assert_eq!(serde_json::from_str::<Value>(&fs::read_to_string(st.join("done").join(format!("{id}.json"))).unwrap()).unwrap()["outcome"], "rejected");
    }

    #[test]
    fn a_changed_file_makes_yes_refuse() {
        let (st, root) = setup("d");
        let id = propose(&st, &root, "ops/backup.md", NEW, "hourly now", "", false).unwrap();
        fs::write(root.join("ops/backup.md"), "# Backup\n\nSomeone else edited.\n").unwrap();
        assert_eq!(list(&st, &root)[0]["stale"], true);
        let s = snap(&root);
        assert!(answer(&st, &root, &id, true).unwrap_err().contains("changed after"));
        assert_eq!(snap(&root), s);
        assert_eq!(list(&st, &root).len(), 1);
    }

    #[test]
    fn a_delete_proposal() {
        let (st, root) = setup("e");
        assert!(propose(&st, &root, "nope.md", "", "x", "", true).is_err());
        let id = propose(&st, &root, "other.md", "", "obsolete", "", true).unwrap();
        assert!(root.join("other.md").exists());
        assert_eq!(list(&st, &root)[0]["kind"], "delete");
        answer(&st, &root, &id, true).unwrap();
        assert!(!root.join("other.md").exists());
        assert_eq!(run(&root, &["show", "--name-status", "--format=", "HEAD"]), "D\tother.md");
    }

    #[test]
    fn bad_paths_are_refused() {
        let (st, root) = setup("f");
        for bad in ["../x.md", "/etc/x.md", "a/../../x.md", "notes.txt", "ops", ".git/x.md", ".hidden/x.md"] {
            assert!(propose(&st, &root, bad, "text", "why", "", false).is_err(), "{bad}");
        }
        assert!(!st.exists());
        assert!(answer(&st, &root, "../../etc", true).is_err());
    }

    #[test]
    fn the_diff_marks_the_right_lines() {
        let d = diff("a\nb\nc\n", "a\nx\nc\nd\n");
        let s: String = d.iter().map(|(c, l)| format!("{c}{l};")).collect();
        assert_eq!(s, " a;-b;+x; c;+d;");
        assert_eq!(diff("", "n\n"), vec![('+', "n".to_string())]);
    }

    const FACT: &str = "---\nline: A fact.\nkind: fact\n---\n\n# Fact\n";

    #[test]
    fn a_new_note_with_a_kind_is_stamped_and_the_proposal_shows_the_dates_of_the_day_of_the_yes() {
        let (st, root) = setup("stamp");
        let before = snap(&root);
        let id = propose(&st, &root, "fact.md", FACT, "a fact", "coder", false).unwrap();
        assert_eq!(snap(&root), before, "the vault is unchanged until a yes");
        let shown = list(&st, &root).remove(0);
        assert_eq!(shown["stamp"], true);
        let plus: String = shown["diff"].as_array().unwrap().iter().filter(|d| d[0] == "+").map(|d| format!("{}\n", d[1].as_str().unwrap())).collect();
        let today = crate::notemeta::today();
        assert!(plus.contains(&format!("verified: {today}")) && plus.contains(&format!("check_after: {}", crate::notemeta::add_days(&today, 14).unwrap())), "{plus}");
        // the stored text was made on an older day: the page and the file both get the day of the yes
        let f = st.join(format!("{id}.json"));
        let mut p: Value = serde_json::from_str(&fs::read_to_string(&f).unwrap()).unwrap();
        p["text"] = json!(crate::notemeta::stamp(FACT, "2020-01-01"));
        fs::write(&f, p.to_string()).unwrap();
        assert!(list(&st, &root)[0]["diff"].to_string().contains(&format!("verified: {today}")));
        answer(&st, &root, &id, true).unwrap();
        let written = fs::read_to_string(root.join("fact.md")).unwrap();
        assert!(written.contains(&format!("verified: {today}")) && !written.contains("2020-01-01"), "{written}");
    }

    #[test]
    fn fixing_a_typo_in_a_stale_fact_does_not_make_it_checked() {
        let (st, root) = setup("typo");
        let old = "---\nline: A fact.\nkind: fact\nverified: 2026-01-01\ncheck_after: 2026-01-15\n---\nThe modle is closed.\n";
        fs::write(root.join("fact.md"), old).unwrap();
        run(&root, &["add", "."]);
        run(&root, &["commit", "-q", "-m", "fact"]);
        let id = propose(&st, &root, "fact.md", &old.replace("modle", "model"), "typo", "coder", false).unwrap();
        assert_eq!((list(&st, &root)[0]["stamp"].clone(), list(&st, &root)[0]["checked"].clone()), (json!(false), json!(false)));
        answer(&st, &root, &id, true).unwrap();
        let n = crate::brain::parse("fact.md", &fs::read_to_string(root.join("fact.md")).unwrap(), (UNIX_EPOCH, 1));
        assert_eq!(n.meta["verified"], "2026-01-01");
        assert!(n.warning().unwrap().starts_with("Warning: old: checked 2026-01-01"), "{:?}", n.warning());
        // the same edit that says the note was checked again does stamp
        let id = propose_checked(&st, &root, "fact.md", &old.replace("modle", "model").replace("closed", "open"), "checked", "coder", false).unwrap();
        assert_eq!(list(&st, &root)[0]["checked"], true, "the page is told this is the proposer's claim");
        answer(&st, &root, &id, true).unwrap();
        let n = crate::brain::parse("fact.md", &fs::read_to_string(root.join("fact.md")).unwrap(), (UNIX_EPOCH, 1));
        assert_eq!(n.meta["verified"], crate::notemeta::today());
        // and changing the kind stamps too
        let id = propose(&st, &root, "fact.md", &fs::read_to_string(root.join("fact.md")).unwrap().replace("kind: fact", "kind: decision"), "kind", "coder", false).unwrap();
        let shown = list(&st, &root).into_iter().find(|p| p["id"] == id.as_str()).unwrap();
        assert_eq!((shown["stamp"].clone(), shown["checked"].clone()), (json!(true), json!(false)), "a kind change stamps but claims nothing");
    }

    #[test]
    fn a_note_without_a_kind_is_written_as_proposed() {
        let (st, root) = setup("nokind");
        let id = propose(&st, &root, "plain.md", "# Plain\n", "plain", "coder", false).unwrap();
        answer(&st, &root, &id, true).unwrap();
        assert_eq!(fs::read_to_string(root.join("plain.md")).unwrap(), "# Plain\n");
    }

    #[test]
    fn one_batch_proposal_changes_many_notes_with_one_yes_and_one_commit() {
        let (st, root) = setup("batch");
        let items = vec![("ops/backup.md".to_string(), "---\nkind: observation\n---\n# Backup\n".to_string()), ("other.md".to_string(), "---\nkind: observation\n---\n# Other\n".to_string())];
        let before = snap(&root);
        let id = propose_batch(&st, &root, &items, "fields", "hi.ai").unwrap();
        assert_eq!(snap(&root), before);
        let l = list(&st, &root);
        assert_eq!((l.len(), l[0]["count"].clone(), l[0]["kind"].clone()), (1, json!(2), json!("batch")));
        // a change to one of the notes after the proposal makes the yes refuse
        fs::write(root.join("other.md"), "# Other changed\n").unwrap();
        assert!(answer(&st, &root, &id, true).is_err());
        fs::write(root.join("other.md"), "# Other\n").unwrap();
        answer(&st, &root, &id, true).unwrap();
        assert!(fs::read_to_string(root.join("other.md")).unwrap().contains("kind: observation"));
        assert_eq!(run(&root, &["rev-list", "--count", "HEAD"]), "2", "one commit for both notes");
    }
}
