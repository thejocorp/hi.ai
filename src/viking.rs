//! OpenViking as the brain's server. When HI_AI_VIKING (its address) and HI_AI_VIKING_KEY are set,
//! `brain ls|find|overview|read` ask it over HTTP; otherwise they read the local vault.
//! OpenViking (AGPL-3.0) runs unmodified as its own service. hi.ai only speaks its documented HTTP API.
//! The vault stays the truth: `brain sync` copies it there, agents never write to OpenViking.

use crate::{
    brain::{self, front_matter, safe},
    budget::thousands,
    proposal::hash,
};
use reqwest::Method;
use serde_json::{json, Value};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    time::Duration,
};

/// where the vault lives inside OpenViking
const ROOT: &str = "viking://resources/brain";
/// the tag that carries a note's content hash, so a sync sends only changed notes
const TAG: &str = "vault";

pub struct Viking {
    url: String,
    key: String,
    http: reqwest::Client,
}

/// HI_AI_VIKING and HI_AI_VIKING_KEY win; without them `~/.config/hi.ai/viking.json` gives the address, the file
/// that holds the key, and the command that starts a local server: {"url": "...", "key_file": "...", "start": [...]}
/// None also when the person picked "notes only" on the Brain card in Setup.
pub fn from_env() -> Option<Viking> {
    configured().filter(|_| crate::brainchoice::allows_viking(crate::brainchoice::pick().as_deref()))
}

/// OpenViking as set up, whatever the pick says
pub fn configured() -> Option<Viking> {
    let get = |k| std::env::var(k).ok().filter(|v: &String| !v.trim().is_empty());
    if let Some(url) = get("HI_AI_VIKING") {
        return Viking::new(&url, &get("HI_AI_VIKING_KEY")?);
    }
    let f = file()?;
    let key = fs::read_to_string(crate::projects::expand(f["key_file"].as_str()?)).ok()?;
    Viking::new(f["url"].as_str()?, key.trim())
}

fn file() -> Option<Value> {
    serde_json::from_slice(&fs::read(crate::agent::config_dir().join("viking.json")).ok()?).ok()
}

/// starts the local server named in viking.json when it does not answer; hi.ai does not wait for it
pub async fn start_if_down() {
    if crate::vikingsetup::managed() && from_env().is_some() {
        if let Err(e) = crate::vikingsetup::start().await {
            eprintln!("hi.ai: OpenViking did not start: {e}");
        }
        return;
    }
    let (Some(v), Some(cmd)) = (from_env(), file().and_then(|f| f["start"].as_array().cloned())) else { return };
    let cmd: Vec<String> = cmd.iter().filter_map(|c| c.as_str().map(|c| crate::projects::expand(c).display().to_string())).collect();
    if cmd.is_empty() || v.healthy().await {
        return;
    }
    match std::process::Command::new(&cmd[0]).args(&cmd[1..]).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).spawn() {
        Ok(mut c) => {
            // the start command returns once the servers run on their own; reap it so no zombie stays
            tokio::task::spawn_blocking(move || c.wait());
            eprintln!("hi.ai: started OpenViking with {}", cmd[0]);
        }
        Err(e) => eprintln!("hi.ai: OpenViking start failed: {e}"),
    }
}

fn uri(path: &str) -> String {
    format!("{ROOT}/{path}")
}

fn rel(uri: &str) -> &str {
    uri.strip_prefix(ROOT).unwrap_or(uri).trim_matches('/')
}

/// a folder hit comes back as its hidden summary file; name the folder instead
fn hit_path(uri: &str) -> String {
    let p = rel(uri);
    for side in [".abstract.md", ".overview.md"] {
        if let Some(d) = p.strip_suffix(side).filter(|d| d.is_empty() || d.ends_with('/')) {
            return if d.is_empty() { "/".into() } else { d.to_string() };
        }
    }
    p.to_string()
}

fn first_line(v: &Value) -> String {
    v.as_str().unwrap_or("").lines().map(str::trim).find(|l| !l.is_empty() && !l.starts_with("---")).unwrap_or("").trim_start_matches('#').trim().to_string()
}

impl Viking {
    pub fn new(url: &str, key: &str) -> Option<Viking> {
        // a write waits until OpenViking has summed up and indexed the note, so its hash tag is there for the next sync
        let http = reqwest::Client::builder().timeout(Duration::from_secs(300)).build().ok()?;
        Some(Viking { url: url.trim().trim_end_matches('/').to_string(), key: key.trim().to_string(), http })
    }

    /// a call that may need hi.ai's own model servers: the embedding job, and the summary writer when it is hi.ai's
    /// local model. Work OpenViking queues after the call is kept alive by the idle watcher (vikingsetup::busy_jobs).
    async fn call(&self, method: Method, path: &str, query: &[(&str, &str)], body: Option<Value>) -> Result<Value, String> {
        for job in tokio::task::spawn_blocking(crate::vikingsetup::jobs_used).await.unwrap_or_default() {
            let _ = crate::local::ensure(job).await;
        }
        self.request(method, path, query, body).await
    }

    /// a call that starts no model server
    pub(crate) async fn request(&self, method: Method, path: &str, query: &[(&str, &str)], body: Option<Value>) -> Result<Value, String> {
        let url = reqwest::Url::parse_with_params(&format!("{}{path}", self.url), query).map_err(|_| "HI_AI_VIKING is not a valid address.".to_string())?;
        let mut req = self.http.request(method, url).bearer_auth(&self.key);
        if let Some(b) = body {
            req = req.json(&b);
        }
        let resp = req.send().await.map_err(|e| format!("OpenViking did not answer: {e}"))?;
        let code = resp.status();
        let v: Value = resp.json().await.map_err(|_| format!("OpenViking answered {code} without JSON."))?;
        if v["status"] == "ok" {
            Ok(v["result"].clone())
        } else {
            Err(format!("OpenViking: {} {}", v["error"]["code"].as_str().unwrap_or(code.as_str()), v["error"]["message"].as_str().unwrap_or("")))
        }
    }

    pub async fn healthy(&self) -> bool {
        let Ok(url) = reqwest::Url::parse(&format!("{}/health", self.url)) else { return false };
        self.http.get(url).timeout(Duration::from_secs(3)).send().await.is_ok_and(|r| r.status().is_success())
    }

    async fn read(&self, path: &str) -> Result<String, String> {
        let r = self.call(Method::GET, "/api/v1/content/read", &[("uri", &uri(path))], None).await?;
        r.as_str().map(String::from).ok_or_else(|| format!("no note '{path}' in OpenViking. Try: hi-ai brain ls"))
    }

    /// every entry under a folder: (vault path, is a folder, the entry as sent)
    async fn tree(&self, folder: &str, tags: bool) -> Result<Vec<(String, bool, Value)>, String> {
        let q = [
            ("uri", uri(folder)),
            ("recursive", "true".into()),
            ("output", "original".into()),
            ("include_abstract", "true".into()),
            ("include_tags", tags.to_string()),
            ("node_limit", "10000".into()),
        ];
        let q: Vec<(&str, &str)> = q.iter().map(|(k, v)| (*k, v.as_str())).collect();
        let list = self.call(Method::GET, "/api/v1/fs/ls", &q, None).await?;
        Ok(list.as_array().into_iter().flatten().map(|e| (rel(e["uri"].as_str().unwrap_or("")).to_string(), e["isDir"] == true, e.clone())).collect())
    }
}

/// What the vault says about the notes OpenViking returned: the warning line per note, and the notes that are superseded
/// (path -> replacement). OpenViking sends the text and ranks it itself; the note fields live in the vault.
async fn local_view(root: PathBuf, paths: Vec<String>) -> (BTreeMap<String, String>, BTreeMap<String, String>) {
    tokio::task::spawn_blocking(move || {
        let idx = brain::Index::new(root);
        let warn = paths.iter().filter_map(|p| idx.notes.get(p).and_then(brain::Note::warning).map(|w| (p.clone(), w))).collect();
        let sup = paths.iter().filter(|p| idx.superseded.contains_key(*p)).map(|p| (p.clone(), idx.replacement(p))).collect();
        (warn, sup)
    })
    .await
    .unwrap_or_default()
}

/// the notes under a folder as OpenViking lists them, without the notes the vault marks superseded
async fn ls(v: &Viking, root: &Path, folder: &str) -> Result<String, String> {
    let mut out = String::new();
    let tree = v.tree(folder, false).await?;
    let (_, sup) = local_view(root.to_path_buf(), tree.iter().filter(|(p, dir, _)| !dir && p.ends_with(".md")).map(|(p, _, _)| p.clone()).collect()).await;
    for (p, dir, e) in tree {
        if sup.contains_key(&p) {
            continue;
        }
        if dir {
            out += &format!("{p}/  {}\n", first_line(&e["abstract"]));
        } else if p.ends_with(".md") {
            out += &format!("{p}  (tokens L2 about {})\n", thousands(e["size"].as_u64().unwrap_or(0).div_ceil(4)));
        }
    }
    if out.is_empty() {
        return Err(format!("nothing under '{folder}'"));
    }
    Ok(format!("{out}(served by OpenViking: folders show its one line; hi-ai brain overview <note> for a note's own)\n"))
}

/// the most hits asked of the index for one search
const MAX_ASK: usize = 512;

/// OpenViking's meaning search, then the vault's say: superseded notes are dropped after the search, because the server
/// ranks on its own. When drops leave fewer than 8 notes, more is asked until 8 are found or the index has no more.
/// Then the vault's own word search (BM25) is fused in, so names, paths and version numbers that meaning search misses
/// still come up (research of 20 Nov 2026: hybrid search with reciprocal rank fusion).
async fn find(v: &Viking, root: &Path, query: &str) -> Result<String, String> {
    let mut ask = 8;
    let mut by_meaning: Vec<(String, String)> = vec![];
    loop {
        let r = v.call(Method::POST, "/api/v1/search/find", &[], Some(json!({"query": query, "target_uri": uri(""), "limit": ask}))).await?;
        let hits = r["resources"].as_array().cloned().unwrap_or_default();
        let (warn, sup) = local_view(root.to_path_buf(), hits.iter().map(|h| hit_path(h["uri"].as_str().unwrap_or(""))).collect()).await;
        by_meaning.clear();
        for h in &hits {
            let p = hit_path(h["uri"].as_str().unwrap_or(""));
            if by_meaning.len() < 8 && !by_meaning.iter().any(|(seen, _)| *seen == p) && !sup.contains_key(&p) {
                let line = format!("{}{}", first_line(&h["abstract"]), warn.get(&p).map_or(String::new(), |w| format!("  {w}")));
                by_meaning.push((p, line));
            }
        }
        if by_meaning.len() >= 8 || hits.len() < ask || ask >= MAX_ASK {
            break;
        }
        ask *= 4;
    }
    let (vault, words) = (root.to_path_buf(), query.to_string());
    let by_words: Vec<(String, String)> = tokio::task::spawn_blocking(move || {
        let idx = brain::Index::new(vault);
        brain::find(&idx, &words).into_iter().take(8).map(|(n, _)| (n.path.clone(), format!("{}{}", n.line, n.warning().map_or(String::new(), |w| format!("  {w}"))))).collect()
    })
    .await
    .unwrap_or_default();
    // OpenViking's one line wins over the note's own when both found the note, as before the fusion
    let lines: BTreeMap<String, String> = by_words.iter().chain(&by_meaning).cloned().collect();
    let paths = |list: &[(String, String)]| list.iter().map(|(p, _)| p.clone()).collect::<Vec<_>>();
    let order = fuse(&[paths(&by_meaning), paths(&by_words)], 8);
    if order.is_empty() {
        return Ok("no note matches\n".into());
    }
    Ok(order.iter().map(|p| format!("{p}  {}\n", lines[p])).collect())
}

/// Reciprocal rank fusion with the usual k of 60: each list adds 1 / (60 + rank) to a note, so a note high in either
/// list rises and one found by both rises most. Ties keep the order of the first list.
pub(crate) fn fuse(lists: &[Vec<String>], keep: usize) -> Vec<String> {
    let mut scored: Vec<(String, f64)> = vec![];
    for list in lists {
        for (rank, path) in list.iter().enumerate() {
            let gain = 1.0 / (60.0 + rank as f64 + 1.0);
            match scored.iter_mut().find(|(seen, _)| seen == path) {
                Some(entry) => entry.1 += gain,
                None => scored.push((path.clone(), gain)),
            }
        }
    }
    scored.sort_by(|a, b| b.1.total_cmp(&a.1));
    scored.into_iter().take(keep).map(|(path, _)| path).collect()
}

/// a note read through OpenViking: refused with the replacement named when the vault marks it superseded
async fn one_view(p: &str) -> Result<Option<String>, String> {
    let (warn, sup) = local_view(brain::vault_path(), vec![p.to_string()]).await;
    match sup.get(p) {
        Some(by) => Err(brain::superseded_msg(p, by)),
        None => Ok(warn.get(p).cloned()),
    }
}

/// One `hi-ai brain` command answered by OpenViking. Same output shape and the same read log as the local vault.
pub async fn run(v: &Viking, args: &[String], logfile: &Path) -> Result<String, String> {
    run_in(v, &brain::vault_path(), args, logfile).await
}

/// run against one vault folder, so a test never reads the real vault
pub(crate) async fn run_in(v: &Viking, root: &Path, args: &[String], logfile: &Path) -> Result<String, String> {
    let cmd = args.first().map_or("help", String::as_str);
    let arg = args[1.min(args.len())..].join(" ");
    match cmd {
        "ls" => {
            let folder = if arg.is_empty() { String::new() } else { safe(&arg)? };
            let out = ls(v, root, &folder).await?;
            brain::log(logfile, "ls", &folder, "L0");
            Ok(out)
        }
        "find" if !arg.is_empty() => {
            let out = find(v, root, &arg).await?;
            brain::log(logfile, "find", &arg, "L0+L1");
            Ok(out)
        }
        "overview" => {
            let p = safe(&arg)?;
            if p.is_empty() || !p.ends_with(".md") {
                let (u, path) = (uri(&p), if p.is_empty() { "/".to_string() } else { format!("{p}/") });
                let q = [("uri", u.as_str())];
                let line = v.call(Method::GET, "/api/v1/content/abstract", &q, None).await?;
                let over = v.call(Method::GET, "/api/v1/content/overview", &q, None).await.unwrap_or_default();
                brain::log(logfile, "overview", &path, "L1");
                return Ok(format!("{path}\nL0: {}\nL1: {}\n(folder summary written by OpenViking)\n", first_line(&line), over.as_str().unwrap_or("").trim()));
            }
            let w = brain::warn_line(one_view(&p).await?);
            let n = brain::parse(&p, &v.read(&p).await?, (std::time::UNIX_EPOCH, 0));
            brain::log(logfile, "overview", &p, "L1");
            Ok(format!("{p}\n{w}L0: {}\nL1: {}\n(full text: {} tokens, hi-ai brain read {p})\n", n.line, n.overview, thousands(n.t2())))
        }
        "read" => {
            let p = safe(&arg)?;
            let w = brain::warn_line(one_view(&p).await?);
            let text = v.read(&p).await?;
            brain::log(logfile, "read", &p, "L2");
            Ok(format!("{w}{}\n", front_matter(&text).2.trim()))
        }
        "sync" => sync(v, root).await,
        _ => brain::run(&brain::Index::new(root.to_path_buf()), args, logfile),
    }
}

/// Copies the vault into OpenViking: only notes whose hash changed are sent, notes gone from the vault are removed.
/// Running it twice sends nothing the second time.
pub async fn sync(v: &Viking, root: &Path) -> Result<String, String> {
    if !root.is_dir() {
        return Err(format!("no vault at {}", root.display()));
    }
    let tagged = |e: &Value| e["tags"].as_array().into_iter().flatten().filter_map(Value::as_str).find_map(|t| t.strip_prefix(&format!("{TAG}=")).map(String::from));
    let remote: BTreeMap<String, Option<String>> = match v.tree("", true).await {
        Ok(t) => t.into_iter().filter(|(p, dir, _)| !dir && p.ends_with(".md")).map(|(p, _, e)| (p, tagged(&e))).collect(),
        Err(e) if e.starts_with("OpenViking: NOT_FOUND") => BTreeMap::new(),
        Err(e) => return Err(e),
    };
    let local = brain::Index::new(root.to_path_buf());
    let (mut sent, mut same, mut removed) = (0, 0, 0);
    for p in local.notes.keys() {
        let text = fs::read_to_string(root.join(p)).map_err(|e| format!("{p}: {e}"))?;
        let h = hash(text.as_bytes());
        if remote.get(p).is_some_and(|t| t.as_deref() == Some(h.as_str())) {
            same += 1;
            continue;
        }
        // The tag means "indexed", not "sent": the write waits for the summary and the embedding and answers an error when either fails, so the tag
        // is set only after it answered well, and a failed note loses its old tag, or the next sync would take it for done.
        let target = uri(p);
        let tag = |mode: &str, tags: Vec<String>| json!({"uri": target, "tags": tags, "mode": mode});
        let done = match v.call(Method::POST, "/api/v1/content/write", &[], Some(json!({"uri": target, "content": text, "mode": "replace", "wait": true}))).await {
            Ok(_) => v.call(Method::POST, "/api/v1/content/set_tags", &[], Some(tag("replace", vec![format!("{TAG}={h}")]))).await,
            Err(e) => {
                let _ = v.request(Method::POST, "/api/v1/content/set_tags", &[], Some(tag("clear", vec![]))).await;
                Err(e)
            }
        };
        done.map_err(|e| format!("{p}: {e}"))?;
        sent += 1;
    }
    for p in remote.keys().filter(|p| !local.notes.contains_key(*p)) {
        v.call(Method::DELETE, "/api/v1/fs", &[("uri", &uri(p))], None).await.map_err(|e| format!("{p}: {e}"))?;
        removed += 1;
    }
    Ok(format!("{sent} sent, {same} unchanged, {removed} removed.\n"))
}

/// `hi-ai brain ...`: OpenViking when it is set up, the local vault otherwise.
pub async fn cli(args: &[String]) -> i32 {
    let cmd = args.first().map_or("", String::as_str);
    if cmd == "eval" {
        // the golden test set: its own vault folder and, only when asked, its own test OpenViking
        return crate::brain_eval::cli(&args[1..]).await;
    }
    let v = match from_env() {
        // OpenViking may be down (not started since a reboot, or set up by hand): the vault folder is the truth and answers instead
        Some(v) if cmd != "sync" && !v.healthy().await => {
            eprintln!("(OpenViking does not answer now: read from the vault folder)");
            return brain::cli(args);
        }
        Some(v) if ["ls", "find", "overview", "read", "sync"].contains(&cmd) => v,
        _ if cmd == "sync" && configured().is_some() && !crate::brainchoice::allows_viking(crate::brainchoice::pick().as_deref()) => {
            eprintln!("Search by meaning is switched off: the Brain card in Setup has notes only picked. Pick search by meaning there to turn it on.");
            return 1;
        }
        _ if cmd == "sync" => {
            eprintln!("Set HI_AI_VIKING (the OpenViking address) and HI_AI_VIKING_KEY first.");
            return 1;
        }
        _ => return brain::cli(args),
    };
    match run(&v, args, &brain::log_path()).await {
        Ok(s) => {
            print!("{s}");
            0
        }
        Err(e) => {
            eprintln!("{e}");
            1
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        io::{Read, Write},
        net::TcpListener,
        sync::{Arc, Mutex},
    };

    type Seen = Arc<Mutex<Vec<String>>>;

    /// a fake OpenViking on loopback: `answer(method, path with query, body)` gives the JSON result; every request is recorded with its headers
    fn fake(answer: impl Fn(&str, &str, &Value) -> Value + Send + 'static) -> (String, Seen) {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", l.local_addr().unwrap());
        let seen: Seen = Arc::default();
        let s2 = seen.clone();
        std::thread::spawn(move || {
            for mut c in l.incoming().flatten() {
                let mut buf = vec![];
                let mut tmp = [0u8; 8192];
                let (head, body) = loop {
                    let n = c.read(&mut tmp).unwrap_or(0);
                    buf.extend_from_slice(&tmp[..n]);
                    let text = String::from_utf8_lossy(&buf).to_string();
                    if let Some((h, b)) = text.split_once("\r\n\r\n") {
                        let len = h.lines().find_map(|l| l.to_lowercase().strip_prefix("content-length:").map(|v| v.trim().parse().unwrap_or(0))).unwrap_or(0);
                        if b.len() >= len || n == 0 {
                            break (h.to_string(), b.to_string());
                        }
                    } else if n == 0 {
                        break (text, String::new());
                    }
                };
                let mut first = head.split_whitespace();
                let (m, p) = (first.next().unwrap_or("").to_string(), first.next().unwrap_or("").to_string());
                s2.lock().unwrap().push(format!("{head}\n\n{body}"));
                let a = answer(&m, &p, &serde_json::from_str(&body).unwrap_or(Value::Null));
                // an answer {"fail": "<message>"} is OpenViking's error envelope
                let out =
                    if a["fail"].is_string() { json!({"status": "error", "error": {"code": "PROCESSING_ERROR", "message": a["fail"]}}) } else { json!({"status": "ok", "result": a}) }.to_string();
                let _ = write!(c, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{out}", out.len());
            }
        });
        (url, seen)
    }

    fn args(s: &str) -> Vec<String> {
        s.split_whitespace().map(String::from).collect()
    }

    fn tmp(tag: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("hiai-viking-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    #[tokio::test]
    async fn reads_go_to_openviking_with_the_key_and_are_logged() {
        let note = "---\nline: Film stage camera\noverview: How the camera moves on the film stage.\n---\n# Film stage\n\nLong text.";
        let (url, seen) = fake(move |_, p, _| {
            if p.starts_with("/api/v1/search/find") {
                json!({"resources": [{"uri": format!("{ROOT}/studio/film.md"), "abstract": "The film stage camera.\nmore"}, {"uri": format!("{ROOT}/studio/.abstract.md"), "abstract": "Studio notes."}, {"uri": format!("{ROOT}/studio/.overview.md"), "abstract": "# studio\nStudio notes."}]})
            } else if p.starts_with("/api/v1/content/read") {
                json!(note)
            } else if p.starts_with("/api/v1/fs/ls") {
                json!([{"uri": format!("{ROOT}/studio/"), "isDir": true, "abstract": "Studio notes."}, {"uri": format!("{ROOT}/studio/film.md"), "isDir": false, "size": 400}])
            } else {
                Value::Null
            }
        });
        let v = Viking::new(&url, "k3y").unwrap();
        let log = tmp("read").join("reads.jsonl");
        assert_eq!(run_in(&v, &tmp("empty-vault"), &args("find film stage camera"), &log).await.unwrap(), "studio/film.md  The film stage camera.\nstudio/  Studio notes.\n");
        let o = run(&v, &args("overview studio/film.md"), &log).await.unwrap();
        assert!(o.contains("L0: Film stage camera\nL1: How the camera moves on the film stage."), "{o}");
        assert_eq!(run(&v, &args("read studio/film.md"), &log).await.unwrap(), "# Film stage\n\nLong text.\n");
        let ls = run(&v, &args("ls"), &log).await.unwrap();
        assert!(ls.starts_with("studio/  Studio notes.\nstudio/film.md  (tokens L2 about 100)\n"), "{ls}");
        assert!(run(&v, &args("read ../etc/passwd"), &log).await.is_err());
        let seen = seen.lock().unwrap();
        assert_eq!(seen.len(), 4, "the refused path never reached the server");
        assert!(seen.iter().all(|r| r.contains("authorization: Bearer k3y") || r.contains("Authorization: Bearer k3y")));
        assert!(seen[1].contains("uri=viking%3A%2F%2Fresources%2Fbrain%2Fstudio%2Ffilm.md"), "{}", seen[1]);
        let tiers: Vec<String> = fs::read_to_string(&log).unwrap().lines().map(|l| serde_json::from_str::<Value>(l).unwrap()["tier"].as_str().unwrap().to_string()).collect();
        assert_eq!(tiers, ["L0+L1", "L1", "L2", "L0"]);
    }

    #[tokio::test]
    async fn sync_sends_only_changed_notes_and_removes_gone_ones() {
        // the fake keeps files and tags like the server does
        let store: Arc<Mutex<BTreeMap<String, String>>> = Arc::default();
        store.lock().unwrap().insert(format!("{ROOT}/gone.md"), "vault=old".into());
        let s2 = store.clone();
        let (url, seen) = fake(move |m, p, b| {
            let mut s = s2.lock().unwrap();
            match (m, p.split('?').next().unwrap_or("")) {
                ("GET", "/api/v1/fs/ls") => json!(s.iter().map(|(u, t)| json!({"uri": u, "isDir": false, "size": 1, "tags": [t]})).collect::<Vec<_>>()),
                ("POST", "/api/v1/content/write") => {
                    s.insert(b["uri"].as_str().unwrap().to_string(), String::new());
                    json!({})
                }
                ("POST", "/api/v1/content/set_tags") => {
                    s.insert(b["uri"].as_str().unwrap().to_string(), b["tags"][0].as_str().unwrap().to_string());
                    json!({})
                }
                ("DELETE", "/api/v1/fs") => {
                    s.retain(|u, _| !p.contains(&u.replace(':', "%3A").replace('/', "%2F")));
                    json!({})
                }
                _ => Value::Null,
            }
        });
        let root = tmp("sync");
        fs::create_dir_all(root.join("ops")).unwrap();
        fs::write(root.join("a.md"), "# A\n").unwrap();
        fs::write(root.join("ops/b.md"), "# B\n").unwrap();
        let v = Viking::new(&url, "k").unwrap();
        assert!(sync(&v, &root).await.unwrap().starts_with("2 sent, 0 unchanged, 1 removed"));
        assert!(sync(&v, &root).await.unwrap().starts_with("0 sent, 2 unchanged, 0 removed"));
        fs::write(root.join("a.md"), "# A changed\n").unwrap();
        assert!(sync(&v, &root).await.unwrap().starts_with("1 sent, 1 unchanged, 0 removed"));
        let keys: Vec<String> = store.lock().unwrap().keys().cloned().collect();
        assert_eq!(keys, [format!("{ROOT}/a.md"), format!("{ROOT}/ops/b.md")]);
        let posts = |what: &str| -> Vec<String> { seen.lock().unwrap().iter().filter(|r| r.starts_with(&format!("POST /api/v1/content/{what}"))).cloned().collect() };
        let (writes, tags) = (posts("write"), posts("set_tags"));
        assert_eq!((writes.len(), tags.len()), (3, 3));
        assert!(writes[2].contains("# A changed") && !writes[2].contains("vault="), "the write carries no tag");
        assert!(tags[2].contains(&format!("vault={}", hash(b"# A changed\n"))));
    }

    #[tokio::test]
    async fn a_note_that_openviking_stores_but_fails_to_index_is_sent_again_at_the_next_sync() {
        // the server keeps the file and its tag as the write persisted them, and answers an error when the embedding job is down
        let store: Arc<Mutex<BTreeMap<String, String>>> = Arc::default();
        let down = Arc::new(std::sync::atomic::AtomicBool::new(true));
        let (s2, d2) = (store.clone(), down.clone());
        let (url, _seen) = fake(move |m, p, b| {
            let mut s = s2.lock().unwrap();
            match (m, p.split('?').next().unwrap_or("")) {
                ("GET", "/api/v1/fs/ls") => json!(s.iter().map(|(u, t)| json!({"uri": u, "isDir": false, "size": 1, "tags": [t]})).collect::<Vec<_>>()),
                ("POST", "/api/v1/content/write") => {
                    s.insert(b["uri"].as_str().unwrap().to_string(), b["tags"][0].as_str().unwrap_or("").to_string());
                    if d2.load(std::sync::atomic::Ordering::SeqCst) {
                        json!({"fail": "embedding job is not running"})
                    } else {
                        json!({})
                    }
                }
                ("POST", "/api/v1/content/set_tags") => {
                    s.insert(b["uri"].as_str().unwrap().to_string(), if b["mode"] == "clear" { String::new() } else { b["tags"][0].as_str().unwrap().to_string() });
                    json!({})
                }
                _ => Value::Null,
            }
        });
        let root = tmp("unindexed");
        fs::write(root.join("a.md"), "# A\n").unwrap();
        let v = Viking::new(&url, "k").unwrap();
        let err = sync(&v, &root).await.unwrap_err();
        assert!(err.starts_with("a.md: OpenViking: PROCESSING_ERROR"), "{err}");
        assert!(store.lock().unwrap().values().all(|t| !t.starts_with("vault=")), "a note that was not indexed carries no sync tag: {store:?}");
        down.store(false, std::sync::atomic::Ordering::SeqCst);
        assert!(sync(&v, &root).await.unwrap().starts_with("1 sent, 0 unchanged"));
        assert!(store.lock().unwrap().values().all(|t| *t == format!("vault={}", hash(b"# A\n"))), "{store:?}");
        assert!(sync(&v, &root).await.unwrap().starts_with("0 sent, 1 unchanged"));
    }

    #[tokio::test]
    async fn the_search_by_meaning_drops_a_superseded_note_and_a_sync_removes_it_from_the_index() {
        let root = tmp("superseded");
        fs::write(root.join("old.md"), "---\nline: Subscription only\nstatus: superseded\nsuperseded_by: new.md\n---\nText.").unwrap();
        fs::write(root.join("new.md"), "---\nline: Weights are public\nkind: preference\nverified: 2026-01-01\ncheck_after: 2099-06-01\n---\nText.").unwrap();
        let hits = json!({"resources": [{"uri": format!("{ROOT}/old.md"), "abstract": "Subscription only."}, {"uri": format!("{ROOT}/new.md"), "abstract": "Weights are public."}]});
        let (url, seen) = fake(move |_, p, _| {
            if p.starts_with("/api/v1/search/find") {
                hits.clone()
            } else if p.starts_with("/api/v1/fs/ls") {
                json!([{"uri": format!("{ROOT}/old.md"), "isDir": false, "size": 4, "tags": []}])
            } else {
                Value::Null
            }
        });
        let v = Viking::new(&url, "k").unwrap();
        assert_eq!(find(&v, &root, "subscription").await.unwrap(), "new.md  Weights are public.\n");
        // the old copy that is still in the index goes at the next sync, the new note is sent
        sync(&v, &root).await.unwrap();
        let seen = seen.lock().unwrap();
        assert!(seen.iter().any(|r| r.starts_with("DELETE") && r.contains("old.md")), "{seen:?}");
        assert!(seen.iter().any(|r| r.starts_with("POST /api/v1/content/write") && r.contains("new.md")), "{seen:?}");
        assert!(!seen.iter().any(|r| r.starts_with("POST /api/v1/content/write") && r.contains("old.md")), "{seen:?}");
    }

    #[tokio::test]
    async fn the_search_asks_for_more_until_eight_active_notes_are_found_and_ls_leaves_superseded_notes_out() {
        let root = tmp("more");
        for i in 0..10 {
            fs::write(root.join(format!("s{i}.md")), "---\nstatus: superseded\n---\nold").unwrap();
            fs::write(root.join(format!("a{i}.md")), "---\nline: A\n---\nnew").unwrap();
        }
        let entries: Vec<Value> =
            (0..10).map(|i| format!("s{i}")).chain((0..10).map(|i| format!("a{i}"))).map(|n| json!({"uri": format!("{ROOT}/{n}.md"), "abstract": n, "isDir": false, "size": 4})).collect();
        let all = entries.clone();
        let (url, seen) = fake(move |_, p, body| {
            if p.starts_with("/api/v1/search/find") {
                let n = usize::try_from(body["limit"].as_u64().unwrap()).unwrap();
                json!({"resources": all.iter().take(n).cloned().collect::<Vec<_>>()})
            } else if p.starts_with("/api/v1/fs/ls") {
                Value::Array(all.clone())
            } else {
                Value::Null
            }
        });
        let v = Viking::new(&url, "k").unwrap();
        let out = find(&v, &root, "x").await.unwrap();
        let notes: Vec<&str> = out.lines().map(|l| l.split("  ").next().unwrap()).collect();
        assert_eq!(notes, ["a0.md", "a1.md", "a2.md", "a3.md", "a4.md", "a5.md", "a6.md", "a7.md"], "{out}");
        assert!(seen.lock().unwrap().len() >= 2, "it asked again");
        let list = ls(&v, &root, "").await.unwrap();
        assert!(list.contains("a9.md") && !list.contains("s0.md"), "{list}");
    }

    #[test]
    fn fusion_lifts_a_note_both_searches_found_and_keeps_the_first_list_order_on_a_tie() {
        let list = |paths: &[&str]| paths.iter().map(|p| p.to_string()).collect::<Vec<_>>();
        assert_eq!(fuse(&[list(&["a", "b", "c"]), list(&["c", "d"])], 3), ["c", "a", "b"]);
    }

    #[tokio::test]
    async fn a_note_only_the_word_search_finds_still_comes_up() {
        let root = tmp("fused");
        fs::write(root.join("by-meaning.md"), "---\nline: Meaning\n---\nother").unwrap();
        fs::write(root.join("v0-23-2.md"), "---\nline: Hermes v0.23.2 update\n---\nThe update to v0.23.2.").unwrap();
        let (url, _) = fake(move |_, p, _| if p.starts_with("/api/v1/search/find") { json!({"resources": [{"uri": format!("{ROOT}/by-meaning.md"), "abstract": "Meaning"}]}) } else { Value::Null });
        let out = find(&Viking::new(&url, "k").unwrap(), &root, "hermes v0.23.2").await.unwrap();
        assert!(out.contains("by-meaning.md  Meaning") && out.contains("v0-23-2.md  Hermes v0.23.2 update"), "{out}");
    }
}
