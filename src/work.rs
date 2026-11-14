//! Git for the board (step S13): a worktree per card, the diff against its base, the merge.
//! Every call is `git` with an argument list, never a shell line, so a task or branch name cannot inject anything.

use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};

// shortcut: the page gets the first 200 KB of the diff only; a paged or per-file diff when someone reviews bigger changes
pub const DIFF_CAP: usize = 200_000;

pub fn git(dir: &Path, args: &[&str]) -> Result<String, String> {
    let o = Command::new("git").arg("-C").arg(dir).args(args).env("GIT_TERMINAL_PROMPT", "0").output().map_err(|e| format!("git could not start: {e}"))?;
    let (out, err) = (String::from_utf8_lossy(&o.stdout).into_owned(), String::from_utf8_lossy(&o.stderr).trim().to_string());
    if o.status.success() {
        Ok(out)
    } else {
        Err(if err.is_empty() { out.trim().to_string() } else { err })
    }
}

#[derive(Clone, Debug)]
pub struct Tree {
    pub repo: String,
    pub base: String,
    pub branch: String,
    pub path: String,
    /// where the agent starts: the worktree, plus the sub folder the card named
    pub cwd: String,
}

/// None when the folder is not inside a git repo. The worktree sits inside the repo folder, so an agent
/// that already trusts the repo trusts it too (tested with Claude Code 2.1); `.git/info/exclude` keeps it out of `git status`.
pub fn make_tree(folder: &str, id: &str) -> Result<Option<Tree>, String> {
    let dir = Path::new(folder);
    let Ok(top) = git(dir, &["rev-parse", "--show-toplevel"]) else { return Ok(None) };
    let repo = top.trim().to_string();
    let prefix = git(dir, &["rev-parse", "--show-prefix"])?.trim().to_string();
    let base = git(dir, &["rev-parse", "HEAD"]).map_err(|_| "This folder is a git repo with no commit yet. Make a first commit, then start the card.".to_string())?.trim().to_string();
    let exclude = git(dir, &["rev-parse", "--path-format=absolute", "--git-path", "info/exclude"])?;
    let exclude = PathBuf::from(exclude.trim());
    let old = fs::read_to_string(&exclude).unwrap_or_default();
    if !old.lines().any(|l| l == "/.hi-ai/") {
        if let Some(d) = exclude.parent() {
            let _ = fs::create_dir_all(d);
        }
        let sep = if old.is_empty() || old.ends_with('\n') { "" } else { "\n" };
        fs::write(&exclude, format!("{old}{sep}/.hi-ai/\n")).map_err(|e| format!("cannot write {}: {e}", exclude.display()))?;
    }
    let branch = format!("hi-ai/{id}");
    let path = Path::new(&repo).join(".hi-ai/worktrees").join(id).display().to_string();
    git(Path::new(&repo), &["worktree", "add", "-b", &branch, &path, &base])?;
    let cwd = in_tree(&path, &prefix);
    Ok(Some(Tree { repo, base, branch, path, cwd }))
}

fn in_tree(path: &str, prefix: &str) -> String {
    if prefix.is_empty() {
        path.into()
    } else {
        Path::new(path).join(prefix).display().to_string()
    }
}

/// the card's own folder inside its existing worktree (for Run again)
pub fn cwd_in(path: &str, folder: Option<&str>) -> String {
    let prefix = folder.and_then(|f| git(Path::new(f), &["rev-parse", "--show-prefix"]).ok()).unwrap_or_default();
    in_tree(path, prefix.trim())
}

fn subject(task: &str) -> String {
    let line: String = task.lines().next().unwrap_or("").trim().chars().take(72).collect();
    format!("hi.ai: {line}")
}

/// commits whatever the agent left, with the person's own git identity; returns the branch tip
pub fn commit_all(path: &str, task: &str) -> Result<String, String> {
    let p = Path::new(path);
    // the agent's local permission file is not work
    git(p, &["add", "-A", "--", ".", ":(exclude).claude/settings.local.json"])?;
    if !git(p, &["status", "--porcelain", "--untracked-files=no"])?.trim().is_empty() {
        git(p, &["commit", "-q", "-m", &subject(task)])?;
    }
    Ok(git(p, &["rev-parse", "HEAD"])?.trim().to_string())
}

pub struct Change {
    pub path: String,
    /// None for a binary file
    pub add: Option<u64>,
    pub del: Option<u64>,
}

pub struct Diff {
    pub files: Vec<Change>,
    pub text: String,
    pub truncated: bool,
}

pub fn diff(repo: &str, base: &str, branch: &str) -> Result<Diff, String> {
    let r = Path::new(repo);
    let range = format!("{base}..{branch}");
    let files = git(r, &["-c", "core.quotepath=false", "diff", "--numstat", "--no-ext-diff", &range])?
        .lines()
        .filter_map(|l| {
            let mut p = l.splitn(3, '\t');
            let (a, d, path) = (p.next()?, p.next()?, p.next()?);
            Some(Change { path: path.into(), add: a.parse().ok(), del: d.parse().ok() })
        })
        .collect();
    let mut text = git(r, &["-c", "core.quotepath=false", "diff", "--no-color", "--no-ext-diff", &range])?;
    let truncated = cap(&mut text);
    Ok(Diff { files, text, truncated })
}

/// cuts a diff to DIFF_CAP on a character boundary; true when it was cut
fn cap(text: &mut String) -> bool {
    if text.len() <= DIFF_CAP {
        return false;
    }
    let mut n = DIFF_CAP;
    while !text.is_char_boundary(n) {
        n -= 1;
    }
    text.truncate(n);
    true
}

/// the changes in a folder that are not committed yet
/// shortcut: new files nobody added with git add are not in it; add them to the index first to have them reviewed
pub fn diff_head(dir: &str) -> Result<String, String> {
    let mut text = git(Path::new(dir), &["-c", "core.quotepath=false", "diff", "--no-color", "--no-ext-diff", "HEAD"])?;
    cap(&mut text);
    Ok(text)
}

/// true when the branch is already part of the checkout's current branch
pub fn merged(repo: &str, branch: &str) -> bool {
    Command::new("git").arg("-C").arg(repo).args(["merge-base", "--is-ancestor", branch, "HEAD"]).status().is_ok_and(|s| s.success())
}

pub fn worktree_dirty(path: &str) -> bool {
    // new files the agent made count: they are work too
    git(Path::new(path), &["status", "--porcelain", "--untracked-files=all"]).is_ok_and(|s| !s.trim().is_empty())
}

pub enum MergeErr {
    Dirty,
    Conflict(Vec<String>),
    Other(String),
}

/// merges the card's branch into whatever the person has checked out, and only into a clean checkout
pub fn merge(repo: &str, branch: &str) -> Result<(), MergeErr> {
    let r = Path::new(repo);
    if !git(r, &["status", "--porcelain", "--untracked-files=no"]).map_err(MergeErr::Other)?.trim().is_empty() {
        return Err(MergeErr::Dirty);
    }
    match git(r, &["merge", "--no-edit", branch]) {
        Ok(_) => Ok(()),
        Err(e) => {
            let files: Vec<String> = git(r, &["diff", "--name-only", "--diff-filter=U"]).unwrap_or_default().lines().map(String::from).collect();
            // abort only when a merge really started, so a plain refusal leaves the checkout alone
            if git(r, &["rev-parse", "-q", "--verify", "MERGE_HEAD"]).is_ok() {
                let _ = git(r, &["merge", "--abort"]);
            }
            if files.is_empty() {
                Err(MergeErr::Other(e))
            } else {
                Err(MergeErr::Conflict(files))
            }
        }
    }
}

/// takes the worktree away and deletes the branch; `force` is for work the person agreed to lose
pub fn drop_tree(repo: &str, path: &str, branch: &str, force: bool) -> Result<(), String> {
    let r = Path::new(repo);
    if !force && !merged(repo, branch) {
        return Err("The branch has work that is not merged.".into());
    }
    if Path::new(path).exists() {
        git(r, &["worktree", "remove", "--force", path])?;
    }
    let _ = git(r, &["worktree", "prune"]);
    git(r, &["branch", if force { "-D" } else { "-d" }, branch]).map(|_| ())
}

#[cfg(test)]
pub mod tests {
    use super::*;

    pub fn repo(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("hiai-work-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        for a in [vec!["init", "-q", "-b", "main"], vec!["config", "core.autocrlf", "false"], vec!["config", "user.name", "Test Person"], vec!["config", "user.email", "person@example.com"]] {
            git(&d, &a).unwrap();
        }
        fs::write(d.join("a.txt"), "one\n").unwrap();
        git(&d, &["add", "-A"]).unwrap();
        git(&d, &["commit", "-q", "-m", "first"]).unwrap();
        d
    }

    #[test]
    fn two_worktrees_commit_and_merge_without_touching_each_other() {
        let r = repo("two");
        let rs = r.display().to_string();
        let (t1, t2) = (make_tree(&rs, "c1").unwrap().unwrap(), make_tree(&rs, "c2").unwrap().unwrap());
        fs::write(Path::new(&t1.path).join("x.txt"), "x\n").unwrap();
        fs::write(Path::new(&t2.path).join("y.txt"), "y\n").unwrap();
        commit_all(&t1.path, "Make x").unwrap();
        commit_all(&t2.path, "Make y\nsecond line").unwrap();
        assert!(git(&r, &["status", "--porcelain"]).unwrap().is_empty(), "worktrees must not show in the checkout");
        assert_eq!(git(Path::new(&t2.path), &["log", "-1", "--format=%an <%ae>|%B"]).unwrap().trim(), "Test Person <person@example.com>|hi.ai: Make y");
        let d = diff(&rs, &t1.base, &t1.branch).unwrap();
        assert_eq!((d.files.len(), d.files[0].path.as_str(), d.files[0].add), (1, "x.txt", Some(1)));
        assert!(!merged(&rs, &t1.branch));
        merge(&rs, &t1.branch).ok().unwrap();
        merge(&rs, &t2.branch).ok().unwrap();
        assert!(merged(&rs, &t1.branch));
        assert!(r.join("x.txt").exists() && r.join("y.txt").exists());
        drop_tree(&rs, &t1.path, &t1.branch, false).unwrap();
        assert!(!Path::new(&t1.path).exists());
        let _ = fs::remove_dir_all(r);
    }

    #[test]
    fn a_conflict_aborts_and_a_dirty_checkout_refuses() {
        let r = repo("conf");
        let rs = r.display().to_string();
        let t1 = make_tree(&rs, "c1").unwrap().unwrap();
        fs::write(Path::new(&t1.path).join("a.txt"), "agent\n").unwrap();
        commit_all(&t1.path, "Edit a").unwrap();
        fs::write(r.join("a.txt"), "person\n").unwrap();
        // dirty: refused, file untouched
        assert!(matches!(merge(&rs, &t1.branch), Err(MergeErr::Dirty)));
        git(&r, &["commit", "-q", "-am", "person edit"]).unwrap();
        match merge(&rs, &t1.branch) {
            Err(MergeErr::Conflict(f)) => assert_eq!(f, vec!["a.txt".to_string()]),
            _ => panic!("expected a conflict"),
        }
        assert!(git(&r, &["status", "--porcelain"]).unwrap().is_empty());
        assert_eq!(fs::read_to_string(r.join("a.txt")).unwrap(), "person\n");
        assert!(git(&r, &["rev-parse", "-q", "--verify", "MERGE_HEAD"]).is_err());
        // unmerged work needs the force flag
        assert!(drop_tree(&rs, &t1.path, &t1.branch, false).is_err());
        let _ = fs::remove_dir_all(r);
    }

    #[test]
    fn a_new_untracked_file_in_a_worktree_counts_as_unsaved_work() {
        let r = repo("untracked");
        let t = make_tree(&r.display().to_string(), "c1").unwrap().unwrap();
        assert!(!worktree_dirty(&t.path));
        fs::create_dir_all(Path::new(&t.path).join("sub")).unwrap();
        fs::write(Path::new(&t.path).join("sub/new.txt"), "n\n").unwrap();
        assert!(worktree_dirty(&t.path));
        commit_all(&t.path, "Add new").unwrap();
        assert!(!worktree_dirty(&t.path));
        let _ = fs::remove_dir_all(r);
    }

    #[test]
    fn a_folder_outside_git_gets_no_worktree() {
        let d = std::env::temp_dir().join(format!("hiai-work-plain-{}", std::process::id()));
        fs::create_dir_all(&d).unwrap();
        assert!(make_tree(&d.display().to_string(), "c1").unwrap().is_none());
        let _ = fs::remove_dir_all(d);
    }
}
