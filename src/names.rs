//! The real model behind a role name (review C, 16 Nov 2026). A person reads "coder/small" or "claude · mid" and
//! learns nothing; this names the model as its maker does ("Haiku 5.5", "Qwen 3.6 35B A3B"), quotes the catalogue's
//! line on what it is good for, adds the quantisation and the size on disk of a local file and the effort, and says
//! when the agent picks its own model, with what its own settings name where hi.ai can read them.

use serde_json::{json, Value};
use std::{fs, path::Path};

/// the agents whose start flag `--effort` hi.ai has checked, with the levels their `--help` lists
pub fn effort_levels(cmd: &[String]) -> Option<&'static [&'static str]> {
    // claude --help, Claude Code 2.1.325, 16 Nov 2026. agy takes --effort too, but its model ids already carry one
    // (gemini-4-argon-high), so its effort is changed by picking another id from `agy models`.
    // MiniMax's OpenAI SDK page, 21 Nov 2026: reasoning_effort low, medium, high, xhigh, max on MiniMax-M3.1-Flash
    const FIVE: &[&str] = &["low", "medium", "high", "xhigh", "max"];
    match exe_of(cmd).trim_end_matches(".exe") {
        "claude" => Some(FIVE),
        "hi-ai" if ask_host(cmd).as_deref() == Some("api.minimax.io") => Some(FIVE),
        _ => None,
    }
}

/// the host of a model server from Setup (`hi-ai ask --endpoint <url>`)
fn ask_host(cmd: &[String]) -> Option<String> {
    let i = cmd.iter().position(|a| a == "--endpoint")?;
    let url = cmd.get(i + 1).filter(|_| cmd.get(1).is_some_and(|a| a == "ask"))?;
    reqwest::Url::parse(url).ok()?.host_str().map(String::from)
}

/// the catalogue with the model names: a fetched public list that has no names yet keeps hi.ai's own
pub fn catalog() -> Value {
    with_names(crate::local::catalog())
}

fn with_names(mut c: Value) -> Value {
    if !c["agent_models"]["models"].is_array() {
        let own: Value = serde_json::from_str(include_str!("../data/catalog.json")).unwrap_or_default();
        c["agent_models"] = own["agent_models"].clone();
    }
    c
}

const SUFFIXES: [&str; 5] = ["low", "medium", "high", "xhigh", "max"];

fn flag(cmd: &[String], f: &str) -> Option<String> {
    cmd.iter().position(|a| a == f).and_then(|i| cmd.get(i + 1)).cloned()
}

pub fn exe_of(cmd: &[String]) -> String {
    cmd.first().map(|c| c.rsplit(['/', '\\']).next().unwrap_or(c).to_string()).unwrap_or_default()
}

/// the catalogue's entry for a model id or alias; an id with an effort at its end (agy's "gemini-4-argon-high") is
/// that model at that effort
pub(crate) fn known(cat: &Value, id: &str) -> Option<(Value, Option<String>)> {
    let list = cat["agent_models"]["models"].as_array()?;
    let find = |want: &str| list.iter().find(|m| m["ids"].as_array().is_some_and(|ids| ids.iter().any(|i| i.as_str().is_some_and(|i| i.eq_ignore_ascii_case(want))))).cloned();
    if let Some(m) = find(id) {
        return Some((m, None));
    }
    let (stem, end) = id.rsplit_once('-')?;
    SUFFIXES.contains(&end.to_ascii_lowercase().as_str()).then_some(())?;
    find(stem).map(|m| (m, Some(end.to_ascii_lowercase())))
}

/// the quantisation in a GGUF file name: "Qwen3.6-35B-A3B-UD-Q4_K_XL.gguf" is UD-Q4_K_XL
pub fn quant_of(file: &str) -> Option<String> {
    let stem = file.rsplit(['/', '\\']).next().unwrap_or(file).trim_end_matches(".gguf");
    let parts: Vec<&str> = stem.split(['-', '.']).collect();
    let at = parts.iter().rposition(|p| {
        let u = p.to_ascii_uppercase();
        let q = u.strip_prefix("IQ").or_else(|| u.strip_prefix('Q'));
        q.is_some_and(|r| r.starts_with(|c: char| c.is_ascii_digit())) || ["F16", "BF16", "F32"].contains(&u.as_str())
    })?;
    Some(if at > 0 && parts[at - 1].eq_ignore_ascii_case("UD") { format!("UD-{}", parts[at]) } else { parts[at].to_string() })
}

/// the model a Hermes profile names in its config.yaml (model: default: or model: model:)
pub fn hermes_model(root: &Path, profile: Option<&str>) -> Option<String> {
    let file = match profile {
        Some(p) if p != "default" => root.join("profiles").join(p).join("config.yaml"),
        _ => root.join("config.yaml"),
    };
    let text = fs::read_to_string(file).ok()?;
    let mut inside = false;
    for line in text.lines() {
        if !line.starts_with([' ', '\t']) && !line.trim().is_empty() {
            inside = line.trim_end() == "model:";
            continue;
        }
        let l = line.trim();
        if inside {
            if let Some(v) = l.strip_prefix("default:").or_else(|| l.strip_prefix("model:")) {
                let v = v.split(" #").next().unwrap_or("").trim().trim_matches(['"', '\'']);
                if !v.is_empty() {
                    return Some(v.to_string());
                }
            }
        }
    }
    None
}

/// the model Claude Code's own settings name ("model" in ~/.claude/settings.json), when set
fn claude_setting(home: &Path) -> Option<String> {
    let v: Value = serde_json::from_slice(&fs::read(home.join(".claude/settings.json")).ok()?).ok()?;
    v["model"].as_str().filter(|s| !s.is_empty() && *s != "default").map(String::from)
}

fn named(cat: &Value, id: &str, effort: Option<String>) -> Value {
    match known(cat, id) {
        Some((m, from_id)) => json!({"id": id, "name": m["name"], "maker": m["maker"], "line": m["good_for"], "source": m["source"], "effort": effort.or(from_id)}),
        None => json!({"id": id, "name": id, "effort": effort}),
    }
}

/// what a person reads about the model a command runs. `home` and `hermes` are the folders the agents keep their
/// settings in (parameters, so tests never read the person's own).
pub fn view(cmd: &[String], cat: &Value, home: &Path, hermes: &Path) -> Value {
    let exe = exe_of(cmd);
    let effort = flag(cmd, "--effort");
    let id = flag(cmd, "--model").or_else(|| flag(cmd, "-m"));
    // a model server: hi.ai's own runs a file from the local catalogue, anything else is only its address and id
    if cmd.get(1).is_some_and(|a| a == "ask") {
        let base = flag(cmd, "--endpoint").unwrap_or_default();
        if let Some(file) = crate::local::served_file(&base) {
            let name = file.file_name().map(|f| f.to_string_lossy().to_string()).unwrap_or_default();
            let entry = ["local_chat", "local_code"].iter().filter_map(|s| cat[s]["models"].as_array()).flatten().find(|m| m["file"] == name.as_str()).cloned().unwrap_or(Value::Null);
            let size = fs::metadata(&file).ok().map(|m| (m.len() as f64 / 1e8).round() / 10.0);
            return json!({"id": id, "name": entry["name"].as_str().unwrap_or(&name), "maker": Value::Null, "line": entry["about"], "source": entry["source"], "quant": quant_of(&name), "size_gb": size, "local": true});
        }
        let mut v = id.as_deref().map(|i| named(cat, i, effort.clone())).unwrap_or_else(|| json!({"own": true}));
        // shortcut: a server hi.ai did not set up is not asked which file it runs; ask its /v1/models when people need it
        v["note"] = json!(format!("served at {base}"));
        return v;
    }
    match id {
        Some(i) => named(cat, &i, effort),
        None => {
            let says = match exe.as_str() {
                "claude" => claude_setting(home).map(|m| (m, "Claude Code's settings")),
                "hermes" => hermes_model(hermes, flag(cmd, "-p").or_else(|| flag(cmd, "--profile")).as_deref()).map(|m| (m, "its profile's settings")),
                _ => None,
            };
            match says {
                Some((m, from)) => {
                    let mut v = named(cat, &m, effort);
                    v["own"] = json!(true);
                    v["from"] = json!(from);
                    v
                }
                None => json!({"own": true, "effort": effort}),
            }
        }
    }
}

/// the one line on a button or card: "Haiku 5.5, effort high", or the agent's own pick
pub fn short(v: &Value) -> String {
    let mut s = match v["name"].as_str() {
        Some(n) if v["own"] == true => format!("{n} (own setting)"),
        Some(n) => n.to_string(),
        None => "own pick".to_string(),
    };
    if let Some(e) = v["effort"].as_str() {
        s.push_str(&format!(", effort {e}"));
    }
    s
}

/// everything else, for the line under it or a tooltip: quantisation and size, what it is good for, where it came from
pub fn long(v: &Value) -> String {
    let mut bits: Vec<String> = vec![];
    if let Some(q) = v["quant"].as_str() {
        bits.push(format!("quantisation {q}"));
    }
    if let Some(g) = v["size_gb"].as_f64() {
        bits.push(format!("{g} GB on disk"));
    }
    if let Some(m) = v["maker"].as_str() {
        bits.push(format!("by {m}"));
    }
    if let Some(f) = v["from"].as_str() {
        bits.push(format!("named in {f}"));
    }
    if v["own"] == true && v["from"].is_null() {
        bits.push("the agent picks it with your sign-in; hi.ai shows the model it reports once it runs".into());
    }
    if let Some(n) = v["note"].as_str() {
        bits.push(n.to_string());
    }
    let head = bits.join(", ");
    match v["line"].as_str() {
        Some(l) if !head.is_empty() => format!("{head}. {l}"),
        Some(l) => l.to_string(),
        None => head,
    }
}

/// id or alias to name, for models an agent reports by id once it runs (claude-haiku-5-5 is Haiku 5.5)
pub fn names(cat: &Value) -> Value {
    let mut out = serde_json::Map::new();
    for m in cat["agent_models"]["models"].as_array().into_iter().flatten() {
        for i in m["ids"].as_array().into_iter().flatten().filter_map(Value::as_str) {
            out.insert(i.to_string(), m["name"].clone());
        }
    }
    Value::Object(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cat() -> Value {
        serde_json::from_str(include_str!("../data/catalog.json")).unwrap()
    }

    fn cmd(s: &str) -> Vec<String> {
        s.split_whitespace().map(String::from).collect()
    }

    #[test]
    fn a_role_shows_the_makers_model_name_and_line_instead_of_small_or_mid() {
        let (c, d) = (cat(), crate::agent::tests::tmp("names-roles"));
        let small = view(&cmd("claude --model haiku"), &c, &d, &d);
        assert_eq!((short(&small).as_str(), small["maker"].as_str()), ("Haiku 5.5", Some("Anthropic")));
        assert!(long(&small).contains("classification"), "the maker's own line: {}", long(&small));
        assert_eq!(short(&view(&cmd("claude --model sonnet --effort high"), &c, &d, &d)), "Sonnet 5.5, effort high");
        assert_eq!(short(&view(&cmd("agy --model gemini-4-argon-high"), &c, &d, &d)), "Gemini 4 Argon, effort high", "agy's id carries its effort");
        assert_eq!(short(&view(&cmd("agy --model claude-opus-5-5-medium"), &c, &d, &d)), "Opus 5.5, effort medium");
        let odd = view(&cmd("codex -m some-new-model"), &c, &d, &d);
        assert_eq!((short(&odd).as_str(), odd["line"].is_null()), ("some-new-model", true), "an unknown id stays as it is and gets no invented line");
        let _ = fs::remove_dir_all(d);
    }

    #[test]
    fn an_agent_that_picks_its_own_model_says_so_and_shows_what_its_settings_name() {
        let (c, d) = (cat(), crate::agent::tests::tmp("names-own"));
        let own = view(&cmd("claude"), &c, &d, &d);
        assert_eq!(short(&own), "own pick");
        assert!(long(&own).contains("picks it with your sign-in"), "{}", long(&own));
        fs::create_dir_all(d.join(".claude")).unwrap();
        fs::write(d.join(".claude/settings.json"), r#"{"model": "opus"}"#).unwrap();
        assert_eq!(short(&view(&cmd("claude"), &c, &d, &d)), "Opus 5.5 (own setting)");
        fs::create_dir_all(d.join("profiles/vampire")).unwrap();
        fs::write(d.join("profiles/vampire/config.yaml"), "agent:\n  x: 1\nmodel:\n  # Default model\n  default: \"MiniMax-M3.1-Flash\"\n  provider: \"minimax\"\n").unwrap();
        let h = view(&cmd("hermes -p vampire chat -q"), &c, &d, &d);
        assert_eq!((short(&h).as_str(), h["from"].as_str()), ("MiniMax M3.1 Flash (own setting)", Some("its profile's settings")));
        assert_eq!(hermes_model(&d, Some("nobody")), None);
        let _ = fs::remove_dir_all(d);
    }

    #[test]
    fn a_local_model_file_names_its_quantisation() {
        assert_eq!(quant_of("Qwen3.6-35B-A3B-UD-Q4_K_XL.gguf").as_deref(), Some("UD-Q4_K_XL"));
        assert_eq!(quant_of("/m/Devstral-Small-2-24B-Instruct-2512-Q4_K_M.gguf").as_deref(), Some("Q4_K_M"));
        assert_eq!(quant_of("bge-small-en-v1.5-f16.gguf").as_deref(), Some("f16"));
        assert_eq!(quant_of("model-IQ3_XXS.gguf").as_deref(), Some("IQ3_XXS"));
        assert_eq!(quant_of("plain.gguf"), None);
    }

    #[test]
    fn every_named_model_in_the_catalogue_has_a_makers_line_and_a_source_page_and_survives_a_newer_public_list() {
        let c = cat();
        let ms = c["agent_models"]["models"].as_array().unwrap();
        assert!(ms.len() >= 7);
        for m in ms {
            assert!(
                m["name"].is_string() && m["good_for"].as_str().is_some_and(|l| l.ends_with('.')) && m["source"].as_str().is_some_and(|s| s.starts_with("https://")) && m["checked"].is_string(),
                "{m}"
            );
        }
        assert_eq!(names(&c)["claude-haiku-5-5"], "Haiku 5.5");
        let fetched = with_names(json!({"checked": "2099-01-01", "local_chat": {"models": []}}));
        assert_eq!((names(&fetched)["haiku"].as_str(), fetched["checked"].as_str()), (Some("Haiku 5.5"), Some("2099-01-01")), "a newer public list without names keeps hi.ai's own");
        let cmd = |c: &[&str]| c.iter().map(|s| s.to_string()).collect::<Vec<String>>();
        assert_eq!(effort_levels(&cmd(&["claude", "-p"])).map(|l| l.len()), Some(5));
        assert!(effort_levels(&cmd(&["hermes", "chat"])).is_none());
        assert_eq!(effort_levels(&cmd(&["hi-ai", "ask", "--endpoint", "https://api.minimax.io/v1"])).map(|l| l.len()), Some(5));
        assert!(effort_levels(&cmd(&["hi-ai", "ask", "--endpoint", "http://127.0.0.1:8080/v1"])).is_none(), "a server whose effort is not checked");
    }
}
