//! S96: a test set per project, and the runs that score the harness with it.
//! A task is a name and a text. A run cuts one starting commit for all its tasks, checks that commit once (the baseline),
//! then runs the project's builder on each task in a test card (see Card::test), lets the automatic rounds work and records
//! whether the project's check passed, in how many rounds, how long it took and how many tokens the agent reports.
//! hi.ai keeps the tasks and the runs in its own data folder, never in the person's repository. A run's worktree and branch
//! are made inside the repository's own .git and .hi-ai folders and are removed again when the outcome is written; what stays
//! in the person's repository afterwards is the line `/.hi-ai/` in .git/info/exclude and an empty .hi-ai/worktrees folder.

use super::*;
use std::collections::BTreeMap;

pub const MAX_TASKS: usize = 12;
const NAME_CHARS: usize = 60;
const LABEL_CHARS: usize = 60;
/// one task's whole session, the checks and rounds included
const TASK_LIMIT: Duration = Duration::from_secs(30 * 60);
const KEEP_RUNS: usize = 40;

/// text from a person or an agent: control characters out (they would reach a terminal), a name or label on one line
pub fn clean(s: &str, line: bool) -> String {
    let t: String = s.chars().map(|c| if line && c.is_whitespace() { ' ' } else { c }).filter(|c| !c.is_control() || (!line && matches!(c, '\n' | '\t'))).collect();
    t.trim().to_string()
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Task {
    pub id: String,
    pub name: String,
    pub task: String,
}

fn fields(name: &str, task: &str) -> Result<(String, String), String> {
    let (n, t) = (clean(name, true), clean(task, false));
    if n.is_empty() || n.chars().count() > NAME_CHARS {
        return Err(format!("The name must be 1 to {NAME_CHARS} characters."));
    }
    if t.is_empty() || t.chars().count() > MAX_TASK_CHARS {
        return Err(format!("The task must be 1 to {MAX_TASK_CHARS} characters."));
    }
    Ok((n, t))
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    Passed,
    Failed,
    Stopped,
    TimedOut,
    Error,
    /// the check already passes on the starting commit, so the task cannot tell anything
    NotTelling,
    NotRun,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Outcome {
    pub task_id: String,
    pub name: String,
    pub status: Status,
    /// how many times a failing check was sent back to the agent
    pub rounds: u32,
    pub ms: u64,
    /// none when the agent's session could not be read, never a zero
    pub tokens: Option<u64>,
    /// the commit the check ran on
    pub commit: Option<String>,
    pub note: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Baseline {
    pub ok: bool,
    pub ms: u64,
    pub exit: Option<i32>,
    pub timed_out: bool,
    pub stopped: bool,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Mark {
    pub name: String,
    pub sha256: String,
    pub size: u64,
}

/// what surrounded the model in a run
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct Harness {
    pub agent: String,
    pub model: Option<String>,
    pub rules: Vec<Mark>,
    pub skills: Vec<String>,
    /// rules and hooks that were switched on
    pub hooks: Vec<String>,
    /// start load switches that were off
    pub off: Vec<String>,
    pub auto_rounds: bool,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Run {
    pub id: String,
    pub project: String,
    pub label: String,
    pub started: i64,
    pub ended: Option<i64>,
    /// running, done, stopped or failed
    pub state: String,
    pub from: String,
    pub harness: Harness,
    pub baseline: Option<Baseline>,
    pub tasks: Vec<Outcome>,
    pub note: Option<String>,
}

fn sha256(b: &[u8]) -> String {
    ring::digest::digest(&ring::digest::SHA256, b).as_ref().iter().map(|x| format!("{x:02x}")).collect()
}

fn mark(name: &str, b: &[u8]) -> Mark {
    Mark { name: name.into(), sha256: sha256(b), size: b.len() as u64 }
}

/// the file as it is in a commit, which is what a card started from that commit shows its agent; none when the commit lacks it
fn committed(folder: &FsPath, from: &str, file: &str) -> Option<Vec<u8>> {
    let o = std::process::Command::new("git").arg("-C").arg(folder).args(["show", &format!("{from}:{file}")]).output().ok()?;
    o.status.success().then_some(o.stdout)
}

/// the harness of a run; `exe` is the agent's program, `claude_home` the agent's own settings folder. The project's rules
/// file is read from the start commit `from` (the working copy only when there is none), so an edit not yet committed
/// does not show as a difference the agent never saw.
pub fn harness_of(agent: &str, model: Option<&str>, exe: &str, folder: &FsPath, claude_home: &FsPath, auto_rounds: bool, from: Option<&str>) -> Harness {
    let mut rules: Vec<Mark> = vec![];
    let file = crate::agentsmd::rules_for_agent(Some(exe)).0;
    let text = match from {
        Some(c) => committed(folder, c, &file),
        None => fs::read(folder.join(&file)).ok(),
    };
    rules.extend(text.map(|b| mark("project rules file", &b)));
    if exe == "claude" {
        rules.extend(fs::read(claude_home.join("CLAUDE.md")).ok().map(|b| mark("your rules file", &b)));
    }
    let home = crate::budget::home_dir();
    let hermes = std::env::var_os("HERMES_HOME").map_or_else(|| home.join(".hermes"), PathBuf::from);
    let mut skills: Vec<String> = crate::skills::scan(&crate::skills::places(&home, claude_home, &hermes, Some(folder))).iter().filter_map(|s| s["name"].as_str().map(String::from)).collect();
    skills.sort();
    skills.dedup();
    Harness { agent: agent.into(), model: model.map(String::from), rules, skills, hooks: rules::on_ids(folder), off: crate::canvas::load_off(), auto_rounds }
}

type Sets = BTreeMap<String, Vec<Task>>;

impl Board {
    fn sets_path(&self) -> PathBuf {
        self.path.with_file_name("testsets.json")
    }

    fn runs_dir(&self) -> PathBuf {
        self.path.with_file_name("testruns")
    }

    /// reads, changes and writes the tasks of all projects in one step; a file that cannot be read is never overwritten
    fn change_sets<T>(&self, f: impl FnOnce(&mut Sets) -> Result<T, String>) -> Result<T, String> {
        let _one = self.sets_lock.lock().map_err(|_| "The test set file is locked by an earlier failure. Restart hi.ai.".to_string())?;
        let p = self.sets_path();
        let mut sets: Sets = match fs::read_to_string(&p) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Sets::new(),
            r => r.map_err(|e| e.to_string()).and_then(|t| serde_json::from_str(&t).map_err(|e| e.to_string())).map_err(|e| format!("{} could not be read: {e}", p.display()))?,
        };
        let out = f(&mut sets)?;
        fs::create_dir_all(p.parent().unwrap_or(&p)).map_err(|e| e.to_string())?;
        let tmp = p.with_extension("json.tmp");
        fs::write(&tmp, serde_json::to_string_pretty(&sets).unwrap_or_default()).and_then(|_| fs::rename(&tmp, &p)).map_err(|e| format!("The test set could not be saved: {e}"))?;
        Ok(out)
    }

    pub(crate) fn tasks_of(&self, project: &str) -> Vec<Task> {
        let _one = self.sets_lock.lock();
        fs::read_to_string(self.sets_path()).ok().and_then(|t| serde_json::from_str::<Sets>(&t).ok()).and_then(|mut s| s.remove(project)).unwrap_or_default()
    }

    pub(crate) fn add_task(&self, project: &str, name: &str, task: &str) -> Result<Task, String> {
        let (name, task) = fields(name, task)?;
        self.change_sets(|s| {
            let list = s.entry(project.to_string()).or_default();
            if list.len() >= MAX_TASKS {
                return Err(format!("A test set holds up to {MAX_TASKS} tasks, because each one is a full agent session."));
            }
            let n = list.iter().filter_map(|t| t.id.strip_prefix('t')?.parse::<u64>().ok()).max().unwrap_or(0) + 1;
            let t = Task { id: format!("t{n}"), name, task };
            list.push(t.clone());
            Ok(t)
        })
    }

    pub(crate) fn edit_task(&self, project: &str, id: &str, name: &str, task: &str) -> Result<Task, String> {
        let (name, task) = fields(name, task)?;
        self.change_sets(|s| {
            let t = s.get_mut(project).and_then(|l| l.iter_mut().find(|t| t.id == id)).ok_or("No such task.")?;
            (t.name, t.task) = (name, task);
            Ok(t.clone())
        })
    }

    pub(crate) fn remove_task(&self, project: &str, id: &str) -> Result<(), String> {
        self.change_sets(|s| {
            let l = s.get_mut(project).ok_or("No such task.")?;
            let n = l.len();
            l.retain(|t| t.id != id);
            if l.len() == n {
                return Err("No such task.".into());
            }
            Ok(())
        })
    }

    pub(crate) fn save_run(&self, run: &Run) {
        let d = self.runs_dir();
        let _ = fs::create_dir_all(&d);
        let (p, tmp) = (d.join(format!("{}.json", run.id)), d.join(format!("{}.json.tmp", run.id)));
        if fs::write(&tmp, serde_json::to_string_pretty(run).unwrap_or_default()).is_ok() {
            let _ = fs::rename(&tmp, &p);
        }
    }

    /// at load no run is going on: a record still "running" was cut off by a restart
    pub(crate) fn end_cut_off_runs(&self) {
        for e in fs::read_dir(self.runs_dir()).into_iter().flatten().flatten() {
            let Some(mut r) = fs::read(e.path()).ok().and_then(|b| serde_json::from_slice::<Run>(&b).ok()) else { continue };
            if r.state == "running" {
                r.state = "failed".into();
                r.ended = Some(now_secs());
                r.note = Some("hi.ai ended during this run".into());
                self.save_run(&r);
            }
        }
    }

    /// every record of one project, newest first
    fn all_runs(&self, project: &str) -> Vec<(PathBuf, Run)> {
        let mut v: Vec<(PathBuf, Run)> = fs::read_dir(self.runs_dir())
            .into_iter()
            .flatten()
            .flatten()
            .filter(|e| e.path().extension().is_some_and(|x| x == "json"))
            .filter_map(|e| Some((e.path(), serde_json::from_slice(&fs::read(e.path()).ok()?).ok()?)))
            .filter(|(_, r): &(PathBuf, Run)| r.project == project)
            .collect();
        v.sort_by(|(_, a), (_, b)| b.started.cmp(&a.started).then(b.id.len().cmp(&a.id.len())).then(b.id.cmp(&a.id)));
        v
    }

    /// the runs of one project, newest first, as many as are kept
    pub(crate) fn runs_of(&self, project: &str) -> Vec<Run> {
        self.all_runs(project).into_iter().take(KEEP_RUNS).map(|(_, r)| r).collect()
    }

    /// deletes the run files beyond the ones kept; a running record is the newest, so it stays
    pub(crate) fn prune_runs(&self, project: &str) {
        for (p, _) in self.all_runs(project).into_iter().skip(KEEP_RUNS) {
            let _ = fs::remove_file(p);
        }
    }

    fn next_run_id(&self) -> String {
        let n = fs::read_dir(self.runs_dir()).into_iter().flatten().flatten().filter_map(|e| e.file_name().to_str()?.strip_prefix('r')?.strip_suffix(".json")?.parse::<u64>().ok()).max().unwrap_or(0);
        format!("r{}", n + 1)
    }

    /// the stop signal of the run that is going on
    pub(crate) fn stop_test_run(&self) -> bool {
        self.test_run.lock().unwrap().as_ref().is_some_and(|s| s.send(true).is_ok())
    }
}

/// clears the run slot when the run ends, however it ends
struct Slot(Arc<Board>);

impl Drop for Slot {
    fn drop(&mut self) {
        *self.0.test_run.lock().unwrap() = None;
    }
}

/// everything a run needs, taken once at its start
pub(crate) struct Plan {
    pub project: projects::Project,
    pub folder: String,
    pub agent: String,
    pub exe: String,
    pub model: Option<String>,
    pub tasks: Vec<Task>,
    pub task_limit: Duration,
    pub check_timeout: Duration,
    pub claude_home: PathBuf,
}

/// why a run cannot start for this project, or what it would use; the page shows the same words
pub(crate) fn prepare(app: &App, project_id: &str, model: Option<&str>, projects_path: &FsPath) -> Result<Plan, String> {
    let store = projects::load(projects_path);
    let p = store.projects.iter().find(|p| p.id == project_id).cloned().ok_or("No such project.")?;
    let folder = projects::expand(&p.folder).display().to_string();
    if !FsPath::new(&folder).is_dir() {
        return Err("The project's folder is not on this computer.".into());
    }
    if p.check_command.trim().is_empty() {
        return Err("This project has no check command. The check is the score, so set it on the Projects page first.".into());
    }
    let agent = p.roles.builder.trim().to_string();
    if agent.is_empty() {
        return Err("This project has no builder. Set one on the Projects page.".into());
    }
    let cfg = agent::Config::load(&app.files.config)?;
    let spec = cfg.resolve_interactive(&agent)?;
    let exe = exe_of(&spec.command);
    if spec.hooks.is_none() {
        return Err(format!("{exe} does not tell hi.ai when it finishes a turn, so a run could not score it. It would wait for ever. Pick a builder with hooks, such as Claude Code."));
    }
    if !p.auto_rounds {
        return Err("Automatic rounds are off for this project. A run needs them to send a failing check back.".into());
    }
    let model = model.map(str::trim).filter(|m| !m.is_empty()).map(String::from);
    if let Some(m) = &model {
        if !steers(&spec) {
            return Err(format!("{exe} reads its model from its own settings, so hi.ai cannot put it on a model server."));
        }
        model_known(&cfg, m)?;
    }
    let tasks = app.board.tasks_of(&p.id);
    if tasks.is_empty() {
        return Err("This project has no tasks in its test set yet.".into());
    }
    Ok(Plan { project: p, folder, agent, exe, model, tasks, task_limit: TASK_LIMIT, check_timeout: CHECK_TIMEOUT, claude_home: crate::budget::claude_home() })
}

pub(crate) struct Start {
    pub label: String,
    pub from: Option<String>,
}

/// starts a run in the background; one at a time
pub(crate) fn start_run(app: &Arc<App>, plan: Plan, req: Start) -> Result<Run, Reply> {
    let b = app.board.clone();
    let from = match req.from.as_deref().map(str::trim).filter(|f| !f.is_empty()) {
        Some(f) => work::resolve_commit(&plan.folder, f).map_err(|e| fail(StatusCode::BAD_REQUEST, e))?,
        None => work::head(FsPath::new(&plan.folder)).ok_or_else(|| fail(StatusCode::BAD_REQUEST, "This folder has no commit to start from."))?,
    };
    let (tx, rx) = tokio::sync::watch::channel(false);
    {
        let mut slot = b.test_run.lock().unwrap();
        if slot.is_some() {
            return Err(fail(StatusCode::CONFLICT, "A test run is going on. Only one runs at a time."));
        }
        *slot = Some(tx);
    }
    let slot = Slot(b.clone());
    let id = b.next_run_id();
    let label = clean(&req.label, true).chars().take(LABEL_CHARS).collect::<String>();
    let harness = harness_of(&plan.agent, plan.model.as_deref(), &plan.exe, FsPath::new(&plan.folder), &plan.claude_home, plan.project.auto_rounds, Some(&from));
    let run = Run {
        label: if label.is_empty() { id.clone() } else { label },
        id,
        project: plan.project.id.clone(),
        started: now_secs(),
        ended: None,
        state: "running".into(),
        from,
        harness,
        baseline: None,
        tasks: plan.tasks.iter().map(|t| Outcome { task_id: t.id.clone(), name: t.name.clone(), status: Status::NotRun, rounds: 0, ms: 0, tokens: None, commit: None, note: None }).collect(),
        note: None,
    };
    b.save_run(&run);
    let first = run.clone();
    let app = app.clone();
    tokio::spawn(async move {
        execute(app, plan, run, rx, slot).await;
    });
    Ok(first)
}

fn reason(r: &Reply) -> String {
    r.1 .0["error"].as_str().unwrap_or("it failed").to_string()
}

async fn execute(app: Arc<App>, plan: Plan, mut run: Run, mut stop: tokio::sync::watch::Receiver<bool>, slot: Slot) {
    let b = app.board.clone();
    let base = baseline(&b, &plan, &run, &stop).await;
    let stopped = |s: &tokio::sync::watch::Receiver<bool>| *s.borrow();
    match base {
        Err(e) => {
            run.note = Some(format!("The check could not run on the starting commit: {e}"));
            run.state = "failed".into();
        }
        Ok(bl) => {
            let ok = bl.ok;
            let cut = bl.timed_out;
            run.baseline = Some(bl);
            b.save_run(&run);
            if cut {
                // no verdict from the starting commit, so no task could be scored against it
                run.note = Some("The check ran out of time on the starting commit, so no task was run.".into());
                run.state = "failed".into();
            } else if ok {
                // shortcut: one check for the whole project, so a pass here means no task can tell anything; they are not run, which saves the tokens
                run.tasks.iter_mut().for_each(|o| o.status = Status::NotTelling);
                run.note = Some("The check already passes on the starting commit, so no task was run.".into());
            } else if !stopped(&stop) {
                for (i, t) in plan.tasks.iter().enumerate() {
                    if stopped(&stop) {
                        break;
                    }
                    run.tasks[i] = run_task(&app, &plan, &run, t, &mut stop).await;
                    b.save_run(&run);
                }
            }
            if run.state == "running" {
                run.state = if stopped(&stop) { "stopped" } else { "done" }.into();
            }
        }
    }
    // free the slot before the record says the run ended, so a stop or a new run never finds an ended run still going
    drop(slot);
    run.ended = Some(now_secs());
    b.save_run(&run);
    b.prune_runs(&run.project);
}

/// the check on the starting commit alone, in a worktree of its own
async fn baseline(b: &Arc<Board>, plan: &Plan, run: &Run, stop: &tokio::sync::watch::Receiver<bool>) -> Result<Baseline, String> {
    let card = b.add_test(&run.id, "baseline", &plan.agent, &plan.folder, None, &run.from);
    let id = card.id.clone();
    let made = {
        let (b, id) = (b.clone(), id.clone());
        tokio::task::spawn_blocking(move || b.test_tree(&id)).await.map_err(|e| e.to_string()).and_then(|r| r)
    };
    let res = match made {
        Ok(()) => match b.cards().into_iter().find(|c| c.id == id).as_ref().and_then(check_cwd) {
            Some(cwd) => Ok(run_check_cmd(&plan.project.check_command, &cwd, plan.check_timeout, stop.clone(), &rules::private_words()).await),
            None => Err("the worktree is not there".to_string()),
        },
        Err(e) => Err(e),
    };
    let gone = {
        let (b, id) = (b.clone(), id);
        tokio::task::spawn_blocking(move || b.remove_test_card(&id)).await.map_err(|e| e.to_string()).and_then(|r| r)
    };
    let r = res?;
    gone?;
    Ok(Baseline { ok: r.ok, ms: r.duration_ms, exit: r.exit, timed_out: r.timed_out, stopped: r.stopped })
}

impl Board {
    /// makes the worktree of a test card that is not started (the baseline), under the board's git lock
    fn test_tree(&self, id: &str) -> Result<(), String> {
        let _one = self.git_lock.lock().map_err(|_| POISONED_GIT_LOCK.to_string())?;
        let c = self.cards().into_iter().find(|c| c.id == id && c.test.is_some()).ok_or("No such test card.")?;
        let t = work::make_tree_from(c.folder.as_deref().unwrap_or_default(), id, c.from.as_deref())?.ok_or("The folder is not a git repository.")?;
        self.edit(|cards| {
            for c in cards.iter_mut().filter(|c| c.id == id) {
                (c.worktree, c.branch, c.repo, c.base) = (Some(t.path.clone()), Some(t.branch.clone()), Some(t.repo.clone()), Some(t.base.clone()));
            }
        });
        Ok(())
    }
}

/// one task in a test card: start, wait for the card to leave Running, read the outcome, end the agent, remove the card
async fn run_task(app: &Arc<App>, plan: &Plan, run: &Run, t: &Task, stop: &mut tokio::sync::watch::Receiver<bool>) -> Outcome {
    let b = app.board.clone();
    let mut o = Outcome { task_id: t.id.clone(), name: t.name.clone(), status: Status::Error, rounds: 0, ms: 0, tokens: None, commit: None, note: None };
    let id = b.add_test(&run.id, &t.task, &plan.agent, &plan.folder, plan.model.clone(), &run.from).id;
    let t0 = Instant::now();
    let mut why = None;
    match start(app, &id).await {
        Err(e) => o.note = Some(clean(&reason(&e), true)),
        Ok(()) => loop {
            if *stop.borrow() {
                why = Some(Status::Stopped);
                break;
            }
            if b.cards().iter().find(|c| c.id == id).is_none_or(|c| c.column != Column::Running) {
                break;
            }
            if t0.elapsed() > plan.task_limit {
                why = Some(Status::TimedOut);
                break;
            }
            tokio::select! {
                _ = tokio::time::sleep(Duration::from_millis(200)) => {}
                _ = stop.changed() => {}
            }
        },
    }
    // an agent that simply exits (one that runs a task and ends) sends no end of turn, so no check ran: run it once here;
    // a check its last turn started may still run, and is waited for the same way
    if why.is_none()
        && o.note.is_none()
        && (b.check_running(&id) || b.cards().iter().any(|c| c.id == id && c.check.is_none()) && b.start_check_with(&id, &projects::path(), plan.check_timeout, None).is_ok())
    {
        while b.check_running(&id) && t0.elapsed() < plan.task_limit + plan.check_timeout && !*stop.borrow() {
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
        if *stop.borrow() {
            why = Some(Status::Stopped);
        }
    }
    o.ms = t0.elapsed().as_millis() as u64;
    // a check still running ends with the run's end; the agent is stopped and given time to save what it left
    if why.is_some() {
        let _ = b.stop_check(&id).await;
    }
    if let Some(t) = b.term(&id) {
        t.stop().await;
    }
    let ended = Instant::now();
    while ended.elapsed() < Duration::from_secs(15) && b.cards().iter().any(|c| c.id == id && c.work_since.is_some()) {
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    if let Some(c) = b.cards().into_iter().find(|c| c.id == id) {
        o.rounds = c.rounds;
        o.commit = c.check.as_ref().and_then(|k| k.commit.clone());
        // work that could not be committed (no git name, say) leaves the check's commit at the start commit: say so, do not score it
        if let Some(n) = c.note.as_deref().filter(|n| n.contains("work could not be saved as a commit")) {
            o.note = Some(clean(n, true));
        }
        if o.note.is_none() {
            o.status = match (&why, &c.check) {
                (Some(s), _) => s.clone(),
                (None, Some(k)) if k.ok && !k.stopped => Status::Passed,
                _ => Status::Failed,
            };
            if why.is_none() && o.status == Status::Failed {
                o.note = Some(match &c.check {
                    Some(k) if k.timed_out => "The check ran past its time limit.".to_string(),
                    Some(_) => format!("The check still failed after {} rounds.", c.rounds),
                    None => "The agent ended before a check ran.".to_string(),
                });
            }
        }
        let (app2, c2) = (app.clone(), c.clone());
        o.tokens = tokio::task::spawn_blocking(move || {
            let src = session_source(&app2, &c2);
            match read_card_session(&src) {
                Ok(Ok(s)) => Some(s.fresh + s.cache_read + s.cache_new + s.output).filter(|n| *n > 0),
                _ => None,
            }
        })
        .await
        .ok()
        .flatten();
    }
    let gone = {
        let (b, id) = (b.clone(), id);
        tokio::task::spawn_blocking(move || b.remove_test_card(&id)).await.map_err(|e| e.to_string()).and_then(|r| r)
    };
    if let Err(e) = gone {
        o.note = Some(format!("The test worktree could not be removed: {}", clean(&e, true)));
    }
    o
}

// ---- routes ----

#[derive(Deserialize)]
pub struct ShowQ {
    project: String,
}

/// the test set, the runs and whether a run could start, for one project
pub async fn show(State(app): State<Arc<App>>, headers: HeaderMap, Query(q): Query<ShowQ>) -> Response {
    if let Err(r) = guard_read(&app, &headers) {
        return r.into_response();
    }
    let a = app.clone();
    let got = tokio::task::spawn_blocking(move || {
        let store = projects::load(&projects::path());
        let p = store.projects.iter().find(|p| p.id == q.project).cloned();
        let can = prepare(&a, &q.project, None, &projects::path());
        let (tasks, runs) = (a.board.tasks_of(&q.project), a.board.runs_of(&q.project));
        let running = a.board.test_run.lock().unwrap().is_some();
        json!({"project": p.map(|p| json!({"id": p.id, "name": p.name})), "tasks": tasks, "runs": runs, "max_tasks": MAX_TASKS, "running": running,
            "can_run": can.is_ok(), "why": can.as_ref().err(), "agent": can.as_ref().ok().map(|c| c.agent.clone()), "task_count": can.as_ref().map_or(0, |c| c.tasks.len())})
    })
    .await;
    got.map_or_else(|_| fail(StatusCode::INTERNAL_SERVER_ERROR, "The test set could not be read.").into_response(), |v| Json(v).into_response())
}

#[derive(Deserialize)]
pub struct TaskReq {
    project: String,
    #[serde(default)]
    id: String,
    #[serde(default)]
    name: String,
    #[serde(default)]
    task: String,
}

/// the project must be one of the saved ones
fn known(project: &str) -> Result<(), Reply> {
    projects::load(&projects::path()).projects.iter().any(|p| p.id == project).then_some(()).ok_or_else(|| fail(StatusCode::NOT_FOUND, "No such project."))
}

async fn task_change(app: Arc<App>, headers: HeaderMap, req: TaskReq, op: u8) -> Response {
    if let Err(r) = guard(&app, &headers) {
        return r.into_response();
    }
    let got = tokio::task::spawn_blocking(move || {
        known(&req.project).map_err(|r| (r.0, reason(&r)))?;
        let bad = |e: String| (StatusCode::BAD_REQUEST, e);
        match op {
            0 => app.board.add_task(&req.project, &req.name, &req.task).map(|t| json!(t)).map_err(bad),
            1 => app.board.edit_task(&req.project, &req.id, &req.name, &req.task).map(|t| json!(t)).map_err(bad),
            _ => app.board.remove_task(&req.project, &req.id).map(|_| json!({})).map_err(bad),
        }
    })
    .await;
    match got {
        Ok(Ok(v)) => Json(v).into_response(),
        Ok(Err((c, e))) => fail(c, e).into_response(),
        Err(_) => fail(StatusCode::INTERNAL_SERVER_ERROR, "The test set could not be saved.").into_response(),
    }
}

pub async fn task_add(State(app): State<Arc<App>>, headers: HeaderMap, Json(req): Json<TaskReq>) -> Response {
    task_change(app, headers, req, 0).await
}

pub async fn task_edit(State(app): State<Arc<App>>, headers: HeaderMap, Json(req): Json<TaskReq>) -> Response {
    task_change(app, headers, req, 1).await
}

pub async fn task_remove(State(app): State<Arc<App>>, headers: HeaderMap, Json(req): Json<TaskReq>) -> Response {
    task_change(app, headers, req, 2).await
}

#[derive(Deserialize)]
pub struct RunReq {
    project: String,
    #[serde(default)]
    label: String,
    #[serde(default)]
    from: Option<String>,
    #[serde(default)]
    model: Option<String>,
}

/// the person starts a run; it never starts by itself
pub async fn run_start(State(app): State<Arc<App>>, headers: HeaderMap, Json(req): Json<RunReq>) -> Response {
    if let Err(r) = guard(&app, &headers) {
        return r.into_response();
    }
    let a = app.clone();
    let got = tokio::task::spawn_blocking(move || {
        let plan = prepare(&a, &req.project, req.model.as_deref(), &projects::path()).map_err(|e| fail(StatusCode::CONFLICT, e))?;
        start_run(&a, plan, Start { label: req.label, from: req.from })
    })
    .await;
    match got {
        Ok(Ok(run)) => Json(run).into_response(),
        Ok(Err(r)) => r.into_response(),
        Err(_) => fail(StatusCode::INTERNAL_SERVER_ERROR, "The run could not start.").into_response(),
    }
}

pub async fn run_stop(State(app): State<Arc<App>>, headers: HeaderMap) -> Response {
    if let Err(r) = guard(&app, &headers) {
        return r.into_response();
    }
    if app.board.stop_test_run() {
        StatusCode::ACCEPTED.into_response()
    } else {
        fail(StatusCode::CONFLICT, "No test run is going on.").into_response()
    }
}

// ---- comparing two runs ----

fn list(v: &[String]) -> String {
    v.join(", ")
}

/// the Checker's test set area: for each project with a test set and a finished run, whether rules, skills or hooks differ now from
/// that run. Code only; it never starts a run (a run costs tokens).
pub(crate) fn stale(app: &App, projects_path: &FsPath) -> Vec<crate::checker::Finding> {
    let mut out = vec![];
    for p in projects::load(projects_path).projects {
        let (Ok(plan), Some(last)) = (prepare(app, &p.id, None, projects_path), app.board.runs_of(&p.id).into_iter().find(|r| r.state != "running")) else { continue };
        let mut now = last.clone();
        now.label = "now".into();
        now.harness = harness_of(&last.harness.agent, last.harness.model.as_deref(), &plan.exe, FsPath::new(&plan.folder), &plan.claude_home, last.harness.auto_rounds, Some("HEAD"));
        out.push(harness_finding(&p.name, &last, &now));
    }
    out
}

fn harness_finding(name: &str, last: &Run, now: &Run) -> crate::checker::Finding {
    let diff: Vec<String> = harness_diff(last, now).into_iter().filter(|d| !d.starts_with("The starting commit")).collect();
    if diff.is_empty() {
        crate::checker::f("testset", "ok", format!("{name}: rules, skills and hooks are the same as in the last test set run"), format!("run {} ({})", last.id, last.label))
    } else {
        crate::checker::f("testset", "warn", format!("{name}: run the test set again, the harness changed since run {}", last.id), diff.join(" "))
    }
}

/// what differed in the harness between two runs, as plain sentences; `a` and `b` are the runs' labels
pub fn harness_diff(a: &Run, b: &Run) -> Vec<String> {
    let (x, y) = (&a.harness, &b.harness);
    let (la, lb) = (format!("\"{}\"", a.label), format!("\"{}\"", b.label));
    let mut out = vec![];
    if a.from != b.from {
        out.push(format!("The starting commit was {} in {la} and {} in {lb}.", &a.from[..a.from.len().min(7)], &b.from[..b.from.len().min(7)]));
    }
    if x.agent != y.agent {
        out.push(format!("The agent was {} in {la} and {} in {lb}.", x.agent, y.agent));
    }
    if x.model != y.model {
        let m = |m: &Option<String>| m.clone().unwrap_or_else(|| "the agent's own".into());
        out.push(format!("The model was {} in {la} and {} in {lb}.", m(&x.model), m(&y.model)));
    }
    for r in x.rules.iter().chain(y.rules.iter().filter(|r| !x.rules.iter().any(|o| o.name == r.name))) {
        match (x.rules.iter().find(|o| o.name == r.name), y.rules.iter().find(|o| o.name == r.name)) {
            (Some(p), None) => out.push(format!("The {} was read in {la} only.", p.name)),
            (None, Some(q)) => out.push(format!("The {} was read in {lb} only.", q.name)),
            (Some(p), Some(q)) if p.sha256 != q.sha256 => out.push(format!("The {} changed: {} bytes in {la}, {} bytes in {lb}.", p.name, p.size, q.size)),
            _ => {}
        }
    }
    let set = |what: &str, p: &[String], q: &[String]| {
        let (only_a, only_b): (Vec<String>, Vec<String>) = (p.iter().filter(|s| !q.contains(s)).cloned().collect(), q.iter().filter(|s| !p.contains(s)).cloned().collect());
        let mut v = vec![];
        if !only_a.is_empty() {
            v.push(format!("{what} in {la} only: {}.", list(&only_a)));
        }
        if !only_b.is_empty() {
            v.push(format!("{what} in {lb} only: {}.", list(&only_b)));
        }
        v
    };
    out.extend(set("Skills", &x.skills, &y.skills));
    out.extend(set("Rules and hooks switched on", &x.hooks, &y.hooks));
    out.extend(set("Start load switches that were off", &x.off, &y.off));
    if x.auto_rounds != y.auto_rounds {
        out.push(format!("Automatic rounds were {} in {la} and {} in {lb}.", if x.auto_rounds { "on" } else { "off" }, if y.auto_rounds { "on" } else { "off" }));
    }
    out
}

/// what one run adds up to: tasks that passed of those that ran, rounds, time, and the tokens that could be read
fn totals(r: &Run) -> Value {
    let ran: Vec<&Outcome> = r.tasks.iter().filter(|o| !matches!(o.status, Status::NotRun | Status::NotTelling)).collect();
    let not_run = r.tasks.iter().filter(|o| matches!(o.status, Status::NotRun | Status::NotTelling)).count();
    let readable: Vec<u64> = ran.iter().filter_map(|o| o.tokens).collect();
    json!({"passed": ran.iter().filter(|o| o.status == Status::Passed).count(), "ran": ran.len(), "total": r.tasks.len(), "not_run": not_run, "rounds": ran.iter().map(|o| u64::from(o.rounds)).sum::<u64>(),
        "ms": ran.iter().map(|o| o.ms).sum::<u64>(), "tokens": (!readable.is_empty()).then(|| readable.iter().sum::<u64>()), "tokens_unreadable": ran.len() - readable.len()})
}

/// two runs side by side: the harness differences, a row per task, the totals
pub fn compare(a: &Run, b: &Run) -> Value {
    let mut ids: Vec<&str> = a.tasks.iter().map(|o| o.task_id.as_str()).collect();
    for o in &b.tasks {
        if !ids.contains(&o.task_id.as_str()) {
            ids.push(&o.task_id);
        }
    }
    let rows: Vec<Value> = ids
        .into_iter()
        .map(|id| {
            let (p, q) = (a.tasks.iter().find(|o| o.task_id == id), b.tasks.iter().find(|o| o.task_id == id));
            json!({"task_id": id, "name": p.or(q).map(|o| o.name.clone()), "a": p, "b": q})
        })
        .collect();
    let side = |r: &Run| json!({"id": r.id, "label": r.label, "state": r.state, "from": r.from, "started": r.started, "baseline": r.baseline, "totals": totals(r)});
    json!({"a": side(a), "b": side(b), "differences": harness_diff(a, b), "rows": rows})
}

#[derive(Deserialize)]
pub struct CompareQ {
    project: String,
    a: String,
    b: String,
}

/// two of the project's own runs, by the ids its list gave
pub async fn compare_route(State(app): State<Arc<App>>, headers: HeaderMap, Query(q): Query<CompareQ>) -> Response {
    if let Err(r) = guard_read(&app, &headers) {
        return r.into_response();
    }
    let got = tokio::task::spawn_blocking(move || {
        let runs = app.board.runs_of(&q.project);
        let pick = |id: &str| runs.iter().find(|r| r.id == id).cloned();
        match (pick(&q.a), pick(&q.b)) {
            (Some(a), Some(b)) => Ok(compare(&a, &b)),
            _ => Err(fail(StatusCode::NOT_FOUND, "No such run.")),
        }
    })
    .await;
    match got {
        Ok(Ok(v)) => Json(v).into_response(),
        Ok(Err(r)) => r.into_response(),
        Err(_) => fail(StatusCode::INTERNAL_SERVER_ERROR, "The runs could not be read.").into_response(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn board(tag: &str) -> Board {
        let d = std::env::temp_dir().join(format!("hiai-ts-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        Board::load(d.join("board.json"), "127.0.0.1:1")
    }

    #[test]
    fn text_loses_its_control_characters_and_names_stay_on_one_line() {
        assert_eq!(clean("a\u{1b}[2Jb\u{0}c\r\nd\te", false), "a[2Jbc\nd\te");
        assert_eq!(clean("  one\ntwo\u{7}  ", true), "one two");
        assert!(fields("", "x").is_err() && fields("n", "  ").is_err() && fields(&"n".repeat(61), "x").is_err());
        assert!(fields("n", &"x".repeat(MAX_TASK_CHARS + 1)).is_err());
    }

    #[test]
    fn a_run_cut_off_by_a_restart_is_marked_failed_on_load() {
        let b = board("cutoff");
        let run = |id: &str, state: &str| Run {
            id: id.into(),
            project: "p1".into(),
            label: id.into(),
            started: 1,
            ended: None,
            state: state.into(),
            from: "abc".into(),
            harness: harness_of("shell/default", None, "sh", FsPath::new("."), FsPath::new("."), false, None),
            baseline: None,
            tasks: vec![],
            note: None,
        };
        b.save_run(&run("r1", "running"));
        b.save_run(&run("r2", "done"));
        let again = Board::load(b.path.clone(), "127.0.0.1:1");
        let runs = again.runs_of("p1");
        let (r1, r2) = (runs.iter().find(|r| r.id == "r1").unwrap(), runs.iter().find(|r| r.id == "r2").unwrap());
        assert_eq!((r1.state.as_str(), r1.note.as_deref()), ("failed", Some("hi.ai ended during this run")));
        assert!(r1.ended.is_some() && r2.state == "done" && r2.note.is_none());
    }

    #[test]
    fn tasks_are_added_edited_removed_kept_and_limited() {
        let b = board("tasks");
        let a = b.add_task("p1", "First\u{1b}", "Do one\u{0}").unwrap();
        assert_eq!((a.id.as_str(), a.name.as_str(), a.task.as_str()), ("t1", "First", "Do one"));
        let c = b.add_task("p1", "Second", "Do two").unwrap();
        assert_eq!(c.id, "t2");
        assert_eq!(b.edit_task("p1", "t1", "Renamed", "Other").unwrap().name, "Renamed");
        assert!(b.edit_task("p1", "t9", "x", "y").is_err() && b.edit_task("p2", "t1", "x", "y").is_err());
        b.remove_task("p1", "t1").unwrap();
        assert!(b.remove_task("p1", "t1").is_err());
        // a second board on the same file sees the same set, and another project's set is apart
        let again = Board::load(b.path.clone(), "127.0.0.1:1");
        assert_eq!(again.tasks_of("p1").len(), 1);
        assert!(again.tasks_of("p2").is_empty());
        // ids are not reused
        assert_eq!(b.add_task("p1", "Third", "Do three").unwrap().id, "t3");
        for i in 0..MAX_TASKS {
            let _ = b.add_task("p3", &format!("n{i}"), "t");
        }
        assert!(b.add_task("p3", "one more", "t").is_err());
        assert_eq!(b.tasks_of("p3").len(), MAX_TASKS);
        let _ = fs::remove_dir_all(b.path.parent().unwrap());
    }

    #[test]
    fn a_test_set_file_that_does_not_parse_is_kept_as_it_is() {
        let b = board("badfile");
        fs::create_dir_all(b.path.parent().unwrap()).unwrap();
        fs::write(b.path.with_file_name("testsets.json"), "{not json").unwrap();
        assert!(b.add_task("p", "n", "t").is_err());
        assert_eq!(fs::read_to_string(b.path.with_file_name("testsets.json")).unwrap(), "{not json");
        let _ = fs::remove_dir_all(b.path.parent().unwrap());
    }

    #[test]
    fn the_harness_keeps_the_hash_and_size_of_each_rules_file() {
        let d = std::env::temp_dir().join(format!("hiai-ts-harness-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        let (proj, home) = (d.join("proj"), d.join("home"));
        fs::create_dir_all(&proj).unwrap();
        fs::create_dir_all(&home).unwrap();
        fs::write(proj.join("CLAUDE.md"), "be short\n").unwrap();
        fs::write(home.join("CLAUDE.md"), "mine\n").unwrap();
        let h = harness_of("claude/default", Some("a/b"), "claude", &proj, &home, true, None);
        assert_eq!(h.rules.len(), 2);
        assert_eq!(h.rules[0], Mark { name: "project rules file".into(), sha256: sha256(b"be short\n"), size: 9 });
        assert_eq!(sha256(b""), "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855");
        fs::write(proj.join("CLAUDE.md"), "be shorter\n").unwrap();
        assert_ne!(harness_of("claude/default", Some("a/b"), "claude", &proj, &home, true, None), h);
        let _ = fs::remove_dir_all(&d);
    }

    fn app(b: Arc<Board>) -> Arc<App> {
        Arc::new(App {
            graph: serde_json::from_str(crate::DEFAULT_GRAPH).unwrap(),
            brain: crate::Brain::Dry(Duration::ZERO),
            run: Default::default(),
            files: agent::Files { config: PathBuf::from("/nonexistent/agents.json"), log: PathBuf::from("/nonexistent/log") },
            usage: Default::default(),
            board: b,
            phone: Default::default(),
        })
    }

    #[tokio::test]
    async fn the_routes_refuse_a_foreign_origin_and_a_second_run() {
        let b = Arc::new(board("routes"));
        let app = app(b.clone());
        let mut foreign = HeaderMap::new();
        foreign.insert(header::ORIGIN, "http://evil.test".parse().unwrap());
        let req = || TaskReq { project: "p".into(), id: String::new(), name: "n".into(), task: "t".into() };
        assert_eq!(task_add(State(app.clone()), foreign.clone(), Json(req())).await.status(), StatusCode::FORBIDDEN);
        assert_eq!(task_edit(State(app.clone()), foreign.clone(), Json(req())).await.status(), StatusCode::FORBIDDEN);
        assert_eq!(task_remove(State(app.clone()), foreign.clone(), Json(req())).await.status(), StatusCode::FORBIDDEN);
        assert_eq!(run_start(State(app.clone()), foreign.clone(), Json(RunReq { project: "p".into(), label: String::new(), from: None, model: None })).await.status(), StatusCode::FORBIDDEN);
        assert_eq!(run_stop(State(app.clone()), foreign.clone()).await.status(), StatusCode::FORBIDDEN);
        assert_eq!(show(State(app.clone()), foreign, Query(ShowQ { project: "p".into() })).await.status(), StatusCode::FORBIDDEN);
        assert!(b.tasks_of("p").is_empty());
        let mut own = HeaderMap::new();
        own.insert(header::ORIGIN, "http://127.0.0.1:1".parse().unwrap());
        // a project that is not saved is refused, and nothing is written
        assert_eq!(task_add(State(app.clone()), own.clone(), Json(req())).await.status(), StatusCode::NOT_FOUND);
        assert_eq!(run_stop(State(app), own).await.status(), StatusCode::CONFLICT);
        let _ = fs::remove_dir_all(b.path.parent().unwrap());
    }

    #[test]
    fn run_records_keep_order_ids_and_project() {
        let b = board("runs");
        let mk = |id: &str, project: &str, at: i64| Run {
            id: id.into(),
            project: project.into(),
            label: id.into(),
            started: at,
            ended: None,
            state: "done".into(),
            from: "abc".into(),
            harness: Harness::default(),
            baseline: None,
            tasks: vec![],
            note: None,
        };
        assert_eq!(b.next_run_id(), "r1");
        b.save_run(&mk("r1", "p", 10));
        b.save_run(&mk("r2", "p", 20));
        b.save_run(&mk("r3", "q", 30));
        assert_eq!(b.next_run_id(), "r4");
        assert_eq!(b.runs_of("p").iter().map(|r| r.id.as_str()).collect::<Vec<_>>(), ["r2", "r1"]);
        let _ = fs::remove_dir_all(b.path.parent().unwrap());
    }

    fn out(id: &str, status: Status, rounds: u32, ms: u64, tokens: Option<u64>) -> Outcome {
        Outcome { task_id: id.into(), name: format!("task {id}"), status, rounds, ms, tokens, commit: None, note: None }
    }

    fn run(id: &str, label: &str, tasks: Vec<Outcome>) -> Run {
        Run {
            id: id.into(),
            project: "p".into(),
            label: label.into(),
            started: 1,
            ended: None,
            state: "done".into(),
            from: "abcdef0123".into(),
            harness: Harness::default(),
            baseline: None,
            tasks,
            note: None,
        }
    }

    #[test]
    fn a_changed_rules_file_asks_for_a_new_test_set_run_and_an_equal_harness_does_not() {
        let a = run("r1", "before", vec![]);
        let mut b = a.clone();
        b.label = "now".into();
        assert_eq!(harness_finding("P", &a, &b).level, "ok");
        b.harness.rules.push(Mark { name: "project rules file".into(), sha256: "x".into(), size: 5 });
        b.from = "other".into();
        let f = harness_finding("P", &a, &b);
        assert_eq!(f.level, "warn");
        assert!(f.proof.contains("project rules file") && !f.proof.contains("starting commit"), "{}", f.proof);
    }

    #[test]
    fn two_runs_compare_per_task_with_totals_and_never_a_zero_for_tokens() {
        let a = run("r1", "before", vec![out("t1", Status::Passed, 0, 1000, Some(100)), out("t2", Status::Failed, 3, 2000, None), out("t3", Status::Passed, 1, 500, Some(50))]);
        let b = run("r2", "with the new skill", vec![out("t1", Status::Passed, 0, 800, Some(90)), out("t2", Status::Passed, 2, 1500, None)]);
        let v = compare(&a, &b);
        assert_eq!(v["rows"].as_array().unwrap().len(), 3);
        assert_eq!(v["rows"][1]["a"]["status"], "failed");
        assert_eq!(v["rows"][1]["b"]["status"], "passed");
        assert!(v["rows"][2]["b"].is_null(), "a task the other run did not have");
        assert_eq!(v["a"]["totals"], json!({"passed": 2, "ran": 3, "total": 3, "not_run": 0, "rounds": 4, "ms": 3500, "tokens": 150, "tokens_unreadable": 1}));
        assert_eq!(v["b"]["totals"], json!({"passed": 2, "ran": 2, "total": 2, "not_run": 0, "rounds": 2, "ms": 2300, "tokens": 90, "tokens_unreadable": 1}));
        let none = run("r3", "x", vec![out("t1", Status::Passed, 0, 1, None)]);
        assert!(totals(&none)["tokens"].is_null());
        // a task that told nothing is not counted as run
        let skipped = run("r4", "y", vec![out("t1", Status::NotTelling, 0, 0, None)]);
        assert_eq!(totals(&skipped)["ran"], 0);
    }

    fn git(dir: &FsPath, args: &[&str]) {
        let ok = std::process::Command::new("git").arg("-C").arg(dir).args(["-c", "user.name=t", "-c", "user.email=t@example.com"]).args(args).output().unwrap().status.success();
        assert!(ok, "git {args:?}");
    }

    #[test]
    fn the_rules_hash_is_the_one_in_the_start_commit_not_the_working_copy() {
        let d = std::env::temp_dir().join(format!("hiai-ts-commit-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        git(&d, &["init", "-q"]);
        fs::write(d.join("CLAUDE.md"), "committed\n").unwrap();
        git(&d, &["add", "."]);
        git(&d, &["commit", "-qm", "rules"]);
        let from = work::head(&d).unwrap();
        fs::write(d.join("CLAUDE.md"), "edited, not committed\n").unwrap();
        let h = harness_of("claude/default", None, "claude", &d, &d.join("none"), true, Some(&from));
        assert_eq!(h.rules, vec![mark("project rules file", b"committed\n")]);
        assert_eq!(harness_of("claude/default", None, "claude", &d, &d.join("none"), true, None).rules, vec![mark("project rules file", b"edited, not committed\n")]);
        git(&d, &["rm", "-q", "--cached", "CLAUDE.md"]);
        git(&d, &["commit", "-qm", "no rules"]);
        let h = harness_of("claude/default", None, "claude", &d, &d.join("none"), true, work::head(&d).as_deref());
        assert!(h.rules.is_empty(), "a start commit without the file shows the agent none");
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn run_files_beyond_the_kept_ones_are_deleted_and_the_newest_stay() {
        let b = board("prune");
        for i in 1..=43 {
            let mut r = run(&format!("r{i}"), "x", vec![]);
            r.started = i;
            b.save_run(&r);
        }
        let mut other = run("r99", "x", vec![]);
        other.project = "q".into();
        other.started = 0;
        b.save_run(&other);
        b.prune_runs("p");
        let files = |d: &FsPath| fs::read_dir(d).unwrap().count();
        assert_eq!(files(&b.runs_dir()), KEEP_RUNS + 1, "40 of the project and the other project's one");
        let ids: Vec<String> = b.runs_of("p").into_iter().map(|r| r.id).collect();
        assert_eq!((ids.first().map(String::as_str), ids.last().map(String::as_str), ids.len()), (Some("r43"), Some("r4"), KEEP_RUNS));
        assert_eq!(b.runs_of("q").len(), 1);
        let _ = fs::remove_dir_all(b.path.parent().unwrap());
    }

    #[tokio::test]
    async fn a_baseline_that_ran_out_of_time_ends_the_run_failed_and_no_task_runs() {
        let d = std::env::temp_dir().join(format!("hiai-ts-slow-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        let proj = d.join("proj");
        fs::create_dir_all(&proj).unwrap();
        git(&proj, &["init", "-q"]);
        fs::write(proj.join("a.txt"), "a\n").unwrap();
        git(&proj, &["add", "."]);
        git(&proj, &["commit", "-qm", "start"]);
        let b = Arc::new(Board::load(d.join("board.json"), "127.0.0.1:1"));
        let app = app(b.clone());
        let project = projects::Project {
            id: "p".into(),
            name: "p".into(),
            folder: proj.display().to_string(),
            check_command: "sleep 30".into(),
            roles: Default::default(),
            auto_rounds: true,
            once_builders: false,
            resume_on_reset: false,
            preview_command: String::new(),
        };
        let task = Task { id: "t1".into(), name: "one".into(), task: "do it".into() };
        let plan = Plan {
            project,
            folder: proj.display().to_string(),
            agent: "shell/default".into(),
            exe: "sh".into(),
            model: None,
            tasks: vec![task.clone()],
            task_limit: Duration::from_secs(5),
            check_timeout: Duration::from_millis(300),
            claude_home: d.join("none"),
        };
        let from = work::head(&proj).unwrap();
        let mut run = run("r1", "slow", vec![Outcome { task_id: task.id, name: task.name, status: Status::NotRun, rounds: 0, ms: 0, tokens: None, commit: None, note: None }]);
        run.from = from;
        run.state = "running".into();
        let (_tx, rx) = tokio::sync::watch::channel(false);
        execute(app, plan, run, rx, Slot(b.clone())).await;
        let r = b.runs_of("p").remove(0);
        assert!(r.baseline.as_ref().is_some_and(|x| x.timed_out));
        assert_eq!(r.state, "failed");
        assert!(r.tasks.iter().all(|o| o.status == Status::NotRun), "no task was run");
        assert!(r.note.as_deref().is_some_and(|n| n.contains("ran out of time")), "{:?}", r.note);
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn a_stopped_run_says_how_many_tasks_were_not_run() {
        let r = run("r1", "x", vec![out("t1", Status::Passed, 0, 1, None), out("t2", Status::NotRun, 0, 0, None), out("t3", Status::NotRun, 0, 0, None)]);
        let t = totals(&r);
        assert_eq!((&t["passed"], &t["ran"], &t["total"], &t["not_run"]), (&json!(1), &json!(1), &json!(3), &json!(2)));
        // the page's texts live in the copy deck since it joined Dragon mode
        let (page, deck) = (include_str!("../../web/projects.html"), include_str!("../../web/deck.json"));
        assert!(deck.contains("{passed} of {total} tasks passed") && deck.contains(", {n} not run") && !page.contains("' passed · '"));
    }

    #[test]
    fn the_harness_differences_are_listed_in_plain_words() {
        let mut a = run("r1", "before", vec![]);
        let mut b = run("r2", "after", vec![]);
        assert!(harness_diff(&a, &b).is_empty());
        a.harness = Harness {
            agent: "claude/default".into(),
            model: None,
            rules: vec![Mark { name: "project rules file".into(), sha256: "aa".into(), size: 9 }],
            skills: vec!["x".into(), "y".into()],
            hooks: vec!["no-env".into()],
            off: vec![],
            auto_rounds: true,
        };
        b.harness = Harness {
            agent: "claude/default".into(),
            model: Some("srv/m".into()),
            rules: vec![Mark { name: "project rules file".into(), sha256: "bb".into(), size: 12 }],
            skills: vec!["y".into(), "z".into()],
            hooks: vec![],
            off: vec!["plugin:p".into()],
            auto_rounds: false,
        };
        b.from = "1234567890".into();
        let d = harness_diff(&a, &b);
        for want in [
            "The starting commit was abcdef0 in \"before\" and 1234567 in \"after\".",
            "The model was the agent's own in \"before\" and srv/m in \"after\".",
            "The project rules file changed: 9 bytes in \"before\", 12 bytes in \"after\".",
            "Skills in \"before\" only: x.",
            "Skills in \"after\" only: z.",
            "Rules and hooks switched on in \"before\" only: no-env.",
            "Start load switches that were off in \"after\" only: plugin:p.",
            "Automatic rounds were on in \"before\" and off in \"after\".",
        ] {
            assert!(d.contains(&want.to_string()), "{want} not in {d:?}");
        }
        assert!(!d.iter().any(|s| s.contains('\u{2014}') || s.contains(" - ")), "no dashes as punctuation");
    }

    #[tokio::test]
    async fn the_compare_route_is_behind_the_read_guard_and_takes_only_the_projects_own_runs() {
        let b = Arc::new(board("cmp"));
        b.save_run(&run("r1", "one", vec![]));
        let mut other = run("r2", "two", vec![]);
        other.project = "q".into();
        b.save_run(&other);
        b.save_run(&run("r3", "three", vec![]));
        let app = app(b.clone());
        let q = |a: &str, b: &str| Query(CompareQ { project: "p".into(), a: a.into(), b: b.into() });
        let mut foreign = HeaderMap::new();
        foreign.insert(header::ORIGIN, "http://evil.test".parse().unwrap());
        assert_eq!(compare_route(State(app.clone()), foreign, q("r1", "r3")).await.status(), StatusCode::FORBIDDEN);
        let mut own = HeaderMap::new();
        own.insert(header::ORIGIN, "http://127.0.0.1:1".parse().unwrap());
        assert_eq!(compare_route(State(app.clone()), own.clone(), q("r1", "r2")).await.status(), StatusCode::NOT_FOUND);
        assert_eq!(compare_route(State(app.clone()), own.clone(), q("r1", "r9")).await.status(), StatusCode::NOT_FOUND);
        assert_eq!(compare_route(State(app), own, q("r1", "r3")).await.status(), StatusCode::OK);
        let _ = fs::remove_dir_all(b.path.parent().unwrap());
    }

    #[test]
    fn the_projects_page_has_the_test_set_with_the_cost_notice_and_no_colour_of_its_own() {
        let page = include_str!("../../web/projects.html");
        let mine = &page[page.find("id=\"testbox\"").unwrap()..];
        for want in
            ["Each task is a full agent session", "Nothing starts until you press the button", "/testset/run", "/testset/compare", "What differed in the harness", "tokens not readable", "hiaiAsk("]
        {
            assert!(page.contains(want), "{want}");
        }
        assert!(!mine.contains("color-mix") && !mine.contains("opacity") && !mine.contains("confirm("));
        let css = &page[page.find(".tsform{").unwrap()..page.find("</style>").unwrap()];
        let hex = css.split('#').skip(1).any(|r| {
            let run: String = r.chars().take_while(char::is_ascii_alphanumeric).collect();
            matches!(run.len(), 3 | 4 | 6 | 8) && run.chars().all(|c| c.is_ascii_hexdigit())
        });
        assert!(!hex && !css.contains("rgb"), "only the existing colour variables");
    }
}
