# Contributing

Small steps. Each change is something you can see or use the same day, with a check that proves it.

## Turn on the leak guard first

```sh
git config core.hooksPath .githooks
tools/leak-guard --test
```

Put your private words in `~/.config/hi.ai/private-words`, one per line: machine names, addresses, paths, names. The file stays outside the repo. Before every commit the guard checks the staged lines for those words and for key shapes. A hit blocks the commit and names only the file, never the word. Never commit with `--no-verify`; take the word out instead.

Before a release, or before a copy of the repo goes public:

```sh
tools/leak-guard --all       # every tracked file
tools/leak-guard --history   # every commit of every branch, its message, author and branch name
```

`--history` prints counts with the word's line number in your list, never the word. A hit in an old commit stays there until the history is rewritten; that is the owner's call.

## Checks before you push

```sh
cargo test
cargo clippy --all-targets
```

Both must end with 0 failures and 0 warnings. New logic (a branch, a loop, a parser, anything about security) comes with one small test.

## Rules for the code

- No hard coded paths, names or keys. Settings come from environment variables or from files under `~/.config/hi.ai`, and data goes under the XDG folders.
- A new dependency only when it saves real work. Its licence must be on the allow list in `deny.toml`; add a row to `docs/LICENCES.md` and run `cargo deny check licenses`.
- Code from AGPL, SSPL, FSL or unlicensed projects is never copied in. Such tools run as separate, unmodified programs.
- A comment says why, not what. A shortcut with a known limit says so: `shortcut: <the limit>, <when to upgrade>`.
- Text for people is plain short English with no filler.
- No placeholder in a flow people use: every button calls a route the server has (`tools/check-pages.js` checks this), and a step shows a real state, never text that stands in for work not done. Not built yet means the button is not there.
- No agent config files (`CLAUDE.md`, `.claude/`) in the repo.

## Make the release archive

```sh
CARGO_BUILD_JOBS=2 tools/package
```

It builds the release binary as a static program for `x86_64-unknown-linux-musl` (add the target once with `rustup target add x86_64-unknown-linux-musl`; it also needs `musl-gcc`, package `musl-tools` on Debian and Ubuntu), so the archive runs on any x86_64 Linux whatever its glibc. It maps build paths out of the binary, collects the licence text of every crate inside it into `THIRD-PARTY-LICENSES.txt`, runs the leak guard over every file of the package (the binary too), and writes `dist/hi-ai-<version>-linux-<arch>.tar.gz` and `dist/SHA256SUMS`. It needs jq. `dist/` is not committed.

## Licence of contributions

Unless you say otherwise, any contribution you submit for inclusion in hi.ai, as defined in the Apache-2.0 licence, is dual licensed MIT OR Apache-2.0, without any extra terms.
