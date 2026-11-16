# hi.ai

### From `"Hello, World!"` to `hi.ai`

*Built for AI professionals and newcomers ready to use AI like a pro.*

**Go from Prompt Engineering to Harness Engineering, all within a single app.**

<img src="docs/hero.svg" width="880" alt="The hi.ai picture in six designs in turn, html first. The line fn main() {println!(&quot;hello world&quot;);} is retyped until it prints hi.ai, then two agents work side by side in their own terminals: one builds a change, the other reviews it, the tests pass and the change is merged.">

## Why hi.ai?

For years, working with AI meant prompt engineering: typing into a chat box, or juggling scattered terminal windows, and hoping the model guessed right.

Reliability comes from harness engineering. A harness is the software around a model: the loop that runs it, its access to files and the terminal, its permissions, its memory and its checks. Agent = Model + Harness. Claude Code, Codex and OpenCode are agents of this kind that you run in a terminal, which is why they are called CLI agents.

hi.ai runs CLI agents side by side in real terminals. Each task gets its own git worktree, the tokens of each turn are counted for Claude Code, Antigravity CLI and Hermes Agent, and a check command decides whether a change goes back to the agent. A guided setup takes a newcomer to a first answer, and the Pro Mode switch in the title bar hides every guide for someone who does not need them.

## Areas

Core areas are what hi.ai is built around. Experimental areas work, are newer and may change.

| Name | Status | Function | Benefit |
| --- | --- | --- | --- |
| Cockpit (parallel sessions) | core | Runs several AI agents side by side, each in its own terminal with its own folder and model. One row of buttons (plan, compact, context, side question, stop) types the right command for the agent in that terminal. Each terminal has find, a right click menu, links that run over several rows, and a silent bell that flashes the terminal's head. | Compare answers, split a job between agents and stop switching windows. A terminal lights up when its agent waits for you. |
| Plan & Board (git worktree isolation) | core | Gives each task its own git worktree and branch. A worktree is a second working copy of your project folder. You read the diff, let another agent review it, and merge. A check command you set runs in that worktree; when it fails, its output goes back to the agent, up to three rounds. | Each agent edits its own copy, so agents do not overwrite each other's files. |
| Brain & Context (shared memory) | core | Markdown notes in git that every agent can read in three sizes: one line, an overview, or the full text. An agent proposes a change and your yes writes it. A code graph answers "where is this used" from its index. Search by meaning is optional: the Brain card in Setup installs OpenViking beside hi.ai after your yes and shows the download size first. | Agents share context and decisions without you repeating prompts. |
| Tokens (per-turn token telemetry) | core | Under each terminal: the tokens the session loaded at the start and the tokens each turn added, cached ones included, read from the session records of Claude Code, Antigravity CLI and Hermes Agent. The other agents show no counts yet. A token is the unit a model reads and is billed by. An estimate is marked "about". | You see cost and context use before a session grows past your budget. |
| Start load (token cost at startup) | experimental | Every skill, tool server and rules file a session loads, with its token count. Keep what a job needs and switch off the rest. On my setup this took a new session from 73,732 tokens to 50,515. | A smaller start for every session. |
| Skills & Hooks (lifecycle hooks) | core | A hook is a command that runs at a set moment of an agent's work. Rules built on hooks: block reading `.env` files, require passing tests before an agent stops, format after each edit, check commits for keys. hi.ai writes agent hooks for Claude Code and Hermes Agent only; for every other agent the commit check runs as a git hook. hi.ai shows the change to your settings first and puts the old file back when you switch the rule off. | Mistakes are caught before your review. |
| Graph Canvas (prompt graphs) | experimental | Runs one task through a chain of steps instead of one prompt: it scopes the task into three questions, answers them side by side, writes the answer, checks it and sends it back when the score is too low. You watch each step work and open what went in and what came out. The parts of a session as switchable nodes, recipes and Skill gold live on Skills & Hooks. | You see what each step of a prompt does, and why a checked answer is better than a first try. |
| Research (your research, kept by project) | experimental | Add research you made elsewhere, with any research tool: paste it or give a .md or .txt file on the page, or run `hi-ai research add <file> --project <name|all>`. Or run a deep research with your own key at OpenAI, Perplexity or Google: pick the provider, type the question, and the report is kept the same way when it is done. hi.ai files it in your notes under the project it belongs to, and each agent that project uses gets an always current index of it through a skill link. `hi-ai research list` shows what is there. | Your research sits with the project, and your agents find it. |
| Checker (does it work as it should) | experimental | Code checks with the proof of each finding: what each agent loads at start and what that costs, rules and skills that overlap or run too long, missing tools and keys. You answer yes or no. An optional judge model can explain a finding once you pick one; it is off until then. | You see what is wrong with your setup and why, without a model. |
| Voice (speech to text) | experimental | Speak instead of typing. A small speech model runs on your computer, on an NVIDIA graphics card when one is found (Setup names the card, the download and the memory first), else on the processor. The text lands in the box for you to edit. | Long prompts without the typing. |
| Enhance (prompt rewriting) | experimental | A button at the text fields rewrites what you typed for the job at hand. Undo gives your own words back. | A better prompt from your own draft. |
| Setup (guided first run) | experimental | The first start asks for Express (one summary of what fits your computer and one yes), Manual or Skip. A wizard reads your computer and advises which local model fits its hardware. Nothing downloads before your yes. Keys go to the system keyring. | You start without writing configuration. |

## From prompting to harness engineering

**For newcomers.** hi.ai starts guided. Setup offers Express, Manual or Skip. Express reads your computer, names the local model that fits it and takes you to a first answer after one yes. Setup also lists what is not set up yet and what each missing tool is needed for, and `hi-ai doctor` does the same in the shell. Every page carries a short guide: what the page is, how it works, what you gain, and each term in a sentence or two. The catalogue of agents and models is updated as new ones appear.

**For professionals.** Run agents on separate branches, enforce checks with hooks, read the token counts of every turn and keep decisions in one shared memory. The buttons for plan mode, compact, side questions, worktrees and skills, graph prompting and a start load you can measure sit in the same window. The Pro Mode switch in the title bar, on every page, hides all guides at once: the guide cards, the Setup welcome and wizard, the not-set-up notes, the model and tool tips and the first-run line. It removes explanations only. The terminals, worktrees, checks and token counts behave the same with it on or off. The choice is kept in your browser, and the first visit is guided.

## A look

The whole app: the Cockpit with opencode in one terminal and a shell in the other.

<img src="docs/screens/cockpit-dark.png" width="880" alt="The hi.ai Cockpit page. Two terminals sit side by side in the project orchard: opencode on the left, a shell on the right after a check printed 3 passed. Below them is the bar of buttons: Compact, Side question, Ask, Interrupt, Lesson for AGENTS.md and Review session.">

A second terminal opens next to opencode and runs the check.

<img src="docs/screens/cockpit-clip.gif" width="880" alt="In the Cockpit, opencode runs in one terminal. Split adds a second terminal beside it, where the check prints 3 passed.">

The Brain page. Every note lists the token cost of each size, so an agent reads only as much as the job needs.

<img src="docs/screens/brain-dark.png" width="880" alt="The Brain page with six notes of an example project. Each row has the note's one line and three token counts: its one line, its overview and its full text. Four notes are marked written, two derived.">

Rules as hooks. The rules of one project, two of them switched on.

<img src="docs/screens/rules-dark.png" width="880" alt="The Skills and Hooks page: four rules of one project. Block reading .env files and Tests pass before the agent stops are on; the commit check and the formatter are off. Each rule says who enforces it.">

The first start asks one question.

<img src="docs/screens/setup-dark.png" width="880" alt="The first screen of Setup: Express, Manual, or Skip for now.">

## Quick start

There is no release yet, so nothing to download yet; for now you build hi.ai yourself, as below. The [packages workflow](.github/workflows/packages.yml) builds the app for Linux (AppImage and deb), Windows (installer) and macOS (dmg) on every push, and the first release will put them on the [releases page](../../releases). I develop and use hi.ai on Linux. [GitHub's workflows](.github/workflows/ci.yml) build and test it on Linux, Windows and macOS on every push. Start hi.ai and the setup wizard takes it from there.

To build it yourself you need git, Rust 1.89 or newer and a C compiler:

```sh
git clone https://github.com/thejocorp/hi.ai
cd hi.ai
cargo build --release
./target/release/hi-ai
```

| Command | Function |
| --- | --- |
| `hi-ai` | Starts the server on 127.0.0.1 and opens the app: in its own window from a package, in your browser from a source build. On a computer without a screen it serves and prints the address. |
| `hi-ai serve` | Runs the server alone. |
| `hi-ai desktop install` | Adds the menu entry and icons, and the name `hi.ai` next to `hi-ai`, so `hi.ai` starts the app too. `hi-ai desktop remove` takes them away. |
| `hi-ai --version` | Prints the version. |
| `hi-ai doctor` | Lists what this computer has and what it still needs. It only reads. |

The manual is [docs/USING.md](docs/USING.md).

## How it works

<img src="docs/how.svg" width="880" alt="The hi-ai server and the window talk over 127.0.0.1 only, both on your computer. The server starts your agents as their own programs, one terminal each. It reads their session logs for the tokens of every turn, writes hooks after your yes, makes one git worktree per task, and keeps notes in git. The agents' own traffic is all that leaves the computer.">

Your agents run as their own programs in terminals, so their sign-in, their settings and their slash commands work as they do in your own terminal. hi.ai keeps its notes and state as plain files in your home folder.

hi.ai can only be reached from your own computer. The phone link, which is off until you switch it on, lets your own phone open it.

## Agents

hi.ai starts any CLI agent you name in a terminal. How much it does beyond that differs, so the list below is grouped. For seven agents its row of buttons knows the keys, each checked in a named version of the tool: [Claude Code](https://github.com/anthropics/claude-code), [Codex CLI](https://github.com/openai/codex), [Gemini CLI](https://github.com/google-gemini/gemini-cli), [OpenCode](https://github.com/anomalyco/opencode), [Antigravity](https://antigravity.google), [Hermes Agent](https://github.com/NousResearch/hermes-agent) and [Pi](https://github.com/earendil-works/pi). Its catalogue lists 31 agents with the install command for your system, the way to sign in, and the commands for plan mode, resume and one-shot runs. A fact I could not confirm at the tool's own source stays empty, and a button whose key is not confirmed stays off. Only Claude Code, Antigravity CLI and Hermes Agent have their session records read for tokens, and hi.ai writes agent hooks only for Claude Code and Hermes Agent.

<!-- agents: written by tools/readme-agents.py -->
<details>
<summary>All 31 agents, grouped by what hi.ai does for each</summary>

**Session adapters (3).** Buttons, start modes where the tool has them, and the tokens of every turn read from its session records.

| Agent | Maker | Licence |
| --- | --- | --- |
| [Claude Code](https://github.com/anthropics/claude-code) | Anthropic | Proprietary |
| [Antigravity CLI](https://antigravity.google) | Google | Proprietary |
| [Hermes Agent](https://github.com/NousResearch/hermes-agent) | Nous Research | MIT |

**Checked buttons (4).** The row of buttons types the keys checked in a named version; the tokens of each turn are not read yet.

| Agent | Maker | Licence |
| --- | --- | --- |
| [Codex CLI](https://github.com/openai/codex) | OpenAI | Apache-2.0 |
| [Gemini CLI](https://github.com/google-gemini/gemini-cli) | Google | Apache-2.0 |
| [OpenCode](https://github.com/anomalyco/opencode) | Anomaly (formerly SST) | MIT |
| [Pi](https://github.com/earendil-works/pi) | Earendil | MIT |

**Catalogue (20).** hi.ai starts it in a terminal with the install command, sign-in, plan, resume and one-shot commands from the catalogue; no buttons, no token counts.

| Agent | Maker | Licence |
| --- | --- | --- |
| [Qwen Code](https://github.com/QwenLM/qwen-code) | Alibaba (Qwen) | Apache-2.0 |
| [Mistral Vibe](https://github.com/mistralai/mistral-vibe) | Mistral AI | Apache-2.0 |
| [Kimi Code CLI](https://github.com/MoonshotAI/kimi-code) | Moonshot AI | MIT |
| [Kiro CLI](https://kiro.dev) | AWS | Proprietary |
| [GitHub Copilot CLI](https://github.com/github/copilot-cli) | GitHub | Proprietary |
| [Cursor CLI](https://cursor.com/cli) | Anysphere (Cursor) | Proprietary |
| [Atomic Agent](https://github.com/AtomicBot-ai/atomic-agent) | Atomic Bot | MIT |
| [OpenHands CLI](https://github.com/OpenHands/OpenHands-CLI) | OpenHands | MIT |
| [Goose](https://github.com/aaif-goose/goose) | Agentic AI Foundation (from Block) | Apache-2.0 |
| [Crush](https://github.com/charmbracelet/crush) | Charm | FSL-1.1-MIT |
| [Amp](https://ampcode.com) | Sourcegraph | Proprietary |
| [Cline CLI](https://github.com/cline/cline) | Cline | Apache-2.0 |
| [Kilo CLI](https://github.com/Kilo-Org/kilocode) | Kilo Code | MIT |
| [Continue CLI](https://github.com/continuedev/continue) | Continue | Apache-2.0 |
| [Auggie](https://github.com/augmentcode/auggie) | Augment Code | Proprietary |
| [Factory Droid](https://factory.ai) | Factory | Proprietary |
| [Aider](https://github.com/Aider-AI/aider) | Aider | Apache-2.0 |
| [mini-swe-agent](https://github.com/SWE-agent/mini-swe-agent) | SWE-agent team (Princeton, Stanford) | MIT |
| [Plandex](https://github.com/plandex-ai/plandex) | Plandex | MIT |
| [OpenClaw](https://github.com/openclaw/openclaw) | OpenClaw | MIT |

**Shell tools (4).** Pipes and one-liners for the shell, listed with the same facts; they do not edit a project.

| Agent | Maker | Licence |
| --- | --- | --- |
| [Fabric](https://github.com/danielmiessler/Fabric) | Daniel Miessler | MIT |
| [LLM](https://github.com/simonw/llm) | Simon Willison | Apache-2.0 |
| [ShellGPT](https://github.com/TheR1D/shell_gpt) | TheR1D | MIT |
| [AIChat](https://github.com/sigoden/aichat) | sigoden | MIT or Apache-2.0 |

</details>
<!-- agents end -->

## Good to know

- hi.ai is a harness. It starts your agents, and the thinking stays with the models you choose.
- hi.ai is not a sandbox. [SECURITY.md](SECURITY.md) says what it protects against and what not, what it reads and writes, and how to report a problem.
- An agent in a hi.ai terminal has the same rights as in your own terminal. The rules act on the agent's own tools, and a program the agent starts runs with your rights, as in any terminal.
- Everything stays on your computer: your notes, your settings and your usage.
- It is young and has no release yet. I develop it on Linux. Every push is built and tested on Linux, Windows and macOS by GitHub's workflows.

## Built on

hi.ai is mostly other people's work, brought into one place. These projects are inside it or run beside it.

| Project | What hi.ai uses it for | Licence |
| --- | --- | --- |
| [xterm.js](https://github.com/xtermjs/xterm.js) | the terminals in the pages | MIT |
| [Monaco Editor](https://github.com/microsoft/monaco-editor) | the side by side diff on the board | MIT |
| [Tauri](https://github.com/tauri-apps/tauri) | the desktop window | MIT or Apache-2.0 |
| [axum](https://github.com/tokio-rs/axum), [tokio](https://github.com/tokio-rs/tokio) | the server | MIT |
| [portable-pty](https://github.com/wezterm/wezterm), from WezTerm | a terminal for every agent | MIT |
| [tungstenite](https://github.com/snapview/tungstenite-rs) | the live link between a page and its terminal | MIT or Apache-2.0 |
| [reqwest](https://github.com/seanmonstar/reqwest), [serde](https://github.com/serde-rs/serde), [ring](https://github.com/briansmith/ring) | downloads, JSON, checksums | MIT or Apache-2.0; ring: Apache-2.0 and ISC |
| [keyring](https://github.com/open-source-cooperative/keyring-rs) | your keys in the system keyring | MIT or Apache-2.0 |
| [ksni](https://github.com/iovxw/ksni) | the tray icon | Unlicense |
| [qrcode](https://github.com/kennytm/qrcode-rust) | the code that pairs a phone | MIT or Apache-2.0 |
| [JSON Canvas](https://github.com/obsidianmd/jsoncanvas) | the file format of a saved start load, so Obsidian opens it too | MIT |
| [llama.cpp](https://github.com/ggml-org/llama.cpp) | runs a model on your computer | MIT |
| [sherpa-onnx](https://github.com/k2-fsa/sherpa-onnx) | speech to text on your processor | Apache-2.0 |
| [codebase-memory-mcp](https://github.com/DeusData/codebase-memory-mcp) | the code graph | MIT |
| [Hex](https://github.com/anomalyco/hex) | dictation, when you have it installed | MIT |
| [OpenViking](https://github.com/volcengine/OpenViking) | note search, when you run it | AGPL-3.0 |

The last six are separate programs. hi.ai downloads or starts them when you ask, and their code stays their own.

The models it offers for download keep their makers' licences: [Qwen](https://huggingface.co/Qwen) from Alibaba, [Gemma](https://huggingface.co/google) from Google, [Devstral](https://huggingface.co/mistralai) from Mistral AI and [BGE](https://huggingface.co/BAAI) from BAAI, in the files made by [Unsloth](https://huggingface.co/unsloth), [CompendiumLabs](https://huggingface.co/CompendiumLabs) and [LM-Kit](https://huggingface.co/lm-kit). For speech: [Parakeet](https://huggingface.co/nvidia/parakeet-tdt-0.6b-v3) from NVIDIA and [Whisper](https://github.com/openai/whisper) from OpenAI. The list of local models started from the one [Atomic Agent](https://github.com/AtomicBot-ai/atomic-agent) keeps.

[docs/LICENCES.md](docs/LICENCES.md) has the full account, with the licences of all Rust packages.

## Contributing

[CONTRIBUTING.md](CONTRIBUTING.md) has the checks a change must pass and the rules for the code. The pictures on this page are drawn by `tools/readme-art.py`, which reads the colours of a design from web/designs.json, or taken from the running app. `tools/readme-agents.py` writes the list of agents from the catalogue.

## Licence

MIT or Apache-2.0, at your choice. [docs/LICENCES.md](docs/LICENCES.md) lists every part hi.ai builds on.
