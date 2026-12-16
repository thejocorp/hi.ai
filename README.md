# hi.ai

### From `"Hello, World!"` to `hi.ai`

*Built for AI professionals and newcomers ready to use AI like a pro.*

**Go from Prompt Engineering to Harness Engineering, all within a single app.**

<img src="docs/hero.svg" width="880" alt="The hi.ai picture in six designs in turn, html first. The line fn main() {println!(&quot;hello world&quot;);} is retyped until it prints hi.ai, then two agents work side by side in their own terminals: one builds a change, the other reviews it, the tests pass and the change is merged.">

## Why hi.ai?

For years, working with AI meant prompt engineering: typing into a chat box, or juggling scattered terminal windows, and hoping the model guessed right.

Reliability comes from harness engineering. A harness is the software around a model: the loop that runs it, its access to files and the terminal, its permissions, its memory and its checks. Agent = Model + Harness. Claude Code, Codex and OpenCode are agents of this kind that you run in a terminal, which is why they are called CLI agents.

hi.ai runs CLI agents side by side in terminals. Each task gets its own git worktree, the tokens of each turn are counted for Claude Code, Antigravity CLI and Hermes Agent, and a check command decides whether a change goes back to the agent. A guided setup takes a newcomer to a first answer, and the dragon in the title bar switches to Dragon mode, which hides every guide for someone who does not need them.

## Areas

Core areas are what hi.ai is built around. Experimental areas work, are newer and may change.

| Name | Status | Function | Benefit |
| --- | --- | --- | --- |
| Cockpit (parallel sessions) | core | Runs several AI agents side by side, each in its own terminal with its own folder and model. One row of buttons (plan, compact, context, side question, stop) types the right command for the agent in that terminal. Each terminal has find, a right click menu, links that run over several rows, and a silent bell that flashes the terminal's head. | Compare answers, split a job between agents and stop switching windows. A terminal lights up when its agent waits for you. |
| Plan & Board (git worktree isolation) | core | Gives each task its own git worktree and branch. A worktree is a second working copy of your project folder. You read the diff, let another agent review it, and merge. A check command you set runs in that worktree; when it fails, its output goes back to the agent, up to three rounds. | Each agent edits its own copy, so agents do not overwrite each other's files. |
| Brain & Context (shared memory) | core | Markdown notes in git that every agent can read in three sizes: one line, an overview, or the full text. An agent proposes a change and your yes writes it. A code graph answers "where is this used" from its index. Search by meaning is optional: the Brain card in Setup installs OpenViking beside hi.ai after your yes and shows the download size first. | Agents share context and decisions without you repeating prompts. |
| Tokens (per-turn token telemetry) | core | Under each terminal: the tokens the session loaded at the start and the tokens each turn added, cached ones included, read from the session records of Claude Code, Antigravity CLI and Hermes Agent. The other agents show no counts yet. A token is the unit a model reads and is billed by. An estimate is marked "about". | You see cost and context use before a session grows past your budget. |
| Start load (token cost at startup) | experimental | Every skill, tool server and rules file a session loads, with its token count. Keep what a job needs and switch off the rest. Trimming what a session loads at the start saves tokens on every turn, leaves more of the context window for the work and lowers cost and usage. The session carries only the skills the project needs. | A smaller start for every session. |
| Skills & Hooks (lifecycle hooks) | core | A hook is a command that runs at a set moment of an agent's work. Rules built on hooks: block reading `.env` files, require passing tests before an agent stops, format after each edit, check commits for keys. hi.ai writes agent hooks for Claude Code and Hermes Agent only; for every other agent the commit check runs as a git hook. hi.ai shows the change to your settings first and puts the old file back when you switch the rule off. | Mistakes are caught before your review. |
| Graph Canvas (prompt graphs) | experimental | Runs one task through a chain of steps instead of one prompt: it scopes the task into three questions, answers them side by side, writes the answer, checks it and sends it back when the score is too low. You watch each step work and open what went in and what came out. The parts of a session as switchable nodes, recipes and Recommended skills live on Skills & Hooks. | You see what each step of a prompt does, and why a checked answer is better than a first try. |
| Research (your research, kept by project) | experimental | Add research you made elsewhere, with any research tool: paste it or give a .md or .txt file on the page, or run `hi-ai research add <file> --project <name\|all>`. Or run a deep research with your own key at OpenAI, Perplexity or Google: pick the provider, type the question, and the report is kept the same way when it is done. hi.ai files it in your notes under the project it belongs to, and each agent that project uses gets an always current index of it through a skill link. `hi-ai research list` shows what is there. | Your research sits with the project, and your agents find it. I tried deep research with local models and with cloud models, and neither could really compete with Perplexity or Google deep research, which is why hi.ai lets you run those with your own key and keeps the report. |
| Checker (does it work as it should) | experimental | Code checks with the proof of each finding: what each agent loads at start and what that costs, rules and skills that overlap or run too long, missing tools and keys. You answer yes or no. An optional judge model can explain a finding once you pick one; it is off until then. | You see what is wrong with your setup and why, without a model. |
| Voice (speech to text) | experimental | Speak instead of typing. A small speech model runs on your computer, on a GPU when one is found (Setup names the GPU, the download and the memory first), else on the processor. Smaller options run on a laptop processor. You choose in Setup or in the first run wizard. The text lands in the box for you to edit. | Long prompts without the typing. |
| Enhance (prompt rewriting) | experimental | A button at the text fields rewrites what you typed for the job at hand. Undo gives your own words back. | A better prompt from your own draft. |
| Setup (guided first run) | experimental | The first start asks for Express (one summary and one yes, with the recommended choice at each of the nine steps), Manual (the nine steps one at a time) or Skip for now (open the app, every step stays open). The steps read your computer and advise which local model fits its hardware. Nothing downloads before your yes. Keys go to the system keyring. | You start without writing configuration. |

## From prompting to harness engineering

**For newcomers.** hi.ai starts guided. Setup offers Express, Manual or Skip for now. Express reads your computer, names the local model that fits it and takes you to a first answer after one yes. Manual goes through the nine steps one at a time. Setup also lists what is not set up yet and what each missing tool is needed for, and `hi-ai doctor` does the same in the shell. Every page carries a short guide: what the page is, how it works, what you gain, and each term in a sentence or two. The catalogue of agents and models is updated as new ones appear.

**For professionals.** Run agents on separate branches, enforce checks with hooks, read the token counts of every turn and keep decisions in one shared memory. The buttons for plan mode, compact, side questions, worktrees and skills, graph prompting and a start load you can measure sit in the same window. The dragon in the title bar, on every page, turns on Dragon mode, which hides all guides at once: the guide cards, the Setup chooser and wizard, the not-set-up notes, the model and tool tips and the first-run line. Setup then shows its nine steps at once, with short text and no chooser. The terminals, worktrees, checks and token counts are not affected. The terminals, worktrees, checks and token counts behave the same with it on or off. The choice is kept in your browser, and the first visit is guided.

## A look

The whole app: the Cockpit with opencode in one terminal and a shell in the other.

<img src="docs/screens/cockpit-dark.png" width="880" alt="The hi.ai Cockpit page. Two terminals sit side by side in the project tidewatch: a shell on the left after a check printed 3 passed, opencode on the right. Below them is the bar of buttons: Compact, Side question, Ask, Interrupt, Lesson for AGENTS.md and Review session.">

A second terminal opens next to opencode and runs the check.

<img src="docs/screens/cockpit-clip.gif" width="880" alt="In the Cockpit, opencode runs in one terminal. Split adds a second terminal beside it, where the check prints 3 passed.">

The Brain page. Every note lists the token cost of each size, so an agent reads only as much as the job needs.

<img src="docs/screens/brain-dark.png" width="880" alt="The Brain page with six notes of an example project. Each row has the note's one line and three token counts: its one line, its overview and its full text. Four notes are marked written, two derived.">

Rules as hooks. The rules of one project, three of them switched on.

<img src="docs/screens/rules-dark.png" width="880" alt="The Skills and Hooks page: the rules of one project. Block reading .env files, the commit check and Tests pass before the agent stops are on; the formatter and the usage rules are off. Each rule says who enforces it.">

The first start asks one question.

<img src="docs/screens/setup-dark.png" width="880" alt="The first screen of Setup: Express, Manual, or Skip for now.">

## Install

Paste one line and press Enter. It downloads the newest release from the [releases page](https://github.com/thejocorp/hi.ai-releases/releases) and installs it. From v0.1.3 on, each download is checked against the release's SHA256SUMS, and the line ends with "hi.ai vX.Y.Z is installed and verified." Start hi.ai and the setup wizard takes it from there.

**Linux and macOS.** Open a terminal (on a Mac: the Terminal app, in Applications, Utilities) and paste:

```sh
curl -fsSL https://github.com/thejocorp/hi.ai-releases/releases/latest/download/install.sh | sh
```

On Debian, Ubuntu, Kali and their relatives it installs the deb package and asks for your password once. Other Linux desktops get the AppImage in `~/.local/bin` and a menu entry. A Linux without a desktop gets the server alone, which you open in a browser. On a Mac it needs Apple silicon (M1 or newer) and puts hi.ai in Applications.

**Windows.** Open PowerShell from the Start menu and paste:

```powershell
irm https://github.com/thejocorp/hi.ai-releases/releases/latest/download/install.ps1 | iex
```

It installs hi.ai for your user, so it needs no admin rights, and adds it to the Start menu.

**Updates.** hi.ai looks for a new release when it starts and every hour after. When one is out, it asks you, and the status line at the bottom of every page shows "update to" with the new version until you take it. Update now downloads it, checks its signature, installs it and opens hi.ai again. On Linux the deb package asks for your password to install it. The server alone, without the app window, does not update itself: run the install line again.

I develop and use hi.ai on Linux; the Windows and macOS builds are new, so tell me in an [issue](https://github.com/thejocorp/hi.ai-releases/issues) what breaks. Every release is installed with the lines above on Linux, Windows and macOS before it becomes the newest. The files are not signed by Apple or Microsoft, so a file you download in a browser gets a warning (on Windows: More info, then Run anyway; on a Mac: System Settings, Privacy & Security, Open Anyway). The install lines download without a browser and get none.

## Build it yourself

You need git, Rust 1.89 or newer and a C compiler:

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
- It is young. I develop it on Linux. Every push is built and tested on Linux, Windows and macOS by GitHub's workflows.

## Settings files

hi.ai keeps its settings as plain JSON in `~/.config/hi.ai` (or `$XDG_CONFIG_HOME/hi.ai`) and its state in `~/.local/state/hi.ai`. Nothing in the program names a computer, a folder or an address: Setup finds what is on this computer and writes these files.

| File | What it holds |
| --- | --- |
| `agents.json` | Your agents, their models and efforts, which agent helps with which job, and `routes`: your own order of models for a job, in place of the shipped one |
| `usage-watch.json` | When the usage rule joins a session, and the most a session may load at its start |
| `switches.json`, `look.json`, `system.json` | Rules switched on, the design, and choices about this computer |
| `git-hosts.json`, `brain.json` | Where your code and your notes live |
| `agent-places.json` | Where an agent hi.ai does not know keeps its skills |

Keys are never in these files. A key lives in the system keyring, or, after your yes, in a file only you can read; the files hold only where it is. A missing file reads as not set up yet.

## Contributing

[CONTRIBUTING.md](CONTRIBUTING.md) has the checks a change must pass and the rules for the code. The pictures on this page are drawn by `tools/readme-art.py`, which reads the colours of a design from web/designs.json, or taken from the running app. `tools/readme-agents.py` writes the list of agents from the catalogue.

## Licence

MIT or Apache-2.0, at your choice. [docs/LICENCES.md](docs/LICENCES.md) lists every part hi.ai builds on.

The projects hi.ai builds on, with their licences: [NOTICE.md](NOTICE.md).
