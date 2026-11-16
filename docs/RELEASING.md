# Releasing

Releases are built and published in the public [hi.ai-releases](https://github.com/thejocorp/hi.ai-releases) repository, so this code repository can stay private. It holds only what `tools/publish-releases-repo` puts there from this repository: the [packages workflow](../.github/workflows/packages.yml), SECURITY.md and the top and Install part of the README. Run that tool after changing one of them.

1. `tools/release 0.1.1` sets the version in Cargo.toml, desktop/window/Cargo.toml and desktop/window/tauri.conf.json and commits it.
2. Push that commit to thejocorp/hi.ai on GitHub, tag it there with a line about what changed, and start the release. The app shows the tag's text in its update question.

   ```sh
   git tag -a v0.1.1 -m "The board keeps working after a dropped connection." && git push origin v0.1.1
   gh workflow run packages -R thejocorp/hi.ai-releases -f tag=v0.1.1
   ```

3. The packages workflow builds the app for Linux, Windows and macOS, signs the update files, checks every signature and makes a test release on the [releases page](https://github.com/thejocorp/hi.ai-releases/releases) with the install scripts of that tag. It then installs that release with the lines from the README on Linux (deb package and server alone), Windows and macOS, starts the server and asks it for a page. Only when all of that passed does it make the release the newest one, which the install lines download and running apps update to. Running apps check every six hours and at each start, so they offer it within six hours.

A step that fails leaves a test release that no app and no install line sees. Delete it and its tag (`gh release delete v0.1.1 -R thejocorp/hi.ai-releases --cleanup-tag -y`), fix the cause and start it again.

Started without a tag (`gh workflow run packages -R thejocorp/hi.ai-releases`) the workflow builds main without a release, so a broken bundle shows before a tag. The Mac app is signed ad hoc, without an Apple account, which Apple silicon needs to open it at all.

## The update key, once

An app installs an update only when it is signed with the key whose public half the app carries. Make the key once, on your own computer:

```sh
npx @tauri-apps/cli@2 signer generate -w hi-ai-updater.key
```

Then on GitHub, in hi.ai-releases under Settings, Secrets and variables, Actions:

| Kind | Name | Value |
| --- | --- | --- |
| Secret | `CODE_KEY` | the private half of a read-only deploy key of thejocorp/hi.ai (`ssh-keygen -t ed25519`, the public half under Settings, Deploy keys there), so the workflow can read the code |
| Secret | `TAURI_SIGNING_PRIVATE_KEY` | the content of `hi-ai-updater.key` |
| Secret | `TAURI_SIGNING_PRIVATE_KEY_PASSWORD` | its password |
| Variable | `UPDATER_PUBKEY` | the content of `hi-ai-updater.key.pub` |

Keep the key and its password in a password manager, outside the repository. Without them no installed app can update again, and a new key means everyone installs the next release by hand.
