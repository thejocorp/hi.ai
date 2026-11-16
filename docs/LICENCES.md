# Licences

hi.ai is dual licensed, MIT OR Apache-2.0, like Rust itself. Everything that ships inside hi.ai must allow that.
Programs hi.ai only talks to (over a terminal, HTTP or MCP) keep their own licence and are never copied in.

## Rust dependencies today

Checked with `cargo metadata` on 13 Nov 2026: 180 packages before the tray (with the Windows and WebSocket parts that portable-pty and axum ws bring); 224 with ksni, whose zbus parts are MIT or Apache and ksni itself Unlicense; 225 with qrcode (no parts of its own), all on the allow list, all permissive or dual licensed with a permissive choice.

| Licence | Packages | Note |
| --- | --- | --- |
| MIT OR Apache-2.0 (any spelling), one plain Apache-2.0 | 84 | |
| MIT | 22 | |
| Unicode-3.0 | 19 | the ICU crates under url and idna; ship the notice |
| ISC, Apache-2.0 AND ISC, Apache-2.0 OR ISC OR MIT | 5 | rustls and webpki; ship the ISC notice |
| BSD-3-Clause, MIT AND BSD-3-Clause | 2 | ship the notice |
| CDLA-Permissive-2.0 | 1 | webpki-roots (the Mozilla root list) |
| Zlib, BSL-1.0, Unlicense, LGPL (each as one choice among MIT or Apache) | 5 | each one has a permissive choice |

`deny.toml` holds the allow list. Run `cargo deny check licenses` before each release.

## The app window

`desktop/window/` is its own package (`hi-ai-window`, dual licensed MIT OR Apache-2.0) with its own `Cargo.toml` and `Cargo.lock`. It is built on `tauri` 2.12.5 (`tauri-build` 2.7.4), four Tauri plugins (`tauri-plugin-single-instance` 2.5.5, `tauri-plugin-window-state` 2.5.0, `tauri-plugin-dialog` 2.8.4, `tauri-plugin-opener` 2.7.3) and `serde_json` 1.0.154 (all Apache-2.0 OR MIT), plus `gtk` 0.18.2 and `gdkx11` 0.18.2 (MIT) on Linux.

Checked against `desktop/window/Cargo.lock` (467 dependencies, 468 packages with `hi-ai-window`):

| Licence | Packages | Note |
| --- | --- | --- |
| MIT OR Apache-2.0 (any spelling), one `Apache-2.0 AND MIT`, two plain `Apache-2.0`, one `Apache-2.0 WITH LLVM-exception` | 273 | includes `target-lexicon` 0.12.16 |
| MIT | 118 | includes `gtk` 0.18.2, `gdkx11` 0.18.2, `webkit2gtk` 2.0.2, `wry` 0.57.2 |
| Multi-choice with MIT or Apache-2.0 (`0BSD`, `BSD-3-Clause`, `CC0-1.0`, `LGPL-2.1-or-later`, `Unlicense`, `Zlib`, `LLVM-exception` as choices) | 43 | every one offers a permissive MIT or Apache-2.0 choice |
| Unicode-3.0 | 19 | 18 ICU crates plus `unicode-ident` (`(MIT OR Apache-2.0) AND Unicode-3.0`); ship the notice |
| MPL-2.0 | 7 | five crates (`cssparser` 0.37.0 and 0.38.0, `cssparser-macros` 0.7.1, `dtoa-short` 0.3.5, `option-ext` 0.2.0, `selectors` 0.38.0 and 0.41.0), via `dom_query` (`wry`, `tauri-utils`) and `dirs-sys` (`dirs`); accepted by the owner |
| BSD-3-Clause (`BSD-3-Clause`, `BSD-3-Clause AND MIT`, `BSD-3-Clause/MIT`) | 4 | `alloc-no-stdlib`, `alloc-stdlib`, `brotli`, `brotli-decompressor`; ship the notice |
| Zlib | 2 | `foldhash` 0.2.0 (via `dom_query`) and `zlib-rs` 0.6.8 (via `flate2`); accepted by the owner |
| ISC | 1 | `libloading` 0.7.4 (via `libappindicator-sys`); ship the notice |

Advisory notice: `proc-macro-error` 1.0.4 (pulled in at compile time by `glib-macros` 0.18.5 and `gtk3-macros` 0.18.2 under `gtk`) carries RUSTSEC-2024-0370 (unmaintained; accepted by the owner).

## Downloaded on a click, never shipped

hi.ai fetches these only when the person presses the button, from the publisher's own release, and checks each file
against the sha256 the publisher lists before it is used. They run as separate programs; nothing is linked into hi.ai.

| Part | What for | Licence | Where from |
| --- | --- | --- | --- |
| llama.cpp CPU build (llama-server) | the no-account small model (S68) | MIT | github.com/ggml-org/llama.cpp releases, digest from GitHub |
| Qwen3 1.7B, GGUF Q8_0 | the small model itself | Apache-2.0 | huggingface.co/Qwen/Qwen3-1.7B-GGUF, LFS sha256 |
| sherpa-onnx shared CPU build (sherpa-onnx-offline) | speech to text on the processor (S70) | Apache-2.0 | github.com/k2-fsa/sherpa-onnx releases, digest from GitHub |
| NVIDIA Parakeet TDT 0.6B v3, int8 ONNX export by sherpa-onnx | the speech model: 25 European languages, the language is found by itself | CC-BY-4.0, credit to NVIDIA | sherpa-onnx's asr-models release, digest from GitHub |
| OpenAI Whisper base, int8 ONNX export by sherpa-onnx | the small speech model for computers with little memory (S70b): about 100 languages, found by itself or picked | MIT (OpenAI's code and weights) | sherpa-onnx's asr-models release; GitHub lists no digest for it, so hi.ai pins the sha256 taken on 14 Nov 2026 |

## Planned parts

| Part | What for | Licence | How hi.ai uses it |
| --- | --- | --- | --- |
| ksni 0.3 (Unlicense, public domain) | the tray icon, over D-Bus, with zbus (MIT) | Unlicense | dependency, in use since the desktop step; it added 44 packages (zbus and its helpers, all MIT or Apache) |
| qrcode 0.14 (SVG only, no image parts) | the QR code that pairs a phone | MIT OR Apache-2.0 | dependency since the phone link (S24); it added 1 package |
| portable-pty 0.9 | terminals on the board | MIT | dependency, in use since step S13 |
| xterm.js 6.0.0 and its fit addon 0.11.0 | the terminal in the page | MIT | the minified files and their licence texts are in `web/vendor/`, served by hi.ai itself, no CDN |
| tokio-tungstenite, tungstenite (axum `ws` feature) | the terminal websocket; tungstenite's blocking client also speaks DevTools to the browser seat (S20) | MIT, MIT OR Apache-2.0 | dependency; tungstenite 0.29 is a direct one since S20, already in the tree, so no new package |
| Tauri v2 (`desktop/window`) | the app window (`hi-ai-window`) | MIT OR Apache-2.0 (see The app window) | own package (`desktop/window/Cargo.toml`), in use |
| JSON Canvas | the graph file format | MIT, check when added | file format |
| OpenViking | an optional brain server | AGPL-3.0 (server); its Rust CLI and TypeScript SDK are Apache-2.0 | separate program, optional, never copied in |
| codebase-memory-mcp | the code graph (step S16) | MIT, Copyright 2025 DeusData; its third party notices ship with the release | separate program run through its one-shot CLI, never copied in, only its binary is installed |
| hex | voice input | MIT | separate program over its CLI |
| BASE | ideas only | FSL-1.1, not open source, no competing use | no code, no dependency |
| MultiPass-Research, grim | ideas only | no licence | no code |
| Meng To's Skills | design rules | MIT | guidance for building, not shipped |
| open_deep_research, smolagents' open deep research, GPT Researcher, STORM | ideas for the research engine | MIT (archived), Apache-2.0, Apache-2.0, MIT | ideas only for now; check again before any code is taken |
| SearXNG | web search for research | AGPL-3.0 | separate service the person runs, over HTTP, never copied in |
| Vibe Kanban, agentapi, the parallel agents desktop app by stravu | ideas for the board and terminals | Apache-2.0, MIT (archived), MIT | ideas only for now |
| Skill vetting checks (agenticskills.io), Anthropic's note on shell commands in skills | ideas for the safety scan of a skill | not checked, web pages | ideas only, no code taken |
| Skill gold sources (anthropics/skills, obra/superpowers, mattpocock/skills, addyosmani/agent-skills, pbakaus/impeccable, vercel-labs/agent-skills, trailofbits/skills) | public skill repositories hi.ai can read on a click | none, MIT, MIT, MIT, Apache-2.0, none, CC-BY-SA-4.0 (GitHub records, 16 Nov 2026) | read only copy in hi.ai's own folder, linked into a project, never copied into a repo |

"Check when added" means: read the licence file of the exact version before it goes into Cargo.toml or the page.
