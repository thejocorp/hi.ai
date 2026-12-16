//! The setup and health helper (step S21): one table of the outside tools hi.ai uses, a health report over
//! the config, and a page and CLI that show what is missing, what it costs, and how to install it.
//! An install command comes only from the table below, by tool id, and runs in a hi.ai terminal after a yes.

use crate::{agent, brain, term, App};
use axum::{
    extract::{Path, Query, State},
    http::StatusCode,
    response::{IntoResponse, Response},
    Json,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    ffi::OsStr,
    fs,
    io::Read,
    path::{Path as FsPath, PathBuf},
    process::{Child, Command, ExitStatus, Stdio},
    sync::Arc,
    time::{Duration, Instant},
};

const TRIES: u32 = 3;
const WAIT: Duration = Duration::from_millis(500);
const USAGE_LIMIT: Duration = Duration::from_secs(10);

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Family {
    Debian,
    Ubuntu,
    Arch,
    Fedora,
    /// a Linux system with no package command in hi.ai's tables: only the commands that fit every Linux apply
    Linux,
    Other,
    MacOs,
    Windows,
}

const FAMILIES: [(Family, &str); 8] = [
    (Family::Debian, "debian"),
    (Family::Ubuntu, "ubuntu"),
    (Family::Arch, "arch"),
    (Family::Fedora, "fedora"),
    (Family::Linux, "linux"),
    (Family::Other, "other"),
    (Family::MacOs, "macos"),
    (Family::Windows, "windows"),
];

impl Family {
    pub fn name(self) -> &'static str {
        match self {
            Family::Debian => "Debian (apt)",
            Family::Ubuntu => "Ubuntu (apt)",
            Family::Arch => "Arch (pacman)",
            Family::Fedora => "Fedora (dnf)",
            Family::Linux => "Linux",
            Family::Other => "an unknown system",
            Family::MacOs => "macOS (Homebrew)",
            Family::Windows => "Windows",
        }
    }
    pub fn id(self) -> &'static str {
        FAMILIES.iter().find(|(f, _)| *f == self).map_or("other", |(_, id)| id)
    }
    fn from_id(id: &str) -> Option<Family> {
        // Linux is what detection says of a system with no package command; a person picks a named system, never that
        FAMILIES.iter().find(|(f, i)| *i == id && *f != Family::Linux).map(|(f, _)| *f)
    }
}

/// the install family of a platform report, chosen by the package manager the detection found (S103)
fn family_for(p: &crate::platform::Platform) -> Family {
    use crate::platform::Os;
    match (p.os, p.package_manager.as_deref()) {
        (Os::Macos, _) => Family::MacOs,
        (Os::Windows, _) => Family::Windows,
        (Os::Linux, Some("apt-get")) if p.family_chain.iter().any(|w| w == "ubuntu") => Family::Ubuntu,
        (Os::Linux, Some("apt-get")) => Family::Debian,
        (Os::Linux, Some("dnf")) => Family::Fedora,
        (Os::Linux, Some("pacman")) => Family::Arch,
        (Os::Linux, _) => Family::Linux,
        _ => Family::Other,
    }
}

/// what the platform detection reads on this computer, once per run
fn here() -> &'static crate::platform::Platform {
    static HERE: std::sync::OnceLock<crate::platform::Platform> = std::sync::OnceLock::new();
    HERE.get_or_init(crate::platform::answer)
}

/// what this computer says it is
pub fn detected() -> Family {
    family_for(here())
}

fn system_path() -> PathBuf {
    crate::agent::config_dir().join("system.json")
}

/// the system the person picked first on the Setup page
fn chosen() -> Option<Family> {
    let v: Value = serde_json::from_str(&fs::read_to_string(system_path()).ok()?).ok()?;
    Family::from_id(v["system"].as_str()?)
}

/// the picked system, else the detected one; install commands follow it
pub fn family() -> Family {
    chosen().unwrap_or_else(detected)
}

#[derive(Deserialize)]
pub struct SystemReq {
    system: String,
}

/// the first Setup step: which system this is
async fn set_system(Json(r): Json<SystemReq>) -> Response {
    let Some(f) = Family::from_id(&r.system) else { return fail(StatusCode::BAD_REQUEST, "That is not a system hi.ai knows.") };
    let p = system_path();
    let saved = p.parent().map_or(Ok(()), fs::create_dir_all).and_then(|_| fs::write(&p, json!({"system": f.id()}).to_string()));
    match saved {
        Ok(()) => Json(json!({"system": f.id(), "name": f.name()})).into_response(),
        Err(e) => fail(StatusCode::INTERNAL_SERVER_ERROR, &format!("Cannot save the system: {e}")),
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Group {
    Core,
    Agent,
    Optional,
}

struct Tool {
    id: &'static str,
    name: &'static str,
    group: Group,
    required: bool,
    /// an environment variable that names the command (or the address, for SearXNG)
    env: &'static str,
    /// command names looked up on PATH, first hit wins
    bins: &'static [&'static str],
    feature: &'static str,
    without: &'static str,
    /// where the tool's own install instructions are
    page: &'static str,
    note: &'static str,
    /// the install command for this system family; None when no command is confirmed from the tool's own docs
    install: fn(Family) -> Option<&'static str>,
}

fn git_cmd(f: Family) -> Option<&'static str> {
    // source: https://git-scm.com/install/linux
    match f {
        Family::Debian | Family::Ubuntu => Some("sudo apt-get install git"),
        Family::Fedora => Some("sudo dnf install git"),
        Family::Arch => Some("sudo pacman -S git"),
        // source: https://git-scm.com/install/mac and https://git-scm.com/install/windows
        Family::MacOs => Some("brew install git"),
        Family::Windows => Some("winget install --id Git.Git -e --source winget"),
        Family::Linux | Family::Other => None,
    }
}

fn chromium_cmd(f: Family) -> Option<&'static str> {
    // package names confirmed on https://packages.debian.org/trixie/chromium, https://archlinux.org/packages/extra/x86_64/chromium/
    // and https://packages.fedoraproject.org/pkgs/chromium/chromium/. Ubuntu ships Chromium only as a snap, so no command there.
    match f {
        Family::Debian => Some("sudo apt-get install chromium"),
        Family::Fedora => Some("sudo dnf install chromium"),
        Family::Arch => Some("sudo pacman -S chromium"),
        Family::Ubuntu | Family::Linux | Family::Other | Family::MacOs | Family::Windows => None,
    }
}

/// Binary only, with the release's SHA-256 check, never the tool's installer script (it writes into your agents' configs).
/// Archive names, the checksums.txt file and `sha256sum -c` are from https://github.com/DeusData/codebase-memory-mcp (README, Installation and SECURITY.md, Verification).
const CBM_CMD: &str = "set -e; case \"$(uname -m)\" in x86_64) a=amd64;; aarch64|arm64) a=arm64;; *) echo 'No release archive for this CPU.'; exit 1;; esac; \
f=codebase-memory-mcp-linux-$a.tar.gz; u=https://github.com/DeusData/codebase-memory-mcp/releases/latest/download; d=$(mktemp -d); cd \"$d\"; \
curl -fsSLO \"$u/$f\"; curl -fsSLO \"$u/checksums.txt\"; grep -E \" \\*?$f\\$\" checksums.txt | sha256sum -c -; \
tar -xzf \"$f\" codebase-memory-mcp; mkdir -p ~/.local/bin; mv codebase-memory-mcp ~/.local/bin/; cd; rm -rf \"$d\"; ~/.local/bin/codebase-memory-mcp --version";

/// Official installer scripts that check the sha256 of what they download against the vendor's release manifest
/// (read 14 Nov 2026, fetched, not run). Only these run piped to a shell, and only after the person said yes to the line.
const CHECKED_SCRIPTS: &[&str] = &["curl -fsSL https://claude.ai/install.sh | bash"];

/// an agent's own sign-in, from its --help on 14 Nov 2026; the others sign in on their first start
// gh: its own help names `gh auth login` (checked 17 Nov 2026), the GitHub sign-in of the Git step
const SIGNIN: &[(&str, &[&str])] = &[("claude", &["claude", "auth", "login"]), ("hermes", &["hermes", "setup"]), ("gh", &["gh", "auth", "login"])];

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize)]
#[serde(rename_all = "snake_case")]
enum SignState {
    SignedIn,
    SignedOut,
    NotKnown,
}

impl SignState {
    fn verified(self) -> Option<bool> {
        match self {
            SignState::SignedIn => Some(true),
            SignState::SignedOut => Some(false),
            SignState::NotKnown => None,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum CheckKind {
    None,
    CodexStatus,
    JsonLoggedIn,
    // shortcut: opencode has no status command and its signed-in output has not been seen on a signed-in machine yet;
    // only "No authenticated integrations" with exit 0 maps to signed_out and everything else stays not_known
    OpenCodeList,
}

/// turns a status command's exit code and non-secret first words into a sign-in state
fn state_from(kind: CheckKind, exit_code: Option<i32>, first_words: &str) -> SignState {
    match kind {
        CheckKind::None => SignState::NotKnown,
        CheckKind::CodexStatus => match exit_code {
            Some(0) => SignState::SignedIn,
            Some(1) if first_words.trim_start().starts_with("Not logged in") => SignState::SignedOut,
            _ => SignState::NotKnown,
        },
        CheckKind::JsonLoggedIn => {
            if exit_code.is_none() {
                return SignState::NotKnown;
            }
            match serde_json::from_str::<Value>(first_words).ok().and_then(|v| v["loggedIn"].as_bool()) {
                Some(true) => SignState::SignedIn,
                Some(false) => SignState::SignedOut,
                None => SignState::NotKnown,
            }
        }
        // shortcut: opencode has no status command and its signed-in output has not been seen on a signed-in machine yet;
        // only "No authenticated integrations" with exit 0 maps to signed_out and everything else stays not_known
        CheckKind::OpenCodeList => {
            if exit_code != Some(0) {
                return SignState::NotKnown;
            }
            if first_words.trim_start().starts_with("No authenticated integrations") {
                SignState::SignedOut
            } else {
                SignState::NotKnown
            }
        }
    }
}

/// S64: what hi.ai can see of an agent's sign-in, read on this computer and in each agent's --help:
/// its settings files, its saved sign-in (only whether the file is there, never what it holds), the variables that
/// sign it in, and its own status command. Paths are under the home folder.
struct SignFacts {
    id: &'static str,
    config: &'static [&'static str],
    creds: &'static [&'static str],
    env: &'static [&'static str],
    check: &'static [&'static str],
    kind: CheckKind,
}

// shortcut: six agents in the table; others on PATH show only their program until their --help is checked
const SIGN_FACTS: &[SignFacts] = &[
    SignFacts {
        id: "claude",
        config: &[".claude.json", ".claude/settings.json"],
        creds: &[".claude/.credentials.json"],
        env: &["ANTHROPIC_API_KEY", "ANTHROPIC_AUTH_TOKEN"],
        check: &["claude", "auth", "status", "--json"],
        kind: CheckKind::JsonLoggedIn,
    },
    SignFacts { id: "codex", config: &[], creds: &[], env: &[], check: &["codex", "login", "status"], kind: CheckKind::CodexStatus },
    SignFacts { id: "opencode", config: &[], creds: &[], env: &[], check: &["opencode", "auth", "list"], kind: CheckKind::OpenCodeList },
    // `gemini --help` has no status command
    SignFacts { id: "gemini", config: &[], creds: &[], env: &[], check: &[], kind: CheckKind::None },
    // `agy --help` has no auth or status command
    SignFacts { id: "agy", config: &[], creds: &[], env: &[], check: &[], kind: CheckKind::None },
    // `hermes auth status` needs a provider id, so hi.ai cannot ask it in general
    SignFacts { id: "hermes", config: &[".hermes/config.yaml"], creds: &[".hermes/auth.json", ".hermes/.env"], env: &[], check: &[], kind: CheckKind::None },
];

/// one row per agent found on PATH: binary, settings, sign-in file seen and the agent's own status command
fn sign_rows(home: &FsPath, path: &OsStr, env: impl Fn(&str) -> bool) -> Vec<Value> {
    sign_rows_within(home, path, env, 5)
}

/// the agents whose own status command says they are signed out, with no variable that signs them in
pub(crate) fn signed_out(path: &OsStr) -> Vec<String> {
    signed_out_of(&sign_rows_within(&crate::budget::home_dir(), path, |k| std::env::var_os(k).is_some_and(|v| !v.is_empty()), 2))
}

fn signed_out_of(rows: &[Value]) -> Vec<String> {
    rows.iter().filter(|r| r["state"] == "signed_out" && r["credentials"] != "variable").filter_map(|r| r["id"].as_str().map(String::from)).collect()
}

// shortcut: the status commands run in hi.ai's own environment (its HOME and variables); a tool signed in under another
// home or config folder reads as signed out here, upgrade when Setup can ask the environment the terminals get
fn sign_rows_within(home: &FsPath, path: &OsStr, env: impl Fn(&str) -> bool, secs: u64) -> Vec<Value> {
    let hermes = std::env::var_os("HERMES_HOME").map(PathBuf::from);
    let at = |rel: &str| match (rel.strip_prefix(".hermes/"), &hermes) {
        (Some(r), Some(h)) => h.join(r),
        _ => home.join(rel),
    };
    let mut rows = vec![];
    for c in crate::catalog::all().into_iter().filter(|c| c.group != crate::catalog::Group::Shell) {
        let Some(bin) = crate::verify::installed(c.bin, path).then(|| on_path(c.bin, path)).flatten() else { continue };
        let f = SIGN_FACTS.iter().find(|f| f.id == c.bin);
        let config = f.filter(|f| !f.config.is_empty()).map(|f| f.config.iter().any(|p| at(p).exists()));
        let creds = f.filter(|f| !f.creds.is_empty() || !f.env.is_empty()).map(|f| {
            if f.creds.iter().any(|p| at(p).exists()) {
                "file"
            } else if f.env.iter().any(|e| env(e)) {
                "variable"
            } else {
                "none"
            }
        });
        let check = f.filter(|f| !f.check.is_empty() && f.kind != CheckKind::None);
        let state = match check {
            None => SignState::NotKnown,
            Some(f) => {
                let mut c = std::process::Command::new(&bin);
                // codex prints its "Not logged in" on stderr (measured); the other tools answer on stdout
                let both = f.kind == CheckKind::CodexStatus;
                c.args(&f.check[1..]).stdin(std::process::Stdio::null()).stderr(if both { std::process::Stdio::piped() } else { std::process::Stdio::null() });
                match output_within(c, secs) {
                    None => SignState::NotKnown,
                    Some(o) => {
                        let out = String::from_utf8_lossy(&o.stdout);
                        let err = String::from_utf8_lossy(&o.stderr);
                        let words = if out.trim().is_empty() { err } else { out };
                        state_from(f.kind, o.status.code(), &words)
                    }
                }
            }
        };
        rows.push(json!({
            "id": c.bin,
            "name": c.name,
            "binary": tilde(&bin),
            "config": config,
            "credentials": creds,
            "state": state,
            "verified": state.verified(),
            "how": check.map(|f| f.check.join(" ")),
            "can_sign_in": SIGNIN.iter().any(|s| s.0 == c.bin),
        }));
    }
    rows
}

/// a short command's output, or None when it does not start or takes longer than `secs` (killing and waiting on timeout)
pub(crate) fn output_within(mut c: std::process::Command, secs: u64) -> Option<std::process::Output> {
    c.stdout(std::process::Stdio::piped());
    // its own process group, so what the program starts can be ended with it (wait_child on a timeout, and below)
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut c, 0);
    // a program written a moment ago is "text file busy" while a process another thread is starting still holds it
    // open for writing, between its fork and its exec (seen in the unit tests, 14 Nov); that passes within milliseconds
    let mut tries = 0;
    let mut child = loop {
        match c.spawn() {
            Err(e) if e.kind() == std::io::ErrorKind::ExecutableFileBusy && tries < 20 => {
                tries += 1;
                std::thread::sleep(Duration::from_millis(25));
            }
            r => break r.ok()?,
        }
    };
    let out = child.stdout.take()?;
    let read = |mut r: Box<dyn std::io::Read + Send>| {
        let (done, text) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let mut buf = Vec::new();
            let _ = std::io::Read::take(&mut r, 1 << 20).read_to_end(&mut buf);
            let _ = done.send(buf);
        });
        text
    };
    let reader = read(Box::new(out));
    // stderr only when the caller piped it
    let err_reader = child.stderr.take().map(|e| read(Box::new(e)));
    let status = wait_child(&mut child, Duration::from_secs(secs))?;
    // A program it started and left behind holds the pipe open, and the read would wait for that program: after a
    // moment the rest of the group is ended, and then the read ends too.
    // shortcut: on Windows a leader that is gone leaves no tree to end, so a held pipe there gives None after the wait; a job object is the upgrade
    let held = Duration::from_secs(2);
    let ended = |_| {
        term::kill_leftovers(child.id());
        reader.recv_timeout(held)
    };
    let stdout = reader.recv_timeout(held).or_else(ended).ok()?;
    let stderr = err_reader.and_then(|r| r.recv_timeout(held).ok()).unwrap_or_default();
    Some(std::process::Output { status, stdout, stderr })
}

async fn signin_state() -> Response {
    let path = std::env::var_os("PATH").unwrap_or_default();
    let rows = tokio::task::spawn_blocking(move || sign_rows(&crate::budget::home_dir(), &path, |k| std::env::var_os(k).is_some_and(|v| !v.is_empty()))).await.unwrap_or_default();
    Json(json!({"agents": rows})).into_response()
}

const NPM_NOTE: &str = "Needs npm. If npm cannot write its global folder, follow the install page instead.";

/// every program name the checks list knows, for the verify routes' allow-list
pub(crate) fn tool_bins() -> impl Iterator<Item = &'static str> {
    TOOLS.iter().flat_map(|t| t.bins.iter().copied())
}

const TOOLS: &[Tool] = &[
    Tool {
        id: "git",
        name: "git",
        group: Group::Core,
        required: true,
        env: "",
        bins: &["git"],
        feature: "The board gives every task its own branch and worktree, and Review shows the diff.",
        without: "The board cannot start a task. Graphs and the idea box still run.",
        page: "https://git-scm.com/install/linux",
        note: "",
        install: git_cmd,
    },
    Tool {
        id: "claude",
        name: "claude (Claude Code)",
        group: Group::Agent,
        required: false,
        env: "",
        bins: &["claude"],
        feature: "A CLI agent for graph nodes, the idea box and the board.",
        without: "hi.ai runs with --dry on canned answers.",
        page: "https://code.claude.com/docs/en/setup",
        note: "",
        // source: https://code.claude.com/docs/en/setup (native install); no Node needed
        install: |f| Some(if f == Family::MacOs { "brew install --cask claude-code" } else { CHECKED_SCRIPTS[0] }),
    },
    Tool {
        id: "codex",
        name: "codex",
        group: Group::Agent,
        required: false,
        env: "",
        bins: &["codex"],
        feature: "A CLI agent for graph nodes, the idea box and the board.",
        without: "hi.ai runs with --dry on canned answers.",
        page: "https://github.com/openai/codex",
        note: NPM_NOTE,
        // source: https://github.com/openai/codex README
        install: |_| Some("npm install -g @openai/codex"),
    },
    Tool {
        id: "gemini",
        name: "gemini (Gemini CLI)",
        group: Group::Agent,
        required: false,
        env: "",
        bins: &["gemini"],
        feature: "A CLI agent for graph nodes, the idea box and the board.",
        without: "hi.ai runs with --dry on canned answers.",
        page: "https://github.com/google-gemini/gemini-cli",
        note: NPM_NOTE,
        // source: https://github.com/google-gemini/gemini-cli README
        install: |_| Some("npm install -g @google/gemini-cli"),
    },
    Tool {
        id: "agy",
        name: "agy (Antigravity CLI)",
        group: Group::Agent,
        required: false,
        env: "",
        bins: &["agy"],
        feature: "A CLI agent for graph nodes, the idea box and the board. The job table's Gemini models run through it.",
        without: "The jobs that pick a Gemini model take their next candidate.",
        page: "https://antigravity.google/docs",
        note: "",
        // no install command is confirmed from Antigravity's own docs yet; the page shows how
        install: |_| None,
    },
    Tool {
        id: "opencode",
        name: "opencode",
        group: Group::Agent,
        required: false,
        env: "",
        bins: &["opencode"],
        feature: "A CLI agent for graph nodes, the idea box and the board.",
        without: "hi.ai runs with --dry on canned answers.",
        // its documented install is a script piped to a shell, so no command here
        page: "https://github.com/anomalyco/opencode",
        note: "",
        install: |_| None,
    },
    Tool {
        id: "aider",
        name: "aider",
        group: Group::Agent,
        required: false,
        env: "",
        bins: &["aider"],
        feature: "A CLI agent for graph nodes, the idea box and the board.",
        without: "hi.ai runs with --dry on canned answers.",
        // its documented installs are a script or pip, which Debian blocks outside a venv, so no command here
        page: "https://aider.chat/docs/install.html",
        note: "",
        install: |_| None,
    },
    Tool {
        id: "hermes",
        name: "hermes (Hermes Agent)",
        group: Group::Agent,
        required: false,
        env: "",
        bins: &["hermes"],
        feature: "A CLI agent for graph nodes, the idea box and the board.",
        without: "hi.ai runs with --dry on canned answers.",
        // its documented install is a script piped to a shell, so no command here
        page: "https://github.com/NousResearch/hermes-agent",
        note: "",
        install: |_| None,
    },
    Tool {
        id: "codebase-memory-mcp",
        name: "codebase-memory-mcp",
        group: Group::Optional,
        required: false,
        env: "HI_AI_CODE_GRAPH",
        bins: &["codebase-memory-mcp"],
        feature: "The Code page: where a function is used, from a graph.",
        without: "The Code page says the tool is missing. Nothing else changes.",
        page: "https://github.com/DeusData/codebase-memory-mcp/releases/latest",
        note: "Installs the binary only to ~/.local/bin, after a SHA-256 check. Add that folder to PATH, or set HI_AI_CODE_GRAPH.",
        // the release archive named in CBM_CMD is the Linux one
        install: |f| (!matches!(f, Family::MacOs | Family::Windows)).then_some(CBM_CMD),
    },
    Tool {
        id: "hex",
        name: "hex (Hex dictation)",
        group: Group::Optional,
        required: false,
        env: "HI_AI_VOICE",
        bins: &["hex"],
        feature: "The Speak button in the idea box.",
        without: "You type the idea instead.",
        // its Linux install is a downloaded package or a script, so no command here
        page: "https://github.com/anomalyco/hex",
        note: "",
        install: |_| None,
    },
    Tool {
        id: "chromium",
        name: "chromium",
        group: Group::Optional,
        required: false,
        env: "",
        bins: &["chromium", "chromium-browser", "google-chrome", "google-chrome-stable"],
        feature: "Later: a browser seat for agents and screenshots of pages.",
        without: "Nothing in hi.ai needs it yet.",
        page: "https://www.chromium.org/getting-involved/download-chromium/",
        note: "",
        install: chromium_cmd,
    },
];

fn tool(id: &str) -> Option<&'static Tool> {
    TOOLS.iter().find(|t| t.id == id)
}

/// sign rows on a given PATH, for the same test
#[cfg(test)]
pub(crate) fn sign_rows_for_test(home: &FsPath, path: &OsStr) -> Vec<Value> {
    sign_rows(home, path, |_| false)
}

/// the checks list's answer for one tool, for the test that every endpoint agrees (verify.rs)
#[cfg(test)]
pub(crate) fn checks_list_says_installed(id: &str, path: &OsStr) -> bool {
    tool(id).is_some_and(|t| tool_item(t, Family::Debian, path).status == Status::Ok)
}

#[derive(Serialize, Clone, Copy, PartialEq, Debug)]
#[serde(rename_all = "lowercase")]
pub enum Status {
    Ok,
    Warn,
    Missing,
}

#[derive(Serialize, Clone, Debug)]
pub struct Item {
    pub id: String,
    pub name: String,
    pub group: &'static str,
    pub required: bool,
    pub status: Status,
    pub line: String,
    pub feature: String,
    pub without: String,
    pub path: Option<String>,
    pub install: Option<String>,
    pub needs_root: bool,
    pub page: String,
    pub note: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub options: Vec<Item>,
}

fn cfg_item(id: &str, name: &str, required: bool, status: Status, line: impl Into<String>, feature: &str, without: &str) -> Item {
    Item {
        id: id.into(),
        name: name.into(),
        group: "config",
        required,
        status,
        line: line.into(),
        feature: feature.into(),
        without: without.into(),
        path: None,
        install: None,
        needs_root: false,
        page: String::new(),
        note: String::new(),
        options: vec![],
    }
}

#[cfg(unix)]
fn is_exec(p: &FsPath) -> bool {
    use std::os::unix::fs::PermissionsExt;
    p.metadata().is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
}

/// Windows marks programs by their extension, not a mode bit
#[cfg(not(unix))]
fn is_exec(p: &FsPath) -> bool {
    let ext = p.extension().and_then(|e| e.to_str()).unwrap_or_default().to_ascii_lowercase();
    p.is_file() && ["exe", "cmd", "bat", "com"].contains(&ext.as_str())
}

pub(crate) fn on_path(name: &str, path: &OsStr) -> Option<PathBuf> {
    if name.contains('/') {
        return Some(PathBuf::from(name)).filter(|p| is_exec(p));
    }
    std::env::split_paths(path).flat_map(|d| candidates(d.join(name))).find(|p| is_exec(p))
}

/// the file names a program can have in a folder: Unix has one, Windows adds each PATHEXT ending
fn candidates(file: PathBuf) -> Vec<PathBuf> {
    #[cfg(unix)]
    return vec![file];
    #[cfg(not(unix))]
    {
        let exts = std::env::var("PATHEXT").unwrap_or_else(|_| ".COM;.EXE;.BAT;.CMD".into());
        let with = exts.split(';').filter(|e| !e.is_empty()).map(|e| PathBuf::from(format!("{}{}", file.display(), e.to_ascii_lowercase())));
        std::iter::once(file.clone()).chain(with).collect()
    }
}

fn wait_child(c: &mut Child, limit: Duration) -> Option<ExitStatus> {
    let start = Instant::now();
    loop {
        if let Some(s) = c.try_wait().ok()? {
            return Some(s);
        }
        if start.elapsed() > limit {
            // with what it started, while it still holds its id: its group where it leads one (output_within), its tree on Windows
            term::kill_leftovers(c.id());
            let _ = c.kill();
            let _ = c.wait();
            return None;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// runs a command with a time limit; its stdout and stderr, or None when it cannot start or runs too long
pub(crate) fn run_capture(bin: &FsPath, args: &[&str], limit: Duration) -> Option<(String, String)> {
    let mut c = Command::new(bin).args(args).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().ok()?;
    // both pipes are read while it runs: a tool that writes more than a pipe holds (a long model list) would wait for us forever
    let (out, err) = (read_while_running(c.stdout.take()), read_while_running(c.stderr.take()));
    wait_child(&mut c, limit)?;
    Some((out.join().unwrap_or_default(), err.join().unwrap_or_default()))
}

/// the first MB of a pipe, read on its own thread; the rest is read and dropped so the writer never blocks
fn read_while_running(pipe: Option<impl Read + Send + 'static>) -> std::thread::JoinHandle<String> {
    std::thread::spawn(move || {
        let mut kept = Vec::new();
        if let Some(mut p) = pipe {
            let _ = (&mut p).take(1 << 20).read_to_end(&mut kept);
            let _ = std::io::copy(&mut p, &mut std::io::sink());
        }
        String::from_utf8_lossy(&kept).into_owned()
    })
}

fn first_line(s: &str) -> Option<String> {
    s.lines().map(str::trim).find(|l| !l.is_empty()).map(|l| l.chars().take(200).collect())
}

/// Asks `f` up to `tries` times with `wait` between. A check that ran once before the network or a slow tool was ready gave a wrong answer for days.
fn retry<T>(tries: u32, wait: Duration, mut f: impl FnMut() -> Option<T>) -> Option<T> {
    for i in 0..tries {
        if let Some(v) = f() {
            return Some(v);
        }
        if i + 1 < tries {
            std::thread::sleep(wait);
        }
    }
    None
}

pub(crate) fn tilde(p: &FsPath) -> String {
    let home = crate::budget::home_dir();
    match p.strip_prefix(&home) {
        Ok(rest) if !home.as_os_str().is_empty() => format!("~/{}", rest.display()),
        _ => p.display().to_string(),
    }
}

/// the engine's answer for each of a tool's names; a program named in the tool's variable (HI_AI_VOICE) replaces its usual names
fn tool_states(t: &Tool, path: &OsStr) -> Vec<crate::verify::Program> {
    let named = (!t.env.is_empty()).then(|| std::env::var(t.env).ok()).flatten().filter(|v| !v.is_empty());
    match &named {
        Some(v) => crate::verify::state_at(t.bins[0], v, path).into_iter().collect(),
        None => t.bins.iter().filter_map(|b| crate::verify::state(b, path)).collect(),
    }
}

/// true when one of the tool's names is installed by the engine's answer
fn tool_found(t: &Tool, path: &OsStr) -> bool {
    tool_states(t, path).iter().any(|p| p.state == crate::verify::State::Installed)
}

fn tool_item(t: &Tool, f: Family, path: &OsStr) -> Item {
    use crate::verify::State;
    let install = (t.install)(f).map(String::from);
    let tried = tool_states(t, path);
    let best = tried.iter().find(|p| p.state == State::Installed).or_else(|| tried.iter().find(|p| p.state == State::Broken));
    let (status, line, p) = match best {
        Some(p) if p.state == State::Installed => (Status::Ok, p.version.as_ref().map_or("Installed".into(), |v| format!("Installed v{v}")), p.path.clone()),
        Some(p) => (Status::Warn, format!("Found, but not working: {}.", p.error.as_deref().unwrap_or("no answer")), p.path.clone()),
        None => (Status::Missing, "Not found.".into(), None),
    };
    Item {
        id: t.id.into(),
        name: t.name.into(),
        group: match t.group {
            Group::Core => "core",
            Group::Agent => "agent",
            Group::Optional => "optional",
        },
        required: t.required,
        status,
        line,
        feature: t.feature.into(),
        without: t.without.into(),
        path: p,
        needs_root: install.as_deref().is_some_and(|c| c.starts_with("sudo ")),
        install,
        page: t.page.into(),
        note: t.note.into(),
        options: vec![],
    }
}

#[derive(Serialize, Debug)]
pub struct Report {
    pub host: String,
    pub addr: String,
    pub system: &'static str,
    /// the system install commands follow, what this computer says it is, and whether the person picked it
    pub system_id: &'static str,
    pub detected: &'static str,
    pub chosen: bool,
    pub items: Vec<Item>,
    pub summary: String,
    /// true when every required item is ok
    pub ok: bool,
    pub config: String,
    /// the agents.json hi.ai would write for the CLIs it found, only when there is no agents.json yet
    pub starter: Option<Value>,
    /// first run: no agents.json yet, so the page asks one question and waits with the rest
    pub first: bool,
    /// agents hi.ai can open a sign-in terminal for
    pub signin: Vec<&'static str>,
}

/// name, command, model flag, terminal command, hooks; each CLI's own help says how it takes a prompt
// shortcut: claude, hermes and agy were checked with a real run (14 Nov 2026, stream-json read by stream.rs), the rest from their docs; check them with a real run, then edit the file
pub(crate) type Starter = (&'static str, &'static [&'static str], &'static str, &'static [&'static str], &'static str);
pub(crate) const STARTERS: &[Starter] = &[
    ("claude", &["claude", "-p", "--output-format", "stream-json", "--verbose"], "--model", &["claude"], "claude"),
    ("agy", &["agy", "--output-format", "stream-json", "-p"], "--model", &["agy"], ""),
    ("codex", &["codex", "exec"], "-m", &["codex"], ""),
    ("gemini", &["gemini", "-p"], "-m", &["gemini"], ""),
    ("opencode", &["opencode", "run"], "-m", &["opencode"], ""),
    ("aider", &["aider", "--message"], "--model", &["aider"], ""),
    ("hermes", &["hermes", "chat", "--oneshot", "--format", "stream-json", "-q"], "-m", &["hermes"], ""),
];

pub fn starter(found: &[String]) -> Value {
    let agents: Vec<Value> = STARTERS.iter().filter(|s| found.iter().any(|f| f == s.0)).map(starter_entry).collect();
    let idea = agents.first().map(|a| format!("{}/default", a["name"].as_str().unwrap_or_default())).unwrap_or_default();
    json!({"idea": idea, "agents": agents})
}

/// writes the starter file; never over an existing one
pub fn write_starter(path: &FsPath, found: &[String]) -> Result<(), String> {
    use std::io::Write;
    if found.is_empty() {
        return Err("No CLI agent was found, so there is nothing to put in the file.".into());
    }
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir).map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
    }
    let mut f = fs::OpenOptions::new().write(true).create_new(true).open(path).map_err(|e| match e.kind() {
        std::io::ErrorKind::AlreadyExists => format!("{} already exists, so it was left alone.", path.display()),
        _ => format!("cannot write {}: {e}", path.display()),
    })?;
    let text = serde_json::to_string_pretty(&starter(found)).unwrap_or_default();
    f.write_all(format!("{text}\n").as_bytes()).map_err(|e| e.to_string())
}

fn addr() -> String {
    std::env::var("HI_AI_ADDR").unwrap_or_else(|_| "127.0.0.1:8650".into())
}

fn names(v: &[&str]) -> String {
    v.join(", ")
}

/// everything but the SearXNG address, which needs the network and is async
pub fn report_sync(files: &agent::Files, f: Family, path: &OsStr, wait: Duration, port_check: bool) -> Report {
    let mut items: Vec<Item> = vec![];
    let git = tool("git").unwrap();
    items.push(tool_item(git, f, path));

    // the agents: one card, the CLIs inside it
    let mut options: Vec<Item> = TOOLS.iter().filter(|t| t.group == Group::Agent).map(|t| tool_item(t, f, path)).collect();
    // for someone with nothing installed: what each official installer needs, and the ones that need nothing else first
    for o in options.iter_mut().filter(|o| o.status == Status::Missing && o.note.is_empty()) {
        o.note = crate::catalog::needs_line(&o.id).unwrap_or_default().into();
    }
    options.sort_by_key(|o| match crate::catalog::needs(&o.id) {
        Some("") => 0,
        Some("uv") => 1,
        _ => 2,
    });
    let found: Vec<String> = options.iter().filter(|o| o.status != Status::Missing).map(|o| o.id.clone()).collect();
    let mut agents = cfg_item("agents", "A CLI agent", false, Status::Ok, "", "Graph nodes, the idea box and the board.", "hi.ai runs with --dry: the demo graph runs on canned answers.");
    agents.group = "agent";
    agents.options = options;
    if found.is_empty() {
        (agents.status, agents.line) = (Status::Missing, "No agent found. hi.ai still runs with --dry. Install one of these, log in, then check again.".into());
    } else {
        agents.line = format!("Found: {}.", found.join(", "));
    }
    items.push(agents);

    // agents.json
    let cfg_path = &files.config;
    let shown = tilde(cfg_path);
    let feature = "It lists your agents and models.";
    let mut starter_json = None;
    let first = !cfg_path.exists();
    let cfg = if first {
        let mut it = cfg_item("agents-json", "agents.json", false, Status::Missing, format!("{shown} does not exist yet."), feature, "Nodes cannot use a named agent.");
        if !found.is_empty() {
            it.line.push_str(" hi.ai can write a starter file for the CLIs it found.");
            starter_json = Some(starter(&found));
        }
        items.push(it);
        None
    } else {
        match agent::Config::load(cfg_path) {
            Ok(c) => {
                items.push(cfg_item("agents-json", "agents.json", false, Status::Ok, format!("{shown} lists {} agent{}.", c.agents.len(), if c.agents.len() == 1 { "" } else { "s" }), feature, ""));
                Some(c)
            }
            Err(e) => {
                items.push(cfg_item("agents-json", "agents.json", false, Status::Warn, e, feature, "No named agent works until the file is fixed."));
                None
            }
        }
    };
    if let Some(c) = &cfg {
        let bad: Vec<&str> = c.agents.iter().filter(|a| !a.command.first().is_some_and(|b| crate::verify::available(b, path))).map(|a| a.name.as_str()).collect();
        items.push(if bad.is_empty() {
            cfg_item("agent-commands", "Agent commands", false, Status::Ok, "Every agent's command is on PATH.", "", "")
        } else {
            cfg_item(
                "agent-commands",
                "Agent commands",
                false,
                Status::Warn,
                format!("Not found on PATH: {}. Fix the command in agents.json or install the tool.", names(&bad)),
                "Nodes that use these agents.",
                "Those nodes fail with a clear message.",
            )
        });

        let mut problems = vec![];
        let idea_env = std::env::var("HI_AI_AGENT").is_ok_and(|v| !v.trim().is_empty());
        if c.idea.is_empty() && !idea_env {
            problems.push("idea is not set, so the idea box uses word matches.".to_string());
        }
        for (k, v) in [("idea", &c.idea), ("judge", &c.judge)] {
            if !v.is_empty() {
                if let Err(e) = c.resolve(v) {
                    problems.push(format!("{k}: {e}"));
                }
            }
        }
        items.push(if problems.is_empty() {
            cfg_item("agent-keys", "idea and judge keys", false, Status::Ok, "The keys that are set point at a known agent and model.", "", "")
        } else {
            cfg_item("agent-keys", "idea and judge keys", false, Status::Warn, problems.join(" "), "The idea box and report checks.", "They fall back to word matches or the idea agent.")
        });

        let mut lines = vec![];
        let mut failed = vec![];
        for a in c.agents.iter().filter(|a| a.usage.as_ref().is_some_and(|u| !u.is_empty())) {
            let u = a.usage.as_ref().unwrap();
            let args: Vec<&str> = u[1..].iter().map(String::as_str).collect();
            let bin = on_path(&u[0], path);
            match bin.and_then(|b| retry(TRIES, wait, || run_capture(&b, &args, USAGE_LIMIT))).and_then(|(o, _)| first_line(&o)) {
                Some(l) => lines.push(format!("{}: {l}", a.name)),
                None => failed.push(a.name.as_str()),
            }
        }
        items.push(if !failed.is_empty() {
            cfg_item(
                "usage",
                "Usage command",
                false,
                Status::Warn,
                format!("No answer within {} seconds from the usage command of: {}.", USAGE_LIMIT.as_secs(), names(&failed)),
                "The quota check before a graph run.",
                "The run starts without a quota check.",
            )
        } else if lines.is_empty() {
            cfg_item("usage", "Usage command", false, Status::Ok, "No agent has a usage command.", "", "")
        } else {
            cfg_item("usage", "Usage command", false, Status::Ok, lines.join(" | "), "", "")
        });
    }

    // the state directory
    let state = files.log.parent().map_or_else(agent::state_dir, FsPath::to_path_buf);
    let probe = state.join(".setup-check");
    let writable = fs::create_dir_all(&state).and_then(|_| fs::write(&probe, b"ok")).is_ok();
    let _ = fs::remove_file(&probe);
    items.push(if writable {
        cfg_item("state-dir", "State folder", true, Status::Ok, format!("{} is writable.", tilde(&state)), "", "")
    } else {
        cfg_item("state-dir", "State folder", true, Status::Missing, format!("{} cannot be written.", tilde(&state)), "The board and the calls log.", "Nothing is saved.")
    });

    // the vault, when it is set or already there
    let vault = brain::vault_path();
    if std::env::var("HI_AI_VAULT").is_ok_and(|v| !v.is_empty()) || vault.is_dir() {
        items.push(if vault.is_dir() {
            cfg_item("vault", "Vault folder", false, Status::Ok, format!("{} exists.", tilde(&vault)), "", "")
        } else {
            cfg_item("vault", "Vault folder", false, Status::Missing, format!("HI_AI_VAULT points at {}, which does not exist.", tilde(&vault)), "The Brain page.", "The Brain page shows no notes.")
        });
    }

    if port_check {
        let a = addr();
        items.push(match std::net::TcpListener::bind(&a) {
            Ok(_) => cfg_item("port", "Listen port", true, Status::Ok, format!("{a} is free."), "", ""),
            Err(_) if hi_ai_on(&a) => cfg_item("port", "Listen port", true, Status::Ok, format!("hi.ai is already running on {a}."), "", ""),
            Err(e) => cfg_item("port", "Listen port", true, Status::Missing, format!("{a} cannot be used: {e}. Set HI_AI_ADDR to another address."), "The hi.ai server.", "The server does not start."),
        });
    }

    for t in TOOLS.iter().filter(|t| t.group == Group::Optional) {
        items.push(tool_item(t, f, path));
    }
    let host = fs::read_to_string("/proc/sys/kernel/hostname").map(|h| h.trim().to_string()).ok().filter(|h| !h.is_empty()).unwrap_or_else(|| "this computer".into());
    let mut r = Report {
        host,
        addr: addr(),
        system: f.name(),
        system_id: f.id(),
        detected: f.id(),
        chosen: false,
        items,
        summary: String::new(),
        ok: true,
        config: shown,
        starter: starter_json,
        first,
        signin: SIGNIN.iter().map(|s| s.0).collect(),
    };
    finish(&mut r);
    r
}

/// true when the program holding the address is hi.ai itself, so `doctor` run beside the open app is not an error
fn hi_ai_on(a: &str) -> bool {
    use std::{
        io::Write,
        net::{TcpStream, ToSocketAddrs},
    };
    let Some(sa) = a.to_socket_addrs().ok().and_then(|mut i| i.next()) else { return false };
    let Ok(mut s) = TcpStream::connect_timeout(&sa, WAIT) else { return false };
    let _ = s.set_read_timeout(Some(Duration::from_secs(2)));
    let mut out = String::new();
    s.write_all(format!("GET /icon-ai.svg HTTP/1.0\r\nHost: {a}\r\n\r\n").as_bytes()).is_ok() && s.read_to_string(&mut out).is_ok() && crate::look::ICONS.iter().any(|(_, icon)| out.ends_with(icon))
}

fn finish(r: &mut Report) {
    // an optional extra that is not set up is a choice, not a fault
    let extra = |i: &&Item| i.group == "optional" && !i.required && i.status == Status::Missing;
    let n = |s: Status| r.items.iter().filter(|i| i.status == s && !extra(i)).count();
    let extras = r.items.iter().filter(extra).count();
    r.ok = r.items.iter().all(|i| !i.required || i.status == Status::Ok);
    let more = if extras > 0 { format!(" {extras} optional {} not set up.", if extras == 1 { "extra" } else { "extras" }) } else { String::new() };
    r.summary = format!("{} ok, {} to check, {} missing.{more}{}", n(Status::Ok), n(Status::Warn), n(Status::Missing), if r.ok { "" } else { " A required item is not ok." });
}

pub async fn report(files: &agent::Files, port_check: bool) -> Report {
    let (f, path, files2) = (family(), std::env::var_os("PATH").unwrap_or_default(), files.clone());
    let mut r = tokio::task::spawn_blocking(move || report_sync(&files2, f, &path, WAIT, port_check)).await.unwrap_or_else(|_| report_sync(files, f, OsStr::new(""), Duration::ZERO, false));
    r.items.push(brain_item().await);
    finish(&mut r);
    (r.detected, r.chosen) = (detected().id(), chosen().is_some());
    r
}

/// the optional brain server: OpenViking set in viking.json or HI_AI_VIKING
async fn brain_item() -> Item {
    let (name, feature, without) = ("Brain server (OpenViking)", "Short summaries and meaning search over your notes on the Brain page.", "Agents read the notes straight from the vault folder.");
    let mut it = match crate::viking::configured() {
        Some(_) if !crate::brainchoice::allows_viking(crate::brainchoice::pick().as_deref()) => {
            cfg_item("viking", name, false, Status::Ok, "Set up, but not used: the Brain card picks notes only.", feature, without)
        }
        Some(v) if v.healthy().await => cfg_item("viking", name, false, Status::Ok, "OpenViking answers. Agents read your notes through it.", feature, without),
        Some(_) => cfg_item("viking", name, false, Status::Warn, "OpenViking is set up but does not answer. hi.ai starts it when hi.ai starts; check its log.", feature, without),
        None => cfg_item("viking", name, false, Status::Missing, "Not set up. Agents read the notes from the vault folder.", feature, without),
    };
    it.group = "optional";
    it.note = "Install it with one click on the Brain card, or follow the README, section Brain server, for one you run yourself.".into();
    it
}

/// plain text for `hi-ai doctor`
pub fn text(r: &Report) -> String {
    let mut s = format!("hi.ai setup check\nThis computer: {} ({}), listening on {}\n{}\n\n", r.host, r.system, r.addr, r.summary);
    for i in &r.items {
        let tag = match i.status {
            Status::Ok => "ok     ",
            Status::Warn => "warn   ",
            Status::Missing => "missing",
        };
        s.push_str(&format!("[{tag}] {}{}: {}\n", i.name, if i.required { " (required)" } else { "" }, i.line));
        if i.status != Status::Ok {
            if !i.feature.is_empty() {
                s.push_str(&format!("          Needed for: {}\n", i.feature));
            }
            if !i.without.is_empty() {
                s.push_str(&format!("          Without it: {}\n", i.without));
            }
            for o in i.options.iter().filter(|o| o.status == Status::Missing).chain(std::iter::once(i).filter(|i| i.options.is_empty())) {
                match &o.install {
                    Some(c) => s.push_str(&format!("          Install {}: {c}\n", o.name)),
                    None if !o.page.is_empty() => s.push_str(&format!("          Install page for {}: {}\n", o.name, o.page)),
                    None => {}
                }
            }
        }
    }
    if r.starter.is_some() {
        s.push_str("\nNo agents.json yet. Open /setup to see a starter file and write it after a yes.\n");
    }
    s
}

/// `hi-ai doctor [--json]`: exit 0 when every required item is ok
pub async fn cli(args: &[String]) -> i32 {
    let r = report(&agent::Files::default_paths(), true).await;
    if args.iter().any(|a| a == "--json") {
        let Ok(platform) = tokio::task::spawn_blocking(crate::platform::answer).await else {
            eprintln!("The platform check stopped before it finished.");
            return 1;
        };
        println!("{}", serde_json::to_string_pretty(&json_view(&r, &platform)).unwrap_or_default());
    } else {
        print!("{}", text(&r));
    }
    if r.ok {
        0
    } else {
        1
    }
}

/// `hi-ai doctor --json`: the platform report and the same checks the plain output prints, one entry each
pub fn json_view(r: &Report, platform: &crate::platform::Platform) -> Value {
    let checks: Vec<Value> = r.items.iter().map(|i| json!({"name": i.name, "status": i.status, "line": i.line})).collect();
    json!({"platform": platform, "checks": checks})
}

pub async fn state(State(app): State<Arc<App>>) -> Response {
    // this server holds the port, so that check is for the CLI only
    Json(report(&app.files, false).await).into_response()
}

fn fail(code: StatusCode, msg: &str) -> Response {
    (code, Json(json!({"error": msg}))).into_response()
}

// ---------- connections: which agent does which job (the model, the CLI agent, the connections) ----------

/// the jobs an agent does for hi.ai: key in agents.json, name on the page, what it is for
pub(crate) const ROLES: &[(&str, &str, &str)] =
    &[("idea", "Idea box", "Turns a rough idea into a clear task for an agent."), ("judge", "Reports", "Checks the claims in a report. Not set: the idea box agent does it.")];

pub(crate) fn found_clis(path: &OsStr) -> Vec<String> {
    TOOLS.iter().filter(|t| t.group == Group::Agent && tool_found(t, path)).map(|t| t.id.to_string()).collect()
}

pub(crate) fn starter_entry((name, cmd, flag, inter, hooks): &Starter) -> Value {
    let mut a = json!({"name": name, "command": cmd, "model_flag": flag, "interactive": inter, "models": [{"name": "default"}]});
    if !hooks.is_empty() {
        a["hooks"] = json!(hooks);
    }
    a
}

/// every "agent/model" in the file, the values a role can take
fn choices(cfg: &agent::Config) -> Vec<String> {
    cfg.agents.iter().flat_map(|a| a.models.iter().map(move |m| format!("{}/{}", a.name, m.name))).collect()
}

/// CLIs on this computer whose program no agent in the file runs yet
pub(crate) fn addable(cfg: Option<&agent::Config>, path: &OsStr) -> Vec<&'static str> {
    let found = found_clis(path);
    STARTERS.iter().filter(|s| found.iter().any(|f| f == s.0)).filter(|s| !cfg.is_some_and(|c| c.agents.iter().any(|a| a.command.first().map(String::as_str) == Some(s.1[0])))).map(|s| s.0).collect()
}

/// whether a server address is on this computer (the loopback address)
// shortcut: a server on another computer of the home network reads as not local, upgrade when Setup stores where a server runs
pub(crate) fn is_local_url(url: &str) -> bool {
    let h = url.split("://").last().unwrap_or(url);
    h.starts_with("127.") || h.starts_with("localhost") || h.starts_with("[::1]")
}

/// "local" for a model that answers from this computer (an `hi-ai ask` agent whose endpoint is on it), else "cloud"
pub(crate) fn place_of(a: &agent::AgentCfg) -> &'static str {
    let at = a.command.iter().position(|x| x == "--endpoint").and_then(|i| a.command.get(i + 1));
    if at.is_some_and(|u| is_local_url(u)) {
        "local"
    } else {
        "cloud"
    }
}

pub fn connections_view(cfg_path: &FsPath, path: &OsStr) -> Value {
    let loaded = cfg_path.exists().then(|| agent::Config::load(cfg_path));
    let cfg = loaded.as_ref().and_then(|r| r.as_ref().ok());
    let roles: Vec<Value> = ROLES
        .iter()
        .map(|(k, n, w)| {
            let v = cfg
                .map(|c| match *k {
                    "idea" => c.idea.clone(),
                    _ => c.judge.clone(),
                })
                .unwrap_or_default();
            json!({"key": k, "name": n, "what": w, "value": v})
        })
        .collect();
    json!({
        "file": tilde(cfg_path),
        "exists": cfg_path.exists(),
        "error": loaded.as_ref().and_then(|r| r.as_ref().err()),
        "roles": roles,
        "choices": cfg.map(choices).unwrap_or_default(),
        "places": cfg.map(|c| c.agents.iter().flat_map(|a| a.models.iter().map(move |m| (format!("{}/{}", a.name, m.name), place_of(a)))).collect::<std::collections::BTreeMap<_, _>>()).unwrap_or_default(),
        "addable": addable(cfg, path),
    })
}

/// the shape agent::Config runs on, checked before the write: a name, a non-empty command and named models per agent
fn agents_schema(v: &Value) -> Result<(), String> {
    let Some(agents) = v.get("agents") else { return Ok(()) };
    for a in agents.as_array().ok_or("\"agents\" must be a list.")? {
        let name = a.get("name").and_then(Value::as_str).filter(|n| !n.is_empty()).ok_or("Every agent needs a name.")?;
        let words = a.get("command").and_then(Value::as_array).filter(|c| !c.is_empty() && c.iter().all(Value::is_string));
        words.ok_or_else(|| format!("Agent {name} needs a command: a list of words."))?;
        if let Some(models) = a.get("models") {
            let named = models.as_array().is_some_and(|m| m.iter().all(|m| m.get("name").and_then(Value::as_str).is_some()));
            named.then_some(()).ok_or_else(|| format!("Agent {name} has a model without a name."))?;
        }
    }
    Ok(())
}

/// changes agents.json through `f`; the new file must load, the old one stays as agents.json.bak
pub(crate) fn edit_config(p: &FsPath, f: impl FnOnce(&mut serde_json::Map<String, Value>) -> Result<(), String>) -> Result<(), String> {
    static ONE: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    let mut v: Value = if p.exists() {
        serde_json::from_slice(&fs::read(p).map_err(|e| format!("cannot read {}: {e}", tilde(p)))?).map_err(|e| format!("{} is not valid JSON: {e}", tilde(p)))?
    } else {
        json!({"agents": []})
    };
    f(v.as_object_mut().ok_or_else(|| format!("{} is not a JSON object.", tilde(p)))?)?;
    agents_schema(&v).map_err(|e| format!("The change was not saved: {e}"))?;
    if let Some(dir) = p.parent() {
        fs::create_dir_all(dir).map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
    }
    let tmp = p.with_extension("json.new");
    // fsync before the rename: a crash then leaves the old file or the whole new one, never half of it
    let text = format!("{}\n", serde_json::to_string_pretty(&v).unwrap_or_default());
    fs::File::create(&tmp).and_then(|mut f| std::io::Write::write_all(&mut f, text.as_bytes()).and_then(|()| f.sync_all())).map_err(|e| format!("cannot write {}: {e}", tmp.display()))?;
    if let Err(e) = agent::Config::load(&tmp) {
        let _ = fs::remove_file(&tmp);
        return Err(format!("The change was not saved: {e}"));
    }
    if p.exists() {
        fs::copy(p, p.with_extension("json.bak")).map_err(|e| format!("cannot keep the old file: {e}"))?;
    }
    fs::rename(&tmp, p).map_err(|e| format!("cannot save {}: {e}", tilde(p)))
}

pub fn set_role(p: &FsPath, key: &str, value: &str) -> Result<(), String> {
    if !ROLES.iter().any(|r| r.0 == key) {
        return Err("There is no such job.".into());
    }
    let value = value.trim();
    if !value.is_empty() {
        let cfg = agent::Config::load(p)?;
        if !choices(&cfg).iter().any(|c| c == value) {
            return Err(format!("{value} is not an agent and model in {}.", tilde(p)));
        }
    }
    edit_config(p, |o| {
        o.insert(key.into(), json!(value));
        Ok(())
    })
}

pub fn add_agent(p: &FsPath, name: &str, path: &OsStr) -> Result<(), String> {
    let cfg = if p.exists() { Some(agent::Config::load(p)?) } else { None };
    if !addable(cfg.as_ref(), path).contains(&name) {
        return Err(format!("{name} is not on this computer, or an agent already runs it."));
    }
    let s = STARTERS.iter().find(|s| s.0 == name).ok_or("Unknown agent.")?;
    edit_config(p, |o| {
        let list = o.entry("agents").or_insert_with(|| json!([]));
        list.as_array_mut().ok_or("\"agents\" is not a list.")?.push(starter_entry(s));
        if !o.contains_key("idea") {
            o.insert("idea".into(), json!(format!("{name}/default")));
        }
        Ok(())
    })
}

#[derive(serde::Deserialize)]
pub struct ConnReq {
    #[serde(default)]
    key: String,
    #[serde(default)]
    value: String,
    #[serde(default)]
    name: String,
}

pub async fn connections(State(app): State<Arc<App>>) -> Response {
    Json(connections_view(&app.files.config, &std::env::var_os("PATH").unwrap_or_default())).into_response()
}

async fn connection_change(State(app): State<Arc<App>>, Json(r): Json<ConnReq>) -> Response {
    let path = std::env::var_os("PATH").unwrap_or_default();
    let done = if r.name.is_empty() { set_role(&app.files.config, &r.key, &r.value) } else { add_agent(&app.files.config, &r.name, &path) };
    match done {
        Ok(()) => Json(connections_view(&app.files.config, &path)).into_response(),
        Err(e) => fail(StatusCode::BAD_REQUEST, &e),
    }
}

// ---------- model servers: local models (Ollama, llama.cpp, LM Studio, vLLM) or a paid API, used through `hi-ai ask` ----------

/// the usual local ports where an OpenAI compatible model server listens on 127.0.0.1 only
pub(crate) const LOCAL_PORTS: &[u16] = &[8080, 8081, 11434, 1234, 8000, 5000];
pub(crate) const PROBE_TIMEOUT: Duration = Duration::from_secs(1);

fn local_base(port: u16) -> String {
    format!("http://127.0.0.1:{port}/v1")
}

#[cfg(test)]
pub(crate) use crate::hwprobe::cgroup_limit;
pub(crate) use crate::hwprobe::{cgroup_limited, free_memory_bytes, hardware, memory_bytes};

const FIRST_QUESTION: &str = "Say hello in one short sentence, then name one thing you can help me with.";

/// S73's last step: hi.ai asks the Idea box's model one short question, so the person sees it answer
async fn first_answer(State(app): State<Arc<App>>) -> Response {
    let spec = match agent::Config::load(&app.files.config).and_then(|c| agent::idea_spec(&c)) {
        Ok(Some(s)) => s,
        Ok(None) => return fail(StatusCode::BAD_REQUEST, "hi.ai has no model for the Idea box yet. Set one up in the steps before."),
        Err(e) => return fail(StatusCode::BAD_REQUEST, &e),
    };
    match agent::run(&spec, FIRST_QUESTION, "setup first answer", Duration::from_secs(180), &app.files.log).await {
        Ok(out) => {
            let d = crate::stream::digest(&out);
            match d.error {
                Some(e) => fail(StatusCode::BAD_GATEWAY, &e),
                None => Json(json!({"question": FIRST_QUESTION, "answer": d.text, "agent": spec.agent, "model": spec.model})).into_response(),
            }
        }
        Err(e) => fail(StatusCode::BAD_GATEWAY, &e),
    }
}

/// OpenRouter's public model list (no key needed), read at most once a day: how many models, how many cost nothing
async fn openrouter_now(url: &str) -> Option<Value> {
    static SEEN: std::sync::Mutex<Option<(Instant, Value)>> = std::sync::Mutex::new(None);
    if let Some((t, v)) = SEEN.lock().unwrap().clone() {
        if t.elapsed() < Duration::from_secs(86_400) {
            return Some(v);
        }
    }
    let r: Value = crate::local::http().ok()?.get(url).timeout(Duration::from_secs(10)).send().await.ok()?.json().await.ok()?;
    let v = model_counts(&r)?;
    *SEEN.lock().unwrap() = Some((Instant::now(), v.clone()));
    Some(v)
}

fn model_counts(r: &Value) -> Option<Value> {
    let all = r["data"].as_array()?;
    let zero = |m: &Value, k: &str| m["pricing"][k].as_str().and_then(|p| p.parse::<f64>().ok()) == Some(0.0);
    let free = all.iter().filter(|m| zero(m, "prompt") && zero(m, "completion")).count();
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(0));
    Some(json!({"models": all.len(), "free": free, "read": crate::calls::iso(now).chars().take(10).collect::<String>()}))
}

/// S73's advisor: the offers from the catalog with their agents' names, and live numbers where a public list exists
pub async fn cloud() -> Response {
    let mut c = crate::local::catalog()["cloud"].clone();
    for list in ["subscriptions", "pay_as_you_go"] {
        for o in c[list].as_array_mut().into_iter().flatten() {
            let names: Vec<String> = o["agents"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .map(|b| if b == "hi.ai" { "hi.ai's own model connections".into() } else { crate::catalog::find(b).map_or(b.to_string(), |a| a.name.to_string()) })
                .collect();
            o["agent_names"] = json!(names);
            if let Some(url) = o["live"].as_str().map(String::from) {
                o["now"] = openrouter_now(&url).await.unwrap_or(Value::Null);
            }
        }
    }
    Json(c).into_response()
}

/// the model ids a server offers; an error when it does not answer like an OpenAI compatible server
async fn models_at_with(http: &reqwest::Client, base: &str, key: Option<&str>) -> Result<Vec<String>, String> {
    let mut req = http.get(format!("{}/models", base.trim_end_matches('/')));
    if let Some(k) = key.filter(|k| !k.is_empty()) {
        req = req.bearer_auth(k);
    }
    let r = req.send().await.map_err(|_| format!("{base} does not answer."))?;
    if !r.status().is_success() {
        return Err(format!("{base} answered {}.", r.status()));
    }
    let v: Value = r.json().await.map_err(|_| format!("{base} did not answer like an OpenAI compatible server."))?;
    let list = v["data"].as_array().ok_or_else(|| format!("{base} did not answer like an OpenAI compatible server."))?;
    Ok(list.iter().filter_map(|m| m["id"].as_str().filter(|s| !s.is_empty()).map(String::from)).collect())
}

pub(crate) async fn models_at(base: &str, key: Option<&str>) -> Result<Vec<String>, String> {
    let mut builder = reqwest::Client::builder().timeout(Duration::from_secs(4));
    if crate::term::is_local_http(base) {
        builder = builder.no_proxy();
    }
    let http = builder.build().map_err(|e| e.to_string())?;
    models_at_with(&http, base, key).await
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct FoundServer {
    pub(crate) port: u16,
    pub(crate) base: String,
    pub(crate) models: Vec<String>,
}

/// probes 127.0.0.1 only on the given ports, all at once, with a short per-port time limit
pub(crate) async fn probe_local_ports(ports: &[u16], timeout: Duration) -> Vec<FoundServer> {
    // loopback-only probes must never route through an environment proxy or follow a redirect off 127.0.0.1
    let Ok(http) = reqwest::Client::builder().no_proxy().redirect(reqwest::redirect::Policy::none()).timeout(timeout).build() else {
        return vec![];
    };
    let mut set = tokio::task::JoinSet::new();
    for (idx, &port) in ports.iter().enumerate() {
        let http = http.clone();
        set.spawn(async move {
            let base = local_base(port);
            let models = models_at_with(&http, &base, None).await.ok()?;
            Some((idx, FoundServer { port, base, models }))
        });
    }
    let mut found = vec![];
    while let Some(res) = set.join_next().await {
        if let Ok(Some(item)) = res {
            found.push(item);
        }
    }
    found.sort_by_key(|(idx, _)| *idx);
    found.into_iter().map(|(_, s)| s).collect()
}

fn used_servers(config: &FsPath) -> Vec<Value> {
    let cfg = agent::Config::load(config).unwrap_or_default();
    cfg.agents
        .iter()
        .filter(|a| a.command.get(1).is_some_and(|c| c == "ask"))
        .map(|a| {
            // S64: where its key is, never the key: the page offers to move a key file into the keyring
            let at = key_arg(&a.command).map(|(_, v)| v);
            let ring = at.as_deref().is_some_and(|v| v.starts_with("keyring:"));
            json!({
                "name": a.name,
                "base": a.command.iter().skip_while(|c| *c != "--endpoint").nth(1),
                "models": a.models.iter().map(|m| m.name.clone()).collect::<Vec<_>>(),
                "model_ids": a.models.iter().filter_map(|m| m.id.clone()).collect::<Vec<_>>(),
                "key": at.as_ref().map(|_| if ring { "keyring" } else { "file" }),
                "key_file": at.filter(|_| !ring).map(|v| tilde(FsPath::new(&v))),
            })
        })
        .collect()
}

pub async fn local(State(app): State<Arc<App>>, Query(q): Query<HashMap<String, String>>) -> Response {
    let scan = q.get("scan").is_some_and(|v| v == "1" || v == "true");
    let servers = if scan { probe_local_ports(LOCAL_PORTS, PROBE_TIMEOUT).await } else { vec![] };
    let cfg = app.files.config.clone();
    let (hw, used) = tokio::task::spawn_blocking(move || (hardware(), used_servers(&cfg))).await.unwrap_or_default();
    Json(json!({"hardware": hw, "servers": servers, "agents": used})).into_response()
}

#[derive(serde::Deserialize)]
pub struct ServerReq {
    pub(crate) name: String,
    pub(crate) base: String,
    pub(crate) model: String,
    #[serde(default)]
    pub(crate) key: String,
    /// the person said yes to a key file because there is no keyring here
    #[serde(default)]
    pub(crate) file_ok: bool,
}

/// a short agent or model name: lower case letters, digits, dots and dashes
pub(crate) fn short_name(s: &str, max: usize) -> String {
    let t: String = s.rsplit('/').next().unwrap_or(s).to_lowercase().chars().map(|c| if c.is_ascii_alphanumeric() || c == '.' { c } else { '-' }).collect();
    t.split('-').filter(|p| !p.is_empty()).collect::<Vec<_>>().join("-").chars().take(max).collect()
}

/// adds a model of an OpenAI compatible server as an agent
pub(crate) async fn add_server(State(app): State<Arc<App>>, Json(r): Json<ServerReq>) -> Response {
    let base = r.base.trim().trim_end_matches('/').to_string();
    let (name, model, key) = (short_name(&r.name, 24), r.model.trim().to_string(), r.key.trim().to_string());
    let local = crate::term::is_local_http(&base);
    if name.is_empty() || model.is_empty() || model.len() > 200 || !(base.starts_with("https://") || base.starts_with("http://")) {
        return fail(StatusCode::BAD_REQUEST, "Give a name, the server address (it starts with http:// or https://) and a model.");
    }
    if !local && base.starts_with("http://") && !key.is_empty() {
        return fail(StatusCode::BAD_REQUEST, "A key is sent only over https, or to a server on this computer.");
    }
    if let Err(e) = models_at(&base, Some(&key)).await {
        let next = if local { "Start the server or check the address and the key" } else { "Check the key and the address" };
        return fail(StatusCode::BAD_REQUEST, &format!("{e} {next}, then try again."));
    }
    // agents.json names where the key is, never the key (S64: the keyring, a file only after a yes)
    let mut kept = None;
    if !key.is_empty() {
        match crate::keys::keep(&name, &key, r.file_ok) {
            Ok(k) => kept = Some(k),
            Err(crate::keys::Fail::NoKeyring(why)) => {
                // a question, not a failure: the page asks and sends file_ok
                return Json(json!({"ask": format!("{why} Keep the key in a file only you can read instead?"), "no_keyring": true})).into_response();
            }
            Err(crate::keys::Fail::Other(e)) => return fail(StatusCode::INTERNAL_SERVER_ERROR, &e),
        }
    }
    match add_model_server(&app.files.config, &name, &base, &model, &model, kept.as_ref().map(|k| k.at()).as_deref()) {
        Ok((added, writer)) => Json(json!({"added": added, "writer": writer, "key_note": kept.map(|k| k.note())})).into_response(),
        Err(e) => fail(StatusCode::BAD_REQUEST, &e),
    }
}

/// a saved model server asks for extra headers kept at `at` (replaces an earlier one)
pub(crate) fn set_headers_arg(config: &FsPath, name: &str, at: &str) -> Result<(), String> {
    edit_config(config, |o| {
        let list = o.get_mut("agents").and_then(Value::as_array_mut).ok_or("\"agents\" is not a list.")?;
        let a = list.iter_mut().find(|a| a["name"] == name).ok_or("The agent is gone from agents.json.")?;
        let mut cmd: Vec<Value> = a["command"].as_array().cloned().unwrap_or_default();
        if let Some(i) = cmd.iter().position(|c| c == "--headers-in") {
            cmd.drain(i..(i + 2).min(cmd.len()));
        }
        cmd.extend([json!("--headers-in"), json!(at)]);
        a["command"] = json!(cmd);
        Ok(())
    })
}

/// the value after `flag` in a saved command (a JSON list of strings)
pub(crate) fn flag_of(command: &Value, flag: &str) -> Option<String> {
    let c = serde_json::from_value::<Vec<String>>(command.clone()).ok()?;
    c.iter().position(|x| x == flag).and_then(|i| c.get(i + 1)).cloned()
}

/// where a model server's key is: the index of its flag in the command and the value (keyring:<name> or a file)
pub(crate) fn key_arg(cmd: &[String]) -> Option<(usize, String)> {
    let i = cmd.iter().position(|c| c == "--key-in" || c == "--key-file")?;
    Some((i, cmd.get(i + 1)?.clone()))
}

#[derive(serde::Deserialize)]
pub struct NameReq {
    name: String,
}

async fn key_to_keyring_route(State(app): State<Arc<App>>, Json(r): Json<NameReq>) -> Response {
    match key_to_keyring(&app.files.config, &r.name) {
        // no keyring here is an answer, not a failure: the page shows why and nothing changed
        Ok((moved, note)) => Json(json!({"note": note, "moved": moved})).into_response(),
        Err(e) => fail(StatusCode::BAD_REQUEST, &e),
    }
}

/// S64: moves a model server's key from its file into the system keyring. agents.json points there only after the
/// keyring gave the key back; hi.ai's own key file goes after that, a file of the person's stays (other programs may
/// read it). Without a keyring nothing changes: Ok with false and why.
pub(crate) fn key_to_keyring(config: &FsPath, name: &str) -> Result<(bool, String), String> {
    let cfg = agent::Config::load(config)?;
    let a = cfg.agents.iter().find(|a| a.name == name && a.command.get(1).is_some_and(|c| c == "ask")).ok_or_else(|| format!("Setup has no model server '{name}'."))?;
    let (_, at) = key_arg(&a.command).ok_or_else(|| format!("{name} has no key."))?;
    let ring = format!("keyring:{name}");
    if at.starts_with("keyring:") {
        return Ok((true, format!("The key of {name} is in the system keyring already.")));
    }
    let key = crate::keys::read(&at)?;
    let shown = tilde(FsPath::new(&at));
    match crate::keys::keep(name, &key, false) {
        Err(crate::keys::Fail::NoKeyring(why)) => return Ok((false, format!("{why} The key stays in {shown}."))),
        Err(crate::keys::Fail::Other(why)) => return Err(format!("{why} The key stays in {shown}.")),
        Ok(_) => {}
    }
    edit_config(config, |o| {
        let a = o.get_mut("agents").and_then(Value::as_array_mut).and_then(|l| l.iter_mut().find(|a| a["name"] == name)).ok_or("The model server is gone from agents.json.")?;
        let cmd = a["command"].as_array_mut().ok_or("\"command\" is not a list.")?;
        let i = cmd.iter().position(|c| c == "--key-in" || c == "--key-file").ok_or("The key setting is gone from agents.json.")?;
        cmd[i] = json!("--key-in");
        *cmd.get_mut(i + 1).ok_or("The key setting in agents.json has no value.")? = json!(ring);
        Ok(())
    })?;
    // read back: agents.json points at the keyring, and the keyring gives this key
    let points = agent::Config::load(config).ok().and_then(|c| c.agents.iter().find(|a| a.name == name).and_then(|a| key_arg(&a.command))).is_some_and(|(_, v)| v == ring);
    if !points || crate::keys::read(&ring).ok().as_deref() != Some(key.as_str()) {
        return Err(format!("The keyring or agents.json did not read back as written; {shown} stays."));
    }
    let file = crate::projects::expand(&at);
    if file == crate::keys::own_file(name) {
        fs::remove_file(&file).map_err(|e| format!("The key is in the system keyring, but {shown} could not be removed: {e}"))?;
        Ok((true, format!("The key of {name} is in the system keyring; its file is gone.")))
    } else {
        Ok((true, format!("The key of {name} is in the system keyring. Your file {shown} stays, since other programs may read it; delete it when nothing else needs it.")))
    }
}

/// an OpenAI compatible server's model as an agent in agents.json (`hi-ai ask --endpoint`): its key "agent/model",
/// and whether it became the idea writer, which it does only when none is set (without one the idea box cannot run)
pub(crate) fn add_model_server(config: &FsPath, name: &str, base: &str, model_id: &str, model_name: &str, key_at: Option<&str>) -> Result<(String, bool), String> {
    let exe = crate::desktop::exe().map(|p| p.display().to_string()).unwrap_or_else(|_| "hi-ai".into());
    let mut command = vec![exe, "ask".into(), "--endpoint".into(), base.to_string()];
    if let Some(at) = key_at {
        command.extend(["--key-in".into(), at.to_string()]);
    }
    let m = json!({"name": short_name(model_name, 40), "id": model_id});
    let key = format!("{name}/{}", m["name"].as_str().unwrap_or_default());
    let mut writer = false;
    edit_config(config, |o| {
        if !o.contains_key("idea") {
            o.insert("idea".into(), json!(key));
            writer = true;
        }
        let list = o.entry("agents").or_insert_with(|| json!([])).as_array_mut().ok_or("\"agents\" is not a list.")?;
        match list.iter_mut().find(|a| a["name"] == name) {
            Some(a) if a["command"].get(1) == Some(&json!("ask")) => {
                let mut command = command.clone();
                // a model added without a key keeps the key the server already has (the page clears the key field after each add)
                let had = serde_json::from_value::<Vec<String>>(a["command"].clone()).ok().and_then(|c| key_arg(&c));
                if let (None, Some((_, at))) = (key_at, had) {
                    command.extend(["--key-in".into(), at]);
                }
                // and its saved headers, until the page sends new ones
                if let Some(at) = flag_of(&a["command"], "--headers-in") {
                    command.extend(["--headers-in".into(), at]);
                }
                a["command"] = json!(command);
                let models = a["models"].as_array_mut().ok_or("\"models\" is not a list.")?;
                if !models.iter().any(|x| x["id"] == m["id"]) {
                    models.push(m.clone());
                }
            }
            Some(_) => return Err(format!("An agent called {name} already exists and is not a model server. Pick another name.")),
            None => list.push(json!({"name": name, "command": command, "model_flag": "--model", "models": [m]})),
        }
        Ok(())
    })?;
    Ok((key, writer))
}

#[derive(serde::Deserialize)]
pub struct StarterReq {
    #[serde(default)]
    yes: bool,
}

/// writes the starter agents.json after a yes, for the CLIs found now, and never over a file
pub async fn write_starter_route(State(app): State<Arc<App>>, Json(r): Json<StarterReq>) -> Response {
    if !r.yes {
        return fail(StatusCode::BAD_REQUEST, "The file is written only after a yes.");
    }
    let path = std::env::var_os("PATH").unwrap_or_default();
    let found: Vec<String> = TOOLS.iter().filter(|t| t.group == Group::Agent && tool_found(t, &path)).map(|t| t.id.to_string()).collect();
    match write_starter(&app.files.config, &found) {
        Ok(()) => Json(json!({"written": tilde(&app.files.config)})).into_response(),
        Err(e) => fail(StatusCode::BAD_REQUEST, &e),
    }
}

/// The terminal's command: the table's install command for this system, run by a shell.
/// HI_AI_SETUP_SHOW=1 only prints that command instead, for trying the page without installing.
fn launch_cmd(cmd: &str) -> Vec<String> {
    if std::env::var("HI_AI_SETUP_SHOW").is_ok_and(|v| v == "1") {
        return ["sh", "-c", "printf '%s\\n' \"$0\"", cmd].map(String::from).to_vec();
    }
    ["sh", "-c", cmd].map(String::from).to_vec()
}

/// opens a hi.ai terminal that runs the tool's install command; the id picks a row of the table, nothing else comes from the request
pub async fn install(State(app): State<Arc<App>>, Path(id): Path<String>) -> Response {
    // the command comes from hi.ai's own tables, never from the request: the id only picks a row
    let cmd = match (tool(&id), crate::catalog::find(&id)) {
        (Some(t), _) => (t.install)(family()),
        (None, Some(c)) => crate::catalog::install_for(&c, family()),
        (None, None) => return fail(StatusCode::NOT_FOUND, "That is not a tool hi.ai knows."),
    };
    let Some(cmd) = cmd else {
        let seen = chosen().map_or_else(|| here().pretty_name.clone(), |f| f.name().to_string());
        let seen = if seen.is_empty() { "an unnamed system".to_string() } else { seen };
        let msg = format!("hi.ai saw {seen}. It has no confirmed install command for it. Use the install page.");
        return (StatusCode::BAD_REQUEST, Json(json!({"error": msg, "system": seen}))).into_response();
    };
    let tid = format!("setup-{id}");
    if app.board.term(&tid).is_some_and(|t| t.exit_code().is_none()) {
        return Json(json!({"term": tid, "command": cmd})).into_response();
    }
    match term::Term::spawn_env(&launch_cmd(cmd), None, &[], term::RING_CAP, |_| {}) {
        Ok(t) => {
            app.board.put_term(&tid, t);
            Json(json!({"term": tid, "command": cmd})).into_response()
        }
        Err(e) => fail(StatusCode::BAD_REQUEST, &e),
    }
}

/// opens a hi.ai terminal with the agent's own sign-in; the id picks a row, nothing else comes from the request
async fn signin(State(app): State<Arc<App>>, Path(id): Path<String>) -> Response {
    let Some((_, cmd)) = SIGNIN.iter().find(|s| s.0 == id) else {
        return fail(StatusCode::NOT_FOUND, "hi.ai does not know how this agent signs in. Open it once in a terminal.");
    };
    let tid = format!("signin-{id}");
    if app.board.term(&tid).is_some_and(|t| t.exit_code().is_none()) {
        return Json(json!({"term": tid})).into_response();
    }
    let argv: Vec<String> = cmd.iter().map(|s| s.to_string()).collect();
    match term::Term::spawn_env(&argv, None, &[], term::RING_CAP, |_| {}) {
        Ok(t) => {
            app.board.put_term(&tid, t);
            Json(json!({"term": tid})).into_response()
        }
        Err(e) => fail(StatusCode::BAD_REQUEST, &e),
    }
}

// ---------- git and code hosts: read-only checks, open project remotes, self-hosted kind ----------

#[derive(Serialize, Debug, Clone, PartialEq)]
pub struct GitTool {
    pub installed: bool,
    pub version: Option<String>,
    pub path: Option<String>,
    pub install: Option<String>,
    pub needs_root: bool,
}

#[derive(Serialize, Debug, Clone, PartialEq)]
pub struct GitHostCli {
    pub id: &'static str,
    pub host: &'static str,
    pub name: &'static str,
    pub installed: bool,
    pub version: Option<String>,
    pub path: Option<String>,
    pub page: &'static str,
}

#[derive(Serialize, Debug, Clone, PartialEq)]
pub struct GitRemote {
    pub name: String,
    pub url: String,
    pub host: Option<String>,
    /// "github", "gitlab", "self_hosted", or "local"
    pub detected: &'static str,
    /// user-picked kind for self_hosted ("gitlab", "gitea", "forgejo"); never guessed
    pub picked_kind: Option<String>,
}

#[derive(Serialize, Debug, Clone, PartialEq)]
pub struct GitProject {
    pub name: String,
    pub folder: String,
    pub is_repo: bool,
    pub remotes: Vec<GitRemote>,
}

#[derive(Serialize, Debug, Clone, PartialEq)]
pub struct GitReport {
    pub git: GitTool,
    pub user_name: Option<String>,
    pub user_email: Option<String>,
    pub ssh_keys: Vec<String>,
    pub host_clis: Vec<GitHostCli>,
    pub project: Option<GitProject>,
}

struct HostCliDef {
    id: &'static str,
    host: &'static str,
    page: &'static str,
}

// Each binary name and source URL confirmed at the tool's own repository (14 Nov 2026):
// - gh: https://github.com/cli/cli (GitHub CLI)
// - glab: https://gitlab.com/gitlab-org/cli (GitLab CLI)
// - gt: https://gitea.com/gitea/cli (Gitea CLI, replaced tea)
// - fj: https://codeberg.org/forgejo-contrib/forgejo-cli (Forgejo CLI)
const HOST_CLIS: &[HostCliDef] = &[
    HostCliDef { id: "gh", host: "GitHub", page: "https://cli.github.com/" },
    HostCliDef { id: "glab", host: "GitLab", page: "https://gitlab.com/gitlab-org/cli" },
    HostCliDef { id: "gt", host: "Gitea", page: "https://gitea.com/gitea/cli" },
    HostCliDef { id: "fj", host: "Forgejo", page: "https://codeberg.org/forgejo-contrib/forgejo-cli" },
];

/// checks only file names in ~/.ssh for public key files; never opens or reads any key file
fn ssh_pub_files(home: &FsPath) -> Vec<String> {
    let Ok(entries) = fs::read_dir(home.join(".ssh")) else { return vec![] };
    let mut out: Vec<String> = entries
        .flatten()
        .filter_map(|e| {
            let p = e.path();
            let name = e.file_name().into_string().ok()?;
            (p.is_file() && name.ends_with(".pub")).then(|| format!("~/.ssh/{name}"))
        })
        .collect();
    out.sort();
    out
}

/// extracts the hostname from a git remote URL in https, ssh://, git:// or scp-like form; None for local paths
pub fn remote_host(raw: &str) -> Option<String> {
    let s = raw.trim();
    if s.is_empty() {
        return None;
    }
    let host = if let Some((scheme, rest)) = s.split_once("://") {
        if scheme.eq_ignore_ascii_case("file") {
            return None;
        }
        let auth = rest.split(['/', '?', '#']).next()?;
        let after_at = auth.rsplit_once('@').map_or(auth, |(_, h)| h);
        strip_port(after_at)?
    } else {
        let b = s.as_bytes();
        if s.starts_with('/') || s.starts_with("./") || s.starts_with("../") || s.starts_with('~') {
            return None;
        }
        if b.len() >= 2 && b[0].is_ascii_alphabetic() && b[1] == b':' && b.get(2).is_none_or(|&c| c == b'\\' || c == b'/') {
            return None;
        }
        let (before_colon, _) = s.split_once(':')?;
        if before_colon.contains('/') || before_colon.contains('\\') {
            return None;
        }
        let after_at = before_colon.rsplit_once('@').map_or(before_colon, |(_, h)| h);
        strip_bracketed(after_at)?
    };
    let h = host.trim_end_matches('.').to_ascii_lowercase();
    (!h.is_empty()).then_some(h)
}

fn strip_bracketed(s: &str) -> Option<&str> {
    if let Some(rest) = s.strip_prefix('[') {
        rest.split_once(']').map(|(h, _)| h)
    } else {
        Some(s)
    }
}

fn strip_port(s: &str) -> Option<&str> {
    if let Some(rest) = s.strip_prefix('[') {
        return rest.split_once(']').map(|(h, _)| h);
    }
    Some(s.split_once(':').map_or(s, |(h, _)| h))
}

/// redacts embedded password/token in scheme://user:secret@host remote URLs so secrets are never shown
pub fn redact_remote_url(raw: &str) -> String {
    let Some((scheme, rest)) = raw.split_once("://") else { return raw.to_string() };
    let auth_end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let (auth, tail) = rest.split_at(auth_end);
    let Some((user_info, host)) = auth.rsplit_once('@') else { return raw.to_string() };
    let Some((user, _)) = user_info.split_once(':') else { return raw.to_string() };
    format!("{scheme}://{user}:***@{host}{tail}")
}

/// classifies a parsed remote host without guessing self-hosted kinds or touching the network
pub fn classify_host(host: Option<&str>) -> &'static str {
    match host {
        None => "local",
        Some("github.com" | "ssh.github.com") => "github",
        Some("gitlab.com" | "altssh.gitlab.com") => "gitlab",
        Some(_) => "self_hosted",
    }
}

fn resolve_git_dir(project: &FsPath) -> Option<PathBuf> {
    let dot = project.join(".git");
    if dot.is_dir() {
        return Some(dot);
    }
    if dot.is_file() {
        let text = fs::read_to_string(&dot).ok()?;
        let rel = text.lines().find_map(|l| l.trim().strip_prefix("gitdir:"))?.trim();
        let target = if FsPath::new(rel).is_absolute() { PathBuf::from(rel) } else { project.join(rel) };
        if target.is_dir() {
            return Some(target);
        }
    }
    None
}

fn repo_config_path(git_dir: &FsPath) -> PathBuf {
    let direct = git_dir.join("config");
    if direct.is_file() {
        return direct;
    }
    if let Ok(common) = fs::read_to_string(git_dir.join("commondir")) {
        let rel = common.trim();
        if !rel.is_empty() {
            let base = if FsPath::new(rel).is_absolute() { PathBuf::from(rel) } else { git_dir.join(rel) };
            let cfg = base.join("config");
            if cfg.is_file() {
                return cfg;
            }
        }
    }
    direct
}

fn clean_ini_value(raw: &str) -> String {
    let mut out = String::new();
    let mut in_quotes = false;
    let mut escape = false;
    for ch in raw.trim().chars() {
        if escape {
            out.push(ch);
            escape = false;
            continue;
        }
        match ch {
            '\\' if in_quotes => escape = true,
            '"' => in_quotes = !in_quotes,
            '#' | ';' if !in_quotes => break,
            _ => out.push(ch),
        }
    }
    out.trim().to_string()
}

fn parse_git_config(text: &str) -> (Option<String>, Option<String>, Vec<(String, String)>) {
    enum Sec {
        Other,
        User,
        Remote(String),
    }
    let (mut name, mut email) = (None, None);
    let mut remotes: Vec<(String, String)> = vec![];
    let mut sec = Sec::Other;
    for line in text.lines() {
        let t = line.trim();
        if t.is_empty() || t.starts_with('#') || t.starts_with(';') {
            continue;
        }
        if let Some(inner) = t.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
            let inner = inner.trim();
            if inner.eq_ignore_ascii_case("user") {
                sec = Sec::User;
            } else if let Some(rest) = inner.get(..6).filter(|p| p.eq_ignore_ascii_case("remote")).and_then(|_| inner[6..].trim().strip_prefix('"')).and_then(|r| r.strip_suffix('"')) {
                sec = Sec::Remote(rest.to_string());
            } else {
                sec = Sec::Other;
            }
            continue;
        }
        let Some((k, v)) = t.split_once('=') else { continue };
        let k = k.trim();
        let v = clean_ini_value(v);
        if v.is_empty() {
            continue;
        }
        match &sec {
            Sec::User if k.eq_ignore_ascii_case("name") => name = Some(v),
            Sec::User if k.eq_ignore_ascii_case("email") => email = Some(v),
            Sec::Remote(r) if k.eq_ignore_ascii_case("url") && !remotes.iter().any(|(rn, ru)| rn == r && ru == &v) => {
                remotes.push((r.clone(), v));
            }
            _ => {}
        }
    }
    (name, email, remotes)
}

fn parse_git_remote_v(text: &str) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = vec![];
    for line in text.lines() {
        let Some((name, rest)) = line.split_once('\t') else { continue };
        let name = name.trim();
        let url = rest.trim().strip_suffix(" (fetch)").or_else(|| rest.trim().strip_suffix(" (push)")).unwrap_or(rest.trim()).trim();
        if !name.is_empty() && !url.is_empty() && !out.iter().any(|(n, u)| n == name && u == url) {
            out.push((name.to_string(), url.to_string()));
        }
    }
    out
}

fn git_cmd_out(bin: &FsPath, dir: Option<&FsPath>, args: &[&str], home: &FsPath, isolated: bool) -> Option<String> {
    let mut c = Command::new(bin);
    if let Some(d) = dir {
        c.arg("-C").arg(d);
    }
    c.args(args).env("GIT_TERMINAL_PROMPT", "0").stdin(Stdio::null()).stderr(Stdio::null());
    if isolated {
        c.env("HOME", home).env("XDG_CONFIG_HOME", home.join(".config")).env("GIT_CONFIG_NOSYSTEM", "1");
    }
    let out = output_within(c, 5)?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

fn git_hosts_path() -> PathBuf {
    crate::agent::config_dir().join("git-hosts.json")
}

fn read_git_hosts(path: &FsPath) -> std::collections::BTreeMap<String, String> {
    let Ok(bytes) = fs::read(path) else { return Default::default() };
    let Ok(Value::Object(map)) = serde_json::from_slice(&bytes) else { return Default::default() };
    map.into_iter()
        .filter_map(|(k, v)| {
            let kind = v.as_str()?;
            matches!(kind, "gitlab" | "gitea" | "forgejo").then(|| (k.to_ascii_lowercase(), kind.to_string()))
        })
        .collect()
}

fn valid_git_host(host: &str) -> Option<String> {
    let h = host.trim().trim_end_matches('.').to_ascii_lowercase();
    if h.is_empty() || h.len() > 253 || h.chars().any(|c| c.is_whitespace() || c.is_control() || matches!(c, '/' | '\\' | '@')) {
        return None;
    }
    Some(h)
}

pub fn set_git_host_in(path: &FsPath, host: &str, kind: &str) -> Result<Option<String>, String> {
    let Some(host) = valid_git_host(host) else {
        return Err("Invalid host name.".into());
    };
    let kind = kind.trim().to_ascii_lowercase();
    if !matches!(kind.as_str(), "" | "gitlab" | "gitea" | "forgejo") {
        return Err("Pick GitLab, Gitea or Forgejo.".into());
    }
    let mut map = read_git_hosts(path);
    let saved = if kind.is_empty() {
        map.remove(&host);
        None
    } else {
        map.insert(host, kind.clone());
        Some(kind)
    };
    crate::savefile::save(path, &map).map_err(|e| format!("Cannot save git host choice: {e}"))?;
    Ok(saved)
}

pub fn git_report_in(home: &FsPath, project: Option<(&str, &FsPath)>, hosts_file: &FsPath, f: Family, path: &OsStr, isolated: bool) -> GitReport {
    let git_bin = crate::verify::installed("git", path).then(|| on_path("git", path)).flatten();
    let version = git_bin.as_ref().and_then(|_| crate::verify::state("git", path)).and_then(|p| p.version);
    let install = git_cmd(f).map(String::from);
    let git = GitTool { installed: git_bin.is_some(), version, path: git_bin.as_ref().map(|b| tilde(b)), needs_root: install.as_deref().is_some_and(|c| c.starts_with("sudo ")), install };

    let proj_dir = project.map(|(_, d)| d);
    let git_dir = proj_dir.and_then(resolve_git_dir);
    let cli_repo = proj_dir.is_some_and(|dir| git_bin.as_ref().and_then(|b| git_cmd_out(b, Some(dir), &["rev-parse", "--git-dir"], home, isolated)).is_some());

    // read global + local config files directly as a fallback when git is missing or a temp folder has a bare .git/config
    let mut ini_name = None;
    let mut ini_email = None;
    let mut ini_remotes = vec![];
    for (is_proj, cfg) in [(false, Some(home.join(".config/git/config"))), (false, Some(home.join(".gitconfig"))), (true, git_dir.as_deref().map(repo_config_path))] {
        let Some(cfg) = cfg else { continue };
        if let Ok(text) = fs::read_to_string(&cfg) {
            let (n, e, r) = parse_git_config(&text);
            if n.is_some() {
                ini_name = n;
            }
            if e.is_some() {
                ini_email = e;
            }
            if is_proj {
                ini_remotes = r;
            }
        }
    }

    let git_val = |args: &[&str]| git_bin.as_ref().and_then(|b| git_cmd_out(b, cli_repo.then_some(proj_dir).flatten(), args, home, isolated)).and_then(|s| first_line(&s));
    let (user_name, user_email) = if proj_dir.is_some() && !cli_repo && git_dir.is_some() {
        (ini_name.or_else(|| git_val(&["config", "--get", "user.name"])), ini_email.or_else(|| git_val(&["config", "--get", "user.email"])))
    } else {
        (git_val(&["config", "--get", "user.name"]).or(ini_name), git_val(&["config", "--get", "user.email"]).or(ini_email))
    };

    let host_clis = HOST_CLIS
        .iter()
        .map(|c| {
            let bin = crate::verify::installed(c.id, path).then(|| on_path(c.id, path)).flatten();
            let ver = bin.as_ref().and_then(|_| crate::verify::state(c.id, path)).and_then(|p| p.version);
            GitHostCli { id: c.id, host: c.host, name: c.id, installed: bin.is_some(), version: ver, path: bin.as_ref().map(|b| tilde(b)), page: c.page }
        })
        .collect();

    let hosts_map = read_git_hosts(hosts_file);
    let project = project.map(|(proj_name, dir)| {
        let is_repo = cli_repo || git_dir.is_some();
        let raw_remotes = if is_repo {
            git_bin.as_ref().filter(|_| cli_repo).and_then(|b| git_cmd_out(b, Some(dir), &["remote", "-v"], home, isolated)).map(|s| parse_git_remote_v(&s)).unwrap_or(ini_remotes)
        } else {
            vec![]
        };
        let remotes = raw_remotes
            .into_iter()
            .map(|(name, url)| {
                let host = remote_host(&url);
                let detected = classify_host(host.as_deref());
                let picked_kind = (detected == "self_hosted").then(|| host.as_ref().and_then(|h| hosts_map.get(h).cloned())).flatten();
                GitRemote { name, url: redact_remote_url(&url), host, detected, picked_kind }
            })
            .collect();
        GitProject { name: proj_name.to_string(), folder: tilde(dir), is_repo, remotes }
    });

    GitReport { git, user_name, user_email, ssh_keys: ssh_pub_files(home), host_clis, project }
}

pub async fn git_state() -> Response {
    let path = std::env::var_os("PATH").unwrap_or_default();
    let f = family();
    let report = tokio::task::spawn_blocking(move || {
        let home = crate::budget::home_dir();
        let proj = crate::projects::here_named().or_else(|| {
            std::env::var_os("HI_AI_PROJECT").filter(|v| !v.is_empty()).map(|v| {
                let p = PathBuf::from(v);
                let n = p.file_name().map(|x| x.to_string_lossy().to_string()).unwrap_or_else(|| "project".into());
                (n, p)
            })
        });
        let p_ref = proj.as_ref().map(|(n, d)| (n.as_str(), d.as_path()));
        git_report_in(&home, p_ref, &git_hosts_path(), f, &path, false)
    })
    .await;
    match report {
        Ok(r) => Json(r).into_response(),
        Err(_) => fail(StatusCode::INTERNAL_SERVER_ERROR, "Reading git setup failed."),
    }
}

#[derive(Deserialize)]
pub struct GitHostReq {
    host: String,
    #[serde(default)]
    kind: String,
}

pub async fn set_git_host(Json(r): Json<GitHostReq>) -> Response {
    match set_git_host_in(&git_hosts_path(), &r.host, &r.kind) {
        Ok(kind) => Json(json!({"host": r.host.trim().trim_end_matches('.').to_ascii_lowercase(), "kind": kind})).into_response(),
        Err(e) => fail(StatusCode::BAD_REQUEST, &e),
    }
}

/// this module's routes; main.rs merges them into the listener, behind its doors
pub(crate) fn routes() -> axum::Router<std::sync::Arc<crate::App>> {
    use axum::routing::{get, post};
    axum::Router::new()
        .route("/setup.json", get(state))
        .route("/setup/connections.json", get(connections))
        .route("/setup/connection", post(connection_change))
        .route("/setup/local.json", get(local))
        .route("/setup/model-server", post(add_server))
        .route("/setup/key-to-keyring", post(key_to_keyring_route))
        .route("/setup/system", post(set_system))
        .route("/setup/starter", post(write_starter_route))
        .route("/setup/install/{id}", post(install))
        .route("/setup/signin/{id}", post(signin))
        .route("/setup/signin.json", get(signin_state))
        .route("/setup/cloud.json", get(cloud))
        .route("/setup/first-answer", post(first_answer))
        .route("/setup/git.json", get(git_state))
        .route("/setup/git-host", post(set_git_host))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent::tests::tmp;

    /// a tool that prints more than a pipe holds (a long model list) is read while it runs, not stuck until the time limit
    #[cfg(unix)]
    #[test]
    fn a_long_output_is_read_whole_and_in_time() {
        let started = Instant::now();
        let (out, err) = run_capture(FsPath::new("sh"), &["-c", "head -c 300000 /dev/zero | tr '\\0' a; echo done >&2"], Duration::from_secs(10)).unwrap();
        assert_eq!((out.len(), err.trim()), (300_000, "done"));
        assert!(started.elapsed() < Duration::from_secs(5), "{:?}", started.elapsed());
    }

    #[test]
    fn state_from_applies_each_tools_rule() {
        assert_eq!(state_from(CheckKind::None, Some(0), "ok"), SignState::NotKnown);
        assert_eq!(state_from(CheckKind::None, Some(1), ""), SignState::NotKnown);
        assert_eq!(state_from(CheckKind::None, None, ""), SignState::NotKnown);

        // codex: only exit 0 -> signed_in; only exit 1 with "Not logged in" -> signed_out; anything else -> not_known
        assert_eq!(state_from(CheckKind::CodexStatus, Some(0), "Logged in using ChatGPT"), SignState::SignedIn);
        assert_eq!(state_from(CheckKind::CodexStatus, Some(1), "Not logged in\n"), SignState::SignedOut);
        assert_eq!(state_from(CheckKind::CodexStatus, Some(1), "error: unknown flag"), SignState::NotKnown);
        assert_eq!(state_from(CheckKind::CodexStatus, Some(1), ""), SignState::NotKnown);
        assert_eq!(state_from(CheckKind::CodexStatus, Some(2), "Not logged in"), SignState::NotKnown);
        assert_eq!(state_from(CheckKind::CodexStatus, Some(127), ""), SignState::NotKnown);
        assert_eq!(state_from(CheckKind::CodexStatus, None, "Not logged in"), SignState::NotKnown);

        // claude: parsed JSON loggedIn boolean only; anything else -> not_known
        assert_eq!(state_from(CheckKind::JsonLoggedIn, Some(0), r#"{"loggedIn": true}"#), SignState::SignedIn);
        assert_eq!(state_from(CheckKind::JsonLoggedIn, Some(0), r#"{"loggedIn": false}"#), SignState::SignedOut);
        assert_eq!(state_from(CheckKind::JsonLoggedIn, Some(1), r#"{"loggedIn": false}"#), SignState::SignedOut);
        assert_eq!(state_from(CheckKind::JsonLoggedIn, Some(1), ""), SignState::NotKnown);
        assert_eq!(state_from(CheckKind::JsonLoggedIn, Some(0), ""), SignState::NotKnown);
        assert_eq!(state_from(CheckKind::JsonLoggedIn, Some(0), r#"{"ok": true}"#), SignState::NotKnown);
        assert_eq!(state_from(CheckKind::JsonLoggedIn, Some(1), "usage error"), SignState::NotKnown);
        assert_eq!(state_from(CheckKind::JsonLoggedIn, None, r#"{"loggedIn": true}"#), SignState::NotKnown);

        // opencode: only "No authenticated integrations" at exit 0 is signed_out; everything else stays not_known
        assert_eq!(state_from(CheckKind::OpenCodeList, Some(0), "No authenticated integrations\n"), SignState::SignedOut);
        assert_eq!(state_from(CheckKind::OpenCodeList, Some(1), "No authenticated integrations\n"), SignState::NotKnown);
        assert_eq!(state_from(CheckKind::OpenCodeList, Some(0), ""), SignState::NotKnown);
        assert_eq!(state_from(CheckKind::OpenCodeList, Some(0), "   \n"), SignState::NotKnown);
        assert_eq!(state_from(CheckKind::OpenCodeList, Some(0), "Anthropic  oauth\n"), SignState::NotKnown);
        assert_eq!(state_from(CheckKind::OpenCodeList, Some(1), "Anthropic  oauth\n"), SignState::NotKnown);
        assert_eq!(state_from(CheckKind::OpenCodeList, None, "No authenticated integrations\n"), SignState::NotKnown);
    }

    #[cfg(unix)]
    #[test]
    fn sign_in_rows_say_what_is_found_and_ask_the_agent() {
        let d = tmp("signin");
        let (home, bin) = (d.join("home"), d.join("bin"));
        fs::create_dir_all(home.join(".claude")).unwrap();
        fs::create_dir_all(&bin).unwrap();
        let claude = bin.join("claude");
        crate::write_script(&claude, &crate::verify::versioned("claude", "#!/bin/sh\necho '{\"loggedIn\": true, \"authMethod\": \"claude.ai\"}'\n"));
        let path = std::ffi::OsString::from(bin.as_os_str());
        let rows = sign_rows(&home, &path, |_| false);
        assert_eq!(rows.len(), 1, "only agents found on PATH: {rows:?}");
        let r = &rows[0];
        assert_eq!((r["config"].clone(), r["credentials"].clone(), r["verified"].clone(), r["state"].clone()), (json!(false), json!("none"), json!(true), json!("signed_in")));
        fs::write(home.join(".claude.json"), "{}").unwrap();
        fs::write(home.join(".claude/.credentials.json"), "{}").unwrap();
        fs::write(&claude, crate::verify::versioned("claude", "#!/bin/sh\necho '{\"loggedIn\": false}'; exit 1\n")).unwrap();
        let r = &sign_rows(&home, &path, |k| k == "ANTHROPIC_API_KEY")[0];
        assert_eq!((r["config"].clone(), r["credentials"].clone(), r["verified"].clone(), r["state"].clone()), (json!(true), json!("file"), json!(false), json!("signed_out")));
        assert_eq!(r["how"], "claude auth status --json");
        let _ = fs::remove_dir_all(&d);
    }

    #[cfg(unix)]
    #[test]
    fn the_git_host_sign_in_is_one_of_the_known_sign_ins() {
        assert!(SIGNIN.iter().any(|(id, cmd)| *id == "gh" && *cmd == ["gh", "auth", "login"]));
    }

    #[test]
    fn sign_rows_reads_status_commands_ignores_secrets_and_times_out() {
        let d = tmp("signin-states");
        let home = d.join("home");
        fs::create_dir_all(home.join(".claude")).unwrap();
        fs::create_dir_all(home.join(".hermes")).unwrap();
        fs::write(home.join(".claude/.credentials.json"), "hiai-test-secret-claude-token").unwrap();
        fs::write(home.join(".hermes/auth.json"), "hiai-test-secret-hermes-token").unwrap();

        let write_cmd = |dir: &FsPath, name: &str, body: &str| {
            let p = dir.join(name);
            crate::write_script(&p, &crate::verify::versioned(name, body));
        };

        let bin1 = d.join("bin1");
        fs::create_dir_all(&bin1).unwrap();
        write_cmd(&bin1, "codex", "#!/bin/sh\necho 'Logged in using ChatGPT'\n");
        write_cmd(&bin1, "opencode", "#!/bin/sh\necho 'No authenticated integrations'\n");
        write_cmd(&bin1, "gemini", "#!/bin/sh\nexit 0\n");
        write_cmd(&bin1, "agy", "#!/bin/sh\nexit 0\n");
        write_cmd(&bin1, "hermes", "#!/bin/sh\nexit 0\n");
        write_cmd(&bin1, "claude", "#!/bin/sh\necho '{\"loggedIn\": false}'; exit 1\n");

        let rows = sign_rows_within(&home, bin1.as_os_str(), |_| false, 2);
        let row = |id: &str| rows.iter().find(|r| r["id"] == id).unwrap_or_else(|| panic!("missing {id} in {rows:?}"));
        assert_eq!((row("codex")["state"].clone(), row("codex")["verified"].clone(), row("codex")["how"].clone()), (json!("signed_in"), json!(true), json!("codex login status")));
        assert_eq!((row("opencode")["state"].clone(), row("opencode")["verified"].clone(), row("opencode")["how"].clone()), (json!("signed_out"), json!(false), json!("opencode auth list")));
        assert_eq!((row("gemini")["state"].clone(), row("gemini")["verified"].clone(), row("gemini")["how"].clone()), (json!("not_known"), json!(null), json!(null)));
        assert_eq!((row("agy")["state"].clone(), row("agy")["verified"].clone(), row("agy")["how"].clone()), (json!("not_known"), json!(null), json!(null)));
        assert_eq!((row("hermes")["state"].clone(), row("hermes")["verified"].clone(), row("hermes")["how"].clone()), (json!("not_known"), json!(null), json!(null)));
        // the route skips a signed out agent, but not one a variable signs in
        let rows = [
            json!({"id": "claude", "state": "signed_out", "credentials": "file"}),
            json!({"id": "codex", "state": "signed_out", "credentials": "variable"}),
            json!({"id": "agy", "state": "not_known"}),
        ];
        assert_eq!(signed_out_of(&rows), ["claude"]);
        // credential file present with failing status command still reads signed_out
        assert_eq!((row("claude")["credentials"].clone(), row("claude")["state"].clone(), row("claude")["verified"].clone()), (json!("file"), json!("signed_out"), json!(false)));

        let json1 = serde_json::to_string(&rows).unwrap();
        for secret in ["hiai-test-secret-claude-token", "hiai-test-secret-hermes-token", "Logged in using ChatGPT", "No authenticated integrations"] {
            assert!(!json1.contains(secret), "secret or stdout leaked into JSON: {secret}");
        }

        let bin2 = d.join("bin2");
        fs::create_dir_all(&bin2).unwrap();
        write_cmd(&bin2, "codex", "#!/bin/sh\necho 'Not logged in'; exit 1\n");
        write_cmd(&bin2, "opencode", "#!/bin/sh\necho 'Anthropic oauth secret-entry'\n");
        write_cmd(&bin2, "claude", "#!/bin/sh\necho 'error: old version'; exit 2\n");
        let rows2 = sign_rows_within(&home, bin2.as_os_str(), |_| false, 2);
        let row2 = |id: &str| rows2.iter().find(|r| r["id"] == id).unwrap();
        assert_eq!((row2("codex")["state"].clone(), row2("codex")["verified"].clone()), (json!("signed_out"), json!(false)));
        assert_eq!((row2("opencode")["state"].clone(), row2("opencode")["verified"].clone()), (json!("not_known"), json!(null)));
        assert_eq!((row2("claude")["state"].clone(), row2("claude")["verified"].clone()), (json!("not_known"), json!(null)));
        let json2 = serde_json::to_string(&rows2).unwrap();
        for text in ["Not logged in", "Anthropic oauth", "secret-entry", "old version"] {
            assert!(!json2.contains(text), "command stdout leaked into JSON: {text}");
        }

        let bin3 = d.join("bin3");
        fs::create_dir_all(&bin3).unwrap();
        write_cmd(&bin3, "codex", "#!/bin/sh\necho 'usage: bad flag'; exit 2\n");
        write_cmd(&bin3, "claude", "#!/bin/sh\nsleep 3\n");
        let t0 = Instant::now();
        let rows3 = sign_rows_within(&home, bin3.as_os_str(), |_| false, 1);
        assert!(t0.elapsed() < Duration::from_secs(3), "hung command exceeded limit: {:?}", t0.elapsed());
        let row3 = |id: &str| rows3.iter().find(|r| r["id"] == id).unwrap();
        assert_eq!((row3("codex")["state"].clone(), row3("codex")["verified"].clone(), row3("codex")["how"].clone()), (json!("not_known"), json!(null), json!("codex login status")));
        assert_eq!((row3("claude")["state"].clone(), row3("claude")["verified"].clone(), row3("claude")["how"].clone()), (json!("not_known"), json!(null), json!("claude auth status --json")));

        // codex: the same words on stdout with exit 1 also count; on stderr with another exit code they do not
        let bin4 = d.join("bin4");
        fs::create_dir_all(&bin4).unwrap();
        write_cmd(&bin4, "codex", "#!/bin/sh\necho Not logged in; exit 1\n");
        assert_eq!(sign_rows_within(&home, bin4.as_os_str(), |_| false, 2).iter().find(|r| r["id"] == "codex").unwrap()["state"], json!("signed_out"));
        write_cmd(&bin4, "codex", "#!/bin/sh\necho Not logged in >&2; exit 2\n");
        assert_eq!(sign_rows_within(&home, bin4.as_os_str(), |_| false, 2).iter().find(|r| r["id"] == "codex").unwrap()["state"], json!("not_known"));

        let _ = fs::remove_dir_all(&d);
    }

    #[cfg(unix)]
    #[test]
    fn output_within_kills_and_reaps_timed_out_child() {
        let d = tmp("timeout-kill");
        let pidfile = d.join("child.pid");
        let script = d.join("slow.sh");
        crate::write_script(&script, &format!("#!/bin/sh\necho $$ > {}\nexec sleep 10\n", pidfile.display()));
        let mut c = std::process::Command::new(&script);
        c.stdin(Stdio::null()).stderr(Stdio::null());
        let t0 = Instant::now();
        assert!(output_within(c, 1).is_none());
        assert!(t0.elapsed() < Duration::from_secs(3), "timed out command took {:?}", t0.elapsed());
        let pid = fs::read_to_string(&pidfile).unwrap_or_default().trim().to_string();
        assert!(!pid.is_empty(), "child should have recorded its pid");
        let alive = std::process::Command::new("kill").args(["-0", &pid]).stderr(Stdio::null()).status().is_ok_and(|s| s.success());
        assert!(!alive, "timed out child {pid} must not stay alive");
        let _ = fs::remove_dir_all(&d);
    }

    /// a program the command started holds the pipe open: on a timeout it ends with the command, and after a command
    /// that ended on its own the answer still comes
    #[cfg(unix)]
    #[test]
    fn output_within_ends_what_the_command_started() {
        let d = tmp("timeout-group");
        for (name, last, want) in [("hangs", "sleep 30", None), ("ends", "echo done", Some("done\n"))] {
            let (script, pidfile) = (d.join(format!("{name}.sh")), d.join(format!("{name}.pid")));
            crate::write_script(&script, &format!("#!/bin/sh\nsleep 30 &\necho $! > {}\n{last}\n", pidfile.display()));
            let mut c = std::process::Command::new(&script);
            c.stdin(Stdio::null()).stderr(Stdio::null());
            let t0 = Instant::now();
            let out = output_within(c, 1).map(|o| String::from_utf8_lossy(&o.stdout).into_owned());
            assert_eq!(out.as_deref(), want, "{name}");
            assert!(t0.elapsed() < Duration::from_secs(6), "{name} took {:?}", t0.elapsed());
            let pid = fs::read_to_string(&pidfile).unwrap_or_default().trim().to_string();
            assert!(!pid.is_empty(), "{name}: the started program should have recorded its pid");
            let alive = || std::process::Command::new("kill").args(["-0", &pid]).stderr(Stdio::null()).status().is_ok_and(|s| s.success());
            // a moment for the system to take the ended program away
            let gone = (0..100).any(|_| {
                std::thread::sleep(Duration::from_millis(20));
                !alive()
            });
            assert!(gone, "{name}: the program it started ({pid}) must not stay alive");
        }
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn setup_html_has_no_new_hex_colour() {
        let html = include_str!("../web/setup.html");
        let style_start = html.find("<style>").unwrap();
        let style_end = html[style_start..].find("</style>").unwrap() + style_start;
        let style = &html[style_start..style_end];
        for (i, _) in style.match_indices('#') {
            let hex_len = style[i + 1..].chars().take_while(char::is_ascii_hexdigit).count();
            assert!(!(3..=8).contains(&hex_len), "hex colour found in setup.html <style> near {}", &style[i..(i + 12).min(style.len())]);
        }
    }

    #[test]
    fn a_key_moves_to_the_keyring_only_when_there_is_one() {
        let d = tmp("key-move");
        let cfg = d.join("agents.json");
        let f = d.join("k");
        fs::write(&f, "sk-x\n").unwrap();
        add_model_server(&cfg, "paid", "https://x.example/v1", "m", "m", Some(&f.display().to_string())).unwrap();
        let before = fs::read(&cfg).unwrap();
        // unit tests have no keyring: nothing changes and the person learns why
        let (moved, e) = key_to_keyring(&cfg, "paid").unwrap();
        assert!(!moved && e.contains("no system keyring") && e.contains("stays in"), "{e}");
        assert_eq!(fs::read(&cfg).unwrap(), before);
        assert!(f.exists());
        add_model_server(&cfg, "ring", "https://y.example/v1", "m", "m", Some("keyring:ring")).unwrap();
        assert!(key_to_keyring(&cfg, "ring").unwrap().1.contains("already"));
        assert!(key_to_keyring(&cfg, "nope").is_err());
        assert_eq!(key_arg(&["x".into(), "--key-file".into(), "/k".into()]), Some((1, "/k".to_string())));
        let _ = fs::remove_dir_all(&d);
    }

    /// a fake OpenAI compatible server on loopback: GET /v1/models lists one model, POST /v1/chat/completions answers
    /// with a thinking block and usage; every request head is kept so the test can check the key
    fn fake_model_server() -> (String, std::sync::Arc<std::sync::Mutex<Vec<String>>>) {
        use std::io::{Read, Write};
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}/v1", l.local_addr().unwrap());
        let seen = std::sync::Arc::new(std::sync::Mutex::new(vec![]));
        let s2 = seen.clone();
        std::thread::spawn(move || {
            for mut c in l.incoming().flatten() {
                let mut buf = vec![0u8; 65536];
                let n = c.read(&mut buf).unwrap_or(0);
                let head = String::from_utf8_lossy(&buf[..n]).to_string();
                s2.lock().unwrap().push(head.clone());
                let body = if head.starts_with("GET /v1/models") {
                    json!({"data": [{"id": "org/Small-Model:7B"}]})
                } else {
                    json!({"choices": [{"message": {"content": "<think>hmm</think>The answer."}}], "usage": {"prompt_tokens": 12, "completion_tokens": 3}})
                };
                let b = body.to_string();
                let _ = write!(c, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{b}", b.len());
            }
        });
        (base, seen)
    }

    #[tokio::test]
    async fn a_model_server_is_found_and_answers_through_the_shared_chat_client() {
        let (base, seen) = fake_model_server();
        assert_eq!(models_at(&base, None).await.unwrap(), vec!["org/Small-Model:7B".to_string()]);
        assert!(models_at("http://127.0.0.1:9/v1", None).await.unwrap_err().contains("does not answer"));
        assert_eq!(short_name("org/Small-Model:7B", 40), "small-model-7b");
        let http = reqwest::Client::new();
        let (text, usage) = crate::chat_at(&http, &format!("{base}/chat/completions"), "m", Some("k3y"), json!([{"role": "user", "content": "hi"}]), json!({})).await.unwrap();
        assert_eq!((text.as_str(), usage["prompt_tokens"].as_u64()), ("The answer.", Some(12)), "thinking is cut, usage kept");
        // the idea box's writer on a model server: one call with hi.ai's instructions, --extra must be a JSON object
        let spec = |cmd: &[&str]| agent::Spec { agent: "s".into(), model: "m".into(), command: cmd.iter().map(|c| c.to_string()).collect(), cwd: None, task_arg: false, hooks: None };
        let on = spec(&["hi-ai", "ask", "--endpoint", &base, "--extra", r#"{"reasoning_effort": "low"}"#, "--model", "m"]);
        assert_eq!(crate::server_chat(&on, "be brief", "hi").await.unwrap().unwrap(), "The answer.");
        assert!(crate::server_chat(&spec(&["claude", "-p"]), "s", "p").await.is_none(), "an agent is no model server");
        assert!(crate::server_chat(&spec(&["hi-ai", "ask", "--endpoint", &base, "--extra", "[1]"]), "s", "p").await.unwrap().unwrap_err().contains("JSON object"));
        assert!(seen.lock().unwrap().iter().any(|h| h.starts_with("POST /v1/chat/completions") && h.to_lowercase().contains("authorization: bearer k3y")));
        // a server on this computer is asked to keep the prompt prefix it read; the usage block comes back for the record
        assert!(seen.lock().unwrap().iter().any(|h| h.contains("\"cache_prompt\":true")), "cache_prompt goes to a local server");
        assert_eq!(crate::server_chat_usage(&on, "s", "p").await.unwrap().unwrap().1["completion_tokens"].as_u64(), Some(3));
        assert!(is_local_url("http://localhost:11434/v1") && !is_local_url("https://api.example.com/v1"));
    }

    /// S109: agents.json survives a kill during the write: the rename is the only step that touches it
    #[test]
    fn agents_json_survives_a_write_that_died_or_failed() {
        let d = std::env::temp_dir().join(format!("hiai-kill-{}", std::process::id()));
        fs::create_dir_all(&d).unwrap();
        let p = d.join("agents.json");
        let good = r#"{"agents": [{"name": "a", "command": ["a"], "models": [{"name": "m"}]}], "idea": "a/m"}"#;
        fs::write(&p, good).unwrap();
        // the process died after writing half of the new file
        fs::write(p.with_extension("json.new"), r#"{"agents": [{"na"#).unwrap();
        assert_eq!(fs::read_to_string(&p).unwrap(), good);
        // a new file that does not load is refused and the old one stays
        assert!(edit_config(&p, |o| {
            o.insert("agents".into(), json!("broken"));
            Ok(())
        })
        .is_err());
        assert_eq!(fs::read_to_string(&p).unwrap(), good);
        // the next write replaces the leftover, keeps the old file as a backup and leaves no temp file
        edit_config(&p, |o| {
            o.insert("judge".into(), json!("a/m"));
            Ok(())
        })
        .unwrap();
        assert_eq!(agent::Config::load(&p).unwrap().judge, "a/m");
        assert_eq!(fs::read_to_string(p.with_extension("json.bak")).unwrap(), good);
        assert!(!p.with_extension("json.new").exists());
        let _ = fs::remove_dir_all(&d);
    }

    /// S109: a write that breaks the agents.json shape is refused before anything is written; the good file stays as it is
    #[test]
    fn a_bad_shape_never_replaces_a_good_agents_json() {
        let d = std::env::temp_dir().join(format!("hiai-shape-{}", std::process::id()));
        fs::create_dir_all(&d).unwrap();
        let p = d.join("agents.json");
        let good = r#"{"agents": [{"name": "a", "command": ["a"], "models": [{"name": "m"}]}]}"#;
        fs::write(&p, good).unwrap();
        for bad in [json!("broken"), json!([{"name": "a", "command": []}]), json!([{"name": "", "command": ["a"]}]), json!([{"name": "a", "command": ["a"], "models": [{"id": "m"}]}])] {
            let err = edit_config(&p, |o| {
                o.insert("agents".into(), bad.clone());
                Ok(())
            });
            assert!(err.is_err(), "refused: {bad}");
            assert_eq!(fs::read_to_string(&p).unwrap(), good);
            assert!(!p.with_extension("json.new").exists() && !p.with_extension("json.bak").exists());
        }
        let _ = fs::remove_dir_all(&d);
    }

    #[cfg(unix)]
    #[test]
    fn the_page_sets_a_job_and_adds_a_found_agent_and_keeps_the_old_file() {
        let d = std::env::temp_dir().join(format!("hiai-conn-{}", std::process::id()));
        let bin = d.join("bin");
        fs::create_dir_all(&bin).unwrap();
        for b in ["codex", "gemini"] {
            crate::write_script(&bin.join(b), &crate::verify::versioned(b, "#!/bin/sh\n"));
        }
        let path = bin.clone().into_os_string();
        let p = d.join("agents.json");
        add_agent(&p, "codex", &path).unwrap();
        let v = connections_view(&p, &path);
        assert_eq!((v["choices"].clone(), v["roles"][0]["value"].clone(), v["addable"].clone()), (json!(["codex/default"]), json!("codex/default"), json!(["gemini"])));
        assert!(add_agent(&p, "codex", &path).is_err() && add_agent(&p, "claude", &path).is_err());
        add_agent(&p, "gemini", &path).unwrap();
        set_role(&p, "judge", "gemini/default").unwrap();
        assert!(set_role(&p, "judge", "nope/x").is_err() && set_role(&p, "boss", "").is_err());
        assert!(set_role(&p, "idea", "hosted").is_err(), "a writer is an agent or a model server in agents.json");
        set_role(&p, "idea", "codex/default").unwrap();
        let c = agent::Config::load(&p).unwrap();
        assert_eq!((c.idea.as_str(), c.judge.as_str(), c.agents.len()), ("codex/default", "gemini/default", 2));
        assert!(agent::Config::load(&p.with_extension("json.bak")).unwrap().judge == "gemini/default", "the step before stays");
        fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn a_model_server_on_this_computer_is_local_and_the_rest_is_cloud() {
        let d = std::env::temp_dir().join(format!("hiai-place-{}", std::process::id()));
        fs::create_dir_all(&d).unwrap();
        let p = d.join("agents.json");
        let agent = |name: &str, url: &str| json!({"name": name, "command": ["hi-ai", "ask", "--endpoint", url], "models": [{"name": "m"}]});
        let cfg = json!({"agents": [agent("here", "http://127.0.0.1:8080/v1"), agent("away", "https://api.example.com/v1"), {"name": "tool", "command": ["tool", "-p"], "models": [{"name": "m"}]}]});
        fs::write(&p, cfg.to_string()).unwrap();
        let v = connections_view(&p, OsStr::new(""));
        assert_eq!(v["places"], json!({"here/m": "local", "away/m": "cloud", "tool/m": "cloud"}));
        fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn os_release_gives_the_four_families() {
        for (case, pm, want) in [
            ("ubuntu-24.04", "apt-get", Family::Ubuntu),
            ("debian-13", "apt-get", Family::Debian),
            ("fedora-42", "dnf", Family::Fedora),
            ("centos-7", "yum", Family::Linux),
            ("arch", "pacman", Family::Arch),
            ("opensuse-leap-15.6", "zypper", Family::Linux),
            ("alpine", "apk", Family::Linux),
            ("gentoo", "emerge", Family::Linux),
            ("slackware", "slackpkg", Family::Linux),
            ("void", "xbps-install", Family::Linux),
            ("macos-15-apple-silicon", "brew", Family::MacOs),
        ] {
            let p = crate::platform::detect(&crate::platform::Case { dir: std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/os").join(case) });
            assert_eq!((p.package_manager.as_deref(), family_for(&p)), (Some(pm), want), "{case}");
        }
        // a system the detection finds no package manager for gets no command, from the table or from the catalog
        let p = crate::platform::detect(&crate::platform::Case { dir: std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/os/freebsd-14") });
        let f = family_for(&p);
        let claude = crate::catalog::find("claude").unwrap();
        assert_eq!((f, git_cmd(f), crate::catalog::install_for(&claude, f)), (Family::Other, None, None));
        assert_eq!(crate::catalog::install_for(&claude, Family::Linux), claude.linux);
    }

    #[test]
    fn install_commands_follow_the_family_and_a_missing_one_is_none() {
        assert_eq!(git_cmd(Family::Debian), Some("sudo apt-get install git"));
        assert_eq!(git_cmd(Family::Arch), Some("sudo pacman -S git"));
        assert_eq!(git_cmd(Family::Other), None);
        assert_eq!(chromium_cmd(Family::Ubuntu), None);
        assert_eq!(git_cmd(Family::MacOs), Some("brew install git"));
        assert!(tool("codebase-memory-mcp").is_some_and(|t| (t.install)(Family::MacOs).is_none() && (t.install)(Family::Debian).is_some()));
        for (f, id) in FAMILIES {
            assert_eq!((Family::from_id(id), f.id()), ((f != Family::Linux).then_some(f), id));
        }
        assert_eq!(Family::from_id("beos"), None);
        // the code graph tool is binary only with a checksum, never its installer script
        assert!(CBM_CMD.contains("sha256sum -c") && !CBM_CMD.contains("install.sh") && !pipes_to_shell(CBM_CMD));
        for t in TOOLS.iter().filter(|t| !t.page.is_empty()) {
            assert!(t.page.starts_with("https://"), "{}", t.id);
            if let Some(c) = (t.install)(Family::Debian) {
                assert!(!pipes_to_shell(c) || CHECKED_SCRIPTS.contains(&c), "{}: no piped scripts but those that check a checksum", t.id);
            }
        }
    }

    fn pipes_to_shell(c: &str) -> bool {
        let w: Vec<&str> = c.split_whitespace().collect();
        w.windows(2).any(|p| p[0] == "|" && matches!(p[1], "sh" | "bash"))
    }

    /// a PATH folder with fake tools; the files come from write_script, which never races with a fork
    #[cfg(unix)]
    fn fake_path(tag: &str, tools: &[(&str, &str)]) -> (PathBuf, std::ffi::OsString) {
        let d = tmp(tag);
        for (n, v) in tools {
            crate::write_script(&d.join(n), &format!("#!/bin/sh\necho {v}\n"));
        }
        let p = std::env::join_paths([&d]).unwrap();
        (d, p)
    }

    #[cfg(unix)]
    fn files(d: &FsPath) -> agent::Files {
        agent::Files { config: d.join("agents.json"), log: d.join("log") }
    }

    #[cfg(unix)]
    fn item<'a>(r: &'a Report, id: &str) -> &'a Item {
        r.items.iter().find(|i| i.id == id).unwrap_or_else(|| panic!("no item {id}"))
    }

    #[test]
    fn a_model_server_becomes_the_idea_writer_only_when_none_is_set() {
        let d = crate::agent::tests::tmp("add-model");
        let cfg = d.join("agents.json");
        assert_eq!(add_model_server(&cfg, "local", "http://127.0.0.1:8093/v1", "m1", "m1", None).unwrap(), ("local/m1".into(), true));
        assert_eq!(add_model_server(&cfg, "local", "http://127.0.0.1:8093/v1", "m2", "m2", None).unwrap(), ("local/m2".into(), false));
        let v: Value = serde_json::from_slice(&fs::read(&cfg).unwrap()).unwrap();
        assert_eq!((v["idea"].as_str(), v["agents"].as_array().unwrap().len(), v["agents"][0]["models"].as_array().unwrap().len()), (Some("local/m1"), 1, 2));
        assert_eq!(v["agents"][0]["command"][1], "ask");
        // a model added later without a key keeps the server's key; a new key replaces it
        let command = |cfg: &FsPath| serde_json::from_slice::<Value>(&fs::read(cfg).unwrap()).unwrap()["agents"][0]["command"].as_array().unwrap()[2..].to_vec();
        add_model_server(&cfg, "local", "http://127.0.0.1:8093/v1", "m3", "m3", Some("/k/one")).unwrap();
        add_model_server(&cfg, "local", "http://127.0.0.1:8093/v1", "m4", "m4", None).unwrap();
        assert_eq!(command(&cfg), [json!("--endpoint"), json!("http://127.0.0.1:8093/v1"), json!("--key-in"), json!("/k/one")]);
        add_model_server(&cfg, "local", "http://127.0.0.1:8093/v1", "m5", "m5", Some("/k/two")).unwrap();
        assert_eq!(command(&cfg)[3], "/k/two");
        assert_eq!(command(&cfg).len(), 4, "one key pair, never two");
        fs::write(&cfg, r#"{"agents": [{"name": "coder", "command": ["claude", "-p"]}]}"#).unwrap();
        assert!(add_model_server(&cfg, "coder", "http://127.0.0.1:8093/v1", "m", "m", None).unwrap_err().contains("not a model server"));
        let _ = fs::remove_dir_all(d);
    }

    #[cfg(unix)]
    #[test]
    fn detection_reads_a_fake_path_and_its_versions() {
        let (d, path) = fake_path("setup-detect", &[("git", "git version 9.9"), ("codex", "codex 1.2"), ("chromium", "Chromium 1.0")]);
        let r = report_sync(&files(&d), Family::Debian, &path, Duration::ZERO, false);
        assert_eq!((item(&r, "git").status, item(&r, "git").line.as_str()), (Status::Ok, "Installed v9.9"));
        assert!(r.ok);
        let agents = item(&r, "agents");
        assert_eq!(agents.status, Status::Ok);
        assert_eq!(agents.line, "Found: codex.");
        assert_eq!(agents.options.iter().filter(|o| o.status == Status::Missing).count(), 6);
        let order: Vec<&str> = agents.options.iter().map(|o| o.id.as_str()).collect();
        assert_eq!(order, ["claude", "opencode", "hermes", "codex", "gemini", "agy", "aider"], "nothing else needed first, Node and pip last");
        let note = |id: &str| agents.options.iter().find(|o| o.id == id).unwrap().note.clone();
        assert_eq!(note("claude"), "Its installer brings its own program; it needs only curl.");
        assert_eq!(note("hermes"), "Its installer fetches its own Python; it needs only curl.");
        assert!(note("gemini").starts_with("Needs npm"), "an npm command keeps its own note");
        // the one piped installer is the catalog's official line, and Setup and the catalog never drift apart
        let claude = crate::catalog::find("claude").unwrap();
        assert_eq!((claude.linux, claude.macos), ((tool("claude").unwrap().install)(Family::Debian), (tool("claude").unwrap().install)(Family::MacOs)));
        assert_eq!(item(&r, "chromium").status, Status::Ok);
        let hex = item(&r, "hex");
        assert_eq!(hex.status, Status::Missing);
        assert!(hex.install.is_none() && hex.page.starts_with("https://"));
        // the code graph card has a command and shows it without sudo
        let cbm = item(&r, "codebase-memory-mcp");
        assert!(cbm.install.is_some() && !cbm.needs_root);
        // a starter is offered for the CLI that was found
        assert_eq!(r.starter.as_ref().unwrap()["idea"], "codex/default");
    }

    #[cfg(unix)]
    #[test]
    fn no_git_and_no_agent_is_not_ok_and_runs_dry() {
        let (d, path) = fake_path("setup-none", &[]);
        let r = report_sync(&files(&d), Family::Debian, &path, Duration::ZERO, false);
        assert!(!r.ok);
        let git = item(&r, "git");
        assert_eq!((git.status, git.install.as_deref(), git.needs_root), (Status::Missing, Some("sudo apt-get install git"), true));
        let a = item(&r, "agents");
        assert_eq!(a.status, Status::Missing);
        assert!(a.line.contains("--dry") && r.starter.is_none());
        assert!(text(&r).contains("Install git: sudo apt-get install git"));
        let other = report_sync(&files(&d), Family::Other, &path, Duration::ZERO, false);
        assert!(item(&other, "git").install.is_none() && text(&other).contains("Install page for git: https://git-scm.com"));
    }

    #[cfg(unix)]
    #[test]
    fn agents_json_missing_broken_or_valid() {
        let (d, path) = fake_path("setup-cfg", &[("git", "git 1"), ("coder", "x")]);
        let f = files(&d);
        assert_eq!(item(&report_sync(&f, Family::Debian, &path, Duration::ZERO, false), "agents-json").status, Status::Missing);
        fs::write(&f.config, "{ nope").unwrap();
        let r = report_sync(&f, Family::Debian, &path, Duration::ZERO, false);
        assert_eq!(item(&r, "agents-json").status, Status::Warn);
        assert!(item(&r, "agents-json").line.contains("not valid") && r.starter.is_none());
        let cmd = d.join("coder").display().to_string();
        let ok = json!({"idea": "coder/small", "judge": "coder/nope", "agents": [{"name": "coder", "command": [cmd], "models": [{"name": "small"}]}, {"name": "ghost", "command": ["no-such-tool"], "models": []}]});
        fs::write(&f.config, ok.to_string()).unwrap();
        let r = report_sync(&f, Family::Debian, &path, Duration::ZERO, false);
        assert_eq!(item(&r, "agents-json").status, Status::Ok);
        let cmds = item(&r, "agent-commands");
        assert!(cmds.status == Status::Warn && cmds.line.contains("ghost") && !cmds.line.contains("coder"));
        let keys = item(&r, "agent-keys");
        assert!(keys.status == Status::Warn && keys.line.contains("judge") && !keys.line.contains("idea:"), "{}", keys.line);
        assert!(r.starter.is_none());
    }

    #[cfg(unix)]
    #[test]
    fn the_usage_command_is_checked_and_a_silent_one_warns() {
        let (d, path) = fake_path("setup-usage", &[("git", "git 1"), ("u-ok", "SLOW DOWN a bit"), ("u-bad", "")]);
        let f = files(&d);
        let cmd = |n: &str| d.join(n).display().to_string();
        let cfg = json!({"agents": [{"name": "a", "command": ["x"], "usage": [cmd("u-ok")], "models": []}]});
        fs::write(&f.config, cfg.to_string()).unwrap();
        let r = report_sync(&f, Family::Debian, &path, Duration::ZERO, false);
        assert!(item(&r, "usage").status == Status::Ok && item(&r, "usage").line.contains("SLOW DOWN"));
        let cfg = json!({"agents": [{"name": "b", "command": ["x"], "usage": [cmd("u-bad")], "models": []}]});
        fs::write(&f.config, cfg.to_string()).unwrap();
        let r = report_sync(&f, Family::Debian, &path, Duration::ZERO, false);
        assert!(item(&r, "usage").status == Status::Warn && item(&r, "usage").line.contains('b'));
    }

    #[test]
    fn the_starter_is_written_only_after_a_yes_and_never_over_a_file() {
        let d = tmp("setup-starter");
        let target = d.join("conf/agents.json");
        // the route's yes check is a plain field; the writer itself refuses an empty list
        assert!(write_starter(&target, &[]).is_err() && !target.exists());
        let found = vec!["claude".to_string(), "hermes".to_string()];
        write_starter(&target, &found).unwrap();
        let c = agent::Config::load(&target).unwrap();
        assert_eq!((c.idea.as_str(), c.agents.len()), ("claude/default", 2));
        assert!(c.resolve("hermes/default").is_ok());
        let before = fs::read_to_string(&target).unwrap();
        let err = write_starter(&target, &["codex".to_string()]).unwrap_err();
        assert!(err.contains("already exists"));
        assert_eq!(fs::read_to_string(&target).unwrap(), before);
    }

    #[test]
    fn a_slow_check_retries_and_a_dead_one_gives_up() {
        let mut n = 0;
        assert_eq!(
            retry(3, Duration::ZERO, || {
                n += 1;
                (n == 3).then_some(n)
            }),
            Some(3)
        );
        let mut m = 0;
        assert_eq!(
            retry(3, Duration::ZERO, || {
                m += 1;
                None::<u32>
            }),
            None
        );
        assert_eq!(m, 3);
        // a command that fails the first time and works the second is reported ok
        #[cfg(unix)]
        {
            let d = tmp("setup-flaky");
            let mark = d.join("seen");
            crate::write_script(&d.join("flaky"), &format!("#!/bin/sh\nif [ -e {m} ]; then echo v2; else touch {m}; exec sleep 30; fi\n", m = mark.display()));
            let p = d.join("flaky");
            let mut tries = 0;
            let got = retry(3, Duration::ZERO, || {
                tries += 1;
                run_capture(&p, &[], Duration::from_millis(300))
            });
            assert_eq!((tries, got.map(|g| g.0.trim().to_string())), (2, Some("v2".into())));
        }
    }

    #[cfg(unix)]
    #[test]
    fn doctor_json_holds_the_platform_and_every_plain_check() {
        let (d, path) = fake_path("doctor-json", &[("git", "git version 9.9")]);
        let r = report_sync(&files(&d), Family::Debian, &path, Duration::ZERO, false);
        let plain = text(&r);
        let parsed: Value = serde_json::from_str(&serde_json::to_string_pretty(&json_view(&r, &crate::platform::answer())).unwrap()).unwrap();
        let checks = parsed["checks"].as_array().unwrap();
        assert!(parsed["platform"]["pretty_name"].as_str().is_some_and(|n| !n.is_empty()));
        assert_eq!(checks.len(), plain.lines().filter(|l| l.starts_with('[')).count());
        assert!(!checks.is_empty() && checks.len() == r.items.len());
        assert!(checks.iter().all(|c| c["name"].is_string() && c["status"].is_string() && c["line"].is_string()));
        // plain output unchanged for the known case: git found at 9.9
        assert!(plain.contains("[ok     ] git (required): Installed v9.9\n"), "{plain}");
        let _ = fs::remove_dir_all(d);
    }

    #[test]
    fn doctor_beside_the_running_app_sees_hi_ai_on_the_port() {
        use std::io::Write;
        let serve = |body: &'static str| {
            let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            let a = l.local_addr().unwrap().to_string();
            std::thread::spawn(move || {
                if let Ok((mut s, _)) = l.accept() {
                    let mut b = [0u8; 512];
                    let _ = s.read(&mut b);
                    let _ = write!(s, "HTTP/1.1 200 OK\r\ncontent-type: image/svg+xml\r\n\r\n{body}");
                }
            });
            a
        };
        assert!(hi_ai_on(&serve(crate::look::icon(crate::look::ICONS, "rust"))));
        assert!(!hi_ai_on(&serve("<svg>another app</svg>")));
        // nothing listening at all
        let free = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().to_string();
        assert!(!hi_ai_on(&free));
    }

    #[test]
    fn offers_name_their_source_and_free_models_are_counted() {
        let c = crate::local::catalog();
        for list in ["subscriptions", "pay_as_you_go"] {
            for o in c["cloud"][list].as_array().unwrap() {
                for k in ["id", "name", "good_for", "plans", "free", "link", "source", "checked"] {
                    assert!(o[k].as_str().is_some_and(|v| !v.is_empty()), "{k} missing in {o}");
                }
                for a in o["agents"].as_array().unwrap() {
                    let a = a.as_str().unwrap();
                    assert!(a == "hi.ai" || crate::catalog::find(a).is_some(), "{a} is not a listed agent");
                }
            }
        }
        // the shape OpenRouter's /api/v1/models answered with on 14 Nov 2026
        let r = json!({"data": [{"id": "a:free", "pricing": {"prompt": "0", "completion": "0"}}, {"id": "b", "pricing": {"prompt": "0.000001", "completion": "0.000002"}}]});
        let v = model_counts(&r).unwrap();
        assert_eq!((v["models"].as_u64(), v["free"].as_u64()), (Some(2), Some(1)));
    }

    #[test]
    fn remote_host_and_classification_cover_ssh_and_https_spellings() {
        let cases = [
            ("https://github.com/owner/repo.git", Some("github.com"), "github"),
            ("https://user@github.com/owner/repo.git", Some("github.com"), "github"),
            ("git@github.com:owner/repo.git", Some("github.com"), "github"),
            ("ssh://git@github.com/owner/repo.git", Some("github.com"), "github"),
            ("ssh://git@ssh.github.com:443/owner/repo.git", Some("ssh.github.com"), "github"),
            ("https://gitlab.com/group/sub/repo.git", Some("gitlab.com"), "gitlab"),
            ("git@gitlab.com:group/repo.git", Some("gitlab.com"), "gitlab"),
            ("ssh://git@altssh.gitlab.com:443/group/repo.git", Some("altssh.gitlab.com"), "gitlab"),
            ("https://codeberg.org/owner/repo.git", Some("codeberg.org"), "self_hosted"),
            ("git@codeberg.org:owner/repo.git", Some("codeberg.org"), "self_hosted"),
            ("ssh://forgejo@git.example.com:2222/owner/repo", Some("git.example.com"), "self_hosted"),
            ("https://gitlab.internal.example:8443/team/app.git", Some("gitlab.internal.example"), "self_hosted"),
            ("ssh://git@[::1]:2222/owner/repo.git", Some("::1"), "self_hosted"),
            ("/tmp/bare.git", None, "local"),
            ("./rel.git", None, "local"),
            ("file:///tmp/bare.git", None, "local"),
            (r"C:\code\repo", None, "local"),
        ];
        for (url, want_host, want_kind) in cases {
            let h = remote_host(url);
            assert_eq!(h.as_deref(), want_host, "url: {url}");
            assert_eq!(classify_host(h.as_deref()), want_kind, "url: {url}");
        }
        assert_eq!(redact_remote_url("https://oauth2:secret-token@gitlab.example.com/a/b.git"), "https://oauth2:***@gitlab.example.com/a/b.git");
        assert_eq!(redact_remote_url("ssh://git@git.example.com:2222/a/b.git"), "ssh://git@git.example.com:2222/a/b.git");
        assert_eq!(redact_remote_url("git@github.com:a/b.git"), "git@github.com:a/b.git");
    }

    #[cfg(unix)]
    #[test]
    fn git_detection_reads_temp_config_remotes_ssh_and_host_clis() {
        let d = tmp("git-detect");
        let home = d.join("home");
        let ssh = home.join(".ssh");
        let proj = d.join("proj");
        let bin = d.join("bin");
        fs::create_dir_all(&ssh).unwrap();
        fs::create_dir_all(proj.join(".git")).unwrap();
        fs::create_dir_all(&bin).unwrap();

        fs::write(home.join(".gitconfig"), "[user]\n\tname = Ada Lovelace\n\temail = ada@example.org\n").unwrap();
        // private and public key placeholders; neither file's contents may ever be read or returned
        fs::write(ssh.join("id_ed25519"), "PRIVATE_DO_NOT_READ_MARKER\n").unwrap();
        fs::write(ssh.join("id_ed25519.pub"), "ssh-ed25519 PUBLIC_KEY_BODY_MARKER ada@example.org\n").unwrap();
        fs::write(proj.join(".git/config"), "[remote \"origin\"]\n\turl = git@git.example.org:ada/app.git\n[remote \"upstream\"]\n\turl = https://github.com/org/app.git\n").unwrap();

        crate::write_script(&bin.join("git"), "#!/bin/sh\nif [ \"$1\" = \"--version\" ]; then echo 'git version 2.99.0'; exit 0; fi\nexit 1\n");
        crate::write_script(&bin.join("gh"), "#!/bin/sh\necho 'gh version 2.60.0'\n");
        crate::write_script(&bin.join("fj"), "#!/bin/sh\necho 'fj 0.8.0'\n");
        let path = std::env::join_paths([&bin]).unwrap();

        let hosts_file = d.join("git-hosts.json");
        set_git_host_in(&hosts_file, "git.example.org", "forgejo").unwrap();

        let r = git_report_in(&home, Some(("app", &proj)), &hosts_file, Family::Debian, &path, true);
        assert!(r.git.installed);
        assert_eq!(r.git.version.as_deref(), Some("2.99.0"));
        assert_eq!(r.user_name.as_deref(), Some("Ada Lovelace"));
        assert_eq!(r.user_email.as_deref(), Some("ada@example.org"));
        assert_eq!(r.ssh_keys, vec!["~/.ssh/id_ed25519.pub"]);

        let json_out = serde_json::to_string(&r).unwrap();
        assert!(!json_out.contains("PRIVATE_DO_NOT_READ_MARKER") && !json_out.contains("PUBLIC_KEY_BODY_MARKER"), "must never read or expose key contents");

        let cli = |id: &str| r.host_clis.iter().find(|c| c.id == id).unwrap();
        assert!(cli("gh").installed && cli("gh").version.as_deref() == Some("2.60.0"));
        assert!(cli("fj").installed && cli("fj").version.as_deref() == Some("0.8.0"));
        assert!(!cli("glab").installed && !cli("gt").installed);

        let p = r.project.unwrap();
        assert!(p.is_repo && p.remotes.len() == 2);
        assert_eq!(
            (&p.remotes[0].name, p.remotes[0].host.as_deref(), p.remotes[0].detected, p.remotes[0].picked_kind.as_deref()),
            (&"origin".into(), Some("git.example.org"), "self_hosted", Some("forgejo"))
        );
        assert_eq!((&p.remotes[1].name, p.remotes[1].host.as_deref(), p.remotes[1].detected, p.remotes[1].picked_kind.as_deref()), (&"upstream".into(), Some("github.com"), "github", None));
        let _ = fs::remove_dir_all(&d);
    }

    #[cfg(unix)]
    #[test]
    fn git_detection_handles_missing_git_and_real_git_repo() {
        let d = tmp("git-real");
        let (home, proj, empty_path) = (d.join("home"), d.join("proj"), d.join("empty"));
        fs::create_dir_all(&home).unwrap();
        fs::create_dir_all(&proj).unwrap();
        fs::create_dir_all(&empty_path).unwrap();
        let hosts_file = d.join("git-hosts.json");

        // without git installed and with no config or ssh keys
        let r0 = git_report_in(&home, Some(("proj", &proj)), &hosts_file, Family::Ubuntu, empty_path.as_os_str(), true);
        assert!(!r0.git.installed && r0.git.install.as_deref() == Some("sudo apt-get install git"));
        assert!(r0.user_name.is_none() && r0.user_email.is_none() && r0.ssh_keys.is_empty());
        assert!(!r0.project.as_ref().unwrap().is_repo && r0.project.as_ref().unwrap().remotes.is_empty());

        // with real git on PATH if present on this machine
        let sys_path = std::env::var_os("PATH").unwrap_or_default();
        if let Some(git) = on_path("git", &sys_path) {
            assert!(Command::new(&git).arg("-C").arg(&proj).args(["init", "-q"]).status().unwrap().success());
            assert!(Command::new(&git).arg("-C").arg(&proj).args(["config", "user.name", "Grace Hopper"]).status().unwrap().success());
            assert!(Command::new(&git).arg("-C").arg(&proj).args(["config", "user.email", "grace@example.org"]).status().unwrap().success());
            assert!(Command::new(&git).arg("-C").arg(&proj).args(["remote", "add", "origin", "https://gitlab.company.example/team/repo.git"]).status().unwrap().success());
            let r1 = git_report_in(&home, Some(("proj", &proj)), &hosts_file, Family::Debian, &sys_path, true);
            assert!(r1.git.installed);
            assert_eq!((r1.user_name.as_deref(), r1.user_email.as_deref()), (Some("Grace Hopper"), Some("grace@example.org")));
            let p1 = r1.project.unwrap();
            assert!(p1.is_repo && p1.remotes.len() == 1);
            assert_eq!((p1.remotes[0].detected, p1.remotes[0].picked_kind.as_deref()), ("self_hosted", None), "must never guess gitlab from hostname");
        }
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn git_host_choice_validates_and_persists() {
        let d = tmp("git-host-pick");
        let f = d.join("git-hosts.json");
        assert_eq!(set_git_host_in(&f, "Codeberg.org.", "Forgejo").unwrap().as_deref(), Some("forgejo"));
        assert_eq!(read_git_hosts(&f).get("codeberg.org").map(String::as_str), Some("forgejo"));
        assert_eq!(set_git_host_in(&f, "codeberg.org", "").unwrap(), None);
        assert!(read_git_hosts(&f).is_empty());
        assert!(set_git_host_in(&f, "codeberg.org", "bitbucket").is_err());
        assert!(set_git_host_in(&f, "bad host/path", "gitea").is_err());
        let _ = fs::remove_dir_all(&d);
    }

    #[cfg(unix)]
    #[test]
    fn a_failing_or_silent_program_is_not_installed() {
        let d = tmp("git-err-ver");
        let home = d.join("home");
        let bin = d.join("bin");
        fs::create_dir_all(&home).unwrap();
        fs::create_dir_all(&bin).unwrap();
        let hosts_file = d.join("git-hosts.json");

        // mimics a failing wrapper printing an error and home path on stderr and exiting 1
        crate::write_script(&bin.join("git"), "#!/bin/sh\necho 'mise ERROR error parsing config file: /home/someone/.config/mise/config.toml' >&2\nexit 1\n");
        crate::write_script(&bin.join("gh"), "#!/bin/sh\necho 'mise ERROR error parsing config file: /home/someone/.config/mise/config.toml' >&2\nexit 1\n");
        // failing tool that prints an error to stdout and exits non-zero
        crate::write_script(&bin.join("glab"), "#!/bin/sh\necho 'fatal: bad config'\nexit 2\n");
        // exits 0 but writes only to stderr, nothing to stdout
        crate::write_script(&bin.join("gt"), "#!/bin/sh\necho 'stderr-only warning' >&2\nexit 0\n");
        // exits 0 with a real version on stdout and noise on stderr
        crate::write_script(&bin.join("fj"), "#!/bin/sh\necho 'stderr noise' >&2\necho 'fj 0.8.0'\n");

        let path = std::env::join_paths([&bin]).unwrap();
        let r = git_report_in(&home, None, &hosts_file, Family::Debian, &path, true);
        assert!(!r.git.installed && r.git.version.is_none(), "a git that exits 1 is not installed");

        let cli = |id: &str| r.host_clis.iter().find(|c| c.id == id).unwrap();
        for broken in ["gh", "glab", "gt"] {
            assert!(!cli(broken).installed && cli(broken).version.is_none(), "{broken} fails, prints another program's words or only warns");
        }
        assert!(cli("fj").installed && cli("fj").version.as_deref() == Some("0.8.0"));

        let json_out = serde_json::to_string(&r).unwrap();
        for leaked in ["mise ERROR", "/home/someone/", "fatal: bad config", "stderr-only warning", "stderr noise"] {
            assert!(!json_out.contains(leaked), "leaked error text: {leaked}");
        }

        let full = report_sync(&files(&d), Family::Debian, &path, Duration::ZERO, false);
        let git_item = item(&full, "git");
        assert_eq!(git_item.status, Status::Warn);
        assert!(!git_item.line.contains("mise ERROR") && !git_item.line.contains("/home/someone/"));

        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn setup_page_has_git_section_manual_step_and_no_native_prompts() {
        let html = include_str!("../web/setup.html");
        let guide = include_str!("../web/guide.js");
        assert!(html.contains("id=\"git\"") && html.contains("data-step=\"git\""));
        assert!(html.contains("class=\"git-guide\"") && html.contains("data-guide=off"));
        assert!(html.contains("found, version not read"));
        assert!(!html.contains("d.git.path") && !html.contains("c.path"));
        for host in ["GitHub", "GitLab", "Gitea", "Forgejo"] {
            assert!(html.contains(host), "setup.html missing {host}");
        }
        assert!(guide.contains("dataset.guide"));
        for src in [html, guide] {
            for bad in ["confirm(", "alert(", "prompt("] {
                assert!(!src.contains(bad), "forbidden {bad}");
            }
        }
    }

    fn stand_in_http(status: &'static str, extra_head: &'static str, body: String, delay: Duration) -> (u16, std::sync::Arc<std::sync::Mutex<Vec<String>>>) {
        use std::io::Write;
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        let seen = std::sync::Arc::new(std::sync::Mutex::new(vec![]));
        let s2 = seen.clone();
        std::thread::spawn(move || {
            if let Ok((mut c, _)) = l.accept() {
                let mut buf = [0u8; 4096];
                let n = c.read(&mut buf).unwrap_or(0);
                s2.lock().unwrap().push(String::from_utf8_lossy(&buf[..n]).to_string());
                if !delay.is_zero() {
                    std::thread::sleep(delay);
                }
                let _ = write!(c, "HTTP/1.1 {status}\r\n{extra_head}Content-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
            }
        });
        (port, seen)
    }

    #[tokio::test]
    async fn probe_local_ports_handles_models_errors_dead_ports_timeout_and_loopback_rule() {
        assert_eq!(LOCAL_PORTS, &[8080, 8081, 11434, 1234, 8000, 5000]);
        assert!(PROBE_TIMEOUT <= Duration::from_secs(2));
        for &p in LOCAL_PORTS {
            assert_eq!(local_base(p), format!("http://127.0.0.1:{p}/v1"));
        }

        // one model + several models + error + non-OpenAI JSON + redirect + nothing listening
        let (one_port, one_seen) = stand_in_http("200 OK", "", json!({"data": [{"id": "qwen2.5:7b"}]}).to_string(), Duration::ZERO);
        let (many_port, _) = stand_in_http("200 OK", "", json!({"data": [{"id": "org/First:7B"}, {"id": "second-model"}, {"id": "Third_Exact"}]}).to_string(), Duration::ZERO);
        let (err_port, _) = stand_in_http("500 Internal Server Error", "", r#"{"error":"boom"}"#.into(), Duration::ZERO);
        let (non_openai_port, _) = stand_in_http("200 OK", "", r#"{"status":"ok"}"#.into(), Duration::ZERO);
        let (redir_port, _) = stand_in_http("302 Found", "Location: https://example.invalid/v1/models\r\n", String::new(), Duration::ZERO);
        let dead_port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();

        let found = probe_local_ports(&[one_port, err_port, many_port, non_openai_port, redir_port, dead_port], Duration::from_secs(1)).await;
        assert_eq!(
            found,
            vec![
                FoundServer { port: one_port, base: format!("http://127.0.0.1:{one_port}/v1"), models: vec!["qwen2.5:7b".into()] },
                FoundServer { port: many_port, base: format!("http://127.0.0.1:{many_port}/v1"), models: vec!["org/First:7B".into(), "second-model".into(), "Third_Exact".into()] },
            ]
        );
        let req = one_seen.lock().unwrap()[0].clone();
        assert!(req.starts_with("GET /v1/models "), "{req}");
        assert!(req.to_ascii_lowercase().contains(&format!("host: 127.0.0.1:{one_port}")), "{req}");

        // time limit and all-at-once probing: two slow servers + one fast server finish near the single timeout
        let (slow_a, _) = stand_in_http("200 OK", "", json!({"data": [{"id": "slow-a"}]}).to_string(), Duration::from_secs(2));
        let (slow_b, _) = stand_in_http("200 OK", "", json!({"data": [{"id": "slow-b"}]}).to_string(), Duration::from_secs(2));
        let (fast, _) = stand_in_http("200 OK", "", json!({"data": [{"id": "fast-model"}]}).to_string(), Duration::ZERO);
        let t0 = Instant::now();
        let timed = probe_local_ports(&[slow_a, slow_b, fast], Duration::from_millis(200)).await;
        assert!(t0.elapsed() < Duration::from_millis(1200), "probing must run all at once with short timeout, took {:?}", t0.elapsed());
        assert_eq!(timed, vec![FoundServer { port: fast, base: format!("http://127.0.0.1:{fast}/v1"), models: vec!["fast-model".into()] }]);
    }

    #[test]
    fn used_servers_reports_exact_model_ids_and_setup_page_defers_local_scan() {
        let d = tmp("used-servers");
        let cfg = d.join("agents.json");
        add_model_server(&cfg, "local-8080", "http://127.0.0.1:8080/v1", "org/Exact:7B", "org/Exact:7B", None).unwrap();
        let used = used_servers(&cfg);
        assert_eq!(used.len(), 1);
        assert_eq!(used[0]["name"], "local-8080");
        assert_eq!(used[0]["base"], "http://127.0.0.1:8080/v1");
        assert_eq!(used[0]["model_ids"], json!(["org/Exact:7B"]));
        assert!(used[0]["key"].is_null());

        let html = include_str!("../web/setup.html");
        for want in ["Found on this computer", "Look again", "Local AI", "/setup/local.json?scan=1", "/setup/key-test"] {
            assert!(html.contains(want), "setup.html missing {want}");
        }
        assert!(html.contains("models(false);\nopenFound();"), "must not scan on every page load");
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn setup_local_step_places_found_servers_first_and_folds_manual_steps() {
        let html = include_str!("../web/setup.html");
        for want in [
            "id=\"localfound\"",
            "Run your own model server instead",
            "Looking for a model server on this computer.",
            "Look for a model server on this computer",
            "No model server answers on this computer.",
            "'Use it'",
            "renderFound($('servers'), lastServers, lastAgents)",
            "renderFound($('localfound'), lastServers, lastAgents)",
            "models(false);\nopenFound();",
        ] {
            assert!(html.contains(want), "setup.html missing {want}");
        }
        let local = html.find("id=\"localbox\"").unwrap();
        let found = html[local..].find("id=\"localfound\"").unwrap() + local;
        let small = html[local..].find("id=\"localfits\"").unwrap() + local;
        let code = html[local..].find("id=\"code\"").unwrap() + local;
        let manual = html[local..].find(">Run your own model server instead<").unwrap() + local;
        assert!(found < small && small < code && code < manual, "unexpected order in local steps");
        assert!(html[manual..].contains("Install a model server:"));
        assert!(html[manual..].contains("href=\"#models\""));
        assert!(html[manual..].contains("href=\"#conn\""));
    }
}
