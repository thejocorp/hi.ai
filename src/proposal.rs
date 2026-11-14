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
    use std::io::Read;
    let mut b = [0u8; 4];
    let _ = fs::File::open("/dev/urandom").and_then(|mut f| f.read_exact(&mut b));
    b.iter().map(|x| format!("{x:02x}")).collect()
}

pub fn propose(dir: &Path, root: &Path, path: &str, text: &str, why: &str, agent: &str, delete: bool) -> Result<String, String> {
    let path = md_path(root, path)?;
    if why.trim().is_empty() {
        return Err("give a reason: --why \"<reason>\"".into());
    }
    let old = current(root, &path);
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
    static N: AtomicU32 = AtomicU32::new(0);
    let ms = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis());
    // the process id and random bytes keep two processes in one millisecond apart
    let id = format!("{ms:x}{:x}{}{:02x}", std::process::id(), random8(), N.fetch_add(1, Ordering::Relaxed) % 256);
    let p = json!({"id": id, "path": path, "kind": kind, "text": if delete { "" } else { text }, "why": why.trim(), "t": now(),
        "agent": agent, "base": old.as_deref().map(hash).unwrap_or_default()});
    fs::create_dir_all(dir).map_err(|e| format!("cannot write {}: {e}", dir.display()))?;
    fs::write(dir.join(format!("{id}.json")), p.to_string()).map_err(|e| e.to_string())?;
    Ok(id)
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

fn is_stale(root: &Path, p: &Value) -> bool {
    let path = p["path"].as_str().unwrap_or("");
    current(root, path).as_deref().map(hash).unwrap_or_default() != p["base"].as_str().unwrap_or("")
}

/// Open proposals, oldest first, each with its diff against the file as it is now.
pub fn list(dir: &Path, root: &Path) -> Vec<Value> {
    let mut v: Vec<Value> = fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == "json"))
        .filter_map(|e| serde_json::from_str::<Value>(&fs::read_to_string(e.path()).ok()?).ok())
        .collect();
    v.sort_by_key(|p| p["t"].as_u64().unwrap_or(0));
    for p in &mut v {
        let old = current(root, p["path"].as_str().unwrap_or("")).map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default();
        let d: Vec<Value> = diff(&old, p["text"].as_str().unwrap_or("")).into_iter().map(|(c, l)| json!([c.to_string(), l])).collect();
        p["stale"] = json!(is_stale(root, p));
        // an agent that rewrote the note from `brain read` loses the tiers; say so before the yes
        let tiers = |t: &str| {
            let (l, o, _) = crate::brain::front_matter(t);
            l.is_some() || o.is_some()
        };
        p["drops_tiers"] = json!(p["kind"] == "change" && tiers(&old) && !tiers(p["text"].as_str().unwrap_or("")));
        p["diff"] = json!(d);
        p.as_object_mut().map(|o| o.remove("text"));
    }
    v
}

fn git(root: &Path, args: &[&str]) -> Result<String, String> {
    let o = Command::new("git").arg("-C").arg(root).args(args).output().map_err(|e| e.to_string())?;
    if o.status.success() {
        Ok(String::from_utf8_lossy(&o.stdout).trim().to_string())
    } else {
        Err(String::from_utf8_lossy(&o.stderr).trim().to_string())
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

/// Yes writes the note (and commits it when the vault is a git repo), No drops it. Either way the proposal is archived.
pub fn answer(dir: &Path, root: &Path, id: &str, yes: bool) -> Result<String, String> {
    let p = load(dir, id)?;
    if !yes {
        archive(dir, p, "rejected")?;
        return Ok("Rejected. The vault is unchanged.".into());
    }
    if is_stale(root, &p) {
        return Err("This note changed after the proposal. The yes is refused. Answer No and ask for a new proposal.".into());
    }
    let path = md_path(root, p["path"].as_str().unwrap_or(""))?;
    let file = root.join(&path);
    if p["kind"] == "delete" {
        fs::remove_file(&file).map_err(|e| e.to_string())?;
    } else {
        let tmp = file.with_file_name(format!(".proposal-{id}.tmp"));
        fs::create_dir_all(file.parent().unwrap_or(root)).map_err(|e| e.to_string())?;
        fs::write(&tmp, p["text"].as_str().unwrap_or("")).map_err(|e| e.to_string())?;
        fs::rename(&tmp, &file).map_err(|e| {
            let _ = fs::remove_file(&tmp);
            e.to_string()
        })?;
    }
    let mut outcome = "applied".to_string();
    if git(root, &["rev-parse", "--is-inside-work-tree"]).is_ok_and(|s| s == "true") {
        let msg = format!("brain: {}", p["why"].as_str().unwrap_or(""));
        let r = git(root, &["add", "--", &path]).and_then(|_| git(root, &["commit", "-m", &msg, "--", &path]));
        outcome = match r {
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
}
