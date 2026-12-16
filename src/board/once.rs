//! One-shot builder runs (step S87): when a project has `once_builders` on, each card runs its agent's
//! non-interactive form with the prompt as the last argument and exits; hi.ai commits the work, runs the check
//! and starts the same agent again in the same worktree with the failing lines, up to `ROUND_LIMIT`.

use super::*;

const MODE_IGNORED_NOTE: &str = "This builder runs once per round, so its mode flag is not used.";
const NO_AUTO_NOTE: &str = "The builder ran once. Run check, or turn on automatic rounds for this project.";
const CHECK_WAIT_MARGIN: Duration = Duration::from_secs(30);

pub(super) fn mode_note() -> &'static str {
    MODE_IGNORED_NOTE
}

/// Resolves the non-interactive one-shot form for a card when the project has `once_builders` on.
/// `task_arg` is forced on so the brief goes as the last argument; `hooks` stays off so no terminal hooks apply.
pub(super) fn spec(cfg: &agent::Config, card: &Card, project: Option<&projects::Project>) -> Option<agent::Spec> {
    if card.session || !project.is_some_and(|p| p.once_builders) {
        return None;
    }
    let mut s = cfg.resolve(&card.agent).ok()?;
    s.task_arg = true;
    s.hooks = None;
    Some(s)
}

fn append_note(board: &Board, id: &str, note: String, expected: Option<(Column, u32, Option<&str>)>) {
    board.edit(|cards| {
        for c in cards.iter_mut().filter(|c| c.id == id) {
            if let Some((col, rounds, head)) = expected {
                if c.column != col || c.rounds != rounds || c.head.as_deref() != head {
                    continue;
                }
            }
            c.note = Some(c.note.take().map_or(note.clone(), |old| format!("{old} {note}")));
        }
    });
}

/// The exit of a once run starts this through a boxed future: its plain type would hold the next start, whose exit
/// holds this again, and the compiler cannot name such a type.
pub(super) fn after_exit_boxed(app: Arc<App>, id: String, projects_path: PathBuf, timeout: Duration) -> std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send>> {
    Box::pin(after_exit_in(app, id, projects_path, timeout))
}

pub(super) async fn after_exit_in(app: Arc<App>, id: String, projects_path: PathBuf, timeout: Duration) {
    let Some(card) = app.board.cards().into_iter().find(|c| c.id == id) else { return };
    // a test set card's check and score belong to its run (testset::run_task); a check or round from here would race it
    if card.column != Column::Review || card.worktree.is_none() || card.head.is_none() || card.test.is_some() {
        return;
    }
    let proj = card_project(&projects::load(&projects_path), &card);
    if !proj.as_ref().is_some_and(|p| !p.check_command.trim().is_empty()) {
        return;
    }
    if !proj.as_ref().is_some_and(|p| p.auto_rounds) {
        append_note(&app.board, &id, NO_AUTO_NOTE.to_string(), Some((Column::Review, card.rounds, card.head.as_deref())));
        return;
    }
    let (before_rounds, before_head) = (card.rounds, card.head.clone());
    if app.board.start_check_inner(&id, &projects_path, timeout, None, false).is_err() {
        return;
    }
    if !app.board.wait_check(&id, timeout + CHECK_WAIT_MARGIN).await {
        return;
    }
    let Some(card) = app.board.cards().into_iter().find(|c| c.id == id) else { return };
    if card.column != Column::Review || card.rounds != before_rounds || card.head != before_head {
        return;
    }
    let Some(ck) = card.check.clone() else { return };
    if ck.stopped {
        return;
    }
    let expected = Some((Column::Review, before_rounds, before_head.as_deref()));
    if ck.ok {
        let note = format!("Check passed on {}.", ck.commit.as_deref().map_or("a commit that is not known", |c| &c[..c.len().min(7)]));
        append_note(&app.board, &id, note, expected);
        return;
    }
    if ck.timed_out {
        append_note(&app.board, &id, "The check ran past its time limit, so no round was sent. A person should look.".to_string(), expected);
        return;
    }
    if card.rounds >= ROUND_LIMIT {
        append_note(&app.board, &id, "Three rounds did not fix it. A person should look.".to_string(), expected);
        return;
    }
    let Ok((ck, next_round)) = app.board.take_round(&id) else { return };
    let brief = round_brief(&card, &ck, next_round);
    crate::record::sent(&crate::record::file_of(&app.board.path), &format!("round {id}"), &card.agent, card.folder.as_deref(), &brief);
    let ready = app.board.edit(|cards| {
        let Some(k) = cards.iter_mut().find(|k| k.id == id) else { return false };
        if k.column != Column::Review || k.rounds != next_round || k.head != before_head {
            return false;
        }
        k.brief = Some(brief.clone());
        true
    });
    if !ready {
        return;
    }
    if let Err((_, e)) = start_at(&app, &id, &projects_path, crate::usage::now()).await {
        let err = e["error"].as_str().unwrap_or("The card could not start.").to_string();
        app.board.edit(|cards| {
            for k in cards.iter_mut().filter(|k| k.id == id) {
                k.note = Some(err.clone());
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    fn setup_once_repo(tag: &str, check_cmd: &str, auto_rounds: bool, once_builders: bool, script_body: &str) -> (PathBuf, PathBuf, Arc<App>, Arc<Board>, String) {
        let r = work::tests::repo(tag);
        let rs = r.display().to_string();
        let hi = r.join(".hi-ai");
        fs::create_dir_all(&hi).unwrap();
        let pfile = hi.join("projects.json");
        let mut store = projects::Store::default();
        projects::add(&mut store, "Proj", &rs, check_cmd).unwrap();
        store.projects[0].auto_rounds = auto_rounds;
        store.projects[0].once_builders = once_builders;
        fs::write(&pfile, serde_json::to_vec_pretty(&store).unwrap()).unwrap();

        let script = hi.join("builder.sh");
        fs::write(&script, script_body).unwrap();
        let cfg = hi.join("agents.json");
        fs::write(
            &cfg,
            json!({
                "agents": [{
                    "name": "once_bot",
                    "command": ["sh", script.display().to_string()],
                    "interactive": ["cat"],
                    "hooks": "claude",
                    "models": [{"name": "m"}]
                }]
            })
            .to_string(),
        )
        .unwrap();

        let b = Arc::new(Board::load(hi.join("board.json"), "127.0.0.1:1"));
        b.set_config(cfg.clone());
        let app = Arc::new(App {
            graph: serde_json::from_str(crate::DEFAULT_GRAPH).unwrap(),
            brain: crate::Brain::Dry(Duration::ZERO),
            run: Default::default(),
            files: agent::Files { config: cfg, log: hi.join("calls.jsonl") },
            usage: Default::default(),
            board: b.clone(),
            phone: Default::default(),
        });
        let c = b.add("Build task", "once_bot/m", Some(rs), false);
        b.edit(|cards| cards[0].brief = Some("Fix the failing check".into()));
        (r, pfile, app, b, c.id)
    }

    #[test]
    fn once_spec_respects_switch_session_and_non_interactive_form() {
        let cfg: agent::Config = serde_json::from_value(json!({
            "agents": [{
                "name": "bot",
                "command": ["sh", "/s", "--once"],
                "interactive": ["sh", "/s", "--term"],
                "model_flag": "--model",
                "hooks": "claude",
                "models": [{"name": "m", "id": "m1"}]
            }]
        }))
        .unwrap();
        let mut proj = projects::Project {
            id: "p".into(),
            name: "P".into(),
            folder: "/x".into(),
            check_command: String::new(),
            roles: Default::default(),
            auto_rounds: false,
            once_builders: false,
            resume_on_reset: false,
            preview_command: String::new(),
        };
        let mut card = Card {
            id: "c1".into(),
            task: "t".into(),
            agent: "bot/m".into(),
            folder: Some("/x".into()),
            column: Column::Backlog,
            findings: vec![],
            exit: None,
            created: 0,
            worktree: None,
            branch: None,
            repo: None,
            base: None,
            head: None,
            note: None,
            questions: vec![],
            idle: false,
            wait_by: None,
            hooked: false,
            session: false,
            transcript: None,
            model: None,
            profile: None,
            check: None,
            rounds: 0,
            brief: None,
            work_secs: 0,
            work_since: None,
            round_runs: vec![],
            from: None,
            test: None,
            hold: None,
            mode: None,
        };
        assert!(spec(&cfg, &card, None).is_none());
        assert!(spec(&cfg, &card, Some(&proj)).is_none());

        proj.once_builders = true;
        card.session = true;
        assert!(spec(&cfg, &card, Some(&proj)).is_none());

        card.session = false;
        let resolved = spec(&cfg, &card, Some(&proj)).unwrap();
        assert_eq!(resolved.command, ["sh", "/s", "--once", "--model", "m1"]);
        assert!(resolved.task_arg);
        assert!(resolved.hooks.is_none());

        card.agent = agent::SHELL.into();
        assert!(spec(&cfg, &card, Some(&proj)).is_none());
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn once_builder_fixes_fault_only_when_prompt_holds_failing_lines() {
        let script = r#"
case "$1" in
  *"broken line 42"*) echo "fixed" > answer.txt ;;
  *) echo "broken" > answer.txt ;;
esac
"#;
        let check = "grep -q '^fixed$' answer.txt || { echo 'broken line 42'; exit 1; }";
        let (r, pfile, app, b, id) = setup_once_repo("once-fix", check, true, true, script);
        start_at(&app, &id, &pfile, crate::usage::now()).await.unwrap();

        super::super::tests::wait_board(&b, "card passes after round 1", || {
            let c = &b.cards()[0];
            c.column == Column::Review && c.rounds == 1 && !b.check_running(&id) && c.note.as_deref().is_some_and(|n| n.starts_with("Check passed on "))
        })
        .await;

        let c = b.cards().remove(0);
        let head = c.head.as_deref().unwrap();
        assert_eq!(c.rounds, 1);
        assert!(c.check.as_ref().is_some_and(|k| k.ok && k.commit.as_deref() == Some(head)));
        assert_eq!(c.note.as_deref(), Some(format!("Check passed on {}.", &head[..7]).as_str()));
        let brief = c.brief.unwrap_or_default();
        assert!(brief.contains("Fix the failing check") && brief.contains("broken line 42") && brief.contains("Round 1 of 3"), "{brief}");
        let recs = crate::record::list(&crate::record::file_of(&b.path));
        assert_eq!(recs.iter().filter(|r| r["kind"] == "round" && r["where"] == format!("round {id}") && r["agent"] == "once_bot" && r["state"] == "sent").count(), 1);
        b.stop_all().await;
        let _ = fs::remove_dir_all(r);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn once_builder_that_never_fixes_stops_after_round_limit() {
        let count_file = std::env::temp_dir().join(format!("hiai-once-limit-runs-{}", std::process::id()));
        let _ = fs::remove_file(&count_file);
        let script = format!("echo run >> {}\n", count_file.display());
        let (r, pfile, app, b, id) = setup_once_repo("once-limit", "echo 'still broken'; exit 1", true, true, &script);
        start_at(&app, &id, &pfile, crate::usage::now()).await.unwrap();

        super::super::tests::wait_board(&b, "card stops at round limit", || {
            let c = &b.cards()[0];
            c.column == Column::Review && c.rounds == ROUND_LIMIT && !b.check_running(&id) && c.note.as_deref() == Some("Three rounds did not fix it. A person should look.")
        })
        .await;

        assert_eq!(fs::read_to_string(&count_file).unwrap().lines().count(), ROUND_LIMIT as usize + 1);
        // every once run is kept as a round run, so the card shows one cost line per run (tokens: not readable, with the reason)
        let c = b.cards().remove(0);
        assert_eq!(c.round_runs.len(), ROUND_LIMIT as usize + 1);
        let v = super::super::costs_in(&[c], &projects::load(&pfile), "", i64::try_from(crate::usage::now()).unwrap(), |_| Err("no record".into()));
        let rounds = v["cards"][&id]["rounds"].as_array().unwrap();
        assert_eq!(rounds.len(), ROUND_LIMIT as usize + 1);
        assert!(rounds.iter().all(|r| r["tokens"].is_null() && r["why"] == "no record"));
        b.stop_all().await;
        let _ = fs::remove_file(&count_file);
        let _ = fs::remove_dir_all(r);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_test_set_card_leaves_its_check_to_the_test_set_run() {
        let marker = std::env::temp_dir().join(format!("hiai-once-test-card-{}", std::process::id()));
        let _ = fs::remove_file(&marker);
        let check = format!("touch {}; exit 1", marker.display());
        let (r, pfile, app, b, id) = setup_once_repo("once-test-card", &check, true, true, "echo done > work.txt\n");
        b.edit(|cards| cards[0].test = Some("r1".into()));
        start_at(&app, &id, &pfile, crate::usage::now()).await.unwrap();
        super::super::tests::wait_board(&b, "test card leaves Running", || b.cards()[0].column == Column::Review && b.cards()[0].exit.is_some()).await;
        tokio::time::sleep(Duration::from_millis(800)).await;
        let c = b.cards().remove(0);
        assert!(!b.check_running(&id) && c.check.is_none() && c.rounds == 0 && !marker.exists(), "the exit of a test card started a check or a round");
        b.stop_all().await;
        let _ = fs::remove_dir_all(r);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn once_builders_on_with_auto_rounds_off_runs_once_without_check() {
        let marker = std::env::temp_dir().join(format!("hiai-once-no-auto-{}", std::process::id()));
        let _ = fs::remove_file(&marker);
        let check = format!("touch {}; exit 0", marker.display());
        let (r, pfile, app, b, id) = setup_once_repo("once-no-auto", &check, false, true, "echo done > work.txt\n");
        start_at(&app, &id, &pfile, crate::usage::now()).await.unwrap();

        super::super::tests::wait_board(&b, "once run finishes without check", || {
            let c = &b.cards()[0];
            c.column == Column::Review && c.note.is_some()
        })
        .await;

        let c = b.cards().remove(0);
        assert!(!marker.exists());
        assert!(!b.check_running(&id));
        assert!(c.check.is_none());
        assert_eq!(c.rounds, 0);
        assert_eq!(c.note.as_deref(), Some(NO_AUTO_NOTE));
        b.stop_all().await;
        let _ = fs::remove_file(&marker);
        let _ = fs::remove_dir_all(r);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn once_run_ignores_mode_flag_and_stop_check_prevents_new_round() {
        let go = std::env::temp_dir().join(format!("hiai-once-go-{}", std::process::id()));
        let _ = fs::remove_file(&go);
        let script = format!("while [ ! -f {} ]; do sleep 0.02; done\necho hi > out.txt\n", go.display());
        let (r, pfile, app, b, id) = setup_once_repo("once-mode-stop", "sleep 10", true, true, &script);
        b.edit(|cards| cards[0].mode = Some("plan".into()));
        start_at(&app, &id, &pfile, crate::usage::now()).await.unwrap();
        super::super::tests::wait_board(&b, "card runs with mode note", || b.cards()[0].column == Column::Running && b.term(&id).is_some()).await;
        assert_eq!(b.cards()[0].note.as_deref(), Some(MODE_IGNORED_NOTE));
        fs::write(&go, "1").unwrap();

        super::super::tests::wait_for("check starts after once exit", || b.check_running(&id)).await;
        b.stop_check(&id).await.unwrap();
        super::super::tests::wait_for("check stops", || !b.check_running(&id) && b.cards()[0].check.as_ref().is_some_and(|k| k.stopped)).await;
        tokio::time::sleep(Duration::from_millis(100)).await;
        let c = b.cards().remove(0);
        assert_eq!((c.column, c.rounds), (Column::Review, 0));
        b.stop_all().await;
        let _ = fs::remove_file(&go);
        let _ = fs::remove_dir_all(r);
    }

    #[test]
    fn projects_and_board_pages_have_once_builders_ui() {
        let web = FsPath::new(env!("CARGO_MANIFEST_DIR")).join("web");
        let projects = fs::read_to_string(web.join("projects.html")).unwrap();
        for need in ["/projects/once", "Builders run once per round: on. Turn off", "Builders run once per round: off. Turn on", "The builder gets the brief as one prompt and ends when it is done."] {
            assert!(projects.contains(need), "projects.html lacks {need}");
        }
        let board = fs::read_to_string(web.join("board.html")).unwrap();
        for need in ["c.once_builders", "'runs once'"] {
            assert!(board.contains(need), "board.html lacks {need}");
        }
    }
}
