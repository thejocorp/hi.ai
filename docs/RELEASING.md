# Releasing

1. `tools/release 0.1.1` sets the version in Cargo.toml, desktop/window/Cargo.toml and desktop/window/tauri.conf.json and commits it.
2. Push that commit, then tag it with a line about what changed. The app shows the tag's text in its update question.

   ```sh
   git tag -a v0.1.1 -m "The board keeps working after a dropped connection." && git push origin v0.1.1
   ```

3. The [packages workflow](../.github/workflows/packages.yml) builds the app for Linux, Windows and macOS, signs the update files, checks every signature and makes a test release in [hi.ai-releases](https://github.com/thejocorp/hi.ai-releases). It then installs that release with the lines from the README on Linux (deb package and server alone), Windows and macOS, starts the server and asks it for a page. Only when all of that passed does it copy the install scripts, SECURITY.md and the Install part of the README to hi.ai-releases and make the release the newest one. Running apps check every six hours and at each start, so they offer it within six hours.

A step that fails leaves a test release that no app and no install line sees. Delete it and its tag in both repositories, fix the cause and tag again.

The code repository may be private; people install from the public hi.ai-releases, which holds only what they download. A private repository pays for build minutes ($12 a month free, a Mac minute costs ten Linux minutes, about $1.30 per release), so the packages workflow runs only for a tag and when started by hand under Actions. Start it by hand before a tag when the window or the bundles changed.

## The update key, once

An app installs an update only when it is signed with the key whose public half the app carries. Make the key once, on your own computer:

```sh
npx @tauri-apps/cli@2 signer generate -w hi-ai-updater.key
```

Then on GitHub, under Settings, Secrets and variables, Actions:

| Kind | Name | Value |
| --- | --- | --- |
| Secret | `TAURI_SIGNING_PRIVATE_KEY` | the content of `hi-ai-updater.key` |
| Secret | `TAURI_SIGNING_PRIVATE_KEY_PASSWORD` | its password |
| Variable | `UPDATER_PUBKEY` | the content of `hi-ai-updater.key.pub` |
| Secret | `RELEASES_TOKEN` | a [fine-grained token](https://github.com/settings/personal-access-tokens/new?name=hi.ai+releases&description=Publishes+hi.ai+releases&target_name=thejocorp&expires_in=none&contents=write) for hi.ai-releases only, with Contents read and write |

Keep the key and its password in a password manager, outside the repository. Without them no installed app can update again, and a new key means everyone installs the next release by hand.
