//! S125: the usage watch setting (Off, Auto, Always), its thresholds, and the rule text a Claude Code session gets
//! from it. The text goes in through the existing rules path: the `usage-watch` rule is a SessionStart hook that runs
//! `hi-ai rule usage-watch`, and what that prints is added to the session. A hook cannot know whether the session will
//! start helpers, so Auto hands the agent the rule with the condition written into it.

use crate::{board, App};
use axum::{
    extract::State,
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::{fs, path::PathBuf, sync::Arc};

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
}

pub const DEFAULT: Watch = Watch { mode: Mode::Auto, slow: 70, park: 85 };

impl Watch {
    pub fn check(&self) -> Result<(), String> {
        if !(10..=95).contains(&self.slow) || !(10..=99).contains(&self.park) || self.slow >= self.park {
            return Err("Slow down must be between 10 and 95, park helpers between 10 and 99, and slow down must come first.".into());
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

/// what the session is told; None for Off (the hook then prints nothing)
pub fn rule_text(w: &Watch) -> Option<String> {
    let when = match w.mode {
        Mode::Off => return None,
        Mode::Auto => "Apply this only while you run helper agents in this session. If you work alone as one model, ignore it. ",
        Mode::Always => "",
    };
    Some(format!(
        "Usage watch. {when}Check the usage (the status line or hi.ai's usage page) before you start a helper, after each merge and with each report. \
At {}% of the window slow down: no new helpers, small steps, batched commands. At {}% park the helpers before the limit: finish the step, tell the person, start nothing new. \
After the limit resets, go on by yourself; the person should not have to type continue.",
        w.slow, w.park
    ))
}

/// `hi-ai rule usage-watch`: a SessionStart hook; what it prints goes into the session
pub fn hook() -> i32 {
    if let Some(t) = rule_text(&load()) {
        println!("{t}");
    }
    0
}

pub async fn get(State(app): State<Arc<App>>, headers: HeaderMap) -> Response {
    if let Err(e) = board::guard_read(&app, &headers) {
        return e.into_response();
    }
    let w = load();
    Json(json!({"watch": w, "default": DEFAULT, "text": rule_text(&w)})).into_response()
}

pub async fn set(State(app): State<Arc<App>>, headers: HeaderMap, Json(w): Json<Watch>) -> Response {
    if let Err(e) = board::guard(&app, &headers) {
        return e.into_response();
    }
    let saved = w.check().and_then(|_| {
        let f = file();
        f.parent().map_or(Ok(()), fs::create_dir_all).and_then(|_| fs::write(&f, serde_json::to_string_pretty(&w).unwrap_or_default())).map_err(|e| format!("Cannot save: {e}"))
    });
    match saved {
        Ok(()) => Json(json!({"watch": w, "text": rule_text(&w)})).into_response(),
        Err(e) => (StatusCode::BAD_REQUEST, Json(json!({"error": e}))).into_response(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn w(mode: Mode) -> Watch {
        Watch { mode, slow: 60, park: 80 }
    }

    #[test]
    fn off_gives_the_session_no_text() {
        assert_eq!(rule_text(&w(Mode::Off)), None);
    }

    #[test]
    fn auto_applies_only_with_helpers_and_carries_the_thresholds() {
        let t = rule_text(&w(Mode::Auto)).unwrap();
        assert!(t.contains("only while you run helper agents") && t.contains("work alone as one model, ignore it"));
        assert!(t.contains("60%") && t.contains("80%") && t.contains("go on by yourself"));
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
        assert!(Watch { mode: Mode::Auto, slow: 90, park: 80 }.check().is_err());
        assert!(Watch { mode: Mode::Auto, slow: 5, park: 80 }.check().is_err());
        assert!(Watch { mode: Mode::Auto, slow: 50, park: 100 }.check().is_err());
        assert!(DEFAULT.check().is_ok());
    }
}
