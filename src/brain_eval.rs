//! The brain's golden test set (research of 20 Nov 2026: a fixed set of questions with known answers decides every
//! brain change, not taste). Each question is asked as `brain find` asks it, and the score says where the note that holds
//! the answer comes: in the first `k` hits (what `find` shows), the rank of the first right note (MRR), and whether a
//! question the vault cannot answer gets "no note matches" (abstain). The set names the vault commit its answers come
//! from; the notes stay in the vault repository (they are private: never copied into this repo). `tools/golden` takes
//! that commit out of a local clone into a temp folder and runs the set there; `tools/ci` runs `tools/golden`.
//! `hi-ai brain eval` runs the same set by hand, also through an OpenViking named in HI_AI_VIKING (a test server only:
//! the eval reads, it never syncs).

use crate::brain::{self, Index};
use serde::Deserialize;
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
};

/// the set in this repository, from its root
pub const SET: &str = "tests/golden/brain/set.json";

#[derive(Deserialize)]
pub struct Set {
    pub vault_commit: String,
    pub k: usize,
    pub floors: Floors,
    pub questions: Vec<Question>,
}

/// the lowest score a brain change may leave; raised when the brain gets better, never lowered without Jo's yes
#[derive(Deserialize, Clone, Copy)]
pub struct Floors {
    pub hit: f64,
    pub mrr: f64,
    pub abstain: f64,
}

#[derive(Deserialize)]
pub struct Question {
    pub id: String,
    /// exact (a name, path, version or flag), keyword, paraphrase (other words than the note's) or none (no answer)
    pub kind: String,
    pub ask: String,
    /// the notes that answer it, each a vault path or `n:` and the hash of one (see `named`); empty when no note answers
    #[serde(default)]
    pub expect: Vec<String>,
    /// words every expected note holds, so a vault change that drops the answer fails the set instead of the brain
    #[serde(default)]
    pub evidence: String,
}

/// A note named without its path: `n:` and the FNV-1a hash of the vault path. The set lives in a repository meant to be
/// public and the vault's folder and note names can be private words (tools/leak-guard), so the set names notes this way
/// and the eval maps the names back with the vault at hand. It hides names from a reader, it is no protection against
/// someone guessing paths.
pub fn named(path: &str) -> String {
    format!("n:{}", crate::proposal::hash(path.as_bytes()))
}

/// whether an expected entry (a path or a hashed name) is this note
pub fn is(want: &str, path: &str) -> bool {
    want == path || (want.starts_with("n:") && want == named(path))
}

/// the vault path an expected entry stands for, when that note is active in the vault
fn resolve<'a>(idx: &'a Index, want: &str) -> Option<&'a str> {
    idx.notes.keys().find(|p| is(want, p)).map(String::as_str)
}

pub fn load(path: &Path) -> Result<Set, String> {
    let text = fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    serde_json::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))
}

/// What is wrong with the set itself, checked against the vault: ids, kinds, and that every expected note is in the
/// vault, is not superseded and holds the evidence. Empty when the set is sound.
pub fn problems(set: &Set, vault: Option<&Index>) -> Vec<String> {
    let mut out = vec![];
    let mut ids = BTreeSet::new();
    for q in &set.questions {
        if !ids.insert(q.id.as_str()) {
            out.push(format!("{}: the id is used twice", q.id));
        }
        let none = q.kind == "none";
        if !["exact", "keyword", "paraphrase", "none"].contains(&q.kind.as_str()) {
            out.push(format!("{}: unknown kind '{}'", q.id, q.kind));
        }
        if none != q.expect.is_empty() {
            out.push(format!("{}: a question has expected notes exactly when its kind is not none", q.id));
        }
        if !none && q.evidence.trim().is_empty() {
            out.push(format!("{}: no evidence words", q.id));
        }
        let Some(idx) = vault else { continue };
        for want in &q.expect {
            match resolve(idx, want) {
                None => out.push(format!("{}: '{want}' is not an active note in the vault", q.id)),
                Some(p) => {
                    let raw = fs::read_to_string(idx.root.join(p)).unwrap_or_default().to_lowercase();
                    if !raw.contains(&q.evidence.to_lowercase()) {
                        out.push(format!("{}: '{p}' does not hold the evidence '{}'", q.id, q.evidence));
                    }
                }
            }
        }
    }
    out
}

/// the notes the brain's own word search gives for a question, best first, every project (as with --all-projects)
pub fn by_words(idx: &Index, ask: &str, k: usize) -> Vec<String> {
    brain::find(idx, ask).into_iter().take(k).map(|(n, _)| n.path.clone()).collect()
}

/// the note paths of a `brain find` answer: the first word of each line, nothing for "no note matches"
pub fn paths_of(answer: &str) -> Vec<String> {
    answer
        .lines()
        .filter(|l| !l.trim().is_empty() && !l.starts_with("no note matches") && !l.contains("note(s) of other projects"))
        .filter_map(|l| l.split_whitespace().next())
        .map(String::from)
        .collect()
}

#[derive(Default)]
pub struct Report {
    pub answerable: usize,
    pub hits: usize,
    pub first: usize,
    pub rr: f64,
    pub unanswerable: usize,
    pub abstained: usize,
    /// kind -> (hits, questions)
    pub kinds: BTreeMap<String, (usize, usize)>,
    /// one line per question that missed or did not abstain
    pub misses: Vec<String>,
    pub problems: Vec<String>,
}

impl Report {
    pub fn hit(&self) -> f64 {
        ratio(self.hits, self.answerable)
    }
    pub fn mrr(&self) -> f64 {
        if self.answerable == 0 {
            0.0
        } else {
            self.rr / self.answerable as f64
        }
    }
    pub fn abstain(&self) -> f64 {
        ratio(self.abstained, self.unanswerable)
    }

    /// the floors this score falls below; empty when it passes
    pub fn below(&self, f: Floors) -> Vec<String> {
        let mut out = vec![];
        for (name, got, floor) in [("hit", self.hit(), f.hit), ("mrr", self.mrr(), f.mrr), ("abstain", self.abstain(), f.abstain)] {
            if got + 1e-9 < floor {
                out.push(format!("{name} {got:.3} is below its floor {floor:.3}"));
            }
        }
        out
    }

    pub fn text(&self, set: &Set, how: &str) -> String {
        let mut s = format!(
            "golden set, {how}, {} questions on vault {}: hit@{k} {:.3} ({}/{}), hit@1 {:.3}, MRR@{k} {:.3}, abstain {:.3} ({}/{})\n",
            self.answerable + self.unanswerable,
            &set.vault_commit[..set.vault_commit.len().min(12)],
            self.hit(),
            self.hits,
            self.answerable,
            ratio(self.first, self.answerable),
            self.mrr(),
            self.abstain(),
            self.abstained,
            self.unanswerable,
            k = set.k
        );
        for (kind, (h, n)) in &self.kinds {
            s += &format!("  {kind}: {h}/{n}\n");
        }
        for m in &self.misses {
            s += &format!("  miss {m}\n");
        }
        for p in &self.problems {
            s += &format!("  set problem: {p}\n");
        }
        s
    }

    pub fn json(&self, set: &Set, how: &str) -> Value {
        json!({"how": how, "vault_commit": set.vault_commit, "k": set.k, "hit": self.hit(), "hit1": ratio(self.first, self.answerable), "mrr": self.mrr(),
            "abstain": self.abstain(), "answerable": self.answerable, "unanswerable": self.unanswerable,
            "kinds": self.kinds.iter().map(|(k, (h, n))| (k.clone(), json!([h, n]))).collect::<serde_json::Map<String, Value>>(), "misses": self.misses, "problems": self.problems})
    }
}

fn ratio(a: usize, b: usize) -> f64 {
    if b == 0 {
        0.0
    } else {
        a as f64 / b as f64
    }
}

/// Scores the answers (question id -> the paths the brain gave, best first) against the set.
pub fn score(set: &Set, answers: &BTreeMap<String, Vec<String>>) -> Report {
    let mut r = Report::default();
    for q in &set.questions {
        let got: Vec<&String> = answers.get(&q.id).map(|v| v.iter().take(set.k).collect()).unwrap_or_default();
        if q.expect.is_empty() {
            r.unanswerable += 1;
            if got.is_empty() {
                r.abstained += 1;
            } else {
                r.misses.push(format!("{} (no answer in the vault, got {}): {}", q.id, got[0], q.ask));
            }
            continue;
        }
        r.answerable += 1;
        let entry = r.kinds.entry(q.kind.clone()).or_default();
        entry.1 += 1;
        match got.iter().position(|p| q.expect.iter().any(|w| is(w, p))) {
            Some(rank) => {
                r.hits += 1;
                entry.0 += 1;
                r.rr += 1.0 / (rank + 1) as f64;
                if rank == 0 {
                    r.first += 1;
                }
            }
            None => r.misses.push(format!("{} ({}, wanted {}): {}", q.id, q.kind, q.expect[0], q.ask)),
        }
    }
    r
}

/// the set's checks and readable miss lines: hashed note names written as the paths of the vault at hand
fn finish(set: &Set, mut r: Report, idx: &Index) -> Report {
    r.problems = problems(set, Some(idx));
    for m in &mut r.misses {
        for p in idx.notes.keys() {
            *m = m.replace(&named(p), p);
        }
    }
    r
}

/// the whole set with the vault's word search
pub fn eval_words(set: &Set, vault: &Path) -> Report {
    let idx = Index::new(vault.to_path_buf());
    let answers = set.questions.iter().map(|q| (q.id.clone(), by_words(&idx, &q.ask, set.k))).collect();
    finish(set, score(set, &answers), &idx)
}

/// `hi-ai brain eval [--set FILE] [--vault DIR] [--viking] [--json]`; exits 1 when the set is unsound or a floor is missed
pub async fn cli(args: &[String]) -> i32 {
    let (mut set_path, mut vault, mut viking, mut as_json) = (PathBuf::from(SET), brain::vault_path(), false, false);
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--set" => set_path = it.next().map(PathBuf::from).unwrap_or(set_path),
            "--vault" => vault = it.next().map(PathBuf::from).unwrap_or(vault),
            "--viking" => viking = true,
            "--json" => as_json = true,
            _ => {
                eprintln!("usage: hi-ai brain eval [--set {SET}] [--vault <folder>] [--viking] [--json]");
                return 2;
            }
        }
    }
    let set = match load(&set_path) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("{e}");
            return 1;
        }
    };
    let (report, how) = if viking {
        // only an address given for this run: the eval never reads viking.json, so it cannot reach the person's own index by mistake
        let get = |k: &str| std::env::var(k).ok().filter(|v| !v.trim().is_empty());
        let (Some(url), Some(key)) = (get("HI_AI_VIKING"), get("HI_AI_VIKING_KEY")) else {
            eprintln!("--viking needs HI_AI_VIKING and HI_AI_VIKING_KEY of a test server (never the index of the real vault)");
            return 2;
        };
        let Some(v) = crate::viking::Viking::new(&url, &key) else { return 1 };
        if !v.healthy().await {
            eprintln!("OpenViking at {url} does not answer");
            return 1;
        }
        let log = std::env::temp_dir().join(format!("hi-ai-eval-reads-{}.jsonl", std::process::id()));
        let mut answers = BTreeMap::new();
        for q in &set.questions {
            let out = match crate::viking::run_in(&v, &vault, &["find".to_string(), q.ask.clone()], &log).await {
                Ok(o) => o,
                Err(e) => {
                    eprintln!("{}: {e}", q.id);
                    return 1;
                }
            };
            answers.insert(q.id.clone(), paths_of(&out));
        }
        let _ = fs::remove_file(&log);
        (finish(&set, score(&set, &answers), &Index::new(vault.clone())), format!("meaning and word search fused (OpenViking {url})"))
    } else {
        (eval_words(&set, &vault), "word search".to_string())
    };
    let below = report.below(set.floors);
    if as_json {
        let mut j = report.json(&set, &how);
        j["below"] = json!(below);
        println!("{j}");
    } else {
        print!("{}", report.text(&set, &how));
        for b in &below {
            println!("  FAIL {b}");
        }
    }
    i32::from(!(report.problems.is_empty() && below.is_empty()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn repo_set() -> Set {
        load(&Path::new(env!("CARGO_MANIFEST_DIR")).join(SET)).unwrap()
    }

    #[test]
    fn the_set_in_the_repo_is_sound_and_big_enough() {
        let set = repo_set();
        assert_eq!(problems(&set, None), Vec::<String>::new());
        let answerable = set.questions.iter().filter(|q| !q.expect.is_empty()).count();
        let none = set.questions.len() - answerable;
        assert!(answerable >= 50 && none >= 10, "{answerable} with an answer, {none} without");
        for kind in ["exact", "keyword", "paraphrase"] {
            assert!(set.questions.iter().filter(|q| q.kind == kind).count() >= 8, "too few {kind} questions");
        }
        assert!(set.vault_commit.len() == 40 && set.vault_commit.chars().all(|c| c.is_ascii_hexdigit()), "the full vault commit");
        assert_eq!(set.k, 8, "find shows 8 hits");
        assert!(set.questions.iter().flat_map(|q| &q.expect).all(|w| w.starts_with("n:") && w.len() == 18), "notes named by hash only");
        for f in [set.floors.hit, set.floors.mrr, set.floors.abstain] {
            assert!((0.0..=1.0).contains(&f) && f > 0.0, "a floor between 0 and 1");
        }
    }

    /// a three note vault of its own per test (tests run in parallel and tmp() empties the folder it names)
    fn tiny(tag: &str) -> (PathBuf, Set) {
        let d = crate::agent::tests::tmp(&format!("golden-{tag}"));
        fs::write(d.join("ports.md"), "---\nline: Art Lab listens on port 8642\nkind: fact\n---\nThe Art Lab server port.\n").unwrap();
        fs::write(d.join("voice.md"), "---\nline: How to answer Jo\nkind: observation\n---\nShort plain sentences, one question.\n").unwrap();
        let set: Set = serde_json::from_value(json!({"vault_commit": "x", "k": 8, "floors": {"hit": 0.5, "mrr": 0.5, "abstain": 1.0}, "questions": [
            {"id": "a", "kind": "keyword", "ask": "art lab port", "expect": [named("ports.md")], "evidence": "8642"},
            {"id": "b", "kind": "paraphrase", "ask": "reply style for messages", "expect": ["voice.md"], "evidence": "plain sentences"},
            {"id": "n", "kind": "none", "ask": "kubernetes helm chart"}
        ]}))
        .unwrap();
        (d, set)
    }

    #[test]
    fn word_search_is_scored_by_hit_rank_and_abstention() {
        let (d, set) = tiny("score");
        let r = eval_words(&set, &d);
        assert_eq!((r.answerable, r.hits, r.first, r.unanswerable, r.abstained), (2, 1, 1, 1, 1));
        assert!((r.hit() - 0.5).abs() < 1e-9 && (r.mrr() - 0.5).abs() < 1e-9 && (r.abstain() - 1.0).abs() < 1e-9);
        assert!(r.problems.is_empty(), "{:?}", r.problems);
        assert_eq!(r.misses.len(), 1, "the paraphrase shares no word with its note");
        assert!(r.below(set.floors).is_empty());
        assert_eq!(r.below(Floors { hit: 0.9, mrr: 0.1, abstain: 0.1 }), vec!["hit 0.500 is below its floor 0.900".to_string()]);
        assert!(r.text(&set, "word search").contains("hit@8 0.500 (1/2)"));
    }

    #[test]
    fn rank_two_counts_half_and_an_answer_to_a_question_without_one_is_a_miss() {
        let (_d, set) = tiny("rank");
        let answers: BTreeMap<String, Vec<String>> =
            [("a", vec!["voice.md", "ports.md"]), ("b", vec!["voice.md"]), ("n", vec!["ports.md"])].into_iter().map(|(k, v)| (k.to_string(), v.into_iter().map(String::from).collect())).collect();
        let r = score(&set, &answers);
        assert!((r.mrr() - 0.75).abs() < 1e-9 && (r.hit() - 1.0).abs() < 1e-9 && r.abstain().abs() < 1e-9);
        assert!(r.misses[0].starts_with("n (no answer in the vault, got ports.md)"));
    }

    #[test]
    fn a_set_whose_note_lost_the_answer_is_refused() {
        let (d, mut set) = tiny("refuse");
        set.questions[0].evidence = "9000".into();
        set.questions[1].expect = vec!["gone.md".into()];
        let p = problems(&set, Some(&Index::new(d)));
        assert_eq!(p, vec!["a: 'ports.md' does not hold the evidence '9000'".to_string(), "b: 'gone.md' is not an active note in the vault".to_string()]);
    }

    #[test]
    fn a_note_can_be_named_by_the_hash_of_its_path() {
        assert_eq!(named("a/b.md"), "n:581bece63c321b7c", "the same hash the set was written with");
        assert!(is("n:581bece63c321b7c", "a/b.md") && is("a/b.md", "a/b.md") && !is("n:581bece63c321b7c", "a/c.md"));
        let (d, mut set) = tiny("hash");
        set.questions[0].ask = "no such words".into();
        let r = eval_words(&set, &d);
        assert!(r.misses.iter().any(|m| m.starts_with("a (keyword, wanted ports.md)")), "a miss names the path, not the hash: {:?}", r.misses);
    }

    #[test]
    fn find_answers_are_read_back_as_paths() {
        let out = "a/b.md  One line  [line or overview]\nc.md  Two\n2 note(s) of other projects not shown; add --all-projects to see them\n";
        assert_eq!(paths_of(out), vec!["a/b.md", "c.md"]);
        assert!(paths_of("no note matches\n").is_empty());
    }

    /// The set on the vault commit it names. tools/golden extracts that commit and sets HI_AI_GOLDEN_VAULT; tools/ci runs it.
    #[test]
    #[ignore = "needs the vault at the set's commit: run tools/golden"]
    fn golden_set_passes_on_the_pinned_vault() {
        let dir = std::env::var("HI_AI_GOLDEN_VAULT").expect("HI_AI_GOLDEN_VAULT: the vault folder at the set's commit");
        let set = repo_set();
        let r = eval_words(&set, Path::new(&dir));
        let text = r.text(&set, "word search");
        println!("{text}");
        assert!(r.problems.is_empty() && r.below(set.floors).is_empty(), "{text}{:?}", r.below(set.floors));
    }
}
