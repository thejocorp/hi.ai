//! One shape for what an agent's answer says about itself, whatever the agent prints: the stream-json events of
//! claude, agy and hermes (one JSON object per line), a single JSON answer, or plain text. The event shapes are the
//! ones these tools printed on 14 Nov 2026; an event this file does not know is skipped.

use serde::Serialize;
use serde_json::Value;
use std::collections::HashSet;

#[derive(Serialize, Default, Debug, Clone, PartialEq)]
pub struct Used {
    /// everything the model read during the whole run, cached or not: a cost, never the context's current fill.
    /// agy's counters add up over its session (Antigravity headless docs), so only its final result is read; the
    /// fill shown on a pane comes from the last answer of a transcript (session.rs)
    pub tokens_in: Option<u64>,
    pub tokens_out: Option<u64>,
    /// tool calls in the order they ran
    pub tools: Vec<String>,
    /// tool calls the agent was not allowed to make; only claude reports them (permission_denials)
    pub asks: Vec<String>,
}

#[derive(Serialize, Default, Debug, Clone, PartialEq)]
pub struct Digest {
    pub text: String,
    /// the agent said its run failed
    pub error: Option<String>,
    #[serde(flatten)]
    pub used: Used,
}

pub fn digest(stdout: &str) -> Digest {
    let t = stdout.trim();
    let one = serde_json::from_str::<Value>(t).ok();
    // a single result event (claude --output-format json, or a run that printed one line) is read as an event, so its failure counts
    if let Some(v) = one.filter(|v| !(v["type"].is_string() || v["event"].is_string())) {
        let text = v["result"].as_str().or(v["response"].as_str()).map_or_else(|| plain(t), |s| s.trim().to_string());
        let (tokens_in, tokens_out) = usage(&v["usage"]);
        let error = v["error"].as_str().filter(|e| !e.is_empty()).map(String::from);
        return Digest { text, error, used: Used { tokens_in, tokens_out, ..Default::default() } };
    }
    let events: Vec<Value> = t.lines().filter_map(|l| serde_json::from_str::<Value>(l.trim()).ok()).filter(Value::is_object).collect();
    if events.is_empty() {
        return Digest { text: plain(t), ..Default::default() };
    }
    let (mut d, mut said, mut steps) = (Digest::default(), String::new(), HashSet::new());
    let name = |v: &Value| v.as_str().unwrap_or("tool").to_string();
    for e in &events {
        match (e["type"].as_str(), e["event"].as_str()) {
            // claude: tool calls inside the assistant's messages
            (Some("assistant"), _) => {
                for c in e["message"]["content"].as_array().into_iter().flatten().filter(|c| c["type"] == "tool_use") {
                    d.used.tools.push(name(&c["name"]));
                }
            }
            // hermes
            (Some("tool_use"), _) => d.used.tools.push(name(&e["name"])),
            (Some("text"), _) => said.push_str(e["text"].as_str().unwrap_or_default()),
            // claude and hermes
            (Some("result"), _) => {
                d.text = e["result"].as_str().or(e["text"].as_str()).unwrap_or_default().trim().to_string();
                (d.used.tokens_in, d.used.tokens_out) = if e["usage"].is_object() { usage(&e["usage"]) } else { (e["tokens"]["input"].as_u64(), e["tokens"]["output"].as_u64()) };
                d.used.asks = e["permission_denials"].as_array().into_iter().flatten().map(|x| name(&x["tool_name"])).collect();
                let code = e["exit_code"].as_i64().filter(|c| *c != 0);
                if e["is_error"] == true || code.is_some() {
                    d.error = Some(if d.text.is_empty() { code.map_or_else(|| name(&e["subtype"]), |c| format!("exit code {c}")) } else { d.text.clone() });
                }
            }
            // agy: each step reports itself while active and once done
            (_, Some("step_update")) => {
                let s = &e["step_update"];
                if s["step_type"] == "tool" && s["state"] == "DONE" && steps.insert(s["step_index"].as_u64()) {
                    d.used.tools.push(name(&s["tool_name"]));
                }
                if s["step_type"] == "agent_response" {
                    said.push_str(s["text_delta"].as_str().unwrap_or_default());
                }
            }
            (_, Some("result")) => {
                let r = &e["result"];
                d.text = r["response"].as_str().unwrap_or_default().trim().to_string();
                (d.used.tokens_in, d.used.tokens_out) = usage(&r["usage"]);
                if let Some(s) = r["status"].as_str().filter(|s| *s != "SUCCESS") {
                    d.error = Some(format!("{s} {}", d.text).trim().to_string());
                }
            }
            _ => {}
        }
    }
    if d.text.is_empty() {
        d.text = said.trim().to_string();
    }
    // JSON lines but no event this file knows: plain text that holds some JSON, like an answer with a code block
    if d == Digest::default() {
        return Digest { text: plain(t), ..Default::default() };
    }
    d
}

/// input counts what was read from the cache too: claude names it cache_read_input_tokens and
/// cache_creation_input_tokens, agy cache_read_tokens
fn usage(u: &Value) -> (Option<u64>, Option<u64>) {
    if !u.is_object() {
        return (None, None);
    }
    let input = ["input_tokens", "cache_read_input_tokens", "cache_creation_input_tokens", "cache_read_tokens"].iter().filter_map(|k| u[k].as_u64()).reduce(|a, b| a + b);
    (input, u["output_tokens"].as_u64())
}

/// some agents end plain output with a session id line
fn plain(t: &str) -> String {
    match t.rsplit_once('\n') {
        Some((head, last)) if last.starts_with("session_id:") => head.trim().to_string(),
        _ => t.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_failure_printed_as_one_line_is_a_failure() {
        let claude = r#"{"type":"result","subtype":"error_max_turns","is_error":true,"usage":{"input_tokens":5,"output_tokens":2}}"#;
        let d = digest(claude);
        assert_eq!((d.error.as_deref(), d.used.tokens_in, d.text.as_str()), (Some("error_max_turns"), Some(5), ""));
        assert_eq!(digest(r#"{"type":"result","exit_code":2,"text":""}"#).error.as_deref(), Some("exit code 2"));
        assert_eq!(digest(r#"{"event":"result","result":{"status":"FAILED","response":"quota"}}"#).error.as_deref(), Some("FAILED quota"));
        // agy's one object answer keeps its own reading
        assert_eq!(digest(r#"{"status":"SUCCESS","response":"PONG"}"#), Digest { text: "PONG".into(), ..Default::default() });
    }

    // cut from real runs of "Run the shell command: echo hi. Then reply with only the word PONG." (14 Nov 2026)
    const CLAUDE: &str = r#"{"type":"system","subtype":"init","session_id":"s1"}
{"type":"assistant","message":{"content":[{"type":"tool_use","id":"t1","name":"Bash","input":{"command":"echo hi"}}],"usage":{"input_tokens":2}}}
{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"t1","content":"denied","is_error":true}]}}
{"type":"assistant","message":{"content":[{"type":"tool_use","id":"t2","name":"Bash","input":{"command":"echo hi"}}]}}
{"type":"assistant","message":{"content":[{"type":"text","text":"PONG"}]}}
{"type":"result","subtype":"success","result":"PONG","usage":{"input_tokens":6,"cache_creation_input_tokens":45854,"cache_read_input_tokens":125197,"output_tokens":266},"permission_denials":[{"tool_name":"Bash","tool_use_id":"t1"}]}"#;
    const HERMES: &str = r#"{"type": "system", "subtype": "init", "model": "", "session_id": ""}
{"type": "tool_use", "name": "terminal", "tool_call_id": "c1", "input": {"command": "echo hi"}}
{"type": "tool_result", "name": "terminal", "tool_call_id": "c1", "output": "hi", "is_error": false}
{"type": "text", "text": "\n\nPONG"}
{"type": "result", "session_id": "local-1", "exit_code": 0, "text": "PONG", "tokens": {"input": 47071, "output": 59, "total": 47130, "cache_read": 23491, "cache_write": 23574}}"#;
    const AGY: &str = r#"{"event": "init", "conversation_id": "a1", "init": {"tools": ["ask_custom_permission"]}}
{"event": "step_update", "step_update": {"step_index": 1, "state": "DONE", "step_type": "agent_response", "usage": {"input_tokens": 11762, "output_tokens": 64}}}
{"event": "step_update", "step_update": {"step_index": 2, "state": "ACTIVE", "step_type": "tool", "tool_name": "run_command"}}
{"event": "step_update", "step_update": {"step_index": 2, "state": "DONE", "step_type": "tool", "tool_name": "run_command"}}
{"event": "step_update", "step_update": {"step_index": 3, "state": "ACTIVE", "step_type": "agent_response", "text_delta": "PONG"}}
{"event": "result", "result": {"status": "SUCCESS", "response": "PONG\n", "usage": {"input_tokens": 13971, "output_tokens": 70, "thinking_tokens": 22, "cache_read_tokens": 9708, "total_tokens": 14041}}}"#;

    fn used(i: u64, o: u64, tools: &[&str], asks: &[&str]) -> Used {
        Used { tokens_in: Some(i), tokens_out: Some(o), tools: tools.iter().map(|s| s.to_string()).collect(), asks: asks.iter().map(|s| s.to_string()).collect() }
    }

    #[test]
    fn every_agent_stream_gives_the_same_shape() {
        assert_eq!(digest(CLAUDE), Digest { text: "PONG".into(), error: None, used: used(171_057, 266, &["Bash", "Bash"], &["Bash"]) });
        assert_eq!(digest(HERMES), Digest { text: "PONG".into(), error: None, used: used(47071, 59, &["terminal"], &[]) });
        assert_eq!(digest(AGY), Digest { text: "PONG".into(), error: None, used: used(23679, 70, &["run_command"], &[]) });
        // a failed run says so in every form
        assert_eq!(digest(&CLAUDE.replace(r#""subtype":"success","result":"PONG""#, r#""subtype":"error_max_turns","is_error":true"#)).error.as_deref(), Some("error_max_turns"));
        assert_eq!(digest(&HERMES.replace(r#""exit_code": 0, "text": "PONG""#, r#""exit_code": 2, "text": """#)).error.as_deref(), Some("exit code 2"));
        assert_eq!(digest(&AGY.replace("SUCCESS", "FAILED")).error.as_deref(), Some("FAILED PONG"));
        assert_eq!(digest(r#"{"error":"no key"}"#).error.as_deref(), Some("no key"));
    }

    #[test]
    fn a_single_answer_or_plain_text_still_reads() {
        let one = digest(r#"{"result":"The answer.","usage":{"input_tokens":10,"cache_read_input_tokens":6,"output_tokens":7}}"#);
        assert_eq!((one.text.as_str(), one.used.tokens_in, one.used.tokens_out), ("The answer.", Some(16), Some(7)));
        assert_eq!(digest("{\"response\": \"hi\"}").text, "hi");
        assert_eq!(digest("hello\n\nsession_id: x1"), Digest { text: "hello".into(), ..Default::default() });
        let block = "Here:\n{\"prompt\":\"p\"}\nbye";
        assert_eq!(digest(block).text, block);
        // a stream cut off before its result keeps what was said, and no step's running count passes as the total
        let cut = digest(&AGY.lines().take(5).collect::<Vec<_>>().join("\n"));
        assert_eq!((cut.text.as_str(), cut.used.tokens_in), ("PONG", None));
    }
}
