<picture>
  <source media="(prefers-color-scheme: light)" srcset="docs/hero-light.svg">
  <img src="docs/hero-dark.svg" width="880" alt="The line fn main() {println!(&quot;hello world&quot;);} is retyped until it prints hi ai. Then two agents work side by side in their own terminals: one builds a change, the other reviews it, the tests pass and the change is merged.">
</picture>

# hi.ai

**One window for the command line AI agents you already use.** hi.ai opens them in real terminals, side by side. Around the terminals it adds what an agent lacks on its own: you see what a session loads and what every turn costs, all agents read one memory, your rules hold because they are hooks, and a second agent reviews a change before you merge it.

It is one program, written in Rust. It runs on your computer and needs no account.

![licence MIT or Apache-2.0](https://img.shields.io/badge/licence-MIT%20or%20Apache--2.0-BEDEF3?labelColor=090401) ![Linux, macOS, Windows](https://img.shields.io/badge/runs%20on-Linux%20%C2%B7%20macOS%20%C2%B7%20Windows-BEDEF3?labelColor=090401)

## Why

An agent in a terminal works well for one task. The trouble starts around it.

- A session loads tens of thousands of tokens before you type, and nothing shows you which part costs what.
- Two agents in two terminals overwrite each other's files.
- Each agent forgets what the last one learned.
- A rule written in a notes file is advice. The agent may skip it.
- "Looks good" from the agent that wrote the change is no proof.

hi.ai puts one answer to each of these next to the terminal, so you keep the agents and the subscriptions you have.

## What you get

| Part | What it does |
| --- | --- |
| **Cockpit** | Up to four terminals side by side, each with its own agent, folder and model. One bar of buttons (plan, compact, context, side question, stop) types the right command for the agent in that terminal. A terminal lights up when its agent waits for you. |
| **Tokens, turn by turn** | Under a terminal: what the session loaded at the start and what filled each turn, read from the agent's own session records. Where hi.ai has to estimate, the number says "about". A mark shows the share of the context window you decided not to cross. |
| **Start load** | Every skill, tool server and rules file a session loads, with its tokens. Switch off what a job does not need and the next terminal starts lighter. On the author's setup that took a start from 73,732 to 50,515 tokens. |
| **Plan and board** | A task gets its own git worktree, so agents never share files. When it is done you read the diff, send it to a second agent for review, and merge with one click. |
| **Brain** | A folder of Markdown notes in git that every agent reads in three sizes: one line, an overview, the full text. An agent proposes a change; your yes writes it. A code graph answers "where is this used" without reading every file. |
| **Rules that hold** | Block reading `.env` files, tests pass before the agent stops, format after each edit, check every commit for keys. Each rule is a hook the agent or git runs. hi.ai shows the exact change to your settings first and gives the old bytes back when you switch it off. |
| **Research** | A question becomes a report with sources. Every claim is checked against the page it cites and marked supported, partly, contradicted or not checked. |
| **Voice** | Speak instead of typing: a button and a hold-to-talk key at the prompt boxes. A small speech model runs on your computer, proposed for its memory and processor, and the text lands in the box for you to edit. On a paired phone, the phone's own recorder does the listening. |
| **Setup** | A wizard that reads your computer, proposes a local model that fits it, and gets a first answer with nothing installed before. Keys go to the system keyring. |

Two looks come with it, a black one and a dark blue one. The moon or the sun in the status line switches between them.

## A look

Notes in three sizes. Every note shows what its one line, its overview and its full text cost in tokens, so an agent reads only as much as the job needs.

<picture>
  <source media="(prefers-color-scheme: light)" srcset="docs/screens/brain-light.png">
  <img src="docs/screens/brain-dark.png" width="880" alt="The Brain page with six notes of an example project. Each row has the note's one line and three token counts: its one line, its overview and its full text. Four notes are marked written, two derived.">
</picture>

Rules as hooks. The rules of one project, two of them switched on.

<picture>
  <source media="(prefers-color-scheme: light)" srcset="docs/screens/rules-light.png">
  <img src="docs/screens/rules-dark.png" width="880" alt="The Skills and Hooks page: four rules of one project. Block reading .env files and Tests pass before the agent stops are on; the commit check and the formatter are off. Each rule says who enforces it.">
</picture>

The first start asks one question.

<picture>
  <source media="(prefers-color-scheme: light)" srcset="docs/screens/setup-light.png">
  <img src="docs/screens/setup-dark.png" width="880" alt="The first screen of Setup: Express, Manual, or Skip for now.">
</picture>

## Quick start

Download the package for your system from the [releases page](../../releases), open it, and start hi.ai. The wizard takes it from there.

From source you need git, Rust 1.89 or newer and a C compiler:

```sh
git clone https://github.com/thejocorp/hi.ai
cd hi.ai
cargo build --release
./target/release/hi-ai
```

`hi-ai` starts the server on 127.0.0.1 and opens the app: in its own window when you installed a package, in your browser when you built from source. On a computer without a screen it only serves and prints the address to open. `hi-ai serve` runs the server alone. `hi-ai doctor` lists what the computer has and what is missing, and installs nothing.

The manual is [docs/USING.md](docs/USING.md).

## How it works

<picture>
  <source media="(prefers-color-scheme: light)" srcset="docs/how-light.svg">
  <img src="docs/how-dark.svg" width="880" alt="The hi-ai server and the window talk over 127.0.0.1 only, both on your computer. The server starts your agents as the real programs, one terminal each. It reads their session logs for the tokens of every turn, writes hooks after your yes, makes one git worktree per task, and keeps notes in git. Only the agents' own traffic leaves the computer.">
</picture>

Your agents run as the real programs, so everything you know about them still holds: their sign-in, their settings, their slash commands. hi.ai keeps its own notes and state as plain files in your home folder.

Because the server listens on 127.0.0.1 only, a page in another browser tab or a program on another computer cannot start, type into or install anything.

## Supported agents

hi.ai starts any command line agent you name. For seven of them the action bar knows the keys, each checked in a named version of the tool: [Claude Code](https://github.com/anthropics/claude-code), [Codex CLI](https://github.com/openai/codex), [Gemini CLI](https://github.com/google-gemini/gemini-cli), [OpenCode](https://github.com/anomalyco/opencode), [Antigravity](https://antigravity.google), [Hermes Agent](https://github.com/NousResearch/hermes-agent) and [Pi](https://github.com/earendil-works/pi). Its catalogue lists 31 agents with the install command for your system, the way to sign in, and the commands for plan mode, resume and one-shot runs. A fact the catalogue could not confirm at the tool's own source stays empty, and a button whose key is not confirmed stays off.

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

## What hi.ai does not do

- It is no agent and no model. It calls your agents; the thinking is theirs.
- It does not lock an agent in. An agent in a hi.ai terminal can do what it can do in your own terminal. The rules stop the agent's own tools; a program the agent starts can still do more.
- It has no account, no cloud service and no usage tracking.

## Built on

hi.ai brings other people's work into one window. These open source projects are inside it or run beside it.

| Project | What hi.ai uses it for | Licence |
| --- | --- | --- |
| [xterm.js](https://github.com/xtermjs/xterm.js) | the terminals in the pages | MIT |
| [Monaco Editor](https://github.com/microsoft/monaco-editor) | the side by side diff on the board | MIT |
| [Tauri](https://github.com/tauri-apps/tauri) | the desktop window | MIT or Apache-2.0 |
| [axum](https://github.com/tokio-rs/axum), [tokio](https://github.com/tokio-rs/tokio) | the server | MIT |
| [portable-pty](https://github.com/wezterm/wezterm), from WezTerm | a real terminal for every agent | MIT |
| [tungstenite](https://github.com/snapview/tungstenite-rs) | the live link between a page and its terminal | MIT or Apache-2.0 |
| [reqwest](https://github.com/seanmonstar/reqwest), [serde](https://github.com/serde-rs/serde), [ring](https://github.com/briansmith/ring) | downloads, JSON, checksums | MIT or Apache-2.0; ring: Apache-2.0 and ISC |
| [keyring](https://github.com/open-source-cooperative/keyring-rs) | your keys in the system keyring | MIT or Apache-2.0 |
| [ksni](https://github.com/iovxw/ksni) | the tray icon | Unlicense |
| [qrcode](https://github.com/kennytm/qrcode-rust) | the code that pairs a phone | MIT or Apache-2.0 |
| [llama.cpp](https://github.com/ggml-org/llama.cpp) | runs a model on your computer | MIT |
| [sherpa-onnx](https://github.com/k2-fsa/sherpa-onnx) | speech to text on your processor | Apache-2.0 |
| [codebase-memory-mcp](https://github.com/DeusData/codebase-memory-mcp) | the code graph | MIT |
| [Hex](https://github.com/anomalyco/hex) | dictation, when you have it installed | MIT |
| [OpenViking](https://github.com/volcengine/OpenViking) | note search, when you run it | AGPL-3.0 |

The last five are separate programs. hi.ai downloads or starts them only when you ask, and copies none of their code.

The models it offers for download keep their makers' licences: [Qwen](https://huggingface.co/Qwen) from Alibaba, [Gemma](https://huggingface.co/google) from Google, [Devstral](https://huggingface.co/mistralai) from Mistral AI and [BGE](https://huggingface.co/BAAI) from BAAI, in the files made by [Unsloth](https://huggingface.co/unsloth), [CompendiumLabs](https://huggingface.co/CompendiumLabs) and [LM-Kit](https://huggingface.co/lm-kit). For speech: [Parakeet](https://huggingface.co/nvidia/parakeet-tdt-0.6b-v3) from NVIDIA and [Whisper](https://github.com/openai/whisper) from OpenAI. The list of local models started from the one [Atomic Agent](https://github.com/AtomicBot-ai/atomic-agent) keeps.

[docs/LICENCES.md](docs/LICENCES.md) has the full account, with the licences of all Rust packages.

## Contributing

[CONTRIBUTING.md](CONTRIBUTING.md) has the checks a change must pass and the rules for the code. The pictures on this page are drawn by `tools/readme-art.py` and `tools/readme-how.py`, or recorded from the running app. The list of agents is written by `tools/readme-agents.py` from the catalogue.

## Licence

MIT or Apache-2.0, at your choice. [docs/LICENCES.md](docs/LICENCES.md) lists every part hi.ai builds on.
