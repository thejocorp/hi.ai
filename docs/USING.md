# hi.ai

Better results from the AI coding agents you already use.

hi.ai keeps your agents as they are. It runs your own CLI agents (Claude Code, Codex, Gemini CLI, OpenCode, Hermes, Aider, or any command) in terminals and adds what they lack: a view of what loads into each session and what it costs, one memory they all share, and guards that end every run with proof.

**Status: early.** Working today: a prompt graph (builder, critic, gate) you can watch while it runs, a start load page (`/budget`) that shows what loads into a Claude Code session before you type, part by part, plus how your sessions ran in the last 30 days; a canvas (`/canvas`) to switch those parts off and on; and an idea box (`/idea`) that turns an idea into a prompt, a plan and the skills and repos it needs.

## Screenshots

The pictures live in `docs/screenshots/`:

- `docs/screenshots/run.png`: a builder, critic and gate graph while it runs (`/`)
- `docs/screenshots/idea.png`: an idea turned into a prompt, a plan and its skills (`/idea`)
- `docs/screenshots/budget.png`: what loads into an agent session, part by part (`/budget`)
- `docs/screenshots/canvas.png`: the same parts as nodes you switch off and on (`/canvas`)
- `docs/screenshots/board.png`: the board with agents in their live terminals (`/board`)
- `docs/screenshots/brain.png`: the vault in three levels and a proposal waiting for a yes (`/brain`)
- `docs/screenshots/research.png`: a research run, stage by stage (`/research`)
- `docs/screenshots/setup.png`: missing tool cards with their install commands (`/setup`)

## Install

hi.ai is one program, `hi-ai`, with its web pages built in. There is no release yet, so the package below does not exist yet: build from source (further down) until the first release. GitHub's workflows build and test hi.ai on Linux, Windows and macOS on every push, and `packages.yml` builds the app for each (AppImage and deb, installer, dmg). The steps below are for Linux; I develop it there.

### From the package

The package is for x86_64 Linux, old or new: `hi-ai` in it is one static program that needs no system libraries.

1. Download `hi-ai-0.1.0-linux-x86_64.tar.gz` and `SHA256SUMS` from the releases page into one folder, for example `~/Downloads`.
2. Check the sum, unpack, read the install script, run it:

```sh
cd ~/Downloads
sha256sum -c SHA256SUMS     # must print: hi-ai-0.1.0-linux-x86_64.tar.gz: OK
tar -xzf hi-ai-0.1.0-linux-x86_64.tar.gz
cd hi-ai-0.1.0-linux-x86_64
less install.sh             # read it first; q quits
sh install.sh
```

If the check does not print OK, delete both files and download them again. Never run anything from an archive that failed the check.

`install.sh` copies `hi-ai` to `~/.local/bin` and then asks before it runs `hi-ai desktop install` (the app menu entry, see Desktop). It runs as your own user and uses only the unpacked files in this folder. The folder also holds the README, the licences and `THIRD-PARTY-LICENSES.txt`.

3. If `install.sh` says `~/.local/bin` is not on your PATH, run this line now and add it to the end of `~/.profile`, so new terminals have it too:

```sh
export PATH="$HOME/.local/bin:$PATH"
```

### From source

You need git, Rust 1.89 or newer (`cargo --version`; system packages are often older, https://rustup.rs has the current one) and a C compiler (`cc`, from gcc or clang).

```sh
git clone <the repository address> hi-ai
cd hi-ai
cargo build --release
mkdir -p ~/.local/bin
cp target/release/hi-ai ~/.local/bin/
```

Then add `~/.local/bin` to your PATH as in step 3 above. `cargo test` runs the tests. `tools/package` makes the release archive (see CONTRIBUTING.md).

## First run

```sh
hi-ai doctor
```

It lists what this computer has and what is missing: git, a CLI agent, `agents.json`, the usage command, the state and vault folders, the port, and the optional tools, each missing one with the install command for your system. It only reads. It exits 0 when git and the state folder are fine and the port is free. On a new computer most lines say missing; that is fine for a first look.

Then start hi.ai in one of two ways:

```sh
hi-ai           # starts the server in the background and opens the app window (also: hi-ai open)
hi-ai serve --dry   # the server in this terminal on canned answers, ready before you add an agent or key; Ctrl-C stops it
```

With `--dry`, open http://127.0.0.1:8650 in your browser. In the terminal it also asks `Idea:`; a line you type there runs the graph as a task. If the port is taken, pick another: `HI_AI_ADDR=127.0.0.1:8660 hi-ai serve --dry`.
Plain `hi-ai` needs a desktop session; on a computer without a screen it runs the server here and prints the address instead. `hi-ai desktop install` also adds the name `hi.ai` next to `hi-ai` (a link on Linux), and `hi-ai desktop remove` takes it away again. Minimise the window to keep hi.ai in the tray; closing it asks first, then quits hi.ai. The tray menu and `pkill -x hi-ai` quit it too.

Every page works on canned or empty data before you add an agent. To run your own tasks, list your CLI agents in `~/.config/hi.ai/agents.json` (see Agents and models). With an agent CLI on your PATH, the `/setup` page offers a starter file and writes it after a yes.

## Features

| Feature | Page | Command |
| --- | --- | --- |
| Your turn: everything waiting for you across the project | `/turn` | page only |
| Prompt graph: builder, critic and gate, watched while it runs | `/` | `hi-ai serve [graph.json] [--dry]`, then a task at `Idea:` |
| Idea box: an idea becomes a prompt, a plan and the skills and repos it needs | `/idea` | page only |
| Start load: what loads into an agent session, your sessions of the last 30 days, rules that disagree | `/budget` | page only |
| Canvas: switch those parts off and on, save a recipe as JSON Canvas | `/canvas` | page only |
| Agents: calls, seconds, tokens and cost per agent and model | `/agents` | page only |
| Requests: every request sent to an agent or a model | `/requests` | page only |
| Board: tasks, live terminals, one worktree per task, diff and merge | `/board` | page only |
| Brain: the vault in three levels, proposals that wait for your yes | `/brain` | `hi-ai brain help` |
| Report check: every cited source fetched and each claim marked | `/reports` | `hi-ai report check <file>` |
| Research: a cited report in ten saved stages | `/research` | `hi-ai research start "<question>"` |
| Code graph: where a function is used | `/code` | `hi-ai code index <path>`, `hi-ai code where <name>` |
| Setup and health | `/setup` | `hi-ai doctor` |
| Desktop: app window, tray, menu entry | | `hi-ai`, `hi-ai desktop install` |

### Working modes and the idea box

In the Cockpit (`/idea`) next to the open buttons, and on the Board (`/board`) beside Agent and model, you can pick how an agent starts: `as usual` (default), `plan` (reads and plans, changes nothing), `build` (may edit files; asks before other risky actions) or `review` (read only, for checking someone's work). Each Cockpit terminal pane has a **Write or speak** button that focuses Your idea and targets that terminal with Send; each Board terminal has a **Write or speak** link to the Cockpit for that terminal. Everything sent goes through the terminal send route and is kept in `/requests`.

Still in the terminal itself: the agent's own menus and pickers, free text answers to its questions, and long back and forth. Write or speak in Your idea for the rest.

Start flags checked on 15 Nov 2026 against each tool's `--help` (and Pi's docs):

| Agent | plan | build | review |
| --- | --- | --- | --- |
| Claude Code (`claude` 2.1.325) | `--permission-mode plan` | `--permission-mode acceptEdits` | `--permission-mode plan` |
| Codex CLI (`codex` 0.163.0) | `--sandbox read-only` | `--sandbox workspace-write --ask-for-approval on-request` | `--sandbox read-only` |
| Gemini CLI (`gemini` 0.64.0) | `--approval-mode plan` | `--approval-mode auto_edit` | `--approval-mode plan` |
| Antigravity CLI (`agy` 1.5.9) | `--mode plan` | `--mode accept-edits` | `--mode plan` |
| Pi (`pi` 1.3.0) | `--tools read,grep,find,ls` | no flag (starts as usual) | `--tools read,grep,find,ls` |

Hermes Agent (`hermes` 0.21.6) has no start mode (inside the session `/plan` writes a plan). OpenCode (`opencode` 2.0.32) has no start mode (`--agent` exists only on `opencode run`, not on the interactive command; inside the session `Shift+Tab` switches its agent). Any other agent opens as usual and says that hi.ai has not checked a start mode for it.

## What it will do

1. **Idea intake.** Type or speak an idea; get a prompt, a plan, and only the skills and repos that matter.
2. **Context budget.** See what loads into an agent session and what each part costs in tokens, and which rules contradict each other.
3. **Brain.** One Markdown vault in git for all agents, served in three levels: one line, an overview, the full text. Agents propose changes; you approve them.
   `hi-ai brain propose` is the only write path: hi.ai's own tools write to the vault only after your yes. An agent running as your user could still write files directly, so the guard is that it is told to propose and hi.ai offers only that way in. Isolation in a separate user or a sandbox comes later.
   OpenViking can serve the same vault over its HTTP API, as a separate unmodified service (AGPL); see Brain server.

   **Note fields.** A note can say what it is and how far to trust it, in its front matter: `kind` (preference, decision, fact, observation, external or guess), `verified` (the day someone checked it), `check_after` (the day to check it again), `source`, `status` (active or superseded), `superseded_by` and `scope` (a project, or all). `kind` and `status` are read without regard to case.

   **When a line warns.** Before a note that agents or you read, hi.ai puts one line. A note past its `check_after` says when it was checked and when it was due. A note of kind external says it can change. A note of kind guess says it is a guess, not a source, and never goes into a prompt. A note with a kind but no dates says it is not checked yet. A fresh note and a note with no fields get no line; the Brain page marks a note with no fields as "not checked yet". The check times are estimates: preference 180 days, decision 30, fact 14, observation 7, external 3, guess 0.

   **Dates.** The dates are stamped on the day you say yes, in your local day, and only when a proposal sets or changes a note's kind, or says with `--checked` that the note was checked again. Fixing a typo does not make a note checked. The proposal page shows the note as it will be written. A `verified` date in the future counts as unreadable.

   **Old notes.** On the Brain page, "Propose fields for N notes" makes one proposal for every note that has no kind. They get kind observation and no check date, because nobody checked them. One yes writes all of them in one commit. Change a kind later with `hi-ai brain propose <path> --why "..." --kind fact`.

   **Superseded.** A note with `status: superseded` is left out of find, the list, the Cockpit's notes and the OpenViking index. Reading it names its replacement: the note `superseded_by` points to, or the end of a chain of replacements, when that note exists and is active. Otherwise it says no replacement is named.

   **Research.** A finished research run proposes its note to the vault as a note of kind external; it waits for your yes like any other change.

   **The Brain card.** Setup has a Brain card: notes only, notes plus search by meaning, and other memory tools (listed with why none is offered yet). Each choice says what it needs and what leaves the computer. Search by meaning is recommended only when OpenViking is set up and answers. With notes only picked, hi.ai does not use OpenViking even when it is set up. Picking downloads nothing.
4. **Graph canvas.** Prompts, skills, rules and repos as nodes with their token weight. Switch them on and off, wire agent flows, save a working graph as a recipe.
5. **Agents and models.** Any CLI agent, any model. Usage aware: the cheapest one that can do the job.
6. **Board and live terminals.** Every running agent has a terminal, its own git worktree, and a card. Each card shows its six steps (Brief, Build, Check, Round, Look, Merge) and which one it is on. Automatic rounds (running the project's check command when a turn ends and sending failures back to the agent, up to three rounds) are off until you turn them on for a project on `/projects`. On Unix, a card's terminal stops an ordinary `git push` through its environment (`GIT_CONFIG_COUNT`, needs git 2.31 or newer) and shows why, without writing to your repository; it does not stop `--no-verify`, `git -c`, a push from another folder, or tools with their own stored credentials, and on Windows there is no hook. Its questions arrive as cards you answer. Paste, drop or pick a picture or file in the task or the terminal; long pasted text in the task becomes a `.txt` file. hi.ai saves them in `~/.local/state/hi.ai/files/` and gives the agent the path (a Claude Code agent may read that folder without asking).

   **Builders run once per round.** Also off until you turn it on for a project on `/projects`. The builder gets the brief as one prompt and exits when it is done. With automatic rounds on, hi.ai then commits its work, runs the check and starts the same agent again in the same worktree with the brief and the failing lines, up to three rounds. This works with any agent that has a one-shot form, not only agents with hooks.

   **Preview pictures.** While a card's preview link is up, Take pictures saves a desktop (1440 wide) and a phone (390 wide) screenshot with your Chromium browser under `~/.local/state/hi.ai/files/pictures/` and shows them on the card.

   **Phone.** The Phone card at the bottom of the board switches the phone link on. hi.ai then also listens on this computer's address in a private mesh network (a mesh VPN in 100.64.0.0/10, never the open internet) and shows a QR code. Scan it once with the phone; the code works once, for 10 minutes. The phone then has the board, the agents' terminals with a reply box and keys (Enter, Esc, Up, Down, Tab), the agents' questions as buttons, and pictures from the camera roll. Only those views are open to it, and only a paired device gets access. The link switches off after 30 quiet minutes, with Switch off, or when hi.ai stops; after a restart of hi.ai the phone pairs again. The computer and the phone must both be in that mesh network.
7. **Research.** The research engine and the report checker below work today. A Research space is being built: you add deep research you made elsewhere, with any research tool, it is filed by the project it belongs to and shared with the coding agents that project uses.
   The checker works now: paste a report on `/reports` or run `hi-ai report check <file> [--max-claims N]`. hi.ai fetches each cited source once (public addresses only, 2 MB cap), keeps a copy, finds the passage, and your agent marks each claim supported, partly, contradicted or not checked. It uses the `idea` agent; `HI_AI_JUDGE=agent/model` picks another. A small model misreads flags and defaults, so use a mid model for marks you rely on, and open the kept copy before you trust a mark.
   The research engine runs ten stages (scope, questions, searches, fetch, passages, claims, check, counter search, report, audit) and saves each one as a JSON file under `$XDG_STATE_HOME/hi.ai/research/<id>/`. Start it on `/research` or with `hi-ai research start "<question>" [--max-sources N]` (default 12, at most 30); `resume <id>`, `stop <id>` and `show <id>` do the rest. A stopped or failed run starts again at the first missing stage and reuses stored pages. Every claim must cite stored passage ids (`[p1]`); a claim citing an unknown id is dropped and counted. The report is written by code from the claims and marks, so each fact sentence carries its `[p<n>]` links. The stages run on the agent of `idea` (or `HI_AI_JUDGE`).
   Search, in this order: your own SearXNG (an outside service, with the `json` format enabled in its settings): its address saved on the Setup page in `~/.config/hi.ai/searxng.json`, or `HI_AI_SEARXNG=http://host:port`, which wins; else the agent named by `"search"` in agents.json, for example `"search": "searcher/small"`; else the run stops at the searches stage and says so. The search agent must be allowed to use its web search. With the claude CLI that is `--allowedTools WebSearch` in the agent's `command`, and it must come before the other options, because hi.ai adds the model flag and then the prompt as the last arguments and a tool list swallows the next plain word. Paid search keys come later.
8. **Setup and health.** When a tool is missing, a card says what, why, what happens without it, and the install command for your system.
9. **Code graph.** Ask where a function is used and get file, line and caller from a graph instead of reading files: `hi-ai code index <path>`, `hi-ai code where <name>`, or the `/code` page. Needs the MIT tool codebase-memory-mcp, binary only.

Every run gets guards: proof before done, a usage meter, rules that stick, a clean exit, the right machine, preview before visual changes, and a leak guard.

## Run the demo

```sh
cargo run -- serve           # the live model when a key is set, a dry run without one
cargo run -- serve --dry     # the graph runs on canned answers alone
cargo run -- serve my-graph.json   # your own graph
cargo test
tests/window_minimise.py     # the Qt window: minimise to the tray, show, maximise, on a hidden X screen with its own KWin
```

Open http://127.0.0.1:8650. Set `HI_AI_ADDR` to listen somewhere else.
hi.ai answers only to `127.0.0.1`, `localhost`, `[::1]` and the listen address, each with its port, keeping web pages from reaching it through another name. To use another name, list it with its port in `HI_AI_HOSTS`, comma separated, for example `HI_AI_HOSTS=hi.lan:8650`.
A demo node without an `agent` field asks the writer picked for the idea box (Setup, Connections): your own agent, or a model server added on Setup. Without one, or with `--dry`, it answers with canned text and the status line says `brain: dry run`; with one it says `brain: live model`. In hi.ai proper, every node runs a CLI agent instead.

## Agents and models

`~/.config/hi.ai/agents.json` lists your CLI agents and their models. hi.ai adds the prompt as the last argument and reads the answer from stdout.

```json
{
  "idea": "coder/small",
  "agents": [
    {
      "name": "coder",
      "command": ["claude", "-p", "--output-format", "json"],
      "model_flag": "--model",
      "cwd": "/home/me/scratch",
      "usage": ["usage-now"],
      "models": [
        {"name": "small", "id": "haiku", "in_per_mtok": 1.0, "out_per_mtok": 5.0},
        {"name": "default"}
      ]
    }
  ]
}
```

- `name` of a model is what pages show, `id` goes after `model_flag`. A model without `id` skips the model flag.
- `idea` is the agent and model of the idea box: your own agent, or a model server added on Setup (any OpenAI compatible endpoint, local or paid). A model server gets hi.ai's own instructions for coding work orders as its system message; an agent gets the work order alone. `HI_AI_AGENT` (a command line) overrides it.
- `judge` is the agent and model that marks report claims and runs the research stages. Empty means the idea agent. `HI_AI_JUDGE` overrides it.
- An `llm` node with `"agent": "coder/small"` runs that agent instead of the idea box's writer. An unknown agent or model stops the run before it starts. These nodes also run with `--dry`; `--dry` stops only the writer of nodes without an agent. See `examples/two-agents.json`.
- `usage` runs once before a graph that uses the agent. A line with STOP refuses the run, SLOW DOWN shows a warning.
- Every call adds one line to `$XDG_STATE_HOME/hi.ai/agent-calls.jsonl` (default `~/.local/state/hi.ai/`): time, agent, model, node, the program's file name (without arguments or prompt), prompt characters, exit status, seconds and tokens when the agent reports them. The prompt text and the environment are never logged.
- `/agents` shows calls, median seconds and tokens of the last 20 calls, cost per call and the last usage line.

Without an agent, the idea box shows the best word matches with a plain three step plan.

The idea box also takes your voice when [Hex](https://github.com/anomalyco/hex), a local dictation app, is installed and running: press Speak, say the idea, press Stop, and the words land in the box. `HI_AI_VOICE` points at another command with the same CLI.

## Setup and health

**Connections** on `/setup` sets which agent and model does each job (idea box, reports and research, web search) and adds a CLI agent found on this computer with its default model. Each change is saved in `agents.json` at once, only when the new file still loads; the step before stays as `agents.json.bak`.

`/setup` (or `hi-ai doctor`, plain text, exit 0 when git and the state folder are fine and the port is free; `hi-ai doctor --json` for scripts) checks this computer: git, a CLI agent, `agents.json`, the usage command, the state and vault folders, and the optional tools (codebase-memory-mcp, Hex, Chromium, a SearXNG address). Each missing tool gets a card: what needs it, what hi.ai does without it, and the install command for your system (Debian or Ubuntu, Arch, Fedora, read from `/etc/os-release`). The Install button asks first, shows the exact command, then runs it in a hi.ai terminal. A command comes only from a table in `src/setup.rs`, each with its source URL in a comment. Where a tool's own docs offer only a script piped to a shell, the card links to the install page instead of showing a command. When `agents.json` is missing and a CLI agent is on PATH, the page offers a starter file and writes it only after a yes, leaving existing files untouched. `HI_AI_SETUP_SHOW=1` makes the terminal print the command instead of running it.

## The graph file

A graph file such as `examples/graph.json` (the one built in) has `start`, `max_steps` and `nodes`. Each node has an `id`, a `label`, a `kind` and a place on the canvas (`x`, `y`; the page fits the view to the nodes).

| kind | what it does |
| --- | --- |
| `llm` | fills `prompt`, asks the model, goes to `next` |
| `gate` | reads the last `SCORE: n` in node `from`, goes to `pass` when n is at least `min`, else to `fail` |
| `out` | fills `prompt` without the model, goes to `next` |

In a prompt, `{task}` is the task and `{some_id}` is the latest answer of that node (empty before it ran). `end` stops the run. hi.ai checks every edge when it starts.

## Desktop

Linux only. Two icons: `{hi}` marks the shortcut that starts hi.ai, `{ai}` marks hi.ai while it runs (the window in the taskbar and the tray).

```sh
hi-ai desktop install                 # menu entry, both icons, in ~/.local/share
hi-ai desktop install --desktop-icon  # also a launcher on your desktop folder
hi-ai desktop icons                   # the installed icons in the picked design (a new pick does this by itself)
hi-ai                                 # start the server if needed, open the app window (hi-ai open does the same)
hi-ai desktop remove                  # delete what install wrote
```

- `hi-ai open` starts the server in the background (log in `~/.local/state/hi.ai/server.log`) with the tray on, then opens the app window: a Qt window (PyQt6 with WebEngine) in the app colours; on KDE its title bar and buttons take them too, from `hi-ai.colors`, while the desktop scheme stays as it is. Minimise hides it into the tray, close asks and then quits hi.ai. Without PyQt6 WebEngine it opens a Chromium app window with its own profile; closing that one leaves hi.ai in the tray. A second `open` only opens the window. Without Chromium or Chrome it uses `xdg-open`.
- The tray icon (StatusNotifierItem) works with KDE Plasma, GNOME with the AppIndicator extension and waybar. Its menu has "Open hi.ai" and "Quit hi.ai"; Quit stops the server and its terminals. Without a tray host, it writes one log line and keeps running. `hi-ai --tray` shows the tray for a server you start by hand.
- Every file install writes carries `X-hi-ai=1`. Install never overwrites a file without it, and remove deletes only files with it.

## Brain server

[OpenViking](https://github.com/volcengine/OpenViking) (open source, AGPL-3.0) can serve the vault: a one line summary and an overview for each note, and search by meaning. hi.ai only talks to it over HTTP; the vault stays the truth and `hi-ai brain sync` copies it there. Without it, agents read the vault folder.

On this computer, with a local embedding model and a hosted model writing the summaries:

1. `uv tool install openviking`, then `uv pip install --python ~/.local/share/uv/tools/openviking/bin/python "llama-cpp-python[server]"`.
2. Put an English embedding model at `~/.cache/openviking/models/bge-small-en-v1.5-f16.gguf` (67 MB, from CompendiumLabs/bge-small-en-v1.5-gguf).

   Or use Setup's Brain card to set up the embedding model instead: it runs at `http://127.0.0.1:8095/v1` when hi.ai needs it, and `VIKING_EMBED=hi.ai tools/viking-up` then skips its own embedding server.

3. `~/.openviking/ov.conf`: `server.host` 127.0.0.1, `server.root_api_key` `${OPENVIKING_ROOT_KEY}`, `embedding.dense` provider `openai` at `http://127.0.0.1:1934/v1` with dimension 384, `vlm` provider `openai` at your model server's address with a key placeholder such as `${NAME_API_KEY}`. Put a random root key in `~/.config/api-keys/openviking` (mode 600).
4. `tools/viking-up` starts the embedding server and OpenViking on 127.0.0.1 and hands OpenViking its keys: the root key, and for every `${NAME_API_KEY}` in ov.conf the file `~/.config/api-keys/name`. Make an account with the root key (`POST /api/v1/admin/accounts`, see OpenViking's accounts guide) and keep its user key in its own file; only a user key can read notes.
5. `~/.config/hi.ai/viking.json`:

```json
{"url": "http://127.0.0.1:1933", "key_file": "~/.config/api-keys/openviking-hiai", "start": ["~/path/to/hi-ai/tools/viking-up"]}
```

hi.ai runs `start` at startup when OpenViking fails to answer.

**One click instead.** After the embedding model, the Brain card on Setup has "Install OpenViking": it shows the download (about 375 MB), the disk it takes (about 1 GB) and the memory it needs (about 0.5 GB) first, then gets uv's own build, a Python uv manages and OpenViking 0.5.5 into `~/.local/share/hi.ai/openviking/` (nothing system wide, no sudo). It runs on 127.0.0.1:8096 while hi.ai runs, uses the embedding job on 127.0.0.1:8095, makes its own account with a key only you can read, writes `viking.json`, checks that it answers and copies your notes in. "Short lines written by" picks what writes each note's short line and overview: the local model when it fits, else one of your model servers, else none; without a writer search by meaning still works, but results come without short lines. A cloud writer receives the text of your notes, and its key reaches OpenViking only through its environment. "Uninstall OpenViking" removes the folder, the index and `viking.json`; the vault stays. An OpenViking you set up yourself is left as it is. `HI_AI_VIKING` and `HI_AI_VIKING_KEY` override the file. Then `hi-ai brain sync`; the Setup page shows whether OpenViking answers.

## Models: local, API or subscription

The Setup page starts with **Get started**: subscription agents (CLI agents you sign into), API keys (pay per use), or local models (everything on this computer). Each way shows its three steps, and a table shows what each feature needs and whether it runs fully local.

**Models** on the Setup page shows this computer's memory and graphics cards, which model size fits, and the model servers that answer on this computer (Ollama, llama.cpp, LM Studio, vLLM). One click adds a model as an agent; a paid API needs its address, model and key. The key is kept in `~/.config/api-keys/hi-ai-<name>` (mode 600); `agents.json` names the file, never the key.

The model list (sizes, memory, licences, cloud offers) is built into hi.ai, so it works offline. Once a day hi.ai also fetches the public list from [thejocorp/hi-ai-models](https://github.com/thejocorp/hi-ai-models) and keeps it only when its ed25519 signature matches the key built into hi.ai and its check day is newer. The fetch sends nothing about you. `HI_AI_CATALOG_URL` and `HI_AI_CATALOG_KEY` (hex public key) point it elsewhere; `HI_AI_CATALOG_URL=` (empty) turns the fetch off.

Such an agent runs `hi-ai ask`, which sends the prompt to the server's OpenAI compatible `/chat/completions` and prints the answer like a CLI agent, so the idea box, graph steps, research and reports can all use it:

```sh
hi-ai ask --endpoint http://127.0.0.1:11434/v1 --model <id> "Explain RAG in one sentence."
hi-ai ask --endpoint https://openrouter.ai/api/v1 --key-in keyring:hi-ai-openrouter --model <id> "..."
```

`--extra` adds request fields a server wants beyond the model and the messages, as a JSON object, for example `--extra '{"reasoning_effort": "low"}'`; put it in the agent's `command` in `agents.json` and every call of that agent sends it.

The whole app runs on local models: the idea box, graphs, research (with SearXNG as the web search), reports, the brain server, the code map and dictation. Board tasks need an agent that edits files in a terminal; opencode or aider pointed at a local model server do that. For research reports of good quality, use a model of the 30B class or larger as the judge.

## Guide

Every page has a guide under its title: what the page is, why it matters, how it works in three steps, one thing to try, and the terms it uses (agent, context, start load, skill, graph prompting, RAG, embedding, OpenViking and more), each explained in a sentence or two. The Guide switch in the title bar turns it off and on for every page; the choice stays in the browser.

## Projects

A project is a name and its folder (`/projects`). The title bar of every page shows the open project; pick another there, or All projects. The board then shows the tasks whose folder lies inside the project's folder and fills that folder in for a new task. New project creates the folder when missing; the page also offers git repos in `~/src` outside your project list. Removing a project forgets the entry only: its folder and its tasks stay. Kept in `$XDG_STATE_HOME/hi.ai/projects.json`.

## Research setup

Research setup (`/seat`) starts with one choice of three ways to do deep research. hi.ai remembers it in `~/.config/hi.ai/research-way.json`.

- **In my own browser.** hi.ai opens your question on a research site you pick, in your default browser, where you are already signed in. Copy the answer there, paste it on the page, and hi.ai saves it as markdown in `$XDG_STATE_HOME/hi.ai/seat/` and hands it to the report checker. Your own browser handles it, so human checks and Google sign in work as usual. The sites are a name and an address each (Perplexity, Gemini, ChatGPT and Claude to start); edit the list on the page, saved in `~/.config/hi.ai/research-sites.json`. An address with `{q}` in it carries the question in the link. An address without it opens the start page and copies the question for you to paste. All built in sites omit `{q}`, because their own documentation leaves it unconfirmed.
- **With my own key.** hi.ai's own research engine on the Research page, with a model server you added under Models in Setup (an address, a model and a key).
- **With a model on this computer.** The same engine, with a model server on this computer from Models in Setup.

The page shows what the two engine ways have now: the model servers Setup added, the model that does the research steps (the judge, else the idea box model) and the web search, each by its name, or "not set". Models and web search are set under Connections in Setup.

**Advanced: automatic seat** (folded on the page, or `hi-ai seat open [site]` and `hi-ai seat ask <site> "<prompt>"`) is one Chromium profile in `$XDG_DATA_HOME/hi.ai/seat` that hi.ai types into and reads from. Many sites block a browser driven this way (a "verify you are human" check that never passes, a refused Google sign in): use your own browser for those. You sign in there once, by hand. hi.ai never reads, keeps or logs a password or cookie.

- hi.ai starts it with DevTools on 127.0.0.1 only, on a port Chromium picks itself; the profile folder is readable by you alone.
- Fill types your prompt into the site's box. hi.ai never presses send: you do, because fully automatic use of a consumer AI site can break its terms.
- hi.ai then waits until the answer stands still (or you press Take answer), saves it as markdown with numbered sources in `$XDG_STATE_HOME/hi.ai/seat/`, and hands it to the report checker. `seat ask` prints the answer file and the checker result id.
- Sites: Perplexity, and Any page (skips fill and takes the page in front). The selectors for each prompt box, answer and stop button are built in and still untried on the live site. When a site changes, copy the list from `src/seat.rs` to `~/.config/hi.ai/seat-sites.json` and fix it. The page says which selector matched, and says plainly when they miss.
- Agents will use the seat too. That part is planned for later.
- `xvfb-run -a cargo test seat_round_trip -- --ignored` runs a whole round trip against a fake chat site on 127.0.0.1 (needs Chromium and xvfb; offline).

The first round trip of the automatic seat, with your own Perplexity account:

1. Open hi.ai, go to Research setup, open Advanced and press Open seat.
2. Sign in to Perplexity once in the window that opens.
3. Pick Perplexity, type a prompt, press Fill, then press send in the seat window.
4. Press Take answer if the answer fails to arrive on its own.
5. Open the checked report from the link under Progress.

## Requests

The **Requests** menu item and `/requests` show every request hi.ai sends to an agent or a model, newest first (the last 500 shown, filterable by project, agent and state). Each entry lists its kind (such as idea prompt, card start, cockpit send, round, review, enhance, brief, report, research, brain, setup or graph step), who sent it, the agent and model, its state (`waiting`, `running`, `sent`, `done`, `failed`), the seconds it took, the input and output tokens when the agent reports them (`–` when unknown), any error and the text sent.

The record lives in `$XDG_STATE_HOME/hi.ai/requests.jsonl` (default `~/.local/state/hi.ai/requests.jsonl`), next to the call log (`agent-calls.jsonl`), created private to your user (mode 0600). When it grows past 4 MB, hi.ai moves it to `requests.1.jsonl` (one older file kept and not shown on the page; the one before it is dropped). Request text is cut at 2000 characters and passed through the same secret guard as exports and round messages (lines with a private-key block or a private word are left out). A line typed straight into an agent terminal is recorded when you press Enter, as "typed in terminal" with the state sent (what the agent does next is not told). Shell terminals are not recorded, and neither are single keys (`Esc`, `Tab`, `Ctrl+C`, arrows). Do not type a password into an agent terminal: the secret guard catches keys and private words, not every secret.

## Data and privacy

hi.ai keeps its data on this computer, in these places. `XDG_STATE_HOME` and `XDG_DATA_HOME` move the two big ones.

| Where | What |
| --- | --- |
| `~/.config/hi.ai/agents.json` | your agents and models; you write it, or `/setup` writes a starter after a yes |
| `~/.config/hi.ai/private-words` | the leak guard's word list, only for people who commit to hi.ai |
| `~/.local/state/hi.ai/` | `agent-calls.jsonl`, `requests.jsonl` (and `requests.1.jsonl`), `board.json`, `brain-reads.jsonl`, `files/` (pictures and pastes for the board), `proposals/`, `reports/`, `research/`, `server.log` |
| `~/.local/share/hi.ai/` | `vault/` (your notes, unless `HI_AI_VAULT` points elsewhere), `window/` (the app window's own browser profile), `window.py` and `hi-ai-<design>.colors` (the Qt app window and the title bar colours of each design), `icons/` (the tray icon of each design) |
| `~/.local/share/applications/hi-ai*.desktop`, `~/.local/share/icons/hicolor/scalable/apps/hi-ai*.svg` | the menu entry and icons from `hi-ai desktop install`; a new design repaints these icons (only those it wrote) |
| `<repo>/.hi-ai/worktrees/<card>` and the branch `hi-ai/<card>` | one git worktree per board task; a line in `.git/info/exclude` keeps it out of `git status` |

hi.ai also reads, and never writes, your agent's own folder (`~/.claude`, or `HI_AI_CLAUDE_HOME`) for the start load pages, and the repos under `~/src` (or `HI_AI_REPOS`) for the idea box.

What is stored:
- Each agent call adds one line: time, agent, model, node, the program's file name, prompt characters, exit status, seconds and tokens.
- Board cards keep the task text and your findings. Reports and research runs keep copies of the pages they fetched. A proposal keeps the note text it proposes. The brain read log keeps the note path and level.

What is never stored or logged: the prompt text in the call log (`agent-calls.jsonl`), a call's arguments, the environment, keys and passwords, or what you type straight into a terminal. A model server's key is read from where its `--key-in` points (the system keyring, or a file you named) when a call needs it, and written nowhere.

What leaves this computer:
- hi.ai listens on 127.0.0.1 and answers only to local host names (see Run the demo), keeping other machines and other web pages out.
- Network traffic starts only with you, except the daily check of the public model list (see Models; it can be turned off). Three things send: the demo model call when a key is set (the prompt goes to that service), the report check and research (they fetch the pages they cite or find, public addresses only), and an Install button on `/setup` (it runs the command it showed you, after your yes).
- Your CLI agents run as you, in terminals, and send what they always send, keeping their normal network access.

## Uninstall

Stop hi.ai, remove what `desktop install` wrote (only files that carry hi.ai's mark), then the program:

```sh
pkill -x hi-ai
hi-ai desktop remove
rm ~/.local/bin/hi-ai
```

Then delete the data you are done with. The vault holds your notes; copy `~/.local/share/hi.ai/vault` first if you want to keep them.

```sh
rm -rf ~/.local/state/hi.ai ~/.local/share/hi.ai ~/.config/hi.ai
```

In each repo you used on the board, the task worktrees and their branches stay until you remove them:

```sh
cd <repo>
rm -r .hi-ai && git worktree prune
git branch --list 'hi-ai/*'     # then git branch -D each one you are done with
```

## Leak guard

Before every commit, `tools/leak-guard` checks the staged changes for key shapes and for the words in your private list (`~/.config/hi.ai/private-words`, one per line, kept outside the repo: machine names, addresses, paths). A hit blocks the commit and names only the file. Turn it on once per clone:

```sh
git config core.hooksPath .githooks
tools/leak-guard --test     # self-check
tools/leak-guard --all      # check every tracked file
tools/leak-guard --history  # every commit, message, author and branch name; word numbers only
```

## Licence

MIT OR Apache-2.0, at your option ([LICENSE-MIT](LICENSE-MIT), [LICENSE-APACHE](LICENSE-APACHE)). The licences of all parts are in [docs/LICENCES.md](docs/LICENCES.md).

Unless you say otherwise, any contribution you submit for inclusion in hi.ai, as defined in the Apache-2.0 licence, is dual licensed as above, without any extra terms.
