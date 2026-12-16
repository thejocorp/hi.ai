//! How sessions ran (feature F2, step S8): every model call in the session logs, the tokens it carried, and the
//! skills the agent used. Main session logs only; helper logs live in sub folders and are not counted.

use serde::Serialize;
use serde_json::Value;
use std::{
    collections::BTreeMap,
    fs,
    io::{BufRead, BufReader},
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

#[derive(Serialize, Debug, Default)]
pub struct Stats {
    pub since: String,
    pub until: String,
    /// session logs with at least one call in the window
    pub sessions: usize,
    pub calls: usize,
    /// median input tokens per call: everything the call carried, cached or not
    pub median: u64,
    /// percent of calls above 150,000 input tokens
    pub above_150k: u64,
    /// skills the agent called through its skill tool, most used first; typed slash commands are not counted
    pub used: Vec<(String, usize)>,
    /// skills in the newest stored skill list
    pub listed: usize,
}

/// days since 1970-01-01 to (year, month, day) and back: Howard Hinnant's civil date algorithms
pub(crate) fn civil(z: i64) -> (i64, i64, i64) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let (d, m) = (doy - (153 * mp + 2) / 5 + 1, if mp < 10 { mp + 3 } else { mp - 9 });
    (yoe + era * 400 + i64::from(m <= 2), m, d)
}

pub(crate) fn days(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    era * 146_097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719_468
}

/// "YYYY-MM-DDTHH:MM:SS" in UTC, the first 19 characters of a log timestamp, so the two compare as text
pub fn iso(secs: i64) -> String {
    let (y, m, d) = civil(secs.div_euclid(86_400));
    let s = secs.rem_euclid(86_400);
    format!("{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
}

/// seconds since 1970 of a UTC time written "2026-11-11T06:40:00Z"; None when it does not parse
pub fn secs(t: &str) -> Option<i64> {
    let n = |a: usize, b: usize| -> Option<i64> { t.get(a..b)?.parse().ok() };
    Some(days(n(0, 4)?, n(5, 7)?, n(8, 10)?) * 86_400 + n(11, 13)? * 3600 + n(14, 16)? * 60 + n(17, 19)?)
}

fn mtime(p: &Path) -> i64 {
    fs::metadata(p).and_then(|m| m.modified()).ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(0))
}

/// skills in a session's stored skill list, if it has one
fn listed(path: &Path) -> Option<usize> {
    let file = fs::File::open(path).ok()?;
    BufReader::new(file).lines().map_while(Result::ok).take(400).find_map(|line| {
        let d: Value = serde_json::from_str(&line).ok()?;
        let a = &d["attachment"];
        (a["type"] == "skill_listing").then(|| a["names"].as_array().map_or(0, Vec::len))
    })
}

/// The calls of the `days` days before `until` (default now) in the session logs under `home` (~/.claude).
pub fn scan(home: &Path, until: Option<&str>, days: i64) -> Stats {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(0));
    let end = until.and_then(secs).unwrap_or(now);
    let start = end - days * 86_400;
    let (since, until) = (iso(start), iso(end));
    let mut logs: Vec<PathBuf> = fs::read_dir(home.join("projects"))
        .into_iter()
        .flatten()
        .flatten()
        .flat_map(|dir| fs::read_dir(dir.path()).into_iter().flatten().flatten().map(|f| f.path()))
        .filter(|p| p.extension().is_some_and(|e| e == "jsonl"))
        .collect();
    logs.sort_by_key(|p| std::cmp::Reverse(mtime(p)));
    let (mut calls, mut used, mut sessions) = (BTreeMap::<String, u64>::new(), BTreeMap::<String, usize>::new(), 0);
    // a log last written before the window holds no call in it
    for path in logs.iter().filter(|p| mtime(p) >= start) {
        let Ok(file) = fs::File::open(path) else { continue };
        let mut seen = false;
        for line in BufReader::new(file).lines().map_while(Result::ok) {
            if !line.contains("\"assistant\"") {
                continue;
            }
            let Ok(d) = serde_json::from_str::<Value>(&line) else { continue };
            let t = d["timestamp"].as_str().and_then(|t| t.get(..19)).unwrap_or("");
            if d["type"] != "assistant" || t < since.as_str() || t > until.as_str() {
                continue;
            }
            let m = &d["message"];
            for c in m["content"].as_array().into_iter().flatten() {
                if c["type"] == "tool_use" && c["name"] == "Skill" {
                    if let Some(s) = c["input"]["skill"].as_str() {
                        *used.entry(s.to_string()).or_default() += 1;
                    }
                }
            }
            let u = &m["usage"];
            let tokens: u64 = ["input_tokens", "cache_creation_input_tokens", "cache_read_input_tokens"].iter().filter_map(|k| u[*k].as_u64()).sum();
            // one call is written as several lines (one per content block); they share the message id
            let id = [&m["id"], &d["requestId"], &d["uuid"]].into_iter().find_map(Value::as_str).unwrap_or_default();
            if tokens > 0 && !id.is_empty() {
                calls.insert(id.to_string(), tokens);
                seen = true;
            }
        }
        sessions += usize::from(seen);
    }
    let mut v: Vec<u64> = calls.into_values().collect();
    v.sort_unstable();
    let n = v.len();
    let median = match n {
        0 => 0,
        _ if n % 2 == 1 => v[n / 2],
        _ => (v[n / 2 - 1] + v[n / 2]) / 2,
    };
    let above = v.iter().filter(|t| **t > 150_000).count() as u64;
    let mut used: Vec<(String, usize)> = used.into_iter().collect();
    used.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    let listed = logs.iter().take(5).find_map(|p| listed(p)).unwrap_or(0);
    let above_150k = (100 * above + n as u64 / 2).checked_div(n as u64).unwrap_or(0);
    Stats { since, until, sessions, calls: n, median, above_150k, used, listed }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates_go_both_ways() {
        assert_eq!(secs("1970-01-02T00:00:00Z"), Some(86_400));
        assert_eq!(secs("2000-03-01T00:00:00Z"), Some(951_868_800));
        assert_eq!(iso(secs("2026-11-11T06:40:00Z").unwrap()), "2026-11-11T06:40:00");
        assert_eq!(iso(secs("2024-02-29T23:59:59Z").unwrap() + 1), "2024-03-01T00:00:00");
        assert_eq!(secs("not a time"), None);
    }

    #[test]
    fn calls_are_counted_once_inside_the_window() {
        let home = std::env::temp_dir().join(format!("hiai-calls-{}", std::process::id()));
        let logs = home.join("projects/-work");
        fs::create_dir_all(logs.join("s1/subagents")).unwrap();
        let call = |t: &str, id: &str, tokens: u64, skill: Option<&str>| {
            let content = skill.map_or(serde_json::json!([]), |s| serde_json::json!([{"type": "tool_use", "name": "Skill", "input": {"skill": s}}]));
            serde_json::json!({"type": "assistant", "timestamp": t, "message": {"id": id, "content": content,
                "usage": {"input_tokens": 1, "cache_creation_input_tokens": 0, "cache_read_input_tokens": tokens - 1}}})
            .to_string()
        };
        let main = [
            serde_json::json!({"attachment": {"type": "skill_listing", "names": ["a", "b", "c"]}}).to_string(),
            call("2026-11-10T10:00:00.000Z", "m1", 100_000, None),
            call("2026-11-10T10:00:01.000Z", "m1", 100_000, Some("tidy")), // second block of the same call
            call("2026-11-10T11:00:00.000Z", "m2", 200_000, None),
            call("2026-11-10T12:00:00.000Z", "m3", 300_000, Some("tidy")),
            call("2026-10-01T12:00:00.000Z", "old", 900_000, Some("old-skill")), // before the window
        ];
        fs::write(logs.join("s1.jsonl"), main.join("\n")).unwrap();
        fs::write(logs.join("s1/subagents/agent-x.jsonl"), call("2026-11-10T12:00:00.000Z", "helper", 5, None)).unwrap();
        fs::write(logs.join("s2.jsonl"), "{\"type\":\"user\"}").unwrap();
        let s = scan(&home, Some("2026-11-11T00:00:00Z"), 30);
        fs::remove_dir_all(&home).unwrap();
        assert_eq!((s.sessions, s.calls, s.median, s.above_150k), (1, 3, 200_000, 67));
        assert_eq!(s.used, vec![("tidy".to_string(), 2)]);
        assert_eq!((s.listed, s.since.as_str()), (3, "2026-10-12T00:00:00"));
    }
}
