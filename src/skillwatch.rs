//! S125: the usage watch setting (Off, Auto, Always), its thresholds, and the rule text a Claude Code session gets
//! from it. The text goes in through the existing rules path: the `usage-watch` rule is a SessionStart hook that runs
//! `hi-ai rule usage-watch`, and what that prints is added to the session. S132: Auto adds the rule only when it applies,
//! once per session: when the session starts its first helper (a PreToolUse hook on Agent) or when a Claude usage
//! window has passed the slow down mark (read from the usage-tap file at session start and at each prompt).

use axum::{
    http::StatusCode,
    response::{IntoResponse, Response},
    Json,
};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::{fs, path::PathBuf};

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Debug)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    Off,
    Auto,
    Always,
}

/// slow and park are percent of the usage window used
#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Debug)]
pub struct Watch {
    pub mode: Mode,
    pub slow: u8,
    pub park: u8,
    /// thousand tokens a session may load before the first word; 0 means no warning
    #[serde(default)]
    pub cap: u16,
}

pub const DEFAULT: Watch = Watch { mode: Mode::Auto, slow: 70, park: 85, cap: 0 };

impl Watch {
    pub fn check(&self) -> Result<(), String> {
        if !(10..=95).contains(&self.slow) || !(10..=99).contains(&self.park) || self.slow >= self.park {
            return Err("Slow down must be between 10 and 95, park helpers between 10 and 99, and slow down must come first.".into());
        }
        if self.cap > 2000 {
            return Err("The start load warning must be 2000 thousand tokens or less; 0 means no warning.".into());
        }
        Ok(())
    }
}

fn file() -> PathBuf {
    crate::agent::config_dir().join("usage-watch.json")
}

pub fn load() -> Watch {
    fs::read_to_string(file()).ok().and_then(|t| serde_json::from_str::<Watch>(&t).ok()).filter(|w| w.check().is_ok()).unwrap_or(DEFAULT)
}

/// what the Skills area shows; None for Off
pub fn rule_text(w: &Watch) -> Option<String> {
    let when = match w.mode {
        Mode::Off => return None,
        Mode::Auto => format!("hi.ai adds this to a session only when it starts its first helper agent or a usage window passes {}%. ", w.slow),
        Mode::Always => String::new(),
    };
    Some(format!("Usage watch. {when}{}", body(w)))
}

fn body(w: &Watch) -> String {
    format!(
        "Check the usage (the status line or hi.ai's usage page) before you start a helper, after each merge and with each report. \
At {}% of the window slow down: no new helpers, small steps, batched commands. At {}% park the helpers before the limit: finish the step, tell the person, start nothing new. \
After the limit resets, go on by yourself; the person should not have to type continue.",
        w.slow, w.park
    )
}

/// why the rule goes into the session now; None when it does not
fn why_now(w: &Watch, event: &str, used: Option<(&str, f64)>) -> Option<String> {
    match (w.mode, event) {
        (Mode::Off, _) => None,
        (Mode::Always, "SessionStart") => Some("the usage watch is set to Always".into()),
        (Mode::Always, _) => None,
        (Mode::Auto, "PreToolUse") => Some("this session starts a helper agent".into()),
        (Mode::Auto, _) => used.filter(|(_, p)| *p >= f64::from(w.slow)).map(|(label, p)| format!("the {label} window is at {p:.0}%")),
    }
}

/// the highest Claude usage window the usage-tap file names now
fn used_now() -> Option<(String, f64)> {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).ok()?.as_secs();
    let u = crate::usage::parse_claude_file(&fs::read_to_string(crate::usage::claude_file()).ok()?, now)?;
    u.windows.into_iter().filter_map(|w| Some((w.label, w.percent?))).max_by(|a, b| a.1.total_cmp(&b.1))
}

/// sessions that have the rule already, newest last; a new start (also after compaction) forgets the mark
fn first_time(sent: &std::path::Path, session: &str, event: &str) -> bool {
    let id: String = session.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-').collect();
    if id.is_empty() {
        // no id to remember it by: the start gets the rule, every later prompt would repeat it
        return event == "SessionStart";
    }
    let old = fs::read_to_string(sent).unwrap_or_default();
    let mut ids: Vec<&str> = old.lines().filter(|l| *l != id).collect();
    let had = ids.len() < old.lines().count();
    if had && event != "SessionStart" {
        return false;
    }
    ids.push(&id);
    // shortcut: keeps the last 200 sessions in one file, enough unless hundreds of sessions run at once; helpers that
    // start in the same instant can each print the rule once, upgrade to a file lock if that shows in real sessions
    let keep = ids.len().saturating_sub(200);
    let tmp = sent.with_extension(format!("{}.tmp", std::process::id()));
    if fs::write(&tmp, ids[keep..].join("\n") + "\n").is_ok() {
        let _ = fs::rename(&tmp, sent);
    }
    true
}

#[derive(Deserialize, Default)]
pub struct HookCall {
    #[serde(default)]
    hook_event_name: String,
    #[serde(default)]
    session_id: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ToolContext {
    hook_event_name: &'static str,
    additional_context: String,
}

/// `hi-ai rule usage-watch`: the SessionStart, UserPromptSubmit and PreToolUse (Agent) hook; what it prints goes into
/// the session. A tool hook adds context only as JSON (Claude Code's hooks page, read 21 Nov 2026).
pub fn hook(call: &HookCall) -> i32 {
    let w = load();
    let event = if call.hook_event_name.is_empty() { "SessionStart" } else { call.hook_event_name.as_str() };
    let used = if w.mode == Mode::Auto && event != "PreToolUse" { used_now() } else { None };
    let Some(why) = why_now(&w, event, used.as_ref().map(|(l, p)| (l.as_str(), *p))) else { return 0 };
    if !first_time(&crate::agent::state_dir().join("usage-watch-sent.txt"), &call.session_id, event) {
        return 0;
    }
    let text = format!("Usage watch. hi.ai adds this because {why}. {}", body(&w));
    if event == "PreToolUse" {
        let out = serde_json::json!({"hookSpecificOutput": ToolContext { hook_event_name: "PreToolUse", additional_context: text }});
        println!("{out}");
    } else {
        println!("{text}");
    }
    0
}

pub async fn get() -> Response {
    let w = load();
    Json(json!({"watch": w, "default": DEFAULT, "text": rule_text(&w)})).into_response()
}

pub async fn set(Json(w): Json<Watch>) -> Response {
    let saved = w.check().and_then(|_| crate::savefile::save(&file(), &w).map_err(|e| format!("Cannot save: {e}")));
    match saved {
        Ok(()) => Json(json!({"watch": w, "text": rule_text(&w)})).into_response(),
        Err(e) => (StatusCode::BAD_REQUEST, Json(json!({"error": e}))).into_response(),
    }
}

/// this module's routes; main.rs merges them into the listener, behind its doors
pub(crate) fn routes() -> axum::Router<std::sync::Arc<crate::App>> {
    use axum::routing::{get, post};
    axum::Router::new().route("/skills/watch.json", get(self::get)).route("/skills/watch", post(set))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn w(mode: Mode) -> Watch {
        Watch { mode, slow: 60, park: 80, cap: 0 }
    }

    #[test]
    fn off_gives_the_session_no_text() {
        assert_eq!(rule_text(&w(Mode::Off)), None);
    }

    #[test]
    fn auto_applies_only_with_helpers_and_carries_the_thresholds() {
        let t = rule_text(&w(Mode::Auto)).unwrap();
        assert!(t.contains("only when it starts its first helper agent or a usage window passes 60%"), "{t}");
        assert!(t.contains("60%") && t.contains("80%") && t.contains("go on by yourself"));
    }

    #[test]
    fn auto_adds_the_rule_on_a_helper_or_high_usage_once_per_session() {
        let a = w(Mode::Auto);
        assert_eq!(why_now(&a, "SessionStart", Some(("5 hours", 20.0))), None);
        assert_eq!(why_now(&a, "UserPromptSubmit", None), None);
        assert_eq!(why_now(&a, "UserPromptSubmit", Some(("week", 61.4))).as_deref(), Some("the week window is at 61%"));
        assert_eq!(why_now(&a, "PreToolUse", None).as_deref(), Some("this session starts a helper agent"));
        assert_eq!(why_now(&w(Mode::Always), "SessionStart", None).as_deref(), Some("the usage watch is set to Always"));
        assert_eq!(why_now(&w(Mode::Always), "PreToolUse", None), None);
        assert_eq!(why_now(&w(Mode::Off), "PreToolUse", Some(("week", 99.0))), None);
        let d = crate::agent::tests::tmp("watch-sent");
        let sent = d.join("sent.txt");
        assert!(first_time(&sent, "s-1", "UserPromptSubmit"));
        assert!(!first_time(&sent, "s-1", "PreToolUse"), "once per session");
        assert!(first_time(&sent, "s-2", "PreToolUse"));
        assert!(first_time(&sent, "s-1", "SessionStart"), "a new start, also after compaction, has lost the rule");
        assert!(!first_time(&sent, "s-1", "UserPromptSubmit"));
        assert!(!first_time(&sent, "", "UserPromptSubmit") && first_time(&sent, "", "SessionStart"));
    }

    #[test]
    fn always_has_no_helper_condition() {
        let t = rule_text(&w(Mode::Always)).unwrap();
        assert!(!t.contains("helper agents in this session") && !t.contains("ignore it"));
        assert!(t.contains("60%") && t.contains("80%") && t.contains("park the helpers"));
    }

    #[test]
    fn thresholds_must_be_in_order_and_in_range_and_a_bad_file_means_the_defaults() {
        assert!(w(Mode::Auto).check().is_ok());
        assert!(Watch { mode: Mode::Auto, slow: 90, park: 80, cap: 0 }.check().is_err());
        assert!(Watch { mode: Mode::Auto, slow: 5, park: 80, cap: 0 }.check().is_err());
        assert!(Watch { mode: Mode::Auto, slow: 50, park: 100, cap: 0 }.check().is_err());
        assert!(DEFAULT.check().is_ok());
        assert!(Watch { cap: 2001, ..DEFAULT }.check().is_err());
        let old: Watch = serde_json::from_str(r#"{"mode": "auto", "slow": 70, "park": 85}"#).unwrap();
        assert_eq!(old.cap, 0, "a file from before the cap reads as no warning");
    }
}
