# Architecture

One Rust binary, `hi-ai`. `src/main.rs` reads the command line. A subcommand (`doctor`, `brain`, `code`, `report`, `research`, `open`, `desktop`, `hook`) does its job and exits. Anything else loads a graph and starts an axum server on 127.0.0.1:8650. The pages in `web/` are built into the binary with `include_str!`, so nothing is served from disk.

## Modules

| File | What it does |
| --- | --- |
| `src/main.rs` | the command line, the graph runner (`llm`, `gate` and `out` nodes), the direct demo model, the listener's own pages and files (`open_routes`), the merge of every module's `routes()` behind `page_gate`, and the host check |
| each `src/<module>.rs` | a module that answers on the listener keeps its routes in its own `routes()`; its handlers stay private to it |
| `src/savefile.rs` | every file hi.ai keeps is replaced in one step (`write`, and `load` and `save` for JSON), so a crash never leaves half a file |
| `src/agent.rs` | `agents.json`, runs a CLI agent with the prompt as its last argument, the call log, the usage line |
| `src/idea.rs` | the idea box: matches skills and repos by their words, then an agent writes the prompt and plan |
| `src/budget.rs` | reads an agent's config and session logs and measures what loads at start, part by part |
| `src/calls.rs` | the session log reader: tokens per call and skill use over a time window |
| `src/conflicts.rs` | finds rules that disagree across rule files, read only |
| `src/canvas.rs` | the start load parts as a JSON Canvas document |
| `src/board.rs` | board cards and columns, starts agents in terminals, turns hook calls into question cards |
| `src/term.rs` | terminals (portable-pty), the replay buffer, the websocket, the origin check |
| `src/work.rs` | one git worktree per card, the diff and the merge |
| `src/brain.rs` | the vault index in three levels and `hi-ai brain` |
| `src/proposal.rs` | a change to the vault waits as a proposal; a yes writes and commits one path |
| `src/report.rs` | the report checker: fetches each cited source (public addresses only), finds the passage, asks the agent for a mark |
| `src/research.rs` | the Research space: researches kept in the vault by project, and the index skill each agent of a project reads |
| `src/deep.rs` | a deep research at a provider with the person's own key: start, ask until done, keep the report through `research.rs` |
| `src/names.rs` | the real model behind a role name: the maker's name, the catalogue's line, quantisation and size of a local file, effort |
| `src/code.rs` | the code graph, through the one shot CLI of codebase-memory-mcp |
| `src/setup.rs` | the table of outside tools, `hi-ai doctor` and the install cards of `/setup` |
| `src/voice.rs` | dictation through Hex |
| `src/desktop.rs` | plain `hi-ai` and `hi-ai open`, the tray icon and `hi-ai desktop install` and `remove` |
| `desktop/window/` | `hi-ai-window`, the Tauri app window (its own package, see "The app window") |
| `web/*.html` | one page per feature, plain HTML and JavaScript with no build step; `web/vendor/` holds xterm.js |
| `tools/` | `leak-guard` (the pre-commit check), `package` and `install.sh` (the release archive), `logo.py` (draws the logo) |

## How a request flows

1. The browser asks for `http://127.0.0.1:8650/<page>`. The `host_gate` layer in `main.rs` refuses any Host header that is not local (`HI_AI_HOSTS` adds names), so a web page cannot reach hi.ai through another name.
2. The router answers with the page's built in HTML. The page then calls its JSON routes, for example `/board.json` or `/research/start`.
3. Every route except the pages, the built in files, the agent hook and the relay sits behind `page_gate`, one layer in `routes()`, so a new route cannot skip it. A read may carry no Origin but never a foreign one; a change or a terminal socket must name the hi.ai page (`term::origin_ok`). When hi.ai listens anywhere but this computer it serves no data, since there is no login yet. The phone link serves the same routes, so the gate holds there too.
4. The route calls its module. Slow work (file scans, git) runs in `spawn_blocking`. An agent call starts the CLI as a child process; its stdout is the answer and `agent.rs` adds one line to the call log.
5. Long jobs (a graph run, a report check) run as tokio tasks and write their state. The page polls the state route (`/state`, `/reports/<id>/state.json`) and redraws.
6. A board terminal streams both ways over `/term/<id>/ws`. The terminal lives in the server, so a reload of the page reconnects and replays its output; Ctrl-C or SIGTERM stops every terminal before the server exits.

## The app window

`desktop/window/` is a small Tauri v2 program, `hi-ai-window [URL]` (default `http://127.0.0.1:8650/idea`, the Cockpit). hi.ai has six designs, one per language of the repo, kept in `look.json`. It is a frame around the pages the server serves: the pages use no Tauri commands and the window grants no capabilities. It has its own `Cargo.toml` and `Cargo.lock`, so the root package builds as before. What it does:

- One copy runs; a second start shows the first. Close asks "Quit hi.ai?" (with the number of running tasks) and then tells the server to quit; minimise hides the window (the tray or `hi-ai open` brings it back). The size and place are remembered.
- Pages of the server's own address stay in the window; every other address opens in the system browser. The microphone is allowed for the Speak button; nothing else is.
- It wears the picked design (`web/designs.json`, the pick in `look.json`) and follows a new pick within half a second, as it watches `look.json`: the ground behind the page, its own start page and, on Linux, the parts GTK draws (the open list of a dropdown, the right-click menu, the close question, the title bar on Wayland) through one GTK style. On Linux with X11 it also sets the window property `_KDE_NET_WM_COLOR_SCHEME` to the design's colour scheme file `hi.ai/hi-ai-<design>.colors` in the data folder (written there by the window), so KDE draws the title bar in the design; the property changes with the design. Wayland has no such property.
- If nothing answers at the address, it starts the `hi-ai --tray` program that lies next to it (else the one on PATH), waits up to 15 seconds and shows a plain message naming the command to run by hand when the server does not come up. It stops that server when the person quits. When the server goes away, the window closes within about 6 seconds.
- With the proprietary NVIDIA driver loaded, it sets `WEBKIT_DISABLE_DMABUF_RENDERER=1` unless the variable is already set, because WebKitGTK can stay blank otherwise.

`hi-ai open` starts this window when `hi-ai-window` lies next to `hi-ai` or on PATH, else the Qt window, else the browser.

Build (from `desktop/window/`, `cargo build --release`), after the system packages of the [Tauri prerequisites](https://v2.tauri.app/start/prerequisites/):

- Debian or Ubuntu: `sudo apt install libwebkit2gtk-4.1-dev build-essential curl wget file libxdo-dev libssl-dev libayatana-appindicator3-dev librsvg2-dev`
- Fedora: `sudo dnf install webkit2gtk4.1-devel openssl-devel curl wget file libappindicator-gtk3-devel librsvg2-devel libxdo-devel` and `sudo dnf group install "c-development"`
- Arch: `sudo pacman -S --needed webkit2gtk-4.1 base-devel curl wget file openssl appmenu-gtk-module libappindicator-gtk3 librsvg xdotool`
Windows and macOS: `.github/workflows/packages.yml` builds the window there (NSIS installer, dmg) in the hi.ai-releases repository; steps for building by hand are not written yet.

The icons in `desktop/window/icons/` are made from `web/icon-ai-html.svg` and stay as built; on Linux the running window takes the picked design's icon.

Packages: `.github/workflows/packages.yml` builds the AppImage and deb (Ubuntu 22.04, old glibc on purpose) and a static `x86_64-unknown-linux-musl` server. The bundler wants the server at `desktop/window/binaries/hi-ai-<target triple>` (ignored by git; the workflow copies it there) and installs it beside the window as `hi-ai`, which is where the window looks first.
