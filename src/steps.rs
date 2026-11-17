//! The Setup flow (v0.1.3): nine steps in a fixed order, each todo, done, skipped or blocked. A state is derived
//! from what the engines report (Facts); the one thing stored for the flow is which steps the person skipped, in
//! config_dir()/setup-steps.json. Every other choice lives with its own engine (agents.json, brain.json, voice.json).
//! GET /setup/flow.json serves Flow; POST /setup/skip changes the skipped list. See docs/contracts.md.

use serde::{Deserialize, Serialize};
use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Step {
    Computer,
    Models,
    Brain,
    Harness,
    Helper,
    Voice,
    Git,
    Phone,
    Updates,
}

pub const ORDER: [Step; 9] = [Step::Computer, Step::Models, Step::Brain, Step::Harness, Step::Helper, Step::Voice, Step::Git, Step::Phone, Step::Updates];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    Todo,
    Done,
    Skipped,
    Blocked,
}

/// why a step is in its state; the page's text is keyed by the step and this
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Reason {
    /// done: the step's goal is reached or its choice is made (voice off counts)
    Ready,
    Skipped,
    /// todo: nothing chosen or found yet
    NotChosen,
    /// todo: chosen, but it does not run yet (a voice engine not installed, the meaning brain without OpenViking)
    NotReady,
    /// blocked until Models is done
    NeedsModel,
    /// blocked: git is not installed
    NoGit,
    /// blocked: no mesh network on this computer
    NoMesh,
    /// todo: a newer version waits; detail is its version
    UpdateWaiting,
    /// todo: the last update check failed; detail is the error
    CheckFailed,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StepView {
    pub step: Step,
    pub state: State,
    pub reason: Reason,
    /// the step that must be done first; null when nothing in Setup unblocks it
    pub needs: Option<Step>,
    pub detail: Option<String>,
}

/// GET /setup/flow.json
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Flow {
    /// always the nine steps, in ORDER
    pub steps: Vec<StepView>,
    /// the step the page opens: the first todo, else the first blocked; null when every step is done or skipped
    pub current: Option<Step>,
    /// how many are done; skipped ones do not count
    pub done: usize,
}

/// a choice kept by its own engine
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Chosen {
    #[default]
    Nothing,
    NotReady,
    Ready,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum Update {
    #[default]
    NotChecked,
    Current,
    Waiting(String),
    Failed(String),
}

/// what the engines report; the backend fills it for each answer
#[derive(Debug, Clone, Default)]
pub struct Facts {
    /// the platform report and the hardware profile both answered (S103, S104)
    pub computer_read: bool,
    /// the idea job has a model that resolves in agents.json (S105)
    pub model_ready: bool,
    /// brain.json's choice; notes is ready at once, meaning when OpenViking answers (S108)
    pub brain: Chosen,
    /// an agent in agents.json whose program S116 calls installed (S109)
    pub harness_ready: bool,
    /// the helper's choice: off, or a model that resolves (S110)
    pub helper: Chosen,
    /// voice.json's choice; off is ready (S111)
    pub voice: Chosen,
    /// S116 calls git installed
    pub git_installed: bool,
    /// user.name and user.email are both set for this user (S112)
    pub git_identity: bool,
    /// a connected mesh network was found (S113)
    pub mesh: bool,
    pub phones: usize,
    pub update: Update,
}

/// the stored part: setup-steps.json, {"skipped": ["voice", "phone"]}
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Stored {
    /// step tokens; one this build does not know (from a newer version) is kept as it is
    #[serde(default)]
    pub skipped: Vec<String>,
}

fn token(s: Step) -> String {
    serde_json::to_value(s).ok().and_then(|v| v.as_str().map(String::from)).unwrap_or_default()
}

impl Stored {
    /// a missing or unreadable file is no skips, never an error
    pub fn load(file: &Path) -> Stored {
        std::fs::read(file).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
    }

    /// written whole and renamed into place, so a crash leaves the old file or the new one
    pub fn save(&self, file: &Path) -> Result<(), String> {
        let tmp = file.with_extension("json.tmp");
        let body = serde_json::to_vec_pretty(self).map_err(|e| e.to_string())?;
        file.parent()
            .map(std::fs::create_dir_all)
            .transpose()
            .and_then(|_| std::fs::write(&tmp, body))
            .and_then(|_| std::fs::rename(&tmp, file))
            .map_err(|e| format!("Cannot save the skipped steps: {e}"))
    }

    /// marks a step skipped or open again; This computer cannot be skipped
    pub fn set(&mut self, step: Step, skip: bool) -> Result<(), String> {
        if step == Step::Computer {
            return Err("This computer is read, never asked, so it cannot be skipped.".into());
        }
        let t = token(step);
        self.skipped.retain(|s| *s != t);
        if skip {
            self.skipped.push(t);
        }
        Ok(())
    }

    fn has(&self, step: Step) -> bool {
        let t = token(step);
        self.skipped.contains(&t)
    }
}

fn view(step: Step, state: State, reason: Reason) -> StepView {
    StepView { step, state, reason, needs: None, detail: None }
}

/// one step's state: done wins over skipped, skipped over blocked, blocked over todo
pub fn state(step: Step, f: &Facts, s: &Stored) -> StepView {
    use {Reason::*, State::*};
    let chosen = |c: Chosen| match c {
        Chosen::Ready => Some(view(step, Done, Ready)),
        Chosen::NotReady => Some(view(step, Todo, NotReady)),
        Chosen::Nothing => None,
    };
    let done = match step {
        Step::Computer => f.computer_read,
        Step::Models => f.model_ready,
        Step::Brain => f.brain == Chosen::Ready,
        Step::Harness => f.harness_ready,
        Step::Helper => f.helper == Chosen::Ready,
        Step::Voice => f.voice == Chosen::Ready,
        Step::Git => f.git_installed && f.git_identity,
        Step::Phone => f.phones > 0,
        Step::Updates => f.update == Update::Current,
    };
    if done {
        return view(step, Done, Ready);
    }
    if step != Step::Computer && s.has(step) {
        return view(step, State::Skipped, Reason::Skipped);
    }
    let blocked = match step {
        Step::Helper if !f.model_ready && f.helper == Chosen::Nothing => Some((NeedsModel, Some(Step::Models))),
        Step::Git if !f.git_installed => Some((NoGit, None)),
        Step::Phone if !f.mesh => Some((NoMesh, None)),
        _ => None,
    };
    if let Some((reason, needs)) = blocked {
        return StepView { needs, ..view(step, Blocked, reason) };
    }
    match step {
        Step::Brain => chosen(f.brain),
        Step::Helper => chosen(f.helper),
        Step::Voice => chosen(f.voice),
        Step::Updates => match &f.update {
            Update::Waiting(v) => Some(StepView { detail: Some(v.clone()), ..view(step, Todo, UpdateWaiting) }),
            Update::Failed(e) => Some(StepView { detail: Some(e.clone()), ..view(step, Todo, CheckFailed) }),
            _ => None,
        },
        _ => None,
    }
    .unwrap_or_else(|| view(step, Todo, NotChosen))
}

pub fn flow(f: &Facts, s: &Stored) -> Flow {
    let steps: Vec<StepView> = ORDER.iter().map(|&st| state(st, f, s)).collect();
    let first = |want: State| steps.iter().find(|v| v.state == want).map(|v| v.step);
    let current = first(State::Todo).or_else(|| first(State::Blocked));
    let done = steps.iter().filter(|v| v.state == State::Done).count();
    Flow { steps, current, done }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn states(f: &Facts, s: &Stored) -> Vec<(Step, State)> {
        flow(f, s).steps.iter().map(|v| (v.step, v.state)).collect()
    }

    fn of(f: &Facts, s: &Stored, step: Step) -> StepView {
        flow(f, s).steps.into_iter().find(|v| v.step == step).unwrap()
    }

    #[test]
    fn a_fresh_computer_starts_at_this_computer() {
        let (f, s) = (Facts::default(), Stored::default());
        let fl = flow(&f, &s);
        assert_eq!(fl.steps.iter().map(|v| v.step).collect::<Vec<_>>(), ORDER, "nine steps in the spec's order");
        assert_eq!((fl.current, fl.done), (Some(Step::Computer), 0));
        assert_eq!(of(&f, &s, Step::Helper), StepView { step: Step::Helper, state: State::Blocked, reason: Reason::NeedsModel, needs: Some(Step::Models), detail: None });
        assert_eq!((of(&f, &s, Step::Git).reason, of(&f, &s, Step::Phone).reason), (Reason::NoGit, Reason::NoMesh));
    }

    #[test]
    fn steps_move_as_the_engines_report() {
        let mut f = Facts { computer_read: true, git_installed: true, ..Facts::default() };
        let mut s = Stored::default();
        assert_eq!(flow(&f, &s).current, Some(Step::Models));
        s.set(Step::Models, true).unwrap();
        assert_eq!(of(&f, &s, Step::Models).state, State::Skipped);
        assert_eq!(of(&f, &s, Step::Helper).state, State::Blocked, "a skipped Models still blocks the helper");
        assert_eq!(flow(&f, &s).current, Some(Step::Brain));
        f.model_ready = true;
        assert_eq!(of(&f, &s, Step::Models).state, State::Done, "done wins over a skip");
        assert_eq!((of(&f, &s, Step::Helper).state, of(&f, &s, Step::Helper).reason), (State::Todo, Reason::NotChosen), "a model unblocks the helper");
        f.voice = Chosen::NotReady;
        assert_eq!(of(&f, &s, Step::Voice).reason, Reason::NotReady);
        f.voice = Chosen::Ready;
        assert_eq!(of(&f, &s, Step::Voice).state, State::Done);
        f.helper = Chosen::Ready;
        f.model_ready = false;
        assert_eq!(of(&f, &s, Step::Helper).state, State::Done, "a chosen helper (off) needs no model");
        f.brain = Chosen::NotReady;
        assert_eq!(of(&f, &s, Step::Brain).reason, Reason::NotReady);
        assert_eq!(of(&f, &s, Step::Git).reason, Reason::NotChosen, "git is there, the identity is not");
        f.git_identity = true;
        assert_eq!(of(&f, &s, Step::Git).state, State::Done);
        f.mesh = true;
        assert_eq!(of(&f, &s, Step::Phone).state, State::Todo);
        f.phones = 1;
        assert_eq!(of(&f, &s, Step::Phone).state, State::Done);
        f.update = Update::Waiting("0.1.4".into());
        assert_eq!(of(&f, &s, Step::Updates).detail.as_deref(), Some("0.1.4"));
        f.update = Update::Failed("no network".into());
        assert_eq!((of(&f, &s, Step::Updates).reason, of(&f, &s, Step::Updates).state), (Reason::CheckFailed, State::Todo));
        f.update = Update::Current;
        f.brain = Chosen::Ready;
        f.harness_ready = true;
        f.model_ready = true;
        let fl = flow(&f, &s);
        assert_eq!((fl.current, fl.done), (None, 9), "all done: nothing left to open");
    }

    #[test]
    fn skips_are_kept_and_undone() {
        let f = Facts { computer_read: true, ..Facts::default() };
        let mut s = Stored::default();
        assert!(s.set(Step::Computer, true).is_err(), "This computer is never asked");
        s.set(Step::Git, true).unwrap();
        s.set(Step::Git, true).unwrap();
        assert_eq!(s.skipped, ["git"], "once");
        assert_eq!(of(&f, &s, Step::Git).state, State::Skipped, "a skip wins over blocked");
        s.set(Step::Git, false).unwrap();
        assert_eq!(of(&f, &s, Step::Git).state, State::Blocked);
        let d = crate::agent::tests::tmp("steps");
        let file = d.join("hi.ai/setup-steps.json");
        assert_eq!(Stored::load(&file), Stored::default(), "no file is no skips");
        let kept = Stored { skipped: vec!["voice".into(), "a-newer-step".into()] };
        kept.save(&file).unwrap();
        assert_eq!(Stored::load(&file), kept, "a token this build does not know survives");
        std::fs::write(&file, "{broken").unwrap();
        assert_eq!(Stored::load(&file), Stored::default());
        let _ = std::fs::remove_dir_all(&d);
    }

    /// the page fixture is a state the machine reaches: some steps done, one skipped, one blocked, an update waiting
    #[test]
    fn the_fixture_is_a_real_state() {
        let fixture: Flow = crate::fixture::round_trip("contracts/setup/flow.json");
        let f = Facts { computer_read: true, model_ready: true, brain: Chosen::Ready, voice: Chosen::NotReady, git_installed: true, update: Update::Waiting("0.1.4".into()), ..Facts::default() };
        let s = Stored { skipped: vec!["helper".into()] };
        assert_eq!(flow(&f, &s), fixture);
        assert_eq!(states(&f, &s)[4], (Step::Helper, State::Skipped));
    }
}
