//! "Open tasks": one read-only list of everything hi.ai already knows is waiting for the person,
//! ordered from most blocking to least blocking, and newest first within each kind.

use crate::{
    board::{self, Card, CheckResult, Column, ROUND_LIMIT},
    brain, catalog, proposal, setup, usage, App,
};
use axum::{
    extract::State,
    http::HeaderMap,
    response::{IntoResponse, Response},
    Json,
};
use serde::Serialize;
use serde_json::{json, Value};
use std::{
    cmp::Reverse,
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};

const TITLE_MAX: usize = 80;
const DETAIL_MAX: usize = 120;
const REASON_MAX: usize = 100;

#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
pub struct Item {
    pub kind: &'static str,
    pub title: String,
    pub why: String,
    pub href: String,
    pub label: &'static str,
    pub t: Option<u64>,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct SetupState {
    pub installed_agents: usize,
    pub model_choices: usize,
}

#[derive(Clone, Debug)]
pub struct UsageHit {
    pub agent: String,
    pub until: u64,
    pub clock: Option<String>,
}

pub struct Input<'a> {
    pub cards: &'a [Card],
    pub proposals: &'a [Value],
    pub hits: &'a [UsageHit],
    pub setup: SetupState,
    pub now: u64,
}

fn cut(s: &str, max: usize) -> String {
    let one = s.split_whitespace().collect::<Vec<_>>().join(" ");
    if one.chars().count() <= max {
        return one;
    }
    if max <= 3 {
        return one.chars().take(max).collect();
    }
    let head: String = one.chars().take(max - 3).collect();
    format!("{}...", head.trim_end())
}

fn sentence_end(s: &str) -> &'static str {
    if s.ends_with(['.', '!', '?']) {
        ""
    } else {
        "."
    }
}

fn card_title(c: &Card) -> String {
    if c.task.trim().is_empty() {
        cut(&format!("Terminal session ({})", c.agent), TITLE_MAX)
    } else {
        cut(&c.task, TITLE_MAX)
    }
}

fn card_time(created: i64) -> Option<u64> {
    u64::try_from(created).ok().filter(|&t| t > 0)
}

fn failed_check(c: &Card) -> Option<&CheckResult> {
    c.check.as_ref().filter(|ck| !ck.ok && !ck.stopped)
}

fn agent_name(key: &str) -> &str {
    key.strip_prefix("cli/").unwrap_or_else(|| key.split('/').next().unwrap_or(key))
}

fn sort_cards_newest(cards: &mut [&Card]) {
    cards.sort_by(|a, b| b.created.cmp(&a.created).then_with(|| a.id.cmp(&b.id)));
}

/// Pure builder over plain inputs so tests need no server or filesystem.
pub fn items(input: &Input<'_>) -> Vec<Item> {
    let mut out = Vec::new();
    let live_cards: Vec<&Card> = input.cards.iter().filter(|c| c.test.is_none()).collect();

    // a. question: Running card with open questions
    let mut questions: Vec<&Card> = live_cards.iter().copied().filter(|c| c.column == Column::Running && !c.questions.is_empty()).collect();
    sort_cards_newest(&mut questions);
    for c in questions {
        let q = &c.questions[0];
        let detail = cut(&q.detail, DETAIL_MAX);
        let extra = if c.questions.len() > 1 { format!(" ({} waiting)", c.questions.len()) } else { String::new() };
        let why = match (q.tool.trim().is_empty(), detail.is_empty()) {
            (false, false) if extra.is_empty() => format!("Needs answer for {}: {detail}{}", q.tool.trim(), sentence_end(&detail)),
            (false, false) => format!("Needs answer for {}: {detail}{extra}.", q.tool.trim()),
            (false, true) => format!("Needs answer for {}{extra}.", q.tool.trim()),
            (true, false) if extra.is_empty() => format!("Needs answer: {detail}{}", sentence_end(&detail)),
            (true, false) => format!("Needs answer: {detail}{extra}."),
            (true, true) => format!("Needs an answer on the board{extra}."),
        };
        out.push(Item { kind: "question", title: card_title(c), why, href: format!("/board#card-{}", c.id), label: "Answer on the board", t: card_time(c.created) });
    }

    // b. waiting: Running card with idle true and no questions
    let mut waiting: Vec<&Card> = live_cards.iter().copied().filter(|c| c.column == Column::Running && c.idle && c.questions.is_empty()).collect();
    sort_cards_newest(&mut waiting);
    for c in waiting {
        let why = match c.wait_by.as_deref() {
            Some("hook") => "The agent waits for you, reported by its hook.".to_string(),
            Some("quiet") => "The agent waits for you (a guess: the terminal went quiet).".to_string(),
            _ => "The agent waits for you.".to_string(),
        };
        out.push(Item { kind: "waiting", title: card_title(c), why, href: format!("/board#card-{}", c.id), label: "Open on the board", t: card_time(c.created) });
    }

    // c. check: failed check (ok false, not stopped) in Review or after all rounds
    let mut checks: Vec<&Card> = live_cards.iter().copied().filter(|c| c.column != Column::Done && failed_check(c).is_some() && (c.column == Column::Review || c.rounds >= ROUND_LIMIT)).collect();
    sort_cards_newest(&mut checks);
    for c in checks {
        let ck = failed_check(c).expect("filtered above");
        let round_word = if c.rounds == 1 { "round" } else { "rounds" };
        let kind_word = if ck.timed_out { "timed out" } else { "failed" };
        out.push(Item {
            kind: "check",
            title: card_title(c),
            why: format!("The check {kind_word} after {} {round_word}.", c.rounds),
            href: format!("/board#card-{}", c.id),
            label: "Open the check",
            t: card_time(c.created),
        });
    }

    // d. setup: same condition as the "action" badge in web/ui.js
    if input.setup.installed_agents == 0 || input.setup.model_choices == 0 {
        let why = match (input.setup.installed_agents == 0, input.setup.model_choices == 0) {
            (true, true) => "No CLI agent is installed and no model is set up yet.",
            (true, false) => "No CLI agent is installed on this computer.",
            (false, true) => "No model choice is set up yet.",
            (false, false) => "",
        };
        out.push(Item { kind: "setup", title: "Setup needs action".to_string(), why: why.to_string(), href: "/setup".to_string(), label: "Open Setup", t: None });
    }

    // e. limit: agent hit its usage limit while cards of that agent wait in Backlog or Context ready
    let mut limited: BTreeMap<&str, (usize, &Card)> = BTreeMap::new();
    for c in &live_cards {
        if !matches!(c.column, Column::Backlog | Column::ContextReady) {
            continue;
        }
        let name = agent_name(&c.agent);
        if name.is_empty() || !input.hits.iter().any(|h| h.agent == name) {
            continue;
        }
        limited
            .entry(name)
            .and_modify(|(count, newest)| {
                *count += 1;
                if c.created > newest.created {
                    *newest = c;
                }
            })
            .or_insert((1, c));
    }
    let mut limited_list: Vec<(&str, usize, &Card)> = limited.into_iter().map(|(a, (n, c))| (a, n, c)).collect();
    limited_list.sort_by_key(|(a, _, c)| (Reverse(c.created), *a));
    for (name, count, newest) in limited_list {
        let hit = input.hits.iter().find(|h| h.agent == name).expect("checked above");
        let reset = match &hit.clock {
            Some(clk) => format!("Resets about {clk}."),
            None if hit.until > input.now => format!("Resets in {}.", usage::span(hit.until - input.now)),
            None => "Reset time is not known.".to_string(),
        };
        let waiting = if count == 1 { "1 task waits on the board.".to_string() } else { format!("{count} tasks wait on the board.") };
        let href = if count == 1 { format!("/board#card-{}", newest.id) } else { "/board".to_string() };
        out.push(Item { kind: "limit", title: cut(&format!("Agent {name} limit reached"), TITLE_MAX), why: format!("{waiting} {reset}"), href, label: "Open the board", t: card_time(newest.created) });
    }

    // f. review: cards in Review (excluding cards already listed under failed check)
    let mut reviews: Vec<&Card> = live_cards.iter().copied().filter(|c| c.column == Column::Review && failed_check(c).is_none()).collect();
    sort_cards_newest(&mut reviews);
    for c in reviews {
        let why = if c.check.as_ref().is_some_and(|ck| ck.ok) && c.branch.is_some() {
            "The check passed. Ready to review and merge or discard."
        } else if c.branch.is_some() {
            "Ready to review and merge or discard."
        } else {
            "Ready to review on the board."
        };
        out.push(Item { kind: "review", title: card_title(c), why: why.to_string(), href: format!("/board#card-{}", c.id), label: "Open Review", t: card_time(c.created) });
    }

    // g. proposal: note proposals and checked research reports waiting for a yes
    let mut props: Vec<&Value> = input.proposals.iter().collect();
    props.sort_by_key(|p| Reverse(p["t"].as_u64().unwrap_or(0)));
    for p in props {
        let pkind = p["kind"].as_str().unwrap_or("");
        let path = p["path"].as_str().unwrap_or("");
        let why_raw = p["why"].as_str().unwrap_or("");
        let agent = p["agent"].as_str().unwrap_or("");
        let stale = p["stale"] == true;
        let from_report = agent == "hi.ai research" || (path.starts_with("research/") && why_raw.starts_with("research: "));
        let title = if from_report {
            let topic = why_raw.strip_prefix("research: ").unwrap_or(why_raw);
            if !topic.trim().is_empty() {
                cut(topic, TITLE_MAX)
            } else {
                cut(path, TITLE_MAX)
            }
        } else if pkind == "batch" {
            let n = p["count"].as_u64().unwrap_or(0);
            if !why_raw.trim().is_empty() {
                cut(why_raw, TITLE_MAX)
            } else {
                format!("Note batch ({n} notes)")
            }
        } else if !path.trim().is_empty() {
            cut(path, TITLE_MAX)
        } else if !why_raw.trim().is_empty() {
            cut(why_raw, TITLE_MAX)
        } else {
            "Note proposal".to_string()
        };
        let why = if from_report {
            if stale {
                "Checked research report waiting for your yes (the note changed; answer No).".to_string()
            } else {
                "Checked research report waiting for your yes to save to the vault.".to_string()
            }
        } else if pkind == "batch" {
            let n = p["count"].as_u64().unwrap_or(0);
            let reason = cut(why_raw, REASON_MAX);
            if reason.is_empty() {
                format!("Batch proposal for {n} notes waits for your yes.")
            } else {
                format!("Batch proposal for {n} notes waits for your yes: {reason}{}", sentence_end(&reason))
            }
        } else {
            let action = match pkind {
                "new" => "New note proposal",
                "delete" => "Delete note proposal",
                _ => "Note proposal",
            };
            let who = if agent.trim().is_empty() { "an agent" } else { agent.trim() };
            let reason = cut(why_raw, REASON_MAX);
            if stale {
                format!("{action} from {who} waits for your yes (the note changed; answer No).")
            } else if reason.is_empty() {
                format!("{action} from {who} waits for your yes.")
            } else {
                format!("{action} from {who} waits for your yes: {reason}{}", sentence_end(&reason))
            }
        };
        out.push(Item { kind: "proposal", title, why, href: "/brain".to_string(), label: "Open Brain", t: p["t"].as_u64() });
    }

    out
}

pub fn gather(app: &App) -> Vec<Item> {
    let cards = app.board.cards();
    let now = usage::now();
    let waiting_agents: BTreeSet<&str> =
        cards.iter().filter(|c| c.test.is_none() && matches!(c.column, Column::Backlog | Column::ContextReady)).map(|c| agent_name(&c.agent)).filter(|a| !a.is_empty()).collect();
    let hits: Vec<UsageHit> = waiting_agents.into_iter().filter_map(|a| usage::WATCH.hit(a, now).map(|(until, clock)| UsageHit { agent: a.to_string(), until, clock })).collect();
    let proposals = proposal::list(&proposal::dir(), &brain::vault_path());
    let path = std::env::var_os("PATH").unwrap_or_default();
    let report = catalog::report(&path, setup::family());
    let installed_agents = report["agents"].as_array().map_or(0, |a| a.iter().filter(|x| x["installed"] == true).count());
    let conn = setup::connections_view(&app.files.config, &path);
    let model_choices = conn["choices"].as_array().map_or(0, Vec::len);
    items(&Input { cards: &cards, proposals: &proposals, hits: &hits, setup: SetupState { installed_agents, model_choices }, now })
}

pub async fn route(State(app): State<Arc<App>>, headers: HeaderMap) -> Response {
    if let Err(r) = board::guard_read(&app, &headers) {
        return r.into_response();
    }
    let list = tokio::task::spawn_blocking(move || gather(&app)).await.unwrap_or_default();
    Json(json!({"items": list})).into_response()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::board::{Choice, Question};

    fn card(id: &str, col: Column, created: i64) -> Card {
        Card {
            id: id.into(),
            task: format!("Task {id}"),
            agent: "coder/small".into(),
            folder: None,
            column: col,
            findings: vec![],
            exit: None,
            created,
            worktree: None,
            branch: Some("hi-ai/t".into()),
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
        }
    }

    fn failed_ck(timed_out: bool) -> CheckResult {
        CheckResult { ok: false, stopped: false, timed_out, exit: Some(1), ran_at: 100, duration_ms: 500, command: "cargo test".into(), output: "1 failed".into(), after_round: 0, commit: None }
    }

    #[test]
    fn empty_input_returns_empty_list() {
        let out = items(&Input { cards: &[], proposals: &[], hits: &[], setup: SetupState { installed_agents: 1, model_choices: 1 }, now: 1000 });
        assert!(out.is_empty());
    }

    #[test]
    fn all_kinds_built_with_real_values_and_ordered() {
        let mut q_card = card("q1", Column::Running, 100);
        q_card.questions.push(Question {
            id: "qu1".into(),
            kind: "permission".into(),
            tool: "Bash".into(),
            detail: "cargo test".into(),
            choices: vec![Choice { label: "Yes".into(), keys: Some("y".into()) }],
        });

        let mut w_hook = card("w1", Column::Running, 110);
        w_hook.idle = true;
        w_hook.wait_by = Some("hook".into());

        let mut w_quiet = card("w2", Column::Running, 120);
        w_quiet.idle = true;
        w_quiet.wait_by = Some("quiet".into());

        let mut ck_review = card("c1", Column::Review, 130);
        ck_review.rounds = 2;
        ck_review.check = Some(failed_ck(false));

        let mut ck_rounds = card("c2", Column::Running, 140);
        ck_rounds.rounds = ROUND_LIMIT;
        ck_rounds.check = Some(failed_ck(true));

        let mut ck_stopped = card("c3", Column::Review, 150);
        ck_stopped.check = Some(CheckResult { stopped: true, ..failed_ck(false) });

        let lim_card = card("l1", Column::Backlog, 160);
        let mut rev_card = card("r1", Column::Review, 170);
        rev_card.check = Some(CheckResult { ok: true, ..failed_ck(false) });

        let mut done_card = card("d1", Column::Done, 180);
        done_card.check = Some(failed_ck(false));

        let mut test_card = card("t1", Column::Review, 190);
        test_card.test = Some("run-1".into());

        let proposals = vec![
            json!({"id": "p1", "t": 200, "path": "notes/a.md", "kind": "change", "why": "fix typo", "agent": "coder", "stale": false}),
            json!({"id": "p2", "t": 250, "path": "research/2026-11-15-x.md", "kind": "new", "why": "research: CPU speech speed", "agent": "hi.ai research", "stale": false}),
        ];
        let hits = vec![UsageHit { agent: "coder".into(), until: 1600, clock: None }];

        let out = items(&Input {
            cards: &[q_card, w_hook, w_quiet, ck_review, ck_rounds, ck_stopped, lim_card, rev_card, done_card, test_card],
            proposals: &proposals,
            hits: &hits,
            setup: SetupState { installed_agents: 0, model_choices: 1 },
            now: 1000,
        });

        let kinds: Vec<&str> = out.iter().map(|i| i.kind).collect();
        assert_eq!(kinds, vec!["question", "waiting", "waiting", "check", "check", "setup", "limit", "review", "review", "proposal", "proposal"]);

        assert_eq!(out[0].href, "/board#card-q1");
        assert!(out[0].why.contains("Bash") && out[0].why.contains("cargo test"));
        // waiting newest first: w2 (quiet) then w1 (hook)
        assert_eq!(out[1].t, Some(120));
        assert!(out[1].why.contains("guess"));
        assert_eq!(out[2].t, Some(110));
        assert!(out[2].why.contains("hook"));
        // check newest first: c2 (3 rounds, timed out) then c1 (2 rounds, failed)
        assert_eq!(out[3].t, Some(140));
        assert!(out[3].why.contains("3 rounds") && out[3].why.contains("timed out"));
        assert_eq!(out[4].t, Some(130));
        assert!(out[4].why.contains("2 rounds") && out[4].why.contains("failed"));
        // setup has t: null
        assert_eq!((out[5].href.as_str(), out[5].t), ("/setup", None));
        // limit
        assert!(out[6].title.contains("coder") && out[6].why.contains("10m"));
        assert_eq!(out[6].href, "/board#card-l1");
        // review: r1 (170) then c3 (150, stopped check falls into review)
        assert_eq!((out[7].t, out[8].t), (Some(170), Some(150)));
        // proposals newest first: p2 (report) then p1 (note)
        assert_eq!(out[9].title, "CPU speech speed");
        assert!(out[9].why.contains("research report"));
        assert_eq!(out[10].title, "notes/a.md");
        assert!(out[10].why.contains("fix typo"));
    }

    #[test]
    fn long_titles_and_details_are_cut() {
        let mut c = card("long", Column::Running, 100);
        c.task = "α ".repeat(60);
        c.questions.push(Question { id: "q".into(), kind: "question".into(), tool: "AskUserQuestion".into(), detail: "word ".repeat(50), choices: vec![] });
        let out = items(&Input { cards: &[c], proposals: &[], hits: &[], setup: SetupState { installed_agents: 1, model_choices: 1 }, now: 1000 });
        assert_eq!(out.len(), 1);
        assert!(out[0].title.chars().count() <= TITLE_MAX);
        assert!(out[0].title.ends_with("..."));
        assert!(out[0].why.len() < 180 && out[0].why.contains("..."));
    }

    #[test]
    fn setup_hidden_when_agent_and_choice_exist() {
        let ok = items(&Input { cards: &[], proposals: &[], hits: &[], setup: SetupState { installed_agents: 1, model_choices: 1 }, now: 1000 });
        assert!(ok.is_empty());
        let no_choice = items(&Input { cards: &[], proposals: &[], hits: &[], setup: SetupState { installed_agents: 1, model_choices: 0 }, now: 1000 });
        assert_eq!(no_choice.len(), 1);
        assert_eq!(no_choice[0].kind, "setup");
    }

    #[tokio::test]
    async fn route_needs_read_guard_and_returns_items() {
        let dir = crate::agent::tests::tmp("turn-route");
        let files = crate::agent::Files { config: dir.join("agents.json"), log: dir.join("log.jsonl") };
        let local = Arc::new(App {
            graph: serde_json::from_str(crate::DEFAULT_GRAPH).unwrap(),
            brain: crate::Brain::Dry(std::time::Duration::ZERO),
            run: Default::default(),
            files: files.clone(),
            usage: Default::default(),
            board: Arc::new(board::Board::load(dir.join("board.json"), "127.0.0.1:1")),
            phone: Default::default(),
        });
        let lan = Arc::new(App {
            graph: serde_json::from_str(crate::DEFAULT_GRAPH).unwrap(),
            brain: crate::Brain::Dry(std::time::Duration::ZERO),
            run: Default::default(),
            files,
            usage: Default::default(),
            board: Arc::new(board::Board::load(dir.join("lan-board.json"), "0.0.0.0:8650")),
            phone: Default::default(),
        });
        let mut foreign = HeaderMap::new();
        foreign.insert(axum::http::header::ORIGIN, "http://evil.example".parse().unwrap());
        assert_eq!(route(State(local.clone()), foreign).await.status(), axum::http::StatusCode::FORBIDDEN);
        assert_eq!(route(State(lan), HeaderMap::new()).await.status(), axum::http::StatusCode::FORBIDDEN);

        let ok = route(State(local), HeaderMap::new()).await;
        assert_eq!(ok.status(), axum::http::StatusCode::OK);
        let body: Value = serde_json::from_slice(&axum::body::to_bytes(ok.into_body(), 1 << 20).await.unwrap()).unwrap();
        assert!(body["items"].is_array());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn turn_page_follows_page_rules() {
        let html = std::fs::read_to_string(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("web/turn.html")).unwrap();
        for bad in ["confirm(", "alert(", "prompt(", "innerHTML", "http://", "https://"] {
            assert!(!html.contains(bad), "web/turn.html must not contain {bad}");
        }
        for need in ["Nothing waits for you.", "The list could not be read.", "/turn.json", "document.hidden", "10000"] {
            assert!(html.contains(need), "web/turn.html lacks {need}");
        }
        // no hex colours
        for (i, _) in html.match_indices('#') {
            let hex_len = html[i + 1..].chars().take_while(|c| c.is_ascii_hexdigit()).count();
            let after = html[i + 1..].chars().nth(hex_len);
            assert!(
                !(matches!(hex_len, 3 | 4 | 6 | 8) && !matches!(after, Some(c) if c.is_alphanumeric() || c == '_' || c == '-')),
                "hex colour in web/turn.html near {}",
                &html[i..(i + 12).min(html.len())]
            );
        }
    }
}
