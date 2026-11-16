//! The six designs (S89), defined in web/designs.json. The pick is kept in `look.json` in hi.ai's settings folder
//! as {"design":"<id>"}, so every page, the server and the window agree. Old {"mode":"dark"} files map to "html" and
//! {"mode":"light"} (the dark blue look) to "python"; any other missing, unreadable or unknown pick falls back to
//! designs.json's default.

use crate::{board, App};
use axum::{
    extract::State,
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use serde::Deserialize;
use serde_json::{json, Value};
use std::{
    borrow::Cow,
    collections::HashMap,
    fs,
    path::Path,
    sync::{Arc, OnceLock},
};

/// served as /designs.json and /lines.json: the design list and a live switch read them in the page
pub const DESIGNS_JSON: &str = include_str!("../web/designs.json");
pub const LINES_JSON: &str = include_str!("../web/lines.json");

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Colours {
    pub ground: String,
    pub ink: String,
    pub signal: String,
}

struct Catalog {
    default: String,
    designs: Vec<(String, Colours)>,
}

impl Catalog {
    fn has(&self, id: &str) -> bool {
        self.designs.iter().any(|(k, _)| k == id)
    }

    fn resolve<'a>(&'a self, id: &'a str) -> &'a str {
        if self.has(id) {
            id
        } else {
            &self.default
        }
    }

    fn colours(&self, id: &str) -> &Colours {
        self.designs.iter().find(|(k, _)| k == id).or_else(|| self.designs.iter().find(|(k, _)| k == &self.default)).map(|(_, c)| c).expect("designs.json has default")
    }
}

#[derive(Deserialize)]
struct LangLines {
    logo: String,
    /// the status line's word for "nothing runs" in this language (S89 part 6); none keeps "idle"
    #[serde(default)]
    idle: Option<String>,
    head: Vec<[String; 2]>,
    pages: HashMap<String, Vec<[String; 2]>>,
}

fn lines() -> &'static HashMap<String, LangLines> {
    static LINES: OnceLock<HashMap<String, LangLines>> = OnceLock::new();
    LINES.get_or_init(|| serde_json::from_str(LINES_JSON).expect("valid lines.json"))
}

fn catalog() -> &'static Catalog {
    static CAT: OnceLock<Catalog> = OnceLock::new();
    CAT.get_or_init(|| {
        let v: Value = serde_json::from_str(DESIGNS_JSON).expect("valid designs.json");
        let default = v["default"].as_str().expect("designs.json default").to_string();
        let palettes = v["palettes"].as_object().expect("designs.json palettes");
        let mut designs = Vec::new();
        for lang in v["languages"].as_array().expect("designs.json languages") {
            let id = lang["id"].as_str().expect("language id").to_string();
            let pname = lang["palette"].as_str().expect("language palette");
            let pal = &palettes[pname];
            designs.push((
                id,
                Colours {
                    ground: pal["ground"]["hex"].as_str().expect("ground hex").to_string(),
                    ink: pal["ink"]["hex"].as_str().expect("ink hex").to_string(),
                    signal: pal["signal"]["hex"].as_str().expect("signal hex").to_string(),
                },
            ));
        }
        Catalog { default, designs }
    })
}

fn read(file: &Path) -> String {
    let cat = catalog();
    let Ok(text) = fs::read_to_string(file) else {
        return cat.default.clone();
    };
    let Ok(v) = serde_json::from_str::<Value>(&text) else {
        return cat.default.clone();
    };
    if let Some(id) = v["design"].as_str() {
        return if cat.has(id) { id.to_string() } else { cat.default.clone() };
    }
    // the two looks before the designs: the black one is HTML's, the dark blue one is Python's
    match v["mode"].as_str() {
        Some("dark") => "html".to_string(),
        Some("light") => "python".to_string(),
        _ => cat.default.clone(),
    }
}

/// every design language id, in picker order
#[cfg(test)]
pub fn ids() -> impl Iterator<Item = &'static str> {
    catalog().designs.iter().map(|(id, _)| id.as_str())
}

pub const LOGOS: &[(&str, &str)] = &[
    ("css", include_str!("../web/logo-css.svg")),
    ("html", include_str!("../web/logo-html.svg")),
    ("javascript", include_str!("../web/logo-javascript.svg")),
    ("python", include_str!("../web/logo-python.svg")),
    ("rust", include_str!("../web/logo-rust.svg")),
    ("shell", include_str!("../web/logo-shell.svg")),
];

/// the page icon of each design, written by tools/designs.py: `{ai}` on its tile, also the running app (window, tray)
pub const ICONS: &[(&str, &str)] = &[
    ("css", include_str!("../web/icon-ai-css.svg")),
    ("html", include_str!("../web/icon-ai-html.svg")),
    ("javascript", include_str!("../web/icon-ai-javascript.svg")),
    ("python", include_str!("../web/icon-ai-python.svg")),
    ("rust", include_str!("../web/icon-ai-rust.svg")),
    ("shell", include_str!("../web/icon-ai-shell.svg")),
];

/// `{hi}` on its tile: the shortcut that starts the app
pub const ICONS_HI: &[(&str, &str)] = &[
    ("css", include_str!("../web/icon-hi-css.svg")),
    ("html", include_str!("../web/icon-hi-html.svg")),
    ("javascript", include_str!("../web/icon-hi-javascript.svg")),
    ("python", include_str!("../web/icon-hi-python.svg")),
    ("rust", include_str!("../web/icon-hi-rust.svg")),
    ("shell", include_str!("../web/icon-hi-shell.svg")),
];

/// `{ai}` without its tile, for 16 and 22 px places such as the title bar
pub const ICONS_SMALL: &[(&str, &str)] = &[
    ("css", include_str!("../web/icon-ai-small-css.svg")),
    ("html", include_str!("../web/icon-ai-small-html.svg")),
    ("javascript", include_str!("../web/icon-ai-small-javascript.svg")),
    ("python", include_str!("../web/icon-ai-small-python.svg")),
    ("rust", include_str!("../web/icon-ai-small-rust.svg")),
    ("shell", include_str!("../web/icon-ai-small-shell.svg")),
];

/// `id`'s icon from one of the lists above; an unknown id gets the default design's
pub fn icon(list: &'static [(&'static str, &'static str)], id: &str) -> &'static str {
    let key = catalog().resolve(id);
    list.iter().find(|(k, _)| *k == key).map(|(_, s)| *s).expect("an icon per design")
}

/// the SVG logo for `id`, or None if `id` is unknown
pub fn logo_svg(id: &str) -> Option<&'static str> {
    LOGOS.iter().find(|&&(k, _)| k == id).map(|&(_, svg)| svg)
}

fn logo_width(svg: &str) -> Option<u32> {
    let vb = svg.split("viewBox=\"").nth(1)?.split('"').next()?;
    let mut parts = vb.split_whitespace();
    let (_, _, w, h) = (parts.next()?, parts.next()?, parts.next()?.parse::<f64>().ok()?, parts.next()?.parse::<f64>().ok()?);
    (h > 0.0).then(|| (28.0 * w / h).round() as u32)
}

/// the width attribute of `id`'s logo at height 28, from its SVG viewBox
#[cfg(test)]
pub fn logo_width_for(id: &str) -> Option<u32> {
    logo_svg(id).and_then(logo_width)
}

fn set_logo(html: String, id: &str) -> String {
    let Some(start) = html.find("<img class=\"logo\"") else {
        return html;
    };
    let Some(rel_end) = html[start..].find('>') else {
        return html;
    };
    let end = start + rel_end;
    let mut tag = html[start..end].replacen("src=\"/logo.svg\"", &format!("src=\"/logo-{id}.svg\""), 1);
    if let Some(w) = logo_svg(id).and_then(logo_width) {
        let w_attr = format!("width=\"{w}\"");
        if let Some(ws) = tag.find("width=\"") {
            if let Some(we) = tag[ws + 7..].find('"') {
                tag.replace_range(ws..ws + 7 + we + 1, &w_attr);
            }
        } else {
            tag.push(' ');
            tag.push_str(&w_attr);
        }
    }
    format!("{}{tag}{}", &html[..start], &html[end..])
}

/// the picked language id from look.json; no file, invalid JSON, or unknown id gives designs.json's default
pub fn design() -> String {
    read(&crate::agent::config_dir().join("look.json"))
}

/// the three solid colours (ground, ink, signal) of `id`, or of the default design when `id` is unknown
pub fn colours_for(id: &str) -> Colours {
    catalog().colours(id).clone()
}

/// the three solid colours of the picked design
pub fn colours() -> Colours {
    colours_for(&design())
}

/// parses "#RRGGBB" into (r, g, b)
pub fn channels(hex: &str) -> Option<(u8, u8, u8)> {
    let hex = hex.strip_prefix('#')?;
    if hex.len() != 6 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let r = u8::from_str_radix(&hex[0..2], 16).ok()?;
    let g = u8::from_str_radix(&hex[2..4], 16).ok()?;
    let b = u8::from_str_radix(&hex[4..6], 16).ok()?;
    Some((r, g, b))
}

fn escape_html(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            _ => out.push(c),
        }
    }
    out
}

fn render_pieces(pieces: &[[String; 2]], module: Option<&str>) -> String {
    let mut out = String::new();
    for [cls, text] in pieces {
        let text = match module {
            Some(m) => Cow::Owned(text.replace("work", m)),
            None => Cow::Borrowed(text.as_str()),
        };
        let esc = escape_html(&text);
        if cls.is_empty() {
            out.push_str(&esc);
        } else {
            out.push_str(&format!("<span class=\"{}\">{esc}</span>", escape_html(cls)));
        }
    }
    out
}

/// the rail module head for `id` and `module` ("work", "harness", "system") as HTML
pub fn head_html(id: &str, module: &str) -> String {
    let key = catalog().resolve(id);
    render_pieces(&lines()[key].head, Some(module))
}

fn page_key(path: &str) -> &str {
    match path.trim_start_matches('/') {
        "" => "index",
        s => s,
    }
}

/// the code line for `id` and route `path` (for example "/" or "/idea") as HTML
pub fn line_html(id: &str, path: &str) -> Option<String> {
    let key = catalog().resolve(id);
    lines()[key].pages.get(page_key(path)).map(|pieces| render_pieces(pieces, None))
}

/// the logo line of `id` as plain text
pub fn logo_line(id: &str) -> &str {
    let key = catalog().resolve(id);
    &lines()[key].logo
}

/// marks the root element with the picked design and its status line word, points the logo and the page icon at its SVGs, sets the phone's browser
/// bar to its ground, and fills the rail module heads from web/lines.json
pub fn dress(html: String, id: &str) -> String {
    let key = catalog().resolve(id);
    let ground = &catalog().colours(key).ground;
    let idle = lines()[key].idle.as_deref().map(|w| format!(" data-idle=\"{}\"", escape_html(w))).unwrap_or_default();
    let mut out = html.replacen("<html lang=\"en\">", &format!("<html lang=\"en\" data-design=\"{key}\"{idle}>"), 1).replacen(
        "href=\"/icon-ai.svg\">",
        &format!("href=\"/icon-ai-{key}.svg\"><meta name=\"theme-color\" content=\"{ground}\">"),
        1,
    );
    for m in ["work", "harness", "system"] {
        let tag = format!("<!--head:{m}-->");
        if out.contains(&tag) {
            out = out.replacen(&tag, &head_html(key, m), 1);
        }
    }
    set_logo(out, key)
}

/// fills `<!--line-->` in the page with the picked design's code line for `path`
pub fn fill_line(html: String, id: &str, path: &str) -> String {
    match line_html(id, path) {
        Some(line) => html.replacen("<!--line-->", &line, 1),
        None => html,
    }
}

#[derive(Deserialize)]
pub struct Req {
    design: String,
}

fn set_in(app: &App, headers: &HeaderMap, dir: &Path, id: &str) -> Response {
    if let Err(e) = board::guard(app, headers) {
        return e.into_response();
    }
    if !catalog().has(id) {
        return (StatusCode::BAD_REQUEST, Json(json!({"error": format!("There is no design named {id}.")}))).into_response();
    }
    match fs::create_dir_all(dir).and_then(|_| {
        // write beside, then rename: the window polls this file and must never see it half written
        let tmp = dir.join("look.json.tmp");
        fs::write(&tmp, json!({"design": id}).to_string() + "\n")?;
        fs::rename(&tmp, dir.join("look.json"))
    }) {
        Ok(()) => Json(json!({"design": id})).into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({"error": format!("Cannot keep the design: {e}")}))).into_response(),
    }
}

/// POST /look: keeps the pick in look.json; then the tray and the installed icons follow, after the answer
pub async fn set(State(app): State<Arc<App>>, headers: HeaderMap, Json(r): Json<Req>) -> Response {
    let res = set_in(&app, &headers, &crate::agent::config_dir(), &r.design);
    if res.status().is_success() {
        tokio::spawn(crate::desktop::follow_design(r.design));
    }
    res
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_app() -> Arc<App> {
        let board = crate::board::Board::load(std::env::temp_dir().join(format!("hiai-look-board-{}.json", std::process::id())), "127.0.0.1:1");
        Arc::new(App {
            graph: serde_json::from_str(crate::DEFAULT_GRAPH).unwrap(),
            brain: crate::Brain::Dry(std::time::Duration::ZERO),
            run: Default::default(),
            files: crate::agent::Files { config: Path::new("/nonexistent/agents.json").into(), log: Path::new("/nonexistent/log").into() },
            usage: Default::default(),
            board: Arc::new(board),
            phone: Default::default(),
        })
    }

    #[test]
    fn dress_marks_every_design_and_fills_heads_and_logo() {
        assert_eq!(logo_width("<svg viewBox=\"0 0 1800 136\">"), Some(371));
        let page = "<!doctype html>\n<html lang=\"en\">\n<link rel=\"icon\" type=\"image/svg+xml\" href=\"/icon-ai.svg\">\n<!--head:work--> <!--head:harness--> <!--head:system-->\n<img class=\"logo\" src=\"/logo.svg\" alt=\"hi.ai\" width=\"371\" height=\"28\">";
        for (id, c) in &catalog().designs {
            let dressed = dress(page.into(), id);
            assert!(dressed.contains(&format!("<html lang=\"en\" data-design=\"{id}\"")), "{id}");
            let idle = lines()[id].idle.as_deref().map(escape_html).unwrap_or_default();
            assert!(idle.is_empty() || dressed.contains(&format!(" data-idle=\"{idle}\">")), "{id} lacks its status line word");
            assert!(dressed.contains(&format!("href=\"/icon-ai-{id}.svg\"><meta name=\"theme-color\" content=\"{}\">", c.ground)), "{id}");
            assert!(!dressed.contains("/icon-ai.svg"), "{id}");
            assert!(!dressed.contains("<!--head:"), "{id}");
            assert!(dressed.contains(&format!("src=\"/logo-{id}.svg\"")), "{id}");
            let w = logo_width(logo_svg(id).unwrap()).expect("logo viewBox");
            assert!(dressed.contains(&format!("width=\"{w}\"")), "{id}");
            for m in ["work", "harness", "system"] {
                assert!(dressed.contains(&head_html(id, m)), "{id} {m}");
            }
        }
    }

    #[test]
    fn every_design_has_a_page_icon_in_its_own_three_colours_only() {
        let hex = |svg: &str| -> std::collections::BTreeSet<String> { svg.split('#').skip(1).map(|t| t.chars().take(6).collect()).collect() };
        for (list, tile) in [(ICONS, true), (ICONS_HI, true), (ICONS_SMALL, false)] {
            assert_eq!(list.len(), catalog().designs.len());
            for (id, c) in &catalog().designs {
                let svg = list.iter().find(|(k, _)| k == id).map(|(_, s)| *s).unwrap_or_else(|| panic!("no icon for {id}"));
                assert_eq!(icon(list, id), svg);
                // the small icon has no tile, so no ground
                let own: std::collections::BTreeSet<String> = [&c.ground, &c.ink, &c.signal].iter().filter(|h| tile || **h != &c.ground).map(|h| h[1..].to_string()).collect();
                assert_eq!(hex(svg), own, "{id}");
                assert!(!svg.contains("opacity") && !svg.contains("Gradient"), "{id}");
            }
        }
        assert_eq!(icon(ICONS, "nope"), icon(ICONS, &catalog().default), "an unknown id gets the default");
    }

    #[test]
    fn render_pieces_escapes_html_specials() {
        let pieces = [["rk".into(), "a&b".into()], ["".into(), "<c>".into()], ["rs".into(), "\"d\"".into()]];
        assert_eq!(render_pieces(&pieces, None), "<span class=\"rk\">a&amp;b</span>&lt;c&gt;<span class=\"rs\">&quot;d&quot;</span>");
        assert!(head_html("html", "harness").contains("&lt;"));
        assert!(head_html("html", "harness").contains("&gt;"));
        assert!(line_html("shell", "/board").unwrap().contains("&amp;&amp;"));
        assert!(line_html("shell", "/reports").unwrap().contains("&lt;("));
    }

    #[test]
    fn every_page_has_lines_in_every_design_no_longer_than_rust() {
        let web = Path::new(env!("CARGO_MANIFEST_DIR")).join("web");
        let piece_text = |pieces: &[[String; 2]]| pieces.iter().map(|[_, t]| t.as_str()).collect::<String>();
        let mut page_count = 0usize;
        for entry in fs::read_dir(&web).unwrap().flatten() {
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()) != Some("html") {
                continue;
            }
            let stem = path.file_stem().unwrap().to_string_lossy().into_owned();
            if stem == "menu" {
                continue;
            }
            let src = fs::read_to_string(&path).unwrap();
            assert!(src.contains("<p class=\"sig\"><code><!--line--></code></p>"), "{stem}.html must use <!--line-->");
            page_count += 1;
            let rust_len = piece_text(&lines()["rust"].pages[&stem]).chars().count();
            for (id, _) in &catalog().designs {
                let pieces = lines()[id].pages.get(&stem).unwrap_or_else(|| panic!("{id} lacks line for {stem}"));
                let len = piece_text(pieces).chars().count();
                assert!(len <= rust_len, "{id}.{stem} ({len} chars) is longer than rust ({rust_len})");
                let filled = fill_line(src.clone(), id, &format!("/{stem}"));
                assert!(!filled.contains("<!--line-->"), "{id}.{stem} left <!--line-->");
                assert!(filled.contains(&line_html(id, &stem).unwrap()), "{id}.{stem} missing rendered line");
            }
        }
        assert_eq!(page_count, 15);
    }

    #[test]
    fn the_pick_is_read_back_and_maps_old_and_unknown_files() {
        let d = crate::agent::tests::tmp("look");
        let f = d.join("look.json");
        let def = &catalog().default;
        assert_eq!(&read(&f), def, "no file gives default");
        for (text, want) in [("{\"mode\":\"dark\"}", "html"), ("{\"mode\":\"light\"}\n", "python"), ("{\"design\":\"unknown\"}", def.as_str()), ("not json", def.as_str())] {
            fs::write(&f, text).unwrap();
            assert_eq!(read(&f), want, "{text}");
        }
        for (id, _) in &catalog().designs {
            fs::write(&f, json!({"design": id}).to_string()).unwrap();
            assert_eq!(&read(&f), id, "{id}");
        }
        let _ = fs::remove_dir_all(&d);
    }

    #[tokio::test]
    async fn set_checks_origin_rejects_unknown_design_and_writes_look_json() {
        let d = crate::agent::tests::tmp("look-set");
        let app = test_app();
        let mut own = HeaderMap::new();
        own.insert(axum::http::header::ORIGIN, "http://127.0.0.1:1".parse().unwrap());
        let mut foreign = HeaderMap::new();
        foreign.insert(axum::http::header::ORIGIN, "http://evil.example".parse().unwrap());

        assert_eq!(set(State(app.clone()), HeaderMap::new(), Json(Req { design: "rust".into() })).await.status(), StatusCode::FORBIDDEN);
        assert_eq!(set(State(app.clone()), foreign, Json(Req { design: "rust".into() })).await.status(), StatusCode::FORBIDDEN);

        let bad = set(State(app.clone()), own.clone(), Json(Req { design: "nope".into() })).await;
        assert_eq!(bad.status(), StatusCode::BAD_REQUEST);
        let body = axum::body::to_bytes(bad.into_body(), 1 << 16).await.unwrap();
        let v: Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(v["error"], "There is no design named nope.");

        let ok = set_in(&app, &own, &d, "rust");
        assert_eq!(ok.status(), StatusCode::OK);
        let ok_body: Value = serde_json::from_slice(&axum::body::to_bytes(ok.into_body(), 1 << 16).await.unwrap()).unwrap();
        assert_eq!(ok_body, json!({"design": "rust"}));
        assert_eq!(read(&d.join("look.json")), "rust");
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn every_token_a_page_uses_is_defined_in_the_style_sheet_or_in_that_file() {
        let web = Path::new(env!("CARGO_MANIFEST_DIR")).join("web");
        let css = format!("{}\n{}", fs::read_to_string(web.join("designs.css")).unwrap(), fs::read_to_string(web.join("ui.css")).unwrap());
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

    fn is_word(c: char) -> bool {
        c.is_alphanumeric() || c == '_'
    }

    fn has_hex_colour(line: &str) -> bool {
        for (i, ch) in line.char_indices() {
            if ch != '#' {
                continue;
            }
            if matches!(line[..i].chars().next_back(), Some(c) if c == '&' || is_word(c)) {
                continue;
            }
            let mut len = 0usize;
            let mut after = None;
            for c in line[i + 1..].chars() {
                if c.is_ascii_hexdigit() {
                    len += 1;
                } else {
                    after = Some(c);
                    break;
                }
            }
            if matches!(len, 3 | 4 | 6 | 8) && !matches!(after, Some(c) if is_word(c) || c == '-') {
                return true;
            }
        }
        false
    }

    fn has_css_func(line: &str) -> bool {
        for (i, _) in line.char_indices() {
            if matches!(line[..i].chars().next_back(), Some(c) if c.is_ascii_alphabetic()) {
                continue;
            }
            let rest = &line[i..];
            for pat in ["rgba(", "rgb(", "hsla(", "hsl("] {
                if rest.get(..pat.len()).is_some_and(|s| s.eq_ignore_ascii_case(pat)) {
                    return true;
                }
            }
        }
        false
    }

    fn has_white(line: &str) -> bool {
        for (i, _) in line.match_indices("white") {
            let before = line[..i].chars().next_back();
            let after = line[i + 5..].chars().next();
            if !matches!(before, Some(c) if is_word(c) || c == '-') && !matches!(after, Some(c) if is_word(c) || c == '-') {
                return true;
            }
        }
        false
    }

    fn has_partial_opacity(line: &str) -> bool {
        for (i, _) in line.match_indices("opacity") {
            if matches!(line[..i].chars().next_back(), Some(c) if is_word(c) || c == '-') {
                continue;
            }
            let Some(rest) = line[i + 7..].trim_start().strip_prefix(':').or_else(|| line[i + 7..].trim_start().strip_prefix('=')) else {
                continue;
            };
            let mut s = rest.trim_start();
            if let Some(after_q) = s.strip_prefix('"').or_else(|| s.strip_prefix('\'')) {
                s = after_q.trim_start();
            }
            if let Some(after_zero) = s.strip_prefix('0') {
                s = after_zero;
            }
            let Some(after_dot) = s.strip_prefix('.') else {
                continue;
            };
            if matches!(after_dot.trim_start_matches('0').bytes().next(), Some(b'1'..=b'9')) {
                return true;
            }
        }
        false
    }

    /// `Color(9, 4, 1, 255)`: a colour written as numbers; `QColor(ground)` or `setColor(role, ink)` pass a design's colour on
    fn has_colour_literal(line: &str) -> bool {
        line.match_indices("Color(").any(|(i, _)| line[i + 6..].trim_start().starts_with(|c: char| c.is_ascii_digit()))
    }

    fn faults(line: &str) -> bool {
        has_hex_colour(line)
            || has_css_func(line)
            || line.contains("color-mix(")
            || has_white(line)
            || line.contains("fill-opacity")
            || line.contains("stroke-opacity")
            || has_partial_opacity(line)
            || line.contains("38;2;")
            || has_colour_literal(line)
    }

    fn rel_path(root: &Path, path: &Path) -> String {
        let rel = path.strip_prefix(root).unwrap_or(path);
        rel.components().map(|c| c.as_os_str().to_string_lossy()).collect::<Vec<_>>().join("/")
    }

    fn collect_files(dir: &Path, root: &Path, skip_vendor: bool, out: &mut Vec<(String, std::path::PathBuf)>) {
        let Ok(entries) = fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if path.is_dir() {
                if name == "target" || (skip_vendor && name == "vendor") {
                    continue;
                }
                collect_files(&path, root, false, out);
            } else if path.is_file() {
                out.push((rel_path(root, &path), path));
            }
        }
    }

    // the repo page (slice 7) is still being rebuilt by another builder; its files are checked from then on
    const NOT_YET: &[&str] = &["docs/", "tools/readme-"];

    const ALLOWED: &[(&str, usize, &str)] = &[("src/board.rs", 1, "kept: a test input for the escape code stripper, it paints nothing")];

    #[test]
    fn no_unallowed_colours_in_the_repo() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let designs: Value = serde_json::from_str(include_str!("../web/designs.json")).expect("valid designs.json");
        let lang_ids: Vec<String> = designs["languages"].as_array().expect("languages").iter().filter_map(|v| v["id"].as_str().map(str::to_owned)).collect();

        let mut files = Vec::new();
        for top in ["web", "src", "desktop", "tools"] {
            collect_files(&root.join(top), root, top == "web", &mut files);
        }
        if let Ok(entries) = fs::read_dir(root.join("docs")) {
            for entry in entries.flatten() {
                let path = entry.path();
                if path.is_file() && path.extension().and_then(|e| e.to_str()) == Some("svg") {
                    files.push((rel_path(root, &path), path));
                }
            }
        }

        let mut found = std::collections::BTreeMap::new();
        for (rel, path) in files {
            if rel == "web/designs.json" || rel == "web/designs.css" || NOT_YET.iter().any(|p| rel.starts_with(p)) {
                continue;
            }
            let fname = path.file_name().and_then(|n| n.to_str()).unwrap_or_default();
            if lang_ids.iter().any(|id| fname.ends_with(&format!("-{id}.svg")) || fname.ends_with(&format!("-{id}.colors"))) {
                continue;
            }
            let Ok(text) = fs::read_to_string(&path) else {
                continue;
            };
            let scan = if rel == "src/look.rs" { text.split("#[cfg(test)]").next().unwrap_or(&text) } else { &text };
            let n = scan.lines().filter(|l| faults(l)).count();
            if n > 0 {
                found.insert(rel, n);
            }
        }

        let mut diffs = Vec::new();
        let mut allowed: std::collections::BTreeMap<&str, usize> = ALLOWED.iter().map(|&(p, n, _)| (p, n)).collect();
        for (path, count) in &found {
            match allowed.remove(path.as_str()) {
                None => diffs.push(format!("{path}: {count} fault line(s), not in ALLOWED")),
                Some(exp) if *count != exp => diffs.push(format!("{path}: ALLOWED has {exp}, now {count}; update ALLOWED to follow it")),
                Some(_) => {}
            }
        }
        for (path, exp) in allowed {
            diffs.push(format!("{path}: listed in ALLOWED ({exp}) but no longer exists or has none; remove it"));
        }
        assert!(diffs.is_empty(), "colour check failed:\n{}", diffs.join("\n"));
    }

    fn parse_hex(s: &str) -> Option<(u8, u8, u8)> {
        let hex = s.strip_prefix('#')?;
        if hex.len() != 6 || !hex.bytes().all(|b| matches!(b, b'0'..=b'9' | b'A'..=b'F')) {
            return None;
        }
        let r = u8::from_str_radix(&hex[0..2], 16).ok()?;
        let g = u8::from_str_radix(&hex[2..4], 16).ok()?;
        let b = u8::from_str_radix(&hex[4..6], 16).ok()?;
        Some((r, g, b))
    }

    fn luminance((r, g, b): (u8, u8, u8)) -> f64 {
        let ch = |c: u8| {
            let s = f64::from(c) / 255.0;
            if s <= 0.04045 {
                s / 12.92
            } else {
                ((s + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * ch(r) + 0.7152 * ch(g) + 0.0722 * ch(b)
    }

    fn contrast(a: (u8, u8, u8), b: (u8, u8, u8)) -> f64 {
        let (la, lb) = (luminance(a), luminance(b));
        (la.max(lb) + 0.05) / (la.min(lb) + 0.05)
    }

    fn design_faults(json: &str, css: &str) -> Vec<String> {
        let mut faults = Vec::new();
        let val: Value = match serde_json::from_str(json) {
            Ok(v) => v,
            Err(e) => return vec![format!("designs.json: {e}")],
        };
        let Some(langs) = val.get("languages").and_then(Value::as_array) else {
            return vec!["designs.json: missing languages".into()];
        };
        let Some(palettes) = val.get("palettes").and_then(Value::as_object) else {
            return vec!["designs.json: missing palettes".into()];
        };

        for lang in langs {
            let (Some(id), Some(pname)) = (lang.get("id").and_then(Value::as_str), lang.get("palette").and_then(Value::as_str)) else {
                faults.push("designs.json: language entry lacks id or palette".into());
                continue;
            };
            let Some(pal) = palettes.get(pname) else {
                faults.push(format!("{id}: unknown palette {pname}"));
                continue;
            };
            let role_hex = |r: &str| pal.get(r).and_then(|v| v.get("hex")).and_then(Value::as_str);
            let (Some(g_hex), Some(i_hex), Some(s_hex)) = (role_hex("ground"), role_hex("ink"), role_hex("signal")) else {
                faults.push(format!("{id}: palette {pname} lacks ground, ink or signal hex"));
                continue;
            };
            let (Some(g_rgb), Some(i_rgb), Some(s_rgb)) = (parse_hex(g_hex), parse_hex(i_hex), parse_hex(s_hex)) else {
                faults.push(format!("{id}: palette {pname} has invalid #RRGGBB hex"));
                continue;
            };
            let ink_ratio = contrast(i_rgb, g_rgb);
            if ink_ratio < 4.5 {
                faults.push(format!("{id}: ink on ground is {ink_ratio:.2}:1, below 4.5:1"));
            }

            let needle = format!("data-design={id}]");
            let lines: Vec<&str> = css.lines().filter(|l| l.split_once('{').is_some_and(|(sel, _)| sel.ends_with(&needle))).collect();
            if lines.len() != 1 {
                faults.push(format!("{id}: expected one designs.css line, found {}", lines.len()));
                continue;
            }
            let line = lines[0];
            let body = line.split_once('{').and_then(|(_, r)| r.strip_suffix('}')).unwrap_or("");
            let (mut cg, mut ci, mut cs, mut cm) = (None, None, None, None);
            for decl in body.split(';') {
                if let Some((k, v)) = decl.split_once(':') {
                    match k.trim() {
                        "--ground" => cg = Some(v.trim()),
                        "--ink" => ci = Some(v.trim()),
                        "--signal" => cs = Some(v.trim()),
                        "--mark" => cm = Some(v.trim()),
                        _ => {}
                    }
                }
            }
            if cg != Some(g_hex) || ci != Some(i_hex) || cs != Some(s_hex) {
                faults.push(format!("{id}: designs.css colours do not match {pname}"));
            }
            if line.match_indices('#').count() != 3 {
                faults.push(format!("{id}: designs.css line does not hold exactly three hex values"));
            }
            match cm {
                Some("var(--signal)") => {
                    let r = contrast(s_rgb, g_rgb);
                    if r < 3.0 {
                        faults.push(format!("{id}: --mark signal on ground is {r:.2}:1, below 3:1"));
                    }
                }
                Some("var(--ink)") => {
                    let r = contrast(i_rgb, g_rgb);
                    if r < 3.0 {
                        faults.push(format!("{id}: --mark ink on ground is {r:.2}:1, below 3:1"));
                    }
                }
                other => faults.push(format!("{id}: invalid --mark {other:?}")),
            }
        }
        faults
    }

    #[test]
    fn designs_and_css_meet_contrast_and_match() {
        let faults = design_faults(include_str!("../web/designs.json"), include_str!("../web/designs.css"));
        assert!(faults.is_empty(), "design faults:\n{}", faults.join("\n"));
    }

    /// Jo's final values from the plan (S89, 15 Nov 05:38; Python is the old dark blue by his later word): ground, ink, signal.
    /// Typed in here on purpose, so a change in designs.json or designs.css alone fails this test.
    const PLAN: [(&str, [&str; 3]); 6] = [
        ("css", ["#17191B", "#E4E3DE", "#8B3DFF"]),
        ("html", ["#090401", "#BEDEF3", "#CF2F2F"]),
        ("javascript", ["#430107", "#FFEFEF", "#FECD00"]),
        ("python", ["#03203D", "#639CC5", "#EB2F33"]),
        ("rust", ["#0D56CA", "#F4EEF5", "#FD8270"]),
        ("shell", ["#17411B", "#ECF665", "#0FA241"]),
    ];

    #[test]
    fn shipped_css_and_json_hold_the_plans_hex_values_exactly() {
        let css = include_str!("../web/designs.css");
        let json: Value = serde_json::from_str(include_str!("../web/designs.json")).unwrap();
        for (id, [g, i, s]) in PLAN {
            let line = css.lines().find(|l| l.split_once('{').is_some_and(|(sel, _)| sel.ends_with(&format!("data-design={id}]")))).unwrap_or_else(|| panic!("{id}: no designs.css line"));
            let want = format!("--ground:{g};--ink:{i};--signal:{s};");
            assert!(line.contains(&want), "{id}: designs.css has {line}, the plan says {want}");
            let pal = json["languages"].as_array().unwrap().iter().find(|l| l["id"] == id).map(|l| l["palette"].as_str().unwrap()).unwrap();
            for (role, hex) in [("ground", g), ("ink", i), ("signal", s)] {
                assert_eq!(json["palettes"][pal][role]["hex"], hex, "{id} {role} in designs.json");
            }
        }
        assert_eq!(json["languages"].as_array().unwrap().len(), PLAN.len());
    }

    /// WCAG AA for text: signal and mark are only 2.7 to 4 to 1 on the ground in five designs, so no text takes them
    /// (borders, fills, underlines and icons may). An icon's own animation is the one exception.
    #[test]
    fn no_text_is_painted_in_the_signal_colour() {
        let web = Path::new(env!("CARGO_MANIFEST_DIR")).join("web");
        let mut hits = Vec::new();
        for e in fs::read_dir(&web).unwrap().flatten() {
            let p = e.path();
            if !matches!(p.extension().and_then(|x| x.to_str()), Some("css" | "html" | "js")) {
                continue;
            }
            for (n, line) in fs::read_to_string(&p).unwrap().lines().enumerate() {
                for key in ["color:var(--signal)", "color:var(--mark)"] {
                    let text_colour = line.match_indices(key).any(|(i, _)| !line[..i].ends_with(|c: char| c == '-' || c.is_alphanumeric()));
                    if text_colour && !line.contains("@keyframes enhpulse") {
                        hits.push(format!("{}:{}", p.file_name().unwrap().to_string_lossy(), n + 1));
                    }
                }
            }
        }
        assert!(hits.is_empty(), "text in the signal colour (use ink and an underline or border in signal): {hits:?}");
    }

    #[test]
    fn faults_catches_short_hex() {
        assert!(faults("a{color:#fff}"));
    }

    #[test]
    fn faults_catches_colours_written_as_numbers_only() {
        assert!(faults("let g = Color(9, 4, 1, 255);") && faults("QColor( 23, 21, 20)"));
        assert!(!faults("pal.setColor(role, col)") && !faults("self.page().setBackgroundColor(QColor(ground))"));
    }

    #[test]
    fn faults_catches_color_mix() {
        assert!(faults("b{background:color-mix(in srgb,var(--ink) 20%,var(--ground))}"));
    }

    #[test]
    fn faults_catches_partial_opacity() {
        assert!(faults("button:disabled{opacity:.45}"));
    }

    #[test]
    fn faults_ignores_css_vars_white_space_full_opacity_anchors_and_entities() {
        assert!(!faults("a{color:var(--ink);white-space:nowrap;opacity:1}"));
        assert!(!faults("<a href=\"#top\">"));
        assert!(!faults("&#123;"));
    }

    #[test]
    fn design_faults_catches_low_ink_contrast() {
        let json = include_str!("../web/designs.json").replace("#F4EEF5", "#0D56CA");
        let faults = design_faults(&json, include_str!("../web/designs.css"));
        assert!(!faults.is_empty(), "expected contrast fault when rust ink equals ground");
    }

    #[test]
    fn design_faults_catches_mismatched_css_ground() {
        let css = include_str!("../web/designs.css").replacen("--ground:#0D56CA", "--ground:#000000", 1);
        let faults = design_faults(include_str!("../web/designs.json"), &css);
        assert!(!faults.is_empty(), "expected fault when css --ground differs from json");
    }

    #[test]
    fn no_old_colour_tokens_remain_in_web() {
        const OLD: &[&str] =
            &["--bg", "--accent", "--live", "--panel", "--line", "--text", "--dim", "--ok", "--warn", "--pass", "--retry", "--punct", "--blue", "--red", "--term-fg", "--term-sel", "--veil"];
        let is_ident = |c: char| c.is_alphanumeric() || c == '_' || c == '-';
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let mut files = Vec::new();
        collect_files(&root.join("web"), root, true, &mut files);
        let mut hits = Vec::new();
        for (rel, path) in files {
            let Ok(text) = fs::read_to_string(&path) else {
                continue;
            };
            for (n, line) in text.lines().enumerate() {
                for tok in OLD {
                    for (i, _) in line.match_indices(tok) {
                        let before = line[..i].chars().next_back();
                        let after = line[i + tok.len()..].chars().next();
                        if !before.is_some_and(is_ident) && !after.is_some_and(is_ident) {
                            hits.push(format!("{rel}:{}: {tok}", n + 1));
                        }
                    }
                }
            }
        }
        assert!(hits.is_empty(), "old colour tokens still in web/:\n{}", hits.join("\n"));
    }
}
