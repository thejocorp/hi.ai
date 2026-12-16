//! Agent verification (S116): the one answer to "is this program installed". One shape for GET /agents/verify.json;
//! the checks list, the harness picker, voice and agents.json all read it.
//! A program counts as installed only when it was found, resolved to its real file, ran its version flag with no
//! input, a clean environment, its own process group and a 10 second limit, exited 0, and printed its identity and a version.
//! A request chooses names, never a path or an argument, and the two routes refuse a name hi.ai does not know (400,
//! nothing started). A program with a catalog entry is started with the catalog's own arguments; one without an entry
//! (a person's own agent) only with `--version`, and it can never prove what it is.

use crate::{
    offers::{Offers, Recognise},
    setup,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    ffi::{OsStr, OsString},
    io::Read,
    path::PathBuf,
    process::{Command, Stdio},
    sync::{Mutex, OnceLock},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Verified {
    /// when the newest result in the list was taken (RFC 3339, UTC); results are cached per real path, size and change time
    pub checked: String,
    /// one entry per program asked about, in the order asked
    pub programs: Vec<Program>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Program {
    /// the command name: the catalog's bin for agents, git, gh, hex and the like for tools
    pub bin: String,
    pub state: State,
    /// where it was found, with ~ for the home folder
    pub path: Option<String>,
    /// the file the path resolves to, with ~ for the home folder
    pub real_path: Option<String>,
    pub version: Option<String>,
    /// true: the output held a name from the catalog. false: it ran and did not. null: nothing could prove a name (no catalog
    /// entry, or a program that prints only its version) or it did not run
    pub identity: Option<bool>,
    /// how long the version run took
    pub ms: Option<u64>,
    /// why it is broken, in plain words: the exit code, "printed nothing", "not Aider: printed ...", "no answer in 10 s"
    pub error: Option<String>,
}

/// Installed vX, Found but not working, Not installed
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    Installed,
    Broken,
    Missing,
}

/// the hard limit for one version run; the whole process group is killed after it
/// 10 s: a cold start of a real agent took 3.8 s in the captures, and a page waits for it only once (the cache keeps the answer)
#[cfg(not(test))]
pub const LIMIT: Duration = Duration::from_secs(10);
/// tests do not wait ten seconds
#[cfg(test)]
pub const LIMIT: Duration = Duration::from_secs(1);
/// a run that did not answer is asked again only after this long (or at once by POST), so a hung shim is not started on every page load
const RETRY_AFTER: Duration = Duration::from_secs(60);
/// most bytes of a program's output that are kept
const OUT_CAP: u64 = 16 * 1024;
/// at most this many names in one request
const MAX_BINS: usize = 64;
/// at most this many programs are started at the same moment: cold starts all at once ran 2.5 to 4 times slower, close to the limit
const AT_ONCE: usize = 4;

/// The environment a version run gets, and nothing else: where to look (PATH, so a script that starts with
/// `#!/usr/bin/env node` finds its interpreter), the home folder (programs find their own install there), a plain
/// locale and no colour. Never a key, a token or a variable of this process. Windows adds what its programs need to start.
pub const ENV_NAMES: &[&str] = &["PATH", "HOME", "LANG", "TERM", "NO_COLOR", "USERPROFILE", "SystemRoot", "PATHEXT", "ComSpec", "APPDATA", "LOCALAPPDATA", "TEMP", "TMP"];

/// what one version run did
#[derive(Debug, Clone)]
struct Ran {
    /// None: it did not start, ran past the limit or was stopped by a signal
    code: Option<i32>,
    out: String,
    ms: u64,
    /// why there is no code: "no answer in 10 s", "could not start (...)", or empty
    note: String,
    at: Instant,
}

type Key = (String, PathBuf, u64, Option<SystemTime>, Vec<String>);

fn cache() -> &'static Mutex<HashMap<Key, Ran>> {
    static CACHE: OnceLock<Mutex<HashMap<Key, Ran>>> = OnceLock::new();
    CACHE.get_or_init(Default::default)
}

#[cfg(test)]
thread_local! {
    /// a test sets the catalog this thread reads, so no test depends on the shipped one
    pub(crate) static TEST_OFFERS: std::cell::RefCell<Option<Offers>> = const { std::cell::RefCell::new(None) };
}

/// the catalog sections this build knows
pub fn offers() -> Offers {
    #[cfg(test)]
    if let Some(o) = TEST_OFFERS.with(|t| t.borrow().clone()) {
        return o;
    }
    #[cfg(test)]
    return test_offers(&[]);
    #[cfg(not(test))]
    serde_json::from_value(crate::local::catalog()).unwrap_or_default()
}

/// a catalog for tests: every program the app checks, each known by its own name and `--version`; `extra` adds more
#[cfg(test)]
pub(crate) fn test_offers(extra: &[&str]) -> Offers {
    let recognise = |b: &str| Recognise { identity: vec![b.to_string()], version_args: vec!["--version".into()], version_after: None };
    let tools = ["git", "gh", "glab", "gt", "fj", "hex", "codebase-memory-mcp", "chromium", "chromium-browser", "google-chrome", "google-chrome-stable"];
    let bins: Vec<String> = crate::catalog::all().iter().map(|c| c.bin).chain(tools).chain(extra.iter().copied()).map(String::from).collect();
    let harness = |b: &String| crate::offers::Harness { bin: b.clone(), endpoints: None, recognise: recognise(b), source_url: String::new(), checked: String::new() };
    Offers { harnesses: bins.iter().map(harness).collect(), ..Default::default() }
}

/// a test program: it answers `--version` like a real one and otherwise runs `body` (a shell script starting with #!/bin/sh)
#[cfg(test)]
pub(crate) fn versioned(name: &str, body: &str) -> String {
    body.replacen("#!/bin/sh\n", &format!("#!/bin/sh\n[ \"$1\" = --version ] && echo '{name} 1.0.0' && exit 0\n"), 1)
}

/// printable, one line, short: a program's words reach a page
fn plain(s: &str, max: usize) -> String {
    let line = s.lines().map(|l| l.chars().filter(|c| !c.is_control()).collect::<String>()).map(|l| l.trim().to_string()).find(|l| !l.is_empty()).unwrap_or_default();
    if line.chars().count() > max {
        format!("{}...", line.chars().take(max).collect::<String>())
    } else {
        line
    }
}

fn cap(pipe: Option<impl Read + Send + 'static>) -> std::thread::JoinHandle<Vec<u8>> {
    std::thread::spawn(move || {
        let mut kept = Vec::new();
        if let Some(mut p) = pipe {
            let _ = (&mut p).take(OUT_CAP).read_to_end(&mut kept);
            // the rest is read and dropped, so a chatty program never blocks on a full pipe
            let _ = std::io::copy(&mut p, &mut std::io::sink());
        }
        kept
    })
}

/// start `exe` once with `args`: no shell, no input, the allow-listed environment, its own process group
fn run(exe: &std::path::Path, args: &[String], path: &OsStr) -> Ran {
    let start = Instant::now();
    let done = |code: Option<i32>, out: String, note: String| Ran { code, out, ms: u64::try_from(start.elapsed().as_millis()).unwrap_or(u64::MAX), note, at: Instant::now() };
    let mut cmd = Command::new(exe);
    cmd.args(args).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).env_clear().env("PATH", path).env("LANG", "C").env("TERM", "dumb").env("NO_COLOR", "1");
    for name in ENV_NAMES.iter().filter(|n| !["PATH", "LANG", "TERM", "NO_COLOR"].contains(n)) {
        if let Some(v) = std::env::var_os(name) {
            cmd.env(name, v);
        }
    }
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut cmd, 0);
    // shortcut: Windows gets a new process group and no console window; its tree is ended by taskkill /T (term.rs), which kills a child that started itself elsewhere only if it is a descendant
    #[cfg(windows)]
    std::os::windows::process::CommandExt::creation_flags(&mut cmd, 0x0800_0200);
    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => return done(None, String::new(), format!("could not start ({})", plain(&e.to_string(), 60))),
    };
    let pid = child.id();
    let (out, err) = (cap(child.stdout.take()), cap(child.stderr.take()));
    let mut status = None;
    while start.elapsed() < LIMIT {
        match child.try_wait() {
            Ok(Some(s)) => {
                status = Some(s);
                break;
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(10)),
            Err(_) => break,
        }
    }
    // after the answer or the limit, whatever is left in the group goes: the child's own children included
    crate::term::kill_leftovers(pid);
    let timed_out = status.is_none();
    if timed_out {
        let _ = child.kill();
    }
    let _ = child.wait();
    // a program that moved out of the group could keep a pipe open, so the readers get a moment, not forever
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send((out.join().unwrap_or_default(), err.join().unwrap_or_default()));
    });
    let (o, e) = rx.recv_timeout(Duration::from_millis(500)).unwrap_or_default();
    let text = |b: Vec<u8>| String::from_utf8_lossy(&b).into_owned();
    // a program that prints its version on standard error (some do) is read from there when standard output is empty
    let out = if o.iter().all(u8::is_ascii_whitespace) { text(e) } else { text(o) };
    done(status.and_then(|s| s.code()), out, if timed_out { format!("no answer in {} s", LIMIT.as_secs()) } else { String::new() })
}

/// (installed, identity, version, error). `known` is false for a program the catalog has no entry for: then a dotted
/// version in its output is all there is to check, and identity stays null
fn judge(bin: &str, recognise: &Recognise, known: bool, ran: &Ran) -> (bool, Option<bool>, Option<String>, Option<String>) {
    if !ran.note.is_empty() {
        return (false, None, None, Some(ran.note.clone()));
    }
    match ran.code {
        None => return (false, None, None, Some("stopped by a signal".into())),
        Some(c) if c != 0 => return (false, None, None, Some(format!("exit code {c}"))),
        _ => {}
    }
    if ran.out.trim().is_empty() {
        return (false, None, None, Some("printed nothing".into()));
    }
    let (matched, version) = recognise.read(&ran.out);
    let said = format!("printed \"{}\"", plain(&ran.out, 60));
    let Some(v) = version else {
        return (false, Some(false), None, Some(if known && !matched { format!("not {bin}: {said}") } else { format!("printed no version number: {said}") }));
    };
    // an unknown program has nothing to match; a known one with no identity word passes the first-line rule (read) and proves no name
    let identity = match (known, recognise.identity.is_empty()) {
        (false, _) => None,
        (true, true) if matched => None,
        (true, false) if matched => Some(true),
        _ => return (false, Some(false), None, Some(format!("not {bin}: {said}"))),
    };
    (true, identity, Some(plain(&v, 40)), None)
}

fn missing(bin: &str, why: Option<&str>) -> Program {
    Program { bin: plain(bin, 60), state: State::Missing, path: None, real_path: None, version: None, identity: None, ms: None, error: why.map(String::from) }
}

/// a request's name is a plain program name: never a path, never something a shell would read
fn plain_name(bin: &str) -> bool {
    !bin.is_empty() && bin.len() <= 60 && bin.chars().all(|c| c.is_ascii_alphanumeric() || "-_.+".contains(c))
}

fn unknown_program() -> Recognise {
    Recognise { identity: vec![], version_args: vec!["--version".into()], version_after: None }
}

fn cache_key(bin: &str, real: &std::path::Path, version_args: &[String]) -> Key {
    let meta = std::fs::metadata(real).ok();
    (bin.to_string(), real.to_path_buf(), meta.as_ref().map_or(0, |m| m.len()), meta.and_then(|m| m.modified().ok()), version_args.to_vec())
}

/// `installed` from the cache only: a program whose check has not run yet counts as not installed, so a page never waits
pub fn checked_installed(bin: &str, path: &OsStr) -> bool {
    if !plain_name(bin) {
        return false;
    }
    let o = offers();
    let known = o.recognise(bin);
    let unknown = unknown_program();
    let recognise = known.unwrap_or(&unknown);
    let Some(found) = setup::on_path(bin, path) else { return false };
    let real = std::fs::canonicalize(&found).unwrap_or_else(|_| found.clone());
    let key = cache_key(bin, &real, &recognise.version_args);
    let Some(ran) = cache().lock().unwrap().get(&key).cloned() else { return false };
    judge(bin, recognise, known.is_some(), &ran).0
}

/// One program: found on `path`, resolved, run (or the cached run of the same file), judged. `fresh` runs it again.
/// `locate` is what is looked up on `path`: the bin itself, or (only from the app's own code, never a request) the
/// program a person named in an environment variable such as HI_AI_VOICE.
fn program(bin: &str, locate: &str, recognise: Option<&Recognise>, path: &OsStr, fresh: bool) -> (Program, Option<Instant>) {
    if !plain_name(bin) {
        return (missing(bin, Some("not a program name")), None);
    }
    // a program with no catalog entry is started with --version under the same rules, and can only be installed with identity null
    let unknown = unknown_program();
    let known = recognise.is_some();
    let recognise = recognise.unwrap_or(&unknown);
    let Some(found) = setup::on_path(locate, path) else { return (missing(bin, None), None) };
    let real = std::fs::canonicalize(&found).unwrap_or_else(|_| found.clone());
    // shortcut: a shim whose target (a script it starts) changes while the shim file stays the same keeps its answer until the next POST or 60 s of silence is not enough here; upgrade when installs report their own refresh
    let key = cache_key(bin, &real, &recognise.version_args);
    let cached = if fresh { None } else { cache().lock().unwrap().get(&key).filter(|r| r.note.is_empty() || r.at.elapsed() < RETRY_AFTER).cloned() };
    let ran = cached.unwrap_or_else(|| {
        // the link itself is started, not its target: a shim (mise, asdf) is one program that acts by the name it was called by
        let r = run(&found, &recognise.version_args, path);
        cache().lock().unwrap().insert(key, r.clone());
        r
    });
    let (ok, identity, version, error) = judge(bin, recognise, known, &ran);
    let p = Program {
        bin: bin.to_string(),
        state: if ok { State::Installed } else { State::Broken },
        path: Some(setup::tilde(&found)),
        real_path: Some(setup::tilde(&real)),
        version,
        identity,
        ms: Some(ran.ms),
        error,
    };
    (p, Some(ran.at))
}

/// the programs asked about, four at a time, in the order asked
pub fn check(offers: &Offers, bins: &[String], path: &OsStr, fresh: bool) -> Verified {
    let mut seen = Vec::<&String>::new();
    for b in bins.iter().take(MAX_BINS) {
        if !seen.contains(&b) {
            seen.push(b);
        }
    }
    let group = |group: &[&String]| -> Vec<(Program, Option<Instant>)> {
        std::thread::scope(|s| {
            let jobs: Vec<_> = group.iter().map(|b| s.spawn(|| program(b, b, offers.recognise(b), path, fresh))).collect();
            jobs.into_iter().zip(group).map(|(j, b)| j.join().unwrap_or_else(|_| (missing(b, Some("the check failed")), None))).collect()
        })
    };
    let results: Vec<(Program, Option<Instant>)> = seen.chunks(AT_ONCE).flat_map(group).collect();
    let newest = results.iter().filter_map(|(_, at)| *at).max();
    let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(0));
    let age = newest.map_or(0, |t| i64::try_from(t.elapsed().as_secs()).unwrap_or(i64::MAX));
    Verified { checked: format!("{}Z", crate::calls::iso(now - age)), programs: results.into_iter().map(|(p, _)| p).collect() }
}

/// checks every catalog program once in the background of a server start, so the first page finds the answers ready
pub fn warm() {
    let o = offers();
    check(&o, &default_bins(&o), &std::env::var_os("PATH").unwrap_or_default(), false);
}

/// every catalog agent, then git
pub fn default_bins(offers: &Offers) -> Vec<String> {
    offers.harnesses.iter().map(|h| h.bin.clone()).chain(["git".to_string()]).collect()
}

/// the one question the other modules ask: is this catalog program installed here, by the same answer the pages get
pub fn installed(bin: &str, path: &OsStr) -> bool {
    state(bin, path).is_some_and(|p| p.state == State::Installed)
}

/// the cached answer for one program, by the catalog entry when there is one
pub fn state(bin: &str, path: &OsStr) -> Option<Program> {
    state_at(bin, bin, path)
}

/// the same, for a program a person pointed an environment variable at (HI_AI_VOICE, HI_AI_CODE_GRAPH): `locate` is
/// its name or path, `bin` the catalog entry that says how to recognise it
pub fn state_at(bin: &str, locate: &str, path: &OsStr) -> Option<Program> {
    let o = offers();
    Some(program(bin, locate, o.recognise(bin), path, false).0)
}

/// a command a person wrote into agents.json: it verifies like any program (a name outside the catalog counts with
/// identity null); a path with a folder in it only has to exist
pub fn available(command: &str, path: &OsStr) -> bool {
    // a command with a folder in it is a person's own file, not a program name
    if command.contains(['/', '\\']) {
        return setup::on_path(command, path).is_some();
    }
    installed(command, path)
}

#[derive(Deserialize, Default)]
pub struct Bins {
    bins: Option<Vec<String>>,
}

fn wanted(list: Option<Vec<String>>, offers: &Offers) -> Vec<String> {
    list.filter(|l| !l.is_empty()).unwrap_or_else(|| default_bins(offers))
}

/// the names the routes may start: the catalog, the app's agent table, the checks list, and the commands saved for the
/// person's own agents. Anything else is never started by a request (the Rust API below keeps checking unknown programs).
fn known_names(offers: &Offers, cfg: &crate::agent::Config) -> std::collections::HashSet<String> {
    let saved = cfg.agents.iter().flat_map(|a| a.command.first().into_iter().chain(a.interactive.iter().flat_map(|c| c.first()))).cloned();
    let own = offers.harnesses.iter().map(|h| h.bin.clone()).chain(offers.tools.iter().map(|t| t.bin.clone()));
    own.chain(crate::catalog::all().iter().map(|c| c.bin.to_string())).chain(setup::tool_bins().map(String::from)).chain(saved).collect()
}

async fn answer(bins: Option<Vec<String>>, fresh: bool, config: PathBuf) -> axum::response::Response {
    answer_in(std::env::var_os("PATH").unwrap_or_default(), bins, fresh, config).await
}

async fn answer_in(path: OsString, bins: Option<Vec<String>>, fresh: bool, config: PathBuf) -> axum::response::Response {
    use axum::response::IntoResponse;
    let v = tokio::task::spawn_blocking(move || {
        let o = offers();
        let known = known_names(&o, &crate::agent::Config::load(&config).unwrap_or_default());
        let strange: Vec<String> = bins.iter().flatten().filter(|b| !known.contains(*b)).cloned().collect();
        if !strange.is_empty() {
            return Err(strange);
        }
        Ok(check(&o, &wanted(bins, &o), &path, fresh))
    })
    .await;
    match v {
        Ok(Ok(v)) => axum::Json(v).into_response(),
        Ok(Err(names)) => {
            let list = names.iter().map(|n| plain(n, 60)).collect::<Vec<_>>();
            (axum::http::StatusCode::BAD_REQUEST, axum::Json(serde_json::json!({"error": format!("hi.ai does not check these names: {}.", list.join(", ")), "names": list}))).into_response()
        }
        Err(_) => (axum::http::StatusCode::INTERNAL_SERVER_ERROR, axum::Json(serde_json::json!({"error": "The check did not finish."}))).into_response(),
    }
}

/// GET /agents/verify.json?bins=a,b
async fn get_route(axum::extract::State(app): axum::extract::State<std::sync::Arc<crate::App>>, axum::extract::Query(q): axum::extract::Query<HashMap<String, String>>) -> axum::response::Response {
    answer(q.get("bins").map(|b| b.split(',').map(str::trim).filter(|b| !b.is_empty()).map(String::from).collect()), false, app.files.config.clone()).await
}

/// POST /agents/verify {"bins": [...]}: run again, after an install
async fn post_route(axum::extract::State(app): axum::extract::State<std::sync::Arc<crate::App>>, axum::Json(body): axum::Json<Bins>) -> axum::response::Response {
    answer(body.bins, true, app.files.config.clone()).await
}

/// this module's routes; main.rs merges them into the listener, behind its doors
pub(crate) fn routes() -> axum::Router<std::sync::Arc<crate::App>> {
    use axum::routing::{get, post};
    axum::Router::new().route("/agents/verify.json", get(get_route)).route("/agents/verify", post(post_route))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_fixture_fits_the_shape() {
        let v: Verified = crate::fixture::round_trip("contracts/agents/verify.json");
        for p in &v.programs {
            match p.state {
                State::Installed => assert!(p.version.is_some() && p.identity == Some(true) && p.error.is_none(), "{}", p.bin),
                State::Broken => assert!(p.path.is_some() && p.error.is_some(), "{}", p.bin),
                State::Missing => assert!(p.path.is_none() && p.version.is_none(), "{}", p.bin),
            }
        }
        assert_eq!(v.programs.iter().map(|p| p.state).collect::<Vec<_>>(), [State::Installed, State::Broken, State::Broken, State::Missing]);
    }

    #[cfg(unix)]
    mod run {
        use super::*;
        use std::{fs, path::Path};

        fn dir(tag: &str) -> PathBuf {
            crate::agent::tests::tmp(&format!("verify-{tag}"))
        }

        fn script(d: &Path, name: &str, body: &str) {
            crate::write_script(&d.join(name), body);
        }

        /// the test's folder first, then the system's, so a script can use sleep, env and cut
        fn with_system(d: &Path) -> OsString {
            std::env::join_paths([d, Path::new("/usr/bin"), Path::new("/bin")]).unwrap()
        }

        #[test]
        fn the_flow_reads_only_a_check_that_already_ran() {
            let d = dir("cached");
            script(&d, "git", &versioned("git", "#!/bin/sh\n"));
            let path = with_system(&d);
            assert!(!checked_installed("git", &path), "no check has run yet");
            let o = test_offers(&[]);
            assert_eq!(check(&o, &["git".to_string()], &path, false).programs[0].state, State::Installed);
            assert!(checked_installed("git", &path), "the cached check says installed");
            assert!(!checked_installed("../git", &path), "a path is never a program name");
            let _ = fs::remove_dir_all(&d);
        }

        fn one(bin: &str, d: &Path) -> Program {
            let o = test_offers(&[]);
            program(bin, bin, o.recognise(bin), &with_system(d), false).0
        }

        fn offers_for(bins: &[&str]) -> Offers {
            let o = test_offers(&[]);
            Offers { harnesses: o.harnesses.into_iter().filter(|h| bins.contains(&h.bin.as_str())).collect(), ..Default::default() }
        }

        fn alive(pid: &str) -> bool {
            std::process::Command::new("kill").args(["-0", pid.trim()]).stderr(Stdio::null()).status().is_ok_and(|s| s.success())
        }

        #[test]
        fn at_most_four_programs_start_at_the_same_moment() {
            let d = dir("four");
            let names: Vec<String> = (1..=9).map(|i| format!("slow{i}")).collect();
            for n in &names {
                script(&d, n, &format!("#!/bin/sh\necho s >> {log}\nsleep 0.2\necho e >> {log}\necho '{n} 1.0.0'\n", log = d.join("log").display()));
            }
            let o = test_offers(&names.iter().map(String::as_str).collect::<Vec<_>>());
            let v = check(&o, &names, &with_system(&d), true);
            assert!(v.programs.iter().all(|p| p.state == State::Installed), "{:?}", v.programs);
            let (mut now, mut most) = (0i32, 0);
            for l in fs::read_to_string(d.join("log")).unwrap().lines() {
                now += if l == "s" { 1 } else { -1 };
                most = most.max(now);
            }
            assert!((2..=4).contains(&most), "{most} at once");
        }

        #[test]
        fn fakes_that_are_not_the_program_are_not_claimed() {
            let d = dir("fakes");
            let child_file = d.join("child.pid");
            script(&d, "copilot", "#!/bin/sh\necho 'hello 1.2.3'\n");
            script(&d, "aider", "#!/bin/sh\nexit 0\n");
            script(&d, "codex", "#!/bin/sh\necho 'codex 1.0.0'\nexit 1\n");
            // waits for input: with no input given it reads the end of the file and gives up
            script(&d, "gemini", "#!/bin/sh\nif read line; then echo 'gemini 1.0.0'; else echo waiting; exit 4; fi\n");
            // sleeps past the limit and leaves a child behind
            script(&d, "hermes", &format!("#!/bin/sh\nsleep 30 &\necho $! > {}\nsleep 30\n", child_file.display()));
            let bins: Vec<String> = ["copilot", "aider", "codex", "gemini", "hermes"].map(String::from).to_vec();
            let started = Instant::now();
            let v = check(&test_offers(&["copilot"]), &bins, &with_system(&d), false);
            assert!(started.elapsed() < Duration::from_secs(3), "bins are checked at the same time, not one after another: {:?}", started.elapsed());
            let by = |b: &str| v.programs.iter().find(|p| p.bin == b).unwrap();
            assert!(v.programs.iter().all(|p| p.state == State::Broken), "{:?}", v.programs);
            assert_eq!(by("copilot").error.as_deref(), Some("not copilot: printed \"hello 1.2.3\""));
            assert_eq!(by("aider").error.as_deref(), Some("printed nothing"));
            assert_eq!(by("codex").error.as_deref(), Some("exit code 1"));
            assert_eq!(by("gemini").error.as_deref(), Some("exit code 4"));
            assert_eq!(by("hermes").error.as_deref(), Some("no answer in 1 s"));
            assert!(by("hermes").ms.unwrap() >= 1000);
            let pid = fs::read_to_string(&child_file).unwrap();
            let mut gone = false;
            for _ in 0..40 {
                if !alive(&pid) {
                    gone = true;
                    break;
                }
                std::thread::sleep(Duration::from_millis(50));
            }
            assert!(gone, "the child the program left behind is killed with its group");
            let _ = fs::remove_dir_all(&d);
        }

        #[test]
        fn what_a_program_prints_is_cut_and_cleaned() {
            let d = dir("cut");
            script(&d, "aider", "#!/bin/sh\nprintf '\\033[31mred\\033[0m \\001 %s\\n' \"$(head -c 400 /dev/zero | tr '\\0' x)\"\n");
            let e = one("aider", &d).error.unwrap();
            assert!(!e.chars().any(char::is_control) && e.chars().count() < 100 && e.ends_with("...\""), "{e}");
            let _ = fs::remove_dir_all(&d);
        }

        #[test]
        fn a_real_looking_fake_is_claimed_with_its_version() {
            let d = dir("real");
            script(&d, "aider", "#!/bin/sh\necho 'aider 0.86.1'\n");
            let p = one("aider", &d);
            assert_eq!((p.state, p.version.as_deref(), p.identity, p.error), (State::Installed, Some("0.86.1"), Some(true), None));
            assert!(p.path.is_some() && p.ms.is_some());
            assert_eq!(one("nothing-here", &d).state, State::Missing);
            let _ = fs::remove_dir_all(&d);
        }

        #[test]
        fn a_link_is_resolved() {
            let d = dir("link");
            fs::create_dir_all(d.join("real")).unwrap();
            fs::create_dir_all(d.join("bin")).unwrap();
            // a shim: one file behind many names, acting by the name it was started as
            script(&d.join("real"), "shimmed", "#!/bin/sh\necho \"$(basename \"$0\") 1.0.0\"\n");
            std::os::unix::fs::symlink(d.join("real/shimmed"), d.join("bin/aider")).unwrap();
            let p = one("aider", &d.join("bin"));
            assert_eq!(p.state, State::Installed);
            assert!(p.path.unwrap().ends_with("bin/aider") && p.real_path.unwrap().ends_with("real/shimmed"));
            let _ = fs::remove_dir_all(&d);
        }

        #[test]
        fn the_cache_answers_without_a_run_and_runs_again_after_the_file_changes() {
            let d = dir("cache");
            let marker = d.join("runs");
            let body = |v: &str| format!("#!/bin/sh\necho x >> {}\necho 'aider {v}'\n", marker.display());
            let runs = || fs::read_to_string(&marker).map_or(0, |t| t.lines().count());
            script(&d, "aider", &body("1.0.0"));
            let bins = vec!["aider".to_string()];
            let o = test_offers(&[]);
            assert_eq!(check(&o, &bins, d.as_os_str(), false).programs[0].version.as_deref(), Some("1.0.0"));
            assert_eq!(check(&o, &bins, d.as_os_str(), false).programs[0].version.as_deref(), Some("1.0.0"));
            assert_eq!(runs(), 1, "the second answer came from the cache");
            script(&d, "aider", &body("1.0.10"));
            assert_eq!(check(&o, &bins, d.as_os_str(), false).programs[0].version.as_deref(), Some("1.0.10"));
            assert_eq!(runs(), 2, "a changed file runs again");
            check(&o, &bins, d.as_os_str(), true);
            assert_eq!(runs(), 3, "a POST runs again");
            let _ = fs::remove_dir_all(&d);
        }

        #[test]
        fn a_name_that_is_not_a_name_is_never_started() {
            let d = dir("unknown");
            let marker = d.join("started");
            script(&d, "stranger", &format!("#!/bin/sh\ntouch {}\necho 'stranger 1.0.0'\n", marker.display()));
            let names: Vec<String> = ["../stranger", &d.join("stranger").display().to_string(), "", "a b", "x;y", "$(id)"].map(String::from).to_vec();
            let v = check(&test_offers(&[]), &names, d.as_os_str(), true);
            assert!(v.programs.iter().all(|p| p.state == State::Missing && p.path.is_none()), "{:?}", v.programs);
            assert!(!marker.exists(), "nothing was started");
            let _ = fs::remove_dir_all(&d);
        }

        #[test]
        fn a_program_without_an_entry_is_run_with_version_and_never_identified() {
            let d = dir("noentry");
            script(&d, "stranger", "#!/bin/sh\n[ \"$1\" = --version ] && echo 'Stranger tool v4.5.6 (build 7)' && exit 0\nexit 9\n");
            script(&d, "mute", "#!/bin/sh\nexit 0\n");
            script(&d, "words", "#!/bin/sh\necho 'no number here'\n");
            script(&d, "bad", "#!/bin/sh\necho '1.2.3'\nexit 2\n");
            let names: Vec<String> = ["stranger", "mute", "words", "bad"].map(String::from).to_vec();
            let v = check(&offers_for(&[]), &names, &with_system(&d), false);
            let p = &v.programs;
            assert_eq!((p[0].state, p[0].version.as_deref(), p[0].identity), (State::Installed, Some("4.5.6"), None));
            assert_eq!((p[1].state, p[1].error.as_deref()), (State::Broken, Some("printed nothing")));
            assert!(p[2].state == State::Broken && p[2].error.as_deref().unwrap().starts_with("printed no version number"));
            assert_eq!((p[3].state, p[3].error.as_deref()), (State::Broken, Some("exit code 2")));
            let _ = fs::remove_dir_all(&d);
        }

        #[test]
        fn a_program_that_prints_only_a_version_counts_without_identity() {
            let d = dir("bare");
            let mut o = test_offers(&[]);
            let r = Recognise { identity: vec![], version_args: vec!["--version".into()], version_after: None };
            o.harnesses.iter_mut().find(|h| h.bin == "agy").unwrap().recognise = r;
            script(&d, "agy", "#!/bin/sh\necho '1.2.3'\n");
            script(&d, "pi", "#!/bin/sh\necho 'pi version 1.2.3'\n");
            let names: Vec<String> = ["agy", "pi"].map(String::from).to_vec();
            let mut with_pi = o.clone();
            with_pi.harnesses.iter_mut().find(|h| h.bin == "pi").unwrap().recognise = Recognise { identity: vec![], version_args: vec!["--version".into()], version_after: None };
            let v = check(&with_pi, &names, d.as_os_str(), false);
            assert_eq!((v.programs[0].state, v.programs[0].identity, v.programs[0].version.as_deref()), (State::Installed, None, Some("1.2.3")));
            assert_eq!(v.programs[1].state, State::Broken, "the first line is more than the version");
            let _ = fs::remove_dir_all(&d);
        }

        #[test]
        fn the_started_program_gets_only_the_allow_list() {
            let d = dir("env");
            let seen = d.join("seen");
            // this process holds many more names (cargo's, the shell's); none of them may reach the program
            script(&d, "aider", &format!("#!/bin/sh\nenv | cut -d= -f1 > {}\necho 'aider 1.0.0'\n", seen.display()));
            assert_eq!(one("aider", &d).state, State::Installed);
            let names = fs::read_to_string(&seen).unwrap();
            // a shell adds its own PWD, SHLVL, OLDPWD and _
            let extra = ["PWD", "SHLVL", "OLDPWD", "_"];
            for n in names.lines() {
                assert!(ENV_NAMES.contains(&n) || extra.contains(&n), "{n} reached the program");
            }
            assert!(names.lines().any(|n| n == "PATH"), "a script that starts with #!/usr/bin/env finds its interpreter");
            assert!(std::env::vars_os().count() > names.lines().count(), "the test process has names the program must not see");
            let _ = fs::remove_dir_all(&d);
        }

        #[test]
        fn every_endpoint_gives_the_same_answer_for_the_same_path() {
            use crate::agentedit;
            let d = dir("alike");
            script(&d, "claude", "#!/bin/sh\necho '2.1.0 (Claude Code)'\n");
            script(&d, "codex", "#!/bin/sh\n");
            script(&d, "hermes", "#!/bin/sh\necho 'some other tool 3.0.0'\n");
            script(&d, "git", "#!/bin/sh\necho 'git version 2.4.0'\n");
            script(&d, "hex", "#!/bin/sh\necho 'hex 3.3.0'\n");
            let path = d.clone().into_os_string();
            let engine = |b: &str| {
                let o = test_offers(&[]);
                program(b, b, o.recognise(b), &path, false).0.state == State::Installed
            };
            let cfg: crate::agent::Config =
                serde_json::from_str(r#"{"agents": [{"name": "c", "command": ["claude"]}, {"name": "x", "command": ["codex"]}, {"name": "h", "command": ["hermes"]}]}"#).unwrap();
            let entries = agentedit::entries(&cfg, &path);
            let picker = agentedit::catalogue(&cfg, &path);
            let report = crate::catalog::report(&path, crate::setup::family());
            let home = d.join("home");
            fs::create_dir_all(&home).unwrap();
            let git = crate::setup::git_report_in(&home, None, &d.join("hosts.json"), crate::setup::Family::Debian, &path, true).git.installed;
            let signs = crate::setup::sign_rows_for_test(&home, &path);
            for bin in ["claude", "codex", "hermes"] {
                let want = engine(bin);
                let found = entries.iter().find(|e| e["program"] == bin).unwrap()["found"] == true;
                let picked = picker.iter().find(|e| e["bin"] == bin).unwrap()["installed"] == true;
                let listed = report["agents"].as_array().unwrap().iter().find(|e| e["bin"] == bin).unwrap()["installed"] == true;
                let checks = crate::setup::checks_list_says_installed(bin, &path);
                let signed = signs.iter().any(|r| r["id"] == bin);
                assert_eq!([found, picked, listed, checks, signed], [want; 5], "{bin}");
            }
            let state = |b: &str| program(b, b, test_offers(&[]).recognise(b), &path, false).0.state;
            assert_eq!([state("claude"), state("codex"), state("hermes")], [State::Installed, State::Broken, State::Broken]);
            assert!(engine("git") && git && crate::setup::checks_list_says_installed("git", &path));
            assert!(engine("hex") && crate::voice::available_in(&path) && crate::setup::checks_list_says_installed("hex", &path));
            fs::remove_file(d.join("hex")).unwrap();
            assert!(!crate::voice::available_in(&path));
            let _ = fs::remove_dir_all(&d);
        }

        #[tokio::test]
        async fn the_routes_never_start_a_program_the_server_does_not_know() {
            let d = dir("routes");
            let marker = d.join("started");
            script(&d, "mine", &format!("#!/bin/sh\ntouch {}\necho 'mine 1.0.0'\n", marker.display()));
            script(&d, "saved", "#!/bin/sh\necho 'saved 2.0.0'\n");
            let cfg = d.join("agents.json");
            fs::write(&cfg, r#"{"agents": [{"name": "s", "command": ["saved"]}]}"#).unwrap();
            let path = with_system(&d);
            let ask = |bins: &[&str]| answer_in(path.clone(), Some(bins.iter().map(|b| b.to_string()).collect()), true, cfg.clone());
            let r = ask(&["claude", "mine", "../x"]).await;
            assert_eq!(r.status(), axum::http::StatusCode::BAD_REQUEST);
            let body = axum::body::to_bytes(r.into_body(), 10_000).await.unwrap();
            let v: serde_json::Value = serde_json::from_slice(&body).unwrap();
            assert_eq!(v["names"], serde_json::json!(["mine", "../x"]));
            assert!(!marker.exists(), "nothing was started");
            assert_eq!(ask(&["saved", "git"]).await.status(), axum::http::StatusCode::OK, "a saved command and a catalog name are asked");
            let _ = fs::remove_dir_all(&d);
        }
    }
}
