//! The directory of CLI agents hi.ai knows: who makes each one, its licence and repo, what it is best at,
//! how to install it on each system, and how it takes a prompt. Facts come from each tool's own README or --help,
//! checked on 14 Nov 2026; a field the sources did not confirm is None, never a guess. claude, agy and hermes were
//! checked against their own --help; the flags of the others come from their official docs, gathered by a research agent.

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};

pub const CHECKED: &str = "14 Nov 2026";

#[derive(Serialize, Clone, Copy, PartialEq, Debug)]
#[serde(rename_all = "lowercase")]
pub enum Group {
    /// coding agents made by a model maker
    Maker,
    /// open source or bring-your-own-key agents
    Open,
    /// pipes and one-liners for the shell, not agents that edit a repo
    Shell,
}

#[derive(Serialize, Clone, Debug)]
pub struct Cli {
    pub bin: &'static str,
    pub name: &'static str,
    pub group: Group,
    pub maker: &'static str,
    pub licence: &'static str,
    pub repo: &'static str,
    pub best: &'static str,
    pub linux: Option<&'static str>,
    pub macos: Option<&'static str>,
    pub windows: Option<&'static str>,
    /// the prompt goes where <prompt> is
    pub oneshot: Option<&'static str>,
    /// the interactive command that takes the first message as its last argument: the agent holds it until it is
    /// ready (agy until its folder trust question is answered); typed into the terminal it can be lost
    pub seed: Option<&'static str>,
    pub resume: Option<&'static str>,
    pub plan: Option<&'static str>,
    /// the project instruction file it reads
    pub rules: Option<&'static str>,
    /// the folder its skills live in
    pub skills: Option<&'static str>,
    /// the file or folder its hooks are set in
    pub hooks: Option<&'static str>,
    /// whether the tool has lifecycle hooks (Some(false) when docs confirm it has none)
    pub has_hooks: Option<bool>,
    /// commands worth knowing inside a session
    pub tips: &'static [&'static str],
    /// state of the project when it matters (archived, dormant)
    pub note: &'static str,
    /// the marks of its "limit used up" message; empty when no real text has been captured
    #[serde(skip)]
    pub limit: &'static [Mark],
}

/// How a tool words that its limit is used up (S93): the words of the message and the words just before its reset
/// time. Both must be there before hi.ai believes it. Only texts that were captured from the tools are listed.
#[derive(Clone, Copy, Debug)]
pub struct Mark {
    /// lower case; matched on the text with its spaces and case flattened
    pub mark: &'static str,
    /// lower case; the reset time follows these words
    pub reset: &'static str,
    /// the time is a clock time ("1am", "09:20") and not a length of time ("1h48m18s")
    pub clock: bool,
}

const fn cli(bin: &'static str, name: &'static str, group: Group, maker: &'static str, licence: &'static str, repo: &'static str, best: &'static str) -> Cli {
    Cli {
        bin,
        name,
        group,
        maker,
        licence,
        repo,
        best,
        linux: None,
        macos: None,
        windows: None,
        oneshot: None,
        seed: None,
        resume: None,
        plan: None,
        rules: None,
        skills: None,
        hooks: None,
        has_hooks: None,
        tips: &[],
        note: "",
        limit: &[],
    }
}

pub fn all() -> Vec<Cli> {
    use Group::*;
    vec![
        Cli {
            linux: Some("curl -fsSL https://claude.ai/install.sh | bash"),
            macos: Some("brew install --cask claude-code"),
            windows: Some("winget install Anthropic.ClaudeCode"),
            oneshot: Some("claude -p \"<prompt>\""),
            resume: Some("claude --continue"),
            plan: Some("claude --permission-mode plan"),
            // https://code.claude.com/docs/en/skills and https://code.claude.com/docs/en/hooks
            rules: Some("CLAUDE.md"),
            skills: Some(".claude/skills"),
            hooks: Some(".claude/settings.local.json"),
            has_hooks: Some(true),
            tips: &["/plan", "/effort xhigh", "/compact <what to keep>", "/context", "claude --resume"],
            // captured from a session log of Claude Code, 7 Nov 2026
            limit: &[Mark { mark: "usage limit reached", reset: "continuing automatically at ", clock: true }],
            ..cli(
                "claude",
                "Claude Code",
                Maker,
                "Anthropic",
                "Proprietary",
                "https://github.com/anthropics/claude-code",
                "Deep multi-file changes, helpers that run in parallel, hooks and fine-grained permissions.",
            )
        },
        Cli {
            linux: Some("npm install -g @openai/codex"),
            macos: Some("brew install --cask codex"),
            windows: Some("powershell -ExecutionPolicy ByPass -c \"irm https://chatgpt.com/codex/install.ps1 | iex\""),
            oneshot: Some("codex exec \"<prompt>\""),
            resume: Some("codex resume --last"),
            plan: Some("codex --sandbox read-only"),
            // https://developers.openai.com/codex/skills and https://developers.openai.com/codex/hooks
            rules: Some("AGENTS.md"),
            skills: Some(".agents/skills"),
            hooks: Some("~/.codex/hooks.json"),
            has_hooks: Some(true),
            tips: &["/plan", "codex resume"],
            ..cli("codex", "Codex CLI", Maker, "OpenAI", "Apache-2.0", "https://github.com/openai/codex", "Lean on tokens; hands long jobs to cloud sandboxes.")
        },
        Cli {
            linux: Some("npm install -g @google/gemini-cli"),
            macos: Some("brew install gemini-cli"),
            windows: Some("npm install -g @google/gemini-cli"),
            oneshot: Some("gemini -p \"<prompt>\""),
            resume: Some("gemini --resume latest"),
            plan: Some("gemini --approval-mode=plan"),
            // https://geminicli.com/docs/cli/skills and https://geminicli.com/docs/hooks
            rules: Some("GEMINI.md"),
            skills: Some(".gemini/skills"),
            hooks: Some(".gemini/settings.json"),
            has_hooks: Some(true),
            // captured from a Google 429 answer in agy's conversation log, 15 Nov 2026 (the same backend answers Gemini CLI)
            limit: &[Mark { mark: "you have exhausted your capacity on this model", reset: "quota will reset after ", clock: false }],
            ..cli("gemini", "Gemini CLI", Maker, "Google", "Apache-2.0", "https://github.com/google-gemini/gemini-cli", "Open source agent for Gemini models with a large context window.")
        },
        Cli {
            oneshot: Some("agy -p \"<prompt>\""),
            seed: Some("agy -i"),
            resume: Some("agy --continue"),
            plan: Some("agy --mode plan"),
            // https://antigravity.google/docs
            rules: Some("AGENTS.md or GEMINI.md"),
            skills: Some(".agents/skills"),
            hooks: Some(".agents/hooks.json"),
            has_hooks: Some(true),
            tips: &["agy -i \"<prompt>\"", "agy --effort xhigh", "agy models", "/model"],
            // captured from agy's own error output (headless runs, 15 Nov 2026) and from its conversation log
            limit: &[
                Mark { mark: "individual quota reached", reset: "resets in ", clock: false },
                Mark { mark: "you have exhausted your capacity on this model", reset: "quota will reset after ", clock: false },
            ],
            ..cli("agy", "Antigravity CLI", Maker, "Google", "Proprietary", "https://antigravity.google", "One binary, many models (Gemini, Claude, open models), plan mode and headless runs.")
        },
        Cli {
            linux: Some("npm install -g @qwen-code/qwen-code@latest"),
            macos: Some("brew install qwen-code"),
            windows: Some("irm https://qwen-code-assets.oss-cn-hangzhou.aliyuncs.com/installation/install-qwen-standalone.ps1 | iex"),
            oneshot: Some("qwen -p \"<prompt>\""),
            resume: Some("qwen --continue"),
            plan: Some("qwen --approval-mode plan"),
            // https://qwenlm.github.io/qwen-code-docs and https://github.com/QwenLM/qwen-code
            rules: Some("QWEN.md"),
            skills: Some(".qwen/skills"),
            hooks: Some(".qwen/settings.json"),
            has_hooks: Some(true),
            ..cli("qwen", "Qwen Code", Maker, "Alibaba (Qwen)", "Apache-2.0", "https://github.com/QwenLM/qwen-code", "Open source agent tuned for Qwen Coder models.")
        },
        Cli {
            linux: Some("curl -LsSf https://mistral.ai/vibe/install.sh | bash"),
            macos: Some("curl -LsSf https://mistral.ai/vibe/install.sh | bash"),
            windows: Some("uv tool install mistral-vibe"),
            oneshot: Some("vibe -p \"<prompt>\""),
            resume: Some("vibe --continue"),
            plan: Some("vibe --plan"),
            // https://github.com/mistralai/mistral-vibe
            rules: Some("AGENTS.md"),
            skills: Some(".vibe/skills"),
            hooks: Some(".vibe/hooks.toml"),
            has_hooks: Some(true),
            ..cli("vibe", "Mistral Vibe", Maker, "Mistral AI", "Apache-2.0", "https://github.com/mistralai/mistral-vibe", "Small, fast agent for Mistral's Devstral models.")
        },
        Cli {
            linux: Some("curl -fsSL https://code.kimi.com/kimi-code/install.sh | bash"),
            macos: Some("curl -fsSL https://code.kimi.com/kimi-code/install.sh | bash"),
            windows: Some("irm https://code.kimi.com/kimi-code/install.ps1 | iex"),
            oneshot: Some("kimi -p \"<prompt>\""),
            resume: Some("kimi --continue"),
            plan: Some("kimi --plan"),
            // https://github.com/MoonshotAI/kimi-code and https://moonshotai.github.io/kimi-cli
            rules: Some("AGENTS.md"),
            skills: Some("~/.kimi-code/skills"),
            hooks: Some("~/.kimi-code/config.toml"),
            has_hooks: Some(true),
            note: "Successor of the archived Kimi CLI (MoonshotAI/kimi-cli).",
            ..cli("kimi", "Kimi Code CLI", Maker, "Moonshot AI", "MIT", "https://github.com/MoonshotAI/kimi-code", "Agent for Kimi models.")
        },
        Cli {
            linux: Some("curl -fsSL https://cli.kiro.dev/install | bash"),
            macos: Some("curl -fsSL https://cli.kiro.dev/install | bash"),
            windows: Some("irm 'https://cli.kiro.dev/install.ps1' | iex"),
            oneshot: Some("kiro-cli chat --no-interactive \"<prompt>\""),
            resume: Some("kiro-cli chat --resume"),
            plan: Some("/plan in the session"),
            // https://kiro.dev/docs/cli
            rules: Some(".kiro/steering/*.md and AGENTS.md"),
            skills: Some(".kiro/skills"),
            hooks: Some(".kiro/hooks/*.json"),
            has_hooks: Some(true),
            note: "Successor of the Amazon Q Developer CLI.",
            ..cli("kiro-cli", "Kiro CLI", Maker, "AWS", "Proprietary", "https://kiro.dev", "Spec-driven work and AWS integration.")
        },
        Cli {
            linux: Some("npm install -g @github/copilot"),
            macos: Some("brew install copilot-cli"),
            windows: Some("npm install -g @github/copilot"),
            oneshot: Some("copilot -p \"<prompt>\""),
            resume: Some("copilot --continue"),
            plan: Some("copilot --plan"),
            // https://docs.github.com/en/copilot
            rules: Some(".github/copilot-instructions.md and AGENTS.md"),
            skills: Some(".github/skills"),
            hooks: Some(".github/hooks/*.json"),
            has_hooks: Some(true),
            ..cli(
                "copilot",
                "GitHub Copilot CLI",
                Maker,
                "GitHub",
                "Proprietary",
                "https://github.com/github/copilot-cli",
                "The Copilot coding agent in the terminal, tied to GitHub issues and pull requests.",
            )
        },
        Cli {
            linux: Some("curl https://cursor.com/install -fsS | bash"),
            macos: Some("curl https://cursor.com/install -fsS | bash"),
            windows: Some("irm 'https://cursor.com/install?win32=true' | iex"),
            oneshot: Some("cursor-agent -p \"<prompt>\""),
            resume: Some("cursor-agent --continue"),
            plan: Some("cursor-agent --plan"),
            // https://cursor.com/docs/cli and https://cursor.com/docs/agent
            rules: Some(".cursor/rules and AGENTS.md"),
            skills: Some(".cursor/skills"),
            hooks: Some(".cursor/hooks.json"),
            has_hooks: Some(true),
            note: "Also installs the shorter command agent.",
            ..cli("cursor-agent", "Cursor CLI", Maker, "Anysphere (Cursor)", "Proprietary", "https://cursor.com/cli", "Cursor's agent outside the editor, with its models and rules.")
        },
        Cli {
            linux: Some("curl -fsSL https://hermes-agent.nousresearch.com/install.sh | bash"),
            macos: Some("curl -fsSL https://hermes-agent.nousresearch.com/install.sh | bash"),
            oneshot: Some("hermes chat --oneshot -q \"<prompt>\""),
            // typed, the Enter is lost while Hermes starts its gateway (14 Nov)
            seed: Some("hermes chat -q"),
            resume: Some("hermes --continue"),
            plan: Some("/plan in the session"),
            // https://hermes-agent.nousresearch.com and https://github.com/NousResearch/hermes-agent
            rules: Some("AGENTS.md"),
            skills: Some("~/.hermes/skills"),
            hooks: Some("~/.hermes/config.yaml"),
            has_hooks: Some(true),
            tips: &["hermes -r <name>", "/compress", "/verbose new", "/skills"],
            ..cli(
                "hermes",
                "Hermes Agent",
                Open,
                "Nous Research",
                "MIT",
                "https://github.com/NousResearch/hermes-agent",
                "Long-lived agent with skills, profiles and saved sessions; runs many agents side by side.",
            )
        },
        Cli {
            linux: Some("curl -fsSL https://opencode.ai/v2/install | bash"),
            macos: Some("brew install anomalyco/tap/opencode-v2"),
            windows: Some("npm i -g @opencode/cli@latest"),
            oneshot: Some("opencode run \"<prompt>\""),
            // checked live 2.0.32, 14 Nov: --prompt sends the task as soon as the session is up
            seed: Some("opencode --prompt"),
            resume: Some("opencode --continue"),
            // 2.0.32 has --agent only on `run`; in a session Shift+Tab switches the agent
            plan: Some("opencode run --agent plan \"<prompt>\""),
            // https://opencode.ai/docs
            rules: Some("AGENTS.md"),
            skills: Some(".opencode/skills"),
            ..cli(
                "opencode",
                "OpenCode",
                Open,
                "Anomaly (formerly SST)",
                "MIT",
                "https://github.com/anomalyco/opencode",
                "Most used open source terminal agent; 75+ model providers, bring your own key.",
            )
        },
        // README and `atomic-agent run --help` at commit 1c5eacc (0.7.0), 14 Nov 2026: the installer ships a single
        // binary with its own Node; Node 25.7 or newer is only for running it from source
        Cli {
            linux: Some("curl -fsSL https://atomicagent.io/install | sh"),
            macos: Some("curl -fsSL https://atomicagent.io/install | sh"),
            windows: Some("irm https://atomicagent.io/install.ps1 | iex"),
            oneshot: Some("echo \"<prompt>\" | atomic-agent run"),
            // https://github.com/AtomicBot-ai/atomic-agent (src/runtime/project-instructions.ts, hooks.json)
            rules: Some("AGENTS.md"),
            hooks: Some("~/.atomic-agent/hooks.json"),
            has_hooks: Some(true),
            ..cli(
                "atomic-agent",
                "Atomic Agent",
                Open,
                "Atomic Bot",
                "MIT",
                "https://github.com/AtomicBot-ai/atomic-agent",
                "Local-first agent: its loop and memory stay on this computer, and it runs open models here with its own llama.cpp build.",
            )
        },
        Cli {
            linux: Some("curl -fsSL https://install.openhands.dev/install.sh | sh"),
            macos: Some("curl -fsSL https://install.openhands.dev/install.sh | sh"),
            windows: Some("uv tool install openhands --python 3.12"),
            oneshot: Some("openhands --headless -t \"<prompt>\""),
            resume: Some("openhands --resume --last"),
            // https://docs.openhands.dev
            rules: Some("AGENTS.md"),
            skills: Some(".agents/skills"),
            hooks: Some(".openhands/hooks.json"),
            has_hooks: Some(true),
            ..cli(
                "openhands",
                "OpenHands CLI",
                Open,
                "OpenHands",
                "MIT",
                "https://github.com/OpenHands/OpenHands-CLI",
                "Open platform for software agents; can drive other agents through the Agent Client Protocol.",
            )
        },
        Cli {
            linux: Some("curl -fsSL https://github.com/aaif-goose/goose/releases/download/stable/download_cli.sh | bash"),
            macos: Some("curl -fsSL https://github.com/aaif-goose/goose/releases/download/stable/download_cli.sh | bash"),
            oneshot: Some("goose run -t \"<prompt>\""),
            resume: Some("goose session --resume"),
            // https://github.com/aaif-goose/goose/blob/main/documentation/docs/guides/context-engineering/using-skills.md and hooks.md
            rules: Some(".goosehints and AGENTS.md"),
            skills: Some(".agents/skills"),
            hooks: Some(".agents/plugins"),
            has_hooks: Some(true),
            ..cli(
                "goose",
                "Goose",
                Open,
                "Agentic AI Foundation (from Block)",
                "Apache-2.0",
                "https://github.com/aaif-goose/goose",
                "Extensible with MCP servers and hooks; switches models mid-session.",
            )
        },
        Cli {
            linux: Some("npm install -g @charmland/crush"),
            macos: Some("brew install charmbracelet/tap/crush"),
            windows: Some("winget install charmbracelet.crush"),
            oneshot: Some("crush run \"<prompt>\""),
            // https://github.com/charmbracelet/crush/blob/main/README.md and docs/hooks/README.md
            rules: Some("CRUSH.md or AGENTS.md"),
            skills: Some("~/.config/crush/skills"),
            hooks: Some("~/.config/crush/crushrc"),
            has_hooks: Some(true),
            ..cli("crush", "Crush", Open, "Charm", "FSL-1.1-MIT", "https://github.com/charmbracelet/crush", "Fast single Go binary with LSP and MCP built in and a polished terminal UI.")
        },
        Cli {
            linux: Some("curl -fsSL https://ampcode.com/install.sh | bash"),
            macos: Some("curl -fsSL https://ampcode.com/install.sh | bash"),
            windows: Some("npm install -g @ampcode/cli"),
            oneshot: Some("amp -x \"<prompt>\""),
            resume: Some("amp threads continue"),
            // https://ampcode.com/manual
            rules: Some("AGENTS.md"),
            skills: Some(".agents/skills"),
            hooks: Some(".amp/plugins"),
            has_hooks: Some(true),
            ..cli("amp", "Amp", Open, "Sourcegraph", "Proprietary", "https://ampcode.com", "Shared team threads and deep codebase search.")
        },
        Cli {
            linux: Some("curl -fsSL https://pi.dev/install.sh | sh"),
            macos: Some("curl -fsSL https://pi.dev/install.sh | sh"),
            windows: Some("powershell -c \"irm https://pi.dev/install.ps1 | iex\""),
            oneshot: Some("pi -p \"<prompt>\""),
            resume: Some("pi --continue"),
            // https://github.com/earendil-works/pi/blob/main/packages/coding-agent/docs/skills.md and docs/extensions.md
            rules: Some("AGENTS.md"),
            skills: Some(".agents/skills"),
            hooks: Some(".pi/extensions"),
            has_hooks: Some(true),
            ..cli("pi", "Pi", Open, "Earendil", "MIT", "https://github.com/earendil-works/pi", "Minimal agent that is easy to read and change.")
        },
        Cli {
            linux: Some("npm i -g cline"),
            macos: Some("npm i -g cline"),
            windows: Some("npm i -g cline"),
            oneshot: Some("cline --json \"<prompt>\""),
            plan: Some("cline --plan"),
            // https://docs.cline.bot
            rules: Some(".clinerules and AGENTS.md"),
            skills: Some(".cline/skills"),
            hooks: Some(".clinerules/hooks"),
            has_hooks: Some(true),
            ..cli("cline", "Cline CLI", Open, "Cline", "Apache-2.0", "https://github.com/cline/cline", "The Cline agent as a CLI and SDK, outside the editor.")
        },
        Cli {
            linux: Some("npm install -g @kilocode/cli"),
            macos: Some("brew install Kilo-Org/tap/kilo"),
            windows: Some("npm install -g @kilocode/cli"),
            oneshot: Some("kilo run \"<prompt>\""),
            resume: Some("kilo --continue"),
            plan: Some("kilo --agent plan"),
            // https://kilo.ai/docs and https://github.com/Kilo-Org/kilocode
            rules: Some("AGENTS.md"),
            skills: Some("~/.kilo/skills"),
            ..cli("kilo", "Kilo CLI", Open, "Kilo Code", "MIT", "https://github.com/Kilo-Org/kilocode", "Agent with many providers and modes (architect, code, debug).")
        },
        Cli {
            linux: Some("npm i -g @continuedev/cli"),
            macos: Some("npm i -g @continuedev/cli"),
            windows: Some("npm i -g @continuedev/cli"),
            oneshot: Some("cn -p \"<prompt>\""),
            resume: Some("cn --resume"),
            plan: Some("cn --readonly"),
            // https://docs.continue.dev and https://github.com/continuedev/continue
            rules: Some("AGENTS.md and .continue/rules"),
            skills: Some(".continue/skills"),
            hooks: Some(".continue/settings.json"),
            has_hooks: Some(true),
            ..cli("cn", "Continue CLI", Open, "Continue", "Apache-2.0", "https://github.com/continuedev/continue", "Open source agent whose checks also run in CI.")
        },
        Cli {
            linux: Some("npm install -g @augmentcode/auggie@latest"),
            macos: Some("npm install -g @augmentcode/auggie@latest"),
            windows: Some("npm install -g @augmentcode/auggie@latest"),
            oneshot: Some("auggie --print \"<prompt>\""),
            resume: Some("auggie --continue"),
            plan: Some("/plan in the session"),
            // https://docs.augmentcode.com
            rules: Some("AGENTS.md"),
            skills: Some(".augment/skills"),
            hooks: Some(".augment/settings.json"),
            has_hooks: Some(true),
            ..cli("auggie", "Auggie", Open, "Augment Code", "Proprietary", "https://github.com/augmentcode/auggie", "Augment's context engine for large codebases in the terminal.")
        },
        Cli {
            linux: Some("curl -fsSL https://app.factory.ai/cli | sh"),
            macos: Some("curl -fsSL https://app.factory.ai/cli | sh"),
            windows: Some("irm https://app.factory.ai/cli/windows | iex"),
            oneshot: Some("droid exec \"<prompt>\""),
            resume: Some("droid --resume"),
            plan: Some("droid exec --use-spec \"<prompt>\""),
            // https://docs.factory.ai
            rules: Some("AGENTS.md"),
            skills: Some(".factory/skills"),
            hooks: Some(".factory/hooks.json"),
            has_hooks: Some(true),
            note: "droid exec is read-only unless --auto low, medium or high is given.",
            ..cli("droid", "Factory Droid", Open, "Factory", "Proprietary", "https://factory.ai", "Agents for whole tasks, from ticket to pull request.")
        },
        Cli {
            linux: Some("python -m pip install aider-install && aider-install"),
            macos: Some("python -m pip install aider-install && aider-install"),
            windows: Some("python -m pip install aider-install && aider-install"),
            oneshot: Some("aider --message \"<prompt>\""),
            resume: Some("aider --restore-chat-history"),
            plan: Some("aider --chat-mode ask"),
            // https://aider.chat/docs (uses --read CONVENTIONS.md / --lint-cmd / --test-cmd; no skills or lifecycle hooks)
            has_hooks: Some(false),
            note: "Last commit 22 May 2026.",
            ..cli("aider", "Aider", Open, "Aider", "Apache-2.0", "https://github.com/Aider-AI/aider", "Git-first pair programmer with a repo map; works well with local models.")
        },
        Cli {
            linux: Some("pip install mini-swe-agent"),
            macos: Some("pip install mini-swe-agent"),
            windows: Some("pip install mini-swe-agent"),
            oneshot: Some("mini -t \"<prompt>\" -y --exit-immediately"),
            // https://mini-swe-agent.com (YAML prompt configs via -c; no skills or CLI hooks)
            has_hooks: Some(false),
            ..cli(
                "mini",
                "mini-swe-agent",
                Open,
                "SWE-agent team (Princeton, Stanford)",
                "MIT",
                "https://github.com/SWE-agent/mini-swe-agent",
                "A 100-line agent that fixes GitHub issues with bash only; good for research and benchmarks.",
            )
        },
        Cli {
            linux: Some("curl -sL https://plandex.ai/install.sh | bash"),
            macos: Some("curl -sL https://plandex.ai/install.sh | bash"),
            oneshot: Some("plandex tell \"<prompt>\""),
            // https://github.com/plandex-ai/plandex (plan-and-apply CLI; no skills or hooks)
            has_hooks: Some(false),
            note: "No commit since 3 Oct 2025.",
            ..cli("plandex", "Plandex", Open, "Plandex", "MIT", "https://github.com/plandex-ai/plandex", "Large multi-step plans with changes kept in a sandbox until you apply them.")
        },
        Cli {
            linux: Some("curl -fsSL https://openclaw.ai/install.sh | bash"),
            macos: Some("curl -fsSL https://openclaw.ai/install.sh | bash"),
            windows: Some("iwr -useb https://openclaw.ai/install.ps1 | iex"),
            oneshot: Some("openclaw agent --message \"<prompt>\""),
            resume: Some("openclaw resume"),
            // https://docs.openclaw.ai/tools/skills and https://docs.openclaw.ai/automation/hooks
            rules: Some("AGENTS.md"),
            skills: Some(".agents/skills"),
            hooks: Some("~/.openclaw/openclaw.json"),
            has_hooks: Some(true),
            note: "A personal assistant across chat apps and devices, not only a coding agent.",
            ..cli("openclaw", "OpenClaw", Open, "OpenClaw", "MIT", "https://github.com/openclaw/openclaw", "Personal agent that acts across apps and platforms.")
        },
        Cli {
            linux: Some("curl -fsSL https://raw.githubusercontent.com/danielmiessler/fabric/main/scripts/installer/install.sh | bash"),
            macos: Some("curl -fsSL https://raw.githubusercontent.com/danielmiessler/fabric/main/scripts/installer/install.sh | bash"),
            oneshot: Some("cat notes.txt | fabric -p <pattern>"),
            // https://github.com/danielmiessler/Fabric (Unix pipe CLI with patterns; no skills or hooks)
            has_hooks: Some(false),
            ..cli("fabric", "Fabric", Shell, "Daniel Miessler", "MIT", "https://github.com/danielmiessler/Fabric", "Reusable prompt patterns chained with Unix pipes.")
        },
        Cli {
            linux: Some("uv tool install llm"),
            macos: Some("brew install llm"),
            windows: Some("pip install llm"),
            oneshot: Some("llm \"<prompt>\""),
            // https://llm.datasette.io (Python CLI with templates and pluggy plugins; no lifecycle hooks config)
            has_hooks: Some(false),
            ..cli("llm", "LLM", Shell, "Simon Willison", "Apache-2.0", "https://github.com/simonw/llm", "Any model from the shell; every prompt and answer logged to SQLite.")
        },
        Cli {
            linux: Some("pip install shell-gpt"),
            macos: Some("pip install shell-gpt"),
            windows: Some("pip install shell-gpt"),
            oneshot: Some("sgpt \"<prompt>\""),
            // https://github.com/TheR1D/shell_gpt (uses roles/functions; no Agent Skills or hooks)
            has_hooks: Some(false),
            ..cli("sgpt", "ShellGPT", Shell, "TheR1D", "MIT", "https://github.com/TheR1D/shell_gpt", "Shell commands and quick answers from a prompt.")
        },
        Cli {
            linux: Some("cargo install aichat"),
            macos: Some("brew install aichat"),
            windows: Some("cargo install aichat"),
            // https://github.com/sigoden/aichat (uses roles/agents/functions; no lifecycle hooks config)
            has_hooks: Some(false),
            ..cli("aichat", "AIChat", Shell, "sigoden", "MIT or Apache-2.0", "https://github.com/sigoden/aichat", "Chat, shell assistant and simple RAG in one Rust binary.")
        },
    ]
}

/// retired tools named in older lists, with where they went
pub const RETIRED: &[(&str, &str)] =
    &[("Kimi CLI (kimi-cli)", "archived; use Kimi Code CLI"), ("Amazon Q Developer CLI (q)", "replaced by Kiro CLI"), ("Mods (Charm)", "archived; Charm builds Crush now")];

/// What the Workspace's action bar types into a running session. Checked 14 Nov 2026 against each tool itself:
/// claude's built-in command list, hermes_cli/commands.py and its Ctrl+C handler, `agy changelog`, codex's slash
/// command table at its release tag, gemini's and opencode's installed code. Agents not listed get no buttons until
/// someone checks theirs; a command an agent lacks is None and its button stays off.
#[derive(Serialize, Debug)]
pub struct Keys {
    /// typed without Enter: the person writes the task after it
    pub plan: Option<&'static str>,
    pub compact: &'static str,
    /// key sequence pressed directly when /compact + Enter misbehaves (opencode)
    pub compact_key: Option<&'static str>,
    pub context: Option<&'static str>,
    /// the side question command; the question follows it and stays out of the main conversation. None: the page
    /// opens a second session with the question instead
    pub side: Option<&'static str>,
    /// the keys that stop the turn that runs now, one press per character
    pub interrupt: &'static str,
    /// asked before the interrupt key when it can also end the session
    pub interrupt_ask: Option<&'static str>,
    /// where each key above was read, with the version and the date (S71); an agent whose keys are not checked has none,
    /// so the page shows no macro for it
    pub checked: &'static str,
}

pub fn keys(bin: &str) -> Option<Keys> {
    let (plan, context, side) = (Some("/plan "), Some("/context"), Some("/btw "));
    match bin {
        "claude" => Some(Keys {
            plan,
            compact: "/compact",
            compact_key: None,
            context,
            side,
            interrupt: "\x1b",
            interrupt_ask: None,
            checked: "Claude Code 2.1.325, its commands reference and interactive mode pages (code.claude.com/docs), 14 Nov 2026",
        }),
        "agy" => Some(Keys {
            plan,
            compact: "/compact",
            compact_key: None,
            context,
            side,
            interrupt: "\x1b",
            interrupt_ask: None,
            checked: "agy 1.5.8, the changelog inside the program (/plan, /compact, /context, /btw) and its \"esc to cancel\" hint, 14 Nov 2026",
        }),
        // hermes: Ctrl+C stops a running turn, but closes an idle session
        "hermes" => Some(Keys {
            plan,
            compact: "/compress",
            compact_key: None,
            context,
            side,
            interrupt: "\x03",
            interrupt_ask: Some("Ctrl+C stops hermes while it works. If it is idle, it closes the session (hermes -c brings it back). Send it?"),
            checked: "Hermes Agent 0.23.1, its command table hermes_cli/commands.py (/plan writes a plan file and runs nothing, /compress, /btw, /context), 14 Nov 2026",
        }),
        // codex has no /context; /status shows the session's token usage
        "codex" => Some(Keys {
            plan,
            compact: "/compact",
            compact_key: None,
            context: Some("/status"),
            side,
            interrupt: "\x1b",
            interrupt_ask: None,
            checked: "Codex CLI 0.163.0, its slash command table codex-rs/tui/src/slash_command.rs at tag rust-v0.163.0 (/plan with text, /compact, /status with token usage, /btw with the question) and its Esc interrupt key, 14 Nov 2026",
        }),
        // gemini's /plan sends the text after it as the prompt; it has no side question command
        "gemini" => Some(Keys {
            plan,
            compact: "/compress",
            compact_key: None,
            context: Some("/stats"),
            side: None,
            interrupt: "\x1b",
            interrupt_ask: None,
            checked: "Gemini CLI 0.64.0, its installed command definitions (/plan with a prompt, /compress, /stats) and its \"esc to cancel\" hint, 14 Nov 2026",
        }),
        // opencode: no /plan (Shift+Tab switches the agent) and no context command; one Esc only arms the interrupt
        "opencode" => Some(Keys {
            plan: None,
            compact: "/compact",
            compact_key: Some("\x18c"),
            context: None,
            side,
            interrupt: "\x1b\x1b",
            interrupt_ask: None,
            checked: "OpenCode 2.0.32, the command table in the installed program (/compact, /btw) and live runs: ctrl+x c checked live 15 Nov 2026, /compact + Enter is wrong on a session without messages; the first Esc shows \"esc again to interrupt\", a second one stops the turn, both in one write do not, 14 Nov 2026",
        }),
        // pi: no plan mode and no side question command; /session prints the session's token totals
        "pi" => Some(Keys {
            plan: None,
            compact: "/compact",
            compact_key: None,
            context: Some("/session"),
            side: None,
            interrupt: "\x1b",
            interrupt_ask: None,
            checked: "Pi 1.3.0, its shipped docs slash-commands.md and keybindings.md (/compact, /session with token totals, app.interrupt is Esc), 14 Nov 2026",
        }),
        _ => None,
    }
}

/// Context window for agy's models, keyed by model prefix.
// shortcut: fixed prefix table for Gemini 3 and 4 (1,048,576 tokens as agy /context prints "1.0M"); upgrade when agy writes the window in its transcript or adds models with another size
pub fn agy_window(model: &str) -> Option<u64> {
    const WINDOWS: &[(&str, u64)] = &[("gemini-3", 1_048_576), ("gemini-4", 1_048_576)];
    let low = model.to_ascii_lowercase();
    WINDOWS.iter().find(|(prefix, _)| low.starts_with(prefix)).map(|(_, w)| *w)
}

/// How hi.ai starts an agent in plan, build or review mode (S94). Checked 15 Nov 2026 against each tool's `--help`
/// (and Pi's shipped docs); agents without a start flag keep `None` with a plain line telling what to do inside the
/// session. Every other catalogue agent is unchecked and gets `None` from `modes()`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Modes {
    Flags { plan: &'static [&'static str], build: &'static [&'static str], review: &'static [&'static str], checked: &'static str },
    None { line: &'static str, checked: &'static str },
}

impl Modes {
    pub fn flags(self, mode: &str) -> Option<&'static [&'static str]> {
        match self {
            Self::Flags { plan, build, review, .. } => match mode {
                "plan" => Some(plan),
                "build" => Some(build),
                "review" => Some(review),
                _ => None,
            },
            Self::None { .. } => None,
        }
    }

    #[cfg(test)]
    fn checked(self) -> &'static str {
        match self {
            Self::Flags { checked, .. } | Self::None { checked, .. } => checked,
        }
    }
}

pub fn modes(bin: &str) -> Option<Modes> {
    match bin {
        "claude" => Some(Modes::Flags {
            plan: &["--permission-mode", "plan"],
            build: &["--permission-mode", "acceptEdits"],
            review: &["--permission-mode", "plan"],
            checked: "Claude Code 2.1.325, claude --help, 15 Nov 2026",
        }),
        "codex" => Some(Modes::Flags {
            plan: &["--sandbox", "read-only"],
            build: &["--sandbox", "workspace-write", "--ask-for-approval", "on-request"],
            review: &["--sandbox", "read-only"],
            checked: "Codex CLI 0.163.0, codex --help, 15 Nov 2026",
        }),
        "gemini" => Some(Modes::Flags {
            plan: &["--approval-mode", "plan"],
            build: &["--approval-mode", "auto_edit"],
            review: &["--approval-mode", "plan"],
            checked: "Gemini CLI 0.64.0, gemini --help, 15 Nov 2026",
        }),
        "agy" => Some(Modes::Flags { plan: &["--mode", "plan"], build: &["--mode", "accept-edits"], review: &["--mode", "plan"], checked: "agy 1.5.9, agy --help, 15 Nov 2026" }),
        "pi" => Some(Modes::Flags { plan: &["--tools", "read,grep,find,ls"], build: &[], review: &["--tools", "read,grep,find,ls"], checked: "Pi 1.3.0, pi --help and its docs, 15 Nov 2026" }),
        "hermes" => Some(Modes::None { line: "Hermes has no start mode. Inside the session /plan writes a plan.", checked: "Hermes Agent 0.21.6, hermes --help and hermes chat --help, 15 Nov 2026" }),
        "opencode" => Some(Modes::None { line: "opencode has no start mode. Inside the session Shift+Tab switches its agent.", checked: "OpenCode 2.0.32, opencode --help, 15 Nov 2026" }),
        _ => None,
    }
}

/// Plain sentence when `bin` has no start mode (`None` variant or unchecked agent).
pub fn mode_none_line(bin: &str) -> String {
    match modes(bin) {
        Some(Modes::None { line, .. }) => line.to_string(),
        _ => {
            let name = find(bin).map_or(bin, |c| c.name);
            format!("hi.ai has not checked a start mode for {name}.")
        }
    }
}

fn display_mode(bin: &str, args: &[&str]) -> String {
    if args.is_empty() {
        format!("{bin} (no flag)")
    } else {
        format!("{bin} {}", args.join(" "))
    }
}

fn modes_json(bin: &str, name: &str) -> Value {
    match modes(bin) {
        Some(Modes::Flags { plan, build, review, checked }) => json!({
            "plan": display_mode(bin, plan),
            "build": display_mode(bin, build),
            "review": display_mode(bin, review),
            "checked": checked,
        }),
        Some(Modes::None { line, .. }) => json!({ "none": line }),
        None => json!({ "none": format!("hi.ai has not checked a start mode for {name}.") }),
    }
}

pub const MAX_MODELS: usize = 3000;

/// How an agent prints its available model ids (S77). Checked 16 Nov 2026 against each tool's `--help` and a live
/// run; only tools that have such a command are listed here.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ModelsFormat {
    /// First whitespace-separated word of each line, skipping lines that start with a word in `skip`.
    FirstWord { skip: &'static [&'static str] },
    /// Table with `provider` and `model` in columns 1 and 2 joined with `/`, skipping the header row.
    ProviderModelTable,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct ModelsCmd {
    pub args: &'static [&'static str],
    pub format: ModelsFormat,
    pub checked: &'static str,
}

pub fn models_cmd(bin: &str) -> Option<ModelsCmd> {
    match bin {
        "opencode" => Some(ModelsCmd { args: &["models"], format: ModelsFormat::FirstWord { skip: &["Fetching", "Error"] }, checked: "opencode models --help and a live run (6.4 s), 16 Nov 2026" }),
        "crush" => Some(ModelsCmd { args: &["models"], format: ModelsFormat::FirstWord { skip: &["Fetching", "Error"] }, checked: "crush models --help and a live run (1772 lines), 16 Nov 2026" }),
        "pi" => Some(ModelsCmd { args: &["--list-models"], format: ModelsFormat::ProviderModelTable, checked: "pi --help and pi --list-models live run, 16 Nov 2026" }),
        "agy" => {
            Some(ModelsCmd { args: &["models"], format: ModelsFormat::FirstWord { skip: &["Fetching", "Error"] }, checked: "agy models --help and live runs (signed in and signed out), 16 Nov 2026" })
        }
        // shortcut: cursor-agent models signed-in output was not seen (signed out only); assumes first word per line, update once seen signed in
        "cursor-agent" => {
            Some(ModelsCmd { args: &["models"], format: ModelsFormat::FirstWord { skip: &["Fetching", "Error"] }, checked: "cursor-agent models --help and a signed-out run, 16 Nov 2026" })
        }
        _ => None,
    }
}

fn has_skip_prefix(line: &str, skip: &[&str]) -> bool {
    skip.iter().any(|p| line.strip_prefix(p).is_some_and(|rest| rest.is_empty() || rest.starts_with([' ', '\t', ':', '.'])))
}

/// Parses model ids from a command's stdout: trimmed, no empty ids, no duplicates, order kept, at most 3000.
pub fn parse_models(cmd: &ModelsCmd, out: &str) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut ids = Vec::new();
    // a table counts only below its header: pi prints "No models available. ..." without one
    let mut header_seen = false;
    for raw in out.lines() {
        let line = raw.trim();
        if line.is_empty() {
            continue;
        }
        let id = match cmd.format {
            ModelsFormat::FirstWord { skip } => {
                if has_skip_prefix(line, skip) {
                    continue;
                }
                let Some(word) = line.split_whitespace().next() else {
                    continue;
                };
                word.to_string()
            }
            ModelsFormat::ProviderModelTable => {
                if has_skip_prefix(line, &["Fetching", "Error"]) {
                    continue;
                }
                let mut cols = line.split_whitespace();
                let (Some(provider), Some(model)) = (cols.next(), cols.next()) else {
                    continue;
                };
                if provider.eq_ignore_ascii_case("provider") && model.eq_ignore_ascii_case("model") {
                    header_seen = true;
                    continue;
                }
                if !header_seen || provider.chars().all(|c| matches!(c, '-' | '─' | '=')) {
                    continue;
                }
                format!("{provider}/{model}")
            }
        };
        if id.is_empty() || !seen.insert(id.clone()) {
            continue;
        }
        ids.push(id);
        if ids.len() >= MAX_MODELS {
            break;
        }
    }
    ids
}

pub fn find(bin: &str) -> Option<Cli> {
    all().into_iter().find(|c| c.bin == bin)
}

/// the install command for the system the person picked on Setup
pub fn install_for(c: &Cli, f: crate::setup::Family) -> Option<&'static str> {
    use crate::setup::Family::*;
    match f {
        MacOs => c.macos,
        Windows => c.windows,
        Linux | Debian | Ubuntu | Arch | Fedora => c.linux,
        Other => None,
    }
}

/// What an agent's Linux install line needs besides curl, read from each official install script on 14 Nov 2026
/// (fetched, not run). "" its own program; "uv" its installer fetches its own Python; "node" Node.js and npm;
/// "pip" Python with pip. None: not checked. A person with nothing installed starts with the first kind.
pub fn needs(bin: &str) -> Option<&'static str> {
    match bin {
        "claude" | "kiro-cli" | "cursor-agent" | "opencode" | "openhands" | "goose" | "amp" | "droid" => Some(""),
        "hermes" | "vibe" => Some("uv"),
        "pi" | "codex" | "gemini" | "qwen" | "copilot" | "crush" | "cline" | "kilo" | "cn" | "auggie" => Some("node"),
        "aider" | "mini" | "sgpt" => Some("pip"),
        _ => None,
    }
}

/// the same in words for the Setup page
pub fn needs_line(bin: &str) -> Option<&'static str> {
    Some(match needs(bin)? {
        "" => "Its installer brings its own program; it needs only curl.",
        "uv" => "Its installer fetches its own Python; it needs only curl.",
        "node" => "Needs Node.js and npm first.",
        _ => "Needs Python with pip first.",
    })
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PlacesOverride {
    #[serde(default)]
    pub rules: Option<String>,
    #[serde(default)]
    pub skills: Option<String>,
    #[serde(default)]
    pub hooks: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct ResolvedAgentPlaces {
    pub rules: Option<String>,
    pub skills: Option<String>,
    pub hooks: Option<String>,
    pub has_hooks: Option<bool>,
    pub own_rules: bool,
    pub own_skills: bool,
    pub own_hooks: bool,
}

pub fn places_path() -> PathBuf {
    crate::agent::config_dir().join("agent-places.json")
}

pub fn check_places(m: HashMap<String, PlacesOverride>) -> Result<HashMap<String, PlacesOverride>, String> {
    for (agent, p) in &m {
        if agent.trim().is_empty() {
            return Err("agent name cannot be empty".into());
        }
        for (field, val) in [("rules", &p.rules), ("skills", &p.skills), ("hooks", &p.hooks)] {
            if let Some(v) = val {
                if v.trim().is_empty() || v.starts_with(' ') || v.ends_with(' ') {
                    return Err(format!("{agent}.{field} cannot be empty or have leading/trailing whitespace"));
                }
            }
        }
    }
    Ok(m)
}

pub fn load_places(path: &Path) -> (HashMap<String, PlacesOverride>, Option<String>) {
    match fs::read_to_string(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => (HashMap::new(), None),
        Err(e) => (HashMap::new(), Some(format!("{} could not be read ({e}), so the built in places are used.", path.display()))),
        Ok(t) => match serde_json::from_str::<HashMap<String, PlacesOverride>>(&t).map_err(|e| e.to_string()).and_then(check_places) {
            Ok(m) => (m, None),
            Err(e) => (HashMap::new(), Some(format!("{} is not valid ({e}), so the built in places are used.", path.display()))),
        },
    }
}

pub fn resolved_places(bin: &str) -> ResolvedAgentPlaces {
    let (places, _) = load_places(&places_path());
    let custom = places.get(bin);
    let cat = find(bin);
    let own_rules = custom.and_then(|c| c.rules.as_ref()).is_some();
    let own_skills = custom.and_then(|c| c.skills.as_ref()).is_some();
    let own_hooks = custom.and_then(|c| c.hooks.as_ref()).is_some();
    let rules = custom.and_then(|c| c.rules.clone()).or_else(|| cat.as_ref().and_then(|c| c.rules.map(String::from)));
    let skills = custom.and_then(|c| c.skills.clone()).or_else(|| cat.as_ref().and_then(|c| c.skills.map(String::from)));
    let hooks = custom.and_then(|c| c.hooks.clone()).or_else(|| cat.as_ref().and_then(|c| c.hooks.map(String::from)));
    let has_hooks = if own_hooks { Some(true) } else { cat.as_ref().and_then(|c| c.has_hooks) };
    ResolvedAgentPlaces { rules, skills, hooks, has_hooks, own_rules, own_skills, own_hooks }
}

/// every agent with whether it is on this computer and where
pub fn report(path: &OsStr, f: crate::setup::Family) -> Value {
    let (places, places_err) = load_places(&places_path());
    let mut items: Vec<Value> = all()
        .into_iter()
        .map(|c| {
            let at = crate::verify::state(c.bin, path).filter(|p| p.state == crate::verify::State::Installed).and_then(|p| p.path);
            let install = install_for(&c, f);
            let mut v = serde_json::to_value(&c).unwrap_or_default();
            v["installed"] = json!(at.is_some());
            v["path"] = json!(at);
            v["install"] = json!(install);
            v["keys"] = json!(keys(c.bin));
            v["modes"] = modes_json(c.bin, c.name);
            v["needs"] = json!(needs(c.bin));
            let mut own_rules = false;
            let mut own_skills = false;
            let mut own_hooks = false;
            if let Some(p) = places.get(c.bin) {
                if let Some(ref r) = p.rules {
                    v["rules"] = json!(r);
                    own_rules = true;
                }
                if let Some(ref s) = p.skills {
                    v["skills"] = json!(s);
                    own_skills = true;
                }
                if let Some(ref h) = p.hooks {
                    v["hooks"] = json!(h);
                    v["has_hooks"] = json!(true);
                    own_hooks = true;
                }
            }
            v["own_rules"] = json!(own_rules);
            v["own_skills"] = json!(own_skills);
            v["own_hooks"] = json!(own_hooks);
            v
        })
        .collect();
    let known_bins: Vec<&str> = all().iter().map(|c| c.bin).collect();
    for (k, p) in &places {
        if !known_bins.contains(&k.as_str()) {
            items.push(json!({
                "bin": k,
                "name": k,
                "rules": p.rules,
                "skills": p.skills,
                "hooks": p.hooks,
                "has_hooks": p.hooks.is_some(),
                "own_rules": p.rules.is_some(),
                "own_skills": p.skills.is_some(),
                "own_hooks": p.hooks.is_some(),
                "installed": false,
                "path": null,
                "install": null,
                "keys": null,
                "modes": modes_json(k, k),
                "needs": null,
            }));
        }
    }
    json!({
        "checked": CHECKED,
        "system": f.name(),
        "agents": items,
        "places_error": places_err,
        "places_file": "agent-places.json",
        "retired": RETIRED.iter().map(|(a, b)| json!({"name": a, "note": b})).collect::<Vec<_>>()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const CHECKED: [&str; 7] = ["claude", "agy", "hermes", "codex", "gemini", "opencode", "pi"];

    #[test]
    fn every_macro_says_where_it_was_checked() {
        for bin in CHECKED {
            let k = keys(bin).unwrap();
            assert!(k.checked.contains("2026") && k.checked.chars().any(|c| c.is_ascii_digit()) && k.checked.contains('.'), "{bin}: a version and a date");
        }
        // unchecked agents get no macros
        assert!(keys("qwen").is_none() && keys("crush").is_none() && keys("aider").is_none());
    }

    #[test]
    fn what_an_installer_needs_matches_its_own_line() {
        for c in all() {
            let Some(l) = c.linux else { continue };
            let want = if l.contains("npm ") {
                Some("node")
            } else if l.contains("pip ") {
                Some("pip")
            } else {
                needs(c.bin)
            };
            assert_eq!(needs(c.bin), want, "{}: {l}", c.bin);
        }
        assert_eq!((needs("claude"), needs("hermes"), needs("nothing")), (Some(""), Some("uv"), None));
    }

    #[test]
    fn every_agent_is_unique_complete_and_honest() {
        let all = all();
        let mut bins: Vec<&str> = all.iter().map(|c| c.bin).collect();
        bins.sort_unstable();
        bins.dedup();
        assert_eq!(bins.len(), all.len(), "a command name is listed twice");
        for c in &all {
            assert!(c.repo.starts_with("https://"), "{} has no link", c.bin);
            assert!(!c.best.is_empty() && !c.licence.is_empty() && !c.maker.is_empty(), "{} is missing a fact", c.bin);
            if let Some(o) = c.oneshot {
                assert!(o.starts_with(c.bin) || o.contains(&format!("| {}", c.bin)), "{}'s one-shot runs another program", c.bin);
            }
        }
        assert!(all.iter().filter(|c| c.group == Group::Shell).count() >= 4);
    }

    #[test]
    fn action_keys_belong_to_listed_agents_and_type_slash_commands() {
        for bin in CHECKED {
            let k = keys(bin).unwrap();
            assert!(find(bin).is_some(), "{bin} is not in the list");
            assert!([Some(k.compact), k.plan, k.context, k.side].iter().flatten().all(|c| c.starts_with('/')), "{bin}");
            assert!([k.plan, k.side].iter().flatten().all(|c| c.ends_with(' ')) && !k.compact.ends_with(' '), "{bin}");
            assert!((1..=2).contains(&k.interrupt.len()) && k.interrupt.bytes().all(|b| b < 0x20), "{bin}");
        }
        assert!(keys("hermes").unwrap().interrupt_ask.is_some());
        assert!(keys("aider").is_none());
    }

    #[test]
    fn agy_window_table_matches_gemini_prefixes_and_leaves_unknown_none() {
        assert_eq!(agy_window("gemini-3.8-flash-low"), Some(1_048_576));
        assert_eq!(agy_window("gemini-3-pro"), Some(1_048_576));
        assert_eq!(agy_window("gemini-4-hydrogen-high"), Some(1_048_576));
        assert_eq!(agy_window("Gemini-3.8-Flash"), Some(1_048_576));
        assert_eq!(agy_window("claude-sonnet-4"), None);
        assert_eq!(agy_window(""), None);
    }

    #[test]
    fn opencode_has_the_only_compact_key() {
        let oc = keys("opencode").unwrap();
        assert_eq!(oc.compact_key, Some("\x18c"));
        assert!(oc.checked.contains("ctrl+x c checked live 15 Nov 2026, /compact + Enter is wrong on a session without messages"));
        for bin in CHECKED {
            if bin != "opencode" {
                assert!(keys(bin).unwrap().compact_key.is_none(), "{bin} unexpectedly has compact_key");
            }
        }
    }

    #[test]
    fn places_fields_load_for_every_agent_and_stay_consistent() {
        let all = all();
        assert_eq!(all.len(), 31);
        for c in &all {
            for p in [c.rules, c.skills, c.hooks].into_iter().flatten() {
                assert!(!p.is_empty() && !p.starts_with(' ') && !p.ends_with(' '), "{}: blank path {p:?}", c.bin);
            }
            if c.hooks.is_some() {
                assert_ne!(c.has_hooks, Some(false), "{}: hooks path given yet has_hooks is false", c.bin);
            }
            if c.has_hooks == Some(false) {
                assert!(c.hooks.is_none(), "{}: has_hooks is false yet hooks path is set", c.bin);
            }
        }
        let r = report(OsStr::new(""), crate::setup::Family::Ubuntu);
        let arr = r["agents"].as_array().unwrap();
        assert_eq!(arr.len(), 31);
        for item in arr {
            assert!(item.get("rules").is_some() && item.get("skills").is_some() && item.get("hooks").is_some() && item.get("has_hooks").is_some());
        }
        let hermes = arr.iter().find(|a| a["bin"] == "hermes").unwrap();
        assert_eq!(hermes["skills"], "~/.hermes/skills");
        assert_eq!(hermes["hooks"], "~/.hermes/config.yaml");
        let opencode = arr.iter().find(|a| a["bin"] == "opencode").unwrap();
        assert_eq!(opencode["skills"], ".opencode/skills");
        assert!(opencode["hooks"].is_null() && opencode["has_hooks"].is_null());
        let kilo = arr.iter().find(|a| a["bin"] == "kilo").unwrap();
        assert_eq!(kilo["skills"], "~/.kilo/skills");
        assert!(kilo["hooks"].is_null() && kilo["has_hooks"].is_null());
        let droid = arr.iter().find(|a| a["bin"] == "droid").unwrap();
        assert_eq!(droid["skills"], ".factory/skills");
        assert_eq!(droid["hooks"], ".factory/hooks.json");
        let aider = arr.iter().find(|a| a["bin"] == "aider").unwrap();
        assert!(aider["skills"].is_null() && aider["hooks"].is_null());
        assert_eq!(aider["has_hooks"], false);
        let codex = arr.iter().find(|a| a["bin"] == "codex").unwrap();
        assert_eq!(codex["skills"], ".agents/skills");
        assert_eq!(codex["hooks"], "~/.codex/hooks.json");
        let goose = arr.iter().find(|a| a["bin"] == "goose").unwrap();
        assert_eq!(goose["hooks"], ".agents/plugins");
        let crush = arr.iter().find(|a| a["bin"] == "crush").unwrap();
        assert_eq!(crush["hooks"], "~/.config/crush/crushrc");
        let pi = arr.iter().find(|a| a["bin"] == "pi").unwrap();
        assert_eq!(pi["skills"], ".agents/skills");
    }

    #[test]
    fn agent_places_loads_overrides_and_wins_over_catalog() {
        let dir = std::env::temp_dir().join(format!("hi-ai-test-places-{}", std::process::id()));
        let _ = fs::create_dir_all(&dir);
        let file = dir.join("agent-places.json");
        fs::write(
            &file,
            r#"{
                "aider": {
                    "rules": "CONVENTIONS.md",
                    "skills": ".aider/skills",
                    "hooks": ".aider/hooks.json"
                },
                "claude": {
                    "rules": "MY_RULES.md"
                }
            }"#,
        )
        .unwrap();

        let (places, err) = load_places(&file);
        assert!(err.is_none());
        assert_eq!(places.len(), 2);
        let aider = places.get("aider").unwrap();
        assert_eq!(aider.rules.as_deref(), Some("CONVENTIONS.md"));
        assert_eq!(aider.skills.as_deref(), Some(".aider/skills"));
        assert_eq!(aider.hooks.as_deref(), Some(".aider/hooks.json"));
        let claude = places.get("claude").unwrap();
        assert_eq!(claude.rules.as_deref(), Some("MY_RULES.md"));
        assert!(claude.skills.is_none());
        assert!(claude.hooks.is_none());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn agent_places_refuses_bad_input_with_plain_message() {
        let dir = std::env::temp_dir().join(format!("hi-ai-test-places-err-{}", std::process::id()));
        let _ = fs::create_dir_all(&dir);
        let file = dir.join("agent-places.json");

        // Missing file returns empty without error
        let (p, err) = load_places(&dir.join("nonexistent.json"));
        assert!(p.is_empty() && err.is_none());

        // Invalid JSON syntax
        fs::write(&file, "{invalid json").unwrap();
        let (p, err) = load_places(&file);
        assert!(p.is_empty());
        assert!(err.unwrap().contains("is not valid"));

        // Non-object top level
        fs::write(&file, r#"["claude"]"#).unwrap();
        let (p, err) = load_places(&file);
        assert!(p.is_empty());
        assert!(err.unwrap().contains("is not valid"));

        // Unknown fields rejected
        fs::write(&file, r#"{"claude": {"unknown_field": "val"}}"#).unwrap();
        let (p, err) = load_places(&file);
        assert!(p.is_empty());
        assert!(err.unwrap().contains("is not valid"));

        // Blank path rejected
        fs::write(&file, r#"{"claude": {"rules": "  "}}"#).unwrap();
        let (p, err) = load_places(&file);
        assert!(p.is_empty());
        assert!(err.unwrap().contains("cannot be empty"));

        // Blank agent name rejected
        fs::write(&file, r#"{" ": {"rules": "CLAUDE.md"}}"#).unwrap();
        let (p, err) = load_places(&file);
        assert!(p.is_empty());
        assert!(err.unwrap().contains("agent name cannot be empty"));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn modes_match_listed_agents_flags_lines_and_checked_dates() {
        for bin in CHECKED {
            assert!(find(bin).is_some(), "{bin} is not in the catalogue");
            let m = modes(bin).unwrap_or_else(|| panic!("{bin} should have a modes entry"));
            let checked = m.checked();
            assert!(checked.contains("15 Nov 2026") && checked.chars().any(|c| c.is_ascii_digit()) && checked.contains('.'), "{bin}: {checked}");
            match m {
                Modes::Flags { plan, build, review, .. } => {
                    for (name, args) in [("plan", plan), ("build", build), ("review", review)] {
                        if bin == "pi" && name == "build" {
                            assert!(args.is_empty(), "pi build should have no flags");
                        } else {
                            assert!(!args.is_empty() && args[0].starts_with('-'), "{bin} {name}: {args:?}");
                        }
                    }
                }
                Modes::None { line, .. } => {
                    assert!(matches!(bin, "hermes" | "opencode"), "{bin} unexpectedly returned Modes::None");
                    assert!(!line.is_empty());
                }
            }
        }
        assert!(matches!(modes("hermes"), Some(Modes::None { line, .. }) if line == "Hermes has no start mode. Inside the session /plan writes a plan."));
        assert!(matches!(modes("opencode"), Some(Modes::None { line, .. }) if line == "opencode has no start mode. Inside the session Shift+Tab switches its agent."));
        assert!(modes("qwen").is_none() && modes("aider").is_none());

        let r = report(OsStr::new(""), crate::setup::Family::Ubuntu);
        let arr = r["agents"].as_array().unwrap();
        let claude = arr.iter().find(|a| a["bin"] == "claude").unwrap();
        assert_eq!(claude["modes"]["plan"], "claude --permission-mode plan");
        assert_eq!(claude["modes"]["build"], "claude --permission-mode acceptEdits");
        assert_eq!(claude["modes"]["review"], "claude --permission-mode plan");
        let pi = arr.iter().find(|a| a["bin"] == "pi").unwrap();
        assert_eq!(pi["modes"]["build"], "pi (no flag)");
        let hermes = arr.iter().find(|a| a["bin"] == "hermes").unwrap();
        assert_eq!(hermes["modes"]["none"], "Hermes has no start mode. Inside the session /plan writes a plan.");
        let qwen = arr.iter().find(|a| a["bin"] == "qwen").unwrap();
        assert_eq!(qwen["modes"]["none"], "hi.ai has not checked a start mode for Qwen Code.");
    }

    #[test]
    fn parse_models_handles_lines_tables_fetching_headers_and_duplicates() {
        let oc = models_cmd("opencode").unwrap();
        assert_eq!(parse_models(&oc, "\n  opencode/big-pickle  \nopencode/alpha\n\nopencode/big-pickle\n"), vec!["opencode/big-pickle", "opencode/alpha"]);

        let agy = models_cmd("agy").unwrap();
        let agy_out = "Fetching available models...\n\ngemini-4-argon-high\tGemini 4 Argon (High)\ngemini-4-argon-high\tGemini 4 Argon (High)\nclaude-sonnet-4\tClaude Sonnet 4\nError: Please sign in to view available models.\n";
        assert_eq!(parse_models(&agy, agy_out), vec!["gemini-4-argon-high", "claude-sonnet-4"]);
        assert!(parse_models(&agy, "Error: Please sign in to view available models. Launch the CLI without arguments to sign in.\n").is_empty());

        let pi = models_cmd("pi").unwrap();
        let pi_out = "provider   model   context  max-out  thinking  images\n\nlocal-arc  arc-qwen38  65.5K  8192  yes  no\nlocal-arc  arc-qwen38  65.5K  8192  yes  no\nanthropic  claude-sonnet  200K  16K  yes  yes\n";
        assert_eq!(parse_models(&pi, pi_out), vec!["local-arc/arc-qwen38", "anthropic/claude-sonnet"]);
        // pi in a home with no provider, seen on the agents VM 16 Nov 2026: no table, so no ids
        assert!(parse_models(&pi, "No models available. Use /login to log into a provider via OAuth or API key. See:\n  /x/docs/providers.md\n").is_empty());

        let cur = models_cmd("cursor-agent").unwrap();
        assert!(parse_models(&cur, "Error: Authentication required. Run 'agent login'.\n").is_empty());

        // cap at 3000
        let many: String = (0..3050).map(|i| format!("m/{i}\n")).collect();
        let capped = parse_models(&models_cmd("crush").unwrap(), &many);
        assert_eq!(capped.len(), 3000);
        assert_eq!((capped[0].as_str(), capped[2999].as_str()), ("m/0", "m/2999"));

        for bin in ["opencode", "crush", "pi", "agy", "cursor-agent"] {
            let cmd = models_cmd(bin).unwrap();
            assert!(cmd.checked.contains("16 Nov 2026") && cmd.checked.contains("--help"), "{bin}");
        }
        for bin in ["claude", "codex", "gemini", "copilot", "hermes", "aider", "unknown"] {
            assert!(models_cmd(bin).is_none(), "{bin} has no models command");
        }
    }
}
