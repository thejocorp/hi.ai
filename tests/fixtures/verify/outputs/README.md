# What the real programs print for their version flag

Each run: `env -i PATH HOME LANG=C`, no input, 5 second limit, nothing else run. File `<bin>.txt` is the exact standard output; `<bin>.desktop.txt` is a second capture of the same program on the desktop PC. A user's home folder in the output is written `~`.

| bin | arguments | exit code | printed to stderr instead | ms | captured on |
|---|---|---|---|---|---|
| claude | --version | 0 | no | 853 | build VM |
| codex | --version | 0 | no | 516 | build VM |
| gemini | --version | 124 (timed out, see below) | no | 5831 | build VM |
| agy | --version | 0 | no | 1296 | build VM |
| cursor-agent | --version | 0 | no | 2406 | build VM |
| crush | --version | 0 | no | 635 | build VM |
| pi | --version | 0 | no | 1392 | build VM |
| opencode | --version | 0 | no | 834 | build VM |
| hermes | --version | 124 (timed out, see below) | no | 5012 | build VM |
| copilot | --version | 0 | no | 665 | build VM |
| git | --version | 0 | no | 9 | build VM |
| gh | --version | 0 | no | 285 | build VM |
| google-chrome-stable | --version | 0 | no | 593 | build VM |
| claude.desktop | --version | 0 | no | 10 | desktop PC |
| agy.desktop | --version | 0 | no | 121 | desktop PC |
| hermes.desktop | --version | 124 (timed out, see below) | no | 5011 | desktop PC |
| git.desktop | --version | 0 | no | 12 | desktop PC |
| gh.desktop | --version | 0 | no | 39 | desktop PC |
| codebase-memory-mcp | --version | 0 | no | 25 | desktop PC |
| hex | --version | 0 | no | 36 | desktop PC |
| chromium | --version | 0 | no | 104 | desktop PC |
| aider | --version | 0 | no | 1186 | throwaway container (pip aider-chat) |
| amp | --version | 0 | no | 989 | throwaway container (npm) |
| auggie | --version | 0 | no | 2721 | throwaway container (npm) |
| cline | --version | 0 | no | 2080 | throwaway container (npm) |
| cn | --version | 0 | no | 3408 | throwaway container (npm @continuedev/cli) |
| qwen | --version | 0 | no | 108 | throwaway container (npm) |
| kilo | --version | 0 | no | 1436 | throwaway container (npm @kilocode/cli) |
| openclaw | --version | 0 | no | 131 | throwaway container (npm) |
| gt | --version | 0 | no | 141 | throwaway container (official release v1.2.0 from gitea.com/gitea/cli, checksum checked) |
| llm | --version | 0 | no | 2092 | throwaway container (pip) |
| kimi | --version | 0 | no | 190 | throwaway container (pip kimi-cli) |
| vibe | --version | 0 | no | 57 | throwaway container (pip mistral-vibe) |
| tailscale | --version | 0 | no | n/a | official image (time includes the image pull) |
| zerotier-cli | -v | 0 | no | n/a | official image (`-v`) |

Two captures wait in `../pending/`, because the catalog test wants an entry for every file here. `kimi.txt` is the retired pip package `kimi-cli` (its second line says so), not the Kimi Code CLI the app lists: that program needs its own capture before it gets an entry. `gt-graphite.txt` is another program that installs itself as `gt` (npm `@withgraphite/graphite-cli`, it prints only `1.8.6`); it stays as the counter example, and a test holds that the catalog does not read it as the Gitea CLI.

Not installed on either machine and not captured in a container: `aichat` (a Rust binary, no package in the container images used), `chromium-browser`, `droid` (installer needs an account), `fabric` (Go build, skipped in the time box), `fj` and `glab` (no package in the container's apt; their releases are plain downloads, not tried), `google-chrome` (the desktop name; `google-chrome-stable` is captured), `kiro-cli` (installer needs an account), `plandex` (installer script, skipped), `sgpt` (installed, but `--version` asks for an OpenAI key on a missing terminal and exits 1 with nothing on stdout: this is a real shape, the program cannot be checked without an account). The container runs used a clean `env -i PATH HOME LANG=C`, no input, 25 second limit, as root. `kimi` prints a second line about the program no longer being maintained. `amp` prints a date and "3h ago" that change on every run. `tailscale` prints three more lines after the version. A mesh tool can need its own argument (`zerotier-cli -v`).

## Slow starters

`hermes` (both machines) and `gemini` (build VM) did not answer in the 5 second limit on the first run (exit 124, empty output). One more run each with a 25 second limit, same environment: `hermes` exit 0 in 2.8 s (desktop 2.9 s), `gemini` exit 0 in 3.8 s. The saved `hermes.txt` and `gemini.txt` are from that second run. A 3 second limit would call both broken on a cold start.

## Output shapes that matter for the catalog

- Several programs print only a version or a version plus a build line: `amp`, `auggie`, `cline`, `cn`, `qwen`, `kilo`, `gt`, `zerotier-cli`. `aider` ("aider 0.86.2"), `llm` ("llm, version 0.37.3"), `vibe` ("vibe 3.1.2"), `openclaw` ("OpenClaw 2026.9.2 (...)") and `kimi` name themselves.
- No program name in the output, only a version: `agy` (1.5.9), `gemini` (0.64.0), `pi` (1.3.0), `cursor-agent` (2026.11.13-eacade1). Identity words for these cannot come from the output.
- `copilot` prints `GitHub Copilot CLI 1.0.98.` (trailing dot) and a second line.
- `hermes` prints several lines; the version `v0.21.6` comes first, later lines hold other dotted numbers (Python, SDK).
- `claude` prints `2.1.325 (Claude Code)`: the number comes before the name.
