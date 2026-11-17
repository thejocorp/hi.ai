# OS fixtures

One folder per system or environment. The OS detection tests (S103) and the install script tests read the same folders.

Each case folder holds:

- `root/`: the system's files at their real paths, byte for byte. `root/etc/os-release` first; `root/usr/lib/os-release` only when it differs from `/etc/os-release` or the first is missing. Older files (`lsb-release`, `redhat-release`, `debian_version`, `alpine-release`, `gentoo-release`, `slackware-version`) when present. Environment cases also keep the marker files (`.dockerenv`, `run/.containerenv`, `proc/version`, `proc/1/cgroup`, `sys/class/dmi/id/sys_vendor`, `sys/class/dmi/id/product_name`).
- `commands/`: recorded command outputs, one file per command (`uname-s.txt`, `uname-r.txt`, `uname-m.txt`, `systemd-detect-virt.txt`; macOS `sw_vers.txt`, `sysctl-hw.optional.arm64.txt`, `sysctl-sysctl.proc_translated.txt`; Windows `reg-currentversion.txt` and `processor-architecture.txt`; BSD `freebsd-version.txt`).
- Package manager presence: an empty executable at each path where `command -v` printed a package manager in the case's image (`apt-get`, `dnf`, `yum`, `pacman`, `zypper`, `apk`, `emerge`, `xbps-install`, `nix`, `eopkg`, `slackpkg`, `brew`, `winget`, `flatpak`). A detection run under a fixture root looks for these in `/usr/local/sbin /usr/local/bin /usr/sbin /usr/bin /sbin /bin /opt/homebrew/bin /run/current-system/sw/bin` below the root. A command counts only when its file is there.
- `expect.json`: the pretty name, family chain, family, `package_manager` (the command for the family when its file is there; `dnf` else `yum` on rhel; null on immutable systems except `nix` on nixos; `brew` on macOS and `winget` on Windows when present), `package_managers` (every command found, in the order above), immutable flag and environment the detection must report.
- `SOURCE.md`: where the files came from and one label: `captured` (run on a real system), `collected` (copied from a public collection of real files, with its licence) or `documented` (built from the vendor's documented format, with its URL). Documented cases are replaced by captures from the release runners.

Folder names are the case names. A case whose files are not real is not here.
