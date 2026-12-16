//! What loads into an agent session before you type anything (feature F2, step S6).
//! The total is measured: in a Claude Code session log the first model call carries the real input
//! token count. The parts are estimates from the files that go into the start prompt; what is left
//! over is the agent itself (its own system prompt and tool definitions) plus hook output.

use serde::Serialize;
use serde_json::Value;
use std::{
    collections::{BTreeMap, HashMap},
    fs,
    io::{BufRead, BufReader},
    path::{Path, PathBuf},
};

/// shortcut: about 4 characters per token for English text; switch to a real tokenizer when the vendor publishes one.
/// 75170 as "75,170"
pub fn thousands(n: u64) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

pub fn estimate(text: &str) -> u64 {
    (text.chars().count() as u64).div_ceil(4)
}

#[derive(Serialize, Clone, Debug)]
pub struct Part {
    pub name: String,
    /// rules, memory, skills, plugin or servers
    pub kind: &'static str,
    /// the most this part can cost (skills listed with their descriptions)
    pub tokens: u64,
    /// the least it can cost: a long skill list is cut to names only, so skills cost between `min` and `tokens`
    pub min: u64,
    pub items: usize,
    pub from: String,
    /// [skills listed, of them by name only]: the agent drops the description when the list is long; None when not known
    pub skills: Option<[usize; 2]>,
    /// what is inside: each skill, tool, helper, file or hook with its own share, biggest first
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub list: Vec<Entry>,
    /// the switch that leaves the whole part out of a session hi.ai starts: "plugin:<name@market>" or "server:<id>"
    pub switch: Option<String>,
    /// where it comes from: a repo, a folder, a file, a command
    pub source: String,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct Entry {
    pub name: String,
    pub tokens: u64,
    /// its own words: a tool's description, a skill's one line
    pub desc: String,
    /// "tool:<name>" when this one item can be left out
    pub switch: Option<String>,
}

#[derive(Serialize, Clone, Debug)]
pub struct Session {
    pub id: String,
    pub project: String,
    pub when: String,
    /// real input tokens of the first model call
    pub start: u64,
    /// estimate of the first message the person typed (it is inside `start`)
    pub first_message: u64,
    #[serde(skip)]
    pub path: PathBuf,
}

#[derive(Serialize, Debug)]
pub struct Report {
    pub agent: &'static str,
    pub project: String,
    pub parts: Vec<Part>,
    /// "session log" when the parts were read from what the agent really sent, "your files" when estimated
    pub source: &'static str,
    /// the session's measured characters per token, when the log keeps the whole first request
    pub chars_per_token: Option<f64>,
    pub known: u64,
    pub known_min: u64,
    pub latest: Option<Session>,
    /// start minus first message minus the known parts: the agent itself
    pub rest: Option<i64>,
    pub sessions: Vec<Session>,
}

/// Claude Code names a project folder after its path: every character that is not a letter or digit becomes '-'.
pub fn slug(project: &Path) -> String {
    project.to_string_lossy().chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect()
}

/// name and description from a Markdown file's front matter (inline values and folded `>` or `|` blocks)
pub fn front(text: &str) -> (Option<String>, Option<String>) {
    let mut lines = text.lines();
    if lines.next().map(str::trim) != Some("---") {
        return (None, None);
    }
    let body: Vec<&str> = lines.take_while(|l| l.trim() != "---").collect();
    let (mut name, mut desc) = (None, None);
    let mut i = 0;
    while i < body.len() {
        let line = body[i];
        if let Some((k, v)) = line.split_once(':') {
            let (k, v) = (k.trim(), v.trim());
            if !line.starts_with([' ', '\t']) && (k == "name" || k == "description") {
                let mut val = v.to_string();
                if matches!(v, "" | ">" | "|" | ">-" | "|-" | ">+" | "|+") {
                    let mut folded = vec![];
                    while i + 1 < body.len() && body[i + 1].starts_with([' ', '\t']) {
                        i += 1;
                        folded.push(body[i].trim());
                    }
                    val = folded.join(" ");
                }
                let val = val.trim_matches(['"', '\'']).to_string();
                if k == "name" {
                    name = Some(val)
                } else {
                    desc = Some(val)
                }
            }
        }
        i += 1;
    }
    (name, desc)
}

pub(crate) fn find(dir: &Path, depth: usize, keep: &dyn Fn(&Path) -> bool, out: &mut Vec<PathBuf>) {
    let Ok(rd) = fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let p = e.path();
        if p.is_dir() {
            if depth > 0 {
                find(&p, depth - 1, keep, out)
            }
        } else if keep(&p) {
            out.push(p)
        }
    }
}

/// what skills, commands or agents cost in the start prompt: one "- name: description" line each,
/// or "- name" only once the agent cuts a long list short. Returns (with descriptions, names only).
fn listing(files: &[PathBuf], name_of: fn(&Path) -> String) -> (u64, u64) {
    files.iter().fold((0, 0), |(full, names), p| {
        let (n, d) = front(&fs::read_to_string(p).unwrap_or_default());
        let n = n.unwrap_or_else(|| name_of(p));
        (full + estimate(&format!("- {n}: {}", d.unwrap_or_default())), names + estimate(&format!("- {n}")))
    })
}

fn stem(p: &Path) -> String {
    p.file_stem().unwrap_or_default().to_string_lossy().into_owned()
}

fn parent_name(p: &Path) -> String {
    p.parent().map(stem).unwrap_or_default()
}

fn is_md(p: &Path) -> bool {
    p.extension().is_some_and(|e| e == "md")
}

pub(crate) fn is_skill(p: &Path) -> bool {
    p.file_name().is_some_and(|n| n == "SKILL.md")
}

/// skills, commands and agents under one root, as (tokens, names only, items). `only` is the skill list from a
/// marketplace manifest: several plugins can share one checkout and each one loads only its own skills.
fn kit(root: &Path, only: Option<&Vec<Value>>) -> (u64, u64, usize) {
    let (mut skills, mut commands, mut agents) = (vec![], vec![], vec![]);
    match only {
        Some(list) => skills.extend(list.iter().filter_map(Value::as_str).map(|s| root.join(s).join("SKILL.md")).filter(|p| p.exists())),
        None => find(&root.join("skills"), 4, &is_skill, &mut skills),
    }
    find(&root.join("commands"), 2, &is_md, &mut commands);
    find(&root.join("agents"), 1, &is_md, &mut agents);
    let [a, b, c] = [listing(&skills, parent_name), listing(&commands, stem), listing(&agents, stem)];
    (a.0 + b.0 + c.0, a.1 + b.1 + c.1, skills.len() + commands.len() + agents.len())
}

pub(crate) fn home_dir() -> PathBuf {
    // Windows has no HOME; USERPROFILE is its home folder
    PathBuf::from(std::env::var("HOME").or_else(|_| std::env::var("USERPROFILE")).unwrap_or_default())
}

/// a rules file and the files it pulls in with "@path" lines (one level)
fn rules(path: &Path) -> Option<u64> {
    let text = fs::read_to_string(path).ok()?;
    let base = path.parent()?;
    let mut tokens = estimate(&text);
    for line in text.lines() {
        if let Some(target) = line.trim().strip_prefix('@').and_then(|r| r.split_whitespace().next()) {
            let p = match target.strip_prefix("~/") {
                Some(r) => home_dir().join(r),
                None => base.join(target),
            };
            tokens += fs::read_to_string(p).map(|t| estimate(&t)).unwrap_or(0);
        }
    }
    Some(tokens)
}

pub(crate) fn json(path: &Path) -> Value {
    fs::read_to_string(path).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or(Value::Null)
}

fn server_names(v: &Value) -> Vec<String> {
    v.as_object().map(|o| o.keys().cloned().collect()).unwrap_or_default()
}

/// when the session began, its real start load, and an estimate of the first typed message
fn first_call(path: &Path) -> Option<(String, u64, u64)> {
    let file = fs::File::open(path).ok()?;
    let (mut when, mut typed) = (None, 0);
    for line in BufReader::new(file).lines().map_while(Result::ok).take(400) {
        let Ok(d) = serde_json::from_str::<Value>(&line) else { continue };
        if when.is_none() {
            when = d["timestamp"].as_str().map(String::from)
        }
        let msg = &d["message"];
        if d["type"] == "user" && typed == 0 && d["isMeta"] != true {
            // a typed slash command is logged first as its own frame; the message is the text after it
            let typed_text = |t: &&str| !t.starts_with("<command-") && !t.starts_with("<local-command") && !t.starts_with("<system-reminder");
            typed = match &msg["content"] {
                Value::String(s) => Some(s.as_str()).filter(typed_text).map_or(0, estimate),
                Value::Array(a) => a.iter().filter_map(|c| c["text"].as_str()).filter(typed_text).map(estimate).sum(),
                _ => 0,
            };
        }
        if d["type"] == "assistant" {
            let u = &msg["usage"];
            let start: u64 = ["input_tokens", "cache_creation_input_tokens", "cache_read_input_tokens"].iter().filter_map(|k| u[*k].as_u64()).sum();
            if start > 0 {
                return Some((when.unwrap_or_default(), start, typed));
            }
        }
    }
    None
}

pub(crate) fn sessions(home: &Path) -> Vec<Session> {
    let mut out = vec![];
    let Ok(dirs) = fs::read_dir(home.join("projects")) else { return out };
    for dir in dirs.flatten() {
        let project = dir.file_name().to_string_lossy().into_owned();
        let Ok(files) = fs::read_dir(dir.path()) else { continue };
        for f in files.flatten() {
            let p = f.path();
            if p.extension().is_some_and(|e| e == "jsonl") {
                if let Some((when, start, first_message)) = first_call(&p) {
                    let id = stem(&p).chars().take(8).collect();
                    out.push(Session { id, project: project.clone(), when, start, first_message, path: p });
                }
            }
        }
    }
    out.sort_by(|a, b| b.when.cmp(&a.when));
    out
}

const AGENT: &str = "The agent's own instructions and built in parts";
const OWN: &str = "Your skills, commands and agents";
const CORE: &str = "Core tools";

/// characters of a stored message: text as written, any other block as the JSON the agent sent
fn sent_chars(content: &Value) -> usize {
    match content {
        Value::String(s) => s.chars().count(),
        Value::Array(a) => a.iter().map(|b| b["text"].as_str().map_or_else(|| b.to_string().chars().count(), |t| t.chars().count())).sum(),
        _ => 0,
    }
}

/// names of the person's own skills, commands and agents
fn own_names(home: &Path) -> Vec<String> {
    let (mut skills, mut other) = (vec![], vec![]);
    find(&home.join("skills"), 4, &is_skill, &mut skills);
    find(&home.join("commands"), 2, &is_md, &mut other);
    find(&home.join("agents"), 1, &is_md, &mut other);
    let named = |p: &PathBuf, fallback: fn(&Path) -> String| front(&fs::read_to_string(p).unwrap_or_default()).0.unwrap_or_else(|| fallback(p));
    skills.iter().map(|p| named(p, parent_name)).chain(other.iter().map(|p| named(p, stem))).collect()
}

/// where a listed skill, helper, tool or tool server note comes from, as (group, kind)
fn owner(name: &str, own: &[String], built_in: &[String]) -> (String, &'static str) {
    let server = |s: &str| (format!("Tool server {}", s.replace(|c: char| !c.is_ascii_alphanumeric(), "_")), "server");
    if let Some(rest) = name.strip_prefix("mcp__plugin_") {
        // shortcut: a plugin name is read up to its first '_'; plugin names with '_' get cut there
        return (rest.split('_').next().unwrap_or(rest).to_string(), "plugin");
    }
    if let Some(rest) = name.strip_prefix("mcp__") {
        return server(rest.split("__").next().unwrap_or(rest));
    }
    if let Some(rest) = name.strip_prefix("plugin:") {
        return (rest.split(':').next().unwrap_or(rest).to_string(), "plugin");
    }
    if let Some((plugin, _)) = name.split_once(':') {
        return (plugin.to_string(), "plugin");
    }
    if built_in.iter().any(|b| b == name) || !own.iter().any(|o| o == name) {
        return (AGENT.into(), "agent");
    }
    (OWN.into(), "skills")
}

/// the first sentence of a description, on one line, at most 240 characters
fn first_sentence(s: &str) -> String {
    let one = s.split_whitespace().collect::<Vec<_>>().join(" ");
    let cut = one.find(". ").map_or(one.as_str(), |i| &one[..=i]);
    cut.chars().take(240).collect()
}

/// a listing split into its "- name: text" entries; lines that do not start an entry belong to the one before
fn entries(text: &str) -> Vec<String> {
    let mut out: Vec<String> = vec![];
    for l in text.lines() {
        match out.last_mut() {
            Some(last) if !l.starts_with("- ") => {
                last.push('\n');
                last.push_str(l)
            }
            _ => out.push(l.to_string()),
        }
    }
    out
}

/// The start prompt as the session log stored it: every piece the agent sent before its first answer, grouped
/// by where it comes from. The core tool definitions are not stored; they stay in what is left over.
/// None when the log holds no skill list (older agent versions): then the parts are estimated from the files.
/// The parts of a session's start, and its measured characters per token when the log keeps the whole first request.
fn from_log(path: &Path, own: &[String]) -> Option<(Vec<Part>, Option<f64>)> {
    let file = fs::File::open(path).ok()?;
    // group -> (kind, characters, [skills, helpers, tools, hooks, skills by name only], from, item -> (characters, words, is a tool))
    type Items = BTreeMap<String, (usize, String, bool)>;
    let mut groups: BTreeMap<String, (&'static str, usize, [usize; 5], String, Items)> = BTreeMap::new();
    let mut put = |(group, kind): (String, &'static str), item: (&str, &str), text: &str, slot: Option<usize>, from: &str| {
        let g = groups.entry(group).or_insert((kind, 0, [0; 5], from.to_string(), BTreeMap::new()));
        let n = text.chars().count();
        g.1 += n;
        if let Some(i) = slot {
            g.2[i] += 1
        }
        if !item.0.is_empty() {
            let e = g.4.entry(item.0.to_string()).or_insert((0, String::new(), slot == Some(2)));
            e.0 += n;
            if e.1.is_empty() {
                e.1 = first_sentence(item.1);
            }
        }
    };
    let strs = |v: &Value| v.as_array().into_iter().flatten().filter_map(Value::as_str).map(String::from).collect::<Vec<_>>();
    let (mut listed, mut snapshot, mut start) = (false, false, 0u64);
    // newer agent versions store the first request itself: its shape (system prompt, tools) and its messages
    let (mut shapes, mut blobs, mut request) = (HashMap::<String, Value>::new(), HashMap::<String, usize>::new(), Value::Null);
    for line in BufReader::new(file).lines().map_while(Result::ok).take(400) {
        let Ok(d) = serde_json::from_str::<Value>(&line) else { continue };
        let key = |k: &str| d[k].as_str().unwrap_or_default().to_string();
        match d["type"].as_str().unwrap_or("") {
            "assistant" => {
                let u = &d["message"]["usage"];
                start = ["input_tokens", "cache_creation_input_tokens", "cache_read_input_tokens"].iter().filter_map(|k| u[*k].as_u64()).sum();
                break;
            }
            "api-request-shape" => {
                shapes.insert(key("shapeHash"), d["shape"].clone());
            }
            "api-request-blob" => {
                blobs.insert(key("hash"), sent_chars(&d["message"]["content"]));
            }
            "api-request" if request.is_null() => request = d.clone(),
            _ => {}
        }
        let a = &d["attachment"];
        let agent = || (AGENT.to_string(), "agent");
        match a["type"].as_str().unwrap_or("") {
            "prompt_snapshot" => {
                snapshot = true;
                strs(&a["systemPrompt"]).iter().for_each(|s| put(agent(), ("system prompt", "The agent's own instructions: how it works, its rules and its tone."), s, None, ""))
            }
            "instructions" => {
                for f in a["files"].as_array().into_iter().flatten() {
                    let p = f["path"].as_str().unwrap_or("");
                    let (group, kind) = match (p.ends_with("/memory/MEMORY.md"), f["type"] == "User") {
                        (true, _) => ("Memory index", "memory"),
                        (_, true) => ("Your rules", "rules"),
                        _ => ("Project rules", "rules"),
                    };
                    put((group.into(), kind), (p, ""), f["content"].as_str().unwrap_or(""), None, p);
                }
            }
            "skill_listing" => {
                listed = true;
                for e in entries(a["content"].as_str().unwrap_or("")) {
                    let first = e.lines().next().unwrap_or("");
                    let name = first.trim_start_matches("- ").split(": ").next().unwrap_or("").trim().to_string();
                    let words = first.split_once(": ").map_or("", |x| x.1);
                    put(owner(&name, own, &[]), (&name, words), &e, Some(0), "");
                    if !first.contains(": ") {
                        put(owner(&name, own, &[]), ("", ""), "", Some(4), "");
                    }
                }
            }
            "agent_listing_delta" => {
                let built_in = strs(&a["builtInTypes"]);
                for (name, text) in strs(&a["addedTypes"]).iter().zip(strs(&a["addedLines"])) {
                    put(owner(name, own, &built_in), (name, text.split_once(": ").map_or("", |x| x.1)), &text, Some(1), "");
                }
            }
            "deferred_tools_delta" => {
                let pairs = strs(&a["addedNames"]).into_iter().zip(strs(&a["addedLines"]));
                for (name, text) in pairs.chain(strs(&a["surfacedNames"]).into_iter().zip(strs(&a["surfacedDefinitions"]))) {
                    put(owner(&name, &[], &[]), (&name, "Listed by name only; its full definition loads when the agent looks it up."), &text, Some(2), "");
                }
            }
            "mcp_instructions_delta" => {
                for (name, text) in strs(&a["addedNames"]).iter().zip(strs(&a["addedBlocks"])) {
                    // a plugin's server note is named "plugin:<plugin>:<server>", a plain server's note by the server
                    let key = if name.starts_with("plugin:") { name.clone() } else { format!("mcp__{name}") };
                    put(owner(&key, &[], &[]), (&format!("notes of {name}"), "Instructions the tool server sends with every session."), &text, None, "");
                }
            }
            "hook_success" | "hook_additional_context" => {
                let text = a["content"].as_str().map(String::from).unwrap_or_else(|| strs(&a["content"]).concat());
                if !text.is_empty() {
                    let hook = a["hookName"].as_str().unwrap_or("a start hook");
                    put(("Start hooks".into(), "hooks"), (hook, &text), &text, Some(3), "what start hooks added");
                }
            }
            _ => {}
        }
    }
    if !listed {
        return None;
    }
    // a fresh first request (no base) is complete: its characters against its measured tokens give the real rate
    let (mut rate, mut core) = (None, vec![]);
    if let (Some(shape), true) = (shapes.get(request["shapeHash"].as_str().unwrap_or_default()), request["base"].is_null()) {
        let system: Vec<String> = shape["system"].as_array().into_iter().flatten().filter_map(|b| b["text"].as_str()).map(String::from).collect();
        if !snapshot {
            system.iter().for_each(|s| put((AGENT.to_string(), "agent"), ("system prompt", "The agent's own instructions: how it works, its rules and its tone."), s, None, ""));
        }
        let mut chars = system.iter().map(|s| s.chars().count()).sum::<usize>();
        for t in shape["tools"].as_array().into_iter().flatten().filter(|t| t["defer_loading"] != true) {
            let name = t["name"].as_str().unwrap_or_default();
            let text = t.to_string();
            chars += text.chars().count();
            if !name.starts_with("mcp__") {
                core.push((text.chars().count(), name.to_string()));
            }
            let group = if name.starts_with("mcp__") { owner(name, &[], &[]) } else { (CORE.to_string(), "agent") };
            put(group, (name, t["description"].as_str().unwrap_or_default()), &text, Some(2), "");
        }
        let messages: usize = request["tail"].as_array().into_iter().flatten().filter_map(|h| blobs.get(h.as_str()?)).sum();
        if start > 0 && messages > 0 {
            rate = Some(start as f64 / (chars + messages) as f64);
        }
    }
    let words = ["skill", "helper", "tool", "hook"];
    let mut parts: Vec<Part> = groups
        .into_iter()
        .map(|(name, (kind, chars, counts, from, items))| {
            // shortcut: one rate for all text; tool definitions may pack more characters per token than prose
            let cost = |c: usize| rate.map_or((c as u64).div_ceil(4), |r| crate::round_to_u64(c as f64 * r));
            let tokens = cost(chars);
            let mut list: Vec<Entry> = items
                .into_iter()
                .map(|(n, (c, desc, tool))| {
                    let switch = (tool && !n.starts_with("mcp__")).then(|| format!("tool:{n}"));
                    Entry { tokens: cost(c), name: n, desc, switch }
                })
                .collect();
            list.sort_by(|a, b| b.tokens.cmp(&a.tokens).then_with(|| a.name.cmp(&b.name)));
            // a server's own tools leave together, by its prefix
            let switch = (kind == "server").then(|| format!("server:{}", name.trim_start_matches("Tool server ")));
            let mut what: Vec<String> = counts.iter().zip(words).filter(|(n, _)| **n > 0).map(|(n, w)| format!("{n} {w}{}", if *n == 1 { "" } else { "s" })).collect();
            if counts[4] > 0 {
                what[0] += &format!(" ({} by name only)", counts[4]);
            }
            let from = if from.is_empty() { what.join(", ") } else { from };
            let name = if kind == "server" { name.replace('_', " ") } else { name };
            let skills = (counts[0] > 0).then_some([counts[0], counts[4]]);
            Part { name, kind, tokens, min: tokens, items: counts[..4].iter().sum::<usize>().max(1), from, skills, list, switch, source: String::new() }
        })
        .collect();
    if let (Some(r), Some(p)) = (rate, parts.iter_mut().find(|p| p.name == CORE)) {
        core.sort_unstable_by(|a, b| b.cmp(a));
        let top: Vec<String> = core.iter().take(3).map(|(n, name)| format!("{name} {}", thousands(crate::round_to_u64(*n as f64 * r)))).collect();
        p.from = format!("{}; the biggest: {}", p.from, top.join(", "));
    }
    Some((parts, rate.map(|r| (100.0 / r).round() / 100.0)))
}

/// The start load of a Claude Code setup: `home` is its config folder (~/.claude), `project` the folder a session starts in.
pub fn scan(home: &Path, project: &Path) -> Report {
    let mut parts = vec![];
    let mut add = |name: String, kind, (tokens, min): (u64, u64), items, from: String| {
        if tokens > 0 || kind == "servers" {
            parts.push(Part { name, kind, tokens, min, items, from, skills: None, list: vec![], switch: None, source: String::new() })
        }
    };
    let user_rules = home.join("CLAUDE.md");
    if let Some(t) = rules(&user_rules) {
        add("Your rules".into(), "rules", (t, t), 1, user_rules.display().to_string());
    }
    let mut seen = vec![user_rules];
    for dir in project.ancestors() {
        for f in [dir.join("CLAUDE.md"), dir.join("CLAUDE.local.md"), dir.join(".claude/CLAUDE.md")] {
            if !seen.contains(&f) {
                if let Some(t) = rules(&f) {
                    add("Project rules".into(), "rules", (t, t), 1, f.display().to_string());
                }
                seen.push(f);
            }
        }
    }
    let memory = home.join("projects").join(slug(project)).join("memory/MEMORY.md");
    if let Ok(t) = fs::read_to_string(&memory) {
        add("Memory index".into(), "memory", (estimate(&t), estimate(&t)), t.lines().count(), memory.display().to_string());
    }
    let (t, m, n) = kit(home, None);
    add("Your skills, commands and agents".into(), "skills", (t, m), n, home.display().to_string());

    let enabled = json(&home.join("settings.json"))["enabledPlugins"].clone();
    let installed = json(&home.join("plugins/installed_plugins.json"));
    // the agent keeps .claude.json next to its default folder, and inside a custom one
    let user_cfg = json(&if home == home_dir().join(".claude") { home_dir().join(".claude.json") } else { home.join(".claude.json") });
    let mut servers = server_names(&user_cfg["mcpServers"]);
    servers.extend(server_names(&user_cfg["projects"][project.to_string_lossy().as_ref()]["mcpServers"]));
    for (key, on) in enabled.as_object().into_iter().flatten() {
        let Some(path) = (on == true).then(|| installed["plugins"][key][0]["installPath"].as_str()).flatten() else {
            continue;
        };
        let root = PathBuf::from(path);
        let (name, market) = key.split_once('@').unwrap_or((key, ""));
        let name = name.to_string();
        // shortcut: only the manifest's "skills" list is honoured; commands and agents lists are not read yet
        let manifest = json(&home.join("plugins/marketplaces").join(market).join(".claude-plugin/marketplace.json"));
        let entry = manifest["plugins"].as_array().into_iter().flatten().find(|p| p["name"] == name.as_str());
        let (t, m, n) = kit(&root, entry.and_then(|e| e["skills"].as_array()));
        add(name.clone(), "plugin", (t, m), n, path.to_string());
        let mcp = json(&root.join(".mcp.json"));
        let list = if mcp["mcpServers"].is_object() { &mcp["mcpServers"] } else { &mcp };
        servers.extend(server_names(list).into_iter().map(|s| format!("{s} ({name})")));
    }
    add("Tool servers (size known only once they start)".into(), "servers", (0, 0), servers.len(), servers.join(", "));

    let mut sessions = sessions(home);
    let latest = sessions.iter().find(|s| s.project == slug(project)).cloned();
    let mut chars_per_token = None;
    let source = match latest.as_ref().and_then(|s| from_log(&s.path, &own_names(home))) {
        Some((logged, rate)) => {
            (parts, chars_per_token) = (logged, rate);
            "session log"
        }
        None => "your files",
    };
    annotate(&mut parts, home, &user_cfg);
    parts.sort_by_key(|p| std::cmp::Reverse(p.tokens));
    let known: u64 = parts.iter().map(|p| p.tokens).sum();
    let known_min: u64 = parts.iter().map(|p| p.min).sum();
    let rest = latest.as_ref().and_then(|s| i64::try_from(i128::from(s.start) - i128::from(s.first_message) - i128::from(known)).ok());
    sessions.truncate(40);
    Report { agent: "Claude Code", project: project.display().to_string(), parts, source, chars_per_token, known, known_min, latest, rest, sessions }
}

/// the origin url of a git checkout
fn git_remote(dir: &str) -> Option<String> {
    let out = std::process::Command::new("git").args(["-C", dir, "remote", "get-url", "origin"]).output().ok()?;
    let url = String::from_utf8_lossy(&out.stdout).trim().to_string();
    (out.status.success() && !url.is_empty()).then_some(url)
}

/// Where each part comes from, and the switch that leaves a plugin out of a session hi.ai starts.
fn annotate(parts: &mut [Part], home: &Path, user_cfg: &Value) {
    let enabled = json(&home.join("settings.json"))["enabledPlugins"].clone();
    let installed = json(&home.join("plugins/installed_plugins.json"));
    let markets = json(&home.join("plugins/known_marketplaces.json"));
    for p in parts.iter_mut() {
        p.source = match p.kind {
            "plugin" => {
                let on = enabled.as_object().into_iter().flatten().filter(|(_, v)| **v == true).map(|(k, _)| k.clone());
                let Some(key) = on.into_iter().find(|k| k.split('@').next() == Some(p.name.as_str())) else { continue };
                p.switch = Some(format!("plugin:{key}"));
                let path = installed["plugins"][&key][0]["installPath"].as_str().unwrap_or_default().to_string();
                let version = installed["plugins"][&key][0]["version"].as_str().unwrap_or_default();
                let manifest = json(&Path::new(&path).join(".claude-plugin/plugin.json"));
                let market = &markets[key.split_once('@').map_or("", |x| x.1)]["source"];
                let repo = manifest["repository"]
                    .as_str()
                    .or(manifest["repository"]["url"].as_str())
                    .or(manifest["homepage"].as_str())
                    .map(String::from)
                    .or_else(|| market["repo"].as_str().map(|r| format!("https://github.com/{r}")))
                    .or_else(|| market["path"].as_str().and_then(git_remote))
                    .or_else(|| market["url"].as_str().map(String::from));
                match repo {
                    Some(r) => format!("{r} (version {version}, installed in {path})"),
                    None => format!("installed in {path}, version {version}"),
                }
            }
            "server" => {
                let id = p.switch.as_deref().and_then(|s| s.strip_prefix("server:")).unwrap_or_default().to_string();
                let cfg = &user_cfg["mcpServers"][&id];
                if id.starts_with("claude_ai_") {
                    "a connector of your claude.ai account (claude.ai, Settings, Connectors)".into()
                } else if let Some(cmd) = cfg["command"].as_str() {
                    let args: Vec<&str> = cfg["args"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
                    format!("runs {} {}", cmd, args.join(" ")).trim().to_string()
                } else if let Some(u) = cfg["url"].as_str() {
                    format!("served from {u}")
                } else {
                    "a tool server in your agent's settings".into()
                }
            }
            "rules" | "memory" => p.from.clone(),
            "hooks" => home.join("settings.json").display().to_string(),
            "skills" => home.join("skills").display().to_string(),
            _ => "built into the agent program".into(),
        };
    }
}

/// The agent's config folder of the person running hi.ai: HI_AI_CLAUDE_HOME, default ~/.claude.
pub fn claude_home() -> PathBuf {
    std::env::var("HI_AI_CLAUDE_HOME").map(PathBuf::from).unwrap_or_else(|_| home_dir().join(".claude"))
}

/// The setup of the person running hi.ai: claude_home() and the project picked in the menu (see projects::folder).
pub fn scan_default() -> Report {
    let home = claude_home();
    scan(&home, &crate::projects::folder())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slug_matches_the_agent_folder_names() {
        assert_eq!(slug(Path::new("/home/ada/src/web-app")), "-home-ada-src-web-app");
        assert_eq!(slug(Path::new("/home/ada/.claude")), "-home-ada--claude");
    }

    #[test]
    fn log_parts_follow_what_the_agent_sent() {
        let dir = std::env::temp_dir().join(format!("hiai-log-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let log = [
            serde_json::json!({"attachment": {"type": "instructions", "files": [{"path": "/h/.claude/CLAUDE.md", "type": "User", "content": "r".repeat(40)}]}}),
            serde_json::json!({"attachment": {"type": "prompt_snapshot", "systemPrompt": ["s".repeat(8)]}}),
            serde_json::json!({"attachment": {"type": "skill_listing", "content": "- tidy: keeps it clean\n- p:x: one\nsecond line of x\n- p:z\n- dataviz: charts"}}),
            serde_json::json!({"attachment": {"type": "agent_listing_delta", "addedTypes": ["p:rev", "Explore"], "addedLines": ["- p:rev: reviews", "- Explore: looks"], "builtInTypes": ["Explore"]}}),
            serde_json::json!({"attachment": {"type": "deferred_tools_delta", "addedNames": ["mcp__plugin_p_srv__a", "WebFetch", "mcp__rea__b"], "addedLines": ["mcp__plugin_p_srv__a", "WebFetch", "mcp__rea__b"]}}),
            serde_json::json!({"attachment": {"type": "mcp_instructions_delta", "addedNames": ["rea", "plugin:p:srv"], "addedBlocks": ["## rea notes", "## srv"]}}),
            serde_json::json!({"attachment": {"type": "hook_success", "content": "hello hook"}}),
            serde_json::json!({"type": "assistant", "attachment": {"type": "hook_success", "content": "after the first answer"}}),
        ];
        let path = dir.join("s.jsonl");
        fs::write(&path, log.iter().map(|v| v.to_string()).collect::<Vec<_>>().join("\n")).unwrap();
        let (parts, rate) = from_log(&path, &["tidy".to_string()]).unwrap();
        assert_eq!(rate, None);
        fs::remove_dir_all(&dir).unwrap();
        let part = |n: &str| parts.iter().find(|p| p.name == n).unwrap_or_else(|| panic!("no part {n}")).clone();
        let chars = |s: &[&str]| (s.iter().map(|x| x.chars().count()).sum::<usize>() as u64).div_ceil(4);
        assert_eq!(part("Your rules").tokens, 10);
        assert_eq!(part(OWN).tokens, chars(&["- tidy: keeps it clean"]));
        let p = part("p");
        assert_eq!(
            (p.tokens, p.items, p.from.as_str()),
            (chars(&["- p:x: one\nsecond line of x", "- p:z", "- p:rev: reviews", "mcp__plugin_p_srv__a", "## srv"]), 4, "2 skills (1 by name only), 1 helper, 1 tool")
        );
        assert_eq!((p.skills, part(OWN).skills, part("Your rules").skills), (Some([2, 1]), Some([1, 0]), None));
        assert_eq!(part(AGENT).tokens, chars(&["ssssssss", "- dataviz: charts", "- Explore: looks", "WebFetch"]));
        assert_eq!(part("Tool server rea").tokens, chars(&["mcp__rea__b", "## rea notes"]));
        assert_eq!(part("Start hooks").tokens, chars(&["hello hook"]));
        fs::write(&path, "").ok();
        assert!(from_log(&dir.join("missing.jsonl"), &[]).is_none());
    }

    #[test]
    fn a_stored_first_request_gives_the_real_rate() {
        let dir = std::env::temp_dir().join(format!("hiai-rate-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        // 100 + 15 + 285 = 400 characters sent, 200 tokens measured: 2 characters per token
        let log = [
            serde_json::json!({"attachment": {"type": "instructions", "files": [{"path": "/h/.claude/CLAUDE.md", "type": "User", "content": "r".repeat(40)}]}}),
            serde_json::json!({"attachment": {"type": "skill_listing", "content": "- tidy: keeps it clean"}}),
            serde_json::json!({"type": "api-request-shape", "shapeHash": "s1", "shape": {"system": [{"type": "text", "text": "s".repeat(100)}],
                "tools": [{"name": "Read"}, {"name": "Later", "defer_loading": true}]}}),
            serde_json::json!({"type": "api-request-blob", "hash": "m1", "message": {"role": "user", "content": "m".repeat(285)}}),
            serde_json::json!({"type": "api-request-blob", "hash": "m2", "message": {"role": "user", "content": "of the second call"}}),
            serde_json::json!({"type": "api-request", "shapeHash": "s1", "tail": ["m1"]}),
            serde_json::json!({"type": "assistant", "message": {"usage": {"input_tokens": 2, "cache_creation_input_tokens": 98, "cache_read_input_tokens": 100}}}),
        ];
        let path = dir.join("s.jsonl");
        fs::write(&path, log.iter().map(|v| v.to_string()).collect::<Vec<_>>().join("\n")).unwrap();
        let (parts, rate) = from_log(&path, &[]).unwrap();
        fs::remove_dir_all(&dir).unwrap();
        let part = |n: &str| parts.iter().find(|p| p.name == n).unwrap_or_else(|| panic!("no part {n}")).clone();
        assert_eq!(rate, Some(2.0));
        assert_eq!((part("Your rules").tokens, part(CORE).tokens, part(CORE).items), (20, 8, 1));
        assert_eq!(part(CORE).from, "1 tool; the biggest: Read 8");
        assert_eq!(part(AGENT).tokens, 50 + 11); // the system prompt and the built in skill line
    }

    #[test]
    fn scan_counts_the_parts_and_measures_the_start() {
        let root = std::env::temp_dir().join(format!("hiai-budget-{}", std::process::id()));
        let (home, work, plug) = (root.join(".claude"), root.join("work"), root.join("plug"));
        for d in [home.join("skills/tidy"), home.join("plugins"), work.clone(), plug.join("skills/x")] {
            fs::create_dir_all(d).unwrap();
        }
        fs::write(home.join("CLAUDE.md"), format!("{}\n@extra.md\n", "a".repeat(400))).unwrap();
        fs::write(home.join("extra.md"), "b".repeat(40)).unwrap();
        fs::write(home.join("skills/tidy/SKILL.md"), "---\nname: tidy\ndescription: >\n  keeps the desk\n  clean\n---\nbody").unwrap();
        fs::write(plug.join("skills/x/SKILL.md"), "---\nname: x\ndescription: \"one plugin skill\"\n---\n").unwrap();
        // a second skill in the shared checkout that belongs to another plugin of the same marketplace
        fs::create_dir_all(plug.join("skills/y")).unwrap();
        fs::write(plug.join("skills/y/SKILL.md"), "---\nname: y\ndescription: not mine\n---\n").unwrap();
        fs::create_dir_all(home.join("plugins/marketplaces/m/.claude-plugin")).unwrap();
        fs::write(home.join("plugins/marketplaces/m/.claude-plugin/marketplace.json"), r#"{"plugins": [{"name": "p", "skills": ["./skills/x"]}]}"#).unwrap();
        let installed = serde_json::json!({"version": 2, "plugins": {"p@m": [{"installPath": plug}]}});
        fs::write(home.join("plugins/installed_plugins.json"), installed.to_string()).unwrap();
        fs::write(home.join("settings.json"), r#"{"enabledPlugins": {"p@m": true, "off@m": false}}"#).unwrap();
        let logs = home.join("projects").join(slug(&work));
        fs::create_dir_all(&logs).unwrap();
        let log = [
            r#"{"type":"user","timestamp":"2026-11-12T20:00:00Z","message":{"content":"hello there"}}"#,
            r#"{"type":"assistant","timestamp":"2026-11-12T20:00:03Z","message":{"usage":{"input_tokens":2,"cache_creation_input_tokens":1000,"cache_read_input_tokens":0}}}"#,
        ];
        fs::write(logs.join("s1.jsonl"), log.join("\n")).unwrap();

        let r = scan(&home, &work);
        fs::remove_dir_all(&root).unwrap();
        let part = |n: &str| r.parts.iter().find(|p| p.name == n).unwrap().clone();
        assert_eq!(part("Your rules").tokens, estimate(&format!("{}\n@extra.md\n", "a".repeat(400))) + 10);
        assert_eq!(part("Your skills, commands and agents").tokens, estimate("- tidy: keeps the desk clean"));
        assert_eq!((part("p").items, part("p").tokens, part("p").min), (1, estimate("- x: one plugin skill"), estimate("- x")));
        assert!(r.parts.iter().all(|p| p.name != "off"));
        let s = r.latest.unwrap();
        assert_eq!((s.start, s.first_message), (1002, estimate("hello there")));
        assert_eq!(r.rest, Some(1002 - 3 - i64::try_from(r.known).unwrap()));
    }
}
