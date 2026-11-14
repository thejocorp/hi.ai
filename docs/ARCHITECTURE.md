# Architecture

One Rust binary, `hi-ai`. `src/main.rs` reads the command line. A subcommand (`doctor`, `brain`, `code`, `report`, `research`, `open`, `desktop`, `hook`) does its job and exits. Anything else loads a graph and starts an axum server on 127.0.0.1:8650. The pages in `web/` are built into the binary with `include_str!`, so nothing is served from disk.

## Modules

| File | What it does |
| --- | --- |
| `src/main.rs` | the command line, the graph runner (`llm`, `gate` and `out` nodes), the direct demo model, the router and the host check |
| `src/agent.rs` | `agents.json`, runs a CLI agent with the prompt as its last argument, the call log, the usage line |
| `src/idea.rs` | the idea box: matches skills and repos by their words, then an agent writes the prompt and plan |
| `src/budget.rs` | reads an agent's config and session logs and measures what loads at start, part by part |
| `src/calls.rs` | the session log reader: tokens per call and skill use over a time window |
| `src/conflicts.rs` | finds rules that disagree across rule files, read only |
| `src/canvas.rs` | the start load parts as a JSON Canvas document |
| `src/board.rs` | board cards and columns, starts agents in terminals, turns hook calls into question cards |
| `src/term.rs` | real terminals (portable-pty), the replay buffer, the websocket, the origin check |
| `src/work.rs` | one git worktree per card, the diff and the merge |
| `src/brain.rs` | the vault index in three levels and `hi-ai brain` |
| `src/proposal.rs` | a change to the vault waits as a proposal; a yes writes and commits one path |
| `src/report.rs` | the report checker: fetches each cited source (public addresses only), finds the passage, asks the agent for a mark |
| `src/research.rs` | the ten stage research engine, each stage saved as a JSON file |
| `src/code.rs` | the code graph, through the one shot CLI of codebase-memory-mcp |
| `src/setup.rs` | the table of outside tools, `hi-ai doctor` and the install cards of `/setup` |
| `src/voice.rs` | dictation through Hex |
| `src/desktop.rs` | `hi-ai open`, the tray icon and `hi-ai desktop install` and `remove` |
| `web/*.html` | one page per feature, plain HTML and JavaScript with no build step; `web/vendor/` holds xterm.js |
| `tools/` | `leak-guard` (the pre-commit check), `package` and `install.sh` (the release archive), `logo.py` (draws the logo) |

## How a request flows

1. The browser asks for `http://127.0.0.1:8650/<page>`. The `host_gate` layer in `main.rs` refuses any Host header that is not local (`HI_AI_HOSTS` adds names), so a web page cannot reach hi.ai through another name.
2. The router answers with the page's built in HTML. The page then calls its JSON routes, for example `/board.json` or `/research/start`.
3. A route that starts a program or changes a file also checks the Origin header (`board::guard`, `term::origin_ok`): only a hi.ai page on this computer may do that.
4. The route calls its module. Slow work (file scans, git) runs in `spawn_blocking`. An agent call starts the CLI as a child process; its stdout is the answer and `agent.rs` adds one line to the call log.
5. Long jobs (a graph run, a report check, a research run) run as tokio tasks and write their state. The page polls the state route (`/state`, `/reports/<id>/state.json`, `/research/<id>/state.json`) and redraws.
6. A board terminal streams both ways over `/term/<id>/ws`. The terminal lives in the server, so a reload of the page reconnects and replays its output; Ctrl-C or SIGTERM stops every terminal before the server exits.
