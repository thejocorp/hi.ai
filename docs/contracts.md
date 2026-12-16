# v0.1.3 contracts

What the backend serves and the pages read for the Setup rework. The Rust types are the contract; this page points at
them. Every shape has a fixture, and a test reads the fixture into the type and back unchanged
(`fixture::round_trip`), so a shape cannot change without its fixture and this page changing with it.

## Who owns what

| Files | Owner |
| --- | --- |
| `src/main.rs`, `src/setup.rs` and the engine modules (`platform`, `hardware`, `verify`, `keys`, `offers`, `steps`, `local`, `voice`, `phone`) | backend |
| `web/` | frontend |
| this page, `src/fixture.rs`, the shape types and `tests/fixtures/contracts/` | architect: a shape changes in one commit with its type, its fixture and this page |
| `tests/fixtures/os/<case>/`, `tests/fixtures/hardware/<profile>.json` | data |

A helper that needs a shape changed asks for it; it does not fork the type.

## Shapes

| Route | Type | Fixture |
| --- | --- | --- |
| `GET /platform.json` | `platform::Platform` | `tests/fixtures/contracts/platform.json` |
| `GET /hardware.json` | `hardware::Hardware` | `contracts/hardware.json`, every `hardware/<profile>.json` |
| `GET /agents/verify.json` | `verify::Verified` | `contracts/agents/verify.json` |
| `GET /keys.json` | `keys::Places` | `contracts/keys.json` |
| `GET /setup/offers.json` | `offers::Offers` | `contracts/setup/offers.json` |
| `GET /setup/flow.json` | `steps::Flow` | `contracts/setup/flow.json` |
| `POST /setup/key-test` | `keytest::Tested` | `contracts/setup/key-test.json` |
| `GET /updates.json` | `updates::Updates` | `contracts/updates.json` |
| the window's `hiaiUpdateProgress(...)` call into the page | `updates::Progress` | `tests/fixtures/window/update-progress.json` (one per phase) |

Rules for all of them:

- Every field is always present; unknown is `null`, never a missing key. The one exception is the catalog sections in
  `Offers`: a catalog may lack any of them, so old and new catalogs load in every build.
- Times measured on this computer are RFC 3339 in UTC (`2026-11-17T09:00:00Z`). Catalog dates are `YYYY-MM-DD`.
- Paths under the home folder start with `~`. Sizes are GB of 10^9 bytes, as the catalog's `size_gb`.
- Errors are `{"error": "<plain words>"}` with a 4xx or 5xx status, as everywhere in hi.ai.
- No shape holds a key. Pages see where a key is (`keys::Place`), never the key.

### Token vocabularies

Lower case. snake_case everywhere except `environment`, which uses the OS fixtures' names.

- `Platform.os`: `linux`, `macos`, `windows`, `bsd`, `other`
- `Platform.family`: `debian`, `rhel`, `arch`, `suse`, `alpine`, `gentoo`, `nixos`, `void`, `slackware`, `solus`, or `null`
- `Platform.family_chain`: the system's own `ID` first, then its `ID_LIKE` chain; off Linux it is `[os]` (`macos`,
  `windows`, `freebsd`) and `family` is `null`
- `Platform.environment`: `bare-metal`, `vm`, `container`, `wsl1`, `wsl2`
- `Platform.package_manager` and `package_managers`: the command a person types: `apt-get`, `dnf`, `yum`, `pacman`,
  `zypper`, `apk`, `emerge`, `xbps-install`, `nix`, `eopkg`, `slackpkg`, `brew`, `winget`, `flatpak`
- `Platform.session`: `x11`, `wayland`, `native` (macOS, Windows), `none`
- `Platform.package`: `deb`, `appimage`, `server`, `dmg`, `setup_exe`, or `null` where hi.ai has no package (the BSDs,
  Arm Linux, an Intel Mac); `platform::package()` is install.sh's rule, and install.sh stops with a plain message
  where it is `null`
- `Gpu.vendor`: `nvidia`, `amd`, `intel`, `apple`, `other`; `Gpu.paths`: `cuda`, `rocm`, `vulkan`, `sycl`, `metal`
- `Cpu.features`: `avx2`, `avx512`, `avx_vnni`, `amx`, `neon`, `sve`
- `Fit.badge`: `recommended` (15 tokens/s or more), `runs_slowly` (3 or more), `insufficient`; `Verdict.pick`: `local`
  when some fit is recommended, else `cloud`; `Verdict.best`: the recommended model with the best catalog `rank` (one
  without a rank after the ranked, then the larger `size_gb`, then the faster), else the fastest that runs slowly, else
  `null`, with `Verdict.tokens_s` its estimate
- `Program.state`: `installed`, `broken`, `missing`
- `Place.place`: `keyring`, `file`
- `Offers`: `state` `listed` or `withdrawn`; `kind` `renewing` or `credit`; `includes` `agent`, `key`, `both`; `how`
  `runs_own_cli`, `plan_sign_in`, `plan_key`; `provider_terms` `allowed`, `not_allowed`, `not_stated`; data terms
  `says` `may_train`, `no_training`, `unknown`; `endpoints` `openai`, `anthropic`; jobs `idea`, `enhance`, `judge`,
  `brain`, `board`
- `Updates.state`: `not_checked`, `current`, `waiting`, `failed`; `Updates.install`: `window`, `command`, `none`;
  `Progress.phase`: `checking`, `offer`, `downloading`, `installing`, `restarting`, `newest`, `restart`, `done`, `failed`
- `Step`: `computer`, `models`, `brain`, `harness`, `helper`, `voice`, `git`, `phone`, `updates`; `State`: `todo`,
  `done`, `skipped`, `blocked`

### Keys

`GET /keys.json` lists the place of every kept key, read from the stored `at` strings (`keyring:<name>` or a file
path) without reading a key. A form that takes a key sends `keys::KeyIn` fields inside its own body: `key` (empty
keeps the key it has) and `file_ok`. With no keyring and no yes yet, the answer is 200 `keys::Ask`
(`{"ask": "<why> Keep the key in a file only you can read instead?", "no_keyring": true}`) and nothing was saved; on
Yes the page sends the same form again with `file_ok: true`. On success the form's answer carries `key_note`, the
`Place.note` text. Today's model server and voice forms already answer this way, so the shared type changes no page.

### Catalog sections

`Offers` is the part of the signed catalog beyond local models: `free` (S106), `plans` with their harness rows (S107,
ranked by S109), `harnesses` with endpoints, `tools` (the programs S116 checks that are not agents: git, gh, the mesh
tools S113 probes, later voice engines), `voice_cloud` (S111), `community` links (S114) and `stale_after_days`.
Harnesses and tools carry the same `Recognise` fields: `identity` (words the version output holds, any one, case
ignored), `version_args` and `version_after` (the version is the first dotted number after that text; `null`: the first
dotted number at all). `Offers::recognise(bin)` is the one lookup by program name. The real entries in
`data/catalog.json` come from version outputs captured on real installs (`tests/fixtures/verify/outputs/<bin>.txt`,
one file per entry, a test reads each with its entry); a program without a captured output has no entry yet, and a
harness's `endpoints` is `null` until its docs are checked (an empty list would claim it is tied to its maker). A
fetched catalog that lacks a top-level section the built-in one has is not used, so a newer list can never take the
programs' entries away. Each fact group (limits, credit, price, data terms, a plan's harness row) has its
own `source_url` and `checked`, because they sit on different pages and are checked on different days. A withdrawn
free entry stays in the catalog and shows "no longer free, last checked <checked>". A `not_allowed` harness row stays
and the page says so. The old `cloud.subscriptions` and `cloud.pay_as_you_go` stay for older builds; v0.1.3 pages read
`plans`. Fixtures use made-up names (`provider-a`, `model-a`) and `.example` addresses only; a test enforces it.

The built-in catalog has every section. `free`, `plans` and `voice_cloud` stay empty until the provider research brings
facts with an official source and a check day. `community` holds the two issue forms of the public releases repo
(`tools/issue-forms/bug.yml` and `outdated.yml`, published by `tools/publish-releases-repo` as
`.github/ISSUE_TEMPLATE/`); `donate` is the one Liberapay page; `share_url` is `null`, and the page hides each of the two
while it is null. "Report outdated" opens `outdated_url` with four query fields added by their form ids,
`provider` and `model` (the entry's catalog ids), `version` (this build) and `catalog` (the catalog's checked day),
percent-encoded, and nothing else: no key, path or personal data.

A fetched catalog is used only when its offer sections parse as `Offers` and pass the allow-list in `src/local.rs`:
every `url` or `*_url` is https with a host and no spaces, quotes or angle brackets; every `checked` is YYYY-MM-DD;
text has no control characters; ids, bins and free model ids are plain words; `version_args` are words or flags (no
`--x=y`, no path); a plan's `sign_in` is its `agent` followed by at most three words, flags or slash commands; a voice
`path` starts with `/` and has no `..`.

Each local model entry (`local_chat`, `local_code`, `brain_embed`) has a `quantisation` spelled as in its file name
(`UD-Q4_K_XL`, `Q4_K_M`, `q8_0`); a test holds the file name to end with `-<quantisation>.gguf`, and each `Fit` carries
its entry's. One entry per model, so one quantisation per model until the catalog lists a second file.

## Routes

New in v0.1.3. All are served by the backend behind `page_gate` in `main.rs`: a GET may come without an Origin but not from another page, a POST must name the hi.ai page.

| Method and path | Request | Answer | Step |
| --- | --- | --- | --- |
| `GET /platform.json` | | `Platform` | computer; `hi-ai doctor --json` prints the same |
| `GET /hardware.json` | | `Hardware`, from the cache; measured again when the memory, the threads or the cards changed; the free disk space is read for every answer | computer, models, voice |
| `POST /hardware/refresh` | `{}` | `Hardware`, measured again | computer |
| `GET /agents/verify.json` | optional `?bins=a,b`; without it every catalog agent and `git` | `Verified`, from the cache | harness, voice, git, the checks list |
| `POST /agents/verify` | `{"bins": ["a"]}` | `Verified`, run again for those | after an install in the terminal drawer |
| `GET /keys.json` | | `Places` | models, voice, git |
| `GET /setup/offers.json` | | `Offers`, from the current catalog | models, harness, voice, updates |
| `GET /setup/flow.json` | | `Flow` | the step list on every step |
| `POST /setup/skip` | `{"step": "<token>", "skip": true}` | `Flow`; 400 for `computer` or an unknown token | any step but computer |
| `GET /phone/link.json` | | `{"link": "..."}` | phone: fetched only on Show, so the link is never on screen unasked |
| `POST /setup/key-test` | `{name, base, model, key, account_id, file_ok, headers}` (`headers`: optional, one `Name: value` per line, at most 8; kept like a key as `<name>-headers` and named in the agent's command by `--headers-in`; 400 names the bad line number, never its text; `key` may be empty for a server on this computer; `account_id` only where the address holds `ACCOUNT_ID`) | `Tested`: first `GET <base>/models` (a 401, 403, 402, 429 or no answer there already names the cause and stops; any other status goes on), then one small chat call, each with a 30 second limit. On an answer the key is kept through the key store and the model is added as an agent (as `POST /setup/model-server`), and `added` and `key_note` are set. On a failure nothing is saved: `cause` is `key` (401, 403), `quota` (402, 429), `address` (404, a redirect, an answer that is no chat answer), `network` (no answer in time) or `other`, with `status`. Provider text is never returned. With no keyring and no yes yet the answer is the `Ask` of the keys section; 400 for a bad name, address or account id | models: Free view and the own-key form |
| `GET /updates.json` | | `Updates`, from the last check | updates; the status line |
| `POST /updates/check` | `{}` | `Updates`, checked now | updates: Check now |

The two verify routes start only programs hi.ai already knows (the catalog, the app's agent table, the checks list,
and the commands saved for the person's own agents); any other name in `bins` is answered 400 with the names listed
and nothing is started. At most four programs are started at the same moment, each with a 10 second limit, so a first
answer can take a while: a page shows "Checking" until it arrives, and `GET /setup/flow.json` never waits for it (a
program not checked yet counts as not ready).

Reused as they are, by step:

| Step | Routes |
| --- | --- |
| whole page | `GET /setup`, `GET /setup.json` (smaller, see removals), `GET /first.json`, `POST /setup/first-answer` |
| models | `GET /setup/connections.json`, `POST /setup/connection`, `GET /setup/local.json`, `POST /setup/model-server`, `POST /setup/key-to-keyring`, `POST /setup/small-model`, `GET /setup/small-model.json`, `POST /setup/small-model/term`, `POST /setup/local/code/begin`, `GET /setup/local/code.json`, `GET /setup/local-picks.json`, `POST /setup/local/ensure`, `GET /setup/cloud.json`, `GET /agents/models.json`, `GET /catalog.json` |
| brain | `GET /brain/options.json`, `POST /brain/choose`, `GET /brain/viking.json`, `POST /brain/viking/install`, `/uninstall`, `/writer`, `GET /brain/connect.json`, `POST /brain/connect`, `POST /setup/local/embed/begin`, `GET /setup/local/embed.json` |
| harness | `POST /setup/install/{id}`, `POST /setup/signin/{id}`, `GET /setup/signin.json` (moved here from the removed Sign-in section), `POST /setup/connection` with `{name}` to add an agent, `GET /agents.json`, `POST /agents/change` |
| helper | `GET /enhance.json`, `POST /enhance.json` |
| voice | `GET /voice.json`, `GET /voice/options.json`, `POST /voice/choose`, `GET /voice/setup.json` |
| git | `GET /setup/git.json` (`user_name` and `user_email` are the values git reads now, the open project's when it sets them, else the global ones; null when unset; the page shows them and fills the identity form), `POST /setup/git-host`, `POST /setup/git-identity` with `{name, email}` (sets git's global user.name and user.email; answers `{user_name, user_email}`; 400 with the cause in words), `POST /setup/forge-test` with `{kind, address, token, file_ok}` (kind `github`, `forgejo`, `gitea` or `gitlab`; address https or http to this computer, empty only for github.com; one real call to the forge's user endpoint with no redirect; answers `Tested` = `{ok, cause: token, quota, address, network or other, status, account, scopes, key_note}`; only a working token is kept, in the key store, and neither answer nor log holds it; `{ask, no_keyring}` when there is no keyring and no yes yet, as the other key forms). `scopes` is null when the forge reports none (Forgejo, Gitea, a GitHub fine grained token). Fixture: `setup/forge-test.json`. |
| phone | `GET /setup/mesh.json` (`{"mesh": null}` or `{name, connected, device}`; the tool that answers first, the address stays off the page; Tailscale and ZeroTier are asked by their own status command, any other private network is found by its 100.64.0.0/10 address), `GET /phone.json` (no `link`; `notice` = `{set, host}`, the host only), `GET /phone/link.json` (asked when the pairing card opens), `POST /phone/on`, `POST /phone/off`, `GET /phone/qr.svg`, `POST /phone/notice` with `{address}` (empty clears it; answers `{set, host}`; https, or http only to this computer or a private network address), `POST /phone/notice/test` (guarded; sends the text "This is a test notice from hi.ai" to the saved address now; answers `{sent: true}`, or an error: 400 when no address is saved, 502 when the address did not accept it) |
| updates | the window's `/app-update` link (below) |

Removed (S115, S117), each with its function moved first:

- `POST /setup/system`, `setup::set_system`, the saved `system.json` and the chosen family: the platform report
  replaces them.
- `setup.json` fields `system`, `system_id`, `detected`, `chosen` (platform report), `signin` (harness step), `starter`
  and `first` (with the First run card).
- `POST /setup/starter` (`write_starter_route`): the harness step adds agents through `POST /setup/connection`;
  `STARTERS` and `add_agent` stay.
- `link` in `GET /phone.json`, now `GET /phone/link.json`.
- Page parts: the "Your system" buttons, the Sign-in section, the "This computer" section, connection rows that read
  "not set", "Agents on this computer that hi.ai does not use yet", the terminal agents list, the agents.json overview
  and Extras.

### Updates

The server learns and tells; the window installs.

- The server reads the release list (latest.json on the public releases repo; a test address comes in by an
  environment variable, as the catalog's does) at start, every hour and on `POST /updates/check`. A `--dry` start does
  not check. `hi-ai update` uses the same check. `Updates.fact()` is the Setup flow's `Facts.update`.
- `install` says how this install updates: `window` (the app's signed updater), `command` (the server alone: the
  panel shows `hi-ai update` to type), `none` (a build hi.ai cannot update).
- A page knows it is inside the window by `window.hiaiStart`, which only the window sets. Only there, and only with
  `install: "window"`, does it show Update now. A browser or a phone shows this version and, when a newer one is known,
  plain text only: "Version X is out." With `install: "command"` it adds the line to type on that computer
  (`hi-ai update`); with `install: "window"` it says to update in the hi.ai window on that computer. No control.
- Update now follows the link `/app-update`, which the window already intercepts. The window checks again (a newer
  release may be out, or none for this install), installs with its signed updater and calls
  `hiaiUpdateProgress(<Progress>)` in the page for every phase, `checking` first, so every click gets a visible
  answer. The window's own timed check and its native question go; the status line's "update to" reads
  `/updates.json`.
- The server's check is information only: what installs is what the window's updater verifies against the release
  key, so a forged list can at most show a wrong version number.

## The Setup flow

`steps::flow(&Facts, &Stored) -> Flow` is a pure function; the backend fills `Facts` from the engines for each answer.
The only file the flow keeps is `config_dir()/setup-steps.json`, `{"skipped": ["voice"]}`, written whole and renamed
into place. A missing or broken file means no skips. A step token this build does not know is kept. Every other choice
lives with its engine.

| Step | Done when | Blocked when | Todo reasons |
| --- | --- | --- | --- |
| computer | the platform report and the hardware profile both answered | never | `not_chosen`; cannot be skipped |
| models | the idea job has a model that resolves | never | `not_chosen` |
| brain | brain.json's choice is ready (notes at once, meaning when OpenViking answers) | never | `not_chosen`, `not_ready` |
| harness | an agent in agents.json is `installed` by S116 | never | `not_chosen` |
| helper | a helper is chosen and ready (off counts) | no model ready and no helper chosen: `needs_model`, `needs: "models"` | `not_chosen`, `not_ready` |
| voice | voice.json's choice is ready (off counts) | never | `not_chosen`, `not_ready` |
| git | git is installed and user.name and user.email are set | git is not installed: `no_git` | `not_chosen` |
| phone | a phone is paired | no mesh network: `no_mesh` | `not_chosen` |
| updates | `Updates.fact()`: the last check found this version current | never | `not_chosen` (no check yet), `update_waiting` (detail: the version), `check_failed` (detail: the error) |

Order of precedence: done, then skipped, then blocked, then todo. A step that becomes done stays done even if it was
skipped. `current` is the first todo step, else the first blocked one, else `null`; `done` counts done steps only. The
tests in `src/steps.rs` walk every transition above, and the flow fixture is a state the function really returns.

## Fixture mode

```
HI_AI_FIXTURES=tests/fixtures/contracts HI_AI_ADDR=127.0.0.1:<port> HOME=<empty temp folder> hi-ai serve --dry
```

With `--dry` and `HI_AI_FIXTURES` naming a folder, every `GET` of a path ending in `.json` is answered from the file
at the same path under the folder, with the header `x-hi-ai-fixture: 1`. A path without a file is a 404 `{"error":
"Fixture mode: no file for <path>."}`, never the real answer, so a picture never shows this computer. Every other
method is a 403 and nothing is saved. Pages, scripts and pictures pass through. A folder that does not exist stops
the start. The server prints one line on stderr when fixture mode is on.

A normal start never serves fixtures: only `--dry` reads the variable, and no shipped start (the window, the tray,
install.sh, the desktop files) passes `--dry`. `fixture::tests::only_a_dry_start_reads_the_variable` proves it.

Pictures for a computer we do not own:

1. Copy `tests/fixtures/contracts/` to a case folder under the picture job's own scratch folder.
2. Copy `tests/fixtures/hardware/<profile>.json` over `<case>/hardware.json`, and write `<case>/platform.json` for that
   system (the matching `tests/fixtures/os/<case>/expect.json` gives the names).
3. Start fixture mode on that folder and take the pictures.

The pages also read routes that have no contract fixture yet (`voice/options.json`, `brain/options.json`,
`setup/git.json`, `phone.json`, `first.json`, the header's calls). Until they have one, that part shows its error
state. The frontend adds them to `tests/fixtures/contracts/` from a dry start with an empty temp HOME, and checks
each file for anything from the machine (paths, names, found programs) before it commits them.
