//! The two looks (S74). Dark mode is the default: Raven Black, Powder Blue, Poppy Red. Light mode is the first look
//! exactly as it was: Egyptian Blue, Stone Blue, Scarlet Red. The pick is kept in `look.json` in hi.ai's settings
//! folder, so every page, the window's title bar and the start screen agree. The colours live in web/ui.css.

use crate::{board, App};
use axum::{
    extract::State,
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use serde::Deserialize;
use serde_json::{json, Value};
use std::{fs, path::Path, sync::Arc};

fn read(file: &Path) -> bool {
    fs::read_to_string(file).ok().and_then(|t| serde_json::from_str::<Value>(&t).ok()).is_some_and(|v| v["mode"] == "light")
}

/// true when the person picked light mode; no pick, or a file hi.ai cannot read, means dark
pub fn light() -> bool {
    read(&crate::agent::config_dir().join("look.json"))
}

/// a page as the picked mode shows it: light mode marks the root element and takes the logo drawn for it
pub fn dress(html: String, light: bool) -> String {
    if !light {
        return html;
    }
    html.replacen("<html lang=\"en\">", "<html lang=\"en\" data-theme=\"light\">", 1).replacen("src=\"/logo.svg\"", "src=\"/logo-light.svg\"", 1)
}

#[derive(Deserialize)]
pub struct Req {
    mode: String,
}

/// POST /look: keeps the pick; the page reloads itself to show it
pub async fn set(State(app): State<Arc<App>>, headers: HeaderMap, Json(r): Json<Req>) -> Response {
    if let Err(e) = board::guard(&app, &headers) {
        return e.into_response();
    }
    if r.mode != "light" && r.mode != "dark" {
        return (StatusCode::BAD_REQUEST, Json(json!({"error": "The mode is light or dark."}))).into_response();
    }
    let dir = crate::agent::config_dir();
    match fs::create_dir_all(&dir).and_then(|_| fs::write(dir.join("look.json"), json!({"mode": r.mode}).to_string() + "\n")) {
        Ok(()) => Json(json!({"mode": r.mode})).into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({"error": format!("Cannot keep the mode: {e}")}))).into_response(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn light_mode_marks_the_page_and_takes_its_logo_and_dark_mode_changes_nothing() {
        let page = "<!doctype html>\n<html lang=\"en\">\n<img class=\"logo\" src=\"/logo.svg\">";
        assert_eq!(dress(page.into(), false), page);
        let light = dress(page.into(), true);
        assert!(light.contains("<html lang=\"en\" data-theme=\"light\">") && light.contains("src=\"/logo-light.svg\"") && !light.contains("src=\"/logo.svg\""), "{light}");
    }

    #[test]
    fn the_pick_is_read_back_and_anything_else_means_dark() {
        let d = crate::agent::tests::tmp("look");
        let f = d.join("look.json");
        assert!(!read(&f), "no file: dark");
        for (text, light) in [("{\"mode\":\"light\"}\n", true), ("{\"mode\":\"dark\"}", false), ("not json", false)] {
            fs::write(&f, text).unwrap();
            assert_eq!(read(&f), light, "{text}");
        }
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn the_style_sheet_holds_both_looks_with_their_exact_colours() {
        let css = include_str!("../web/ui.css");
        assert!(css.contains("--ground:#090401;--blue:#BEDEF3;--red:#CF2F2F;"), "dark mode: Raven Black, Powder Blue, Poppy Red");
        let light = css.split_once(":root[data-theme=light]{").and_then(|(_, r)| r.split_once('}')).map(|(b, _)| b).expect("the light mode block");
        for must in
            ["--ground:#03203D;--blue:#639CC5;--red:#EB2F33;", "var(--blue) 26%,var(--ground)", "var(--blue) 68%,var(--ground)", "--term-fg:#E9F1F7;--term-sel:#295273;", "--veil:rgba(1,12,24,.7)"]
        {
            assert!(light.contains(must), "light mode lost {must}");
        }
    }

    #[test]
    fn every_token_a_page_uses_is_defined_in_the_style_sheet_or_in_that_file() {
        let web = Path::new(env!("CARGO_MANIFEST_DIR")).join("web");
        let css = fs::read_to_string(web.join("ui.css")).unwrap();
        let defined = |text: &str, name: &str| [format!("{name}:"), format!("'{name}'"), format!("\"{name}\"")].iter().any(|d| text.contains(d.as_str()));
        for e in fs::read_dir(&web).unwrap().flatten() {
            let p = e.path();
            if !p.is_file() || !matches!(p.extension().and_then(|x| x.to_str()), Some("html" | "css" | "js")) {
                continue;
            }
            let text = fs::read_to_string(&p).unwrap();
            for part in text.split("var(--").skip(1) {
                let name = format!("--{}", part.split(|c: char| !(c.is_ascii_alphanumeric() || c == '-')).next().unwrap_or_default());
                assert!(defined(&css, &name) || defined(&text, &name), "{} uses {name}, which nothing defines", p.display());
            }
        }
    }
}
