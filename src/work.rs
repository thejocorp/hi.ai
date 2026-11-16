//! Git for the board (step S13): a worktree per card, the diff against its base, the merge.
//! Every call is `git` with an argument list, never a shell line, so a task or branch name cannot inject anything.

use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};

// shortcut: the page gets the first 200 KB of the diff only; a paged or per-file diff when someone reviews bigger changes
pub const DIFF_CAP: usize = 200_000;

#[cfg(unix)]
pub const NO_PUSH_MSG: &str =
    "hi.ai: a card's agent may only edit and commit, so an ordinary git push stops here. Push from your own checkout, or merge the card on the board. This does not stop git push --no-verify.";

/// git refuses a commit until it knows who makes it; hi.ai does not invent a name for the person
const NO_GIT_NAME: &str =
    "git does not know your name and email yet, so nothing was committed. Set them once in a terminal: git config --global user.name \"Your Name\" and git config --global user.email \"you@example.com\".";

#[cfg(unix)]
static NEXT_TMP: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

#[cfg(unix)]
const PASS_THROUGH_HOOKS: &[&str] = &[
    "applypatch-msg",
    "pre-applypatch",
    "post-applypatch",
    "pre-commit",
    "pre-merge-commit",
    "prepare-commit-msg",
    "commit-msg",
    "post-commit",
    "pre-rebase",
    "post-checkout",
    "post-merge",
    "pre-receive",
    "update",
    "proc-receive",
    "post-receive",
    "post-update",
    "reference-transaction",
    "push-to-checkout",
    "pre-auto-gc",
    "post-rewrite",
    "sendemail-validate",
    "fsmonitor-watchman",
    "p4-changelist",
    "p4-prepare-changelist",
    "p4-post-changelist",
    "p4-pre-submit",
    "post-index-change",
];

#[cfg(unix)]
const PASS_THROUGH_SCRIPT: &str = r#"#!/bin/sh
case "$0" in
    */*) self_dir=${0%/*}; self_dir=${self_dir:-/} ;;
    *) self_dir=. ;;
esac
self_dir=$(cd -P -- "$self_dir" 2>/dev/null && pwd -P) || exit 0
if real_dir=$(unset GIT_CONFIG_COUNT GIT_CONFIG_KEY_0 GIT_CONFIG_VALUE_0; git config --path --get core.hooksPath 2>/dev/null); then
    [ -n "$real_dir" ] || exit 0
else
    common=$(unset GIT_CONFIG_COUNT GIT_CONFIG_KEY_0 GIT_CONFIG_VALUE_0; git rev-parse --path-format=absolute --git-common-dir 2>/dev/null) || exit 0
    real_dir="$common/hooks"
fi
real_abs=$(cd -P -- "$real_dir" 2>/dev/null && pwd -P) || exit 0
[ "$real_abs" = "$self_dir" ] && exit 0
target="$real_abs/${0##*/}"
[ -f "$target" ] && [ -x "$target" ] || exit 0
exec "$target" "$@"
"#;

fn git_env(dir: &Path, args: &[&str], env: &[(&str, &str)]) -> Result<String, String> {
    let mut cmd = Command::new("git");
    cmd.arg("-C").arg(dir).args(args).env("GIT_TERMINAL_PROMPT", "0");
    for (k, v) in env {
        cmd.env(k, v);
    }
    let o = cmd.output().map_err(|e| format!("git could not start: {e}"))?;
    let (out, err) = (String::from_utf8_lossy(&o.stdout).into_owned(), String::from_utf8_lossy(&o.stderr).trim().to_string());
    if o.status.success() {
        Ok(out)
    } else {
        Err(if err.is_empty() { out.trim().to_string() } else { err })
    }
}

pub fn git(dir: &Path, args: &[&str]) -> Result<String, String> {
    git_env(dir, args, &[])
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

/// Resolves `rev` to a full commit hash in the repo containing `folder`, refusing option-like names.
pub fn resolve_commit(folder: &str, rev: &str) -> Result<String, String> {
    let rev = rev.trim();
    if rev.is_empty() {
        return Err("Give a commit to start from.".into());
    }
    if rev.starts_with('-') {
        return Err("A commit name cannot start with '-'.".into());
    }
    let dir = Path::new(folder);
    let top = git(dir, &["rev-parse", "--show-toplevel"]).map_err(|_| "This folder is not a git repository.".to_string())?;
    let spec = format!("{rev}^{{commit}}");
    git(Path::new(top.trim()), &["rev-parse", "--verify", "--end-of-options", &spec]).map(|s| s.trim().to_string()).map_err(|_| format!("Commit '{rev}' was not found in this repository."))
}

/// None when the folder is not inside a git repo. The worktree sits inside the repo folder, so an agent
/// that already trusts the repo trusts it too (tested with Claude Code 2.1); `.git/info/exclude` keeps it out of `git status`.
#[cfg(test)]
pub fn make_tree(folder: &str, id: &str) -> Result<Option<Tree>, String> {
    make_tree_from(folder, id, None)
}

/// Like `make_tree`, starting the new branch at `rev` (resolved to its full commit hash) when given.
pub fn make_tree_from(folder: &str, id: &str, rev: Option<&str>) -> Result<Option<Tree>, String> {
    let dir = Path::new(folder);
    let Ok(top) = git(dir, &["rev-parse", "--show-toplevel"]) else {
        return match rev {
            Some(r) => resolve_commit(folder, r).and(Ok(None)),
            None => Ok(None),
        };
    };
    let repo = top.trim().to_string();
    let prefix = git(dir, &["rev-parse", "--show-prefix"])?.trim().to_string();
    let base = match rev {
        Some(r) => resolve_commit(&repo, r)?,
        None => git(dir, &["rev-parse", "HEAD"]).map_err(|_| "This folder is a git repo with no commit yet. Make a first commit, then start the card.".to_string())?.trim().to_string(),
    };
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

#[cfg(unix)]
fn default_hooks_dir() -> PathBuf {
    crate::desktop::data_home().join("hi.ai/no-push-hooks")
}

#[cfg(unix)]
fn pre_push_script() -> String {
    format!("#!/bin/sh\nprintf '%s\\n' \"{NO_PUSH_MSG}\" >&2\nexit 1\n")
}

#[cfg(unix)]
fn ensure_hook_file(hooks_dir: &Path, name: &str, script: &str) -> Result<(), String> {
    use std::{os::unix::fs::PermissionsExt, sync::atomic::Ordering};
    let hook = hooks_dir.join(name);
    let ready = fs::read_to_string(&hook).is_ok_and(|t| t == script) && fs::metadata(&hook).ok().is_some_and(|m| (m.permissions().mode() & 0o777) == 0o755);
    if ready {
        return Ok(());
    }
    let n = NEXT_TMP.fetch_add(1, Ordering::Relaxed);
    let tmp = hooks_dir.join(format!(".{name}.{}.{n}", std::process::id()));
    fs::write(&tmp, script).map_err(|e| format!("cannot write {}: {e}", tmp.display()))?;
    if let Err(e) = fs::set_permissions(&tmp, fs::Permissions::from_mode(0o755)) {
        let _ = fs::remove_file(&tmp);
        return Err(format!("cannot mark {} executable: {e}", tmp.display()));
    }
    if let Err(e) = fs::rename(&tmp, &hook) {
        let _ = fs::remove_file(&tmp);
        return Err(format!("cannot install {}: {e}", hook.display()));
    }
    Ok(())
}

/// Writes `pre-push` (stops `git push`) and pass-throughs for all other git hooks into `hooks_dir`,
/// rewriting only files whose content or mode differs, and returns the absolute folder path.
#[cfg(unix)]
pub fn prepare_no_push_hooks_in(hooks_dir: &Path) -> Result<PathBuf, String> {
    let abs = if hooks_dir.is_relative() { std::env::current_dir().map_err(|e| format!("cwd: {e}"))?.join(hooks_dir) } else { hooks_dir.to_path_buf() };
    fs::create_dir_all(&abs).map_err(|e| format!("cannot make {}: {e}", abs.display()))?;
    ensure_hook_file(&abs, "pre-push", &pre_push_script())?;
    for name in PASS_THROUGH_HOOKS {
        ensure_hook_file(&abs, name, PASS_THROUGH_SCRIPT)?;
    }
    Ok(abs)
}

#[cfg(unix)]
fn cached_hooks_dir(cache: &std::sync::Mutex<Option<PathBuf>>, hooks_dir: &Path) -> Result<PathBuf, String> {
    let mut guard = cache.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(p) = guard.as_ref() {
        return Ok(p.clone());
    }
    let dir = prepare_no_push_hooks_in(hooks_dir)?;
    *guard = Some(dir.clone());
    Ok(dir)
}

/// Prepares hi.ai's card hooks folder once per process so card terminals can point `core.hooksPath` at it via
/// `GIT_CONFIG_COUNT` without modifying the person's repository.
#[cfg(unix)]
pub fn no_push_hooks_dir() -> Result<PathBuf, String> {
    static HOOKS_DIR: std::sync::Mutex<Option<PathBuf>> = std::sync::Mutex::new(None);
    cached_hooks_dir(&HOOKS_DIR, &default_hooks_dir())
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

/// current HEAD commit hash in `dir`, or None when not a git repo or HEAD cannot be read
pub fn head(dir: &Path) -> Option<String> {
    git(dir, &["rev-parse", "HEAD"]).ok().map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
}

/// a file name as a card shows it: no control characters, which could rewrite the line
pub fn plain_name(s: &str) -> String {
    s.chars().filter(|c| !c.is_control()).collect()
}

/// new files git does not track and does not ignore: they are in no commit, and go with the card's folder
pub fn untracked_files(path: &str) -> Vec<String> {
    let out = git(Path::new(path), &["-c", "core.quotepath=false", "ls-files", "--others", "--exclude-standard", "-z"]).unwrap_or_default();
    out.split('\0').filter(|f| !f.is_empty() && *f != ".claude/settings.local.json").map(plain_name).collect()
}

/// changes to tracked files that no commit holds
pub fn tracked_dirty(path: &str) -> bool {
    git(Path::new(path), &["status", "--porcelain", "--untracked-files=no"]).is_ok_and(|s| !s.trim().is_empty())
}

/// what a commit of the agent's work saved: the branch tip, and the secret-looking new files it left out
pub struct Saved {
    pub head: String,
    pub left_out: Vec<String>,
}

/// File names hi.ai never puts into a commit by itself when they are new (untracked): the usual places for keys and tokens.
/// shortcut: names only, the content is not read; a secret in another name or inside a source file still goes in, upgrade with a content scan.
/// id_rsa.pub and id_ed25519.pub are public keys and stay out of this rule.
fn secret_looking(path: &str) -> bool {
    let name = path.rsplit('/').next().unwrap_or(path).to_lowercase();
    // a template holds no secret: .env.example and the like go in
    if [".example", ".sample", ".template", ".dist"].iter().any(|t| name.ends_with(t)) {
        return false;
    }
    let stem = name.split('.').next().unwrap_or("");
    name == ".env"
        || name == ".npmrc"
        || name == ".netrc"
        || name == "id_ecdsa"
        || name.ends_with(".pfx")
        || name.ends_with(".keystore")
        || name.starts_with(".env.")
        || name.ends_with(".pem")
        || name.ends_with(".key")
        || name.ends_with(".p12")
        || name == "id_rsa"
        || name == "id_ed25519"
        || matches!(stem, "credentials" | "secrets" | "secret")
}

const LOCK_TRIES: u32 = if cfg!(test) { 30 } else { 5 };
const LOCK_WAIT: std::time::Duration = std::time::Duration::from_millis(if cfg!(test) { 100 } else { 400 });

/// true when git's error says it does not know who makes the commit
fn no_git_name(e: &str) -> bool {
    e.contains("Author identity unknown") || e.contains("Please tell me who you are")
}

/// commits whatever the agent left, with the person's own git identity.
/// With `branch`, nothing is committed when the worktree has another branch checked out.
/// New files that look like secrets are left out and named; files git already tracks are committed as before.
pub fn commit_work(path: &str, task: &str, branch: Option<&str>) -> Result<Saved, String> {
    let p = Path::new(path);
    if let Some(want) = branch {
        let now = git(p, &["symbolic-ref", "--short", "-q", "HEAD"]).map(|s| s.trim().to_string()).unwrap_or_default();
        if now != want {
            let on = if now.is_empty() { "no branch".to_string() } else { format!("branch {now}") };
            return Err(format!("The worktree is on {on}, not on the card's branch {want}, so nothing was committed."));
        }
    }
    let new = git(p, &["-c", "core.quotepath=false", "ls-files", "--others", "--exclude-standard", "-z"])?;
    let left_out: Vec<String> = new.split('\0').filter(|f| !f.is_empty() && secret_looking(f)).map(String::from).collect();
    let mut add: Vec<String> = ["add", "-A", "--", ".", ":(exclude).claude/settings.local.json"].map(String::from).to_vec();
    add.extend(left_out.iter().map(|f| format!(":(exclude,literal){f}")));
    let add: Vec<&str> = add.iter().map(String::as_str).collect();
    // the agent's own git may hold the index for a moment: wait for the lock file to go, a few times
    for turn in 1..=LOCK_TRIES {
        let step = (|| {
            git(p, &add)?;
            if !git(p, &["status", "--porcelain", "--untracked-files=no"])?.trim().is_empty() {
                git(p, &["commit", "-q", "-m", &subject(task)])?;
            }
            Ok::<_, String>(git(p, &["rev-parse", "HEAD"])?.trim().to_string())
        })();
        match step {
            Ok(head) => return Ok(Saved { head, left_out }),
            Err(e) if e.contains("index.lock") && turn < LOCK_TRIES => std::thread::sleep(LOCK_WAIT),
            Err(e) if e.contains("index.lock") => return Err("git's index in the card's folder stayed locked by another git command, so nothing was committed.".into()),
            Err(e) if no_git_name(&e) => return Err(NO_GIT_NAME.into()),
            Err(e) => return Err(e),
        }
    }
    unreachable!()
}

/// commits whatever the agent left: the branch tip (tests)
#[cfg(test)]
pub fn commit_all(path: &str, task: &str) -> Result<String, String> {
    commit_work(path, task, None).map(|s| s.head)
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

#[cfg(test)]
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
        let tip = commit_all(&t.path, "Add new").unwrap();
        assert!(!worktree_dirty(&t.path));
        assert_eq!(head(Path::new(&t.path)).as_deref(), Some(tip.as_str()));
        let _ = fs::remove_dir_all(r);
    }

    #[test]
    fn a_folder_outside_git_gets_no_worktree() {
        let d = std::env::temp_dir().join(format!("hiai-work-plain-{}", std::process::id()));
        fs::create_dir_all(&d).unwrap();
        assert!(make_tree(&d.display().to_string(), "c1").unwrap().is_none());
        assert!(head(&d).is_none());
        let _ = fs::remove_dir_all(d);
    }

    #[cfg(unix)]
    pub fn repo_with_remote(tag: &str) -> (PathBuf, PathBuf, PathBuf) {
        let base = std::env::temp_dir().join(format!("hiai-work-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let remote = base.join("remote.git");
        let r = base.join("repo");
        fs::create_dir_all(&remote).unwrap();
        fs::create_dir_all(&r).unwrap();
        git(&remote, &["init", "-q", "--bare"]).unwrap();
        for a in [vec!["init", "-q", "-b", "main"], vec!["config", "core.autocrlf", "false"], vec!["config", "user.name", "Test Person"], vec!["config", "user.email", "person@example.com"]] {
            git(&r, &a).unwrap();
        }
        fs::write(r.join("a.txt"), "one\n").unwrap();
        git(&r, &["add", "-A"]).unwrap();
        git(&r, &["commit", "-q", "-m", "first"]).unwrap();
        let remote_str = remote.display().to_string();
        git(&r, &["remote", "add", "origin", &remote_str]).unwrap();
        git(&r, &["push", "-q", "-u", "origin", "main"]).unwrap();
        (base, r, remote)
    }

    #[cfg(unix)]
    fn write_marker_hook(path: &Path, marker: &Path) {
        use std::os::unix::fs::PermissionsExt;
        if let Some(p) = path.parent() {
            fs::create_dir_all(p).unwrap();
        }
        fs::write(path, format!("#!/bin/sh\necho ran >> \"{}\"\n", marker.display())).unwrap();
        fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
    }

    #[cfg(unix)]
    fn hook_env(hooks_dir: &Path) -> Vec<(&'static str, String)> {
        let abs = prepare_no_push_hooks_in(hooks_dir).unwrap();
        vec![("GIT_CONFIG_COUNT", "1".into()), ("GIT_CONFIG_KEY_0", "core.hooksPath".into()), ("GIT_CONFIG_VALUE_0", abs.display().to_string())]
    }

    #[cfg(unix)]
    fn git_in_env(dir: &Path, args: &[&str], env: &[(&str, String)]) -> Result<String, String> {
        let pairs: Vec<(&str, &str)> = env.iter().map(|(k, v)| (*k, v.as_str())).collect();
        git_env(dir, args, &pairs)
    }

    #[cfg(unix)]
    #[test]
    fn worktree_with_hook_env_stops_push_while_checkout_and_its_hook_push() {
        let (base, r, remote) = repo_with_remote("nopush-env");
        let env = hook_env(&base.join("hooks"));
        let marker = base.join("marker.txt");
        write_marker_hook(&r.join(".git/hooks/pre-push"), &marker);

        let rs = r.display().to_string();
        let t = make_tree(&rs, "c1").unwrap().unwrap();
        fs::write(Path::new(&t.path).join("x.txt"), "x\n").unwrap();
        commit_all(&t.path, "Work").unwrap();

        let err = git_in_env(Path::new(&t.path), &["push", "origin", &t.branch], &env).unwrap_err();
        assert!(err.contains(NO_PUSH_MSG), "expected refuse message in: {err}");
        assert!(!NO_PUSH_MSG.to_lowercase().contains("cannot"));
        assert!(!marker.exists(), "repo's own pre-push hook must not run when hi.ai stops push");
        let refs = git(&remote, &["for-each-ref", "--format=%(refname:short)", "refs/heads/"]).unwrap();
        assert_eq!(refs.lines().collect::<Vec<_>>(), vec!["main"]);

        // the person's own checkout pushes without variables and still runs its own pre-push hook
        fs::write(r.join("b.txt"), "two\n").unwrap();
        git(&r, &["add", "b.txt"]).unwrap();
        git(&r, &["commit", "-q", "-m", "second"]).unwrap();
        git(&r, &["push", "-q", "origin", "main"]).unwrap();
        assert!(marker.exists(), "repo's own pre-push hook must still run on main checkout");

        let _ = fs::remove_dir_all(base);
    }

    #[cfg(unix)]
    #[test]
    fn make_and_drop_tree_do_not_modify_git_config() {
        let (base, r, _) = repo_with_remote("unchanged-cfg");
        let cfg_path = r.join(".git/config");
        let before = fs::read(&cfg_path).unwrap();

        let _ = prepare_no_push_hooks_in(&base.join("hooks")).unwrap();
        let rs = r.display().to_string();
        let t = make_tree(&rs, "c1").unwrap().unwrap();
        assert_eq!(fs::read(&cfg_path).unwrap(), before);
        assert!(git(&r, &["config", "--get", "extensions.worktreeConfig"]).is_err());

        fs::write(Path::new(&t.path).join("x.txt"), "x\n").unwrap();
        commit_all(&t.path, "Work").unwrap();
        merge(&rs, &t.branch).ok().unwrap();
        drop_tree(&rs, &t.path, &t.branch, false).unwrap();

        assert_eq!(fs::read(&cfg_path).unwrap(), before);
        let wt_cfg = Command::new("git").arg("-C").arg(&r).args(["config", "--get", "extensions.worktreeConfig"]).output().unwrap();
        assert!(!wt_cfg.status.success());
        assert!(wt_cfg.stdout.is_empty());

        let _ = fs::remove_dir_all(base);
    }

    #[cfg(unix)]
    #[test]
    fn passthrough_runs_repo_pre_commit_and_custom_hooks_path() {
        use std::os::unix::fs::PermissionsExt;
        let (base, r, _) = repo_with_remote("pass-hooks");
        let env = hook_env(&base.join("hooks"));
        let marker = base.join("marker.txt");
        write_marker_hook(&r.join(".git/hooks/pre-commit"), &marker);

        let rs = r.display().to_string();
        let t1 = make_tree(&rs, "c1").unwrap().unwrap();
        fs::write(Path::new(&t1.path).join("x.txt"), "x\n").unwrap();
        git_in_env(Path::new(&t1.path), &["add", "x.txt"], &env).unwrap();
        git_in_env(Path::new(&t1.path), &["commit", "-q", "-m", "work1"], &env).unwrap();
        assert!(marker.exists(), "repo .git/hooks/pre-commit must run via pass-through");

        // husky style: repo configures relative core.hooksPath = .githooks
        let husky_marker = base.join("husky.txt");
        let msg_marker = base.join("msg.txt");
        write_marker_hook(&r.join(".githooks/pre-commit"), &husky_marker);
        fs::write(r.join(".githooks/commit-msg"), format!("#!/bin/sh\ncat \"$1\" > \"{}\"\n", msg_marker.display())).unwrap();
        fs::set_permissions(r.join(".githooks/commit-msg"), fs::Permissions::from_mode(0o755)).unwrap();
        git(&r, &["add", ".githooks"]).unwrap();
        git(&r, &["commit", "-q", "-m", "add husky hooks"]).unwrap();
        git(&r, &["config", "core.hooksPath", ".githooks"]).unwrap();

        let t2 = make_tree(&rs, "c2").unwrap().unwrap();
        fs::write(Path::new(&t2.path).join("y.txt"), "y\n").unwrap();
        git_in_env(Path::new(&t2.path), &["add", "y.txt"], &env).unwrap();
        git_in_env(Path::new(&t2.path), &["commit", "-q", "-m", "husky work"], &env).unwrap();
        assert!(husky_marker.exists(), "repo core.hooksPath pre-commit must run via pass-through");
        assert!(fs::read_to_string(&msg_marker).unwrap().contains("husky work"), "hook args must pass through");

        let _ = fs::remove_dir_all(base);
    }

    #[cfg(unix)]
    #[test]
    fn passthrough_for_missing_hook_exits_zero_and_is_idempotent() {
        use std::os::unix::fs::{MetadataExt, PermissionsExt};
        let (base, r, _) = repo_with_remote("pass-missing");
        let hooks = base.join("hooks");
        let abs_hooks = prepare_no_push_hooks_in(&hooks).unwrap();
        assert!(abs_hooks.is_absolute());
        let env = hook_env(&hooks);

        for name in PASS_THROUGH_HOOKS.iter().chain(["pre-push"].iter()) {
            let p = abs_hooks.join(name);
            let mode = fs::metadata(&p).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o755, "{name} must have mode 0755");
        }
        let ino_before = fs::metadata(abs_hooks.join("post-commit")).unwrap().ino();
        let _ = prepare_no_push_hooks_in(&hooks).unwrap();
        assert_eq!(fs::metadata(abs_hooks.join("post-commit")).unwrap().ino(), ino_before);

        let t = make_tree(&r.display().to_string(), "c1").unwrap().unwrap();
        let mut cmd = Command::new(abs_hooks.join("post-commit"));
        cmd.current_dir(&t.path);
        for (k, v) in &env {
            cmd.env(k, v);
        }
        assert!(cmd.status().unwrap().success(), "missing hook must exit 0");

        // even if the repo itself points core.hooksPath to hi.ai's hooks folder, pass-through exits 0 without looping
        git(&r, &["config", "core.hooksPath", &abs_hooks.display().to_string()]).unwrap();
        let mut loop_cmd = Command::new(abs_hooks.join("post-commit"));
        loop_cmd.current_dir(&t.path);
        for (k, v) in &env {
            loop_cmd.env(k, v);
        }
        assert!(loop_cmd.status().unwrap().success(), "loop guard must exit 0");

        let _ = fs::remove_dir_all(base);
    }

    #[cfg(unix)]
    #[test]
    fn no_push_hooks_cache_retries_after_failure() {
        let base = std::env::temp_dir().join(format!("hiai-hooks-cache-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(&base).unwrap();
        let blocker = base.join("place");
        fs::write(&blocker, "not a dir").unwrap();
        let hooks = blocker.join("hooks");
        let cache = std::sync::Mutex::new(None);

        assert!(cached_hooks_dir(&cache, &hooks).is_err());
        assert!(cache.lock().unwrap().is_none(), "failure must not be cached");

        fs::remove_file(&blocker).unwrap();
        let abs = cached_hooks_dir(&cache, &hooks).unwrap();
        assert_eq!(cache.lock().unwrap().as_ref(), Some(&abs));
        assert_eq!(cached_hooks_dir(&cache, &hooks).unwrap(), abs);

        let _ = fs::remove_dir_all(base);
    }

    #[test]
    fn the_commit_leaves_new_secret_looking_files_out_and_names_them() {
        let r = repo("secret-files");
        let t = make_tree(&r.display().to_string(), "s1").unwrap().unwrap();
        let w = Path::new(&t.path);
        // a tracked key file is work like any other: its change is committed
        fs::write(w.join("app.pem"), "one\n").unwrap();
        git(w, &["add", "-f", "app.pem"]).unwrap();
        git(w, &["commit", "-q", "-m", "track the key"]).unwrap();
        fs::write(w.join("app.pem"), "two\n").unwrap();
        fs::create_dir_all(w.join("sub")).unwrap();
        for f in [
            ".env",
            ".env.local",
            "sub/.env.production",
            "id_rsa",
            "id_ed25519",
            "x.p12",
            "server.key",
            "credentials.json",
            "secrets.yml",
            "id_rsa.pub",
            "id_ed25519.pub",
            "note.txt",
            "environment.md",
            "id_ecdsa",
            ".npmrc",
            ".netrc",
            "x.pfx",
            "x.keystore",
            ".env.example",
            ".env.sample",
            "app.key.template",
            "x.pem.dist",
        ] {
            fs::write(w.join(f), "x\n").unwrap();
        }
        let saved = commit_work(&t.path, "Work", Some(&t.branch)).unwrap();
        let mut out = saved.left_out.clone();
        out.sort();
        let mut want: Vec<String> =
            [".env", ".env.local", "id_ecdsa", "id_ed25519", "id_rsa", ".npmrc", ".netrc", "credentials.json", "secrets.yml", "server.key", "sub/.env.production", "x.p12", "x.pfx", "x.keystore"]
                .map(String::from)
                .to_vec();
        want.sort();
        assert_eq!(out, want);
        let committed = git(w, &["show", "--name-only", "--format=", "HEAD"]).unwrap();
        let mut got: Vec<&str> = committed.lines().collect();
        got.sort();
        assert_eq!(got, [".env.example", ".env.sample", "app.key.template", "app.pem", "environment.md", "id_ed25519.pub", "id_rsa.pub", "note.txt", "x.pem.dist"]);
        assert!(w.join(".env").is_file(), "a file that is left out stays where it is");
    }

    #[test]
    fn a_commit_on_another_branch_commits_nothing() {
        let r = repo("other-branch");
        let t = make_tree(&r.display().to_string(), "o1").unwrap().unwrap();
        let w = Path::new(&t.path);
        git(w, &["checkout", "-q", "-b", "elsewhere"]).unwrap();
        fs::write(w.join("x.txt"), "x\n").unwrap();
        let before = head(w);
        let e = commit_work(&t.path, "Work", Some(&t.branch)).err().unwrap();
        assert!(e.contains("elsewhere") && e.contains("nothing was committed"), "{e}");
        assert_eq!(head(w), before);
        assert!(git(w, &["status", "--porcelain"]).unwrap().contains("x.txt"));
        git(w, &["checkout", "-q", &t.branch]).unwrap();
        assert!(commit_work(&t.path, "Work", Some(&t.branch)).is_ok());
    }

    #[test]
    fn a_held_index_lock_is_waited_for_and_then_reported() {
        let r = repo("index-lock");
        let t = make_tree(&r.display().to_string(), "l1").unwrap().unwrap();
        let w = Path::new(&t.path);
        let lock = PathBuf::from(git(w, &["rev-parse", "--path-format=absolute", "--git-path", "index.lock"]).unwrap().trim());
        fs::write(w.join("x.txt"), "x\n").unwrap();
        // another git command lets go of the index while the commit waits
        fs::write(&lock, "").unwrap();
        let l = lock.clone();
        let other = std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(150));
            fs::remove_file(l).unwrap();
        });
        let saved = commit_work(&t.path, "Work", Some(&t.branch)).unwrap();
        other.join().unwrap();
        assert!(Some(saved.head.clone()) == head(w) && saved.head != t.base);
        // one that never goes is reported
        fs::write(w.join("y.txt"), "y\n").unwrap();
        fs::write(&lock, "").unwrap();
        let e = commit_work(&t.path, "Work", Some(&t.branch)).err().unwrap();
        fs::remove_file(&lock).unwrap();
        assert!(e.contains("locked") && e.contains("nothing was committed"), "{e}");
    }

    #[test]
    fn resolve_commit_and_make_tree_from_resolve_older_commits_and_refuse_options() {
        let r = repo("from-rev");
        let rs = r.display().to_string();
        let first = head(&r).unwrap();
        fs::write(r.join("b.txt"), "two\n").unwrap();
        git(&r, &["add", "b.txt"]).unwrap();
        git(&r, &["commit", "-q", "-m", "second"]).unwrap();
        let second = head(&r).unwrap();
        assert_ne!(first, second);

        assert_eq!(resolve_commit(&rs, "HEAD~1").unwrap(), first);
        assert_eq!(resolve_commit(&rs, &first[..7]).unwrap(), first);
        assert!(resolve_commit(&rs, "--output=x").is_err());
        assert!(resolve_commit(&rs, "  -n").is_err());
        assert!(resolve_commit(&rs, "").is_err());
        assert!(resolve_commit(&rs, "HEAD^{tree}").is_err());
        assert!(resolve_commit(&rs, "no-such-branch").is_err());

        let t = make_tree_from(&rs, "c1", Some(&first[..7])).unwrap().unwrap();
        assert_eq!(t.base, first);
        assert_eq!(head(Path::new(&t.path)).as_deref(), Some(first.as_str()));
        assert!(!Path::new(&t.path).join("b.txt").exists());
        assert!(make_tree_from(&rs, "c2", Some("--output=x")).is_err());

        let plain = std::env::temp_dir().join(format!("hiai-work-from-plain-{}", std::process::id()));
        fs::create_dir_all(&plain).unwrap();
        assert!(make_tree_from(&plain.display().to_string(), "c3", Some("HEAD")).is_err());
        let _ = fs::remove_dir_all(plain);
        let _ = fs::remove_dir_all(r);
    }

    #[test]
    fn a_missing_git_name_is_recognised_and_other_errors_are_not() {
        let real = "Author identity unknown\n\n*** Please tell me who you are.";
        assert!(no_git_name(real), "a real git error must be recognised");
        assert!(!no_git_name("fatal: not a git repository"));
    }
}
