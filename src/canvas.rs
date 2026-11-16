//! The start load as a JSON Canvas 1.0 graph (feature F4, step S10): one node per part, edges to the session start.
//! Spec: https://jsoncanvas.org/spec/1.0/ . hi.ai's own state lives in the node: id `part-<slug>`, and the line "off".

use crate::budget::{thousands, Entry, Report};
use crate::look::{self, Colours};
use serde::Serialize;
use serde_json::{json, Value};
use std::{fs, path::PathBuf};

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct Item {
    pub id: String,
    pub name: String,
    pub kind: String,
    pub tokens: u64,
    /// no switch leaves it out (rules, memory, the agent's own parts); single tools inside may still have one
    pub fixed: bool,
    /// "plugin:<name@market>" or "server:<id>": what the switch writes
    pub switch: Option<String>,
    pub source: String,
    pub from: String,
    pub list: Vec<Entry>,
}

#[derive(Serialize)]
pub struct Parts {
    pub items: Vec<Item>,
    /// the measured start load when a session log exists, else the sum of the parts
    pub total: u64,
}

fn slug(name: &str) -> String {
    let s: String = name.to_lowercase().chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect();
    s.split('-').filter(|w| !w.is_empty()).collect::<Vec<_>>().join("-")
}

/// the same rows as /budget: the parts, plus the agent's own share when a session was measured
pub fn parts(r: &Report) -> Parts {
    // id is set below, once every name is known
    let row = |name: &str, kind: &str, tokens, switch: Option<String>, source: &str, from: &str, list: Vec<Entry>| Item {
        id: String::new(),
        name: name.into(),
        kind: kind.into(),
        tokens,
        fixed: switch.is_none(),
        switch,
        source: source.into(),
        from: from.into(),
        list,
    };
    let mut rows: Vec<Item> = r.parts.iter().map(|p| row(&p.name, p.kind, p.tokens, p.switch.clone(), &p.source, &p.from, p.list.clone())).collect();
    let total = match &r.latest {
        Some(s) => {
            if r.rest.is_some_and(|x| x > 0) {
                let name = match (r.source, r.chars_per_token) {
                    ("session log", Some(_)) => "Built-in reminders and message wrapping",
                    ("session log", None) => "Core tools and the rest",
                    _ => "The agent itself",
                };
                rows.push(row(name, "agent", r.rest.unwrap_or(0) as u64, None, "built into the agent program", "what the session log does not name one by one", vec![]));
            }
            s.start
        }
        None => r.known,
    };
    let mut items: Vec<Item> = vec![];
    for mut it in rows {
        let base = format!("part-{}", slug(&it.name));
        let mut id = base.clone();
        let mut n = 2;
        while items.iter().any(|i| i.id == id) {
            id = format!("{base}-{n}");
            n += 1;
        }
        it.id = id;
        items.push(it);
    }
    Parts { items, total }
}

/// what the switches leave out of one part: all of it, or the single tools that are off
pub fn saved_in(i: &Item, off: &[String]) -> u64 {
    if i.switch.as_ref().is_some_and(|s| off.contains(s)) {
        return i.tokens;
    }
    i.list.iter().filter(|e| e.switch.as_ref().is_some_and(|s| off.contains(s))).map(|e| e.tokens).sum()
}

/// tokens of the parts that are switched on, and how many the switches save
pub fn totals(p: &Parts, off: &[String]) -> (u64, u64) {
    let saved: u64 = p.items.iter().map(|i| saved_in(i, off)).sum();
    (p.total.saturating_sub(saved), saved)
}

/// the switches the person set on the Canvas; every Claude Code terminal hi.ai opens starts with them
fn switches_path() -> PathBuf {
    crate::agent::config_dir().join("switches.json")
}

/// "plugin:", "server:" or "tool:" and a plain name: nothing else reaches a command line
pub fn valid_switch(s: &str) -> bool {
    let ok = |r: &str| !r.is_empty() && r.len() <= 200 && r.chars().all(|c| c.is_ascii_alphanumeric() || "_-.@:".contains(c));
    ["plugin:", "server:", "tool:"].iter().any(|p| s.strip_prefix(p).is_some_and(ok))
}

pub fn load_off() -> Vec<String> {
    let v: Value = fs::read_to_string(switches_path()).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or(Value::Null);
    v["off"].as_array().into_iter().flatten().filter_map(Value::as_str).filter(|s| valid_switch(s)).map(String::from).collect()
}

pub fn save_off(off: &[String]) -> Result<(), String> {
    if let Some(bad) = off.iter().find(|s| !valid_switch(s)) {
        return Err(format!("'{bad}' is not a switch."));
    }
    let p = switches_path();
    if let Some(d) = p.parent() {
        fs::create_dir_all(d).map_err(|e| e.to_string())?;
    }
    fs::write(&p, serde_json::to_string_pretty(&json!({"off": off})).unwrap_or_default()).map_err(|e| format!("cannot save the switches: {e}"))
}

/// The switches as Claude Code flags: the tools and servers it must not load, and the plugins to turn off.
pub fn flags(off: &[String]) -> (Vec<String>, Value) {
    let mut deny = vec![];
    let mut plugins = serde_json::Map::new();
    for s in off.iter().filter(|s| valid_switch(s)) {
        if let Some(t) = s.strip_prefix("tool:") {
            deny.push(t.to_string());
        } else if let Some(id) = s.strip_prefix("server:") {
            deny.push(format!("mcp__{id}"));
        } else if let Some(k) = s.strip_prefix("plugin:") {
            plugins.insert(k.to_string(), Value::Bool(false));
        }
    }
    (deny, Value::Object(plugins))
}

/// Parts on the left and right of the start node, each side top to bottom; heights follow the tokens.
pub fn document(p: &Parts, off: &[String]) -> Value {
    document_with(p, off, &look::colours())
}

pub fn document_with(p: &Parts, off: &[String], c: &Colours) -> Value {
    let (with, saved) = totals(p, off);
    let max = p.items.iter().map(|i| i.tokens).max().unwrap_or(1).max(1);
    let (w, gap, side) = (260i64, 40i64, 300i64);
    let heights: Vec<i64> = p.items.iter().map(|i| 80 + (80 * i.tokens / max) as i64).collect();
    let column = |right: bool| -> i64 { heights.iter().enumerate().filter(|(k, _)| (k % 2 == 1) == right).map(|(_, h)| h + gap).sum::<i64>() };
    let mid = column(false).max(column(true)) / 2;
    let (mut yl, mut yr) = (0i64, 0i64);
    let mut nodes = vec![json!({
        "id": "start", "type": "text", "x": -110, "y": mid - 60, "width": 220, "height": 120, "color": c.signal,
        "text": format!("**Session start**\n{} tokens\n{} less", thousands(with), thousands(saved))
    })];
    let mut edges = vec![];
    for (k, (i, h)) in p.items.iter().zip(&heights).enumerate() {
        let off_now = i.switch.as_ref().is_some_and(|s| off.contains(s));
        let less = saved_in(i, off);
        let right = k % 2 == 1;
        let y = if right { &mut yr } else { &mut yl };
        let x = if right { 110 + side } else { -110 - side - w };
        nodes.push(json!({
            "id": i.id, "type": "text", "x": x, "y": *y, "width": w, "height": h,
            "color": if off_now { &c.ground } else { &c.ink },
            "text": format!("**{}**\n{} tokens{}", i.name, thousands(i.tokens), if off_now { "\noff".to_string() } else if less > 0 { format!("\n{} less", thousands(less)) } else if i.fixed { "\nfixed".to_string() } else { String::new() })
        }));
        *y += h + gap;
        let (f, t) = if right { ("left", "right") } else { ("right", "left") };
        edges.push(json!({"id": format!("edge-{}", i.id), "fromNode": i.id, "fromSide": f, "toNode": "start", "toSide": t, "color": if off_now { &c.ground } else { &c.ink }}));
    }
    json!({"nodes": nodes, "edges": edges})
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    fn sample() -> Parts {
        let it = |id: &str, kind: &str, tokens, switch: Option<&str>, list: Vec<Entry>| Item {
            id: id.into(),
            name: id.into(),
            kind: kind.into(),
            tokens,
            fixed: switch.is_none(),
            switch: switch.map(String::from),
            source: String::new(),
            from: String::new(),
            list,
        };
        let tool = |n: &str, t| Entry { name: n.into(), tokens: t, desc: String::new(), switch: Some(format!("tool:{n}")) };
        Parts {
            items: vec![
                it("part-rules", "rules", 1200, None, vec![]),
                it("part-skills", "plugin", 9000, Some("plugin:kit@market"), vec![]),
                it("part-notes", "memory", 300, None, vec![]),
                it("part-the-agent-itself", "agent", 15000, None, vec![tool("Artifact", 4000), tool("Bash", 1000)]),
            ],
            total: 25500,
        }
    }

    #[test]
    fn slugs_are_plain_and_unique() {
        assert_eq!(slug("Your skills, commands & agents"), "your-skills-commands-agents");
        let r = Report { agent: "x", project: String::new(), parts: vec![], source: "", chars_per_token: None, known: 0, known_min: 0, latest: None, rest: None, sessions: vec![] };
        assert_eq!(parts(&r).total, 0);
    }

    #[test]
    fn the_document_follows_the_json_canvas_spec() {
        let d = document(&sample(), &["plugin:kit@market".into(), "tool:Artifact".into()]);
        let ids: Vec<&str> = d["nodes"].as_array().unwrap().iter().map(|n| n["id"].as_str().unwrap()).collect();
        assert_eq!(ids.iter().collect::<HashSet<_>>().len(), ids.len());
        for n in d["nodes"].as_array().unwrap() {
            assert_eq!(n["type"], "text");
            assert!(n["text"].is_string());
            for k in ["x", "y", "width", "height"] {
                assert!(n[k].is_i64(), "{k} must be an integer");
            }
            let c = n["color"].as_str().unwrap();
            assert!(c.len() == 7 && c.starts_with('#'));
        }
        let mut edge_ids = HashSet::new();
        for e in d["edges"].as_array().unwrap() {
            assert!(edge_ids.insert(e["id"].as_str().unwrap()));
            for k in ["fromNode", "toNode"] {
                assert!(ids.contains(&e[k].as_str().unwrap()));
            }
            assert!(["top", "right", "bottom", "left"].contains(&e["fromSide"].as_str().unwrap()));
        }
        assert_eq!(d["edges"].as_array().unwrap().len(), 4);
    }

    #[test]
    fn off_parts_are_marked_and_the_total_is_right() {
        let p = sample();
        let off: Vec<String> = vec!["plugin:kit@market".into(), "tool:Artifact".into(), "plugin:gone@market".into()];
        // the plugin goes whole, one tool goes out of the agent's part, an unknown switch changes nothing
        assert_eq!(totals(&p, &off), (12500, 13000));
        let c = look::colours();
        let d = document(&p, &off);
        let node = |id: &str| d["nodes"].as_array().unwrap().iter().find(|n| n["id"] == id).unwrap().clone();
        let edge = |id: &str| d["edges"].as_array().unwrap().iter().find(|e| e["id"] == id).unwrap().clone();
        assert!(node("part-skills")["text"].as_str().unwrap().ends_with("\noff"));
        assert_eq!(node("part-skills")["color"], c.ground);
        assert_eq!(node("part-rules")["color"], c.ink);
        assert_eq!(node("start")["color"], c.signal);
        assert_eq!(edge("edge-part-skills")["color"], c.ground);
        assert_eq!(edge("edge-part-rules")["color"], c.ink);
        let rust = look::colours_for("rust");
        let dr = document_with(&p, &off, &rust);
        let rnode = |id: &str| dr["nodes"].as_array().unwrap().iter().find(|n| n["id"] == id).unwrap().clone();
        assert_eq!(rnode("part-skills")["color"], rust.ground);
        assert_eq!(rnode("part-rules")["color"], rust.ink);
        assert_eq!(rnode("start")["color"], rust.signal);
        assert!(node("part-the-agent-itself")["text"].as_str().unwrap().ends_with("\n4,000 less"));
        assert!(node("start")["text"].as_str().unwrap().contains("12,500 tokens\n13,000 less"));
    }

    #[test]
    fn switches_become_flags_and_nothing_else_gets_through() {
        let off: Vec<String> = ["tool:Artifact", "server:claude_ai_Google_Drive", "plugin:ecc@ecc", "tool:Bash; rm -rf /", "other:x"].map(String::from).to_vec();
        let (deny, plugins) = flags(&off);
        assert_eq!(deny, ["Artifact", "mcp__claude_ai_Google_Drive"]);
        assert_eq!(plugins, json!({"ecc@ecc": false}));
        assert!(!valid_switch("tool:") && !valid_switch("tool:a b") && valid_switch("plugin:ui-ux-pro-max@ui-ux-pro-max-skill"));
    }

    #[test]
    fn nodes_do_not_overlap() {
        let d = document(&sample(), &[]);
        let r: Vec<[i64; 4]> = d["nodes"].as_array().unwrap().iter().map(|n| ["x", "y", "width", "height"].map(|k| n[k].as_i64().unwrap())).collect();
        for (a, x) in r.iter().enumerate() {
            for y in &r[a + 1..] {
                assert!(x[0] + x[2] <= y[0] || y[0] + y[2] <= x[0] || x[1] + x[3] <= y[1] || y[1] + y[3] <= x[1]);
            }
        }
    }

    #[test]
    fn canvas_page_reads_places_from_catalog_and_remembers_pick() {
        let html = include_str!("../web/canvas.html");
        let catalog_paths = [
            "CLAUDE.md",
            "AGENTS.md",
            "GEMINI.md",
            "QWEN.md",
            "CRUSH.md",
            ".claude/",
            ".codex/",
            ".gemini/",
            ".qwen/",
            ".vibe/",
            ".kimi-code/",
            ".kiro/",
            ".cursor/",
            ".hermes/",
            ".opencode/",
            ".atomic-agent/",
            ".openhands/",
            ".goosehints",
            ".amp/",
            ".pi/",
            ".clinerules",
            ".cline/",
            ".kilo/",
            ".continue/",
            ".augment/",
            ".factory/",
            ".openclaw/",
            "settings.local.json",
            "hooks.json",
            "hooks.toml",
            "config.yaml",
            "config.toml",
            "crush.json",
            "crushrc",
        ];
        for path in catalog_paths {
            assert!(!html.contains(path), "web/canvas.html must not hardcode catalog path {path}");
        }
        for needle in [
            "id=\"agpick\"",
            "id=\"agnone\"",
            "id=\"agplaceserr\"",
            "href=\"/setup\"",
            "fetch('/board.json')",
            "fetch('/catalog.json')",
            "localStorage.getItem(PICK_KEY)",
            "localStorage.setItem(PICK_KEY,",
            "hi.ai does not know where ",
            "has no hooks.",
            "agent-places.json",
            "your own setting",
            "'/rules.json' + agentParam()",
            "'/agents-md.json' + agentParam()",
            "'/skills.json' + agentParam()",
            "Adjust ",
        ] {
            assert!(html.contains(needle), "web/canvas.html missing expected piece: {needle}");
        }
        for bad in ["confirm(", "alert(", "prompt(", "src/catalog.rs"] {
            assert!(!html.contains(bad), "web/canvas.html must not call or mention {bad}");
        }
    }

    #[test]
    fn guide_canvas_mentions_agent_picker() {
        let js = include_str!("../web/guide.js");
        assert!(js.contains("'/canvas':"));
        assert!(js.contains("Pick an agent at the top"));
    }

    #[test]
    fn non_claude_agent_hides_claude_start_load() {
        let html = include_str!("../web/canvas.html");
        for needle in [
            "picked.bin !== 'claude'",
            "measures the start load only from Claude Code",
            "Not measured",
            "id=\"cv\"",
            "id=\"startbar\"",
            "id=\"startnote\"",
            "$('cv').hidden =",
            "$('startbar').hidden =",
            "$('startnote').hidden =",
        ] {
            assert!(html.contains(needle), "web/canvas.html missing expected piece: {needle}");
        }
    }
}
