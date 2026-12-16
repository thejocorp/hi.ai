//! Rough words in, an agent-ready spec out (S130): the translate job of the job table (MiniMax first, a local model
//! next) turns a task into goal, context, constraints, acceptance, a size and open questions. The Board writes the
//! spec into a card's brief, which the person reads and edits before Start; the agent gets exactly that brief.

use crate::{agent::Config, agent::Files, route};
use serde::{Deserialize, Serialize};

const RULES: &str = include_str!("../data/helper/agent-spec.md");

#[derive(Deserialize, Serialize, Debug, Clone, Copy, PartialEq, Eq, Default)]
#[serde(rename_all = "kebab-case")]
pub enum Size {
    /// one small change in one place
    #[default]
    Direct,
    /// several files or parts, or a plan first
    MultiFile,
}

#[derive(Deserialize, Serialize, Debug, Clone, PartialEq)]
pub struct AgentSpec {
    pub goal: String,
    #[serde(default)]
    pub context: String,
    #[serde(default)]
    pub constraints: Vec<String>,
    #[serde(default)]
    pub acceptance: Vec<String>,
    #[serde(default)]
    pub size: Size,
    #[serde(default)]
    pub questions: Vec<String>,
}

impl AgentSpec {
    /// the brief the agent reads: each part under its name, empty parts left out
    pub fn brief(&self) -> String {
        let list = |name: &str, items: &[String]| {
            let items: Vec<String> = items.iter().map(|i| i.trim()).filter(|i| !i.is_empty()).map(|i| format!("- {i}")).collect();
            if items.is_empty() {
                String::new()
            } else {
                format!("\n\n{name}:\n{}", items.join("\n"))
            }
        };
        let context = if self.context.trim().is_empty() { String::new() } else { format!("\n\nContext: {}", self.context.trim()) };
        format!("Goal: {}{context}{}{}{}", self.goal.trim(), list("Constraints", &self.constraints), list("Acceptance", &self.acceptance), list("Questions to ask first", &self.questions))
    }
}

#[derive(Serialize, Debug)]
pub struct Translated {
    pub spec: AgentSpec,
    pub brief: String,
    /// the agent/model that translated, and its effort
    pub by: String,
    pub effort: Option<String>,
}

/// the spec of a task, from the model the translate job picks now
pub async fn translate(text: &str, files: &Files) -> Result<Translated, String> {
    let cfg = Config::load(&files.config)?;
    let choice = route::choice_now(&cfg, "translate").await.ok_or("hi.ai has no translate job.")?;
    let Some(pick) = choice.pick else {
        let why: Vec<String> = choice.skipped.iter().map(|s| format!("{}: {}", s.key.as_deref().unwrap_or(&s.candidate), s.reason)).collect();
        return Err(format!("No model can translate now. {}", why.join(" ")));
    };
    let spec = route::spec_of(&cfg, &pick)?;
    let s: AgentSpec = crate::idea::ask_json_with(&spec, RULES, &format!("The words to turn into a spec:\n{text}"), "translate", files).await?;
    if s.goal.trim().is_empty() {
        return Err("The answer has no goal.".into());
    }
    Ok(Translated { brief: s.brief(), spec: s, by: pick.key, effort: pick.effort })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_spec_reads_as_a_brief_without_empty_parts() {
        let s = AgentSpec {
            goal: "Fix the login.".into(),
            context: String::new(),
            constraints: vec!["No new dependency".into(), " ".into()],
            acceptance: vec!["cargo test passes".into()],
            size: Size::Direct,
            questions: vec![],
        };
        assert_eq!(s.brief(), "Goal: Fix the login.\n\nConstraints:\n- No new dependency\n\nAcceptance:\n- cargo test passes");
        let size: AgentSpec = serde_json::from_str(r#"{"goal": "g", "size": "multi-file"}"#).unwrap();
        assert_eq!(size.size, Size::MultiFile);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn the_translate_job_answers_with_a_spec_or_says_why_not() {
        let d = crate::agent::tests::tmp("translate");
        let files = Files { config: d.join("agents.json"), log: d.join("log.jsonl") };
        let none = translate("fix the login", &files).await.unwrap_err();
        assert!(none.starts_with("No model can translate now."), "{none}");
        let writer = d.join("writer");
        crate::write_script(&writer, "#!/bin/sh\necho '{\"goal\": \"Fix the login.\", \"acceptance\": [\"tests pass\"], \"size\": \"multi-file\", \"questions\": [\"Which login page?\"]}'\n");
        let cfg = serde_json::json!({"agents": [{"name": "mm", "command": [writer], "models": [{"name": "flash", "id": "MiniMax-M3.1-Flash"}]}]});
        std::fs::write(&files.config, cfg.to_string()).unwrap();
        let t = translate("fix the login", &files).await.unwrap();
        assert_eq!((t.by.as_str(), t.effort.as_deref(), t.spec.size), ("mm/flash", Some("low"), Size::MultiFile));
        assert!(t.brief.contains("Questions to ask first:\n- Which login page?"), "{}", t.brief);
    }
}
