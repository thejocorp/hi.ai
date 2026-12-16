//! Note fields: what kind of claim a note is, when it was last checked, when to check it again, and the one plain
//! line that warns a reader. The fields live in the note's own front matter. Nothing here writes into the vault:
//! a change to a note's text goes through a proposal and waits for a yes (proposal.rs).

use std::collections::BTreeMap;

/// kind and the days until its check is due. These are estimates from a research report, not measured; change them here only.
/// A handoff is a note of what was done, with proof, and what is open; its dates are not checked facts, so it has no check days.
pub const KINDS: [(&str, i64); 7] = [("preference", 180), ("decision", 30), ("fact", 14), ("observation", 7), ("external", 3), ("guess", 0), ("handoff", 0)];

pub type Fields = BTreeMap<String, String>;

pub fn days_for(kind: &str) -> Option<i64> {
    KINDS.iter().find(|(k, _)| *k == kind).map(|(_, d)| *d)
}

/// the note's kind when it is one of the known ones
pub fn kind_of(f: &Fields) -> Option<&'static str> {
    KINDS.iter().map(|(k, _)| *k).find(|k| f.get("kind").is_some_and(|v| v == k))
}

/// text a person or an agent wrote: no control characters, so it cannot move a terminal's cursor or fake a line
pub fn clean(s: &str) -> String {
    s.chars().filter(|c| !c.is_control()).collect()
}

fn day_number(date: &str) -> Option<i64> {
    let n = |a: usize, b: usize| -> Option<i64> { date.get(a..b)?.parse().ok() };
    (date.len() == 10 && date.get(4..5)? == "-" && date.get(7..8)? == "-").then_some(())?;
    let (y, m, d) = (n(0, 4)?, n(5, 7)?, n(8, 10)?);
    ((1..=12).contains(&m) && (1..=31).contains(&d)).then(|| crate::calls::days(y, m, d))
}

/// Runs a command for at most `secs` seconds and ends it at the limit; (success, stdout, stderr), None when it did not start or timed out.
pub fn run_limited(cmd: &mut std::process::Command, secs: u64) -> Option<(bool, String, String)> {
    use std::io::Read;
    use std::process::Stdio;
    let mut c = cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().ok()?;
    // both pipes are read while the command runs: one that writes more than a pipe holds would otherwise wait for the limit
    fn drain(pipe: Option<impl Read + Send + 'static>) -> std::thread::JoinHandle<String> {
        std::thread::spawn(move || {
            let mut b = vec![];
            if let Some(mut p) = pipe {
                let _ = p.by_ref().take(1 << 20).read_to_end(&mut b);
                let _ = std::io::copy(&mut p, &mut std::io::sink());
            }
            String::from_utf8_lossy(&b).into_owned()
        })
    }
    let (out, err) = (drain(c.stdout.take()), drain(c.stderr.take()));
    let end = std::time::Instant::now() + std::time::Duration::from_secs(secs);
    let status = loop {
        if let Some(s) = c.try_wait().ok()? {
            break s;
        }
        if std::time::Instant::now() >= end {
            let _ = c.kill();
            let _ = c.wait();
            return None;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    };
    Some((status.success(), out.join().unwrap_or_default(), err.join().unwrap_or_default()))
}

/// seconds east of UTC from the text of `date +%z` ("+0200", "-0530")
fn parse_offset(z: &str) -> Option<i64> {
    let z = z.trim();
    let n: i64 = z.get(1..)?.parse().ok()?;
    let secs = (n / 100) * 3600 + (n % 100) * 60;
    Some(if z.starts_with('-') { -secs } else { secs })
}

static OFFSET: std::sync::atomic::AtomicI64 = std::sync::atomic::AtomicI64::new(0);
/// when the offset was learned, seconds since the epoch; 0 = not yet
static LEARNED: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
static LEARNING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn unix_now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// Asks `date +%z` (at most 5 seconds, no lock held) and keeps the answer. No `date` or no answer means UTC, said once.
/// shortcut: a time zone crate when that matters
fn learn_offset() {
    use std::sync::atomic::Ordering::SeqCst;
    let off = run_limited(std::process::Command::new("date").arg("+%z"), 5).filter(|(ok, _, _)| *ok).and_then(|(_, o, _)| parse_offset(&o));
    if off.is_none() {
        static SAID: std::sync::Once = std::sync::Once::new();
        SAID.call_once(|| eprintln!("hi.ai: the local time zone is unknown (no answer from `date`), so notes are dated in UTC"));
    }
    OFFSET.store(off.unwrap_or(0), SeqCst);
    LEARNED.store(unix_now(), SeqCst);
    LEARNING.store(false, SeqCst);
}

/// Called once at start, before the async runtime exists: learns the offset where waiting is harmless.
pub fn init_local_offset() {
    LEARNING.store(true, std::sync::atomic::Ordering::SeqCst);
    learn_offset();
}

/// Seconds east of UTC. Never waits: it returns what is known (UTC before the first answer) and, when the answer is
/// older than an hour, refreshes it on a thread of its own.
fn local_offset() -> i64 {
    use std::sync::atomic::Ordering::SeqCst;
    let at = LEARNED.load(SeqCst);
    if unix_now().saturating_sub(at) >= 3600 && !LEARNING.swap(true, SeqCst) && std::thread::Builder::new().spawn(learn_offset).is_err() {
        LEARNING.store(false, SeqCst);
    }
    OFFSET.load(SeqCst)
}

/// the person's local day as YYYY-MM-DD
pub fn today() -> String {
    crate::calls::iso(i64::try_from(unix_now()).unwrap_or(0) + local_offset()).chars().take(10).collect()
}

pub fn add_days(date: &str, n: i64) -> Option<String> {
    let (y, m, d) = crate::calls::civil(day_number(date)? + n);
    Some(format!("{y:04}-{m:02}-{d:02}"))
}

/// One plain line for an agent before a note, when it needs one: a guess, a claim from outside, a note past its check
/// date or its valid_until date, and "not checked yet" for a note with no fields or no check date (an agent must not
/// state it as a fact). `checks` are the parts the index found around the note (a changed source, a changed dependency).
/// A verified date in the future counts as unreadable.
pub fn warning(f: &Fields, today: &str, checks: &[String]) -> Option<String> {
    line(f, today, checks)
}

/// the same line for the Brain page
pub fn page_warning(f: &Fields, today: &str, checks: &[String]) -> Option<String> {
    line(f, today, checks)
}

fn line(f: &Fields, today: &str, checks: &[String]) -> Option<String> {
    let t = day_number(today);
    let mut parts: Vec<String> = match kind_of(f) {
        None => vec!["not checked yet".into()],
        Some("guess") => vec!["a guess, not a source".into()],
        // a handoff is not a checked fact: its dates say nothing, its body is checked in brain.rs (handoff_checks)
        Some("handoff") => {
            if f.get("valid_until").is_none_or(|v| v.is_empty()) {
                vec!["a handoff without valid_until".into()]
            } else {
                vec![]
            }
        }
        Some(kind) => {
            let verified = f.get("verified").filter(|v| day_number(v).is_some_and(|d| t.is_none_or(|t| d <= t)));
            let due = f.get("check_after").filter(|d| day_number(d).is_some());
            let mut parts = vec![];
            match (verified, due) {
                (Some(v), Some(d)) if day_number(d).zip(t).is_some_and(|(d, t)| d < t) => parts.push(format!("old: checked {v}, due again {d}")),
                (Some(_), Some(_)) => {}
                _ => parts.push("not checked yet".into()),
            }
            if kind == "external" {
                parts.push("can change".into());
            }
            parts
        }
    };
    if let Some(d) = f.get("valid_until").filter(|d| day_number(d).zip(t).is_some_and(|(d, t)| d < t)) {
        parts.push(format!("past its valid_until date {d}"));
    }
    parts.extend(checks.iter().cloned());
    (!parts.is_empty()).then(|| format!("Warning: {}.", parts.join("; ")))
}

/// a note with no kind at all
pub fn unchecked(f: &Fields) -> bool {
    kind_of(f).is_none()
}

/// The text with `key: value` set in the front matter, the rest kept as written: the key's line is replaced where it is
/// (its indented lines with it), else a line is added at the end of the block; line endings stay; a note with no
/// block gets one. A block that is never closed is an error: nothing is guessed.
pub fn set_field(text: &str, key: &str, value: &str) -> Result<String, String> {
    let value = clean(value);
    let (open, eol) = if text.starts_with("---\r\n") {
        ("---\r\n", "\r\n")
    } else if text.starts_with("---\n") {
        ("---\n", "\n")
    } else {
        return Ok(format!("---\n{key}: {value}\n---\n\n{text}"));
    };
    let lines: Vec<&str> = text[open.len()..].split_inclusive('\n').collect();
    let end = lines.iter().position(|l| l.trim_end() == "---").ok_or("This note's front matter is never closed with ---, so a field cannot be set.")?;
    let (mut out, mut done, mut cont) = (String::from(open), false, false);
    for l in &lines[..end] {
        if cont && (l.starts_with(' ') || l.starts_with('\t')) {
            continue;
        }
        cont = false;
        if l.starts_with(&format!("{key}:")) {
            cont = true;
            if !done {
                out += &format!("{key}: {value}{eol}");
                done = true;
            }
            continue;
        }
        out += l;
    }
    if !done {
        out += &format!("{key}: {value}{eol}");
    }
    out += &lines[end..].concat();
    Ok(out)
}

/// verified = today and check_after from the kind, when the note carries a known kind; else the text as it is
pub fn stamp(text: &str, today: &str) -> String {
    let (f, _) = crate::brain::front_matter_fields(text);
    let Some(days) = kind_of(&f).filter(|k| *k != "handoff").and_then(days_for) else { return text.to_string() };
    let Some(due) = add_days(today, days) else { return text.to_string() };
    set_field(text, "verified", today).and_then(|t| set_field(&t, "check_after", &due)).unwrap_or_else(|_| text.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn f(pairs: &[(&str, &str)]) -> Fields {
        pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
    }

    #[test]
    fn dates_add_across_months_and_leap_years() {
        assert_eq!(add_days("2026-11-15", 14).as_deref(), Some("2026-11-29"));
        assert_eq!(add_days("2026-11-25", 14).as_deref(), Some("2026-12-09"));
        assert_eq!(add_days("2028-02-28", 1).as_deref(), Some("2028-02-29"));
        assert_eq!(add_days("not a date", 1), None);
    }

    #[test]
    fn an_expired_note_warns_with_both_dates() {
        let w = warning(&f(&[("kind", "preference"), ("verified", "2026-01-01"), ("check_after", "2026-06-30")]), "2026-11-15", &[]).unwrap();
        assert_eq!(w, "Warning: old: checked 2026-01-01, due again 2026-06-30.");
        let w = warning(&f(&[("kind", "fact"), ("verified", "2026-01-01"), ("check_after", "2026-01-15")]), "2026-11-15", &[]).unwrap();
        assert!(!w.contains("can change"), "{w}");
    }

    #[test]
    fn a_fresh_note_gets_no_line_whatever_its_kind_except_external_and_guess() {
        for k in ["preference", "decision", "fact", "observation"] {
            assert_eq!(warning(&f(&[("kind", k), ("verified", "2026-11-15"), ("check_after", "2026-12-30")]), "2026-11-15", &[]), None, "{k}");
        }
        let w = warning(&f(&[("kind", "external"), ("verified", "2026-11-15"), ("check_after", "2026-11-18")]), "2026-11-15", &[]).unwrap();
        assert_eq!(w, "Warning: can change.");
        let w = warning(&f(&[("kind", "guess"), ("verified", "2026-11-15"), ("check_after", "2026-11-15")]), "2026-11-15", &[]).unwrap();
        assert_eq!(w, "Warning: a guess, not a source.");
    }

    #[test]
    fn a_note_past_its_valid_until_date_is_marked_and_one_before_it_or_without_the_field_is_not() {
        let base = [("kind", "decision"), ("verified", "2026-11-10"), ("check_after", "2026-12-30")];
        assert_eq!(warning(&f(&base), "2026-11-15", &[]), None, "no field: unchanged");
        let mut before = base.to_vec();
        before.push(("valid_until", "2026-11-30"));
        assert_eq!(warning(&f(&before), "2026-11-15", &[]), None, "before its date");
        let mut past = base.to_vec();
        past.push(("valid_until", "2026-11-14"));
        assert_eq!(warning(&f(&past), "2026-11-15", &[]).unwrap(), "Warning: past its valid_until date 2026-11-14.");
    }

    #[test]
    fn a_note_with_no_fields_warns_as_not_checked_for_agents_and_the_page() {
        for c in [Fields::new(), f(&[("kind", "nonsense")])] {
            assert_eq!(warning(&c, "2026-11-15", &[]).unwrap(), "Warning: not checked yet.");
            assert_eq!(page_warning(&c, "2026-11-15", &[]), warning(&c, "2026-11-15", &[]));
        }
        assert!(unchecked(&Fields::new()) && !unchecked(&f(&[("kind", "fact")])));
    }

    #[test]
    fn a_kind_nobody_has_checked_or_a_date_in_the_future_warns_as_not_checked_yet() {
        let cases = [f(&[("kind", "observation")]), f(&[("kind", "fact"), ("check_after", "soon")]), f(&[("kind", "fact"), ("verified", "2099-01-01"), ("check_after", "2099-01-15")])];
        for c in &cases {
            assert_eq!(warning(c, "2026-11-15", &[]).unwrap(), "Warning: not checked yet.", "{c:?}");
        }
        let ext = f(&[("kind", "external")]);
        assert_eq!(warning(&ext, "2026-11-15", &[]).unwrap(), "Warning: not checked yet; can change.");
        let old = f(&[("kind", "fact"), ("verified", "2026-01-01"), ("check_after", "2026-01-15")]);
        assert_eq!(warning(&old, "2026-11-15", &[]), page_warning(&old, "2026-11-15", &[]));
    }

    #[test]
    fn the_offset_text_of_date_is_read_in_both_directions_and_nonsense_is_none() {
        assert_eq!(parse_offset("+0200\n"), Some(7200));
        assert_eq!(parse_offset("-0530"), Some(-19800));
        assert_eq!(parse_offset("+0000"), Some(0));
        assert_eq!((parse_offset(""), parse_offset("x"), parse_offset("+zz")), (None, None, None));
    }

    #[test]
    fn the_local_day_never_waits_and_is_a_date() {
        let t = std::time::Instant::now();
        let d = today();
        assert!(t.elapsed().as_secs() < 2, "today() must not run a command it waits for");
        assert!(day_number(&d).is_some(), "{d}");
    }

    #[test]
    fn stamping_sets_the_dates_from_the_kind_and_keeps_the_rest_in_place() {
        let t = "---\nline: One.\nkind: fact\nsource: x\nverified: 2020-01-01\nzzz: last\n---\n\n# Body\n";
        let s = stamp(t, "2026-11-15");
        assert_eq!(s, "---\nline: One.\nkind: fact\nsource: x\nverified: 2026-11-15\nzzz: last\ncheck_after: 2026-11-29\n---\n\n# Body\n");
        assert_eq!(stamp(&s, "2026-11-15"), s);
    }

    #[test]
    fn stamping_keeps_crlf_line_endings() {
        let t = "---\r\nline: One.\r\nkind: fact\r\n---\r\nBody\r\n";
        let s = stamp(t, "2026-11-15");
        assert_eq!(s, "---\r\nline: One.\r\nkind: fact\r\nverified: 2026-11-15\r\ncheck_after: 2026-11-29\r\n---\r\nBody\r\n");
    }

    #[test]
    fn stamping_leaves_a_note_without_a_known_kind_alone() {
        for t in ["# Plain\n", "---\nline: A\n---\nx\n", "---\nkind: nonsense\n---\nx\n"] {
            assert_eq!(stamp(t, "2026-11-15"), t);
        }
    }

    #[test]
    fn set_field_adds_a_block_to_a_plain_note_strips_control_characters_and_refuses_an_open_block() {
        let s = set_field("# Plain\n", "kind", "fact\u{1b}[2J").unwrap();
        assert!(s.starts_with("---\nkind: fact[2J\n---\n"), "{s:?}");
        assert!(set_field("---\nline: A\nno end\n", "kind", "fact").is_err());
        let s = set_field("---\noverview: |\n  one\n  two\nkind: fact\n---\nx\n", "overview", "short").unwrap();
        assert_eq!(s, "---\noverview: short\nkind: fact\n---\nx\n");
    }

    #[cfg(unix)]
    #[test]
    fn a_command_that_hangs_is_ended_at_the_limit() {
        let t = std::time::Instant::now();
        assert!(run_limited(std::process::Command::new("sh").args(["-c", "sleep 30"]), 1).is_none());
        assert!(t.elapsed().as_secs() < 10);
        assert_eq!(run_limited(std::process::Command::new("sh").args(["-c", "echo hi"]), 5).unwrap(), (true, "hi\n".to_string(), String::new()));
    }

    #[cfg(unix)]
    #[test]
    fn a_command_that_writes_more_than_a_pipe_holds_still_finishes() {
        let big = run_limited(std::process::Command::new("sh").args(["-c", "head -c 300000 /dev/zero | tr '\\0' a; head -c 300000 /dev/zero | tr '\\0' b >&2"]), 5);
        assert_eq!(big.map(|(ok, out, err)| (ok, out.len(), err.len())), Some((true, 300_000, 300_000)));
    }
}
