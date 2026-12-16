//! Rules for a project (S62). A rule is a hook the agent itself runs, so it holds even when the agent starts outside
//! hi.ai. hi.ai shows the exact change to the project's `.claude/settings.local.json` first (the single-project file
//! Claude Code keeps out of the repo), writes it after a yes, keeps the file as it was in a `.hi-ai.bak` next to it,
//! and "off" puts those bytes back. Each rule says how strong it is: a hook is agent enforced; a line in a rules file
//! is only advice the agent may skip.

use axum::{
    extract::Query,
    http::StatusCode,
    response::{IntoResponse, Response},
    Json,
};
use serde::Deserialize;
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    fs,
    io::Read,
    path::{Path, PathBuf},
};

pub struct Rule {
    pub id: &'static str,
    pub name: &'static str,
    pub why: &'static str,
    pub strength: &'static str,
    pub agent: &'static str,
    event: &'static str,
    matcher: &'static str,
    /// seconds Claude Code waits for the hook
    timeout: u32,
}

pub const RULES: &[Rule] = &[Rule {
    id: "no-env",
    name: "Block reading .env files",
    why: "A .env file holds keys and passwords. With this on, Claude Code cannot read, search, edit or print one in this project; it is told why and asks you instead. .env.example and .env.sample stay readable. It stops the agent's own tools and commands that name a .env file; it is not a wall: a program the agent starts can still open one.",
    strength: "agent enforced",
    agent: "Claude Code",
    event: "PreToolUse",
    matcher: "Read|Edit|Write|MultiEdit|NotebookEdit|Grep|Glob|Bash",
    timeout: 5,
}, Rule {
    id: "leak-guard",
    name: "Check every commit for keys and private words",
    why: "Before each commit git runs hi.ai's check over the staged lines. Something shaped like a key (a private key block, AWS, GitHub, Slack, OpenAI, Anthropic or Google keys) or a word from your private list (~/.config/hi.ai/private-words) stops the commit. It names the files, never the word or the key. It holds for every agent and for you; only git commit --no-verify skips it.",
    strength: "git enforced",
    agent: "every agent and you",
    event: "pre-commit",
    matcher: "",
    timeout: 5,
}, Rule {
    id: "tests-before-stop",
    name: "Tests pass before the agent stops",
    why: "When Claude Code ends a turn with changes in the project, hi.ai runs the project's tests (cargo test, npm test, go test or pytest, found by the project's files). If they fail, the agent sees the last lines and keeps working instead of stopping. It gets one more round, then it may stop, so it never loops. With no changes since the last commit nothing runs.",
    strength: "agent enforced",
    agent: "Claude Code",
    event: "Stop",
    matcher: "",
    timeout: 600,
}, Rule {
    id: "format-after-edit",
    name: "Format every file the agent edits",
    why: "After each edit or new file, hi.ai runs the formatter the project already uses on that file: rustfmt for Rust (it also formats the modules the file declares), gofmt for Go, the project's own prettier for web files, ruff or black for Python. A formatter that is not there is skipped quietly; nothing is downloaded.",
    strength: "agent enforced",
    agent: "Claude Code",
    event: "PostToolUse",
    matcher: "Edit|Write|MultiEdit",
    timeout: 30,
}, Rule {
    id: "usage-tap",
    name: "Show hi.ai the Claude Code usage",
    why: "Claude Code hands its 5 hour and weekly usage, with the reset times, to its status line. With this on, the status line runs hi.ai's usage-tap: it saves those percent and reset times (nothing else) to a file in hi.ai's state folder, so every page and every agent run can see how much is left, and it then runs the status line you had before and prints what that prints. If you had none, it prints one short line with the percent. Nothing is sent anywhere and no tokens are used. Your old status line is kept in settings.local.json.hi-ai.bak and comes back when you switch this off.",
    strength: "agent enforced",
    agent: "Claude Code",
    event: "statusLine",
    matcher: "",
    timeout: 5,
}, Rule {
    id: "usage-watch",
    name: "Tell every session how to watch the usage",
    why: "hi.ai adds a short rule to a Claude Code session from the Usage watch setting on the Skills area. Off adds nothing. Auto adds it once, when the session starts its first helper agent or a usage window passes your slow down mark. Always adds it when each session starts. The rule names the slow down and park percentages you set and says to go on by itself after the reset. It is text the agent reads; it costs a few lines of context and no tokens to run.",
    strength: "agent enforced",
    agent: "Claude Code",
    event: "SessionStart",
    matcher: "",
    timeout: 5,
}, Rule {
    id: "hermes",
    name: "Hermes follows these rules too",
    why: "Hermes keeps its hooks for every project in one file, its config.yaml. With this on, hi.ai adds one hook there with hermes config set; the hooks you have stay. From then on Hermes's own tools cannot read .env files in each project where Block reading .env files is on, and only there; a program Hermes starts still can. If hi.ai moves or goes away, Hermes works on as before: the hook fails open.",
    strength: "agent enforced",
    agent: "Hermes, every project",
    event: "hermes",
    matcher: "",
    timeout: 5,
}];

/// Hermes's own config tool, `hermes config <args>` (Hermes settings change only through it); Err holds
/// what it said
fn hermes_config(args: &[&str]) -> Result<String, String> {
    let o = std::process::Command::new("hermes").arg("config").args(args).output().map_err(|e| format!("Hermes is not installed here ({e})."))?;
    let out = String::from_utf8_lossy(&o.stdout).into_owned();
    if o.status.success() {
        Ok(out)
    } else {
        Err(format!("Hermes said: {}{}", out, String::from_utf8_lossy(&o.stderr)).trim().to_string())
    }
}

/// the pre_tool_call hooks Hermes has now; `raw` unmasks key-shaped values and is only for writing them back
fn hermes_hooks(raw: bool) -> Result<Vec<Value>, String> {
    let args: &[&str] = if raw { &["get", "--json", "--raw", "hooks.pre_tool_call"] } else { &["get", "--json", "hooks.pre_tool_call"] };
    match hermes_config(args) {
        Ok(t) => serde_json::from_str::<Value>(&t)
            .ok()
            .and_then(|v| v.as_array().cloned())
            .ok_or_else(|| "Hermes has hooks.pre_tool_call in a shape hi.ai does not know, so hi.ai leaves it alone.".to_string()),
        Err(e) if e.contains("not set") => Ok(vec![]),
        Err(e) => Err(e),
    }
}

fn hermes_ours(h: &Value) -> bool {
    h["command"].as_str().is_some_and(|c| c.ends_with(" rule no-env --hermes"))
}

fn hermes_entry() -> Value {
    // no fail_closed: a moved or removed hi.ai must not stop every Hermes tool call
    json!({"command": format!("{} --hermes", command(&RULES[0])), "timeout": 5})
}

/// Hermes runs one hook for every project, so it holds only where the project has the rule on
fn rule_on_here(call: &Value) -> bool {
    let cwd = call["cwd"].as_str().map(PathBuf::from).or_else(|| std::env::current_dir().ok()).unwrap_or_default();
    // Hermes often runs from the home folder, so an absolute file path names the project too
    // shortcut: a terminal command reading another project's .env by absolute path is judged by cwd only
    let i = &call["tool_input"];
    let files = ["file_path", "path"].iter().filter_map(|k| i[*k].as_str()).map(PathBuf::from).filter(|p| p.is_absolute());
    std::iter::once(cwd).chain(files).any(|p| p.ancestors().any(|d| fs::read_to_string(file(d)).ok().and_then(|t| serde_json::from_str::<Value>(&t).ok()).is_some_and(|v| has(&v, &RULES[0]))))
}

fn hermes_plan(on: bool) -> Result<Change, String> {
    let now = hermes_hooks(false)?;
    let path = PathBuf::from(hermes_config(&["path"])?.trim());
    let show = |l: &[Value]| (!l.is_empty()).then(|| pretty(&Value::Array(l.to_vec())));
    if on == now.iter().any(hermes_ours) {
        return Ok(Change { path, before: show(&now), after: show(&now), note: format!("Already {}.", if on { "on" } else { "off" }) });
    }
    let after: Vec<Value> = if on { now.iter().cloned().chain([hermes_entry()]).collect() } else { now.iter().filter(|h| !hermes_ours(h)).cloned().collect() };
    let note = if on {
        "This is hooks.pre_tool_call in that file, values that look like keys masked. hi.ai adds its hook with hermes config set and keeps the file as it is now in config.yaml.hi-ai.bak; the hooks you have stay."
    } else {
        "This is hooks.pre_tool_call in that file. hi.ai's hook goes; if nothing else in config.yaml changed since, the file gets its old bytes back."
    };
    Ok(Change { path, before: show(&now), after: show(&after), note: note.into() })
}

fn keep(p: &Path, b: &[u8]) -> Result<(), String> {
    crate::owner_only_file(p).and_then(|mut f| std::io::Write::write_all(&mut f, b)).map_err(|e| format!("Cannot keep a copy at {}: {e}", p.display()))
}

fn hermes_apply(on: bool, seen: Option<&str>) -> Result<Change, String> {
    let c = hermes_plan(on)?;
    if c.before.as_deref() != seen {
        return Err("Hermes's hooks changed since you looked. Look at the change again.".into());
    }
    if c.after == c.before {
        return Ok(c);
    }
    let (bak, mark) = (c.path.with_extension("yaml.hi-ai.bak"), c.path.with_extension("yaml.hi-ai.on"));
    let file = fs::read(&c.path).ok();
    if on {
        if let (Some(b), false) = (&file, bak.exists()) {
            keep(&bak, b)?;
        }
        let list: Vec<Value> = hermes_hooks(true)?.into_iter().chain([hermes_entry()]).collect();
        hermes_config(&["set", "hooks.pre_tool_call", &Value::Array(list).to_string()])?;
        // what hi.ai left: if the file is still this at "off", the .bak bytes go back
        if let Ok(t) = fs::read(&c.path) {
            keep(&mark, &t)?;
        }
    } else {
        if file.is_some() && file == fs::read(&mark).ok() && bak.exists() {
            let tmp = c.path.with_extension("yaml.hi-ai.tmp");
            fs::copy(&bak, &tmp).and_then(|_| fs::rename(&tmp, &c.path)).map_err(|e| format!("Cannot put {} back: {e}", c.path.display()))?;
        } else {
            let rest: Vec<Value> = hermes_hooks(true)?.into_iter().filter(|h| !hermes_ours(h)).collect();
            if rest.is_empty() {
                hermes_config(&["unset", "hooks.pre_tool_call"])?;
            } else {
                hermes_config(&["set", "hooks.pre_tool_call", &Value::Array(rest).to_string()])?;
            }
        }
        let _ = fs::remove_file(&bak);
        let _ = fs::remove_file(&mark);
    }
    // safe write step 8: Hermes reads its file back and checks it
    if hermes_hooks(false)?.iter().any(hermes_ours) != on {
        return Err(format!("hi.ai changed {} but Hermes does not read the hook back {}. Run hermes config check.", c.path.display(), if on { "in" } else { "out" }));
    }
    hermes_config(&["check"]).map_err(|e| format!("hi.ai changed {} and hermes config check now fails: {e}", c.path.display()))?;
    Ok(c)
}

/// the formatters to try for a file, best first; prettier only when the project has its own copy
// shortcut: node_modules/.bin/prettier is a shell script, which Windows cannot start; S65 part 2 takes the .cmd
fn formatters(file: &Path) -> Vec<Vec<String>> {
    let v = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    match file.extension().and_then(|e| e.to_str()).unwrap_or_default() {
        "rs" => {
            let toml = file.ancestors().skip(1).find_map(|d| fs::read_to_string(d.join("Cargo.toml")).ok()).unwrap_or_default();
            let edition = toml.lines().find_map(|l| l.trim().strip_prefix("edition")?.trim().strip_prefix('=')?.trim().trim_matches('"').parse::<u32>().ok());
            vec![v(&["rustfmt", "--edition", &edition.unwrap_or(2021).to_string()])]
        }
        "go" => vec![v(&["gofmt", "-w"])],
        "py" => vec![v(&["ruff", "format", "-q"]), v(&["black", "-q"])],
        "js" | "jsx" | "mjs" | "ts" | "tsx" | "css" | "scss" | "json" | "md" | "html" | "vue" | "svelte" | "yaml" | "yml" => {
            file.ancestors().skip(1).map(|d| d.join("node_modules/.bin/prettier")).find(|p| p.is_file()).map(|p| vec![p.display().to_string(), "--write".into()]).into_iter().collect()
        }
        _ => vec![],
    }
}

/// `hi-ai rule format-after-edit`, Claude Code's PostToolUse hook: formats the one file just written
fn format_after_edit(call: &Value) -> i32 {
    let Some(file) = call["tool_input"]["file_path"].as_str().map(PathBuf::from) else { return 0 };
    for cmd in formatters(&file) {
        match std::process::Command::new(&cmd[0]).args(&cmd[1..]).arg(&file).output() {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Ok(o) if !o.status.success() => {
                // exit 1: Claude Code shows this line and the agent goes on; a file that does not parse stays as written
                let why = String::from_utf8_lossy(&o.stderr).lines().find(|l| !l.trim().is_empty()).unwrap_or_default().to_string();
                eprintln!("hi.ai rule format-after-edit: {} did not format {}: {why}", cmd[0], file.display());
                return 1;
            }
            _ => return 0,
        }
    }
    0
}

/// the project's test command, found by its files; None when hi.ai knows no test command here
// shortcut: npm and cargo by bare name do not start npm.cmd on Windows; S65 part 2 resolves them
fn test_command(dir: &Path) -> Option<Vec<&'static str>> {
    if dir.join("Cargo.toml").exists() {
        return Some(vec!["cargo", "test", "--quiet"]);
    }
    if let Ok(t) = fs::read_to_string(dir.join("package.json")) {
        let p: Value = serde_json::from_str(&t).unwrap_or(Value::Null);
        // npm init writes a test script that only fails: that means no tests
        return p["scripts"]["test"].as_str().filter(|s| !s.contains("no test specified")).map(|_| vec!["npm", "test", "--silent"]);
    }
    if dir.join("go.mod").exists() {
        return Some(vec!["go", "test", "./..."]);
    }
    let pytest = dir.join("pytest.ini").exists() || fs::read_to_string(dir.join("pyproject.toml")).is_ok_and(|t| t.contains("[tool.pytest"));
    pytest.then(|| vec!["python3", "-m", "pytest", "-q"])
}

/// `hi-ai rule tests-before-stop`, Claude Code's Stop hook: exit 2 keeps the agent working and shows it stderr
fn tests_before_stop(call: &Value) -> i32 {
    // the agent already had its one more round: a hook that always blocks could loop for ever
    if call["stop_hook_active"] == true {
        return 0;
    }
    let dir = std::env::var_os("CLAUDE_PROJECT_DIR").map(PathBuf::from).or_else(|| call["cwd"].as_str().map(PathBuf::from)).unwrap_or_else(|| PathBuf::from("."));
    // nothing changed since the last commit: nothing new to test (not a git repository: test every time)
    let clean = std::process::Command::new("git").arg("-C").arg(&dir).args(["status", "--porcelain"]).output().is_ok_and(|o| o.status.success() && o.stdout.is_empty());
    match test_command(&dir) {
        Some(cmd) if !clean => run_tests(&dir, &cmd),
        _ => 0,
    }
}

fn run_tests(dir: &Path, cmd: &[&str]) -> i32 {
    match std::process::Command::new(cmd[0]).args(&cmd[1..]).current_dir(dir).output() {
        Ok(o) if o.status.success() => 0,
        Ok(o) => {
            let text = format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr));
            let lines: Vec<&str> = text.lines().collect();
            let tail = lines[lines.len().saturating_sub(40)..].join("\n");
            eprintln!("Blocked by a hi.ai rule for this project: `{}` fails, so the work is not done. Fix it before you stop. The last lines:\n{tail}", cmd.join(" "));
            2
        }
        Err(e) => {
            // exit 1: Claude Code shows the person this line and lets the agent stop
            eprintln!("hi.ai rule tests-before-stop: cannot run {}: {e}", cmd[0]);
            1
        }
    }
}

/// the first line after the shebang of the pre-commit hook hi.ai writes; a hook without it is not hi.ai's
const GIT_MARK: &str = "# hi.ai rule leak-guard: written by hi.ai, switch it off under Skills & Hooks";

/// something shaped like a key, the shapes tools/leak-guard checks: a private key block, AWS, GitHub, Slack,
/// OpenAI or Anthropic (sk-), Google (AIza)
pub(crate) fn looks_like_key(l: &str) -> bool {
    let s = l.as_bytes();
    let run = |at: usize, ok: &dyn Fn(u8) -> bool| s[at..].iter().take_while(|c| ok(**c)).count();
    let after = |p: &'static str| l.match_indices(p).map(move |(i, _)| i + p.len());
    let an = |c: u8| c.is_ascii_alphanumeric();
    let dash = |c: u8| an(c) || c == b'_' || c == b'-';
    (l.contains("-----BEGIN ") && l.contains("PRIVATE KEY-----"))
        || after("AKIA").any(|i| run(i, &|c| c.is_ascii_digit() || c.is_ascii_uppercase()) >= 16)
        || ["ghp_", "gho_", "ghu_", "ghs_", "ghr_"].iter().any(|p| after(p).any(|i| run(i, &an) >= 36))
        || after("github_pat_").any(|i| run(i, &|c| an(c) || c == b'_') >= 40)
        || ["xoxa-", "xoxb-", "xoxp-", "xoxr-", "xoxs-"].iter().any(|p| after(p).any(|i| run(i, &|c| an(c) || c == b'-') >= 10))
        || after("sk-").any(|i| run(i, &dash) >= 20)
        || after("AIza").any(|i| run(i, &dash) >= 35)
}

/// the person's private words, lower case: one per line in $HIAI_PRIVATE or ~/.config/hi.ai/private-words
pub(crate) fn private_words() -> Vec<String> {
    let file = std::env::var_os("HIAI_PRIVATE")
        .map(PathBuf::from)
        .unwrap_or_else(|| std::env::var_os("XDG_CONFIG_HOME").map_or_else(|| crate::budget::home_dir().join(".config"), PathBuf::from).join("hi.ai/private-words"));
    let text = fs::read_to_string(file).unwrap_or_default();
    text.lines().map(|l| l.trim().to_lowercase()).filter(|l| !l.is_empty() && !l.starts_with('#')).collect()
}

/// the files whose added lines hold a key shape, and those holding a private word; a path that itself holds a
/// private word is not shown
fn leaks(diff: &str, words: &[String]) -> (Vec<String>, Vec<String>) {
    let (mut keys, mut privs) = (std::collections::BTreeSet::new(), std::collections::BTreeSet::new());
    let mut file = String::new();
    for l in diff.lines() {
        if let Some(f) = l.strip_prefix("+++ ") {
            let f = f.strip_prefix("b/").unwrap_or(f);
            file = if words.iter().any(|w| f.to_lowercase().contains(w)) { "(a path with a private word)".into() } else { f.to_string() };
            continue;
        }
        let Some(added) = l.strip_prefix('+') else { continue };
        if looks_like_key(added) {
            keys.insert(file.clone());
        }
        let low = added.to_lowercase();
        if words.iter().any(|w| low.contains(w.as_str())) {
            privs.insert(file.clone());
        }
    }
    (keys.into_iter().collect(), privs.into_iter().collect())
}

/// `hi-ai rule leak-guard`, run by git before a commit: exit 1 stops it
fn leak_guard() -> i32 {
    let out = std::process::Command::new("git").args(["diff", "--cached", "-U0", "--no-color", "--no-ext-diff"]).output();
    let Some(o) = out.ok().filter(|o| o.status.success()) else {
        eprintln!("hi.ai leak guard: cannot read the staged changes, so the commit stops.");
        return 1;
    };
    let (keys, privs) = leaks(&String::from_utf8_lossy(&o.stdout), &private_words());
    if !keys.is_empty() {
        eprintln!("hi.ai leak guard: something that looks like a key in: {}", keys.join(" "));
    }
    if !privs.is_empty() {
        eprintln!("hi.ai leak guard: a private word in: {}", privs.join(" "));
    }
    i32::from(!keys.is_empty() || !privs.is_empty())
}

/// a file name that is a .env file with real values: .env, .env.local, .env.production, a glob such as .env*
pub(crate) fn is_env(word: &str) -> bool {
    let base = word.rsplit('/').next().unwrap_or(word);
    let Some(rest) = base.strip_prefix(".env") else { return false };
    rest.is_empty() || rest.starts_with('*') || (rest.starts_with('.') && !matches!(rest, ".example" | ".sample" | ".template" | ".dist"))
}

/// the tool call Claude Code hands a PreToolUse hook on stdin: does it touch a .env file
fn touches_env(call: &Value) -> bool {
    let i = &call["tool_input"];
    // Hermes names its arguments path, file_path, pattern, file_glob and command
    let text = ["file_path", "notebook_path", "path", "pattern", "glob", "file_glob", "command"].iter().filter_map(|k| i[*k].as_str());
    text.flat_map(|s| s.split(|c: char| c.is_whitespace() || "'\"<>|;&=()`$".contains(c))).any(is_env)
}

/// `hi-ai rule <id>`: the hook itself. Exit 2 blocks the tool call and Claude Code shows the agent what stderr says.
pub fn cli(args: &[String]) -> i32 {
    if args.first().is_some_and(|a| a == "leak-guard") {
        return leak_guard();
    }
    let mut input = String::new();
    let _ = std::io::stdin().read_to_string(&mut input);
    let call: Value = serde_json::from_str(&input).unwrap_or(Value::Null);
    match args.first().map(String::as_str) {
        Some("no-env") if args.get(1).is_some_and(|a| a == "--hermes") && !rule_on_here(&call) => 0,
        Some("no-env") if touches_env(&call) => {
            eprintln!("Blocked by a hi.ai rule for this project: .env files hold secrets, so agents do not read them here. Ask the person for the value you need.");
            2
        }
        Some("no-env") => 0,
        Some("usage-watch") => crate::skillwatch::hook(&serde_json::from_value(call).unwrap_or_default()),
        Some("tests-before-stop") => tests_before_stop(&call),
        Some("format-after-edit") => format_after_edit(&call),
        _ => {
            eprintln!("usage: hi-ai rule no-env   (a Claude Code hook; reads the tool call on stdin)\n       hi-ai rule tests-before-stop   (a Claude Code Stop hook)\n       hi-ai rule format-after-edit   (a Claude Code PostToolUse hook)\n       hi-ai rule leak-guard   (a git pre-commit hook)");
            1
        }
    }
}

fn file(folder: &Path) -> PathBuf {
    folder.join(".claude").join("settings.local.json")
}

fn bak(folder: &Path) -> PathBuf {
    folder.join(".claude").join("settings.local.json.hi-ai.bak")
}

/// the end of the command that marks a hook as hi.ai's, wherever hi.ai lives now
fn tail(rule: &Rule) -> String {
    if rule.event == "statusLine" {
        " usage-tap".into()
    } else {
        format!(" rule {}", rule.id)
    }
}

fn command(rule: &Rule) -> String {
    let exe = crate::desktop::exe().map_or("hi-ai".into(), |p| p.display().to_string());
    format!("'{}'{}", exe.replace('\'', "'\\''"), tail(rule))
}

/// the hook events and matchers of a rule: usage-watch listens at the start, at each prompt and before a helper starts
fn events(rule: &Rule) -> Vec<(&'static str, &'static str)> {
    if rule.id == "usage-watch" {
        return vec![("SessionStart", ""), ("UserPromptSubmit", ""), ("PreToolUse", "Agent")];
    }
    vec![(rule.event, rule.matcher)]
}

/// is this rule's hook in the settings (by its `hi-ai ... rule <id>` command, wherever hi.ai lives now)
fn has(v: &Value, rule: &Rule) -> bool {
    if rule.event == "statusLine" {
        return v["statusLine"]["command"].as_str().is_some_and(|c| c.ends_with(&tail(rule)));
    }
    let tail = tail(rule);
    events(rule).into_iter().all(|(event, _)| {
        v["hooks"][event].as_array().into_iter().flatten().flat_map(|m| m["hooks"].as_array().into_iter().flatten()).any(|h| h["command"].as_str().is_some_and(|c| c.ends_with(&tail)))
    })
}

fn with(mut v: Value, rule: &Rule, cmd: &str) -> Result<Value, String> {
    if !v.is_object() {
        return Err("The settings file is not a JSON object, so hi.ai leaves it alone.".into());
    }
    if rule.event == "statusLine" {
        // a status line is one setting, not a list: the old one is kept in the .bak, its spacing and refresh carry over
        let mut line = json!({"type": "command", "command": cmd});
        for k in ["padding", "refreshInterval"] {
            if !has(&v, rule) && v["statusLine"].get(k).is_some() {
                line[k] = v["statusLine"][k].clone();
            }
        }
        v["statusLine"] = line;
        return Ok(v);
    }
    // an older install with fewer events is replaced, not doubled
    let mut v = without(v, rule);
    for (event, matcher) in events(rule) {
        let mut entry = json!({"matcher": matcher, "hooks": [{"type": "command", "command": cmd, "timeout": rule.timeout}]});
        // Stop takes no matcher
        if matcher.is_empty() {
            entry.as_object_mut().map(|o| o.remove("matcher"));
        }
        let list = v["hooks"][event].as_array().cloned().unwrap_or_default();
        v["hooks"][event] = Value::Array(list.into_iter().chain([entry]).collect());
    }
    Ok(v)
}

fn without(mut v: Value, rule: &Rule) -> Value {
    if rule.event == "statusLine" {
        if has(&v, rule) {
            v.as_object_mut().map(|o| o.remove("statusLine"));
        }
        return v;
    }
    let tail = tail(rule);
    // get_mut, not v["hooks"]: indexing a missing key would add it as null
    let Some(hooks) = v.get_mut("hooks").and_then(Value::as_object_mut) else { return v };
    for (event, _) in events(rule) {
        if let Some(list) = hooks.get_mut(event).and_then(Value::as_array_mut) {
            list.retain(|m| !m["hooks"].as_array().into_iter().flatten().any(|h| h["command"].as_str().is_some_and(|c| c.ends_with(&tail))));
            if list.is_empty() {
                hooks.remove(event);
            }
        }
    }
    if hooks.is_empty() {
        v.as_object_mut().map(|o| o.remove("hooks"));
    }
    v
}

/// the rules hi.ai writes into the project's Claude Code settings file
fn settings_rules() -> impl Iterator<Item = &'static Rule> {
    RULES.iter().filter(|r| r.event != "pre-commit" && r.event != "hermes")
}

fn without_all(v: Value) -> Value {
    settings_rules().fold(v, without)
}

fn pretty(v: &Value) -> String {
    serde_json::to_string_pretty(v).unwrap_or_default() + "\n"
}

/// What switching a rule on or off would do to the file: (the text now, the text after; None means no file)
pub struct Change {
    pub path: PathBuf,
    pub before: Option<String>,
    pub after: Option<String>,
    pub note: String,
}

/// where git looks for this project's pre-commit hook (a worktree and core.hooksPath included)
fn hook_file(folder: &Path) -> Result<PathBuf, String> {
    let o = std::process::Command::new("git").arg("-C").arg(folder).args(["rev-parse", "--git-path", "hooks/pre-commit"]).output().map_err(|e| format!("git: {e}"))?;
    if !o.status.success() {
        return Err("This project is not a git repository, so there is no commit to check.".into());
    }
    let p = PathBuf::from(String::from_utf8_lossy(&o.stdout).trim());
    Ok(if p.is_absolute() { p } else { folder.join(p) })
}

fn git_text() -> String {
    format!("#!/bin/sh\n{GIT_MARK}\nexec {}\n", command(&RULES[1]))
}

/// ids of the rules that are on for a folder: the hooks in its settings file and the git hook
pub(crate) fn on_ids(folder: &Path) -> Vec<String> {
    let now: Value = fs::read_to_string(file(folder)).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or(json!({}));
    let git_on = hook_file(folder).ok().and_then(|p| fs::read_to_string(p).ok()).is_some_and(|t| is_our_hook(&t));
    RULES
        .iter()
        .filter(|r| match r.event {
            "pre-commit" => git_on,
            "hermes" => false,
            _ => has(&now, r),
        })
        .map(|r| r.id.to_string())
        .collect()
}

/// hi.ai's hook exactly as hi.ai writes it (with any hi.ai path): only then may "off" remove it
fn is_our_hook(t: &str) -> bool {
    let l: Vec<&str> = t.lines().collect();
    l.len() == 3 && l[0] == "#!/bin/sh" && l[1] == GIT_MARK && l[2].starts_with("exec ") && l[2].ends_with(" rule leak-guard")
}

fn git_plan(folder: &Path, on: bool) -> Result<Change, String> {
    let path = hook_file(folder)?;
    let before = match fs::read(&path) {
        Ok(b) => Some(String::from_utf8_lossy(&b).into_owned()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => return Err(format!("Cannot read {}: {e}", path.display())),
    };
    match &before {
        Some(t) if !is_our_hook(t) => {
            Err(format!("{} exists and hi.ai did not write it (or it changed since), so hi.ai leaves it alone. To add the check, put this line in it: {}", path.display(), command(&RULES[1])))
        }
        Some(_) if on => Ok(Change { path, after: before.clone(), before, note: "Already on.".into() }),
        None if !on => Ok(Change { path, before: None, after: None, note: "Already off.".into() }),
        None => Ok(Change { path, before: None, after: Some(git_text()), note: "A new hook; switching the rule off removes it, and the project has no pre-commit hook again.".into() }),
        Some(_) => Ok(Change { path, before, after: None, note: "The hook goes; the project has no pre-commit hook again, as before the rule.".into() }),
    }
}

fn git_apply(folder: &Path, on: bool, seen: Option<&str>) -> Result<Change, String> {
    let c = git_plan(folder, on)?;
    if c.before.as_deref() != seen {
        return Err("The hook file changed since you looked. Look at the change again.".into());
    }
    match (&c.before, &c.after) {
        (None, Some(t)) => {
            fs::create_dir_all(c.path.parent().unwrap_or(folder)).map_err(|e| format!("Cannot make the hooks folder: {e}"))?;
            fs::write(&c.path, t).map_err(|e| format!("Cannot write {}: {e}", c.path.display()))?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                fs::set_permissions(&c.path, fs::Permissions::from_mode(0o755)).map_err(|e| format!("Cannot mark {} as a program: {e}", c.path.display()))?;
            }
        }
        (Some(_), None) => fs::remove_file(&c.path).map_err(|e| format!("Cannot remove {}: {e}", c.path.display()))?,
        _ => {}
    }
    // safe write step 8: read the hook back
    if fs::read_to_string(&c.path).is_ok_and(|t| is_our_hook(&t)) != on {
        return Err(format!("hi.ai wrote {} but reading it back does not show the rule {}. Look at the file before you go on.", c.path.display(), if on { "on" } else { "off" }));
    }
    Ok(c)
}

pub fn plan(folder: &Path, rule: &Rule, on: bool) -> Result<Change, String> {
    if rule.event == "pre-commit" {
        return git_plan(folder, on);
    }
    if rule.event == "hermes" {
        return hermes_plan(on);
    }
    let path = file(folder);
    let before = match fs::read(&path) {
        Ok(b) => Some(String::from_utf8(b).map_err(|_| "The settings file is not text, so hi.ai leaves it alone.")?),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => return Err(format!("Cannot read {}: {e}", path.display())),
    };
    let now: Value = match &before {
        Some(t) => serde_json::from_str(t).map_err(|e| format!("{} is not valid JSON ({e}), so hi.ai leaves it alone.", path.display()))?,
        None => json!({}),
    };
    if on == has(&now, rule) {
        return Ok(Change { path, after: before.clone(), before, note: format!("Already {}.", if on { "on" } else { "off" }) });
    }
    let saved = fs::read(bak(folder)).ok();
    if on && rule.event == "statusLine" {
        // the status line the person has now must be in the copy hi.ai keeps, or switching off could not give it back
        let kept = saved.as_deref().and_then(|b| serde_json::from_slice::<Value>(b).ok());
        if now.get("statusLine").is_some() && saved.is_some() && kept.as_ref().map(|k| &k["statusLine"]) != Some(&now["statusLine"]) {
            return Err("This file has a status line that hi.ai has not kept a copy of. Switch the rules off first, then on again, so the copy is made.".into());
        }
    }
    let (after, note) = if on {
        let note = if before.is_none() {
            "A new file; switching the rules off removes it again."
        } else if saved.is_some() || settings_rules().any(|r| has(&now, r)) {
            "hi.ai still keeps the file from before its first rule here in settings.local.json.hi-ai.bak; switching the last rule off puts it back."
        } else {
            "hi.ai keeps the file as it is now in settings.local.json.hi-ai.bak; switching the rule off puts it back."
        };
        (Some(pretty(&with(now, rule, &command(rule))?)), note.to_string())
    } else {
        // the old bytes come back only with the last hi.ai rule, and only when nothing else changed (no .bak: there
        // was no file); hi.ai's own other rules are no change
        let old = saved.map(|b| String::from_utf8_lossy(&b).to_string());
        let old_value: Value = old.as_deref().map_or(Ok(json!({})), serde_json::from_str).unwrap_or(Value::Null);
        let mut rest = without(now.clone(), rule);
        // the status line the person had comes back with the tap going off
        if rule.event == "statusLine" && rest.get("statusLine").is_none() {
            if let Some(old_line) = old_value.get("statusLine") {
                rest["statusLine"] = old_line.clone();
            }
        }
        let others: Vec<&str> = settings_rules().filter(|r| r.id != rule.id && has(&rest, r)).map(|r| r.name).collect();
        let strip = |mut v: Value| {
            v.as_object_mut().map(|o| o.remove("statusLine"));
            v
        };
        let unchanged = strip(without_all(now)) == strip(without_all(old_value.clone()));
        if !others.is_empty() {
            let more = if unchanged { "" } else { " The file has other changes since the first rule; they stay." };
            (Some(pretty(&rest)), format!("Only this rule goes: {} stays on. The file goes back to exactly what it was when the last rule goes off.{more}", others.join(" and ")))
        } else if unchanged {
            (old, "The file goes back to exactly what it was before the rules.".into())
        } else {
            (Some(pretty(&rest)), "The file changed since the rule went on, so only the rule is taken out; the other changes stay.".into())
        }
    };
    Ok(Change { path, before, after, note })
}

/// writes a planned change, only if the file is still what the person saw
pub fn apply(folder: &Path, rule: &Rule, on: bool, seen: Option<&str>) -> Result<Change, String> {
    if rule.event == "pre-commit" {
        return git_apply(folder, on, seen);
    }
    if rule.event == "hermes" {
        return hermes_apply(on, seen);
    }
    let c = plan(folder, rule, on)?;
    if c.before.as_deref() != seen {
        return Err("The settings file changed since you looked. Look at the change again.".into());
    }
    if c.after == c.before {
        return Ok(c);
    }
    let dir = folder.join(".claude");
    if on {
        // the first rule on keeps the original; a later one keeps the same .bak, and never saves hi.ai's own file
        // (there was none before the first rule)
        let ours = c.before.as_deref().and_then(|t| serde_json::from_str::<Value>(t).ok()).is_some_and(|v| settings_rules().any(|r| has(&v, r)));
        if let (Some(b), false, false) = (&c.before, bak(folder).exists(), ours) {
            fs::write(bak(folder), b).map_err(|e| format!("Cannot keep a copy: {e}"))?;
        }
    }
    match &c.after {
        Some(t) => {
            crate::savefile::write(&c.path, t).map_err(|e| format!("Cannot write {}: {e}", c.path.display()))?;
        }
        None => {
            fs::remove_file(&c.path).map_err(|e| format!("Cannot remove {}: {e}", c.path.display()))?;
            // an empty .claude folder hi.ai made goes too
            let _ = fs::remove_dir(&dir);
        }
    }
    // the copy from before the first rule goes with the last hi.ai rule in the file
    let left = c.after.as_deref().and_then(|t| serde_json::from_str::<Value>(t).ok()).is_some_and(|v| settings_rules().any(|r| has(&v, r)));
    if !on && !left {
        let _ = fs::remove_file(bak(folder));
    }
    // safe write step 8: read the file back; it parses and holds the rule exactly when it should
    let back = fs::read_to_string(&c.path).ok().map(|t| serde_json::from_str::<Value>(&t).map(|v| has(&v, rule)));
    match back {
        Some(Ok(h)) if h == on => {}
        None if !on => {}
        _ => return Err(format!("hi.ai wrote {} but reading it back does not show the rule {}. Look at the file before you go on.", c.path.display(), if on { "on" } else { "off" })),
    }
    Ok(c)
}

fn find(id: &str) -> Result<&'static Rule, String> {
    RULES.iter().find(|r| r.id == id).ok_or_else(|| "There is no such rule.".into())
}

fn here() -> Result<PathBuf, String> {
    crate::projects::here().ok_or_else(|| "Pick a project in the menu first; rules are written into its folder.".into())
}

fn fail(e: String) -> Response {
    (StatusCode::BAD_REQUEST, Json(json!({"error": e}))).into_response()
}

fn agent_hooks_note(agent: &str, resolved: &crate::catalog::ResolvedAgentPlaces) -> Option<String> {
    match agent {
        "claude" => None,
        "hermes" => Some("Hermes sets its global hook in ~/.hermes/config.yaml; per-project .env blocking reads Block reading .env files below.".into()),
        _ => {
            let cat = crate::catalog::find(agent);
            let name = cat.as_ref().map_or(agent, |c| c.name);
            match (resolved.has_hooks, resolved.hooks.as_deref()) {
                (Some(false), _) => Some(format!("{} has no hooks. Git hooks still work for every agent.", name)),
                (_, Some(h)) => Some(format!("hi.ai sets agent hooks only for Claude Code and Hermes; set {} hooks in {}. Git hooks still work for every agent.", name, h)),
                _ => Some(format!("hi.ai does not know where {} sets its hooks. Git hooks still work for every agent.", name)),
            }
        }
    }
}

fn rule_shown(r: &Rule, agent: Option<&str>, hermes_bin: bool) -> bool {
    match agent {
        Some("claude") => r.event != "hermes",
        Some("hermes") => r.event == "hermes" || r.id == "no-env" || r.event == "pre-commit",
        Some(_) => r.event == "pre-commit",
        None => hermes_bin || r.event != "hermes",
    }
}

pub fn list_payload(agent: Option<&str>, folder: Option<&Path>, now: &Value, tracked: bool, git_on: bool, hermes_bin: bool, hermes_on: bool) -> Value {
    let on = |r: &Rule| match r.event {
        "pre-commit" => git_on,
        "hermes" => hermes_on,
        _ => has(now, r),
    };
    let rules: Vec<Value> =
        RULES.iter().filter(|r| rule_shown(r, agent, hermes_bin)).map(|r| json!({"id": r.id, "name": r.name, "why": r.why, "strength": r.strength, "agent": r.agent, "on": on(r)})).collect();
    let resolved = agent.map(crate::catalog::resolved_places);
    let hooks_file = match agent {
        Some("claude") | None => resolved.as_ref().and_then(|r| if r.own_hooks { r.hooks.clone() } else { None }).or_else(|| folder.map(file).map(|p| p.display().to_string())),
        Some("hermes") => resolved.as_ref().and_then(|r| if r.own_hooks { r.hooks.clone() } else { None }).or_else(|| Some("~/.hermes/config.yaml".into())),
        _ => resolved.as_ref().and_then(|r| r.hooks.clone()),
    };
    let rules_file = resolved.as_ref().and_then(|r| r.rules.clone());
    let hooks_note = match (agent, resolved.as_ref()) {
        (Some(a), Some(r)) => agent_hooks_note(a, r),
        _ => None,
    };
    let not_ignored = tracked && matches!(agent, None | Some("claude" | "hermes"));
    json!({
        "folder": folder,
        "file": hooks_file,
        "rules_file": rules_file,
        "not_ignored": not_ignored,
        "hooks_note": hooks_note,
        "rules": rules,
    })
}

/// the rules of the project the menu points at, each on or off, and whether git would commit the file
pub async fn list(Query(q): Query<HashMap<String, String>>) -> Response {
    let agent = q.get("agent").map(String::as_str).filter(|s| !s.is_empty());
    let Ok(folder) = here() else {
        return Json(list_payload(agent, None, &json!({}), false, false, false, false)).into_response();
    };
    let now: Value = fs::read_to_string(file(&folder)).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or(json!({}));
    let tracked = std::process::Command::new("git").arg("-C").arg(&folder).args(["check-ignore", "-q", ".claude/settings.local.json"]).status().map(|s| s.code() == Some(1)).unwrap_or(false);
    let git_on = hook_file(&folder).ok().and_then(|p| fs::read_to_string(p).ok()).is_some_and(|t| is_our_hook(&t));
    let hermes = crate::verify::installed("hermes", &std::env::var_os("PATH").unwrap_or_default());
    // shortcut: reads the default profile's file; a person on another Hermes profile sees "off" until S64 asks Hermes
    let hermes_file = std::env::var_os("HERMES_HOME").map_or_else(|| crate::budget::home_dir().join(".hermes"), PathBuf::from).join("config.yaml");
    let hermes_on = fs::read_to_string(hermes_file).is_ok_and(|t| t.contains(" rule no-env --hermes"));
    Json(list_payload(agent, Some(&folder), &now, tracked, git_on, hermes, hermes_on)).into_response()
}

#[derive(Deserialize)]
pub struct Req {
    rule: String,
    on: bool,
    /// the file's text as the person saw it in the preview; None when there was no file
    #[serde(default)]
    seen: Option<String>,
}

pub async fn preview(Json(r): Json<Req>) -> Response {
    match here().and_then(|f| plan(&f, find(&r.rule)?, r.on)) {
        Ok(c) => Json(json!({"file": c.path, "before": c.before, "after": c.after, "note": c.note})).into_response(),
        Err(e) => fail(e),
    }
}

pub async fn write(Json(r): Json<Req>) -> Response {
    match here().and_then(|f| apply(&f, find(&r.rule)?, r.on, r.seen.as_deref())) {
        Ok(c) => Json(json!({"file": c.path, "on": r.on, "note": c.note})).into_response(),
        Err(e) => fail(e),
    }
}

/// this module's routes; main.rs merges them into the listener, behind its doors
pub(crate) fn routes() -> axum::Router<std::sync::Arc<crate::App>> {
    use axum::routing::{get, post};
    axum::Router::new().route("/rules.json", get(list)).route("/rules/preview", post(preview)).route("/rules/write", post(write))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_usage_watch_listens_at_start_prompt_and_helper_and_an_old_install_is_replaced() {
        let r = RULES.iter().find(|r| r.id == "usage-watch").unwrap();
        let cmd = "'/bin/hi-ai' rule usage-watch";
        let old = json!({"hooks": {"SessionStart": [{"hooks": [{"type": "command", "command": cmd, "timeout": 5}]}]}});
        assert!(!has(&old, r), "an install from before S132 lacks the prompt and helper hooks");
        let v = with(old, r, cmd).unwrap();
        assert!(has(&v, r));
        assert_eq!(v["hooks"]["SessionStart"].as_array().unwrap().len(), 1, "not doubled");
        assert_eq!(v["hooks"]["PreToolUse"][0]["matcher"], "Agent");
        assert!(v["hooks"]["UserPromptSubmit"][0].get("matcher").is_none());
        assert!(without(v, r).get("hooks").is_none());
    }

    #[test]
    fn a_dotenv_file_is_caught_in_every_tool_but_its_examples_are_not() {
        let call = |input: Value| touches_env(&json!({"tool_name": "x", "tool_input": input}));
        assert!(call(json!({"file_path": "/p/.env"})) && call(json!({"file_path": "/p/config/.env.local"})));
        assert!(call(json!({"command": "cat .env | head"})) && call(json!({"command": "source ./.env.production && run"})));
        assert!(call(json!({"pattern": "KEY", "path": "/p", "glob": ".env*"})) && call(json!({"pattern": "**/.env"})));
        assert!(!call(json!({"file_path": "/p/.env.example"})) && !call(json!({"command": "cp .env.sample x"})));
        assert!(!call(json!({"file_path": "/p/src/environment.rs"})) && !call(json!({"command": "echo $ENV_NAME"})) && !call(json!({})));
    }

    #[test]
    fn the_commit_check_finds_key_shapes_and_private_words_but_never_shows_them() {
        // built at run time, so this file holds no key shape for the repo's own leak guard
        let k = |p: &str, n: usize| format!("{p}{}", "a1B2".repeat(n).chars().take(n).collect::<String>());
        for key in [k("sk-ant-", 30), k("ghp_", 36), k("AKIA", 0) + "ABCDEFGHIJ012345", k("AIza", 35), k("xoxb-", 12), k("github_pat_", 41)] {
            assert!(looks_like_key(&format!("let x = \"{key}\";")), "{}", &key[..4]);
        }
        assert!(looks_like_key(&format!("-----BEGIN OPENSSH {}-----", "PRIVATE KEY")));
        assert!(!looks_like_key("sk-short and ghp_tooshort and AKIAlower0000000000") && !looks_like_key("the task-list skips"));
        let words = vec!["bluefjord".to_string()];
        let diff = format!("+++ b/src/a.rs\n+let k = \"{}\";\n+++ b/notes.md\n+We met at BlueFjord.\n-removed BlueFjord line\n+++ b/bluefjord/x.txt\n+fine\n", k("sk-", 24));
        let (keys, privs) = leaks(&diff, &words);
        assert_eq!((keys, privs), (vec!["src/a.rs".to_string()], vec!["notes.md".to_string()]));
        let (_, p) = leaks("+++ b/bluefjord/x.txt\n+bluefjord again\n", &words);
        assert_eq!(p, ["(a path with a private word)"]);
    }

    #[test]
    fn the_stop_rule_finds_the_tests_and_blocks_only_on_a_failure() {
        let rule = find("tests-before-stop").unwrap();
        let v = with(json!({}), rule, "'x' rule tests-before-stop").unwrap();
        assert!(v["hooks"]["Stop"][0].get("matcher").is_none() && v["hooks"]["Stop"][0]["hooks"][0]["timeout"] == 600 && has(&v, rule));
        let d = crate::agent::tests::tmp("rules-stop");
        assert!(test_command(&d).is_none());
        fs::write(d.join("package.json"), r#"{"scripts":{"test":"echo \"Error: no test specified\" && exit 1"}}"#).unwrap();
        assert!(test_command(&d).is_none(), "npm init's placeholder is no tests");
        fs::write(d.join("package.json"), r#"{"scripts":{"test":"node t.js"}}"#).unwrap();
        assert_eq!(test_command(&d).unwrap(), ["npm", "test", "--silent"]);
        fs::write(d.join("Cargo.toml"), "").unwrap();
        assert_eq!(test_command(&d).unwrap()[0], "cargo");
        assert_eq!(tests_before_stop(&json!({"stop_hook_active": true, "cwd": d})), 0);
        #[cfg(unix)]
        {
            assert_eq!(run_tests(&d, &["sh", "-c", "echo ok"]), 0);
            assert_eq!(run_tests(&d, &["sh", "-c", "echo boom; exit 1"]), 2);
        }
        assert_eq!(run_tests(&d, &["hi-ai-no-such-tool"]), 1);
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn the_format_rule_formats_the_one_file_with_the_projects_own_tools() {
        let d = crate::agent::tests::tmp("rules-fmt");
        fs::write(d.join("Cargo.toml"), "[package]\nname = \"x\"\nedition = \"2024\"\n").unwrap();
        fs::create_dir_all(d.join("src")).unwrap();
        let f = d.join("src/lib.rs");
        assert_eq!(formatters(&f)[0], ["rustfmt", "--edition", "2024"]);
        assert!(formatters(&d.join("notes.txt")).is_empty() && formatters(&d.join("web/a.ts")).is_empty(), "no prettier in the project: nothing");
        fs::create_dir_all(d.join("node_modules/.bin")).unwrap();
        fs::write(d.join("node_modules/.bin/prettier"), "").unwrap();
        assert_eq!(formatters(&d.join("web/a.ts"))[0][1], "--write");
        // the real rustfmt (tools/ci needs it anyway)
        fs::write(&f, "fn  main( ){let x=1;}\n").unwrap();
        assert_eq!(format_after_edit(&json!({"tool_input": {"file_path": f}})), 0);
        assert_eq!(fs::read_to_string(&f).unwrap(), "fn main() {\n    let x = 1;\n}\n");
        fs::write(&f, "fn (\n").unwrap();
        assert_eq!(format_after_edit(&json!({"tool_input": {"file_path": f}})), 1);
        assert_eq!(fs::read_to_string(&f).unwrap(), "fn (\n");
        assert_eq!(format_after_edit(&json!({"tool_input": {"file_path": d.join("a.unknown")}})), 0);
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn hermes_is_blocked_only_in_projects_where_the_rule_is_on() {
        let d = crate::agent::tests::tmp("rules-hermes");
        let (p, other) = (d.join("proj"), d.join("other"));
        fs::create_dir_all(p.join("src")).unwrap();
        fs::create_dir_all(&other).unwrap();
        apply(&p, &RULES[0], true, None).unwrap();
        assert!(rule_on_here(&json!({"cwd": p.join("src")})) && !rule_on_here(&json!({"cwd": other})));
        assert!(rule_on_here(&json!({"cwd": other, "tool_input": {"path": p.join(".env")}})), "an absolute path names the project");
        assert!(touches_env(&json!({"tool_name": "search_files", "tool_input": {"pattern": "KEY", "file_glob": ".env*"}})));
        assert!(hermes_ours(&hermes_entry()) && hermes_entry().get("fail_closed").is_none());
        let _ = fs::remove_dir_all(&d);
    }

    /// against a real Hermes, only in a throwaway home: HIAI_HERMES_TEST=1 HERMES_HOME=<empty scratch dir> cargo test
    /// hermes_round -- --ignored
    #[test]
    #[ignore]
    fn hermes_round_trip_keeps_the_persons_hooks_and_bytes() {
        let home = PathBuf::from(std::env::var("HERMES_HOME").expect("HERMES_HOME"));
        assert!(std::env::var("HIAI_HERMES_TEST").is_ok() && !home.starts_with(crate::budget::home_dir().join(".hermes")), "never the real Hermes");
        let cfg = home.join("config.yaml");
        let mine = "# my notes\nmodel:\n  default: x\nhooks:\n  pre_tool_call:\n  - command: /bin/true\n";
        fs::write(&cfg, mine).unwrap();
        let c = hermes_plan(true).unwrap();
        apply(Path::new("."), &RULES[4], true, c.before.as_deref()).unwrap();
        let after = hermes_hooks(true).unwrap();
        assert!(after.len() == 2 && after[0]["command"] == "/bin/true" && hermes_ours(&after[1]), "{after:?}");
        let c = hermes_plan(false).unwrap();
        apply(Path::new("."), &RULES[4], false, c.before.as_deref()).unwrap();
        assert_eq!(fs::read_to_string(&cfg).unwrap(), mine);
        assert!(!cfg.with_extension("yaml.hi-ai.bak").exists() && !cfg.with_extension("yaml.hi-ai.on").exists());
    }

    #[test]
    fn the_commit_hook_goes_in_and_out_and_never_over_a_foreign_one() {
        let rule = &RULES[1];
        let d = crate::agent::tests::tmp("rules-git");
        assert!(apply(&d, rule, true, None).is_err(), "not a repository");
        assert!(std::process::Command::new("git").arg("-C").arg(&d).args(["init", "-q"]).status().unwrap().success());
        let hook = hook_file(&d).unwrap();
        let c = apply(&d, rule, true, None).unwrap();
        let text = fs::read_to_string(&hook).unwrap();
        assert!(is_our_hook(&text) && c.after.as_deref() == Some(text.as_str()));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(fs::metadata(&hook).unwrap().permissions().mode() & 0o111, 0o111);
        }
        assert!(apply(&d, rule, false, None).is_err(), "a stale look is refused");
        apply(&d, rule, false, Some(&text)).unwrap();
        assert!(!hook.exists());
        // a hook someone else wrote stays, on or off
        fs::write(&hook, "#!/bin/sh\nnpm test\n").unwrap();
        assert!(plan(&d, rule, true).err().unwrap_or_default().contains("hi.ai did not write it"));
        assert!(apply(&d, rule, false, Some("#!/bin/sh\nnpm test\n")).is_err());
        assert_eq!(fs::read_to_string(&hook).unwrap(), "#!/bin/sh\nnpm test\n");
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn two_rules_off_in_either_order_give_the_old_bytes_back() {
        let (a, b) = (find("no-env").unwrap(), find("tests-before-stop").unwrap());
        for (first, second) in [(a, b), (b, a)] {
            let d = crate::agent::tests::tmp("rules-two");
            fs::create_dir_all(d.join(".claude")).unwrap();
            let mine = "{\"permissions\":{\"allow\":[\"Bash(ls)\"]},\"model\":\"opus\"}";
            fs::write(file(&d), mine).unwrap();
            let now = || fs::read_to_string(file(&d)).ok();
            apply(&d, a, true, now().as_deref()).unwrap();
            let c = apply(&d, b, true, now().as_deref()).unwrap();
            assert!(c.note.contains("still keeps the file from before its first rule"), "{}", c.note);
            let c = apply(&d, first, false, now().as_deref()).unwrap();
            assert!(c.note.contains(&format!("{} stays on", second.name)) && !c.note.contains("changed since"), "{}", c.note);
            assert!(bak(&d).exists(), "the .bak stays while a hi.ai rule is on");
            let c = apply(&d, second, false, now().as_deref()).unwrap();
            assert_eq!(now().as_deref(), Some(mine), "{}", c.note);
            assert!(!bak(&d).exists());
            // no file at first: it is gone again at the end, the .claude folder too
            fs::remove_file(file(&d)).unwrap();
            fs::remove_dir(d.join(".claude")).unwrap();
            assert!(apply(&d, a, true, None).unwrap().note.starts_with("A new file"));
            apply(&d, b, true, now().as_deref()).unwrap();
            apply(&d, first, false, now().as_deref()).unwrap();
            apply(&d, second, false, now().as_deref()).unwrap();
            assert!(!file(&d).exists() && !d.join(".claude").exists());
            let _ = fs::remove_dir_all(&d);
        }
    }

    #[test]
    fn on_then_off_leaves_the_file_byte_for_byte_as_before() {
        let rule = &RULES[0];
        let d = crate::agent::tests::tmp("rules");
        // no file before: on writes one, off removes it and the .claude folder it made
        let c = apply(&d, rule, true, None).unwrap();
        assert!(c.after.as_deref().unwrap().contains(" rule no-env") && file(&d).exists() && !bak(&d).exists());
        let seen = fs::read_to_string(file(&d)).ok();
        let off = apply(&d, rule, false, seen.as_deref()).unwrap();
        assert!(
            !file(&d).exists() && !d.join(".claude").exists(),
            "{:?} {} {:?}",
            off.after,
            off.note,
            fs::read_dir(d.join(".claude")).map(|r| r.filter_map(|e| e.ok()).map(|e| e.file_name()).collect::<Vec<_>>())
        );
        // a file with its own odd layout: the same bytes come back
        fs::create_dir_all(d.join(".claude")).unwrap();
        let mine = "{\"permissions\":{\"allow\":[\"Bash(ls)\"]},   \"hooks\":{\"Stop\":[]}}";
        fs::write(file(&d), mine).unwrap();
        apply(&d, rule, true, Some(mine)).unwrap();
        assert_eq!(fs::read_to_string(bak(&d)).unwrap(), mine);
        let on = fs::read_to_string(file(&d)).unwrap();
        assert!(on.contains("Bash(ls)") && has(&serde_json::from_str(&on).unwrap(), rule));
        // a stale look is refused
        assert!(apply(&d, rule, false, Some(mine)).is_err());
        apply(&d, rule, false, Some(&on)).unwrap();
        assert_eq!(fs::read_to_string(file(&d)).unwrap(), mine);
        assert!(!bak(&d).exists());
        // changed by someone else while on: only the rule goes, their change stays
        apply(&d, rule, true, Some(mine)).unwrap();
        let mut v: Value = serde_json::from_str(&fs::read_to_string(file(&d)).unwrap()).unwrap();
        v["model"] = json!("opus");
        let edited = pretty(&v);
        fs::write(file(&d), &edited).unwrap();
        let c = apply(&d, rule, false, Some(&edited)).unwrap();
        let after: Value = serde_json::from_str(c.after.as_deref().unwrap()).unwrap();
        assert!(!has(&after, rule) && after["model"] == "opus" && after["permissions"]["allow"][0] == "Bash(ls)", "{after}");
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn the_usage_tap_replaces_the_status_line_and_off_gives_the_old_one_back() {
        let tap = find("usage-tap").unwrap();
        let noenv = find("no-env").unwrap();
        let d = crate::agent::tests::tmp("rules-tap");
        // no file before: the new file holds only the tap, off removes the file again
        let c = apply(&d, tap, true, None).unwrap();
        let v: Value = serde_json::from_str(c.after.as_deref().unwrap()).unwrap();
        assert!(v["statusLine"]["command"].as_str().unwrap().ends_with("' usage-tap") && v["statusLine"]["type"] == "command" && v.as_object().unwrap().len() == 1, "{v}");
        let seen = fs::read_to_string(file(&d)).ok();
        apply(&d, tap, false, seen.as_deref()).unwrap();
        assert!(!file(&d).exists());
        // the person's own status line, with its padding: kept in the .bak, spacing carried over, same bytes back
        fs::create_dir_all(d.join(".claude")).unwrap();
        let mine = "{\"statusLine\":  {\"type\":\"command\",\"command\":\"my-line --x\",\"padding\":2},\"model\":\"opus\"}";
        fs::write(file(&d), mine).unwrap();
        let shown = plan(&d, tap, true).unwrap();
        assert!(shown.after.as_deref().unwrap().contains("usage-tap") && !shown.after.as_deref().unwrap().contains("my-line") && shown.after.as_deref().unwrap().contains("\"padding\": 2"));
        apply(&d, tap, true, Some(mine)).unwrap();
        assert_eq!(fs::read_to_string(bak(&d)).unwrap(), mine);
        // a second rule on and the tap off: the status line is back, the other rule stays, the .bak stays
        let on = fs::read_to_string(file(&d)).unwrap();
        apply(&d, noenv, true, Some(&on)).unwrap();
        let both = fs::read_to_string(file(&d)).unwrap();
        let c = apply(&d, tap, false, Some(&both)).unwrap();
        let after: Value = serde_json::from_str(c.after.as_deref().unwrap()).unwrap();
        assert_eq!((after["statusLine"]["command"].as_str(), has(&after, noenv), bak(&d).exists()), (Some("my-line --x"), true, true), "{after}");
        // the last rule off: the original bytes
        let now = fs::read_to_string(file(&d)).unwrap();
        apply(&d, noenv, false, Some(&now)).unwrap();
        assert_eq!(fs::read_to_string(file(&d)).unwrap(), mine);
        assert!(!bak(&d).exists());
        // the tap on, then off first: the status line is back at once and the file is the old bytes
        apply(&d, tap, true, Some(mine)).unwrap();
        let on = fs::read_to_string(file(&d)).unwrap();
        apply(&d, tap, false, Some(&on)).unwrap();
        assert_eq!(fs::read_to_string(file(&d)).unwrap(), mine);
        // a status line added while another rule is on is not in the copy: refused, nothing is lost
        apply(&d, noenv, true, Some(mine)).unwrap();
        let mut v: Value = serde_json::from_str(&fs::read_to_string(file(&d)).unwrap()).unwrap();
        v["statusLine"] = json!({"type": "command", "command": "newer"});
        let edited = pretty(&v);
        fs::write(file(&d), &edited).unwrap();
        assert!(plan(&d, tap, true).err().is_some_and(|e| e.contains("not kept a copy")));
        assert_eq!(fs::read_to_string(file(&d)).unwrap(), edited);
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn rules_list_adapts_to_picked_agent_with_no_dead_switches() {
        let proj = Path::new("/tmp/proj");
        let empty = json!({});
        // Claude Code gets its 3 hooks, the usage tap, the usage watch and the git hook
        let c = list_payload(Some("claude"), Some(proj), &empty, true, false, true, false);
        let c_ids: Vec<&str> = c["rules"].as_array().unwrap().iter().map(|r| r["id"].as_str().unwrap()).collect();
        assert_eq!(c_ids, ["no-env", "leak-guard", "tests-before-stop", "format-after-edit", "usage-tap", "usage-watch"]);
        assert!(c["hooks_note"].is_null());
        // Hermes gets its hook, per-project no-env gate, and git hook (no Claude Stop/PostToolUse switches)
        let h = list_payload(Some("hermes"), Some(proj), &empty, true, false, true, true);
        let h_ids: Vec<&str> = h["rules"].as_array().unwrap().iter().map(|r| r["id"].as_str().unwrap()).collect();
        assert_eq!(h_ids, ["no-env", "leak-guard", "hermes"]);
        assert_eq!(h["file"], "~/.hermes/config.yaml");
        // An agent with no hooks (Aider) gets only the git hook and a one-line explanation
        let a = list_payload(Some("aider"), Some(proj), &empty, true, true, true, false);
        let a_ids: Vec<&str> = a["rules"].as_array().unwrap().iter().map(|r| r["id"].as_str().unwrap()).collect();
        assert_eq!(a_ids, ["leak-guard"]);
        assert_eq!(a["not_ignored"], false);
        assert!(a["hooks_note"].as_str().unwrap().contains("Aider has no hooks"));
        // An agent with its own hooks outside hi.ai (Codex) gets only the git hook + its own hooks file noted
        let x = list_payload(Some("codex"), Some(proj), &empty, false, false, false, false);
        let x_ids: Vec<&str> = x["rules"].as_array().unwrap().iter().map(|r| r["id"].as_str().unwrap()).collect();
        assert_eq!(x_ids, ["leak-guard"]);
        assert!(x["hooks_note"].as_str().unwrap().contains("~/.codex/hooks.json"));
    }
}
