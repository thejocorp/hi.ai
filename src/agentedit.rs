//! "Your agents" on the Agents page: what each entry of agents.json shows (the agent's real name from the catalogue, the
//! model id the program is really given) and how the page changes the file: add an agent from the catalogue or by hand,
//! change a model, remove an entry. The file stays the one truth: every request reads it again, nothing is cached.

use crate::{
    agent::{self, Config},
    board,
    catalog::{self, Cli},
    idea::split_line,
    projects, setup, App,
};
use axum::{
    extract::{Query, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use serde::Deserialize;
use serde_json::{json, Map, Value};
use std::{collections::HashMap, ffi::OsStr, fs, path::Path, sync::Arc, time::Duration};

/// names hi.ai uses itself for the built-in terminal (`shell/default`) and the catalogue (`cli/<program>`)
const RESERVED: [&str; 2] = ["shell", "cli"];
const NAME_MAX: usize = 40;

/// the program's own name: "claude" for claude, /usr/bin/claude and claude.exe
pub fn program(cmd: &[String]) -> String {
    let first = cmd.first().map_or("", String::as_str);
    let file = first.rsplit(['/', '\\']).next().unwrap_or(first);
    file.strip_suffix(".exe").unwrap_or(file).to_string()
}

fn strings(v: &Value) -> Vec<String> {
    v.as_array().map(|a| a.iter().filter_map(|s| s.as_str().map(String::from)).collect()).unwrap_or_default()
}

fn role_of(o: &Map<String, Value>, key: &str) -> String {
    o.get(key).and_then(Value::as_str).unwrap_or_default().to_string()
}

/// whether a key ("agent" or "agent/model") names this agent, or this agent and model
fn names(key: &str, agent: &str, model: Option<&str>) -> bool {
    match model {
        Some(m) => key == format!("{agent}/{m}"),
        None => key == agent || key.split_once('/').is_some_and(|(a, _)| a == agent),
    }
}

/// the jobs (idea box, reports) that name this agent, or this agent and model
fn jobs(get: &dyn Fn(&str) -> String, agent: &str, model: Option<&str>) -> Vec<&'static str> {
    setup::ROLES.iter().filter(|role| names(&get(role.0), agent, model)).map(|role| role.1).collect()
}

/// the project roles and the cards not done yet that name this agent or model: they would point at nothing once it goes
fn used_elsewhere(store: &projects::Store, cards: &[board::Card], agent: &str, model: Option<&str>) -> Vec<String> {
    let roles = store.projects.iter().flat_map(|p| [("lead", &p.roles.lead), ("builder", &p.roles.builder), ("fallback", &p.roles.fallback)].map(|(role, key)| (p, role, key)));
    let mut used: Vec<String> = roles.filter(|(_, _, key)| names(key, agent, model)).map(|(p, role, _)| format!("the {role} of {}", p.name)).collect();
    let open = cards.iter().filter(|c| c.column != board::Column::Done && (names(&c.agent, agent, model) || c.model.as_deref().is_some_and(|k| names(k, agent, model))));
    used.extend(open.map(|c| format!("card {}", c.id)));
    used
}

/// what the page lists: per entry its real name, program, model flag and models. A model shows the id only when the
/// program really gets it: an id needs the entry's model flag; otherwise the program runs its own default.
pub fn entries(cfg: &Config, path: &OsStr) -> Vec<Value> {
    let role = |k: &str| match k {
        "idea" => cfg.idea.clone(),
        _ => cfg.judge.clone(),
    };
    let (cat, home, hermes) = (crate::names::catalog(), crate::budget::home_dir(), crate::session::hermes_root());
    cfg.agents
        .iter()
        .map(|a| {
            let exe = program(&a.command);
            let models: Vec<Value> = a
                .models
                .iter()
                .map(|m| {
                    let runs = m.id.as_deref().filter(|_| !a.model_flag.is_empty());
                    // the model as a person reads it, from the command hi.ai really starts (names.rs)
                    let key = format!("{}/{}", a.name, m.name);
                    let cmd = cfg.resolve_interactive(&key).or_else(|_| cfg.resolve(&key)).map(|s| s.command).unwrap_or_default();
                    let v = crate::names::view(&cmd, &cat, &home, &hermes);
                    json!({"name": m.name, "id": m.id, "runs": runs, "not_passed": m.id.is_some() && runs.is_none(), "jobs": jobs(&role, &a.name, Some(&m.name)),
                        "effort": m.effort, "shows": crate::names::short(&v), "about": crate::names::long(&v)})
                })
                .collect();
            json!({
                "name": a.name, "program": exe, "real": catalog::find(&exe).map(|c| c.name),
                "lists_models": catalog::models_cmd(&exe).is_some(),
                "found": a.command.first().is_some_and(|c| crate::verify::available(c, path)),
                "command": a.command, "interactive": a.interactive,
                "flag": a.model_flag, "terminal": a.interactive.as_ref().is_some_and(|c| !c.is_empty()),
                "models": models, "jobs": jobs(&role, &a.name, None),
                "efforts": crate::names::effort_levels(&program(a.interactive.as_deref().filter(|c| !c.is_empty()).unwrap_or(&a.command))),
            })
        })
        .collect()
}

/// the entry hi.ai writes for a catalogue agent: the checked starter where there is one, else the command from the
/// catalogue's own one-shot line. The model flag stays empty where the catalogue does not know it.
pub fn entry_for(c: &Cli) -> Result<Value, String> {
    if let Some(s) = setup::STARTERS.iter().find(|s| s.0 == c.bin) {
        return Ok(setup::starter_entry(s));
    }
    let words = |t: &str| t.split_whitespace().map(String::from).collect::<Vec<_>>();
    // the same rule as agent.rs for `cli/<program>`: only a template that ends with the prompt can take it as the last argument
    let one = c.oneshot.and_then(|o| o.strip_suffix("\"<prompt>\"")).filter(|o| !o.contains('|')).map(words).filter(|v| !v.is_empty());
    let Some(command) = one else {
        return Err(format!("{} has no one-shot form hi.ai can run. Add it as your own command.", c.name));
    };
    let seed = c.seed.map(words);
    let mut e = json!({"name": c.bin, "command": command, "model_flag": "", "interactive": seed.clone().unwrap_or_else(|| vec![c.bin.to_string()]), "models": [{"name": "default"}]});
    if seed.is_some() {
        e["task_arg"] = json!(true);
    }
    Ok(e)
}

/// the catalogue agents the page can add, with the entry that runs each one now (null: none) and whether hi.ai knows its model flag
pub fn catalogue(cfg: &Config, path: &OsStr) -> Vec<Value> {
    catalog::all()
        .into_iter()
        .filter_map(|c| {
            let flag = entry_for(&c).ok()?["model_flag"].as_str().unwrap_or_default().to_string();
            let listed = cfg.agents.iter().find(|a| program(&a.command) == c.bin).map(|a| a.name.clone());
            Some(json!({"bin": c.bin, "name": c.name, "installed": crate::verify::installed(c.bin, path), "listed": listed, "flag": flag, "lists_models": catalog::models_cmd(c.bin).is_some()}))
        })
        .collect()
}

pub fn view(cfg: &Config, files: &agent::Files, usage: &HashMap<String, String>, path: &OsStr) -> Value {
    json!({
        "rows": agent::rows(cfg, &files.log, usage),
        "config": files.config.display().to_string(),
        "file": setup::tilde(&files.config),
        "entries": entries(cfg, path),
        "catalogue": catalogue(cfg, path),
    })
}

// ---------- changing the file ----------

#[derive(Deserialize, Default)]
pub struct Req {
    /// add_catalogue, add_custom, remove_agent, set_flag, set_model or remove_model
    op: String,
    #[serde(default)]
    agent: String,
    /// the model's name now; empty with set_model: a new model
    #[serde(default)]
    model: String,
    /// the new name of an agent or a model
    #[serde(default)]
    name: String,
    #[serde(default)]
    id: String,
    #[serde(default)]
    bin: String,
    #[serde(default)]
    command: String,
    #[serde(default)]
    terminal: String,
    #[serde(default)]
    flag: String,
    /// set_model: the effort the agent starts with; empty: its own default
    #[serde(default)]
    effort: String,
}

fn clean_name(s: &str, what: &str) -> Result<String, String> {
    let s = s.trim();
    if s.is_empty() {
        return Err(format!("Give the {what} a name."));
    }
    // a name is half of the key "agent/model", so it holds no slash
    if s.chars().count() > NAME_MAX || !s.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.')) {
        return Err(format!("A {what} name is at most {NAME_MAX} characters: letters, digits, - _ and . only."));
    }
    Ok(s.to_string())
}

/// empty is the agent's own default
fn clean_id(s: &str) -> Result<Option<String>, String> {
    let s = s.trim();
    if s.is_empty() {
        return Ok(None);
    }
    if s.chars().count() > 200 || s.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err("A model id is one word of at most 200 characters, with no spaces.".into());
    }
    // the program would read it as an option of its own
    if s.starts_with('-') {
        return Err("A model id does not start with a dash.".into());
    }
    Ok(Some(s.to_string()))
}

fn clean_flag(s: &str) -> Result<String, String> {
    let s = s.trim();
    if !s.is_empty() && (!s.starts_with('-') || s.chars().count() > 40 || s.chars().any(|c| c.is_whitespace() || c.is_control())) {
        return Err("A model flag is one word that starts with a dash, as the agent's own help writes it.".into());
    }
    Ok(s.to_string())
}

fn clean_command(s: &str, what: &str) -> Result<Vec<String>, String> {
    if s.chars().any(char::is_control) || s.chars().count() > 1000 {
        return Err(format!("The {what} is one line of at most 1000 characters."));
    }
    let v = split_line(s);
    match v.first() {
        None => Err(format!("Write the {what}.")),
        Some(p) if p.starts_with('-') => Err(format!("The {what} starts with a program, not an option.")),
        Some(_) => Ok(v),
    }
}

fn agents_mut(o: &mut Map<String, Value>) -> Result<&mut Vec<Value>, String> {
    o.entry("agents").or_insert_with(|| json!([])).as_array_mut().ok_or_else(|| "\"agents\" is not a list in the file.".to_string())
}

fn agent_at<'a>(list: &'a mut [Value], name: &str) -> Result<&'a mut Value, String> {
    list.iter_mut().find(|a| a["name"] == name).ok_or_else(|| format!("There is no agent called {name} in the file."))
}

/// `label` names the agent in a refusal; with `one_per_program` an entry that runs the same program stops the add
fn add_entry(o: &mut Map<String, Value>, entry: Value, one_per_program: bool, label: &str) -> Result<(), String> {
    let name = entry["name"].as_str().unwrap_or_default().to_string();
    let exe = program(&strings(&entry["command"]));
    let list = agents_mut(o)?;
    if list.iter().any(|a| a["name"] == name.as_str()) {
        return Err(format!("An agent called {name} is already in your list."));
    }
    if let Some(a) = list.iter().find(|a| one_per_program && program(&strings(&a["command"])) == exe) {
        return Err(format!("{label} is already in your list as {}.", a["name"].as_str().unwrap_or_default()));
    }
    list.push(entry);
    Ok(())
}

/// the change itself, on the file's JSON: a field it does not know stays where it is
fn apply(o: &mut Map<String, Value>, r: &Req) -> Result<(), String> {
    match r.op.as_str() {
        "add_catalogue" => {
            let c = catalog::find(r.bin.trim()).ok_or("That agent is not in hi.ai's list.")?;
            add_entry(o, entry_for(&c)?, true, c.name)
        }
        "add_custom" => {
            let name = clean_name(&r.name, "agent")?;
            if RESERVED.contains(&name.as_str()) {
                return Err(format!("{name} is a name hi.ai uses itself. Pick another."));
            }
            let mut e = json!({"name": name, "command": clean_command(&r.command, "command")?, "model_flag": clean_flag(&r.flag)?, "models": [{"name": "default"}]});
            if !r.terminal.trim().is_empty() {
                e["interactive"] = json!(clean_command(&r.terminal, "terminal command")?);
            }
            add_entry(o, e, false, &name)
        }
        "remove_agent" => {
            let used = jobs(&|k| role_of(o, k), &r.agent, None);
            if !used.is_empty() {
                return Err(format!("{} is the agent for: {}. Pick another agent for that on Setup first.", r.agent, used.join(", ")));
            }
            let list = agents_mut(o)?;
            let n = list.len();
            list.retain(|a| a["name"] != r.agent.as_str());
            if list.len() == n {
                return Err(format!("There is no agent called {} in the file.", r.agent));
            }
            Ok(())
        }
        "set_flag" => {
            let flag = clean_flag(&r.flag)?;
            let a = agent_at(agents_mut(o)?, &r.agent)?;
            // without a flag an id would be written down and never given to the program
            if flag.is_empty() && a["models"].as_array().is_some_and(|m| m.iter().any(|m| m["id"].is_string())) {
                return Err("Some models of this agent have an id. Change them to the agent's own default first.".into());
            }
            a["model_flag"] = json!(flag);
            Ok(())
        }
        "set_model" => {
            let (name, id, old) = (clean_name(&r.name, "model")?, clean_id(&r.id)?, r.model.trim());
            {
                let a = agent_at(agents_mut(o)?, &r.agent)?;
                let effort = Some(r.effort.trim().to_string()).filter(|e| !e.is_empty());
                if let Some(e) = &effort {
                    let cmd: Vec<String> =
                        a["interactive"].as_array().filter(|c| !c.is_empty()).or(a["command"].as_array()).into_iter().flatten().filter_map(|v| v.as_str().map(String::from)).collect();
                    let exe = program(&cmd);
                    match crate::names::effort_levels(&exe) {
                        Some(l) if l.contains(&e.as_str()) => {}
                        Some(l) => return Err(format!("{exe} takes the effort {}, not {e}.", l.join(", "))),
                        None => return Err(format!("hi.ai has not checked an effort flag for {exe}, so it cannot set one.")),
                    }
                }
                if id.is_some() && a["model_flag"].as_str().unwrap_or_default().is_empty() {
                    return Err(format!("{} has no model flag, so hi.ai cannot give it a model id. Set its model flag first.", r.agent));
                }
                let models = a
                    .as_object_mut()
                    .ok_or_else(|| "The agent entry is not a JSON object.".to_string())?
                    .entry("models")
                    .or_insert_with(|| json!([]))
                    .as_array_mut()
                    .ok_or_else(|| "\"models\" is not a list in the file.".to_string())?;
                if models.iter().any(|m| m["name"] == name.as_str() && m["name"] != old) {
                    return Err(format!("{} already has a model called {name}.", r.agent));
                }
                let target = if old.is_empty() {
                    models.push(json!({"name": name}));
                    name.as_str()
                } else {
                    old
                };
                let m = models.iter_mut().find(|m| m["name"] == target).ok_or_else(|| format!("{} has no model called {target}.", r.agent))?;
                m["name"] = json!(name);
                match &id {
                    Some(i) => m["id"] = json!(i),
                    None => {
                        if let Some(x) = m.as_object_mut() {
                            x.remove("id");
                        }
                    }
                }
                match effort.as_deref() {
                    Some(e) => m["effort"] = json!(e),
                    None => {
                        if let Some(x) = m.as_object_mut() {
                            x.remove("effort");
                        }
                    }
                }
            }
            // a job that named the model keeps naming it
            if !old.is_empty() && old != name {
                let (from, to) = (format!("{}/{old}", r.agent), format!("{}/{name}", r.agent));
                for role in setup::ROLES {
                    if role_of(o, role.0) == from {
                        o.insert(role.0.to_string(), json!(to));
                    }
                }
            }
            Ok(())
        }
        "remove_model" => {
            let used = jobs(&|k| role_of(o, k), &r.agent, Some(r.model.as_str()));
            if !used.is_empty() {
                return Err(format!("{}/{} is the model for: {}. Pick another on Setup first.", r.agent, r.model, used.join(", ")));
            }
            let a = agent_at(agents_mut(o)?, &r.agent)?;
            let models = a["models"].as_array_mut().ok_or_else(|| "\"models\" is not a list in the file.".to_string())?;
            if !models.iter().any(|m| m["name"] == r.model.as_str()) {
                return Err(format!("{} has no model called {}.", r.agent, r.model));
            }
            if models.len() < 2 {
                return Err(format!("{} needs at least one model. Remove the agent instead.", r.agent));
            }
            models.retain(|m| m["name"] != r.model.as_str());
            Ok(())
        }
        other => Err(format!("hi.ai does not know the change \"{other}\".")),
    }
}

/// the file as it was before the first change from this page, kept once next to it
fn first_copy(p: &Path) -> Result<(), String> {
    let copy = p.with_extension("json.first.bak");
    if p.exists() && !copy.exists() {
        fs::copy(p, &copy).map_err(|e| format!("cannot keep a copy of the file first: {e}"))?;
    }
    Ok(())
}

/// One change, written through setup::edit_config: serialized under Setup's file lock, a temporary file that must load,
/// then a rename, and the step before in agents.json.bak. The copy from before the first change comes only after the
/// change was accepted.
pub fn change(path: &Path, r: &Req) -> Result<(), String> {
    setup::edit_config(path, |o| {
        apply(o, r)?;
        first_copy(path)
    })
}

fn fail(code: StatusCode, msg: impl Into<String>) -> Response {
    (code, Json(json!({"error": msg.into()}))).into_response()
}

/// the list as it is in the file now
fn page(app: &App) -> Response {
    let path = std::env::var_os("PATH").unwrap_or_default();
    match Config::load(&app.files.config) {
        Ok(c) => {
            let usage = app.usage.lock().unwrap().clone();
            Json(view(&c, &app.files, &usage, &path)).into_response()
        }
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({"error": e, "config": app.files.config.display().to_string()}))).into_response(),
    }
}

pub async fn list(State(app): State<Arc<App>>, headers: HeaderMap) -> Response {
    if let Err(e) = board::guard_read(&app, &headers) {
        return e.into_response();
    }
    page(&app)
}

pub async fn change_route(State(app): State<Arc<App>>, headers: HeaderMap, Json(r): Json<Req>) -> Response {
    if let Err(e) = board::guard(&app, &headers) {
        return e.into_response();
    }
    // a removed or renamed agent or model must not leave a project or an open card pointing at nothing
    let (old, new) = (r.model.trim(), r.name.trim());
    let going = match r.op.as_str() {
        "remove_agent" => Some(None),
        "remove_model" => Some(Some(old)),
        "set_model" if !old.is_empty() && old != new => Some(Some(old)),
        _ => None,
    };
    if let Some(model) = going {
        let used = used_elsewhere(&projects::load(&projects::path()), &app.board.cards(), &r.agent, model);
        if !used.is_empty() {
            let what = model.map_or(r.agent.clone(), |m| format!("{}/{m}", r.agent));
            return fail(StatusCode::CONFLICT, format!("{what} is still used by {}. Pick another agent there first, or wait until the card is done.", used.join(", ")));
        }
    }
    // its saved headers can be secrets: they go with the agent
    let headers_at = (r.op == "remove_agent")
        .then(|| Config::load(&app.files.config).ok())
        .flatten()
        .and_then(|c| c.agents.iter().find(|a| a.name == r.agent).and_then(|a| setup::flag_of(&json!(a.command), "--headers-in")));
    match change(&app.files.config, &r) {
        Ok(()) => {
            headers_at.iter().for_each(|at| crate::keys::forget(at));
            page(&app)
        }
        Err(e) => fail(StatusCode::BAD_REQUEST, e),
    }
}

#[derive(Deserialize, Default)]
pub struct ModelsQuery {
    #[serde(default)]
    bin: String,
}

const MODELS_LIMIT: Duration = Duration::from_secs(30);

fn first_line_200(s: &str) -> Option<String> {
    s.lines().map(str::trim).find(|l| !l.is_empty()).map(|l| l.chars().take(200).collect())
}

fn error_line(out: &str, err: &str) -> String {
    let useful = |s: &str| s.lines().map(str::trim).find(|l| !l.is_empty() && !l.starts_with("Fetching")).map(|l| l.chars().take(200).collect::<String>());
    useful(out).or_else(|| useful(err)).or_else(|| first_line_200(out)).or_else(|| first_line_200(err)).unwrap_or_else(|| "It printed nothing.".into())
}

fn models_for_in(bin: &str, path: &OsStr, limit: Duration) -> Result<Value, StatusCode> {
    let Some(cli) = catalog::find(bin.trim()) else {
        return Err(StatusCode::BAD_REQUEST);
    };
    let Some(cmd) = catalog::models_cmd(cli.bin) else {
        return Ok(json!({
            "bin": cli.bin,
            "none": format!("{} has no command that lists its models. Leave the id blank for its own default; other ids are in its docs.", cli.name),
        }));
    };
    let Some(exe) = crate::verify::installed(cli.bin, path).then(|| setup::on_path(cli.bin, path)).flatten() else {
        return Ok(json!({
            "bin": cli.bin,
            "error": format!("{} is not installed on this computer.", cli.bin),
        }));
    };
    let command = if cmd.args.is_empty() { cli.bin.to_string() } else { format!("{} {}", cli.bin, cmd.args.join(" ")) };
    let Some((out, err)) = setup::run_capture(&exe, cmd.args, limit) else {
        return Ok(json!({
            "bin": cli.bin,
            "command": command,
            "error": "No answer in 30 seconds.",
        }));
    };
    let ids = catalog::parse_models(&cmd, &out);
    if ids.is_empty() {
        return Ok(json!({
            "bin": cli.bin,
            "command": command,
            "error": error_line(&out, &err),
        }));
    }
    Ok(json!({
        "bin": cli.bin,
        "command": command,
        "ids": ids,
        "count": ids.len(),
    }))
}

pub fn models_for(bin: &str, path: &OsStr) -> Result<Value, StatusCode> {
    models_for_in(bin, path, MODELS_LIMIT)
}

pub async fn models_route(State(app): State<Arc<App>>, headers: HeaderMap, Query(q): Query<ModelsQuery>) -> Response {
    if let Err(e) = board::guard_read(&app, &headers) {
        return e.into_response();
    }
    let path = std::env::var_os("PATH").unwrap_or_default();
    let bin = q.bin;
    match tokio::task::spawn_blocking(move || models_for(&bin, &path)).await {
        Ok(Ok(v)) => Json(v).into_response(),
        Ok(Err(code)) => fail(code, "That agent is not in hi.ai's list."),
        Err(_) => fail(StatusCode::INTERNAL_SERVER_ERROR, "Could not ask the agent for its models."),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_project_role_or_an_open_card_holds_on_to_its_agent_and_model() {
        let d = agent::tests::tmp("agentedit-used");
        fs::create_dir_all(d.join("alpha")).unwrap();
        let mut store = projects::Store::default();
        projects::add(&mut store, "Alpha", d.join("alpha").to_str().unwrap(), "").unwrap();
        store.projects[0].roles.builder = "coder/big".into();
        let b = board::Board::load(d.join("board.json"), "127.0.0.1:1");
        let open = b.add("Fix it", "other/small", None, false);
        b.add("Old", "coder/plain", None, false);
        let mut cards = b.cards();
        cards[0].model = Some("local/m1".into());
        cards[1].column = board::Column::Done;
        assert_eq!(used_elsewhere(&store, &cards, "coder", Some("big")), ["the builder of Alpha"]);
        assert_eq!(used_elsewhere(&store, &cards, "coder", None), ["the builder of Alpha"], "a done card holds nothing");
        assert_eq!(used_elsewhere(&store, &cards, "local", None), [format!("card {}", open.id)], "a card's model server counts too");
        assert!(used_elsewhere(&store, &cards, "coder", Some("plain")).is_empty());
        let _ = fs::remove_dir_all(d);
    }

    fn req(op: &str, f: impl FnOnce(&mut Req)) -> Req {
        let mut r = Req { op: op.into(), ..Default::default() };
        f(&mut r);
        r
    }

    fn file_with_unknown_fields(d: &Path) -> std::path::PathBuf {
        let p = d.join("agents.json");
        let text = r#"{
  "idea": "coder/small",
  "theme": {"kept": [1, 2]},
  "agents": [
    {"name": "coder", "command": ["claude", "-p"], "model_flag": "--model", "future_field": "stays",
     "models": [{"name": "small", "id": "haiku", "in_per_mtok": 1.0, "note": "stays too"}, {"name": "plain"}]}
  ]
}
"#;
        fs::write(&p, text).unwrap();
        p
    }

    #[test]
    fn a_change_keeps_every_unknown_field_and_the_first_copy_is_made_once() {
        let d = crate::agent::tests::tmp("edit-keep");
        let p = file_with_unknown_fields(&d);
        let before = fs::read(&p).unwrap();
        let first = p.with_extension("json.first.bak");
        assert!(!first.exists(), "no copy before a change");
        change(&p, &req("set_model", |r| (r.agent, r.model, r.name, r.id) = ("coder".into(), "plain".into(), "plain".into(), "sonnet".into()))).unwrap();
        assert_eq!(fs::read(&first).unwrap(), before, "the copy is the file as it was");
        let v: Value = serde_json::from_slice(&fs::read(&p).unwrap()).unwrap();
        assert_eq!(v["theme"], json!({"kept": [1, 2]}));
        assert_eq!(v["agents"][0]["future_field"], "stays");
        assert_eq!(v["agents"][0]["models"][0], json!({"name": "small", "id": "haiku", "in_per_mtok": 1.0, "note": "stays too"}));
        assert_eq!(v["agents"][0]["models"][1], json!({"name": "plain", "id": "sonnet"}));
        // a second and a third change leave the first copy alone
        change(&p, &req("set_model", |r| (r.agent, r.model, r.name) = ("coder".into(), "plain".into(), "plain".into()))).unwrap();
        change(&p, &req("set_model", |r| (r.agent, r.name, r.id) = ("coder".into(), "big".into(), "opus".into()))).unwrap();
        assert_eq!(fs::read(&first).unwrap(), before, "made once");
        let now = Config::load(&p).unwrap();
        assert_eq!(now.agents[0].models.len(), 3);
        assert_eq!(now.agents[0].models[1].id, None, "an empty id is the agent's own default");
        assert!(!p.with_extension("json.new").exists(), "no temporary file is left");
        let _ = fs::remove_dir_all(d);
    }

    #[test]
    fn bad_input_is_refused_with_a_plain_message_and_the_file_stays() {
        let d = crate::agent::tests::tmp("edit-bad");
        let p = file_with_unknown_fields(&d);
        let before = fs::read(&p).unwrap();
        let bad: Vec<(Req, &str)> = vec![
            (req("add_custom", |r| (r.name, r.command) = ("".into(), "tool -p".into())), "Give the agent a name"),
            (req("add_custom", |r| (r.name, r.command) = ("a/b".into(), "tool -p".into())), "letters, digits"),
            (req("add_custom", |r| (r.name, r.command) = ("shell".into(), "tool -p".into())), "uses itself"),
            (req("add_custom", |r| (r.name, r.command) = ("coder".into(), "tool -p".into())), "already in your list"),
            (req("add_custom", |r| (r.name, r.command) = ("tool".into(), "  ".into())), "Write the command"),
            (req("add_custom", |r| (r.name, r.command) = ("tool".into(), "tool\n-p".into())), "one line"),
            (req("add_custom", |r| (r.name, r.command) = ("tool".into(), "--oops".into())), "starts with a program"),
            (req("add_custom", |r| (r.name, r.command, r.flag) = ("tool".into(), "tool".into(), "model".into())), "starts with a dash"),
            (req("add_custom", |r| (r.name, r.command, r.terminal) = ("tool".into(), "tool".into(), "a\u{0}b".into())), "one line"),
            (req("add_catalogue", |r| r.bin = "no-such-agent".into()), "not in hi.ai's list"),
            (req("add_catalogue", |r| r.bin = "claude".into()), "already in your list as coder"),
            (req("add_catalogue", |r| r.bin = "mini".into()), "no one-shot form"),
            (req("set_model", |r| (r.agent, r.name, r.id) = ("coder".into(), "x".into(), "two words".into())), "no spaces"),
            (req("set_model", |r| (r.agent, r.name, r.id) = ("coder".into(), "x".into(), "-m".into())), "does not start with a dash"),
            (req("set_model", |r| (r.agent, r.name) = ("coder".into(), "small".into())), "already has a model called small"),
            (req("set_model", |r| (r.agent, r.name) = ("coder".into(), "x/y".into())), "letters, digits"),
            (req("set_model", |r| (r.agent, r.model, r.name) = ("coder".into(), "gone".into(), "gone".into())), "no model called gone"),
            (req("set_model", |r| (r.agent, r.name) = ("nobody".into(), "x".into())), "no agent called nobody"),
            (req("set_flag", |r| (r.agent, r.flag) = ("coder".into(), "".into())), "have an id"),
            (req("set_flag", |r| (r.agent, r.flag) = ("coder".into(), "--a b".into())), "one word"),
            (req("remove_model", |r| (r.agent, r.model) = ("coder".into(), "small".into())), "model for: Idea box"),
            (req("remove_agent", |r| r.agent = "coder".into()), "agent for: Idea box"),
            (req("remove_agent", |r| r.agent = "nobody".into()), "no agent called nobody"),
            (req("remove_model", |r| (r.agent, r.model) = ("coder".into(), "gone".into())), "no model called gone"),
            (req("burn", |_| {}), "does not know the change"),
        ];
        for (r, said) in &bad {
            let e = change(&p, r).unwrap_err();
            assert!(e.contains(said), "{} gave {e:?}, wanted {said:?}", r.op);
        }
        assert_eq!(fs::read(&p).unwrap(), before, "a refused change writes nothing");
        assert!(!p.with_extension("json.first.bak").exists(), "and keeps no copy");
        // the last model of an agent stays: remove the agent instead
        let one = d.join("one.json");
        fs::write(&one, r#"{"agents": [{"name": "t", "command": ["t"], "models": [{"name": "m"}]}]}"#).unwrap();
        assert!(change(&one, &req("remove_model", |r| (r.agent, r.model) = ("t".into(), "m".into()))).unwrap_err().contains("at least one model"));
        // a file that is not JSON is not touched either
        fs::write(&one, "{ nope").unwrap();
        assert!(change(&one, &req("remove_agent", |r| r.agent = "t".into())).unwrap_err().contains("not valid JSON"));
        assert_eq!(fs::read_to_string(&one).unwrap(), "{ nope");
        let _ = fs::remove_dir_all(d);
    }

    #[test]
    fn a_catalogue_agent_comes_from_the_catalogue_and_a_model_id_needs_the_flag() {
        let d = crate::agent::tests::tmp("edit-cat");
        let p = d.join("agents.json");
        // no file yet: the first add makes it
        change(&p, &req("add_catalogue", |r| r.bin = "claude".into())).unwrap();
        change(&p, &req("add_catalogue", |r| r.bin = "qwen".into())).unwrap();
        let c = Config::load(&p).unwrap();
        let (claude, qwen) = (c.agent("claude").unwrap(), c.agent("qwen").unwrap());
        assert_eq!((claude.model_flag.as_str(), claude.hooks.as_deref()), ("--model", Some("claude")), "the checked starter");
        assert_eq!(qwen.command, ["qwen", "-p"], "from the catalogue's one-shot line");
        assert_eq!((qwen.model_flag.as_str(), qwen.models.len(), qwen.models[0].id.clone()), ("", 1, None), "no flag the catalogue did not confirm");
        // qwen has no flag, so no id until the person sets one
        let set = |r: &mut Req| (r.agent, r.name, r.id) = ("qwen".into(), "big".into(), "qwen3-coder".into());
        assert!(change(&p, &req("set_model", set)).unwrap_err().contains("no model flag"));
        change(&p, &req("set_flag", |r| (r.agent, r.flag) = ("qwen".into(), "-m".into()))).unwrap();
        change(&p, &req("set_model", set)).unwrap();
        let c = Config::load(&p).unwrap();
        assert_eq!(c.resolve("qwen/big").unwrap().command, ["qwen", "-p", "-m", "qwen3-coder"], "the id is what the program is given");
        // a custom command
        change(&p, &req("add_custom", |r| (r.name, r.command, r.terminal, r.flag) = ("mine".into(), "tool --print 'a b'".into(), "tool".into(), "--model".into()))).unwrap();
        let c = Config::load(&p).unwrap();
        assert_eq!(c.agent("mine").unwrap().command, ["tool", "--print", "a b"]);
        assert_eq!(c.agent("mine").unwrap().interactive.as_deref(), Some(&["tool".to_string()][..]));
        // every catalogue agent that can be added builds an entry that loads
        for cli in catalog::all() {
            if let Ok(e) = entry_for(&cli) {
                let cfg: Config = serde_json::from_value(json!({"agents": [e]})).unwrap();
                assert!(cfg.resolve(&format!("{}/default", cli.bin)).is_ok(), "{}", cli.bin);
            }
        }
        let _ = fs::remove_dir_all(d);
    }

    #[test]
    fn an_effort_reaches_only_an_agent_that_takes_it_and_shows_with_the_makers_model_name() {
        let d = crate::agent::tests::tmp("agentedit-effort");
        let p = d.join("agents.json");
        fs::write(
            &p,
            json!({"agents": [
            {"name": "coder", "command": ["claude", "-p"], "interactive": ["claude"], "model_flag": "--model", "models": [{"name": "small", "id": "haiku"}]},
            {"name": "helper", "command": ["hermes", "chat"], "models": [{"name": "default"}]}]})
            .to_string(),
        )
        .unwrap();
        let set = |agent: &str, model: &str, id: &str, effort: &str| {
            let (agent, model, id, effort) = (agent.to_string(), model.to_string(), id.to_string(), effort.to_string());
            req("set_model", move |r| (r.agent, r.model, r.name, r.id, r.effort) = (agent, model.clone(), model, id, effort))
        };
        change(&p, &set("coder", "small", "haiku", "high")).unwrap();
        assert_eq!(Config::load(&p).unwrap().resolve_interactive("coder/small").unwrap().command, ["claude", "--model", "haiku", "--effort", "high"]);
        assert!(change(&p, &set("coder", "small", "haiku", "huge")).unwrap_err().contains("takes the effort low, medium, high, xhigh, max, not huge"));
        assert!(change(&p, &set("helper", "default", "", "high")).unwrap_err().contains("has not checked an effort flag for hermes"));
        let e = entries(&Config::load(&p).unwrap(), OsStr::new(""));
        assert_eq!((e[0]["models"][0]["shows"].as_str(), e[0]["models"][0]["effort"].as_str(), e[0]["efforts"][0].as_str()), (Some("Haiku 5.5, effort high"), Some("high"), Some("low")));
        assert!(e[0]["models"][0]["about"].as_str().unwrap().contains("by Anthropic"));
        assert_eq!(e[1]["efforts"], Value::Null);
        // no effort: the flag goes again and the agent runs at its own default
        change(&p, &set("coder", "small", "haiku", "")).unwrap();
        assert_eq!(Config::load(&p).unwrap().resolve_interactive("coder/small").unwrap().command, ["claude", "--model", "haiku"]);
        let _ = fs::remove_dir_all(d);
    }

    #[test]
    fn the_page_shows_the_real_name_and_the_real_model_id_or_says_it_is_the_agents_own() {
        let cfg: Config = serde_json::from_value(json!({
            "idea": "a/small", "judge": "a",
            "agents": [
                {"name": "a", "command": ["/usr/local/bin/claude", "-p"], "model_flag": "--model", "interactive": ["claude"],
                 "models": [{"name": "small", "id": "haiku"}, {"name": "default"}]},
                {"name": "b", "command": ["codex.exe", "exec"], "models": [{"name": "default"}, {"name": "pinned", "id": "gpt-x"}]},
                {"name": "c", "command": ["my-own-tool"], "models": [{"name": "default"}]}
            ]
        }))
        .unwrap();
        let e = entries(&cfg, OsStr::new(""));
        assert_eq!((e[0]["real"].as_str(), e[0]["program"].as_str()), (Some("Claude Code"), Some("claude")));
        assert_eq!(e[1]["real"], "Codex CLI");
        assert_eq!(e[2]["real"], Value::Null, "a program hi.ai does not list gets no invented name");
        assert_eq!((e[0]["models"][0]["runs"].as_str(), e[0]["models"][0]["id"].as_str()), (Some("haiku"), Some("haiku")));
        assert_eq!(e[0]["models"][1]["runs"], Value::Null, "no id: the agent's own default");
        // an id with no model flag is never given to the program, so the page must not show it as the model
        assert_eq!((e[1]["models"][1]["runs"].clone(), e[1]["models"][1]["not_passed"].clone()), (Value::Null, json!(true)));
        assert_eq!(e[0]["models"][0]["jobs"], json!(["Idea box"]));
        assert_eq!(e[0]["jobs"], json!(["Idea box", "Reports"]));
        assert_eq!((e[0]["terminal"].clone(), e[1]["terminal"].clone(), e[2]["found"].clone()), (json!(true), json!(false), json!(false)));
        assert_eq!(e[0]["lists_models"], json!(false));
        // what the catalogue offers: each with the entry that runs it now
        let cat = catalogue(&cfg, OsStr::new(""));
        let of = |bin: &str| cat.iter().find(|c| c["bin"] == bin).cloned();
        assert_eq!((of("claude").unwrap()["listed"].clone(), of("claude").unwrap()["flag"].clone(), of("claude").unwrap()["lists_models"].clone()), (json!("a"), json!("--model"), json!(false)));
        assert_eq!((of("opencode").unwrap()["lists_models"].clone(), of("pi").unwrap()["lists_models"].clone()), (json!(true), json!(true)));
        assert_eq!((of("qwen").unwrap()["listed"].clone(), of("qwen").unwrap()["flag"].clone()), (Value::Null, json!("")));
        assert!(of("mini").is_none(), "an agent with no one-shot form is not offered");
    }

    #[test]
    fn a_renamed_model_keeps_its_job_and_the_list_is_read_again_from_the_file_every_time() {
        let d = crate::agent::tests::tmp("edit-sync");
        let p = file_with_unknown_fields(&d);
        change(&p, &req("set_model", |r| (r.agent, r.model, r.name, r.id) = ("coder".into(), "small".into(), "tiny".into(), "haiku".into()))).unwrap();
        let c = Config::load(&p).unwrap();
        assert_eq!(c.idea, "coder/tiny", "the idea box follows the new name");
        assert!(c.resolve("coder/tiny").is_ok() && c.resolve("coder/small").is_err());
        // a change made behind the page's back (an editor, Setup) shows on the next read: nothing is kept in between
        let cfg = |p: &Path| Config::load(p).unwrap();
        let names = |c: &Config| c.agents.iter().map(|a| a.name.clone()).collect::<Vec<_>>();
        assert_eq!(names(&cfg(&p)), ["coder"]);
        setup::set_role(&p, "judge", "coder/plain").unwrap();
        change(&p, &req("add_custom", |r| (r.name, r.command) = ("second".into(), "tool -p".into()))).unwrap();
        assert_eq!(names(&cfg(&p)), ["coder", "second"]);
        change(&p, &req("remove_agent", |r| r.agent = "second".into())).unwrap();
        assert_eq!(names(&cfg(&p)), ["coder"]);
        assert_eq!(cfg(&p).judge, "coder/plain");
        let _ = fs::remove_dir_all(d);
    }

    /// the pages: what they say about models, the question before a removal, and no page keeping the list by itself
    #[test]
    fn the_pages_show_real_values_ask_before_removing_and_keep_no_copy_of_the_list() {
        let web = Path::new(env!("CARGO_MANIFEST_DIR")).join("web");
        let text = |f: &str| fs::read_to_string(web.join(f)).unwrap_or_default();
        let agents = text("agents.html");
        assert!(agents.contains("the agent's own default") && agents.contains("fetch('/agents/change'") && agents.contains("fetch('/agents.json')"));
        let lower = agents.to_lowercase();
        for nick in ["haiku", "sonnet", "opus", "gpt-", "gemini-"] {
            assert!(!lower.contains(nick), "the page names a model of its own: {nick}");
        }
        // every removal asks first
        for op in ["remove_agent", "remove_model"] {
            let at = agents.find(&format!("op: '{op}'")).unwrap_or_else(|| panic!("no {op} in the page"));
            assert!(agents[..at].rfind("hiaiAsk(").is_some_and(|q| at - q < 600), "{op} is sent without a question");
        }
        // the Board rebuilds its agent picker when a name changes, not only when the count does
        let board = text("board.html");
        assert!(board.contains("want.some(") && !board.contains("if (sel.options.length !== data.agents.length) {"));
        // each page that lists agents asks the server on every load; none writes the list into the browser
        assert!(text("idea.html").contains("fetch('/board.json')") && board.contains("fetch('/board.json')") && text("setup.html").contains("fetch('/setup/connections.json')"));
        for f in std::fs::read_dir(&web).unwrap().flatten().map(|f| f.path()).filter(|f| f.extension().is_some_and(|e| e == "html" || e == "js")) {
            for line in fs::read_to_string(&f).unwrap_or_default().lines().filter(|l| l.contains("setItem(") || l.contains("store.set(")) {
                assert!(!line.to_lowercase().contains("agents"), "{f:?} keeps the agent list in the browser: {line}");
            }
        }
    }

    #[test]
    fn agents_page_offers_model_lookup_with_datalist() {
        let agents = fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("web/agents.html")).unwrap();
        assert!(agents.contains("fetch('/agents/models.json?bin='"), "missing /agents/models.json fetch");
        assert!(agents.contains("el('datalist')") && agents.contains("setAttribute('list'"), "missing datalist binding");
        assert!(agents.contains("lists_models") && agents.contains("for its models"), "missing button condition/label");
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn models_route_lists_ids_and_reports_errors_honestly() {
        let d = crate::agent::tests::tmp("models-route");
        let bin_dir = d.join("bin");
        fs::create_dir_all(&bin_dir).unwrap();
        crate::write_script(&bin_dir.join("opencode"), "#!/bin/sh\n[ \"$1\" = --version ] && echo 'opencode 1.0.0' && exit 0\necho opencode/big-pickle\necho opencode/small\n");
        crate::write_script(&bin_dir.join("pi"), "#!/bin/sh\n[ \"$1\" = --version ] && echo 'pi 1.0.0' && exit 0\necho 'provider   model   context'\necho 'local-arc  arc-qwen38  65.5K'\n");
        crate::write_script(
            &bin_dir.join("agy"),
            "#!/bin/sh\n[ \"$1\" = --version ] && echo 'agy 1.0.0' && exit 0\necho 'Fetching available models...'\necho 'Error: Please sign in to view available models.' >&2\nexit 1\n",
        );
        crate::write_script(&bin_dir.join("crush"), "#!/bin/sh\n[ \"$1\" = --version ] && echo 'crush 1.0.0' && exit 0\nexit 1\n");
        crate::write_script(&bin_dir.join("cursor-agent"), "#!/bin/sh\n[ \"$1\" = --version ] && echo 'cursor-agent 1.0.0' && exit 0\nsleep 1\n");
        let fake_path = std::env::join_paths([&bin_dir]).unwrap();

        let oc = models_for("opencode", &fake_path).unwrap();
        assert_eq!((oc["bin"].as_str(), oc["command"].as_str(), oc["count"].as_u64()), (Some("opencode"), Some("opencode models"), Some(2)));
        assert_eq!(oc["ids"], json!(["opencode/big-pickle", "opencode/small"]));

        let pi = models_for("pi", &fake_path).unwrap();
        assert_eq!((pi["command"].as_str(), pi["ids"].clone()), (Some("pi --list-models"), json!(["local-arc/arc-qwen38"])));

        let agy = models_for("agy", &fake_path).unwrap();
        assert_eq!((agy["command"].as_str(), agy["error"].as_str()), (Some("agy models"), Some("Error: Please sign in to view available models.")));

        let crush = models_for("crush", &fake_path).unwrap();
        assert_eq!(crush["error"], "It printed nothing.");

        let slow = models_for_in("cursor-agent", &fake_path, Duration::from_millis(50)).unwrap();
        assert_eq!(slow["error"], "No answer in 30 seconds.");

        let missing = models_for("opencode", OsStr::new("")).unwrap();
        assert_eq!(missing["error"], "opencode is not installed on this computer.");

        let none = models_for("claude", &fake_path).unwrap();
        assert!(none["none"].as_str().unwrap().contains("Claude Code has no command that lists its models."));

        assert_eq!(models_for("no-such-agent", &fake_path), Err(StatusCode::BAD_REQUEST));

        let app = Arc::new(App {
            graph: serde_json::from_str(crate::DEFAULT_GRAPH).unwrap(),
            brain: crate::Brain::Dry(Duration::ZERO),
            run: Default::default(),
            files: agent::Files { config: d.join("agents.json"), log: d.join("log.jsonl") },
            usage: Default::default(),
            board: Arc::new(board::Board::load(d.join("board.json"), "127.0.0.1:1")),
            phone: Default::default(),
        });
        let mut bad_origin = HeaderMap::new();
        bad_origin.insert(axum::http::header::ORIGIN, "https://evil.example".parse().unwrap());
        let blocked = models_route(State(app.clone()), bad_origin, Query(ModelsQuery { bin: "claude".into() })).await;
        assert_eq!(blocked.status(), StatusCode::FORBIDDEN);

        let bad_bin = models_route(State(app.clone()), HeaderMap::new(), Query(ModelsQuery { bin: "no-such".into() })).await;
        assert_eq!(bad_bin.status(), StatusCode::BAD_REQUEST);

        let ok = models_route(State(app), HeaderMap::new(), Query(ModelsQuery { bin: "claude".into() })).await;
        assert_eq!(ok.status(), StatusCode::OK);
        let body: Value = serde_json::from_slice(&axum::body::to_bytes(ok.into_body(), 1 << 16).await.unwrap()).unwrap();
        assert!(body["none"].as_str().unwrap().contains("Claude Code has no command"));
        let _ = fs::remove_dir_all(d);
    }
}
