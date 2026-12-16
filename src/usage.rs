//! The usage of each agent, one state per agent (S93). Reading it costs no tokens: a file, one short process with a
//! time limit, or text hi.ai already has. No prompt is sent to learn a usage. Answers are kept for a minute, so a page
//! that polls faster never starts a process more often.
//!
//! Sources: the person's own usage command (agents.json `usage`, as before), `hermes usage --json` where Hermes is
//! installed, the file `hi-ai usage-tap` writes for Claude Code, and the status line file `agy` writes
//! (`~/.claude/agy-usage-latest.json`). "Not known" is a state of its own and is never shown as ok.

use crate::agent::{AgentCfg, Level};

use serde::Deserialize;
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{LazyLock, Mutex},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use tokio::io::AsyncReadExt;

/// from this percent of a window on, an agent should slow down
pub const SLOW_AT: f64 = 70.0;
/// from this percent of a window on, no new work starts on the agent
pub const STOP_AT: f64 = 90.0;
/// how long an answer is kept
const KEEP: Duration = Duration::from_secs(60);
/// a status command gets this long, then it is killed and reaped
const READ_LIMIT: Duration = Duration::from_secs(10);
/// of a status command's output nothing past this is read
const MAX_OUT: u64 = 64 * 1024;
/// a Claude Code file older than this no longer shows "ok"
const FILE_FRESH: u64 = 900;
/// the fields a window may carry, and no more of a label
const MAX_WINDOWS: usize = 8;

/// ordered by how careful the lead must be
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum State {
    Unknown,
    Ok,
    Slow,
    Stop,
    /// the agent answered that its limit is used up
    Hit,
}

impl State {
    pub fn name(self) -> &'static str {
        match self {
            State::Unknown => "unknown",
            State::Ok => "ok",
            State::Slow => "slow",
            State::Stop => "stop",
            State::Hit => "hit",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Window {
    pub label: String,
    pub percent: Option<f64>,
    /// unix seconds
    pub resets_at: Option<u64>,
}

#[derive(Clone, Debug)]
pub struct Usage {
    pub state: State,
    pub source: &'static str,
    pub windows: Vec<Window>,
    /// the first line of the person's own usage command
    pub line: Option<String>,
    /// unix seconds when the numbers were made
    pub read_at: u64,
    /// when the state ends, if known
    pub until: Option<u64>,
    /// a reset written as a clock time ("1am"), when no length of time was given
    pub clock: Option<String>,
}

pub fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

impl Usage {
    pub fn unknown(now: u64) -> Usage {
        Usage { state: State::Unknown, source: "none", windows: vec![], line: None, read_at: now, until: None, clock: None }
    }

    /// The state of the windows that are still open at `now`; a window past its reset describes a finished period.
    pub fn from_windows(source: &'static str, windows: Vec<Window>, read_at: u64, now: u64) -> Usage {
        let open: Vec<Window> = windows.into_iter().filter(|w| w.resets_at.is_none_or(|r| r > now)).take(MAX_WINDOWS).collect();
        let worst = open.iter().filter(|w| w.percent.is_some()).max_by(|a, b| a.percent.partial_cmp(&b.percent).unwrap_or(std::cmp::Ordering::Equal));
        let (state, until) = match worst {
            None => (State::Unknown, None),
            Some(w) => {
                let p = w.percent.unwrap_or(0.0);
                (
                    if p >= STOP_AT {
                        State::Stop
                    } else if p >= SLOW_AT {
                        State::Slow
                    } else {
                        State::Ok
                    },
                    if p >= STOP_AT { w.resets_at } else { None },
                )
            }
        };
        Usage { state, source, windows: open, line: None, read_at, until, clock: None }
    }

    pub fn from_level(level: Level, line: String, now: u64) -> Usage {
        let state = match level {
            Level::Ok => State::Ok,
            Level::Slow => State::Slow,
            Level::Stop => State::Stop,
        };
        Usage { state, source: "usage command", windows: vec![], line: Some(line), read_at: now, until: None, clock: None }
    }

    /// the words one quiet line shows; the same on every page
    pub fn text(&self, now: u64) -> String {
        let wins: Vec<String> = self
            .windows
            .iter()
            .filter_map(|w| {
                let p = w.percent?;
                let reset = w.resets_at.map_or(String::new(), |r| format!(", resets in {}", span(r.saturating_sub(now))));
                Some(format!("{} {}%{reset}", w.label, crate::round_to_u64(p)))
            })
            .collect();
        // the person's own command already says STOP or SLOW DOWN in its own words
        if let (true, Some(l), true) = (wins.is_empty(), &self.line, self.state != State::Unknown && self.state != State::Hit) {
            return l.clone();
        }
        let body = wins.join("; ");
        let mut t = match self.state {
            State::Unknown => return "Usage not known".into(),
            State::Hit => match self.until {
                Some(u) if u > now => format!("Limit reached, resets in {}", span(u - now)),
                _ => match &self.clock {
                    Some(c) => format!("Limit reached, resets about {c}"),
                    None => "Limit reached, reset time not known".into(),
                },
            },
            State::Stop => format!("Stop. {body}"),
            State::Slow => format!("Slow down. {body}"),
            State::Ok => format!("Usage {body}"),
        };
        let age = now.saturating_sub(self.read_at);
        if age > 300 && self.state != State::Hit {
            t.push_str(&format!(" (read {} ago)", span(age)));
        }
        t.trim().to_string()
    }

    pub fn to_json(&self, agent: &str, now: u64) -> Value {
        json!({
            "agent": agent, "state": self.state.name(), "source": self.source, "text": self.text(now),
            "line": self.line, "until": self.until, "clock": self.clock, "age": now.saturating_sub(self.read_at),
            "windows": self.windows.iter().map(|w| json!({"label": w.label, "percent": w.percent, "resets_at": w.resets_at})).collect::<Vec<_>>(),
        })
    }
}

/// "2h 10m", "3d 4h", "45s"
pub(crate) fn span(secs: u64) -> String {
    match secs {
        0..=59 => format!("{secs}s"),
        60..=3599 => format!("{}m", secs / 60),
        3600..=86399 => format!("{}h {}m", secs / 3600, secs % 3600 / 60),
        _ => format!("{}d {}h", secs / 86400, secs % 86400 / 3600),
    }
}

/// a label from outside: printable, short
fn clean(s: &str) -> String {
    s.chars().filter(|c| !c.is_control()).take(40).collect::<String>().trim().to_string()
}

fn percent(v: &Value) -> Option<f64> {
    v.as_f64().filter(|p| p.is_finite()).map(|p| p.clamp(0.0, 999.0))
}

/// the file `hi-ai usage-tap` writes: {"saved_at": secs, "five_hour": {"used_percentage", "resets_at"}, "seven_day": {...}, "spend_limit": {...}}
pub fn parse_claude_file(text: &str, now: u64) -> Option<Usage> {
    let v: Value = serde_json::from_str(text).ok()?;
    let saved = v["saved_at"].as_u64()?;
    let mut windows = vec![];
    for (key, label) in [("five_hour", "5 hours"), ("seven_day", "week"), ("spend_limit", "spend limit")] {
        let w = &v[key];
        if let Some(p) = percent(&w["used_percentage"]) {
            windows.push(Window { label: label.into(), percent: Some(p), resets_at: w["resets_at"].as_u64() });
        }
    }
    let mut u = Usage::from_windows("Claude Code status line", windows, saved, now);
    // an old file may say it was fine; it may not say so now
    if now.saturating_sub(saved) > FILE_FRESH && u.state == State::Ok {
        u.state = State::Unknown;
    }
    Some(u)
}

#[derive(Deserialize)]
struct AgyBucket {
    #[serde(default)]
    remaining_fraction: Option<f64>,
    #[serde(default)]
    used_percentage: Option<f64>,
    #[serde(default)]
    reset_time: Option<String>,
    #[serde(default)]
    disabled: bool,
}

#[derive(Deserialize)]
struct AgyFile {
    saved_at: String,
    quota: HashMap<String, AgyBucket>,
}

/// the file `agy`'s status line writes (`~/.claude/agy-usage-latest.json`): saved_at (ISO) and quota buckets
pub fn parse_agy_file(text: &str, now: u64) -> Option<Usage> {
    let f: AgyFile = serde_json::from_str(text).ok()?;
    let saved = parse_iso(&f.saved_at)?;
    let mut windows = vec![];
    for (key, label, skip_zero) in
        [("gemini-5h", "5 hours", false), ("gemini-weekly", "week", false), ("gemini-argon-wtu-weekly", "Argon", false), ("3p-5h", "3p 5 hours", true), ("3p-weekly", "3p week", true)]
    {
        let Some(b) = f.quota.get(key).filter(|b| !b.disabled) else { continue };
        let resets_at = b.reset_time.as_deref().and_then(parse_iso);
        let used = if let Some(p) = b.used_percentage.filter(|p| p.is_finite()) {
            Some(p.clamp(0.0, 999.0))
        } else if let Some(rf) = b.remaining_fraction.filter(|r| r.is_finite()) {
            Some(((1.0 - rf.clamp(0.0, 1.0)) * 100.0).clamp(0.0, 100.0))
        } else if b.remaining_fraction.is_none() && resets_at.is_some() {
            // Go's omitempty omits remaining_fraction when 0.0 (100% used)
            Some(100.0)
        } else {
            None
        };
        if let Some(p) = used.filter(|p| !skip_zero || *p > 0.0) {
            windows.push(Window { label: label.into(), percent: Some(p), resets_at });
        }
    }
    let mut u = Usage::from_windows("agy status line", windows, saved, now);
    if now.saturating_sub(saved) > FILE_FRESH && u.state == State::Ok {
        u.state = State::Unknown;
    }
    Some(u)
}

/// `hermes usage --json`: only each window's label, percent and reset are taken; nothing else is kept
pub fn parse_hermes(text: &str, now: u64) -> Option<Usage> {
    let v: Value = serde_json::from_str(text).ok()?;
    if v["unavailable_reason"].as_str().is_some_and(|r| !r.is_empty()) {
        return None;
    }
    let windows: Vec<Window> = v["windows"]
        .as_array()?
        .iter()
        .filter_map(|w| Some(Window { label: clean(w["label"].as_str()?), percent: percent(&w["used_percent"]), resets_at: w["resets_at"].as_str().and_then(parse_iso) }))
        .collect();
    Some(Usage::from_windows("hermes usage", windows, now, now))
}

/// "2026-11-15T12:00:00+00:00", "...Z" or with fractions, to unix seconds
pub fn parse_iso(s: &str) -> Option<u64> {
    let b = s.as_bytes();
    if b.len() < 19 || b[4] != b'-' || b[7] != b'-' || !(b[10] == b'T' || b[10] == b' ') || b[13] != b':' || b[16] != b':' {
        return None;
    }
    let n = |a: usize, z: usize| s.get(a..z)?.parse::<i64>().ok();
    let (y, mo, d, h, mi, se) = (n(0, 4)?, n(5, 7)?, n(8, 10)?, n(11, 13)?, n(14, 16)?, n(17, 19)?);
    if !(1..=12).contains(&mo) || !(1..=31).contains(&d) || h > 23 || mi > 59 || se > 60 {
        return None;
    }
    let mut rest = &s[19..];
    if rest.starts_with('.') {
        rest = rest.trim_start_matches(|c: char| c == '.' || c.is_ascii_digit());
    }
    let off = match rest {
        "" | "Z" => 0,
        r if r.len() == 6 && (r.starts_with('+') || r.starts_with('-')) && r.get(3..4) == Some(":") => {
            let secs = r.get(1..3)?.parse::<i64>().ok()? * 3600 + r.get(4..6)?.parse::<i64>().ok()? * 60;
            if r.starts_with('-') {
                -secs
            } else {
                secs
            }
        }
        _ => return None,
    };
    // days from civil (Howard Hinnant)
    let (y, m) = if mo <= 2 { (y - 1, mo + 9) } else { (y, mo - 3) };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * m + 2) / 5 + d - 1;
    let days = era * 146097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719468;
    u64::try_from(days * 86400 + h * 3600 + mi * 60 + se - off).ok()
}

/// Runs a status command with a time limit and a cap on what it may print; at the limit it is killed and reaped.
/// None when it cannot start, fails, or runs out of time.
pub async fn run_capped(bin: &Path, args: &[&str], limit: Duration) -> Option<String> {
    let mut c = tokio::process::Command::new(bin);
    c.args(args).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::null()).kill_on_drop(true);
    let mut child = c.spawn().ok()?;
    let mut out = child.stdout.take()?;
    let mut buf = Vec::new();
    let done = tokio::time::timeout(limit, async {
        (&mut out).take(MAX_OUT).read_to_end(&mut buf).await.ok()?;
        child.wait().await.ok()
    })
    .await;
    let good = matches!(done, Ok(Some(s)) if s.success());
    if !good {
        let _ = child.start_kill();
        let _ = child.wait().await;
        return None;
    }
    Some(String::from_utf8_lossy(&buf).into_owned())
}

/// answers kept for a minute, per source and agent; never held across an await
#[derive(Default)]
pub struct Watch {
    cache: Mutex<HashMap<String, (Instant, Option<Usage>)>>,
    /// agent name to its limit message: when it ends, and the clock time it named if it named no length
    hits: Mutex<HashMap<String, (u64, Option<String>)>>,
}

/// no hit is believed for longer than this, whatever a text says
const MAX_HIT: u64 = 24 * 3600;
/// a reset named as a clock time: hi.ai does not know the person's time zone, so it holds this long and asks again
const CLOCK_HOLD: u64 = 3600;

/// when a limit message says the agent can work again
#[derive(Clone, Debug, PartialEq)]
pub enum Reset {
    In(u64),
    Clock(String),
}

/// the reset time after `reset` in the text, written as "1h48m18s" or, for a clock, "1am", "1:30pm", "09:20"
fn reset_after(text: &str, reset: &str, clock: bool) -> Option<Reset> {
    let tail = &text[text.find(reset)? + reset.len()..];
    let word: String = tail.chars().take_while(|c| c.is_ascii_alphanumeric() || *c == ':').collect();
    if clock {
        let digits: String = word.chars().take_while(|c| c.is_ascii_digit() || *c == ':').collect();
        let rest = &word[digits.len()..];
        let ok = !digits.is_empty() && digits.len() <= 5 && digits.chars().next().is_some_and(|c| c.is_ascii_digit());
        let hm = digits.split(':').map(|p| p.parse::<u32>().ok()).collect::<Vec<_>>();
        let valid = ok && hm.iter().all(Option::is_some) && hm.len() <= 2 && hm[0].is_some_and(|h| h <= 23) && hm.get(1).is_none_or(|m| m.is_some_and(|m| m <= 59));
        return (valid && (rest == "am" || rest == "pm" || (rest.is_empty() && digits.contains(':')))).then_some(Reset::Clock(word));
    }
    let (mut secs, mut num, mut any) = (0u64, String::new(), false);
    for c in word.chars() {
        if c.is_ascii_digit() {
            num.push(c);
            continue;
        }
        let unit = match c {
            'd' => 86400,
            'h' => 3600,
            'm' => 60,
            's' => 1,
            _ => return None,
        };
        secs = secs.saturating_add(num.parse::<u64>().ok()?.saturating_mul(unit));
        (num, any) = (String::new(), true);
    }
    (any && num.is_empty()).then_some(Reset::In(secs))
}

/// The reset time in a limit message of this tool, when the text holds one of its marks and the words before a reset
/// time. The text is untrusted: nothing else in it is read.
pub fn find_limit(marks: &[crate::catalog::Mark], text: &str) -> Option<Reset> {
    let flat = text.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase();
    marks.iter().find_map(|m| {
        flat.match_indices(m.mark).find_map(|(i, _)| {
            let at = i + m.mark.len();
            let mut end = (at + 300).min(flat.len());
            while !flat.is_char_boundary(end) {
                end -= 1;
            }
            reset_after(&flat[at..end], m.reset, m.clock)
        })
    })
}

pub static WATCH: LazyLock<Watch> = LazyLock::new(Watch::default);

impl Watch {
    fn get(&self, key: &str) -> Option<Option<Usage>> {
        let c = self.cache.lock().ok()?;
        c.get(key).filter(|(t, _)| t.elapsed() < KEEP).map(|(_, u)| u.clone())
    }
    /// An agent said its limit is used up. A text can only make hi.ai more careful: a later end is kept, an earlier is not.
    pub fn note_hit(&self, agent: &str, r: Reset, now: u64) {
        let (end, clock) = match r {
            Reset::In(s) => (now + s.min(MAX_HIT), None),
            Reset::Clock(c) => (now + CLOCK_HOLD, Some(c)),
        };
        if let Ok(mut h) = self.hits.lock() {
            if h.get(agent).is_none_or(|(e, _)| *e < end) {
                h.insert(agent.to_string(), (end, clock));
            }
        }
    }

    /// the limit message of this agent that is still in force
    pub fn hit(&self, agent: &str, now: u64) -> Option<(u64, Option<String>)> {
        let mut h = self.hits.lock().ok()?;
        if h.get(agent).is_some_and(|(e, _)| *e <= now) {
            h.remove(agent);
        }
        h.get(agent).cloned()
    }

    /// the output of a run or a terminal of this agent: a limit message in it is noted
    pub fn note_text(&self, agent: &str, program: &str, text: &str) {
        if let Some(r) = crate::catalog::find(program).and_then(|c| find_limit(c.limit, text)) {
            self.note_hit(agent, r, now());
        }
    }

    fn put(&self, key: String, u: Option<Usage>) {
        if let Ok(mut c) = self.cache.lock() {
            c.insert(key, (Instant::now(), u));
        }
    }
}

/// where the readers look
pub struct Env {
    pub claude_file: PathBuf,
    pub agy_file: PathBuf,
    pub hermes: Option<PathBuf>,
}

pub fn claude_file() -> PathBuf {
    crate::agent::state_dir().join("claude-usage.json")
}

pub fn agy_file() -> PathBuf {
    let state = crate::agent::state_dir().join("agy-usage.json");
    if state.is_file() {
        state
    } else {
        crate::budget::home_dir().join(".claude/agy-usage-latest.json")
    }
}

impl Env {
    /// hermes's file, only when the one verification engine says it is installed
    fn hermes_bin() -> Option<PathBuf> {
        let path = std::env::var_os("PATH").unwrap_or_default();
        crate::verify::installed("hermes", &path).then(|| crate::setup::on_path("hermes", &path)).flatten()
    }

    pub fn here() -> Env {
        Env { claude_file: claude_file(), agy_file: agy_file(), hermes: Self::hermes_bin() }
    }
}

/// The state of one agent now. `fresh` asks the person's own usage command again instead of using a minute old
/// answer (a stop check); Hermes is asked at most once a minute either way, its answer is a network call.
pub async fn read(w: &Watch, env: &Env, a: &AgentCfg, fresh: bool) -> Usage {
    read_at(w, env, a, fresh, now()).await
}

/// `read` at a given time, so a test can move the clock
pub async fn read_at(w: &Watch, env: &Env, a: &AgentCfg, fresh: bool, t: u64) -> Usage {
    let mut found: Vec<Usage> = vec![];
    if let Some(cmd) = a.usage.as_ref().filter(|c| !c.is_empty()) {
        let key = format!("cmd:{}", a.name);
        let hit = if fresh { None } else { w.get(&key) };
        let u = match hit {
            Some(u) => u,
            None => {
                let u = crate::agent::usage_of(cmd).await.map(|(line, level)| Usage::from_level(level, line, t));
                w.put(key, u.clone());
                u
            }
        };
        found.extend(u);
    }
    match crate::agentedit::program(&a.command).as_str() {
        "claude" => found.extend(std::fs::read_to_string(&env.claude_file).ok().and_then(|s| parse_claude_file(&s, t))),
        "agy" => found.extend(std::fs::read_to_string(&env.agy_file).ok().and_then(|s| parse_agy_file(&s, t))),
        "hermes" => {
            if let Some(bin) = &env.hermes {
                let key = format!("hermes:{}", bin.display());
                let u = match w.get(&key) {
                    Some(u) => u,
                    None => {
                        let u = run_capped(bin, &["usage", "--json"], READ_LIMIT).await.and_then(|s| parse_hermes(&s, t));
                        w.put(key, u.clone());
                        u
                    }
                };
                found.extend(u);
            }
        }
        _ => {}
    }
    let mut u = merge(found, t);
    if let Some((end, clock)) = w.hit(&a.name, t) {
        (u.state, u.source, u.read_at) = (State::Hit, "limit message", t);
        (u.until, u.clock) = if clock.is_some() { (None, clock) } else { (Some(end), None) };
    }
    u
}

/// the most careful reading wins; the windows of all stay
fn merge(mut found: Vec<Usage>, t: u64) -> Usage {
    found.sort_by_key(|u| std::cmp::Reverse(u.state));
    let Some(mut best) = found.first().cloned() else { return Usage::unknown(t) };
    best.windows = found.iter().flat_map(|u| u.windows.clone()).take(MAX_WINDOWS).collect();
    best.line = found.iter().find_map(|u| u.line.clone());
    best
}

/// The one question for the lead and the builders: may work start on this agent now?
/// Err holds why, and when the agent can be used again if that is known (unix seconds).
pub async fn may_work(w: &Watch, env: &Env, a: &AgentCfg) -> Result<(), (String, Option<u64>)> {
    may_work_at(w, env, a, true, now()).await
}

/// Not known and slow down never block: only an agent that said stop or limit hit does.
pub async fn may_work_at(w: &Watch, env: &Env, a: &AgentCfg, fresh: bool, t: u64) -> Result<(), (String, Option<u64>)> {
    let u = read_at(w, env, a, fresh, t).await;
    match u.state {
        State::Stop | State::Hit => Err((if u.windows.is_empty() && u.line.is_some() { u.line.clone().unwrap_or_default() } else { u.text(t) }, u.until)),
        _ => Ok(()),
    }
}

/// every agent in agents.json with its state, for the pages
pub async fn all(w: &Watch, env: &Env, cfg: &crate::agent::Config) -> Vec<Value> {
    let t = now();
    let mut out = vec![];
    for a in &cfg.agents {
        out.push(read(w, env, a, false).await.to_json(&a.name, t));
    }
    out
}

pub async fn route(axum::extract::State(app): axum::extract::State<std::sync::Arc<crate::App>>) -> axum::response::Response {
    use axum::response::IntoResponse;
    let cfg = crate::agent::Config::load(&app.files.config).unwrap_or_default();
    axum::Json(json!({"agents": all(&WATCH, &Env::here(), &cfg).await})).into_response()
}

/// this module's routes; main.rs merges them into the listener, behind its doors
pub(crate) fn routes() -> axum::Router<std::sync::Arc<crate::App>> {
    use axum::routing::get;
    axum::Router::new().route("/usage.json", get(route))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_time_zone_with_letters_outside_ascii_is_no_time_and_no_panic() {
        assert_eq!(parse_iso("2026-11-15T12:00:00+1\u{20ac}0"), None);
        assert!(parse_iso("2026-11-15T12:00:00+01:00").is_some());
    }
    #[cfg(unix)]
    use crate::agent::tests::fake;
    use crate::agent::tests::tmp;

    const NOW: u64 = 2_000_000_000;

    fn agent(cmd: Value, usage: Option<Value>) -> AgentCfg {
        serde_json::from_value(json!({"name": "t", "command": cmd, "usage": usage, "models": [{"name": "default"}]})).unwrap()
    }

    #[cfg(unix)]
    /// an executable stand-in for a program
    fn stand_in(dir: &Path, name: &str, body: &str) -> PathBuf {
        let p = dir.join(name);
        crate::write_script(&p, &format!("#!/bin/sh\n{body}\n"));
        p
    }

    fn win(p: f64, resets: u64) -> Window {
        Window { label: "w".into(), percent: Some(p), resets_at: Some(resets) }
    }

    #[test]
    fn the_thresholds_give_every_state_and_not_known_is_not_ok() {
        let st = |p| Usage::from_windows("x", vec![win(p, NOW + 100)], NOW, NOW).state;
        assert_eq!((st(0.0), st(69.9), st(70.0), st(89.9), st(90.0), st(100.0)), (State::Ok, State::Ok, State::Slow, State::Slow, State::Stop, State::Stop));
        assert_eq!(Usage::from_windows("x", vec![], NOW, NOW).state, State::Unknown);
        let nop = Window { label: "w".into(), percent: None, resets_at: None };
        assert_eq!(Usage::from_windows("x", vec![nop], NOW, NOW).state, State::Unknown);
        // a window past its reset no longer counts
        assert_eq!(Usage::from_windows("x", vec![win(99.0, NOW - 1)], NOW, NOW).state, State::Unknown);
        assert!(State::Hit > State::Stop && State::Stop > State::Slow && State::Slow > State::Ok && State::Ok > State::Unknown);
        assert_eq!(Usage::unknown(NOW).text(NOW), "Usage not known");
    }

    #[test]
    fn a_claude_file_reads_both_windows_and_an_old_ok_turns_to_not_known() {
        let f = |saved: u64| {
            format!(r#"{{"saved_at":{saved},"five_hour":{{"used_percentage":42.5,"resets_at":{}}},"seven_day":{{"used_percentage":91,"resets_at":{}}},"extra":"x"}}"#, NOW + 3600, NOW + 86400 * 3)
        };
        let u = parse_claude_file(&f(NOW - 10), NOW).unwrap();
        assert_eq!((u.state, u.until, u.windows.len()), (State::Stop, Some(NOW + 86400 * 3), 2));
        assert_eq!(u.text(NOW), "Stop. 5 hours 43%, resets in 1h 0m; week 91%, resets in 3d 0h");
        // an old file that said slow or stop still says so; one that said ok does not
        assert_eq!(parse_claude_file(&f(NOW - 5000), NOW).unwrap().state, State::Stop);
        let ok = format!(r#"{{"saved_at":{},"five_hour":{{"used_percentage":10,"resets_at":{}}}}}"#, NOW - 5000, NOW + 100);
        assert_eq!(parse_claude_file(&ok, NOW).unwrap().state, State::Unknown);
        for bad in ["", "{", "[]", "null", r#"{"five_hour":{"used_percentage":1}}"#, r#"{"saved_at":"x"}"#] {
            assert!(parse_claude_file(bad, NOW).is_none(), "{bad}");
        }
        assert_eq!(parse_claude_file(r#"{"saved_at":1}"#, NOW).unwrap().state, State::Unknown);
        let own = Usage::from_level(Level::Slow, "SLOW DOWN: week 80%".into(), NOW);
        assert_eq!(own.text(NOW), "SLOW DOWN: week 80%");
    }

    #[test]
    fn an_agy_file_reads_gemini_and_active_3p_windows_and_stale_ok_is_not_known() {
        let saved = "2033-05-18T03:33:10Z";
        let reset = "2033-05-18T04:33:20Z";
        let j = format!(
            r#"{{"saved_at":"{saved}","quota":{{"gemini-5h":{{"remaining_fraction":0.39,"reset_time":"{reset}"}},"gemini-weekly":{{"remaining_fraction":0.826,"reset_time":"{reset}"}},"gemini-argon-wtu-weekly":{{"remaining_fraction":0.938,"reset_time":"{reset}"}},"3p-5h":{{"remaining_fraction":1,"reset_time":"{reset}"}}}}}}"#
        );
        let u = parse_agy_file(&j, NOW).unwrap();
        assert_eq!((u.state, u.windows.len()), (State::Ok, 3));
        assert_eq!(u.text(NOW), "Usage 5 hours 61%, resets in 1h 0m; week 17%, resets in 1h 0m; Argon 6%, resets in 1h 0m");
        // stale ok (> 900 s old, still before reset) becomes unknown, while exhausted (omitted remaining_fraction = 100% used) stays Stop
        assert_eq!(parse_agy_file(&j, NOW + 1000).unwrap().state, State::Unknown);
        let exhausted = format!(r#"{{"saved_at":"{saved}","quota":{{"gemini-5h":{{"reset_time":"{reset}"}}}}}}"#);
        let u_stop = parse_agy_file(&exhausted, NOW + 1000).unwrap();
        assert_eq!((u_stop.state, u_stop.text(NOW).as_str()), (State::Stop, "Stop. 5 hours 100%, resets in 1h 0m"));
    }

    #[test]
    fn hermes_json_keeps_only_label_percent_and_reset() {
        let reset = "2033-05-18T03:33:20+00:00";
        let t = parse_iso(reset).unwrap();
        assert_eq!(t, 2_000_000_000);
        let j = format!(
            r#"{{"provider":"codex","plan":"secret-plan","details":["x"],"windows":[{{"label":"Session","used_percent":72.0,"resets_at":"{reset}","detail":"d"}},{{"label":"Weekly","used_percent":null,"resets_at":null}}],"unavailable_reason":null}}"#
        );
        let u = parse_hermes(&j, t - 600).unwrap();
        assert_eq!((u.state, u.windows.len()), (State::Slow, 2));
        let shown = u.to_json("h", t - 600).to_string();
        assert!(!shown.contains("secret-plan") && !shown.contains("provider"), "{shown}");
        assert!(parse_hermes(r#"{"windows":[],"unavailable_reason":"no credential"}"#, t).is_none());
        for bad in ["", "not json", "{}", r#"{"windows":"x"}"#] {
            assert!(parse_hermes(bad, t).is_none(), "{bad}");
        }
        assert_eq!(parse_iso("2033-05-18T05:33:20+02:00"), Some(t));
        assert_eq!(parse_iso("2033-05-18T03:33:20.123Z"), Some(t));
        assert_eq!(parse_iso("2033-13-18T03:33:20Z"), None);
        assert_eq!(parse_iso("tomorrow"), None);
    }

    #[test]
    fn a_label_from_outside_is_cut_and_stripped() {
        let j = format!(r#"{{"windows":[{{"label":"A\u0007\u001b[31m{}","used_percent":5,"resets_at":null}}]}}"#, "x".repeat(100));
        let u = parse_hermes(&j, NOW).unwrap();
        assert!(u.windows[0].label.len() <= 40 && !u.windows[0].label.contains('\u{7}') && !u.windows[0].label.contains('\u{1b}'));
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_hung_or_noisy_status_command_ends_at_the_limit_and_is_reaped() {
        let dir = tmp("usage-hung");
        let pidf = dir.join("pid.txt");
        let hang = fake(&dir, "hang.sh", &format!("echo $$ > {}\nexec sleep 30\n", pidf.display()));
        let t0 = Instant::now();
        assert!(run_capped(Path::new("sh"), &[&hang], Duration::from_millis(500)).await.is_none());
        assert!(t0.elapsed() < Duration::from_secs(5));
        // the process is gone, not a zombie waiting
        let pid = std::fs::read_to_string(&pidf).unwrap();
        assert!(!Path::new(&format!("/proc/{}", pid.trim())).exists() || cfg!(not(target_os = "linux")), "still there");
        let flood = fake(&dir, "flood.sh", "yes garbage\n");
        assert!(run_capped(Path::new("sh"), &[&flood], Duration::from_millis(500)).await.is_none());
        let fail = fake(&dir, "fail.sh", "echo {}; exit 1\n");
        assert!(run_capped(Path::new("sh"), &[&fail], Duration::from_secs(5)).await.is_none());
        let ok = fake(&dir, "ok.sh", "echo hello\n");
        assert_eq!(run_capped(Path::new("sh"), &[&ok], Duration::from_secs(5)).await.as_deref(), Some("hello\n"));
        assert!(run_capped(Path::new("/nonexistent/x"), &[], Duration::from_secs(1)).await.is_none());
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn read_goes_through_every_source_and_a_poll_does_not_start_a_process_again() {
        let dir = tmp("usage-read");
        let counter = dir.join("count.txt");
        let hermes =
            fake(&dir, "hermes.sh", &format!("echo x >> {}\nprintf '{{\"windows\":[{{\"label\":\"Session\",\"used_percent\":95,\"resets_at\":\"2099-01-01T00:00:00Z\"}}]}}'\n", counter.display()));
        let file = dir.join("claude-usage.json");
        let agy = dir.join("agy-usage.json");
        let env = Env { claude_file: file.clone(), agy_file: agy.clone(), hermes: None };
        let w = Watch::default();
        // no file, no command: not known
        assert_eq!(read(&w, &env, &agent(json!(["claude"]), None), false).await.state, State::Unknown);
        assert_eq!(read(&w, &env, &agent(json!(["tool"]), None), false).await.state, State::Unknown);
        std::fs::write(&file, format!(r#"{{"saved_at":{},"five_hour":{{"used_percentage":75,"resets_at":{}}}}}"#, now(), now() + 3600)).unwrap();
        assert_eq!(read(&w, &env, &agent(json!(["/usr/bin/claude"]), None), false).await.state, State::Slow);
        std::fs::write(&agy, r#"{"saved_at":"2099-01-01T00:00:00Z","quota":{"gemini-5h":{"remaining_fraction":0.05,"reset_time":"2099-01-01T05:00:00Z"}}}"#).unwrap();
        assert_eq!(read(&w, &env, &agent(json!(["/usr/bin/agy", "-p"]), None), false).await.state, State::Stop);
        // the person's own command: STOP wins over a file that says ok
        let stop = fake(&dir, "stop.sh", "echo 'STOP: week 95%'\n");
        let a = agent(json!(["claude"]), Some(json!(["sh", stop])));
        let u = read(&w, &env, &a, true).await;
        assert_eq!((u.state, u.line.as_deref(), u.windows.len()), (State::Stop, Some("STOP: week 95%"), 1));
        // Hermes: the stand-in prints the json whatever the arguments; many polls, one process
        let bin = stand_in(&dir, "hermes-bin", &format!("exec sh {hermes}"));
        let env = Env { claude_file: file, agy_file: agy, hermes: Some(bin) };
        let h = agent(json!(["hermes"]), None);
        for _ in 0..5 {
            assert_eq!(read(&w, &env, &h, false).await.state, State::Stop);
        }
        assert_eq!(std::fs::read_to_string(&counter).unwrap().lines().count(), 1);
        // a hung or garbage hermes is not known, never ok
        let w2 = Watch::default();
        let junk = stand_in(&dir, "junk-bin", "echo garbage");
        let env = Env { hermes: Some(junk), ..env };
        assert_eq!(read(&w2, &env, &h, false).await.state, State::Unknown);
    }

    // the real texts: agy's own error (15 Nov 2026), Google's 429 answer in agy's conversation log, Claude Code's
    // session log line (7 Nov 2026)
    const AGY: &str = "error: Individual quota reached. Please upgrade your subscription to increase your limits. Resets in 1h48m18s.\nAGY_ERROR: {\"short_error\":\"RESOURCE_EXHAUSTED (code 429): Individual quota reached. Please upgrade your subscription to increase your limits. Resets in 1h48m18s.\"}";
    const GOOGLE: &str = "429 RESOURCE_EXHAUSTED on gemini-3.1-flash-image: \"You have exhausted your capacity on this model. Your quota will reset after 4h40m43s.\"";
    const CLAUDE: &str = "Usage limit reached \u{b7} continuing automatically at 1am \u{b7} esc to cancel";

    fn marks(bin: &str) -> &'static [crate::catalog::Mark] {
        crate::catalog::find(bin).unwrap().limit
    }

    #[test]
    fn the_real_limit_messages_give_their_reset_time() {
        assert_eq!(find_limit(marks("agy"), AGY), Some(Reset::In(3600 + 48 * 60 + 18)));
        assert_eq!(find_limit(marks("agy"), GOOGLE), Some(Reset::In(4 * 3600 + 40 * 60 + 43)));
        assert_eq!(find_limit(marks("gemini"), GOOGLE), Some(Reset::In(4 * 3600 + 40 * 60 + 43)));
        assert_eq!(find_limit(marks("claude"), CLAUDE), Some(Reset::Clock("1am".into())));
        // a terminal wraps lines and colours words
        assert_eq!(find_limit(marks("agy"), "INDIVIDUAL  quota\nreached. Resets in 19m5s."), Some(Reset::In(19 * 60 + 5)));
        let boxes = "\u{2500}".repeat(200);
        assert_eq!(find_limit(marks("agy"), &format!("Individual quota reached. Resets in 2h3m {boxes}")), Some(Reset::In(2 * 3600 + 180)));
        assert_eq!(find_limit(marks("agy"), "Individual quota reached. nothing here. Individual quota reached. Resets in 19m5s."), Some(Reset::In(19 * 60 + 5)));
        assert_eq!(find_limit(marks("claude"), "usage limit reached continuing automatically at 9:20pm"), Some(Reset::Clock("9:20pm".into())));
        // a mark alone, a reset alone, other words, other tools' words: nothing
        for (bin, text) in
            [("agy", "Individual quota reached."), ("agy", "Resets in 5m"), ("agy", "error 429 quota"), ("claude", AGY), ("agy", CLAUDE), ("gemini", "usage limit reached"), ("claude", "")]
        {
            assert_eq!(find_limit(marks(bin), text), None, "{bin} {text}");
        }
        // a reset that is not a time is not believed
        for bad in ["Resets in soon", "Resets in 5x", "Resets in 1h5", "Resets in "] {
            assert_eq!(find_limit(marks("agy"), &format!("Individual quota reached. {bad}")), None, "{bad}");
        }
        for bad in ["at 99am", "at tomorrow", "at 1", "at 25:00", "at :am"] {
            assert_eq!(find_limit(marks("claude"), &format!("Usage limit reached continuing automatically {bad}")), None, "{bad}");
        }
    }

    #[test]
    fn a_hit_sets_limit_reached_until_its_time_and_clears_itself() {
        let w = Watch::default();
        w.note_hit("a", Reset::In(600), NOW);
        assert_eq!(w.hit("a", NOW + 1).map(|h| h.0), Some(NOW + 600));
        // a shorter note never shortens it, a longer one extends it
        w.note_hit("a", Reset::In(60), NOW);
        assert_eq!(w.hit("a", NOW + 1).map(|h| h.0), Some(NOW + 600));
        w.note_hit("a", Reset::In(900), NOW);
        assert_eq!(w.hit("a", NOW + 1).map(|h| h.0), Some(NOW + 900));
        w.note_hit("d", Reset::In(800), NOW);
        assert_eq!(w.hit("a", NOW + 900), None);
        // checking one agent past its reset must not drop another agent's active hit
        assert_eq!(w.hit("d", NOW + 700).map(|h| h.0), Some(NOW + 800));
        // a huge time is cut, a clock time holds an hour
        w.note_hit("b", Reset::In(u64::MAX), NOW);
        assert_eq!(w.hit("b", NOW).map(|h| h.0), Some(NOW + MAX_HIT));
        w.note_hit("c", Reset::Clock("1am".into()), NOW);
        assert_eq!(w.hit("c", NOW), Some((NOW + CLOCK_HOLD, Some("1am".into()))));
        assert_eq!(w.hit("nobody", NOW), None);
    }

    #[tokio::test]
    async fn a_limit_message_beats_every_other_reading_and_shows_the_time() {
        let env = Env { claude_file: PathBuf::from("/nonexistent/x.json"), agy_file: PathBuf::from("/nonexistent/a.json"), hermes: None };
        let a = agent(json!(["agy", "-p"]), None);
        let w = Watch::default();
        assert_eq!(read(&w, &env, &a, false).await.state, State::Unknown);
        w.note_hit("t", find_limit(marks("agy"), AGY).unwrap(), now());
        let u = read(&w, &env, &a, false).await;
        assert_eq!(u.state, State::Hit);
        assert!(u.text(now()).starts_with("Limit reached, resets in 1h 4"), "{}", u.text(now()));
        assert!(may_work(&w, &env, &a).await.is_err());
        w.note_hit("t", Reset::Clock("1am".into()), now());
        let b = AgentCfg { name: "u".into(), ..serde_json::from_value(json!({"name": "u", "command": ["claude"], "models": []})).unwrap() };
        w.note_hit("u", Reset::Clock("1am".into()), now());
        let u = read(&w, &env, &b, false).await;
        assert_eq!((u.state, u.text(now()).as_str()), (State::Hit, "Limit reached, resets about 1am"));
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_failed_run_with_a_limit_message_is_noted_and_a_good_answer_with_the_same_words_is_not() {
        let dir = tmp("usage-run");
        let run = |name: &str, body: &str| {
            let d = dir.join(name);
            std::fs::create_dir_all(&d).unwrap();
            let spec = crate::agent::Spec { agent: name.into(), model: "m".into(), command: vec![stand_in(&d, "agy", body).display().to_string()], cwd: None, task_arg: false, hooks: None };
            let log = d.join("log.jsonl");
            async move { crate::agent::run(&spec, "p", "t", Duration::from_secs(10), &log).await }
        };
        assert!(run("run-bad", "echo 'error: Individual quota reached. Resets in 1h2m.' >&2; exit 1").await.is_err());
        assert!(run("run-good", "echo 'Individual quota reached. Resets in 1h2m.'").await.is_ok());
        assert!(run("run-other", "echo 'quota' >&2; exit 1").await.is_err());
        let n = now();
        let h = WATCH.hit("run-bad", n).unwrap().0;
        assert!(h > n + 3700 && h <= n + 3720 + 5, "{h}");
        assert!(WATCH.hit("run-good", n).is_none() && WATCH.hit("run-other", n).is_none());
    }

    #[tokio::test]
    async fn may_work_says_why_and_until_when() {
        let dir = tmp("usage-may");
        let file = dir.join("claude-usage.json");
        let env = Env { claude_file: file.clone(), agy_file: dir.join("agy-usage.json"), hermes: None };
        let w = Watch::default();
        let a = agent(json!(["claude"]), None);
        assert!(may_work(&w, &env, &a).await.is_ok());
        let reset = now() + 7200;
        std::fs::write(&file, format!(r#"{{"saved_at":{},"five_hour":{{"used_percentage":97,"resets_at":{reset}}}}}"#, now())).unwrap();
        let (why, until) = may_work(&w, &env, &a).await.unwrap_err();
        assert!(why.starts_with("Stop. 5 hours 97%"), "{why}");
        assert_eq!(until, Some(reset));
    }
}
