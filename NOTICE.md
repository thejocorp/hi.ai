# Notice

hi.ai is built on the open source projects below. Each keeps its own licence. hi.ai itself is MIT or Apache-2.0, see `LICENSE-MIT` and `LICENSE-APACHE`.

## Web libraries shipped in web/vendor

hi.ai serves these files itself, with their licence texts beside them.

- [xterm.js](https://github.com/xtermjs/xterm.js) 6.0.0, MIT: the terminals in the pages (`web/vendor/xterm.js`, `xterm.css`, `LICENSE-xterm`).
- [xterm.js fit addon](https://github.com/xtermjs/xterm.js/tree/master/addons/addon-fit) 0.11.0, MIT: a terminal fills its pane (`addon-fit.js`, `LICENSE-addon-fit`).
- [xterm.js search addon](https://github.com/xtermjs/xterm.js/tree/master/addons/addon-search) 0.16.0, MIT: find in a terminal (`addon-search.js`, `LICENSE-addon-search`).
- [Monaco Editor](https://github.com/microsoft/monaco-editor) 0.57.0, MIT: the side by side diff on the board (`web/vendor/monaco`, with `LICENSE` and the notices of the code inside it in `ThirdPartyNotices.txt`).

The repo ships no fonts and no icon sets: the pages use the fonts of your system, and the icons and logos in `web/` are drawn for hi.ai.

## Programs hi.ai downloads when you ask

Each comes from the publisher's own release and is checked against its sha256 before use. They run as separate programs; nothing is linked into hi.ai.

- [llama.cpp](https://github.com/ggml-org/llama.cpp), MIT: `llama-server` runs a small model on your computer.
- [sherpa-onnx](https://github.com/k2-fsa/sherpa-onnx), Apache-2.0: speech to text on your processor.
- [codebase-memory-mcp](https://github.com/DeusData/codebase-memory-mcp), MIT: the code graph.
- [uv](https://github.com/astral-sh/uv), MIT or Apache-2.0: installs the brain server and its Python.
- [OpenViking](https://github.com/volcengine/OpenViking), AGPL-3.0: the optional brain server for note search.

## Programs hi.ai starts when you have them

- [Git](https://git-scm.com), GPL-2.0: a worktree and branch per task, diffs, merges and the notes history.
- [Hex](https://github.com/anomalyco/hex), MIT: dictation.
- Your Chromium family browser ([Chromium](https://www.chromium.org), BSD-3-Clause): the app window when the hi.ai window is not installed, and pictures of pages.
- Python 3 with [PyQt6](https://www.riverbankcomputing.com/software/pyqt/) WebEngine, GPL-3.0: the older Qt window, only when its file is installed.
- An OpenAI compatible model server you run on 127.0.0.1, such as [Ollama](https://github.com/ollama/ollama) (MIT), llama.cpp (MIT) or [vLLM](https://github.com/vllm-project/vllm) (Apache-2.0): hi.ai looks for one on the usual ports and talks to it.
- The CLI agents you start in its terminals keep their own licences; README.md, section Agents, lists each with its licence.
- Tools of the system, called when present: `sh`, `kill`, `tar`, `df`, `date`, `ip`, `setsid`, `systemctl`, `xdg-open`, `xdg-user-dir`, `notify-send`, `wmctrl`, `update-desktop-database`, `gtk-update-icon-cache`, `kbuildsycoca6`, `clinfo` and `nvidia-smi` on Linux, `cmd` and `taskkill` on Windows.

## Models

The models offered for download keep their makers' licences; `data/catalog.json` names the licence and source of each. They come from [Qwen](https://huggingface.co/Qwen) by Alibaba, [Gemma](https://huggingface.co/google) by Google, [Devstral](https://huggingface.co/mistralai) by Mistral AI and [BGE](https://huggingface.co/BAAI) by BAAI, in files made by [Unsloth](https://huggingface.co/unsloth), [CompendiumLabs](https://huggingface.co/CompendiumLabs) and [LM-Kit](https://huggingface.co/lm-kit). For speech: [Parakeet TDT 0.6B v3](https://huggingface.co/nvidia/parakeet-tdt-0.6b-v3) by NVIDIA (CC-BY-4.0) and [Whisper](https://github.com/openai/whisper) by OpenAI (MIT), in the ONNX exports of sherpa-onnx. The list of local models started from the one [Atomic Agent](https://github.com/AtomicBot-ai/atomic-agent) keeps.

## Rust packages

Generated from the lock files by `tools/notice.py`. Some licences ask that their notice ships with the program (Unicode-3.0, ISC, BSD-3-Clause); [docs/LICENCES.md](docs/LICENCES.md) names those packages.

<!-- crates: written by tools/notice.py -->

### Rust packages hi.ai names in its Cargo.toml files

- [axum](https://github.com/tokio-rs/axum) 0.8.9, MIT: the HTTP server and the WebSocket link between a page and its terminal (server).
- [futures-util](https://github.com/rust-lang/futures-rs) 0.3.34, MIT OR Apache-2.0: streams a model server's answer back through the relay (server).
- [gdkx11](https://github.com/gtk-rs/gtk3-rs) 0.18.2, MIT: the X11 window property KDE reads for the title bar colours (window).
- [gtk](https://github.com/gtk-rs/gtk3-rs) 0.18.2, MIT: the window's title bar colours on Linux (window).
- [keyring](https://github.com/open-source-cooperative/keyring-rs) 4.2.0, MIT OR Apache-2.0: your keys in the system keyring (server).
- [ksni](https://github.com/iovxw/ksni) 0.3.7, Unlicense: the tray icon on Linux (server).
- [portable-pty](https://github.com/wezterm/wezterm) 0.9.0, MIT: a terminal for every agent (server).
- [qrcode](https://github.com/kennytm/qrcode-rust) 0.14.1, MIT OR Apache-2.0: the code that pairs a phone (server).
- [reqwest](https://github.com/seanmonstar/reqwest) 0.12.28, MIT OR Apache-2.0: downloads and calls to model servers (server).
- [ring](https://github.com/briansmith/ring) 0.17.14, Apache-2.0 AND ISC: sha256 checks of downloads and the signature of the model list (server).
- [serde](https://github.com/serde-rs/serde) 1.0.229, MIT OR Apache-2.0: settings and state as JSON (server).
- [serde_json](https://github.com/serde-rs/json) 1.0.154, MIT OR Apache-2.0: JSON (server and window).
- [tauri](https://github.com/tauri-apps/tauri) 2.12.5, Apache-2.0 OR MIT: the optional desktop window (window).
- [tauri-build](https://github.com/tauri-apps/tauri) 2.7.4, Apache-2.0 OR MIT: builds the desktop window (window).
- [tauri-plugin-dialog](https://github.com/tauri-apps/plugins-workspace) 2.8.4, Apache-2.0 OR MIT: the window's close question (window).
- [tauri-plugin-opener](https://github.com/tauri-apps/plugins-workspace) 2.7.3, Apache-2.0 OR MIT: links from the window open in your browser (window).
- [tauri-plugin-single-instance](https://github.com/tauri-apps/plugins-workspace) 2.5.5, Apache-2.0 OR MIT: a second start of the window hands over to the first (window).
- [tauri-plugin-window-state](https://github.com/tauri-apps/plugins-workspace) 2.5.0, Apache-2.0 OR MIT: the window keeps its size and place (window).
- [tokio](https://github.com/tokio-rs/tokio) 1.54.1, MIT: the async runtime for tasks, processes, timers and files (server).
- [tungstenite](https://github.com/snapview/tungstenite-rs) 0.29.0, MIT OR Apache-2.0: the WebSocket client in the terminal tests, not in the program (server).

### All 567 Rust packages in Cargo.lock and desktop/window/Cargo.lock

The lock files hold the packages of every platform, so some are used only on Windows or macOS.

<details>
<summary>Name, version, licence and the lock file that holds it</summary>

| Package | Version | Licence | Lock file |
| --- | --- | --- | --- |
| [adler2](https://github.com/oyvindln/adler2) | 2.0.1 | 0BSD OR MIT OR Apache-2.0 | window |
| [aes](https://github.com/RustCrypto/block-ciphers) | 0.9.4 | MIT OR Apache-2.0 | server |
| [aho-corasick](https://github.com/BurntSushi/aho-corasick) | 1.1.5 | Unlicense OR MIT | server and window |
| [alloc-no-stdlib](https://github.com/dropbox/rust-alloc-no-stdlib) | 3.0.0 | BSD-3-Clause | window |
| [alloc-stdlib](https://github.com/dropbox/rust-alloc-no-stdlib) | 0.3.0 | BSD-3-Clause | window |
| [android_system_properties](https://github.com/nical/android_system_properties) | 0.1.6 | MIT OR Apache-2.0 | window |
| [anyhow](https://github.com/dtolnay/anyhow) | 1.0.104 | MIT OR Apache-2.0 | server and window |
| [apple-native-keyring-store](https://github.com/open-source-cooperative/apple-native-keyring-store.git) | 1.0.2 | MIT OR Apache-2.0 | server |
| [arc-swap](https://github.com/vorner/arc-swap) | 1.9.5 | MIT OR Apache-2.0 | server |
| [async-broadcast](https://github.com/smol-rs/async-broadcast) | 0.7.2 | MIT OR Apache-2.0 | server and window |
| [async-channel](https://github.com/smol-rs/async-channel) | 2.5.0 | Apache-2.0 OR MIT | server and window |
| [async-executor](https://github.com/smol-rs/async-executor) | 1.14.1 | Apache-2.0 OR MIT | server and window |
| [async-io](https://github.com/smol-rs/async-io) | 2.6.0 | Apache-2.0 OR MIT | server and window |
| [async-lock](https://github.com/smol-rs/async-lock) | 3.5.0 | Apache-2.0 OR MIT | server and window |
| [async-process](https://github.com/smol-rs/async-process) | 2.5.0 | Apache-2.0 OR MIT | server and window |
| [async-recursion](https://github.com/dcchut/async-recursion) | 1.2.0 | MIT OR Apache-2.0 | server and window |
| [async-signal](https://github.com/smol-rs/async-signal) | 0.2.14 | Apache-2.0 OR MIT | server and window |
| [async-task](https://github.com/smol-rs/async-task) | 4.7.1 | Apache-2.0 OR MIT | server and window |
| [async-trait](https://github.com/dtolnay/async-trait) | 0.1.92 | MIT OR Apache-2.0 | server and window |
| [atk](https://github.com/gtk-rs/gtk3-rs) | 0.18.2 | MIT | window |
| [atk-sys](https://github.com/gtk-rs/gtk3-rs) | 0.18.2 | MIT | window |
| [atomic-waker](https://github.com/smol-rs/atomic-waker) | 1.1.2 | Apache-2.0 OR MIT | server and window |
| [autocfg](https://github.com/cuviper/autocfg) | 1.5.1 | Apache-2.0 OR MIT | server and window |
| [axum](https://github.com/tokio-rs/axum) | 0.8.9 | MIT | server |
| [axum-core](https://github.com/tokio-rs/axum) | 0.5.6 | MIT | server |
| [base64](https://github.com/marshallpierce/rust-base64) | 0.21.7 | MIT OR Apache-2.0 | window |
| [base64](https://github.com/marshallpierce/rust-base64) | 0.22.1 | MIT OR Apache-2.0 | server |
| [base64](https://github.com/marshallpierce/rust-base64) | 0.23.1 | MIT OR Apache-2.0 | server and window |
| [bit-set](https://github.com/contain-rs/bit-vec) | 0.11.1 | Apache-2.0 OR MIT | window |
| [bit-set](https://github.com/contain-rs/bit-set) | 0.8.0 | Apache-2.0 OR MIT | window |
| [bit-vec](https://github.com/contain-rs/bit-vec) | 0.10.2 | Apache-2.0 OR MIT | window |
| [bit-vec](https://github.com/contain-rs/bit-vec) | 0.8.0 | Apache-2.0 OR MIT | window |
| [bitflags](https://github.com/bitflags/bitflags) | 1.3.2 | MIT/Apache-2.0 | server and window |
| [bitflags](https://github.com/bitflags/bitflags) | 2.13.2 | MIT OR Apache-2.0 | server and window |
| [block-buffer](https://github.com/RustCrypto/utils) | 0.10.4 | MIT OR Apache-2.0 | server and window |
| [block-buffer](https://github.com/RustCrypto/utils) | 0.12.1 | MIT OR Apache-2.0 | server |
| [block-padding](https://github.com/RustCrypto/utils) | 0.4.2 | MIT OR Apache-2.0 | server |
| [block2](https://github.com/madsmtm/objc2) | 0.6.2 | MIT | window |
| [blocking](https://github.com/smol-rs/blocking) | 1.7.0 | Apache-2.0 OR MIT | server and window |
| [brotli](https://github.com/dropbox/rust-brotli) | 9.1.1 | BSD-3-Clause AND MIT | window |
| [brotli-decompressor](https://github.com/dropbox/rust-brotli-decompressor) | 6.3.1 | BSD-3-Clause/MIT | window |
| [bs58](https://github.com/Nullus157/bs58-rs) | 0.5.1 | MIT/Apache-2.0 | window |
| [bumpalo](https://github.com/fitzgen/bumpalo) | 3.20.3 | MIT OR Apache-2.0 | server |
| [bumpalo](https://github.com/fitzgen/bumpalo) | 3.20.4 | MIT OR Apache-2.0 | window |
| [bytemuck](https://github.com/Lokathor/bytemuck) | 1.25.2 | Zlib OR Apache-2.0 OR MIT | window |
| [byteorder](https://github.com/BurntSushi/byteorder) | 1.5.0 | Unlicense OR MIT | server and window |
| [bytes](https://github.com/tokio-rs/bytes) | 1.12.1 | MIT | server and window |
| [cairo-rs](https://github.com/gtk-rs/gtk-rs-core) | 0.18.5 | MIT | window |
| [cairo-sys-rs](https://github.com/gtk-rs/gtk-rs-core) | 0.18.2 | MIT | window |
| [camino](https://github.com/camino-rs/camino) | 1.2.6 | MIT OR Apache-2.0 | window |
| [cargo-platform](https://github.com/rust-lang/cargo) | 0.1.9 | MIT OR Apache-2.0 | window |
| [cargo_metadata](https://github.com/oli-obk/cargo_metadata) | 0.19.2 | MIT | window |
| [cargo_toml](https://gitlab.com/lib.rs/cargo_toml) | 1.0.1 | Apache-2.0 OR MIT | window |
| [cbc](https://github.com/RustCrypto/block-modes) | 0.2.1 | MIT OR Apache-2.0 | server |
| [cc](https://github.com/rust-lang/cc-rs) | 1.11.1 | MIT OR Apache-2.0 | server |
| [cc](https://github.com/rust-lang/cc-rs) | 1.11.2 | MIT OR Apache-2.0 | window |
| [cesu8](https://github.com/emk/cesu8-rs) | 1.1.0 | Apache-2.0/MIT | window |
| [cfb](https://github.com/mdsteele/rust-cfb) | 0.14.0 | MIT | window |
| [cfg-expr](https://github.com/EmbarkStudios/cfg-expr) | 0.15.8 | MIT OR Apache-2.0 | window |
| [cfg-if](https://github.com/rust-lang/cfg-if) | 1.0.5 | MIT OR Apache-2.0 | server and window |
| [cfg_aliases](https://github.com/katharostech/cfg_aliases) | 0.1.1 | MIT | server |
| [cfg_aliases](https://github.com/katharostech/cfg_aliases) | 0.2.2 | MIT | server |
| [chacha20](https://github.com/RustCrypto/stream-ciphers) | 0.10.2 | MIT OR Apache-2.0 | server |
| [chrono](https://github.com/chronotope/chrono) | 0.4.45 | MIT OR Apache-2.0 | window |
| [cipher](https://github.com/RustCrypto/traits) | 0.5.2 | MIT OR Apache-2.0 | server |
| [cmov](https://github.com/RustCrypto/utils) | 0.5.4 | Apache-2.0 OR MIT | server |
| [combine](https://github.com/Marwes/combine) | 4.6.9 | MIT | window |
| [concurrent-queue](https://github.com/smol-rs/concurrent-queue) | 2.5.0 | Apache-2.0 OR MIT | server and window |
| [const-oid](https://github.com/RustCrypto/formats) | 0.10.3 | Apache-2.0 OR MIT | server |
| [cookie](https://github.com/SergioBenitez/cookie-rs) | 0.18.2 | MIT OR Apache-2.0 | window |
| [core-foundation](https://github.com/servo/core-foundation-rs) | 0.10.1 | MIT OR Apache-2.0 | server and window |
| [core-foundation-sys](https://github.com/servo/core-foundation-rs) | 0.8.7 | MIT OR Apache-2.0 | server and window |
| [core-graphics](https://github.com/servo/core-foundation-rs) | 0.25.0 | MIT OR Apache-2.0 | window |
| [core-graphics-types](https://github.com/servo/core-foundation-rs) | 0.2.0 | MIT OR Apache-2.0 | window |
| [cpubits](https://github.com/RustCrypto/utils) | 0.1.1 | MIT OR Apache-2.0 | server |
| [cpufeatures](https://github.com/RustCrypto/utils) | 0.2.17 | MIT OR Apache-2.0 | server and window |
| [cpufeatures](https://github.com/RustCrypto/utils) | 0.3.1 | MIT OR Apache-2.0 | server |
| [crc32fast](https://github.com/srijs/rust-crc32fast) | 1.5.5 | MIT OR Apache-2.0 | window |
| [crossbeam-channel](https://github.com/crossbeam-rs/crossbeam) | 0.5.17 | MIT OR Apache-2.0 | window |
| [crossbeam-queue](https://github.com/crossbeam-rs/crossbeam) | 0.3.14 | MIT OR Apache-2.0 | server |
| [crossbeam-utils](https://github.com/crossbeam-rs/crossbeam) | 0.8.23 | MIT OR Apache-2.0 | server and window |
| [crypto-common](https://github.com/RustCrypto/traits) | 0.1.7 | MIT OR Apache-2.0 | server and window |
| [crypto-common](https://github.com/RustCrypto/traits) | 0.2.2 | MIT OR Apache-2.0 | server |
| [cssparser](https://github.com/servo/rust-cssparser) | 0.37.0 | MPL-2.0 | window |
| [cssparser](https://github.com/servo/rust-cssparser) | 0.38.0 | MPL-2.0 | window |
| [cssparser-macros](https://github.com/servo/rust-cssparser) | 0.7.1 | MPL-2.0 | window |
| [ctor](https://github.com/mmastrac/linktime) | 1.0.14 | Apache-2.0 OR MIT | window |
| [ctutils](https://github.com/RustCrypto/utils) | 0.4.8 | Apache-2.0 OR MIT | server |
| [darling](https://github.com/TedDriggs/darling) | 0.24.1 | MIT | window |
| [darling_core](https://github.com/TedDriggs/darling) | 0.24.1 | MIT | window |
| [darling_macro](https://github.com/TedDriggs/darling) | 0.24.1 | MIT | window |
| [data-encoding](https://github.com/ia0/data-encoding) | 2.11.1 | MIT | server |
| [dbus](https://github.com/diwic/dbus-rs) | 0.9.12 | Apache-2.0/MIT | window |
| [deranged](https://github.com/jhpratt/deranged) | 0.5.9 | MIT OR Apache-2.0 | window |
| [derive_more](https://github.com/JelteF/derive_more) | 2.1.1 | MIT | window |
| [derive_more-impl](https://github.com/JelteF/derive_more) | 2.1.1 | MIT | window |
| [digest](https://github.com/RustCrypto/traits) | 0.10.7 | MIT OR Apache-2.0 | server and window |
| [digest](https://github.com/RustCrypto/traits) | 0.11.3 | MIT OR Apache-2.0 | server |
| [dirs](https://codeberg.org/dirs/dirs-rs) | 7.0.0 | MIT OR Apache-2.0 | window |
| [dirs-sys](https://github.com/dirs-dev/dirs-sys-rs) | 0.5.0 | MIT OR Apache-2.0 | window |
| [dispatch2](https://github.com/madsmtm/objc2) | 0.3.1 | Zlib OR Apache-2.0 OR MIT | window |
| [displaydoc](https://github.com/yaahc/displaydoc) | 0.2.7 | MIT OR Apache-2.0 | server and window |
| [dlopen2](https://github.com/OpenByteDev/dlopen2) | 0.8.2 | MIT | window |
| [dlopen2_derive](https://github.com/OpenByteDev/dlopen2) | 0.4.3 | MIT | window |
| [dom_query](https://github.com/niklak/dom_query) | 0.28.0 | MIT | window |
| [dom_query](https://github.com/niklak/dom_query) | 0.29.0 | MIT | window |
| [downcast-rs](https://github.com/marcianx/downcast-rs) | 1.2.1 | MIT/Apache-2.0 | server |
| [dpi](https://github.com/rust-windowing/winit) | 0.1.2 | Apache-2.0 AND MIT | window |
| [dtoa](https://github.com/dtolnay/dtoa) | 1.0.11 | MIT OR Apache-2.0 | window |
| [dtoa-short](https://github.com/upsuper/dtoa-short) | 0.3.5 | MPL-2.0 | window |
| [dunce](https://gitlab.com/kornelski/dunce) | 1.0.5 | CC0-1.0 OR MIT-0 OR Apache-2.0 | window |
| [dyn-clone](https://github.com/dtolnay/dyn-clone) | 1.0.20 | MIT OR Apache-2.0 | window |
| [embed-resource](https://github.com/nabijaczleweli/rust-embed-resource) | 3.0.12 | MIT | window |
| [embed_plist](https://github.com/nvzqz/embed-plist-rs) | 1.2.2 | MIT OR Apache-2.0 | window |
| [endi](https://github.com/zeenix/endi) | 1.1.1 | MIT | server and window |
| [enumflags2](https://github.com/meithecatte/enumflags2) | 0.7.12 | MIT OR Apache-2.0 | server and window |
| [enumflags2_derive](https://github.com/meithecatte/enumflags2) | 0.7.12 | MIT OR Apache-2.0 | server and window |
| [equivalent](https://github.com/indexmap-rs/equivalent) | 1.0.3 | Apache-2.0 OR MIT | server and window |
| [erased-serde](https://github.com/dtolnay/erased-serde) | 0.4.11 | MIT OR Apache-2.0 | window |
| [errno](https://github.com/lambda-fairy/rust-errno) | 0.3.14 | MIT OR Apache-2.0 | server |
| [errno](https://github.com/lambda-fairy/rust-errno) | 0.3.15 | MIT OR Apache-2.0 | window |
| [event-listener](https://github.com/smol-rs/event-listener) | 5.4.2 | Apache-2.0 OR MIT | server and window |
| [event-listener-strategy](https://github.com/smol-rs/event-listener-strategy) | 0.5.4 | Apache-2.0 OR MIT | server and window |
| [fastrand](https://github.com/smol-rs/fastrand) | 2.5.0 | Apache-2.0 OR MIT | server and window |
| [fdeflate](https://github.com/image-rs/fdeflate) | 0.3.7 | MIT OR Apache-2.0 | window |
| [field-offset](https://github.com/Diggsey/rust-field-offset) | 0.3.6 | MIT OR Apache-2.0 | window |
| [filedescriptor](https://github.com/wezterm/wezterm) | 0.8.3 | MIT | server |
| [find-msvc-tools](https://github.com/rust-lang/cc-rs) | 0.1.15 | MIT OR Apache-2.0 | server and window |
| [flate2](https://github.com/rust-lang/flate2-rs) | 1.1.11 | MIT OR Apache-2.0 | window |
| [fnv](https://github.com/servo/rust-fnv) | 1.0.7 | Apache-2.0 / MIT | window |
| [foldhash](https://github.com/orlp/foldhash) | 0.2.0 | Zlib | window |
| [foreign-types](https://github.com/sfackler/foreign-types) | 0.5.0 | MIT/Apache-2.0 | window |
| [foreign-types-macros](https://github.com/sfackler/foreign-types) | 0.2.4 | MIT/Apache-2.0 | window |
| [foreign-types-shared](https://github.com/sfackler/foreign-types) | 0.3.1 | MIT/Apache-2.0 | window |
| [form_urlencoded](https://github.com/servo/rust-url) | 1.2.2 | MIT OR Apache-2.0 | server and window |
| [futures-channel](https://github.com/rust-lang/futures-rs) | 0.3.34 | MIT OR Apache-2.0 | server and window |
| [futures-core](https://github.com/rust-lang/futures-rs) | 0.3.34 | MIT OR Apache-2.0 | server and window |
| [futures-executor](https://github.com/rust-lang/futures-rs) | 0.3.34 | MIT OR Apache-2.0 | window |
| [futures-io](https://github.com/rust-lang/futures-rs) | 0.3.34 | MIT OR Apache-2.0 | server and window |
| [futures-lite](https://github.com/smol-rs/futures-lite) | 2.6.1 | Apache-2.0 OR MIT | server and window |
| [futures-macro](https://github.com/rust-lang/futures-rs) | 0.3.34 | MIT OR Apache-2.0 | server and window |
| [futures-sink](https://github.com/rust-lang/futures-rs) | 0.3.34 | MIT OR Apache-2.0 | server and window |
| [futures-task](https://github.com/rust-lang/futures-rs) | 0.3.34 | MIT OR Apache-2.0 | server and window |
| [futures-util](https://github.com/rust-lang/futures-rs) | 0.3.34 | MIT OR Apache-2.0 | server and window |
| [gdk](https://github.com/gtk-rs/gtk3-rs) | 0.18.2 | MIT | window |
| [gdk-pixbuf](https://github.com/gtk-rs/gtk-rs-core) | 0.18.5 | MIT | window |
| [gdk-pixbuf-sys](https://github.com/gtk-rs/gtk-rs-core) | 0.18.0 | MIT | window |
| [gdk-sys](https://github.com/gtk-rs/gtk3-rs) | 0.18.2 | MIT | window |
| [gdkwayland-sys](https://github.com/gtk-rs/gtk3-rs) | 0.18.2 | MIT | window |
| [gdkx11](https://github.com/gtk-rs/gtk3-rs) | 0.18.2 | MIT | window |
| [gdkx11-sys](https://github.com/gtk-rs/gtk3-rs) | 0.18.2 | MIT | window |
| [generic-array](https://github.com/fizyk20/generic-array.git) | 0.14.7 | MIT | server and window |
| [getrandom](https://github.com/rust-random/getrandom) | 0.2.17 | MIT OR Apache-2.0 | server |
| [getrandom](https://github.com/rust-random/getrandom) | 0.3.4 | MIT OR Apache-2.0 | server and window |
| [getrandom](https://github.com/rust-random/getrandom) | 0.4.3 | MIT OR Apache-2.0 | server and window |
| [gio](https://github.com/gtk-rs/gtk-rs-core) | 0.18.4 | MIT | window |
| [gio-sys](https://github.com/gtk-rs/gtk-rs-core) | 0.18.1 | MIT | window |
| [glib](https://github.com/gtk-rs/gtk-rs-core) | 0.18.5 | MIT | window |
| [glib-macros](https://github.com/gtk-rs/gtk-rs-core) | 0.18.5 | MIT | window |
| [glib-sys](https://github.com/gtk-rs/gtk-rs-core) | 0.18.1 | MIT | window |
| [glob](https://github.com/rust-lang/glob) | 0.3.4 | MIT OR Apache-2.0 | window |
| [gobject-sys](https://github.com/gtk-rs/gtk-rs-core) | 0.18.0 | MIT | window |
| [gtk](https://github.com/gtk-rs/gtk3-rs) | 0.18.2 | MIT | window |
| [gtk-sys](https://github.com/gtk-rs/gtk3-rs) | 0.18.2 | MIT | window |
| [gtk3-macros](https://github.com/gtk-rs/gtk3-rs) | 0.18.2 | MIT | window |
| [hashbrown](https://github.com/rust-lang/hashbrown) | 0.12.3 | MIT OR Apache-2.0 | window |
| [hashbrown](https://github.com/rust-lang/hashbrown) | 0.17.1 | MIT OR Apache-2.0 | server and window |
| [heck](https://github.com/withoutboats/heck) | 0.4.1 | MIT OR Apache-2.0 | window |
| [heck](https://github.com/withoutboats/heck) | 0.5.0 | MIT OR Apache-2.0 | window |
| [hermit-abi](https://github.com/hermit-os/hermit-rs) | 0.5.3 | MIT OR Apache-2.0 | server and window |
| [hex](https://github.com/KokaKiwi/rust-hex) | 0.4.3 | MIT OR Apache-2.0 | server and window |
| [hkdf](https://github.com/RustCrypto/KDFs/) | 0.13.0 | MIT OR Apache-2.0 | server |
| [hmac](https://github.com/RustCrypto/MACs) | 0.13.0 | MIT OR Apache-2.0 | server |
| [html5ever](https://github.com/servo/html5ever) | 0.39.0 | MIT OR Apache-2.0 | window |
| [html5ever](https://github.com/servo/html5ever) | 0.40.1 | MIT OR Apache-2.0 | window |
| [http](https://github.com/hyperium/http) | 1.5.0 | MIT OR Apache-2.0 | server and window |
| [http-body](https://github.com/hyperium/http-body) | 1.1.0 | MIT | server and window |
| [http-body-util](https://github.com/hyperium/http-body) | 0.1.5 | MIT | server and window |
| [httparse](https://github.com/seanmonstar/httparse) | 1.10.1 | MIT OR Apache-2.0 | server and window |
| [httpdate](https://github.com/pyfisch/httpdate) | 1.0.3 | MIT OR Apache-2.0 | server |
| [hybrid-array](https://github.com/RustCrypto/hybrid-array) | 0.4.15 | MIT OR Apache-2.0 | server |
| [hyper](https://github.com/hyperium/hyper) | 1.12.0 | MIT | server and window |
| [hyper-rustls](https://github.com/rustls/hyper-rustls) | 0.27.10 | Apache-2.0 OR ISC OR MIT | server |
| [hyper-util](https://github.com/hyperium/hyper-util) | 0.1.21 | MIT | server and window |
| [iana-time-zone](https://github.com/strawlab/iana-time-zone) | 0.1.65 | MIT OR Apache-2.0 | window |
| [iana-time-zone-haiku](https://github.com/strawlab/iana-time-zone) | 0.1.2 | MIT OR Apache-2.0 | window |
| [ico](https://github.com/mdsteele/rust-ico) | 0.6.0 | MIT | window |
| [icu_collections](https://github.com/unicode-org/icu4x) | 2.4.0 | Unicode-3.0 | server and window |
| [icu_locale_core](https://github.com/unicode-org/icu4x) | 2.4.0 | Unicode-3.0 | server and window |
| [icu_normalizer](https://github.com/unicode-org/icu4x) | 2.4.0 | Unicode-3.0 | server and window |
| [icu_normalizer_data](https://github.com/unicode-org/icu4x) | 2.4.0 | Unicode-3.0 | server and window |
| [icu_properties](https://github.com/unicode-org/icu4x) | 2.4.0 | Unicode-3.0 | server and window |
| [icu_properties_data](https://github.com/unicode-org/icu4x) | 2.4.0 | Unicode-3.0 | server and window |
| [icu_provider](https://github.com/unicode-org/icu4x) | 2.4.0 | Unicode-3.0 | server and window |
| [ident_case](https://github.com/TedDriggs/ident_case) | 1.0.1 | MIT/Apache-2.0 | window |
| [idna](https://github.com/servo/rust-url/) | 1.1.0 | MIT OR Apache-2.0 | server and window |
| [idna_adapter](https://github.com/hsivonen/idna_adapter) | 1.2.2 | Apache-2.0 OR MIT | server and window |
| [indexmap](https://github.com/bluss/indexmap) | 1.9.3 | Apache-2.0 OR MIT | window |
| [indexmap](https://github.com/indexmap-rs/indexmap) | 2.14.2 | Apache-2.0 OR MIT | server and window |
| [infer](https://github.com/bojand/infer) | 0.22.0 | MIT | window |
| [inout](https://github.com/RustCrypto/utils) | 0.2.6 | MIT OR Apache-2.0 | server |
| [ipnet](https://github.com/krisprice/ipnet) | 2.12.2 | MIT OR Apache-2.0 | server and window |
| [is-docker](https://github.com/TheLarkInn/is-docker) | 0.2.0 | MIT | window |
| [is-wsl](https://github.com/TheLarkInn/is-wsl) | 0.4.0 | MIT | window |
| [itoa](https://github.com/dtolnay/itoa) | 1.0.19 | MIT OR Apache-2.0 | server and window |
| [javascriptcore-rs](https://github.com/tauri-apps/javascriptcore-rs) | 1.1.2 | MIT | window |
| [javascriptcore-rs-sys](https://github.com/tauri-apps/javascriptcore-rs) | 1.1.1 | MIT | window |
| [jiff](https://github.com/BurntSushi/jiff) | 0.2.43 | Unlicense OR MIT | window |
| [jiff-core](https://github.com/BurntSushi/jiff) | 0.1.5 | Unlicense OR MIT | window |
| [jiff-static](https://github.com/BurntSushi/jiff) | 0.2.43 | Unlicense OR MIT | window |
| [jiff-tzdb](https://github.com/BurntSushi/jiff) | 0.1.9 | Unlicense OR MIT | window |
| [jiff-tzdb-platform](https://github.com/BurntSushi/jiff) | 0.1.3 | Unlicense OR MIT | window |
| [jni](https://github.com/jni-rs/jni-rs) | 0.21.1 | MIT/Apache-2.0 | window |
| [jni-sys](https://github.com/jni-rs/jni-sys) | 0.3.1 | MIT OR Apache-2.0 | window |
| [jni-sys](https://github.com/jni-rs/jni-sys) | 0.4.1 | MIT OR Apache-2.0 | window |
| [jni-sys-macros](https://github.com/jni-rs/jni-sys) | 0.4.1 | MIT OR Apache-2.0 | window |
| [js-sys](https://github.com/wasm-bindgen/wasm-bindgen/tree/master/crates/js-sys) | 0.3.107 | MIT OR Apache-2.0 | server and window |
| [json-patch](https://github.com/idubrov/json-patch) | 4.2.0 | MIT/Apache-2.0 | window |
| [jsonptr](https://github.com/chanced/jsonptr) | 0.7.1 | MIT OR Apache-2.0 | window |
| [keyboard-types](https://github.com/rust-windowing/keyboard-types) | 0.8.3 | MIT OR Apache-2.0 | window |
| [keyring](https://github.com/open-source-cooperative/keyring-rs) | 4.2.0 | MIT OR Apache-2.0 | server |
| [keyring-core](https://github.com/open-source-cooperative/keyring-core.git) | 1.0.1 | MIT OR Apache-2.0 | server |
| [ksni](https://github.com/iovxw/ksni) | 0.3.7 | Unlicense | server |
| [lazy_static](https://github.com/rust-lang-nursery/lazy-static.rs) | 1.5.1 | MIT OR Apache-2.0 | server |
| [libappindicator](https://crates.io/crates/libappindicator) | 0.9.0 | Apache-2.0 OR MIT | window |
| [libappindicator-sys](https://crates.io/crates/libappindicator-sys) | 0.9.0 | Apache-2.0 OR MIT | window |
| [libc](https://github.com/rust-lang/libc) | 0.2.191 | MIT OR Apache-2.0 | server and window |
| [libdbus-sys](https://github.com/diwic/dbus-rs) | 0.2.7 | Apache-2.0/MIT | window |
| [libloading](https://github.com/nagisa/rust_libloading/) | 0.7.4 | ISC | window |
| [libredox](https://gitlab.redox-os.org/redox-os/libredox.git) | 0.1.25 | MIT | window |
| [link-section](https://github.com/mmastrac/linktime) | 0.19.4 | Apache-2.0 OR MIT | window |
| [linux-raw-sys](https://github.com/sunfishcode/linux-raw-sys) | 0.12.1 | Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT | server and window |
| [litemap](https://github.com/unicode-org/icu4x) | 0.8.3 | Unicode-3.0 | server and window |
| [lock_api](https://github.com/Amanieu/parking_lot) | 0.4.14 | MIT OR Apache-2.0 | window |
| [log](https://github.com/rust-lang/log) | 0.4.35 | MIT OR Apache-2.0 | server and window |
| [lru-slab](https://github.com/Ralith/lru-slab) | 0.1.3 | MIT OR Apache-2.0 OR Zlib | server |
| [markup5ever](https://github.com/servo/html5ever) | 0.39.0 | MIT OR Apache-2.0 | window |
| [markup5ever](https://github.com/servo/html5ever) | 0.40.0 | MIT OR Apache-2.0 | window |
| [matchit](https://github.com/ibraheemdev/matchit) | 0.8.4 | MIT AND BSD-3-Clause | server |
| [memchr](https://github.com/BurntSushi/memchr) | 2.8.3 | Unlicense OR MIT | server and window |
| [memoffset](https://github.com/Gilnaa/memoffset) | 0.9.1 | MIT | server and window |
| [mime](https://github.com/hyperium/mime) | 0.3.18 | MIT OR Apache-2.0 | server and window |
| [miniz_oxide](https://github.com/Frommi/miniz_oxide/tree/master/miniz_oxide) | 0.8.9 | MIT OR Zlib OR Apache-2.0 | window |
| [miniz_oxide](https://github.com/Frommi/miniz_oxide/tree/master/miniz_oxide) | 0.9.1 | MIT OR Zlib OR Apache-2.0 | window |
| [mio](https://github.com/tokio-rs/mio) | 1.2.4 | MIT | server |
| [mio](https://github.com/tokio-rs/mio) | 1.2.5 | MIT | window |
| [muda](https://github.com/tauri-apps/muda) | 0.20.0 | Apache-2.0 OR MIT | window |
| [ndk](https://github.com/rust-mobile/ndk) | 0.9.0 | MIT OR Apache-2.0 | window |
| [ndk-context](https://github.com/rust-windowing/android-ndk-rs) | 0.1.1 | MIT OR Apache-2.0 | window |
| [ndk-sys](https://github.com/rust-mobile/ndk) | 0.6.0+11769913 | MIT OR Apache-2.0 | window |
| [new_debug_unreachable](https://github.com/mbrubeck/rust-debug-unreachable) | 1.0.6 | MIT | window |
| [nix](https://github.com/nix-rust/nix) | 0.28.0 | MIT | server |
| [num](https://github.com/rust-num/num) | 0.4.3 | MIT OR Apache-2.0 | server |
| [num-bigint](https://github.com/rust-num/num-bigint) | 0.4.8 | MIT OR Apache-2.0 | server |
| [num-complex](https://github.com/rust-num/num-complex) | 0.4.6 | MIT OR Apache-2.0 | server |
| [num-conv](https://github.com/jhpratt/num-conv) | 0.2.2 | MIT OR Apache-2.0 | window |
| [num-integer](https://github.com/rust-num/num-integer) | 0.1.47 | MIT OR Apache-2.0 | server |
| [num-iter](https://github.com/rust-num/num-iter) | 0.1.46 | MIT OR Apache-2.0 | server |
| [num-rational](https://github.com/rust-num/num-rational) | 0.4.2 | MIT OR Apache-2.0 | server |
| [num-traits](https://github.com/rust-num/num-traits) | 0.2.19 | MIT OR Apache-2.0 | server and window |
| [num_enum](https://github.com/illicitonion/num_enum) | 0.7.6 | BSD-3-Clause OR MIT OR Apache-2.0 | window |
| [num_enum_derive](https://github.com/illicitonion/num_enum) | 0.7.6 | BSD-3-Clause OR MIT OR Apache-2.0 | window |
| [objc2](https://github.com/madsmtm/objc2) | 0.6.5 | MIT | window |
| [objc2-app-kit](https://github.com/madsmtm/objc2) | 0.3.2 | Zlib OR Apache-2.0 OR MIT | window |
| [objc2-cloud-kit](https://github.com/madsmtm/objc2) | 0.3.2 | Zlib OR Apache-2.0 OR MIT | window |
| [objc2-core-data](https://github.com/madsmtm/objc2) | 0.3.2 | Zlib OR Apache-2.0 OR MIT | window |
| [objc2-core-foundation](https://github.com/madsmtm/objc2) | 0.3.2 | Zlib OR Apache-2.0 OR MIT | window |
| [objc2-core-graphics](https://github.com/madsmtm/objc2) | 0.3.2 | Zlib OR Apache-2.0 OR MIT | window |
| [objc2-core-image](https://github.com/madsmtm/objc2) | 0.3.2 | Zlib OR Apache-2.0 OR MIT | window |
| [objc2-core-location](https://github.com/madsmtm/objc2) | 0.3.2 | Zlib OR Apache-2.0 OR MIT | window |
| [objc2-core-text](https://github.com/madsmtm/objc2) | 0.3.2 | Zlib OR Apache-2.0 OR MIT | window |
| [objc2-encode](https://github.com/madsmtm/objc2) | 4.1.0 | MIT | window |
| [objc2-exception-helper](https://github.com/madsmtm/objc2) | 0.1.1 | Zlib OR Apache-2.0 OR MIT | window |
| [objc2-foundation](https://github.com/madsmtm/objc2) | 0.3.2 | MIT | window |
| [objc2-io-surface](https://github.com/madsmtm/objc2) | 0.3.2 | Zlib OR Apache-2.0 OR MIT | window |
| [objc2-quartz-core](https://github.com/madsmtm/objc2) | 0.3.2 | Zlib OR Apache-2.0 OR MIT | window |
| [objc2-ui-kit](https://github.com/madsmtm/objc2) | 0.3.2 | Zlib OR Apache-2.0 OR MIT | window |
| [objc2-user-notifications](https://github.com/madsmtm/objc2) | 0.3.2 | Zlib OR Apache-2.0 OR MIT | window |
| [objc2-web-kit](https://github.com/madsmtm/objc2) | 0.3.2 | Zlib OR Apache-2.0 OR MIT | window |
| [once_cell](https://github.com/matklad/once_cell) | 1.21.4 | MIT OR Apache-2.0 | server and window |
| [open](https://github.com/Byron/open-rs) | 5.4.5 | MIT | window |
| [option-ext](https://github.com/soc/option-ext.git) | 0.2.0 | MPL-2.0 | window |
| [ordered-stream](https://github.com/danieldg/ordered-stream) | 0.2.0 | MIT OR Apache-2.0 | server and window |
| [pango](https://github.com/gtk-rs/gtk-rs-core) | 0.18.3 | MIT | window |
| [pango-sys](https://github.com/gtk-rs/gtk-rs-core) | 0.18.0 | MIT | window |
| [parking](https://github.com/smol-rs/parking) | 2.2.1 | Apache-2.0 OR MIT | server and window |
| [parking_lot](https://github.com/Amanieu/parking_lot) | 0.12.5 | MIT OR Apache-2.0 | window |
| [parking_lot_core](https://github.com/Amanieu/parking_lot) | 0.9.12 | MIT OR Apache-2.0 | window |
| [pastey](https://github.com/as1100k/pastey) | 0.2.3 | MIT OR Apache-2.0 | server |
| [percent-encoding](https://github.com/servo/rust-url/) | 2.3.2 | MIT OR Apache-2.0 | server and window |
| [phf](https://github.com/rust-phf/rust-phf) | 0.13.1 | MIT | window |
| [phf](https://github.com/rust-phf/rust-phf) | 0.14.0 | MIT | window |
| [phf_codegen](https://github.com/rust-phf/rust-phf) | 0.13.1 | MIT | window |
| [phf_codegen](https://github.com/rust-phf/rust-phf) | 0.14.0 | MIT | window |
| [phf_generator](https://github.com/rust-phf/rust-phf) | 0.13.1 | MIT | window |
| [phf_generator](https://github.com/rust-phf/rust-phf) | 0.14.0 | MIT | window |
| [phf_macros](https://github.com/rust-phf/rust-phf) | 0.13.1 | MIT | window |
| [phf_macros](https://github.com/rust-phf/rust-phf) | 0.14.0 | MIT | window |
| [phf_shared](https://github.com/rust-phf/rust-phf) | 0.13.1 | MIT | window |
| [phf_shared](https://github.com/rust-phf/rust-phf) | 0.14.0 | MIT | window |
| [pin-project-lite](https://github.com/taiki-e/pin-project-lite) | 0.2.17 | Apache-2.0 OR MIT | server and window |
| [piper](https://github.com/smol-rs/piper) | 0.2.5 | MIT OR Apache-2.0 | server and window |
| [pkg-config](https://github.com/rust-lang/pkg-config-rs) | 0.3.34 | MIT OR Apache-2.0 | window |
| [plist](https://github.com/ebarnard/rust-plist/) | 1.10.3 | MIT | window |
| [png](https://github.com/image-rs/image-png) | 0.18.1 | MIT OR Apache-2.0 | window |
| [polling](https://github.com/smol-rs/polling) | 3.11.0 | Apache-2.0 OR MIT | server and window |
| [portable-atomic](https://github.com/taiki-e/portable-atomic) | 1.15.0 | Apache-2.0 OR MIT | window |
| [portable-atomic-util](https://github.com/taiki-e/portable-atomic-util) | 0.2.8 | Apache-2.0 OR MIT | window |
| [portable-pty](https://github.com/wezterm/wezterm) | 0.9.0 | MIT | server |
| [potential_utf](https://github.com/unicode-org/icu4x) | 0.1.6 | Unicode-3.0 | server and window |
| [powerfmt](https://github.com/jhpratt/powerfmt) | 0.2.1 | MIT OR Apache-2.0 | window |
| [ppv-lite86](https://github.com/cryptocorrosion/cryptocorrosion) | 0.2.21 | MIT OR Apache-2.0 | server |
| [precomputed-hash](https://github.com/emilio/precomputed-hash) | 0.1.1 | MIT | window |
| [proc-macro-crate](https://github.com/bkchr/proc-macro-crate) | 1.3.1 | MIT OR Apache-2.0 | window |
| [proc-macro-crate](https://github.com/bkchr/proc-macro-crate) | 2.0.2 | MIT OR Apache-2.0 | window |
| [proc-macro-crate](https://github.com/bkchr/proc-macro-crate) | 3.5.0 | MIT OR Apache-2.0 | server and window |
| [proc-macro-error](https://gitlab.com/CreepySkeleton/proc-macro-error) | 1.0.4 | MIT OR Apache-2.0 | window |
| [proc-macro-error-attr](https://gitlab.com/CreepySkeleton/proc-macro-error) | 1.0.4 | MIT OR Apache-2.0 | window |
| [proc-macro2](https://github.com/dtolnay/proc-macro2) | 1.0.107 | MIT OR Apache-2.0 | server and window |
| [qrcode](https://github.com/kennytm/qrcode-rust) | 0.14.1 | MIT OR Apache-2.0 | server |
| [quick-xml](https://github.com/tafia/quick-xml) | 0.42.0 | MIT | window |
| [quinn](https://github.com/quinn-rs/quinn) | 0.11.12 | MIT OR Apache-2.0 | server |
| [quinn-proto](https://github.com/quinn-rs/quinn) | 0.11.19 | MIT OR Apache-2.0 | server |
| [quinn-udp](https://github.com/quinn-rs/quinn) | 0.5.16 | MIT OR Apache-2.0 | server |
| [quote](https://github.com/dtolnay/quote) | 1.0.47 | MIT OR Apache-2.0 | server and window |
| [r-efi](https://github.com/r-efi/r-efi) | 5.3.0 | MIT OR Apache-2.0 OR LGPL-2.1-or-later | server and window |
| [r-efi](https://github.com/r-efi/r-efi) | 6.0.0 | MIT OR Apache-2.0 OR LGPL-2.1-or-later | server and window |
| [rand](https://github.com/rust-random/rand) | 0.10.3 | MIT OR Apache-2.0 | server |
| [rand](https://github.com/rust-random/rand) | 0.9.5 | MIT OR Apache-2.0 | server |
| [rand_chacha](https://github.com/rust-random/rand) | 0.9.0 | MIT OR Apache-2.0 | server |
| [rand_core](https://github.com/rust-random/rand_core) | 0.10.1 | MIT OR Apache-2.0 | server |
| [rand_core](https://github.com/rust-random/rand) | 0.9.5 | MIT OR Apache-2.0 | server |
| [rand_pcg](https://github.com/rust-random/rngs) | 0.10.2 | MIT OR Apache-2.0 | server |
| [raw-window-handle](https://github.com/rust-windowing/raw-window-handle) | 0.6.2 | MIT OR Apache-2.0 OR Zlib | window |
| [redox_syscall](https://gitlab.redox-os.org/redox-os/syscall) | 0.5.18 | MIT | window |
| [redox_users](https://gitlab.redox-os.org/redox-os/users) | 0.5.3 | MIT | window |
| [ref-cast](https://github.com/dtolnay/ref-cast) | 1.0.27 | MIT OR Apache-2.0 | window |
| [ref-cast-impl](https://github.com/dtolnay/ref-cast) | 1.0.27 | MIT OR Apache-2.0 | window |
| [regex](https://github.com/rust-lang/regex) | 1.13.1 | MIT OR Apache-2.0 | server and window |
| [regex-automata](https://github.com/rust-lang/regex) | 0.4.18 | MIT OR Apache-2.0 | server and window |
| [regex-syntax](https://github.com/rust-lang/regex) | 0.8.11 | MIT OR Apache-2.0 | server and window |
| [reqwest](https://github.com/seanmonstar/reqwest) | 0.12.28 | MIT OR Apache-2.0 | server |
| [reqwest](https://github.com/seanmonstar/reqwest) | 0.13.5 | MIT OR Apache-2.0 | window |
| [rfd](https://github.com/PolyMeilex/rfd) | 0.17.2 | MIT | window |
| [ring](https://github.com/briansmith/ring) | 0.17.14 | Apache-2.0 AND ISC | server |
| [rustc-hash](https://github.com/rust-lang/rustc-hash) | 2.1.3 | Apache-2.0 OR MIT | server and window |
| [rustc_version](https://github.com/djc/rustc-version-rs) | 0.4.1 | MIT OR Apache-2.0 | window |
| [rustix](https://github.com/bytecodealliance/rustix) | 1.1.6 | Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT | server and window |
| [rustls](https://github.com/rustls/rustls) | 0.23.46 | Apache-2.0 OR ISC OR MIT | server |
| [rustls-pki-types](https://github.com/rustls/pki-types) | 1.16.0 | MIT OR Apache-2.0 | server |
| [rustls-webpki](https://github.com/rustls/webpki) | 0.103.17 | ISC | server |
| [rustversion](https://github.com/dtolnay/rustversion) | 1.0.23 | MIT OR Apache-2.0 | server and window |
| [ryu](https://github.com/dtolnay/ryu) | 1.0.23 | Apache-2.0 OR BSL-1.0 | server |
| [same-file](https://github.com/BurntSushi/same-file) | 1.0.6 | Unlicense/MIT | window |
| [schemars](https://github.com/GREsau/schemars) | 0.8.22 | MIT | window |
| [schemars](https://github.com/GREsau/schemars) | 0.9.0 | MIT | window |
| [schemars](https://github.com/GREsau/schemars) | 1.2.3 | MIT | window |
| [schemars_derive](https://github.com/GREsau/schemars) | 0.8.22 | MIT | window |
| [scopeguard](https://github.com/bluss/scopeguard) | 1.2.0 | MIT OR Apache-2.0 | window |
| [secret-service](https://github.com/hwchen/secret-service-rs.git) | 5.2.0 | MIT OR Apache-2.0 | server |
| [security-framework](https://github.com/kornelski/rust-security-framework) | 3.7.0 | MIT OR Apache-2.0 | server |
| [security-framework-sys](https://github.com/kornelski/rust-security-framework) | 2.17.0 | MIT OR Apache-2.0 | server |
| [selectors](https://github.com/servo/stylo) | 0.38.0 | MPL-2.0 | window |
| [selectors](https://github.com/servo/stylo) | 0.41.0 | MPL-2.0 | window |
| [semver](https://github.com/dtolnay/semver) | 1.0.28 | MIT OR Apache-2.0 | window |
| [serde](https://github.com/serde-rs/serde) | 1.0.229 | MIT OR Apache-2.0 | server and window |
| [serde-untagged](https://github.com/dtolnay/serde-untagged) | 0.1.9 | MIT OR Apache-2.0 | window |
| [serde_core](https://github.com/serde-rs/serde) | 1.0.229 | MIT OR Apache-2.0 | server and window |
| [serde_derive](https://github.com/serde-rs/serde) | 1.0.229 | MIT OR Apache-2.0 | server and window |
| [serde_derive_internals](https://github.com/serde-rs/serde) | 0.29.1 | MIT OR Apache-2.0 | window |
| [serde_json](https://github.com/serde-rs/json) | 1.0.154 | MIT OR Apache-2.0 | server and window |
| [serde_path_to_error](https://github.com/dtolnay/path-to-error) | 0.1.20 | MIT OR Apache-2.0 | server |
| [serde_repr](https://github.com/dtolnay/serde-repr) | 0.1.21 | MIT OR Apache-2.0 | server and window |
| [serde_spanned](https://github.com/toml-rs/toml) | 0.6.9 | MIT OR Apache-2.0 | window |
| [serde_spanned](https://github.com/toml-rs/toml) | 1.1.3 | MIT OR Apache-2.0 | window |
| [serde_urlencoded](https://github.com/nox/serde_urlencoded) | 0.7.1 | MIT/Apache-2.0 | server |
| [serde_with](https://github.com/jonasbb/serde_with/) | 3.24.0 | MIT OR Apache-2.0 | window |
| [serde_with_macros](https://github.com/jonasbb/serde_with/) | 3.24.0 | MIT OR Apache-2.0 | window |
| [serial2](https://github.com/de-vri-es/serial2-rs) | 0.2.39 | BSD-2-Clause OR Apache-2.0 | server |
| [serialize-to-javascript](https://github.com/chippers/serialize-to-javascript) | 0.1.2 | MIT OR Apache-2.0 | window |
| [serialize-to-javascript-impl](https://github.com/chippers/serialize-to-javascript) | 0.1.2 | MIT OR Apache-2.0 | window |
| [servo_arc](https://github.com/servo/stylo) | 0.4.3 | MIT OR Apache-2.0 | window |
| [servo_arc](https://github.com/servo/stylo) | 0.5.0 | MIT OR Apache-2.0 | window |
| [sha1](https://github.com/RustCrypto/hashes) | 0.10.7 | MIT OR Apache-2.0 | server |
| [sha2](https://github.com/RustCrypto/hashes) | 0.10.9 | MIT OR Apache-2.0 | window |
| [sha2](https://github.com/RustCrypto/hashes) | 0.11.1 | MIT OR Apache-2.0 | server |
| [shared_library](https://github.com/tomaka/shared_library/) | 0.1.9 | Apache-2.0/MIT | server |
| [shell-words](https://github.com/tmiasko/shell-words) | 1.1.1 | MIT/Apache-2.0 | server |
| [shlex](https://github.com/comex/rust-shlex) | 2.0.1 | MIT OR Apache-2.0 | server and window |
| [signal-hook-registry](https://github.com/vorner/signal-hook) | 1.4.8 | MIT OR Apache-2.0 | server and window |
| [simd-adler32](https://github.com/mcountryman/simd-adler32) | 0.3.10 | MIT | window |
| [siphasher](https://github.com/jedisct1/rust-siphash) | 1.0.4 | MIT OR Apache-2.0 | window |
| [slab](https://github.com/tokio-rs/slab) | 0.4.12 | MIT | server and window |
| [smallvec](https://github.com/servo/rust-smallvec) | 1.16.5 | MIT OR Apache-2.0 | server and window |
| [socket2](https://github.com/rust-lang/socket2) | 0.6.5 | MIT OR Apache-2.0 | server and window |
| [softbuffer](https://github.com/rust-windowing/softbuffer) | 0.4.8 | MIT OR Apache-2.0 | window |
| [soup3](https://gitlab.gnome.org/World/Rust/soup3-rs) | 0.5.0 | MIT | window |
| [soup3-sys](https://gitlab.gnome.org/World/Rust/soup3-rs) | 0.5.0 | MIT | window |
| [stable_deref_trait](https://github.com/storyyeller/stable_deref_trait) | 1.2.1 | MIT OR Apache-2.0 | server and window |
| [static_vcruntime](https://github.com/ChrisDenton/static_vcruntime) | 3.0.0 | MIT OR Apache-2.0 OR Zlib | window |
| [string_cache](https://github.com/servo/string-cache) | 0.11.0 | MIT OR Apache-2.0 | window |
| [string_cache](https://github.com/servo/string-cache) | 0.9.0 | MIT OR Apache-2.0 | window |
| [string_cache_codegen](https://github.com/servo/string-cache) | 0.11.2 | MIT OR Apache-2.0 | window |
| [string_cache_codegen](https://github.com/servo/string-cache) | 0.6.1 | MIT OR Apache-2.0 | window |
| [strsim](https://github.com/rapidfuzz/strsim-rs) | 0.11.1 | MIT | window |
| [subtle](https://github.com/dalek-cryptography/subtle) | 2.6.1 | BSD-3-Clause | server |
| [swift-rs](https://github.com/Brendonovich/swift-rs) | 1.0.9 | MIT OR Apache-2.0 | window |
| [syn](https://github.com/dtolnay/syn) | 1.0.109 | MIT OR Apache-2.0 | window |
| [syn](https://github.com/dtolnay/syn) | 2.0.119 | MIT OR Apache-2.0 | server and window |
| [syn](https://github.com/dtolnay/syn) | 3.0.10 | MIT OR Apache-2.0 | server and window |
| [sync_wrapper](https://github.com/Actyx/sync_wrapper) | 1.0.2 | Apache-2.0 | server and window |
| [synstructure](https://github.com/mystor/synstructure) | 0.14.0 | MIT | server and window |
| [system-deps](https://github.com/gdesmott/system-deps) | 6.2.2 | MIT OR Apache-2.0 | window |
| [tao](https://github.com/tauri-apps/tao) | 0.37.2 | Apache-2.0 | window |
| [tao-macros](https://github.com/tauri-apps/tao) | 0.1.4 | MIT OR Apache-2.0 | window |
| [target-lexicon](https://github.com/bytecodealliance/target-lexicon) | 0.12.16 | Apache-2.0 WITH LLVM-exception | window |
| [tauri](https://github.com/tauri-apps/tauri) | 2.12.5 | Apache-2.0 OR MIT | window |
| [tauri-build](https://github.com/tauri-apps/tauri) | 2.7.4 | Apache-2.0 OR MIT | window |
| [tauri-codegen](https://github.com/tauri-apps/tauri) | 2.7.4 | Apache-2.0 OR MIT | window |
| [tauri-macros](https://github.com/tauri-apps/tauri) | 2.7.4 | Apache-2.0 OR MIT | window |
| [tauri-plugin](https://github.com/tauri-apps/tauri) | 2.7.2 | Apache-2.0 OR MIT | window |
| [tauri-plugin-dialog](https://github.com/tauri-apps/plugins-workspace) | 2.8.4 | Apache-2.0 OR MIT | window |
| [tauri-plugin-fs](https://github.com/tauri-apps/plugins-workspace) | 2.7.1 | Apache-2.0 OR MIT | window |
| [tauri-plugin-opener](https://github.com/tauri-apps/plugins-workspace) | 2.7.3 | Apache-2.0 OR MIT | window |
| [tauri-plugin-single-instance](https://github.com/tauri-apps/plugins-workspace) | 2.5.5 | Apache-2.0 OR MIT | window |
| [tauri-plugin-window-state](https://github.com/tauri-apps/plugins-workspace) | 2.5.0 | Apache-2.0 OR MIT | window |
| [tauri-runtime](https://github.com/tauri-apps/tauri) | 2.12.2 | Apache-2.0 OR MIT | window |
| [tauri-runtime-wry](https://github.com/tauri-apps/tauri) | 2.12.3 | Apache-2.0 OR MIT | window |
| [tauri-utils](https://github.com/tauri-apps/tauri) | 2.10.2 | Apache-2.0 OR MIT | window |
| [tauri-winres](https://github.com/tauri-apps/winres) | 0.3.7 | MIT | window |
| [tempfile](https://github.com/Stebalien/tempfile) | 3.27.0 | MIT OR Apache-2.0 | server and window |
| [tendril](https://github.com/servo/html5ever) | 0.5.1 | MIT OR Apache-2.0 | window |
| [thiserror](https://github.com/dtolnay/thiserror) | 1.0.69 | MIT OR Apache-2.0 | server and window |
| [thiserror](https://github.com/dtolnay/thiserror) | 2.0.21 | MIT OR Apache-2.0 | server and window |
| [thiserror-impl](https://github.com/dtolnay/thiserror) | 1.0.69 | MIT OR Apache-2.0 | server and window |
| [thiserror-impl](https://github.com/dtolnay/thiserror) | 2.0.21 | MIT OR Apache-2.0 | server and window |
| [time](https://github.com/time-rs/time) | 0.3.55 | MIT OR Apache-2.0 | window |
| [time-core](https://github.com/time-rs/time) | 0.1.9 | MIT OR Apache-2.0 | window |
| [time-macros](https://github.com/time-rs/time) | 0.2.32 | MIT OR Apache-2.0 | window |
| [tinystr](https://github.com/unicode-org/icu4x) | 0.8.5 | Unicode-3.0 | server and window |
| [tinyvec](https://github.com/Lokathor/tinyvec) | 1.13.3 | Zlib OR Apache-2.0 OR MIT | server and window |
| [tokio](https://github.com/tokio-rs/tokio) | 1.54.1 | MIT | server and window |
| [tokio-macros](https://github.com/tokio-rs/tokio) | 2.7.2 | MIT | server |
| [tokio-rustls](https://github.com/rustls/tokio-rustls) | 0.26.6 | MIT OR Apache-2.0 | server |
| [tokio-tungstenite](https://github.com/snapview/tokio-tungstenite) | 0.29.0 | MIT | server |
| [tokio-util](https://github.com/tokio-rs/tokio) | 0.7.20 | MIT | window |
| [toml](https://github.com/toml-rs/toml) | 0.8.2 | MIT OR Apache-2.0 | window |
| [toml](https://github.com/toml-rs/toml) | 1.2.1+spec-1.1.0 | MIT OR Apache-2.0 | window |
| [toml_datetime](https://github.com/toml-rs/toml) | 0.6.3 | MIT OR Apache-2.0 | window |
| [toml_datetime](https://github.com/toml-rs/toml) | 1.1.3+spec-1.1.0 | MIT OR Apache-2.0 | server and window |
| [toml_edit](https://github.com/toml-rs/toml) | 0.19.15 | MIT OR Apache-2.0 | window |
| [toml_edit](https://github.com/toml-rs/toml) | 0.20.2 | MIT OR Apache-2.0 | window |
| [toml_edit](https://github.com/toml-rs/toml) | 0.25.19+spec-1.1.0 | MIT OR Apache-2.0 | server and window |
| [toml_parser](https://github.com/toml-rs/toml) | 1.1.5+spec-1.1.0 | MIT OR Apache-2.0 | server and window |
| [toml_writer](https://github.com/toml-rs/toml) | 1.2.0+spec-1.1.0 | MIT OR Apache-2.0 | window |
| [tower](https://github.com/tower-rs/tower) | 0.5.3 | MIT | server and window |
| [tower-http](https://github.com/tower-rs/tower-http) | 0.6.11 | MIT | server and window |
| [tower-layer](https://github.com/tower-rs/tower) | 0.3.3 | MIT | server and window |
| [tower-service](https://github.com/tower-rs/tower) | 0.3.3 | MIT | server and window |
| [tracing](https://github.com/tokio-rs/tracing) | 0.1.44 | MIT | server and window |
| [tracing-attributes](https://github.com/tokio-rs/tracing) | 0.1.31 | MIT | server and window |
| [tracing-core](https://github.com/tokio-rs/tracing) | 0.1.36 | MIT | server and window |
| [tray-icon](https://github.com/tauri-apps/tray-icon) | 0.25.1 | MIT OR Apache-2.0 | window |
| [try-lock](https://github.com/seanmonstar/try-lock) | 0.2.5 | MIT | server and window |
| [tungstenite](https://github.com/snapview/tungstenite-rs) | 0.29.0 | MIT OR Apache-2.0 | server |
| [typeid](https://github.com/dtolnay/typeid) | 1.0.3 | MIT OR Apache-2.0 | window |
| [typenum](https://github.com/paholg/typenum) | 1.20.1 | MIT OR Apache-2.0 | server and window |
| [uds_windows](https://github.com/haraldh/rust_uds_windows) | 1.2.1 | MIT | server and window |
| [unicode-ident](https://github.com/dtolnay/unicode-ident) | 1.0.27 | (MIT OR Apache-2.0) AND Unicode-3.0 | server and window |
| [unicode-segmentation](https://github.com/unicode-rs/unicode-segmentation) | 1.13.3 | MIT OR Apache-2.0 | window |
| [untrusted](https://github.com/briansmith/untrusted) | 0.9.0 | ISC | server |
| [url](https://github.com/servo/rust-url) | 2.5.8 | MIT OR Apache-2.0 | server and window |
| [urlpattern](https://github.com/denoland/rust-urlpattern) | 0.6.0 | MIT | window |
| [utf8_iter](https://github.com/hsivonen/utf8_iter) | 1.1.0 | Apache-2.0 OR MIT | server and window |
| [utf_types](https://github.com/hsivonen/utf_types) | 1.0.0 | Apache-2.0 OR MIT | server and window |
| [uuid](https://github.com/uuid-rs/uuid) | 1.29.2 | Apache-2.0 OR MIT | server and window |
| [version-compare](https://gitlab.com/timvisee/version-compare) | 0.2.1 | MIT | window |
| [version_check](https://github.com/SergioBenitez/version_check) | 0.9.5 | MIT/Apache-2.0 | server and window |
| [vswhom](https://github.com/nabijaczleweli/vswhom.rs) | 0.1.0 | MIT | window |
| [vswhom-sys](https://github.com/nabijaczleweli/vswhom-sys.rs) | 0.1.3 | MIT | window |
| [walkdir](https://github.com/BurntSushi/walkdir) | 2.5.0 | Unlicense/MIT | window |
| [want](https://github.com/seanmonstar/want) | 0.3.2 | MIT | server and window |
| [wasi](https://github.com/bytecodealliance/wasi) | 0.11.1+wasi-snapshot-preview1 | Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT | server and window |
| [wasip2](https://github.com/bytecodealliance/wasi-rs) | 1.0.4+wasi-0.2.12 | Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT | server and window |
| [wasm-bindgen](https://github.com/wasm-bindgen/wasm-bindgen) | 0.2.130 | MIT OR Apache-2.0 | server and window |
| [wasm-bindgen-futures](https://github.com/wasm-bindgen/wasm-bindgen/tree/master/crates/futures) | 0.4.80 | MIT OR Apache-2.0 | server and window |
| [wasm-bindgen-macro](https://github.com/wasm-bindgen/wasm-bindgen/tree/master/crates/macro) | 0.2.130 | MIT OR Apache-2.0 | server and window |
| [wasm-bindgen-macro-support](https://github.com/wasm-bindgen/wasm-bindgen/tree/main/crates/macro-support) | 0.2.130 | MIT OR Apache-2.0 | server and window |
| [wasm-bindgen-shared](https://github.com/wasm-bindgen/wasm-bindgen/tree/master/crates/shared) | 0.2.130 | MIT OR Apache-2.0 | server and window |
| [wasm-streams](https://github.com/MattiasBuelens/wasm-streams/) | 0.5.0 | MIT OR Apache-2.0 | window |
| [web-sys](https://github.com/wasm-bindgen/wasm-bindgen/tree/master/crates/web-sys) | 0.3.107 | MIT OR Apache-2.0 | server and window |
| [web-time](https://github.com/daxpedda/web-time) | 1.1.0 | MIT OR Apache-2.0 | server and window |
| [web_atoms](https://github.com/servo/html5ever) | 0.2.6 | MIT OR Apache-2.0 | window |
| [web_atoms](https://github.com/servo/html5ever) | 0.3.0 | MIT OR Apache-2.0 | window |
| [webkit2gtk](https://github.com/tauri-apps/webkit2gtk-rs) | 2.0.2 | MIT | window |
| [webkit2gtk-sys](https://github.com/tauri-apps/webkit2gtk-rs) | 2.0.2 | MIT | window |
| [webpki-roots](https://github.com/rustls/webpki-roots) | 1.0.12 | CDLA-Permissive-2.0 | server |
| [webview2-com](https://github.com/wravery/webview2-rs) | 0.39.1 | MIT | window |
| [webview2-com-macros](https://github.com/wravery/webview2-rs) | 0.8.1 | MIT | window |
| [webview2-com-sys](https://github.com/wravery/webview2-rs) | 0.39.1 | MIT | window |
| [winapi](https://github.com/retep998/winapi-rs) | 0.3.9 | MIT/Apache-2.0 | server and window |
| [winapi-i686-pc-windows-gnu](https://github.com/retep998/winapi-rs) | 0.4.0 | MIT/Apache-2.0 | server and window |
| [winapi-util](https://github.com/BurntSushi/winapi-util) | 0.1.11 | Unlicense OR MIT | window |
| [winapi-x86_64-pc-windows-gnu](https://github.com/retep998/winapi-rs) | 0.4.0 | MIT/Apache-2.0 | server and window |
| [window-vibrancy](https://github.com/tauri-apps/tauri-plugin-vibrancy) | 0.8.1 | Apache-2.0 OR MIT | window |
| [windows](https://github.com/microsoft/windows-rs) | 0.62.2 | MIT OR Apache-2.0 | window |
| [windows-collections](https://github.com/microsoft/windows-rs) | 0.3.2 | MIT OR Apache-2.0 | window |
| [windows-core](https://github.com/microsoft/windows-rs) | 0.62.2 | MIT OR Apache-2.0 | window |
| [windows-future](https://github.com/microsoft/windows-rs) | 0.3.2 | MIT OR Apache-2.0 | window |
| [windows-implement](https://github.com/microsoft/windows-rs) | 0.60.2 | MIT OR Apache-2.0 | window |
| [windows-interface](https://github.com/microsoft/windows-rs) | 0.59.3 | MIT OR Apache-2.0 | window |
| [windows-link](https://github.com/microsoft/windows-rs) | 0.2.1 | MIT OR Apache-2.0 | server and window |
| [windows-native-keyring-store](https://github.com/open-source-cooperative/windows-native-keyring-store.git) | 1.1.0 | MIT OR Apache-2.0 | server |
| [windows-numerics](https://github.com/microsoft/windows-rs) | 0.3.1 | MIT OR Apache-2.0 | window |
| [windows-result](https://github.com/microsoft/windows-rs) | 0.4.1 | MIT OR Apache-2.0 | window |
| [windows-strings](https://github.com/microsoft/windows-rs) | 0.5.1 | MIT OR Apache-2.0 | window |
| [windows-sys](https://github.com/microsoft/windows-rs) | 0.45.0 | MIT OR Apache-2.0 | window |
| [windows-sys](https://github.com/microsoft/windows-rs) | 0.52.0 | MIT OR Apache-2.0 | server |
| [windows-sys](https://github.com/microsoft/windows-rs) | 0.61.2 | MIT OR Apache-2.0 | server and window |
| [windows-targets](https://github.com/microsoft/windows-rs) | 0.42.2 | MIT OR Apache-2.0 | window |
| [windows-targets](https://github.com/microsoft/windows-rs) | 0.52.6 | MIT OR Apache-2.0 | server |
| [windows-threading](https://github.com/microsoft/windows-rs) | 0.2.1 | MIT OR Apache-2.0 | window |
| [windows-version](https://github.com/microsoft/windows-rs) | 0.1.7 | MIT OR Apache-2.0 | window |
| [windows_aarch64_gnullvm](https://github.com/microsoft/windows-rs) | 0.42.2 | MIT OR Apache-2.0 | window |
| [windows_aarch64_gnullvm](https://github.com/microsoft/windows-rs) | 0.52.6 | MIT OR Apache-2.0 | server |
| [windows_aarch64_msvc](https://github.com/microsoft/windows-rs) | 0.42.2 | MIT OR Apache-2.0 | window |
| [windows_aarch64_msvc](https://github.com/microsoft/windows-rs) | 0.52.6 | MIT OR Apache-2.0 | server |
| [windows_i686_gnu](https://github.com/microsoft/windows-rs) | 0.42.2 | MIT OR Apache-2.0 | window |
| [windows_i686_gnu](https://github.com/microsoft/windows-rs) | 0.52.6 | MIT OR Apache-2.0 | server |
| [windows_i686_gnullvm](https://github.com/microsoft/windows-rs) | 0.52.6 | MIT OR Apache-2.0 | server |
| [windows_i686_msvc](https://github.com/microsoft/windows-rs) | 0.42.2 | MIT OR Apache-2.0 | window |
| [windows_i686_msvc](https://github.com/microsoft/windows-rs) | 0.52.6 | MIT OR Apache-2.0 | server |
| [windows_x86_64_gnu](https://github.com/microsoft/windows-rs) | 0.42.2 | MIT OR Apache-2.0 | window |
| [windows_x86_64_gnu](https://github.com/microsoft/windows-rs) | 0.52.6 | MIT OR Apache-2.0 | server |
| [windows_x86_64_gnullvm](https://github.com/microsoft/windows-rs) | 0.42.2 | MIT OR Apache-2.0 | window |
| [windows_x86_64_gnullvm](https://github.com/microsoft/windows-rs) | 0.52.6 | MIT OR Apache-2.0 | server |
| [windows_x86_64_msvc](https://github.com/microsoft/windows-rs) | 0.42.2 | MIT OR Apache-2.0 | window |
| [windows_x86_64_msvc](https://github.com/microsoft/windows-rs) | 0.52.6 | MIT OR Apache-2.0 | server |
| [winnow](https://github.com/winnow-rs/winnow) | 0.5.40 | MIT | window |
| [winnow](https://github.com/winnow-rs/winnow) | 1.0.5 | MIT | server and window |
| [winreg](https://github.com/gentoo90/winreg-rs) | 0.10.1 | MIT | server |
| [winreg](https://github.com/gentoo90/winreg-rs) | 0.56.0 | MIT | window |
| [wit-bindgen](https://github.com/bytecodealliance/wit-bindgen) | 0.57.1 | Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT | server and window |
| [writeable](https://github.com/unicode-org/icu4x) | 0.6.4 | Unicode-3.0 | server and window |
| [wry](https://github.com/tauri-apps/wry) | 0.57.2 | Apache-2.0 OR MIT | window |
| [x11](https://github.com/AltF02/x11-rs.git) | 2.21.0 | MIT | window |
| [x11-dl](https://github.com/AltF02/x11-rs.git) | 2.21.0 | MIT | window |
| [yoke](https://github.com/unicode-org/icu4x) | 0.8.4 | Unicode-3.0 | server and window |
| [yoke-derive](https://github.com/unicode-org/icu4x) | 0.8.4 | Unicode-3.0 | server and window |
| [zbus](https://github.com/z-galaxy/zbus/) | 5.19.0 | MIT | server and window |
| [zbus-secret-service-keyring-store](https://github.com/open-source-cooperative/zbus-secret-service-keyring-store.git) | 1.0.1 | MIT OR Apache-2.0 | server |
| [zbus_macros](https://github.com/z-galaxy/zbus/) | 5.19.0 | MIT | server and window |
| [zbus_names](https://github.com/z-galaxy/zbus/) | 4.3.5 | MIT | server and window |
| [zcheapstr](https://github.com/z-galaxy/zcheapstr/) | 1.2.0 | MIT | server and window |
| [zerocopy](https://github.com/google/zerocopy) | 0.8.63 | BSD-2-Clause OR Apache-2.0 OR MIT | server |
| [zerocopy-derive](https://github.com/google/zerocopy) | 0.8.63 | BSD-2-Clause OR Apache-2.0 OR MIT | server |
| [zerofrom](https://github.com/unicode-org/icu4x) | 0.1.8 | Unicode-3.0 | server and window |
| [zerofrom-derive](https://github.com/unicode-org/icu4x) | 0.1.8 | Unicode-3.0 | server and window |
| [zeroize](https://github.com/RustCrypto/utils) | 1.9.1 | Apache-2.0 OR MIT | server |
| [zerotrie](https://github.com/unicode-org/icu4x) | 0.2.5 | Unicode-3.0 | server and window |
| [zerovec](https://github.com/unicode-org/icu4x) | 0.11.9 | Unicode-3.0 | server and window |
| [zerovec-derive](https://github.com/unicode-org/icu4x) | 0.11.7 | Unicode-3.0 | server and window |
| [zlib-rs](https://github.com/trifectatechfoundation/zlib-rs) | 0.6.8 | Zlib | window |
| [zmij](https://github.com/dtolnay/zmij) | 1.0.23 | MIT | server and window |
| [zvariant](https://github.com/z-galaxy/zbus/) | 5.15.1 | MIT | server and window |
| [zvariant_derive](https://github.com/z-galaxy/zbus/) | 5.15.1 | MIT | server and window |
| [zvariant_utils](https://github.com/z-galaxy/zbus/) | 4.2.0 | MIT | server and window |

</details>

<!-- crates end -->
