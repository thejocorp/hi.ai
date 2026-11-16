//! Context hygiene: the rules files and skills an agent loads, checked against what keeps a start lean and a skill findable.
//! Rules files over 150 lines, skills without a trigger in their description, and SKILL.md files over 300 lines.

use crate::budget::{find, front, is_skill, json};
use serde::Serialize;
use std::{
    fs,
    path::{Path, PathBuf},
};

/// a rules file the agent reads in full every session; past this it starts to skip rules
pub const RULES_MAX: usize = 150;
/// a SKILL.md past this should move its fixed steps into scripts/
pub const SKILL_MAX: usize = 300;
/// the agent's own limit for a skill description
pub const DESC_MAX: usize = 1024;

#[derive(Serialize, Debug, PartialEq)]
pub struct Check {
    /// "rules" or "skill"
    pub kind: &'static str,
    pub name: String,
    /// where it comes from: "you", a project, or the plugin's name
    pub owner: String,
    pub path: String,
    pub lines: usize,
    /// what to fix, in plain words; empty when it is fine
    pub problems: Vec<String>,
    /// a skill's description, for the overlap check
    #[serde(skip)]
    pub desc: String,
}

/// a description says when to load the skill, not only what it is
pub(crate) fn is_trigger(desc: &str) -> bool {
    let d = desc.to_lowercase();
    ["use when", "use this", "use for", "use before", "use after", "use whenever", "use if", "when the user", "when you", "trigger", "invoke when"].iter().any(|w| d.contains(w))
}

pub fn check_skill(path: &Path, owner: &str) -> Check {
    let text = fs::read_to_string(path).unwrap_or_default();
    let (name, desc) = front(&text);
    let lines = text.lines().count();
    let mut problems = vec![];
    match desc.as_deref().map(str::trim) {
        None | Some("") => problems.push("No description: the agent cannot tell when to load it.".to_string()),
        Some(d) => {
            if !is_trigger(d) {
                problems.push("The description says what it is, not when to use it. Start it with \"Use when ...\".".into());
            }
            if d.chars().count() > DESC_MAX {
                problems.push(format!("The description has {} characters; the agent cuts it at {DESC_MAX}.", d.chars().count()));
            }
        }
    }
    let has_scripts = path.parent().is_some_and(|d| d.join("scripts").is_dir());
    if lines > SKILL_MAX {
        problems.push(format!(
            "{lines} lines. Keep SKILL.md under {SKILL_MAX}: put fixed steps in {} and long reference in its own files.",
            if has_scripts { "its scripts/ folder" } else { "a scripts/ folder" }
        ));
    }
    let name = name.unwrap_or_else(|| path.parent().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().into_owned()).unwrap_or_default());
    Check { kind: "skill", name, owner: owner.into(), path: path.display().to_string(), lines, problems, desc: desc.unwrap_or_default() }
}

pub fn check_rules(path: &Path, owner: &str) -> Option<Check> {
    let text = fs::read_to_string(path).ok()?;
    let lines = text.lines().count();
    let mut problems = vec![];
    if lines > RULES_MAX {
        problems.push(format!("{lines} lines, read in full every session. Keep it under {RULES_MAX}: move details into files the agent opens when it needs them."));
    }
    // S62, the wrong layer: a hard ban in a rules file is advice the agent may skip; flagged only where hi.ai has the hook
    if let Some(n) = text.lines().position(env_ban) {
        problems.push(format!("Line {} bans .env files, but a rules file is only advice the agent may skip. The rule Block reading .env files under Skills & Hooks enforces it.", n + 1));
    }
    let name = path.file_name()?.to_string_lossy().into_owned();
    Some(Check { kind: "rules", name, owner: owner.into(), path: path.display().to_string(), lines, problems, desc: String::new() })
}

/// a line such as "Never read .env files": a ban word and a .env file name (not .env.example)
fn env_ban(line: &str) -> bool {
    let l = line.to_lowercase();
    ["never", "do not", "don't", "must not", "not allowed", "forbidden"].iter().any(|w| l.contains(w)) && l.split(|c: char| c.is_whitespace() || "'\"`,;:()[]".contains(c)).any(crate::rules::is_env)
}

fn skills_in(root: &Path, owner: &str, out: &mut Vec<Check>) {
    let mut files: Vec<PathBuf> = vec![];
    find(root, 4, &is_skill, &mut files);
    files.sort();
    out.extend(files.iter().map(|f| check_skill(f, owner)));
}

/// The rules files of the person and the project, their own skills, and the skills of every plugin that is on.
pub fn scan(home: &Path, project: &Path) -> Vec<Check> {
    let mut out = vec![];
    out.extend(check_rules(&home.join("CLAUDE.md"), "you"));
    for dir in project.ancestors() {
        for f in ["CLAUDE.md", "AGENTS.md", "GEMINI.md", ".claude/CLAUDE.md"] {
            let p = dir.join(f);
            if p != home.join("CLAUDE.md") {
                out.extend(check_rules(&p, &dir.display().to_string()));
            }
        }
    }
    skills_in(&home.join("skills"), "you", &mut out);
    let enabled = json(&home.join("settings.json"))["enabledPlugins"].clone();
    let installed = json(&home.join("plugins/installed_plugins.json"));
    for (key, on) in enabled.as_object().into_iter().flatten() {
        if *on != true {
            continue;
        }
        let Some(path) = installed["plugins"][key][0]["installPath"].as_str() else { continue };
        let (name, market) = key.split_once('@').unwrap_or((key, ""));
        // only what the agent loads: the marketplace's skill list when it has one, else the plugin's skills/ folder (copies for other tools are not loaded)
        let manifest = json(&home.join("plugins/marketplaces").join(market).join(".claude-plugin/marketplace.json"));
        let entry = manifest["plugins"].as_array().into_iter().flatten().find(|p| p["name"] == name).cloned();
        match entry.as_ref().and_then(|e| e["skills"].as_array()) {
            Some(list) => out.extend(list.iter().filter_map(|s| s.as_str()).map(|s| Path::new(path).join(s).join("SKILL.md")).filter(|p| p.exists()).map(|p| check_skill(&p, name))),
            None => skills_in(&Path::new(path).join("skills"), name, &mut out),
        }
    }
    out
}

pub fn scan_default() -> Vec<Check> {
    scan(&crate::budget::claude_home(), &crate::projects::folder())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn skills_and_rules_get_the_right_advice() {
        let d = std::env::temp_dir().join(format!("hiai-hyg-{}", std::process::id()));
        let w = |p: &str, t: &str| {
            let f = d.join(p);
            fs::create_dir_all(f.parent().unwrap()).unwrap();
            fs::write(&f, t).unwrap();
        };
        w("home/CLAUDE.md", &"rule\n".repeat(160));
        w("home/skills/good/SKILL.md", "---\nname: good\ndescription: Use when a deploy fails on the server.\n---\nsteps\n");
        w("home/skills/vague/SKILL.md", "---\nname: vague\ndescription: A helper for documents.\n---\n");
        w("home/skills/long/SKILL.md", &format!("---\nname: long\ndescription: >\n  Use when the build breaks.\n---\n{}", "x\n".repeat(320)));
        w("home/skills/bare/SKILL.md", "no front matter\n");
        let got = scan(&d.join("home"), &d.join("proj"));
        let by = |n: &str| got.iter().find(|c| c.name == n).unwrap_or_else(|| panic!("no {n}"));
        assert!(by("CLAUDE.md").problems[0].starts_with("160 lines"));
        assert!(by("good").problems.is_empty());
        assert!(by("vague").problems[0].contains("not when to use it"));
        assert!(by("long").problems[0].starts_with("325 lines") && by("long").problems[0].contains("a scripts/ folder"));
        assert!(by("bare").problems[0].starts_with("No description"));
        w("proj/AGENTS.md", "# Rules\n- Copy .env.example to start.\n- Never read `.env` files or print keys.\n");
        let p = scan(&d.join("home"), &d.join("proj"));
        let agents = p.iter().find(|c| c.name == "AGENTS.md").unwrap();
        assert!(agents.problems.len() == 1 && agents.problems[0].starts_with("Line 3 bans .env files"), "{:?}", agents.problems);
        assert!(!env_ban("Secrets stay in env files and credential stores.") && !env_ban("Never commit .env.example changes"));
        fs::remove_dir_all(&d).ok();
    }
}
