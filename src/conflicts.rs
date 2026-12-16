//! Rules that disagree (step S9): reads the rule files of the setup and lists where two places contradict each
//! other or the machine. Read only, no model, one question per conflict.

use crate::{budget, calls};
use serde::Serialize;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
    process::Command,
    time::UNIX_EPOCH,
};

#[derive(Serialize, Debug, Clone)]
pub struct Place {
    pub file: String,
    /// 0 when the place is a whole file or a unit, not a line
    pub line: usize,
    pub text: String,
    /// "YYYY-MM-DD" of the file's last change
    pub date: String,
}

#[derive(Serialize, Debug)]
pub struct Conflict {
    /// always_never, numbers, dead_name, drift or reality
    pub kind: &'static str,
    pub strength: u32,
    pub a: Place,
    pub b: Option<Place>,
    pub question: String,
}

#[derive(Serialize, Debug, Default)]
pub struct Report {
    pub files: usize,
    /// conflicts found before the table was cut
    pub total: usize,
    pub conflicts: Vec<Conflict>,
}

/// where the facts of the machine are read from; tests point these at a temp dir
pub struct Env {
    pub home: PathBuf,
    /// checkouts live below this folder
    pub src: PathBuf,
    /// folders of programs that may state a model size
    pub bins: Vec<PathBuf>,
    /// enabled units the user made, from systemd
    pub units: Vec<String>,
}

struct Line {
    file: usize,
    no: usize,
    text: String,
}

struct File {
    shown: String,
    date: String,
    secs: u64,
}

const CAP: usize = 25;
const STOP: &[&str] = &[
    "the", "and", "for", "you", "your", "his", "her", "with", "that", "this", "are", "was", "has", "have", "from", "but", "all", "any", "one", "can", "will", "out", "into", "than", "then", "when",
    "what", "how", "its", "also", "only", "each", "may", "per", "via", "too", "never", "not", "dont", "cannot", "nor", "unless", "instead", "yet", "other", "same", "new", "first", "second", "more",
    "less", "some", "every", "both",
];
const NEG: &[&str] = &["never", "no", "not", "dont", "cannot"];
// everyday verbs: two rules that only share one of these ("never show x", "should show y") are about different things
const GENERIC: &[&str] = &[
    "show", "run", "print", "name", "use", "make", "start", "open", "put", "say", "take", "give", "keep", "read", "write", "ask", "tell", "see", "look", "get", "set", "add", "let", "work", "call",
    "send", "stop", "change", "move", "check", "build", "test", "touch", "leave", "need",
];
const TIERS: &[&str] = &["opus", "sonnet", "haiku", "fable"];
const MONTHS: &[&str] = &["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];

fn words(s: &str) -> Vec<String> {
    s.replace(['\'', '\u{2019}'], "").to_lowercase().split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).map(String::from).collect()
}

/// content words, with a trailing plural s cut off so "helper" meets "helpers"
fn stems(ws: &[String]) -> BTreeSet<String> {
    ws.iter()
        .filter(|w| w.len() > 2 && !STOP.contains(&w.as_str()) && !NEG.contains(&w.as_str()) && !w.chars().all(|c| c.is_ascii_digit()))
        .map(|w| if w.len() > 3 && w.ends_with('s') && !w.ends_with("ss") { w[..w.len() - 1].to_string() } else { w.clone() })
        .collect()
}

fn forbids(ws: &[String]) -> Option<usize> {
    ws.iter().position(|w| NEG.contains(&w.as_str()))
}

/// a note that opens with a date tells what happened; it does not set a rule
fn is_dated(t: &str) -> bool {
    words(&t.chars().take(70).collect::<String>()).iter().any(|w| MONTHS.iter().any(|m| m.eq_ignore_ascii_case(w)))
}

/// "[Title](file.md) - summary": an index line that only repeats the file it links to
fn is_index(t: &str) -> bool {
    t.trim_start_matches(['-', '*', ' ']).starts_with('[') && t.contains("](")
}

fn clip(s: &str) -> String {
    let t = s.trim().trim_start_matches(['-', '*', ' ']).replace("**", "");
    if t.chars().count() > 170 {
        format!("{}…", t.chars().take(170).collect::<String>().trim_end())
    } else {
        t
    }
}

fn date_of(secs: u64) -> String {
    calls::iso(i64::try_from(secs).unwrap_or(0))[..10].to_string()
}

fn place(files: &[File], l: &Line) -> Place {
    Place { file: files[l.file].shown.clone(), line: l.no, text: clip(&l.text), date: files[l.file].date.clone() }
}

fn shown(home: &Path, p: &Path) -> String {
    p.strip_prefix(home).map_or_else(|_| p.display().to_string(), |r| format!("~/{}", r.display()))
}

/// the lines of a rule file; front matter keeps only its description, headings and code fences are skipped
fn read_lines(path: &Path, file: usize, out: &mut Vec<Line>) {
    let Ok(text) = fs::read_to_string(path) else { return };
    let (mut front, mut fence) = (text.starts_with("---"), false);
    for (i, raw) in text.lines().enumerate().take(4000) {
        let t = raw.trim();
        if i > 0 && front && t == "---" {
            front = false;
            continue;
        }
        let t = if front && i > 0 { t.strip_prefix("description:").map_or("", str::trim) } else { t };
        if t.starts_with("```") {
            fence = !fence;
        }
        if fence || front && i == 0 || t.is_empty() || t.starts_with('#') || t.starts_with("```") || t.starts_with("|--") {
            continue;
        }
        out.push(Line { file, no: i + 1, text: t.to_string() });
    }
}

fn sentences(text: &str) -> Vec<String> {
    text.replace("; ", ". ").split(". ").map(String::from).collect()
}

fn newer(files: &[File], a: &Line, b: &Line) -> String {
    let (x, y) = (&files[a.file], &files[b.file]);
    match x.secs.cmp(&y.secs) {
        std::cmp::Ordering::Equal => String::new(),
        o => {
            let (new, old) = if o.is_gt() { (x, y) } else { (y, x) };
            format!(" {} was edited later ({} against {}); that need not be the line.", new.shown, new.date, old.date)
        }
    }
}

/// a rule that forbids something against a sentence of another file that allows or orders it
fn always_never(lines: &[Line], files: &[File], out: &mut Vec<Conflict>) {
    let sents: Vec<(usize, String, Vec<String>, BTreeSet<String>)> = lines
        .iter()
        .enumerate()
        .flat_map(|(i, l)| sentences(&l.text).into_iter().map(move |s| (i, s)))
        .map(|(i, s)| {
            let ws = words(&s);
            let st = stems(&ws);
            (i, s, ws, st)
        })
        .filter(|(i, _, ws, _)| ws.len() >= 4 && !is_index(&lines[*i].text) && !is_dated(&lines[*i].text))
        .collect();
    let mut kept: BTreeMap<(usize, usize), u32> = BTreeMap::new();
    for (fi, raw, _, _) in sents.iter().filter(|s| !lines[s.0].text.starts_with('|')) {
        // a rule states its ban at the start of a clause ("Never x", "Start no x"); a story that holds a "not" somewhere does not
        for clause in raw.split([',', ':']).map(|c| words(c.split(" unless ").next().unwrap_or(c))).filter(|c| (3..=12).contains(&c.len())) {
            let Some(cue) = forbids(&clause).filter(|c| *c <= 1) else { continue };
            let fst = stems(&clause);
            let first = stems(&clause[cue + 1..clause.len().min(cue + 2)]);
            let heads: BTreeSet<String> = stems(&clause[cue + 1..]).into_iter().take(2).chain(first.iter().cloned()).filter(|h| !GENERIC.contains(&h.as_str())).collect();
            if heads.is_empty() {
                continue;
            }
            let mut best: BTreeMap<usize, (u32, usize)> = BTreeMap::new();
            for (ai, araw, aws, ast) in &sents {
                // the clause that names the thing must itself carry no ban: "no Claude usage" elsewhere in the sentence is fine
                let names_it = araw.split([',', ':']).map(words).any(|c| forbids(&c).is_none() && stems(&c).iter().any(|w| heads.contains(w)));
                let (fname, aname) = (&files[lines[*fi].file].shown, &files[lines[*ai].file].shown);
                // an index line that points at the other file only repeats it
                let repeats = lines[*ai].text.contains(fname.rsplit('/').next().unwrap_or("")) || lines[*fi].text.contains(aname.rsplit('/').next().unwrap_or(""));
                // dated notes tell what happened; they do not set rules
                let dated = is_dated(&lines[*ai].text);
                if lines[*ai].file == lines[*fi].file || !names_it || repeats || dated {
                    continue;
                }
                let shared = u32::try_from(fst.intersection(ast).count()).unwrap_or(u32::MAX);
                let allow_cue = ["allow", "allowed", "should", "must", "always", "merge", "yourself", "okay"].iter().any(|w| aws.iter().any(|x| x == w));
                let low = araw.to_lowercase();
                // a count right after the named thing: "helpers, at most 2"
                let counted = heads.iter().any(|h| low.find(h.as_str()).is_some_and(|at| low.get(at..(at + 30).min(low.len())).is_some_and(|w| w.contains("at most") || w.contains("up to"))));
                let allow = allow_cue || counted;
                if !allow {
                    continue;
                }
                let score = 20 + 8 * shared + if allow_cue { 10 } else { 0 } + if counted { 22 } else { 0 } + if cue == 0 { 6 } else { 0 } + if first.iter().any(|h| ast.contains(h)) { 24 } else { 0 };
                // one shared word alone is too weak: a real clash shares two, or puts a count on the thing ("at most 2")
                if score < 70 {
                    continue;
                }
                if best.get(&lines[*ai].file).is_none_or(|b| b.0 < score) {
                    best.insert(lines[*ai].file, (score, *ai));
                }
            }
            for (score, ai) in best.into_values() {
                let pair = (lines[*fi].file, lines[ai].file);
                if kept.get(&pair).is_some_and(|k| *k >= score) {
                    continue;
                }
                kept.insert(pair, score);
                out.retain(|c| !(c.kind == "always_never" && c.a.file == files[pair.0].shown && c.b.as_ref().is_some_and(|b| b.file == files[pair.1].shown)));
                let (f, a) = (&lines[*fi], &lines[ai]);
                out.push(Conflict {
                    kind: "always_never",
                    strength: score,
                    a: place(files, f),
                    b: Some(place(files, a)),
                    question: format!(
                        "Both are about {}: one forbids it, the other allows or orders it. Which one holds?{}",
                        heads.iter().filter(|h| sents.iter().any(|(i, _, _, st)| *i == ai && st.contains(*h))).cloned().collect::<Vec<_>>().join(", "),
                        newer(files, f, a)
                    ),
                });
            }
        }
    }
}

/// the first Capitalised word before `at` in `s` that can name a thing (not a month, not short)
fn subject(s: &str, at: usize) -> Option<&str> {
    s[..at]
        .split(|c: char| !c.is_alphanumeric())
        .rev()
        .find(|w| w.len() >= 4 && w.starts_with(char::is_uppercase) && !w.get(..3).is_some_and(|m| MONTHS.contains(&m)) && !TIERS.contains(&w.to_lowercase().as_str()))
}

/// "Name ... 27B" sizes: (family, size) pairs of a line
fn sizes(text: &str) -> Vec<(String, String)> {
    let toks: Vec<&str> = text.split(|c: char| c.is_whitespace() || "(),;:`*[]".contains(c)).filter(|t| !t.is_empty()).collect();
    toks.windows(2)
        .filter(|w| w[1].len() > 1 && w[1].ends_with(['B', 'b']) && w[1][..w[1].len() - 1].parse::<f32>().is_ok() && w[0].starts_with(char::is_uppercase))
        .map(|w| (w[0].to_lowercase(), w[1].to_uppercase()))
        .collect()
}

fn size_pieces(token: &str) -> Vec<String> {
    token.split(['-', '_']).filter(|p| p.len() > 1 && p.ends_with('B') && p[..p.len() - 1].parse::<f32>().is_ok()).map(String::from).collect()
}

/// the same name with different values: a model tier of one name, or a size a program contradicts
fn numbers(lines: &[Line], files: &[File], env: &Env, out: &mut Vec<Conflict>) {
    let mut by: BTreeMap<String, Vec<(&Line, String)>> = BTreeMap::new();
    // a dated log line tells what was true that day, not what holds now
    for l in lines.iter().filter(|l| !is_dated(&l.text)) {
        // ASCII only, so a position in `low` is the same position in the line (a full lowercase changes byte lengths)
        let low = l.text.to_ascii_lowercase();
        for t in TIERS {
            if let Some(at) = low.find(t).filter(|_| !low.contains("history")) {
                if let Some(s) = subject(&l.text, at).filter(|s| at - l.text[..at].rfind(*s).unwrap_or(0) < 100) {
                    by.entry(s.to_lowercase()).or_default().push((l, (*t).to_string()));
                }
                break;
            }
        }
    }
    for (name, v) in &by {
        let first = &v[0];
        let mut letters = name.chars();
        let shown: String = letters.next().into_iter().flat_map(char::to_uppercase).chain(letters).collect();
        if let Some((l2, t2)) = v.iter().find(|(l, t)| *t != first.1 && l.file != first.0.file) {
            out.push(Conflict {
                kind: "numbers",
                strength: 70,
                a: place(files, first.0),
                b: Some(place(files, l2)),
                question: format!("{shown} is tied to {} here and {t2} there. Which is the one in use?{}", first.1, newer(files, first.0, l2)),
            });
        }
    }
    let mut seen = BTreeSet::new();
    for l in lines {
        let Some(name) = l.text.split("**").nth(1).and_then(|b| b.split_whitespace().next()).map(|w| w.to_lowercase()).filter(|w| w.len() > 2) else { continue };
        for (fam, size) in sizes(&l.text) {
            if !seen.insert((name.clone(), size.clone())) {
                continue;
            }
            for bin in &env.bins {
                for e in fs::read_dir(bin).into_iter().flatten().flatten() {
                    let n = e.file_name().to_string_lossy().to_string();
                    let Ok(text) = fs::read_to_string(e.path()) else { continue };
                    if !n.starts_with(&name) || n.contains(".bak") || text.len() > 200_000 {
                        continue;
                    }
                    let hits: Vec<(usize, String)> = text
                        .lines()
                        .enumerate()
                        .flat_map(|(i, t)| {
                            t.split(|c: char| !(c.is_alphanumeric() || "._-".contains(c)))
                                .filter(|t| t.to_lowercase().contains(&fam))
                                .flat_map(size_pieces)
                                .map(move |p| (i + 1, p))
                                .collect::<Vec<_>>()
                        })
                        .collect();
                    let count = |z: &str| hits.iter().filter(|h| h.1 == z).count();
                    // the size the program uses most; one stray piece (a helper file for another model) does not outvote it
                    let Some((no, other)) = hits.iter().rev().max_by_key(|h| count(&h.1)).filter(|h| count(&size) * 2 < count(&h.1)) else { continue };
                    {
                        let shown_line = text.lines().nth(no - 1).unwrap_or("");
                        out.push(Conflict {
                            kind: "numbers",
                            strength: 85,
                            a: place(files, l),
                            b: Some(Place { file: shown(&env.home, &e.path()), line: *no, text: clip(shown_line), date: date_of(mtime(&e.path())) }),
                            question: format!("The rule says {fam} {size}, the program {n} uses {other}. Is the rule out of date?"),
                        });
                    }
                }
            }
        }
    }
}

fn mtime(p: &Path) -> u64 {
    fs::metadata(p).and_then(|m| m.modified()).ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs())
}

/// home paths written in the rules that do not exist here
fn dead_names(lines: &[Line], files: &[File], env: &Env, out: &mut Vec<Conflict>) {
    let mut seen = BTreeSet::new();
    for l in lines.iter().filter(|l| !is_dated(&l.text)) {
        let text = l.text.as_str();
        let low = text.to_lowercase();
        if ["no longer exist", "does not exist", "was deleted", "is deleted", "was removed", "outdated"].iter().any(|g| low.contains(g)) {
            continue;
        }
        for (at, _) in text.match_indices("~/").chain(text.match_indices("/home/")) {
            if at > 0 && !text[..at].ends_with([' ', '`', '(', '"', '=', '*', '\'']) {
                continue;
            }
            let end = text[at..].find(|c: char| c.is_whitespace() || "`\"'<>)],;*|".contains(c)).map_or(text.len(), |e| at + e);
            let mut p = text[at..end].trim_end_matches(['.', ':', '/']);
            if let Some((head, tail)) = p.rsplit_once(':') {
                if tail.chars().all(|c| c.is_ascii_digit()) {
                    p = head;
                }
            }
            // run-time caches come and go; NN or XX in a name marks a pattern ("Reel_NN_RO.mp4"), not a file
            let pattern = p.split(|c: char| !c.is_ascii_alphanumeric()).any(|t| matches!(t, "NN" | "XX" | "NNN" | "N" | "X"));
            let cache = p.starts_with("~/.cache/") || p.starts_with("/tmp/") || p.contains("/.cache/");
            if pattern || cache || p.contains(['{', '$', '?', '<', '*']) || p.contains("...") || p.matches('/').count() < 2 || !seen.insert(p.to_string()) {
                continue;
            }
            let real = p.strip_prefix("~/").map_or_else(|| PathBuf::from(p), |r| env.home.join(r));
            // a path with spaces ("~/Desktop/my file.md") ends later than the first blank
            let spaced = text[end..]
                .split_whitespace()
                .take(8)
                .scan(p.to_string(), |acc, w| {
                    acc.push(' ');
                    acc.push_str(w.trim_end_matches(['.', ',', '`']));
                    Some(acc.clone())
                })
                .any(|c| {
                    let c = c.strip_prefix("~/").map_or_else(|| PathBuf::from(&c), |r| env.home.join(r));
                    // "~/Music/My AI Voice Journey/8 Blind test" names a folder that exists even when the words after it are prose
                    c.exists() || c.to_string_lossy().contains(' ') && c.parent().is_some_and(|d| d.to_string_lossy().contains(' ') && d.exists())
                });
            // "latest.png" and the like are written at run time, and an all capitals name ("OFF", "STOP") is a switch
            // that exists only while it is set; the folder is what the rule needs
            let name = real.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
            let switch = name.len() >= 2 && name.chars().all(|c| c.is_ascii_uppercase());
            let runtime = (name.starts_with("latest.") || switch) && real.parent().is_some_and(Path::exists);
            // "~/Documents/Usage review/<date>.md": a path with a blank that goes on into a placeholder is a pattern
            let spaced = spaced || text[end..].split_whitespace().next().is_some_and(|w| w.contains(['<', '{', '*']));
            if !real.exists() && !spaced && !runtime {
                out.push(Conflict {
                    kind: "dead_name",
                    strength: 30,
                    a: place(files, l),
                    b: None,
                    question: format!("{p} does not exist on this machine. Does it live on another machine, or is the rule out of date?"),
                });
            }
        }
    }
}

/// near copies across files that differ in a detail
fn drift(lines: &[Line], files: &[File], out: &mut Vec<Conflict>) {
    let sets: Vec<(usize, BTreeSet<String>)> = lines.iter().enumerate().filter(|(_, l)| !is_index(&l.text)).map(|(i, l)| (i, stems(&words(&l.text)))).filter(|(_, s)| s.len() >= 6).collect();
    for (x, (i, a)) in sets.iter().enumerate() {
        for (j, b) in sets[x + 1..].iter() {
            if lines[*i].file == lines[*j].file || a.len().abs_diff(b.len()) > 3 {
                continue;
            }
            let both = a.intersection(b).count();
            let all = a.len() + b.len() - both;
            let diff = all - both;
            if diff == 0 || diff > 4 || both * 100 < all * 70 || local_addition(&lines[*i].text, &lines[*j].text) {
                continue;
            }
            out.push(Conflict {
                kind: "drift",
                strength: u32::try_from(20 + both * 40 / all).unwrap_or(u32::MAX),
                a: place(files, &lines[*i]),
                b: Some(place(files, &lines[*j])),
                question: format!(
                    "These two lines say nearly the same but differ in {}. Which wording is right?{}",
                    a.symmetric_difference(b).take(3).cloned().collect::<Vec<_>>().join(", "),
                    newer(files, &lines[*i], &lines[*j])
                ),
            });
        }
    }
}

/// "... map live in the skill X. Engine rules live in AGENTS.md in this profile.": one file repeats the shared line
/// and adds a sentence about itself; that is scope, not two wordings of one rule
fn local_addition(a: &str, b: &str) -> bool {
    let (a, b) = (a.trim(), b.trim());
    let (short, long) = if a.len() <= b.len() { (a, b) } else { (b, a) };
    long.starts_with(short)
        && long.get(short.len()..).is_some_and(|extra| ["this profile", "this machine", "this computer", "this repo", "this folder"].iter().any(|w| extra.to_lowercase().contains(w)))
}

/// checkouts below `src`: folders with a .git, shallow, skipping the big mirror and build folders
pub(crate) fn checkouts(dir: &Path, depth: usize, out: &mut Vec<PathBuf>) {
    if dir.join(".git").exists() {
        out.push(dir.to_path_buf());
        return;
    }
    if depth == 0 {
        return;
    }
    for e in fs::read_dir(dir).into_iter().flatten().flatten() {
        let n = e.file_name().to_string_lossy().to_string();
        if e.path().is_dir() && !n.starts_with('.') && !["atlas", "target", "node_modules"].contains(&n.as_str()) {
            checkouts(&e.path(), depth - 1, out);
        }
    }
}

/// a rule against what the machine holds: a file forbidden inside repos, or services forbidden at boot
fn reality(lines: &[Line], files: &[File], env: &Env, out: &mut Vec<Conflict>) {
    let mut repos = vec![];
    let mut done = false;
    for l in lines {
        for s in sentences(&l.text) {
            let ws = words(&s);
            let Some(cue) = forbids(&ws).filter(|c| *c <= 1) else { continue };
            let st = stems(&ws[cue..]);
            if st.contains("repo") {
                let names: Vec<String> = s
                    .split(|c: char| c.is_whitespace() || "(),;`*".contains(c))
                    .filter(|t| t.len() > 2 && (t.ends_with(".md") || t.ends_with('/') || t.starts_with('.')))
                    .map(|t| t.trim_end_matches('/').to_string())
                    .collect();
                if !done {
                    checkouts(&env.src, 3, &mut repos);
                    repos.sort();
                    done = true;
                }
                for n in names {
                    let held: Vec<String> = repos.iter().filter(|r| r.join(&n).exists()).map(|r| shown(&env.home, r)).collect();
                    if let Some(first) = held.first() {
                        out.push(Conflict {
                            kind: "reality",
                            strength: 90,
                            a: place(files, l),
                            b: Some(Place {
                                file: format!("{first}/{n}"),
                                line: 0,
                                text: format!("{n} is in {} of {} checkouts: {}", held.len(), repos.len(), held.iter().take(4).cloned().collect::<Vec<_>>().join(", ")),
                                date: date_of(mtime(&env.home.join(first.trim_start_matches("~/")).join(&n))),
                            }),
                            question: format!("The rule forbids {n} inside repos, but {} checkout(s) hold one. Is the rule meant only for some repos, or must it go?", held.len()),
                        });
                    }
                }
            }
            let low = l.text.to_lowercase();
            let unnamed: Vec<&String> = env.units.iter().filter(|u| !low.contains(u.trim_end_matches(".service").trim_end_matches(".timer"))).collect();
            if st.contains("boot") && (st.contains("service") || st.contains("timer") || st.contains("unit")) && !unnamed.is_empty() {
                out.push(Conflict {
                    kind: "reality",
                    strength: 95,
                    a: place(files, l),
                    b: Some(Place {
                        file: "systemd, enabled units made by the user".into(),
                        line: 0,
                        text: format!("{} enabled: {}", unnamed.len(), unnamed.iter().take(5).map(|u| u.as_str()).collect::<Vec<_>>().join(", ")),
                        date: String::new(),
                    }),
                    question: "The rule forbids things that start at boot, and these are enabled but not named in it. Add them to the rule as allowed, or should they go?".into(),
                });
            }
        }
    }
}

/// enabled system and user units whose file the user wrote (under /etc/systemd or ~/.config/systemd)
fn user_units(home: &Path) -> Vec<String> {
    let mut found = vec![];
    for user in [false, true] {
        let run = |args: &[&str]| -> String {
            let mut c = Command::new("systemctl");
            if user {
                c.arg("--user");
            }
            c.args(args).output().map(|o| String::from_utf8_lossy(&o.stdout).to_string()).unwrap_or_default()
        };
        let names: Vec<String> = run(&["list-unit-files", "--state=enabled", "--no-legend", "--no-pager"])
            .lines()
            .filter_map(|l| l.split_whitespace().next())
            .filter(|n| n.ends_with(".service") || n.ends_with(".timer"))
            .map(String::from)
            .collect();
        if names.is_empty() {
            continue;
        }
        let mut args = vec!["show", "-p", "Id", "-p", "FragmentPath", "--no-pager"];
        args.extend(names.iter().map(String::as_str));
        let (mine, etc) = (home.join(".config/systemd"), Path::new("/etc/systemd"));
        for block in run(&args).split("\n\n") {
            let get = |k: &str| block.lines().find_map(|l| l.strip_prefix(k)).unwrap_or("").to_string();
            let (id, path) = (get("Id="), PathBuf::from(get("FragmentPath=")));
            // an enabled unit linked from /etc but written elsewhere (a package) is not the user's
            if !id.is_empty() && (path.starts_with(&mine) || path.starts_with(etc) && !path.is_symlink()) {
                found.push(id);
            }
        }
    }
    found.sort();
    found.dedup();
    found
}

pub fn scan(home: &Path, project: &Path, hermes: Option<&Path>, env: &Env) -> Report {
    let mut paths = vec![home.join("CLAUDE.md"), home.join("projects").join(budget::slug(project)).join("memory/MEMORY.md")];
    let mut mem: Vec<PathBuf> =
        fs::read_dir(home.join("projects").join(budget::slug(project)).join("memory")).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "md")).collect();
    mem.sort();
    paths.extend(mem);
    paths.extend([project.join("CLAUDE.md"), project.join(".claude/CLAUDE.md")]);
    if let Some(h) = hermes {
        paths.push(h.join("SOUL.md"));
        let mut profiles: Vec<PathBuf> = fs::read_dir(h.join("profiles")).into_iter().flatten().flatten().map(|e| e.path().join("SOUL.md")).collect();
        profiles.sort();
        paths.extend(profiles);
    }
    let mut seen = BTreeSet::new();
    paths.retain(|p| seen.insert(fs::canonicalize(p).unwrap_or_else(|_| p.clone())));
    let (mut files, mut lines) = (vec![], vec![]);
    for p in paths.iter().filter(|p| p.is_file()) {
        let secs = mtime(p);
        read_lines(p, files.len(), &mut lines);
        files.push(File { shown: shown(&env.home, p), date: date_of(secs), secs });
    }
    let mut all = vec![];
    always_never(&lines, &files, &mut all);
    numbers(&lines, &files, env, &mut all);
    dead_names(&lines, &files, env, &mut all);
    drift(&lines, &files, &mut all);
    reality(&lines, &files, env, &mut all);
    all.sort_by(|a, b| b.strength.cmp(&a.strength).then_with(|| (a.a.file.as_str(), a.a.line).cmp(&(b.a.file.as_str(), b.a.line))));
    // one row per place, strongest first, so one noisy line cannot fill the table
    let mut used = BTreeSet::new();
    all.retain(|c| {
        c.kind != "always_never" || {
            let k = |p: &Place| (p.file.clone(), p.line);
            let (ka, kb) = (k(&c.a), c.b.as_ref().map(k).unwrap_or_default());
            !used.contains(&ka) && !used.contains(&kb) && used.insert(ka) && used.insert(kb)
        }
    });
    let total = all.len();
    // each kind may fill only part of the table, so one noisy detector cannot hide the others
    let mut per: BTreeMap<&str, usize> = BTreeMap::new();
    all.retain(|c| {
        let n = per.entry(c.kind).or_default();
        *n += 1;
        *n <= match c.kind {
            "always_never" => 8,
            "drift" => 4,
            "reality" => 4,
            _ => 5,
        }
    });
    all.truncate(CAP);
    Report { files: files.len(), total, conflicts: all }
}

pub fn scan_default() -> Report {
    let home = budget::home_dir();
    let project = crate::projects::folder();
    let env = Env { src: home.join("src"), bins: vec![PathBuf::from("/usr/local/sbin"), PathBuf::from("/usr/local/bin"), home.join(".local/bin")], units: user_units(&home), home: home.clone() };
    scan(&budget::claude_home(), &project, Some(&home.join(".hermes")), &env)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_conflict_of_each_kind_is_found_once() {
        let root = std::env::temp_dir().join(format!("hiai-conflicts-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let (claude, bin) = (root.join("claude"), root.join("bin"));
        let proj = root.join("proj");
        let mem = claude.join("projects").join(budget::slug(&proj)).join("memory");
        fs::create_dir_all(&mem).unwrap();
        fs::create_dir_all(&bin).unwrap();
        fs::create_dir_all(root.join("src/web/.git")).unwrap();
        fs::write(root.join("src/web/NOTES.md"), "x").unwrap();
        fs::write(bin.join("forge-run"), "MODEL=Mistral-70B-q4.gguf\n").unwrap();
        fs::create_dir_all(&proj).unwrap();
        fs::write(
            claude.join("CLAUDE.md"),
            "# Rules\n\
             - Never deploy the gadget on Fridays without approval.\n\
             - No NOTES.md inside repos.\n\
             - **Forge** (local Mistral 8B): the box answers on port 9.\n\
             - Keep the backup under /home/ada/vault/backups and check it weekly.\n\
             - Start the lantern service and the harbor cache with the quarterly checklist, then write the report in the shared folder today.\n",
        )
        .unwrap();
        fs::write(
            mem.join("deploy.md"),
            "---\nname: deploy\n---\n\
             - You must deploy the gadget on Fridays, the team signs off afterwards.\n\
             - Start the lantern service and the harbor cache with the annual checklist, then write the report in the shared folder today.\n",
        )
        .unwrap();
        let env = Env { home: root.clone(), src: root.join("src"), bins: vec![bin], units: vec![] };
        let r = scan(&claude, &proj, None, &env);
        fs::remove_dir_all(&root).unwrap();
        let n = |k: &str| r.conflicts.iter().filter(|c| c.kind == k).count();
        let dump = format!("{:#?}", r.conflicts);
        assert_eq!((n("always_never"), n("numbers"), n("dead_name"), n("drift"), n("reality")), (1, 1, 1, 1, 1), "{dump}");
    }

    #[test]
    fn letters_outside_ascii_never_panic_the_tier_scan() {
        let files: Vec<File> = (1..3).map(|secs| File { shown: format!("{secs}.md"), date: String::new(), secs }).collect();
        let line = |file, text: &str| Line { file, no: 1, text: text.into() };
        // Ă and ă take two bytes, so byte 3 falls inside a letter; İ grows by a byte when lowercased
        let lines = [line(0, "- Ăăxx uses opus"), line(0, "- İİİİİ Zeta opus"), line(0, "- Ștefan uses opus"), line(1, "- Ștefan uses sonnet")];
        let env = Env { home: PathBuf::new(), src: PathBuf::new(), bins: vec![], units: vec![] };
        let mut out = vec![];
        numbers(&lines, &files, &env, &mut out);
        let questions: Vec<&str> = out.iter().map(|c| c.question.as_str()).collect();
        assert!(questions.iter().any(|q| q.starts_with("Ștefan is tied to opus here and sonnet there")), "{questions:#?}");
    }

    #[test]
    fn named_units_gone_paths_spaced_folders_and_determiners_are_no_conflict() {
        let root = std::env::temp_dir().join(format!("hiai-conflicts2-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let (claude, proj) = (root.join("claude"), root.join("proj"));
        let mem = claude.join("projects").join(budget::slug(&proj)).join("memory");
        fs::create_dir_all(&mem).unwrap();
        fs::create_dir_all(root.join("Music/My Songs")).unwrap();
        fs::create_dir_all(&proj).unwrap();
        fs::write(
            claude.join("CLAUDE.md"),
            "# Rules\n\
             - No services or timers that start at boot. There on purpose: lamp-guard.\n\
             - `~/old/plan.md` no longer exists.\n\
             - Songs wait in ~/Music/My Songs/8 Nov takes for the reel.\n\
             - Helpers: no other opus, sonnet only.\n\
             - Reels land in ~/Desktop/Finished/Reel_NN_RO.mp4 and the cache in ~/.cache/tool/state.json.\n\
             - Logging stops while ~/Music/My Songs/OFF is there; reviews go to ~/Documents/Usage review/<date>.md.\n",
        )
        .unwrap();
        fs::write(
            mem.join("sync.md"),
            "---\nname: sync\n---\n- Bring the other machines up to date after every change to the rules.\n\
            - House rules and the machine map live in the skill lab-house-map.\n",
        )
        .unwrap();
        fs::write(mem.join("engine.md"), "---\nname: engine\n---\n- House rules and the machine map live in the skill lab-house-map. Engine rules live in AGENTS.md in this profile.\n").unwrap();
        let mut env = Env { home: root.clone(), src: root.join("src"), bins: vec![], units: vec!["lamp-guard.service".into()] };
        let quiet = scan(&claude, &proj, None, &env);
        env.units.push("stray.timer".into());
        let loud = scan(&claude, &proj, None, &env);
        fs::remove_dir_all(&root).unwrap();
        assert!(quiet.conflicts.is_empty(), "{:#?}", quiet.conflicts);
        let units: Vec<_> = loud.conflicts.iter().filter(|c| c.kind == "reality").collect();
        assert_eq!(units.len(), 1);
        assert!(units[0].b.as_ref().unwrap().text.contains("stray.timer") && !units[0].b.as_ref().unwrap().text.contains("lamp-guard"));
    }
}
