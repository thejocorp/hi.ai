# Releasing

Releases are built and published in the public [hi.ai-releases](https://github.com/thejocorp/hi.ai-releases) repository, so this code repository can stay private. It holds only what `tools/publish-releases-repo` puts there from this repository: the [packages workflow](../.github/workflows/packages.yml), the update check workflow, the issue forms, SECURITY.md, and [tools/releases-readme.md](../tools/releases-readme.md) as its README together with the pictures that README shows (docs/hero.svg, docs/how.svg and the docs/screens files it names). Run that tool after changing one of them.

1. `tools/release 0.1.1` sets the version in Cargo.toml, desktop/window/Cargo.toml and desktop/window/tauri.conf.json and commits it.
2. Push that commit to thejocorp/hi.ai on GitHub, tag it there with a line about what changed, and start the release. The app shows the tag's text in its update question.

   ```sh
   git tag -a v0.1.1 -m "The board keeps working after a dropped connection." && git push origin v0.1.1
   gh workflow run packages -R thejocorp/hi.ai-releases -f tag=v0.1.1
   ```

3. The packages workflow builds the app for Linux, Windows and macOS, signs the update files, checks every signature and makes a test release on the [releases page](https://github.com/thejocorp/hi.ai-releases/releases) with the install scripts of that tag. It then installs that release with the lines from the README on Linux (deb package and server alone), Windows and macOS, starts the server and asks it for a page. It also installs the last release on each of them and lets it update itself to this one (`tools/update-test`). Only when all of that passed does it make the release the newest one, which the install lines download and running apps update to. Running apps look at each start and every hour, so they offer it within the hour: in a question and as "update to" in the status line.

Signed list check: in the packages run, open the `Signed list` step of the `bundles` jobs for `windows-latest` and `macos-latest`; its line starts with `signed list:`.

A step that fails leaves a test release that no app and no install line sees. Delete it and its tag (`gh release delete v0.1.1 -R thejocorp/hi.ai-releases --cleanup-tag -y`), fix the cause and start it again.

A Mac job that ends with "The job was not acquired by Runner" found no free GitHub Mac in time; nothing is wrong with the release. Run the failed jobs again (`gh run rerun <run id> -R thejocorp/hi.ai-releases --failed`); the finished jobs and the test release stay.

Started without a tag (`gh workflow run packages -R thejocorp/hi.ai-releases`) the workflow builds main without a release, so a broken bundle shows before a tag. After a change to the updater, run the update check before a release: `gh workflow run update-check -R thejocorp/hi.ai-releases` builds main twice on Linux, Windows and macOS, as 0.0.1 and 0.0.2 with a throwaway key, and lets an installed 0.0.1 update itself to 0.0.2. The Mac app is signed ad hoc, without an Apple account, which Apple silicon needs to open it at all.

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
