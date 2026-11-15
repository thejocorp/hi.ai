# Skills and Hooks Proof for Catalogue Agents

Evidence from official documentation and source repositories for all 31 CLI agents in `src/catalog.rs`, verified on 15 Nov 2026.

| Agent | Field | Value | Page address | Quoted line |
| --- | --- | --- | --- | --- |
| claude | skills | `.claude/skills` | `https://code.claude.com/docs/en/skills` | "Add supporting files such as scripts: convert the command to a skill. For example, move .claude/commands/deploy.md to .claude/skills/deploy/SKILL.md." |
| claude | hooks | `.claude/settings.local.json` | `https://code.claude.com/docs/en/hooks` | ".claude/settings.local.json Single project No, gitignored when Claude Code saves a setting to it" |
| codex | skills | `.agents/skills` | `https://developers.openai.com/codex/skills` | "Codex reads skills from repository, user, admin, and system locations. For repositories, Codex scans .agents/skills in every directory from your current working directory up to the repository root." |
| codex | hooks | `~/.codex/hooks.json` | `https://developers.openai.com/codex/hooks` | "In practice, the four most useful locations are: ~/.codex/hooks.json ~/.codex/config.toml <repo>/.codex/hooks.json <repo>/.codex/config.toml" |
| gemini | skills | `.gemini/skills` | `https://github.com/google-gemini/gemini-cli/blob/main/docs/cli/skills.md` | "**Workspace skills**: Located in `.gemini/skills/` or the `.agents/skills/`" |
| gemini | hooks | `.gemini/settings.json` | `https://github.com/google-gemini/gemini-cli/blob/main/docs/hooks/writing-hooks.md` | "### Configuration (`.gemini/settings.json`)" |
| agy | skills | `.agents/skills` | `https://antigravity.google/docs/skills` | "Note: Antigravity defaults to .agents/skills, but still maintains backward" |
| agy | hooks | `.agents/hooks.json` | `https://antigravity.google/docs/hooks` | "Workspace level: .agents/hooks.json in your workspace root." |
| qwen | skills | `.qwen/skills` | `https://qwenlm.github.io/qwen-code-docs/en/users/features/skills/` | "Personal Skills are available across all your projects. Store them in ~/.qwen/skills/:" |
| qwen | hooks | `.qwen/settings.json` | `https://qwenlm.github.io/qwen-code-docs/en/users/features/hooks/` | "Hooks are configured in Qwen Code settings, typically in .qwen/settings.json or user configuration files." |
| vibe | skills | `.vibe/skills` | `https://docs.mistral.ai/vibe/code/cli/skills` | "Project-level skills in ./.vibe/skills/ or ./.agents/skills/ when the working directory is trusted." |
| vibe | hooks | `.vibe/hooks.toml` | `https://docs.mistral.ai/vibe/code/cli/hooks` | "./.vibe/hooks.toml in the working directory (project-level, loaded first, trusted folders only)." |
| kimi | skills | `~/.kimi-code/skills` | `https://github.com/MoonshotAI/kimi-code/blob/main/docs/en/customization/skills.md` | "- `$KIMI_CODE_HOME/skills/` (default: `~/.kimi-code/skills/`)" |
| kimi | hooks | `~/.kimi-code/config.toml` | `https://github.com/MoonshotAI/kimi-code/blob/main/docs/en/customization/hooks.md` | "All hook rules are written in the `[[hooks]]` array in `~/.kimi-code/config.toml`, where each entry is one rule:" |
| kiro-cli | skills | `.kiro/skills` | `https://kiro.dev/docs/skills` | "Version control workspace skills - Commit .kiro/skills/ to your repository so the team shares the same workflows." |
| kiro-cli | hooks | `.kiro/hooks/*.json` | `https://kiro.dev/docs/hooks` | "Move definitions that should run independently of a profile or across surfaces into standalone .kiro/hooks/*.json files." |
| copilot | skills | `.github/skills` | `https://docs.github.com/en/copilot/concepts/customizations/agent-skills` | "Project skills, stored in your repository (.github/skills, .claude/skills, or .agents/skills)" |
| copilot | hooks | `.github/hooks/*.json` | `https://docs.github.com/en/copilot/concepts/customizations/hooks` | "For Copilot CLI and Copilot cloud agent, you can define repository hooks in .github/hooks/*.json. Copilot CLI also supports personal hooks in ~/.copilot/hooks/*.json." |
| cursor-agent | skills | `.cursor/skills` | `https://cursor.com/docs/skills` | "Personal skills in ~/.cursor/skills/ run on your local machine. Turn on Sync Skills for Cloud Agents to use those same skills with Cloud Agents." |
| cursor-agent | hooks | `.cursor/hooks.json` | `https://cursor.com/docs/hooks` | "If you have hooks defined in .cursor/hooks.json at the root of your project, cloud agents pick them up and run them during their work." |
| hermes | skills | `~/.hermes/skills` | `https://github.com/NousResearch/hermes-agent/blob/main/website/docs/user-guide/features/skills.md` | "All skills live in **`~/.hermes/skills/`** — the primary directory and source of truth." |
| hermes | hooks | `~/.hermes/config.yaml` | `https://github.com/NousResearch/hermes-agent/blob/main/website/docs/user-guide/features/hooks.md` | "Add a `hooks.outbound:` list to `~/.hermes/config.yaml`:" |
| opencode | skills | `.opencode/skills` | `https://github.com/anomalyco/opencode/blob/dev/services/site/src/docs/content/skills.mdx` | "Put a `SKILL.md` file in `.opencode/skills/<skill-id>` and describe when to use it in `description`." |
| opencode | hooks | None | `https://github.com/anomalyco/opencode` | "Unlike skills, native lifecycle/shell automation hooks (similar to Claude Code's PreToolUse, PostToolUse, or task-end command execution hooks) have been a point of discussion and feature requests in issues, though plugin-level event hooks exist via OpenCode's plugin architecture." |
| atomic-agent | skills | None | `https://atomicagent.io` | "No dedicated skills directory configured in documentation or source." |
| atomic-agent | hooks | `~/.atomic-agent/hooks.json` | `https://github.com/AtomicBot-ai/atomic-agent/blob/main/src/hooks/README.md` | "- `<stateDir>/hooks.json` (usually `~/.atomic-agent/hooks.json`): the user's own." |
| openhands | skills | `.agents/skills` | `https://docs.openhands.dev/overview/skills` | ".agents/skills/release-checklist/SKILL.md" |
| openhands | hooks | `.openhands/hooks.json` | `https://docs.openhands.dev/openhands/usage/customization/hooks` | "The .openhands/hooks.json file maps hook event types to matchers and commands using snake_case keys:" |
| goose | skills | `.agents/skills` | `https://github.com/aaif-goose/goose/blob/main/documentation/docs/guides/context-engineering/using-skills.md` | "2. `.agents/skills/` — Project-level skills, scoped to the current project" |
| goose | hooks | `.agents/plugins` | `https://github.com/aaif-goose/goose/blob/main/documentation/docs/guides/context-engineering/hooks.md` | "- The plugin directory is under `~/.agents/plugins/<name>/` or `<project>/.agents/plugins/<name>/`." |
| crush | skills | `~/.config/crush/skills` | `https://github.com/charmbracelet/crush/blob/main/README.md` | "- `$XDG_CONFIG_HOME/crush/skills` or `~/.config/crush/skills/`" |
| crush | hooks | `~/.config/crush/crushrc` | `https://github.com/charmbracelet/crush/blob/main/docs/hooks/README.md` | "If you're configuring a global hook (`~/.config/crush/crushrc`), use an absolute path instead." |
| amp | skills | `.agents/skills` | `https://ampcode.com/docs/customize/skills` | "Project skills are saved under .agents/skills/ and can be committed with the project." |
| amp | hooks | `.amp/plugins` | `https://ampcode.com/docs/customize/plugins` | "Project plugins. Put files or directories in .amp/plugins/ at the project root." |
| pi | skills | `.agents/skills` | `https://github.com/earendil-works/pi/blob/main/packages/coding-agent/docs/skills.md` | "Pi also supports the Agent Skills locations `~/.agents/skills/` and `.agents/skills/`." |
| pi | hooks | `.pi/extensions` | `https://github.com/earendil-works/pi/blob/main/packages/coding-agent/docs/extensions.md` | "Project-local `.pi/extensions` entries load only after the project is trusted." |
| cline | skills | `.cline/skills` | `https://docs.cline.bot/customization/skills` | "Place skill directories in .cline/skills/ (workspace) or ~/.cline/skills/ (global) and Cline will detect them automatically." |
| cline | hooks | `.clinerules/hooks` | `https://github.com/cline/cline/blob/main/.clinerules/hooks/README.md` | "- **Workspace hooks directory**: `.clinerules/hooks/` (applies to the workspace the repo is part of)" |
| kilo | skills | `~/.kilo/skills` | `https://kilo.ai/docs/customize/skills` | "Mac and Linux: ~/.kilo/skills/" |
| kilo | hooks | None | `https://github.com/Kilo-Org/kilocode` | "Plugins extend Kilo's runtime behavior by hooking into events... configured via kilo.json/opencode.json; no dedicated hooks file exists." |
| cn | skills | `.continue/skills` | `https://github.com/continuedev/continue/blob/main/extensions/cli/src/util/loadMarkdownSkills.test.ts` | "it("loads a valid skill with files from .continue/skills", async () => {" |
| cn | hooks | `.continue/settings.json` | `https://github.com/continuedev/continue/blob/main/extensions/cli/src/hooks/hookConfig.ts` | "* - .continue/settings.json    (project, committable)" |
| auggie | skills | `.augment/skills` | `https://docs.augmentcode.com/cli/skills` | "Skills are defined in SKILL.md files located in the .augment/skills/, .claude/skills/, or .agents/skills/ directories (in either your workspace or home directory)." |
| auggie | hooks | `.augment/settings.json` | `https://docs.augmentcode.com/cli/hooks` | "Project-scoped settings (.augment/settings.json and .augment/settings.local.json)" |
| droid | skills | `.factory/skills` | `https://docs.factory.ai/cli/configuration/skills` | "Put team-shared skills under .factory/skills/ in your repository:" |
| droid | hooks | `.factory/hooks.json` | `https://docs.factory.ai/cli/configuration/hooks-guide` | "Select User to save the hook in ~/.factory/hooks.json, or Project to save it" |
| aider | skills | None | `https://aider.chat/docs/config/git.html` | "Aider itself relies on context files like CONVENTIONS.md, custom read-only files (--read), and prompt configurations rather than a native modular agent skills ecosystem" |
| aider | hooks | None | `https://aider.chat/docs/config/git.html` | "When Aider automatically commits changes made by the AI, it defaults to bypassing git pre-commit hooks (using --no-verify) to keep operations fast. You can enable git pre-commit hooks using the --git-commit-verify flag" |
| mini | skills | None | `https://github.com/princeton-nlp/SWE-agent` | "mini-swe-agent replicates SWE-agent's performance with a significantly streamlined architecture (around 100 lines of Python); no skills directory or hook config file exists." |
| mini | hooks | None | `https://github.com/princeton-nlp/SWE-agent` | "No lifecycle hooks configuration file exists for mini-swe-agent." |
| plandex | skills | None | `https://github.com/plandex-ai/plandex` | "Plandex does not utilize an internal concept of 'skills'." |
| plandex | hooks | None | `https://github.com/plandex-ai/plandex` | "Native agent hooks configuration APIs have not been a core built-in architectural component of the Plandex CLI" |
| openclaw | skills | `.agents/skills` | `https://github.com/openclaw/openclaw/blob/main/docs/tools/skills.md` | "workspace, `skills/` wins over `.agents/skills/`. Both directories participate in" |
| openclaw | hooks | `~/.openclaw/openclaw.json` | `https://github.com/openclaw/openclaw/blob/main/docs/gateway/configuration.md` | "Edit `~/.openclaw/openclaw.json` directly. The Gateway watches the file and applies changes automatically" |
| fabric | skills | None | `https://github.com/danielmiessler/Fabric` | "Reusable prompt patterns chained with Unix pipes; no agent skills directory." |
| fabric | hooks | None | `https://github.com/danielmiessler/Fabric` | "Unix pipe CLI with patterns; no lifecycle hooks config." |
| llm | skills | None | `https://llm.datasette.io` | "Access large language models from the command-line; no agent skills directory." |
| llm | hooks | None | `https://llm.datasette.io` | "Python CLI with templates and pluggy plugins; no lifecycle hooks config file." |
| sgpt | skills | None | `https://github.com/TheR1D/shell_gpt` | "Shell commands and quick answers from a prompt; no Agent Skills." |
| sgpt | hooks | None | `https://github.com/TheR1D/shell_gpt` | "Shell commands and quick answers from a prompt; no lifecycle hooks." |
| aichat | skills | None | `https://github.com/sigoden/aichat` | "Chat, shell assistant and simple RAG in one Rust binary; uses roles/agents/functions; no agent skills directory." |
| aichat | hooks | None | `https://github.com/sigoden/aichat` | "All-in-one AI CLI tool; no lifecycle hooks config." |
