# hi.ai

### From `"Hello, World!"` to `hi.ai`

*Built for AI professionals and newcomers ready to use AI like a pro.*

**Go from Prompt Engineering to Harness Engineering, all within a single app.**

<img src="docs/hero.svg" width="880" alt="The line fn main() {println!(&quot;hello world&quot;);} is retyped until it prints hi ai. Then two agents work side by side in their own terminals: one builds a change, the other reviews it, the tests pass and the change is merged.">

## Why hi.ai?

For years, working with AI meant prompt engineering: typing into a chat box, or juggling scattered terminal windows, and hoping the model guessed right.

Reliability comes from harness engineering. A harness is the software around a model: the loop that runs it, its access to files and the terminal, its permissions, its memory and its checks. Agent = Model + Harness. Claude Code, Codex and OpenCode are agents of this kind that you run in a terminal, which is why they are called CLI agents.

Whether you are just starting your AI journey or running several agents every day, hi.ai gives you one window to rule them all, built on the latest proven techniques.

## What it does

| Capability | What it does | Why it matters |
| --- | --- | --- |
| Parallel sessions (Cockpit) | Runs up to four AI agents side by side, each in its own terminal with its own folder and model. One row of buttons (plan, compact, context, side question, stop) types the right command for the agent in that terminal. | Compare answers, split a job between agents and stop switching windows. A terminal lights up when its agent waits for you. |
| Git worktree isolation (Board) | Gives each task its own git worktree and branch. A worktree is a second working copy of your project folder. You read the diff, let another agent review it, and merge. | Each agent edits its own copy, so agents do not overwrite each other's files. |
| Shared memory (Brain) | Markdown notes in git that every agent can read in three sizes: one line, an overview, or the full text. An agent proposes a change and your yes writes it. A code graph answers "where is this used" from its index. | Agents share context and decisions without you repeating prompts. |
| Per-turn token telemetry (Tokens) | Under each terminal: the tokens the session loaded at the start and the tokens each turn added, cached ones included, read from the agent's own session records. A token is the unit a model reads and is billed by. An estimate is marked "about". | You see cost and context use before a session grows past your budget. |
| Start load | Every skill, tool server and rules file a session loads, with its token count. Keep what a job needs and switch off the rest. On my setup this took a new session from 73,732 tokens to 50,515. | A smaller start for every session. |
| Lifecycle hooks (Rules) | A hook is a command that runs at a set moment of an agent's work. Rules built on hooks: block reading `.env` files, require passing tests before an agent stops, format after each edit, check commits for keys. hi.ai shows the change to your settings first and puts the old file back when you switch the rule off. | Mistakes are caught before your review. |
| Graph | A prompt graph of builder, critic and gate that you watch while it runs. On the canvas the parts of a session are nodes: switch them off and on, and save the result as a recipe. | You see what each step of a prompt does. |
| Research | A question becomes a report with sources. Each claim is checked against the page it cites. | Every claim comes with its source. |
| Voice | Speak instead of typing. A small speech model runs on your computer, and the text lands in the box for you to edit. | Long prompts without the typing. |
| Enhance | A button at the text fields rewrites what you typed for the job at hand. Undo gives your own words back. | A better prompt from your own draft. |
| Setup | A wizard reads your computer, proposes a local model that fits it, and gets you to a first answer. Keys go to the system keyring. | A first answer without writing configuration. |

## From prompting to harness engineering

**For newcomers.** Start hi.ai and the setup wizard takes you to a first answer. Every page carries a short guide: what the page is, why it matters, one thing to try, and each term explained in a sentence or two. You use current techniques from your first day, and the catalogue of agents and models is updated as new ones appear.

**For professionals.** Run agents on separate branches, enforce checks with hooks, read the token counts of every turn and keep decisions in one shared memory. The buttons for plan mode, compact, side questions, worktrees and skills, graph prompting and a start load you can measure sit in the same window.

## A look

The whole app, with opencode and a shell side by side in the Cockpit. The bar under the terminals types the right command for the agent in the focused terminal.

<img src="docs/screens/cockpit-dark.png" width="880" alt="The hi.ai Cockpit page. Two terminals sit side by side in the project orchard: opencode on its start screen on the left, a shell on the right after a check printed 3 passed. Below them is the bar of buttons: Compact, Side question, Ask, Interrupt, Lesson for AGENTS.md and Review in another agent.">

A second terminal opens next to opencode and runs the check.

<img src="docs/screens/cockpit-clip.gif" width="880" alt="In the Cockpit, opencode runs in one terminal. Split adds a second terminal beside it, where the check prints 3 passed.">

Notes in three sizes. Every note shows what its one line, its overview and its full text cost in tokens, so an agent reads only as much as the job needs.

<img src="docs/screens/brain-dark.png" width="880" alt="The Brain page with six notes of an example project. Each row has the note's one line and three token counts: its one line, its overview and its full text. Four notes are marked written, two derived.">

Rules as hooks. The rules of one project, two of them switched on.

<img src="docs/screens/rules-dark.png" width="880" alt="The Skills and Hooks page: four rules of one project. Block reading .env files and Tests pass before the agent stops are on; the commit check and the formatter are off. Each rule says who enforces it.">

The first start asks one question.

<img src="docs/screens/setup-dark.png" width="880" alt="The first screen of Setup: Express, Manual, or Skip for now.">

## Quick start

hi.ai runs on Linux, macOS and Windows. Download the package for your system from the [releases page](../../releases) and start hi.ai. The setup wizard takes it from there.

To build it yourself you need git, Rust 1.89 or newer and a C compiler:

```sh
git clone https://github.com/thejocorp/hi.ai
cd hi.ai
cargo build --release
./target/release/hi-ai
```

| Command | What it does |
| --- | --- |
| `hi-ai` | Starts the server on 127.0.0.1 and opens the app: in its own window from a package, in your browser from a source build. On a computer without a screen it serves and prints the address. |
| `hi-ai serve` | Runs the server alone. |
| `hi-ai doctor` | Lists what this computer has and what it still needs. It only reads. |

The manual is [docs/USING.md](docs/USING.md).

## How it works

<img src="docs/how.svg" width="880" alt="The hi-ai server and the window talk over 127.0.0.1 only, both on your computer. The server starts your agents as their own programs, one terminal each. It reads their session logs for the tokens of every turn, writes hooks after your yes, makes one git worktree per task, and keeps notes in git. The agents' own traffic is all that leaves the computer.">

Your agents run as their own programs in terminals, so their sign-in, their settings and their slash commands work as they do in your own terminal. hi.ai keeps its notes and state as plain files in your home folder.

The server listens on 127.0.0.1. The phone link is off until you switch it on; then the server also listens on this computer's address in your private mesh network. It takes changes from its own pages alone. Starting, typing and installing stay with you: other browser tabs and other computers on your network are kept out.

## Agents

hi.ai starts any CLI agent you name. For seven of them its row of buttons knows the keys, each checked in a named version of the tool: [Claude Code](https://github.com/anthropics/claude-code), [Codex CLI](https://github.com/openai/codex), [Gemini CLI](https://github.com/google-gemini/gemini-cli), [OpenCode](https://github.com/anomalyco/opencode), [Antigravity](https://antigravity.google), [Hermes Agent](https://github.com/NousResearch/hermes-agent) and [Pi](https://github.com/earendil-works/pi). Its catalogue lists 31 agents with the install command for your system, the way to sign in, and the commands for plan mode, resume and one-shot runs. A fact I could not confirm at the tool's own source stays empty, and a button whose key is not confirmed stays off.

<!-- agents: written by tools/readme-agents.py -->
<details>
<summary>All 31 agents, with maker and licence</summary>

| Agent | Maker | Licence |
| --- | --- | --- |
| [Claude Code](https://github.com/anthropics/claude-code) | Anthropic | Proprietary |
| [Codex CLI](https://github.com/openai/codex) | OpenAI | Apache-2.0 |
| [Gemini CLI](https://github.com/google-gemini/gemini-cli) | Google | Apache-2.0 |
| [Antigravity CLI](https://antigravity.google) | Google | Proprietary |
| [Qwen Code](https://github.com/QwenLM/qwen-code) | Alibaba (Qwen) | Apache-2.0 |
| [Mistral Vibe](https://github.com/mistralai/mistral-vibe) | Mistral AI | Apache-2.0 |
| [Kimi Code CLI](https://github.com/MoonshotAI/kimi-code) | Moonshot AI | MIT |
| [Kiro CLI](https://kiro.dev) | AWS | Proprietary |
| [GitHub Copilot CLI](https://github.com/github/copilot-cli) | GitHub | Proprietary |
| [Cursor CLI](https://cursor.com/cli) | Anysphere (Cursor) | Proprietary |
| [Hermes Agent](https://github.com/NousResearch/hermes-agent) | Nous Research | MIT |
| [OpenCode](https://github.com/anomalyco/opencode) | Anomaly (formerly SST) | MIT |
| [Atomic Agent](https://github.com/AtomicBot-ai/atomic-agent) | Atomic Bot | MIT |
| [OpenHands CLI](https://github.com/OpenHands/OpenHands-CLI) | OpenHands | MIT |
| [Goose](https://github.com/aaif-goose/goose) | Agentic AI Foundation (from Block) | Apache-2.0 |
| [Crush](https://github.com/charmbracelet/crush) | Charm | FSL-1.1-MIT |
| [Amp](https://ampcode.com) | Sourcegraph | Proprietary |
| [Pi](https://github.com/earendil-works/pi) | Earendil | MIT |
| [Cline CLI](https://github.com/cline/cline) | Cline | Apache-2.0 |
| [Kilo CLI](https://github.com/Kilo-Org/kilocode) | Kilo Code | MIT |
| [Continue CLI](https://github.com/continuedev/continue) | Continue | Apache-2.0 |
| [Auggie](https://github.com/augmentcode/auggie) | Augment Code | Proprietary |
| [Factory Droid](https://factory.ai) | Factory | Proprietary |
| [Aider](https://github.com/Aider-AI/aider) | Aider | Apache-2.0 |
| [mini-swe-agent](https://github.com/SWE-agent/mini-swe-agent) | SWE-agent team (Princeton, Stanford) | MIT |
| [Plandex](https://github.com/plandex-ai/plandex) | Plandex | MIT |
| [OpenClaw](https://github.com/openclaw/openclaw) | OpenClaw | MIT |
| [Fabric](https://github.com/danielmiessler/Fabric) | Daniel Miessler | MIT |
| [LLM](https://github.com/simonw/llm) | Simon Willison | Apache-2.0 |
| [ShellGPT](https://github.com/TheR1D/shell_gpt) | TheR1D | MIT |
| [AIChat](https://github.com/sigoden/aichat) | sigoden | MIT or Apache-2.0 |

</details>
<!-- agents end -->

## Good to know

- hi.ai is a harness. It starts your agents, and the thinking stays with the models you choose.
- An agent in a hi.ai terminal has the same rights as in your own terminal. The rules act on the agent's own tools, and a program the agent starts runs with your rights, as in any terminal.
- Everything stays on your computer: your notes, your settings and your usage.
- It is young. I develop it on Linux. Every change is built and tested on Linux and Windows, and macOS gets its test runs in batches.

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
| [SearXNG](https://github.com/searxng/searxng) | web search for research, when you run one | AGPL-3.0 |

The last six are separate programs. hi.ai downloads or starts them when you ask, and their code stays their own.

The models it offers for download keep their makers' licences: [Qwen](https://huggingface.co/Qwen) from Alibaba, [Gemma](https://huggingface.co/google) from Google, [Devstral](https://huggingface.co/mistralai) from Mistral AI and [BGE](https://huggingface.co/BAAI) from BAAI, in the files made by [Unsloth](https://huggingface.co/unsloth), [CompendiumLabs](https://huggingface.co/CompendiumLabs) and [LM-Kit](https://huggingface.co/lm-kit). For speech: [Parakeet](https://huggingface.co/nvidia/parakeet-tdt-0.6b-v3) from NVIDIA and [Whisper](https://github.com/openai/whisper) from OpenAI. The list of local models started from the one [Atomic Agent](https://github.com/AtomicBot-ai/atomic-agent) keeps.

### Ideas from

hi.ai learned from how these projects are built. Their code stays their own.

- [Vibe Kanban](https://github.com/BloopAI/vibe-kanban): a board with one git worktree per task, and a look at the diff before a merge.
- [agentapi](https://github.com/coder/agentapi): one way to talk to the terminals of many agents.
- [GPT Researcher](https://github.com/assafelovic/gpt-researcher), [STORM](https://github.com/stanford-oval/storm), [open_deep_research](https://github.com/langchain-ai/open_deep_research), [smolagents](https://github.com/huggingface/smolagents) and [MultiPass-Research](https://github.com/Avadaa/MultiPass-Research): how a research run is split into stages that can each be checked.
- [oh-my-hermes](https://github.com/rlaope/oh-my-hermes): a chain of models per kind of work, and a checker step in a graph run.
- [Paperclip](https://github.com/paperclipai/paperclip): a budget and a role per agent.
- [TradingAgents](https://github.com/TauricResearch/TradingAgents): two agents argue both sides before a third decides.
- [ruflo](https://github.com/ruvnet/ruflo): hooks around a coding agent.
- [astryx](https://github.com/meta/astryx): a tool that prints its own manual for agents to read.
- [Skills](https://github.com/MengTo/Skills) by Meng To: the design rules used for the pages.
- Two talks: the [prompting course](https://youtu.be/8ib4Qnh2HFE) with Andrew Ng, and [Graph Engineering explained](https://youtu.be/mBePcvqLX88) by Caleb Writes Code.

[docs/LICENCES.md](docs/LICENCES.md) has the full account, with the licences of all Rust packages.

## Contributing

[CONTRIBUTING.md](CONTRIBUTING.md) has the checks a change must pass and the rules for the code. The pictures on this page are drawn by `tools/readme-art.py`, which takes the three colours of a design, or taken from the running app. `tools/readme-agents.py` writes the list of agents from the catalogue.

## Licence

MIT or Apache-2.0, at your choice. [docs/LICENCES.md](docs/LICENCES.md) lists every part hi.ai builds on.
