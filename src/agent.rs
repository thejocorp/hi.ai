//! The agent and model matrix (step S12): one config file lists the person's CLI agents and models,
//! one runner starts them (idea box and graph nodes), every call is logged, the usage is read before a run.

use crate::{budget::home_dir, calls, idea::split_line};
use serde::Deserialize;
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    fs,
    io::Write,
    path::{Path, PathBuf},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

const USAGE_TIMEOUT: Duration = Duration::from_secs(10);
const WINDOW: usize = 20;

/// where the config and the call log live
#[derive(Clone)]
pub struct Files {
    pub config: PathBuf,
    pub log: PathBuf,
}

/// $XDG_STATE_HOME/hi.ai
/// hi.ai's settings: $XDG_CONFIG_HOME/hi.ai, else ~/.config/hi.ai
pub fn config_dir() -> PathBuf {
    match std::env::var("XDG_CONFIG_HOME") {
        Ok(v) if !v.is_empty() => PathBuf::from(v),
        _ => home_dir().join(".config"),
    }
    .join("hi.ai")
}

pub fn state_dir() -> PathBuf {
    match std::env::var("XDG_STATE_HOME") {
        Ok(v) if !v.is_empty() => PathBuf::from(v),
        _ => home_dir().join(".local/state"),
    }
    .join("hi.ai")
}

impl Files {
    pub fn default_paths() -> Files {
        let state = state_dir();
        Files { config: config_dir().join("agents.json"), log: state.join("agent-calls.jsonl") }
    }
}

#[derive(Deserialize, Default, Debug, Clone)]
pub struct Config {
    /// "agent/model" the idea box uses
    #[serde(default)]
    pub idea: String,
    /// "agent/model" that marks report claims; empty means the idea agent
    #[serde(default)]
    pub judge: String,
    #[serde(default)]
    pub agents: Vec<AgentCfg>,
    /// the person's own candidates per job ("agent/model@effort"), in place of data/routing.json's
    #[serde(default)]
    pub routes: HashMap<String, Vec<String>>,
}

/// the built-in terminal with the person's own shell
pub const SHELL: &str = "shell/default";

#[derive(Deserialize, Debug, Clone)]
pub struct AgentCfg {
    pub name: String,
    /// the prompt is added as the last argument
    pub command: Vec<String>,
    #[serde(default)]
    pub model_flag: String,
    #[serde(default)]
    pub models: Vec<ModelCfg>,
    pub cwd: Option<String>,
    /// the command for a terminal on the board; without it a card cannot start. The model flag is added.
    pub interactive: Option<Vec<String>>,
    /// the task is the last argument of the interactive command instead of being typed into it
    #[serde(default)]
    pub task_arg: bool,
    /// "claude": the session gets hooks (--settings) that report its questions to the board
    pub hooks: Option<String>,
    /// run before a graph uses this agent; its output tells how much quota is left
    pub usage: Option<Vec<String>>,
}

#[derive(Deserialize, Debug, Clone)]
pub struct ModelCfg {
    /// what pages show
    pub name: String,
    /// what goes after model_flag; none means the agent's own default and no flag
    pub id: Option<String>,
    pub in_per_mtok: Option<f64>,
    pub out_per_mtok: Option<f64>,
    /// the effort the agent starts with (`--effort`), for agents whose flag hi.ai has checked; none: its own default
    #[serde(default)]
    pub effort: Option<String>,
}

/// one agent and model, ready to start
#[derive(Clone, Debug)]
pub struct Spec {
    pub agent: String,
    pub model: String,
    /// without the prompt
    pub command: Vec<String>,
    pub cwd: Option<String>,
    pub task_arg: bool,
    pub hooks: Option<String>,
}

impl Config {
    /// a missing file is an empty config
    pub fn load(path: &Path) -> Result<Config, String> {
        match fs::read_to_string(path) {
            Ok(t) => serde_json::from_str(&t).map_err(|e| format!("{} is not valid: {e}", path.display())),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Config::default()),
            Err(e) => Err(format!("cannot read {}: {e}", path.display())),
        }
    }

    pub fn agent(&self, name: &str) -> Option<&AgentCfg> {
        self.agents.iter().find(|a| a.name == name)
    }

    /// "agent/model" to a command; a clear error for anything unknown
    pub fn resolve(&self, key: &str) -> Result<Spec, String> {
        self.resolve_with(key, false)
    }

    /// like resolve, but for the board's terminal: the agent's `interactive` command
    pub fn resolve_interactive(&self, key: &str) -> Result<Spec, String> {
        self.resolve_with(key, true)
    }

    fn resolve_with(&self, key: &str, interactive: bool) -> Result<Spec, String> {
        // a plain shell is always there, for any CLI agent the person starts by hand
        if key == SHELL && self.agent("shell").is_none() {
            if !interactive {
                return Err("The shell only runs in a terminal.".into());
            }
            let sh = std::env::var("SHELL").ok().filter(|s| !s.is_empty()).unwrap_or_else(|| if cfg!(windows) { "powershell.exe" } else { "/bin/sh" }.into());
            return Ok(Spec { agent: "shell".into(), model: "default".into(), command: vec![sh], cwd: None, task_arg: false, hooks: None });
        }
        // any agent from hi.ai's directory that is installed opens in a terminal, as the person would start it by hand
        if let Some(bin) = key.strip_prefix("cli/").filter(|_| self.agent("cli").is_none()) {
            let c = crate::catalog::find(bin).ok_or_else(|| format!("'{bin}' is not in hi.ai's list of agents."))?;
            // a one-shot run passes the prompt as the last argument, so only a template that ends with the prompt fits
            let one = c.oneshot.and_then(|o| o.strip_suffix("\"<prompt>\"")).filter(|o| !o.contains('|'));
            if !interactive && one.is_none() {
                return Err(format!("{} has no one-shot form hi.ai can run; add it to agents.json.", c.name));
            }
            crate::verify::installed(c.bin, &std::env::var_os("PATH").unwrap_or_default()).then_some(()).ok_or_else(|| format!("{} is not installed. Setup has its install command.", c.name))?;
            let hooks = (c.bin == "claude").then(|| "claude".to_string());
            let seed = c.seed.filter(|_| interactive);
            let command = match one.filter(|_| !interactive).or(seed) {
                Some(o) => o.split_whitespace().map(String::from).collect(),
                None => vec![c.bin.into()],
            };
            return Ok(Spec { agent: c.bin.into(), model: "default".into(), command, cwd: None, task_arg: seed.is_some(), hooks });
        }
        let known = |v: Vec<&str>| if v.is_empty() { "none".to_string() } else { v.join(", ") };
        let (an, mn) = key.split_once('/').ok_or_else(|| format!("'{key}' must look like agent/model."))?;
        let a = self.agent(an).ok_or_else(|| format!("Unknown agent '{an}'. Known agents: {}. They are listed in agents.json.", known(self.agents.iter().map(|a| a.name.as_str()).collect())))?;
        let m = a.models.iter().find(|m| m.name == mn).ok_or_else(|| format!("Agent '{an}' has no model '{mn}'. Its models: {}.", known(a.models.iter().map(|m| m.name.as_str()).collect())))?;
        let base = if interactive {
            a.interactive.clone().filter(|c| !c.is_empty()).ok_or_else(|| format!("Agent '{an}' has no terminal command. Add an \"interactive\" command to it in agents.json."))?
        } else {
            a.command.clone()
        };
        if base.is_empty() {
            return Err(format!("Agent '{an}' has an empty command."));
        }
        let mut command = base;
        if let (Some(id), false) = (&m.id, a.model_flag.is_empty()) {
            command.extend([a.model_flag.clone(), id.clone()]);
        }
        if let Some(e) = m.effort.as_ref().filter(|e| crate::names::effort_levels(&command).is_some_and(|l| l.contains(&e.as_str()))) {
            // a model server takes it in the request (MiniMax's reasoning_effort), unless the person wrote their own --extra
            if command.get(1).is_some_and(|a| a == "ask") {
                if !command.iter().any(|a| a == "--extra") {
                    command.extend(["--extra".into(), json!({"reasoning_effort": e}).to_string()]);
                }
            } else {
                command.extend(["--effort".into(), e.clone()]);
            }
        }
        Ok(Spec { agent: an.into(), model: mn.into(), command, cwd: a.cwd.clone(), task_arg: interactive && a.task_arg, hooks: a.hooks.clone().filter(|_| interactive) })
    }
}

/// the idea box agent: HI_AI_AGENT as a command line, else the config's "idea"; None when neither is set
pub fn idea_spec(cfg: &Config) -> Result<Option<Spec>, String> {
    if let Some(line) = std::env::var("HI_AI_AGENT").ok().filter(|v| !v.trim().is_empty()) {
        let command = split_line(&line);
        return Ok(Some(Spec { agent: "env".into(), model: "-".into(), command, cwd: None, task_arg: false, hooks: None }).filter(|s| !s.command.is_empty()));
    }
    if cfg.idea.is_empty() {
        return Ok(None);
    }
    cfg.resolve(&cfg.idea).map(Some)
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Level {
    Ok,
    Slow,
    Stop,
}

/// A line counts when it starts with the word STOP, or with SLOW DOWN, in any case ("will stop at 90%" and "stop-ai" do not).
pub fn level(text: &str) -> Level {
    let mut out = Level::Ok;
    for line in text.lines() {
        let w: Vec<String> = line.split_whitespace().take(2).map(|w| w.trim_matches(|c: char| !c.is_alphanumeric()).to_lowercase()).collect();
        match (w.first().map(String::as_str), w.get(1).map(String::as_str)) {
            (Some("stop"), _) => return Level::Stop,
            (Some("slow"), Some("down")) => out = Level::Slow,
            _ => {}
        }
    }
    out
}

/// the usage command's first non empty line and its level; None when it cannot run
pub async fn usage_of(cmd: &[String]) -> Option<(String, Level)> {
    let mut c = tokio::process::Command::new(cmd.first()?);
    c.args(&cmd[1..]).stdin(std::process::Stdio::null()).kill_on_drop(true);
    let out = tokio::time::timeout(USAGE_TIMEOUT, c.output()).await.ok()?.ok()?;
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    let first = text.lines().map(str::trim).find(|l| !l.is_empty())?.chars().take(200).collect();
    Some((first, level(&text)))
}

/// the answer text of a node, whatever form the agent printed it in (see stream.rs)
pub fn answer_text(stdout: &str) -> String {
    crate::stream::digest(stdout).text
}

fn short(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(200).collect()
}

/// Runs the agent once with the prompt as the last argument and logs the call. `who` is a node id or "idea".
/// Never logs the prompt text or the environment.
pub async fn run(spec: &Spec, prompt: &str, who: &str, timeout: Duration, log: &Path) -> Result<String, String> {
    run_stoppable(spec, prompt, who, timeout, log, None).await
}

pub const STOPPED: &str = "Stopped.";

/// the process groups of the agents running now, so a server stop ends them too
fn live() -> &'static std::sync::Mutex<std::collections::HashSet<u32>> {
    static L: std::sync::OnceLock<std::sync::Mutex<std::collections::HashSet<u32>>> = std::sync::OnceLock::new();
    L.get_or_init(Default::default)
}

/// one entry of `live`, taken out however the call ends
struct Live(u32);

impl Drop for Live {
    fn drop(&mut self) {
        live().lock().unwrap().remove(&self.0);
    }
}

/// ends every running agent's whole process group (TERM, then KILL); the server calls it when it stops
pub async fn stop_all() {
    let pids: Vec<u32> = live().lock().unwrap().iter().copied().collect();
    let mut set = tokio::task::JoinSet::new();
    for p in pids {
        set.spawn(crate::term::kill_group(p));
    }
    while set.join_next().await.is_some() {}
}

/// waits until the stop file appears; never, without one
async fn stop_seen(stop: Option<&Path>) {
    match stop {
        None => std::future::pending().await,
        Some(p) => {
            while !p.exists() {
                tokio::time::sleep(Duration::from_millis(300)).await;
            }
        }
    }
}

/// like `run`, and the agent's whole process group is ended when the stop file appears (Err(STOPPED))
pub async fn run_stoppable(spec: &Spec, prompt: &str, who: &str, timeout: Duration, log: &Path, stop: Option<&Path>) -> Result<String, String> {
    let mut remaining = timeout;
    let endpoint = Some(&spec.command).filter(|c| c.get(1).is_some_and(|a| a == "ask")).and_then(|c| c.iter().position(|a| a == "--endpoint").and_then(|i| c.get(i + 1)));
    let rec = crate::record::begin(&crate::record::file_of(log), who, &spec.agent, &spec.model, spec.cwd.as_deref(), prompt, if endpoint.is_some() { "waiting" } else { "running" });
    if let Some(base) = endpoint {
        let t_start = Instant::now();
        if let Err(e) = crate::local::ensure_for_endpoint_within(base, remaining).await {
            rec.end(Err(&e), (None, None));
            return Err(e);
        }
        remaining = remaining.saturating_sub(t_start.elapsed());
        if remaining.is_zero() {
            let e = "the model is starting, try again";
            rec.end(Err(e), (None, None));
            return Err(e.into());
        }
        rec.state("running");
    }
    let mut c = tokio::process::Command::new(&spec.command[0]);
    // its own process group, so a timeout can end the agent's children too
    c.args(&spec.command[1..]).arg(prompt).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped()).kill_on_drop(true);
    #[cfg(unix)]
    c.process_group(0);
    // CREATE_NEW_PROCESS_GROUP: own group so stopping the run can end the child tree too
    #[cfg(windows)]
    c.creation_flags(0x0000_0200);
    if let Some(d) = &spec.cwd {
        c.current_dir(d);
    }
    let t0 = Instant::now();
    let res = match c.spawn() {
        Err(e) => Ok(Err(e)),
        Ok(child) => {
            let pid = child.id();
            let _live = pid.map(|p| {
                live().lock().unwrap().insert(p);
                Live(p)
            });
            let r = tokio::time::timeout(remaining, async {
                tokio::select! { o = child.wait_with_output() => Some(o), _ = stop_seen(stop) => None }
            })
            .await;
            if let (true, Some(pid)) = (!matches!(r, Ok(Some(_))), pid) {
                crate::term::kill_group(pid).await;
            }
            match r {
                Ok(Some(o)) => Ok(o),
                Ok(None) => Err("stopped"),
                Err(_) => Err("timeout"),
            }
        }
    };
    let secs = t0.elapsed().as_secs_f64();
    let (exit, stdout, result) = match res {
        Err("stopped") => (json!("stopped"), String::new(), Err(STOPPED.to_string())),
        Err(_) => (json!("timeout"), String::new(), Err(format!("The agent did not answer within {} seconds.", timeout.as_secs()))),
        Ok(Err(e)) => (json!("not started"), String::new(), Err(format!("The agent command could not start: {e}. Check the command in agents.json or HI_AI_AGENT."))),
        Ok(Ok(o)) => {
            let stdout = String::from_utf8_lossy(&o.stdout).into_owned();
            let result = if !o.status.success() {
                Err(format!("The agent stopped with {}: {}", o.status, short(&String::from_utf8_lossy(&o.stderr))))
            } else if let Some(e) = crate::stream::digest(&stdout).error {
                Err(format!("The agent reported an error: {}", short(&e)))
            } else {
                Ok(stdout.clone())
            };
            // only a failed run is searched for a limit message: a good answer is the agent's own words
            if result.is_err() {
                let both = format!("{stdout}\n{}", String::from_utf8_lossy(&o.stderr));
                crate::usage::WATCH.note_text(&spec.agent, &crate::agentedit::program(&spec.command), &both);
            }
            (json!(o.status.code()), stdout, result)
        }
    };
    let used = crate::stream::digest(&stdout).used;
    // the file name only: the arguments could hold a key
    let exe = Path::new(&spec.command[0]).file_name().map(|n| n.to_string_lossy().into_owned());
    let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(0));
    append(
        log,
        &json!({"time": format!("{}Z", calls::iso(now)), "agent": spec.agent, "model": spec.model, "node": who,
            "exe": exe, "prompt_chars": prompt.chars().count(), "exit": exit,
            "secs": (secs * 10.0).round() / 10.0, "in_tokens": used.tokens_in, "out_tokens": used.tokens_out, "tools": used.tools, "asks": used.asks}),
    );
    rec.end(result.as_ref().map(|_| ()).map_err(String::as_str), (used.tokens_in, used.tokens_out));
    result
}

/// a log that cannot be written must not fail the run
fn append(log: &Path, line: &Value) {
    if let Some(dir) = log.parent() {
        let _ = fs::create_dir_all(dir);
    }
    if let Ok(mut f) = fs::OpenOptions::new().create(true).append(true).open(log) {
        let _ = writeln!(f, "{line}");
    }
}

fn median(mut v: Vec<f64>) -> Option<f64> {
    v.sort_by(|a, b| a.total_cmp(b));
    match v.len() {
        0 => None,
        n if n % 2 == 1 => Some(v[n / 2]),
        n => Some((v[n / 2 - 1] + v[n / 2]) / 2.0),
    }
}

/// one row of the /agents page
pub fn rows(cfg: &Config, log: &Path, usage: &HashMap<String, String>) -> Vec<Value> {
    let text = fs::read_to_string(log).unwrap_or_default();
    let entries: Vec<Value> = text.lines().filter_map(|l| serde_json::from_str(l).ok()).collect();
    let mut out = vec![];
    for a in &cfg.agents {
        for m in &a.models {
            let mine: Vec<&Value> = entries.iter().filter(|e| e["agent"] == a.name.as_str() && e["model"] == m.name.as_str()).collect();
            let last: Vec<&&Value> = mine.iter().rev().take(WINDOW).collect();
            let col = |f: &dyn Fn(&Value) -> Option<f64>| median(last.iter().filter_map(|e| f(e)).collect());
            let (tin, tout) = (col(&|e| e["in_tokens"].as_f64()), col(&|e| e["out_tokens"].as_f64()));
            let tok = col(&|e| Some(e["in_tokens"].as_f64()? + e["out_tokens"].as_f64()?));
            let cost = match (tin, tout, m.in_per_mtok, m.out_per_mtok) {
                (Some(i), Some(o), Some(pi), Some(po)) => Some((i * pi + o * po) / 1e6),
                _ => None,
            };
            out.push(json!({"agent": a.name, "model": m.name, "calls": mine.len(),
                "secs": col(&|e| e["secs"].as_f64()), "tokens": tok, "cost": cost, "usage": usage.get(&a.name)}));
        }
    }
    out
}

#[cfg(test)]
pub mod tests {
    use super::*;

    #[test]
    fn a_writer_must_be_an_agent_and_the_judge_has_its_own_key() {
        let cfg: Config = serde_json::from_str(
            r#"{"idea": "hosted", "judge": "coder/small",
            "agents": [{"name": "coder", "command": ["true"], "models": [{"name": "small"}]}]}"#,
        )
        .unwrap();
        assert_eq!(cfg.resolve(&cfg.judge).unwrap().model, "small");
        if std::env::var_os("HI_AI_AGENT").is_none() {
            // the old built-in writer value names no agent: Setup shows the problem, nothing calls a hosted model by itself
            assert!(idea_spec(&cfg).unwrap_err().contains("agent/model"));
        }
    }

    pub fn tmp(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("hiai-agent-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    /// a fake agent: prints JSON like a CLI agent; the last argument (the prompt) is ignored
    pub fn fake(dir: &Path, name: &str, body: &str) -> String {
        let p = dir.join(name);
        fs::write(&p, body).unwrap();
        p.display().to_string()
    }

    pub const REPLY: &str = r#"echo '{"result":"The answer. SCORE: 9","usage":{"input_tokens":10,"cache_read_input_tokens":5,"cache_creation_input_tokens":1,"output_tokens":7}}'"#;

    pub fn config(script: &str) -> Config {
        serde_json::from_value(json!({
            "idea": "tool/small",
            "agents": [
                {"name": "tool", "command": ["sh", script], "model_flag": "--model",
                 "models": [{"name": "small", "id": "s1", "in_per_mtok": 1.0, "out_per_mtok": 5.0}, {"name": "plain"}]},
                {"name": "other", "command": ["sh", script], "models": [{"name": "x"}]}
            ]
        }))
        .unwrap()
    }

    #[test]
    fn directory_agents_open_only_by_hand_and_only_from_the_list() {
        let c = config("/s");
        assert!(c.resolve_interactive("cli/rm").unwrap_err().contains("not in hi.ai's list"));
        assert!(c.resolve("cli/mini").unwrap_err().contains("no one-shot form"));
        // a one-shot catalogue agent runs its own template before the prompt
        match c.resolve("cli/codex") {
            Ok(s) => assert_eq!(s.command, ["codex", "exec"]),
            Err(e) => assert!(e.contains("not installed"), "{e}"),
        }
        // sh is on every PATH but not in the list; a listed agent is either opened as itself or named as missing
        match c.resolve_interactive("cli/aider") {
            Ok(s) => assert_eq!(s.command, ["aider"]),
            Err(e) => assert!(e.contains("not installed"), "{e}"),
        }
        // agents that hold a first message given at start get the task that way, not typed
        for (key, seed) in [("cli/hermes", ["hermes", "chat", "-q"].as_slice()), ("cli/agy", &["agy", "-i"]), ("cli/opencode", &["opencode", "--prompt"])] {
            match c.resolve_interactive(key) {
                Ok(s) => assert!(s.command == seed && s.task_arg, "{key}: {:?}", s.command),
                Err(e) => assert!(e.contains("not installed"), "{e}"),
            }
        }
    }

    #[test]
    fn config_parses_and_resolves() {
        let c = config("/s");
        let s = c.resolve("tool/small").unwrap();
        assert_eq!(s.command, ["sh", "/s", "--model", "s1"]);
        assert_eq!(c.resolve("tool/plain").unwrap().command, ["sh", "/s"]);
        assert_eq!(c.resolve("other/x").unwrap().command, ["sh", "/s"]);
        assert!(c.resolve("nobody/x").unwrap_err().contains("Unknown agent 'nobody'"));
        assert!(c.resolve("tool/huge").unwrap_err().contains("no model 'huge'"));
        assert!(c.resolve("tool").is_err());
        assert!(c.resolve_interactive("tool/small").unwrap_err().contains("no terminal command"));
        assert!(Config::load(Path::new("/nonexistent/agents.json")).unwrap().agents.is_empty());
    }

    #[test]
    fn stop_and_slow_down_are_read() {
        assert_eq!(level("Usage: 5h 27%\nOK"), Level::Ok);
        assert_eq!(level("week 91%\nstop now"), Level::Stop);
        assert_eq!(level("SLOW DOWN: week 75%"), Level::Slow);
        assert_eq!(level("Slow  down"), Level::Slow);
        assert_eq!(level("bus stops here, slowdown"), Level::Ok);
        assert_eq!(level("STOP, then SLOW DOWN"), Level::Stop);
        assert_eq!(level("will stop at 90%"), Level::Ok);
        assert_eq!(level("run stop-ai first\nOK"), Level::Ok);
        assert_eq!((level("STOP"), level("Slow down"), level("5h 46%\nSLOW DOWN")), (Level::Stop, Level::Slow, Level::Slow));
    }

    #[tokio::test]
    async fn a_call_is_logged_without_the_prompt_and_the_median_is_read() {
        let dir = tmp("log");
        let c = config(&fake(&dir, "fake.sh", REPLY));
        let log = dir.join("state/agent-calls.jsonl");
        let spec = c.resolve("tool/small").unwrap();
        for _ in 0..3 {
            let out = run(&spec, "secret prompt words", "n1", Duration::from_secs(20), &log).await.unwrap();
            assert_eq!(answer_text(&out), "The answer. SCORE: 9");
            assert_eq!(answer_text("hello\n\nsession_id: x1"), "hello");
        }
        let text = fs::read_to_string(&log).unwrap();
        assert_eq!(text.lines().count(), 3);
        assert!(!text.contains("secret prompt"));
        let l: Value = serde_json::from_str(text.lines().next().unwrap()).unwrap();
        assert_eq!((l["agent"].as_str(), l["model"].as_str(), l["node"].as_str()), (Some("tool"), Some("small"), Some("n1")));
        assert_eq!((l["in_tokens"].as_u64(), l["out_tokens"].as_u64(), l["prompt_chars"].as_u64(), l["exit"].as_i64()), (Some(16), Some(7), Some(19), Some(0)));
        assert_eq!(l["exe"], "sh");
        assert!(l.get("command").is_none() && !text.contains("--model"));
        let rows = rows(&c, &log, &HashMap::new());
        assert_eq!((rows[0]["calls"].as_u64(), rows[0]["tokens"].as_f64()), (Some(3), Some(23.0)));
        assert!((rows[0]["cost"].as_f64().unwrap() - (16.0 + 35.0) / 1e6).abs() < 1e-12);
        assert_eq!((rows[1]["calls"].as_u64(), rows[1]["cost"].is_null()), (Some(0), true));
        assert_eq!(median(vec![3.0, 1.0, 2.0, 10.0]), Some(2.5));
        assert_eq!(median(vec![]), None);
        // the record of requests keeps the text, which the call log never does
        let recs = crate::record::list(&crate::record::file_of(&log));
        assert_eq!(recs.len(), 3);
        assert_eq!(
            (recs[0]["state"].as_str(), recs[0]["text"].as_str(), recs[0]["in_tokens"].as_u64(), recs[0]["out_tokens"].as_u64()),
            (Some("done"), Some("secret prompt words"), Some(16), Some(7))
        );
        let _ = fs::remove_dir_all(dir);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_timeout_ends_the_agent_and_its_children() {
        let dir = tmp("orphan");
        let pids = dir.join("pids.txt");
        let body = format!("sleep 300 &\necho $$ $! > {}\nsleep 300\n", pids.display());
        let c = config(&fake(&dir, "fake.sh", &body));
        let e = run(&c.resolve("other/x").unwrap(), "p", "idea", Duration::from_millis(700), &dir.join("l.jsonl")).await.unwrap_err();
        assert!(e.contains("did not answer"), "{e}");
        let rec = &crate::record::list(&crate::record::file_of(&dir.join("l.jsonl")))[0];
        assert_eq!((rec["state"].as_str(), rec["error"].as_str().map(|e| e.contains("did not answer"))), (Some("failed"), Some(true)));
        assert!(rec["in_tokens"].is_null());
        // kill -0 asks whether a process exists on every Unix; the children get a moment to end
        let alive = |p: &str| std::process::Command::new("kill").args(["-0", p]).stderr(std::process::Stdio::null()).status().unwrap().success();
        let text = fs::read_to_string(&pids).unwrap();
        for p in text.split_whitespace() {
            let mut n = 0;
            while alive(p) && n < 60 {
                tokio::time::sleep(Duration::from_millis(100)).await;
                n += 1;
            }
            assert!(!alive(p), "process {p} outlived the timeout");
        }
        let _ = fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn a_failing_agent_is_an_error_and_still_logged() {
        let dir = tmp("fail");
        let c = config(&fake(&dir, "fake.sh", "echo oops >&2; exit 3"));
        let log = dir.join("l.jsonl");
        let e = run(&c.resolve("other/x").unwrap(), "p", "idea", Duration::from_secs(20), &log).await.unwrap_err();
        assert!(e.contains("oops"), "{e}");
        assert!(fs::read_to_string(&log).unwrap().contains("\"exit\":3"));
        let _ = fs::remove_dir_all(dir);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_running_agent_is_listed_so_a_server_stop_can_end_its_group() {
        let dir = tmp("live");
        let pids = dir.join("pids.txt");
        let c = config(&fake(&dir, "fake.sh", &format!("sleep 300 &\necho $$ $! > {}\nwait\n", pids.display())));
        let (spec, log) = (c.resolve("other/x").unwrap(), dir.join("l.jsonl"));
        let call = tokio::spawn(async move { run(&spec, "p", "idea", Duration::from_secs(60), &log).await });
        let mut text = String::new();
        for _ in 0..100 {
            text = fs::read_to_string(&pids).unwrap_or_default();
            if text.split_whitespace().count() == 2 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        let (group, child): (u32, &str) = (text.split_whitespace().next().unwrap().parse().unwrap(), text.split_whitespace().nth(1).unwrap());
        assert!(live().lock().unwrap().contains(&group), "the agent's group is listed while it runs");
        // what stop_all does for each listed group; stop_all itself would also end the other tests' agents
        crate::term::kill_group(group).await;
        assert!(tokio::time::timeout(Duration::from_secs(10), call).await.unwrap().unwrap().is_err());
        assert!(!live().lock().unwrap().contains(&group), "taken out when the call ends");
        assert!(!Path::new(&format!("/proc/{child}")).exists(), "the agent's child is gone");
        let _ = fs::remove_dir_all(dir);
    }
}
