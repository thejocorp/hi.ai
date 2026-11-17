#!/bin/sh
# Installs hi.ai from the newest release on GitHub. Paste this into a terminal:
#   curl -fsSL https://github.com/thejocorp/hi.ai-releases/releases/latest/download/install.sh | sh
# Debian, Ubuntu and their relatives get the deb package (sudo asks for your password once, from the terminal), other Linux
# desktops and immutable systems the AppImage in ~/.local/bin, a Linux without a desktop the server alone, a Mac the app in Applications.
# The line either ends with "hi.ai vX.Y.Z is installed and verified." or says which step stopped and what to run next.
#
# Settings (environment):
#   HIAI_VERSION=v0.1.1  installs that release instead of the newest, also an older one. Run the line again to reinstall.
#   HIAI_FROM=<folder URL>  downloads every file, SHA256SUMS included, from that folder instead of GitHub. It needs HIAI_VERSION too.
#     It is a test and offline hook: the folder is fully trusted (its own SHA256SUMS decides, http:// works), and the script says so.
#   HIAI_ROOT=<folder>  reads the system's files (etc/os-release and so on) and the files the deb package installs below that
#     folder instead of / (tests), and the script says so.
# Option: --detect prints what this system is (pretty_name, family_chain, family, package_manager, immutable, environment) and stops.
#   An empty value, such as package_manager=, means none (no known manager is there, or the system is immutable).
#
# Integrity: the release carries SHA256SUMS and every download is checked against it. Only v0.1.0, v0.1.1 and v0.1.2, made
# before it existed, install without it (a 404, with a warning); for any other release a missing, unreadable or empty SHA256SUMS,
# or a file it does not list, stops the install.
#
# Package managers: apt-get installs the deb. Every other desktop takes the AppImage, which needs a few base libraries
# (X11, Mesa, fontconfig and so on); when ldd names any that are missing, dnf, yum, zypper or pacman installs them
# (pacman -S --needed, never -Sy: refreshing the lists without upgrading breaks Arch). An immutable system, an unknown family
# or a missing manager gets no package call: the missing libraries are named and the line stops with the command to run by hand.
# Plain POSIX sh (dash, busybox ash). The whole script sits in one brace group: sh has read all of it before the first
# command runs, so a cut download runs nothing, and nothing a command reads from stdin can eat the script.

{
main() {
  set -eu
  # no globbing: an unquoted word list (family words, library names) must stay words
  set -f
  # every child, and the shell itself once the last line is read, gets an empty stdin: a program that reads it cannot eat the script
  exec < /dev/null

  releases=https://github.com/thejocorp/hi.ai-releases/releases
  root=${HIAI_ROOT:-}
  bin=
  step="starting"
  recover=
  libpath=
  tmp=
  note=

  finish() {
    code=$1
    if [ "$code" -ne 0 ]; then
      {
        echo
        echo "install.sh stopped at the step: $step (exit code $code)."
        [ -z "$tmp" ] || echo "The files it downloaded are kept in $tmp"
        if [ -n "$recover" ]; then echo "To finish by hand, run:"; echo "  $recover"; fi
        echo "Or run the install line again; it repairs a half done install."
      } >&2
    elif [ -n "$tmp" ]; then
      rm -rf "$tmp"
    fi
  }
  trap 'finish $?' EXIT
  trap 'exit 130' INT
  trap 'exit 143' TERM
  [ -n "${HOME:-}" ] || { echo "install.sh: HOME is not set, so there is no place to install for you. Set HOME to your home folder and run the install line again." >&2; return 1; }
  bin=$HOME/.local/bin

  # ---- what this system is (S103): same keys and words as the platform report ----
  read_key() { sed -n "s/^$2=//p" "$1" 2> /dev/null | tail -n 1 | sed "s/^[\"']//; s/[\"']\$//"; }
  lower() { printf '%s' "$1" | tr 'A-Z' 'a-z'; }
  detect_os() {
    pretty= id= like= variant= version=
    f=$root/etc/os-release
    [ -r "$f" ] || f=$root/usr/lib/os-release
    if [ -r "$f" ]; then
      pretty=$(read_key "$f" PRETTY_NAME)
      [ -n "$pretty" ] || pretty=$(read_key "$f" NAME)
      id=$(lower "$(read_key "$f" ID)")
      like=$(lower "$(read_key "$f" ID_LIKE)")
      variant=$(lower "$(read_key "$f" VARIANT_ID)")
      version=$(read_key "$f" VERSION_ID)
    elif [ -r "$root/etc/lsb-release" ]; then
      id=$(lower "$(read_key "$root/etc/lsb-release" DISTRIB_ID)")
      pretty=$(read_key "$root/etc/lsb-release" DISTRIB_DESCRIPTION)
    elif [ -r "$root/etc/redhat-release" ]; then
      pretty=$(head -n 1 "$root/etc/redhat-release")
      case $(lower "$pretty") in
        fedora*) id=fedora ;;
        centos*) id=centos ;;
        rocky*) id=rocky ;;
        almalinux*) id=almalinux ;;
        *) id=rhel ;;
      esac
    elif [ -r "$root/etc/debian_version" ]; then id=debian pretty="Debian $(head -n 1 "$root/etc/debian_version")"
    elif [ -r "$root/etc/alpine-release" ]; then id=alpine pretty="Alpine Linux $(head -n 1 "$root/etc/alpine-release")"
    elif [ -r "$root/etc/gentoo-release" ]; then id=gentoo pretty=$(head -n 1 "$root/etc/gentoo-release")
    elif [ -r "$root/etc/slackware-version" ]; then id=slackware pretty=$(head -n 1 "$root/etc/slackware-version")
    fi
    [ -n "$pretty" ] || pretty=${id:-unknown}
    chain=$(echo $id $like)
    family=
    for word in $chain; do
      case $word in
        debian | ubuntu | kali | linuxmint | mint | pop | raspbian | parrot | mx | elementary | zorin | deepin) family=debian ;;
        fedora | rhel | centos | rocky | almalinux | ol | amzn | nobara) family=rhel ;;
        arch | manjaro | endeavouros | cachyos | garuda) family=arch ;;
        suse | opensuse* | sles | sled) family=suse ;;
        alpine | gentoo | nixos | void | slackware | solus) family=$word ;;
      esac
      [ -z "$family" ] || break
    done
    # immutable: a read-only base (ostree, NixOS, MicroOS and so on); SteamOS only when its chain says arch (SteamOS 2 was debian)
    immutable=false
    case "$id $variant" in
      *nixos* | *vanilla* | *microos* | *silverblue* | *kinoite* | *sericea* | *onyx* | *coreos*) immutable=true ;;
      *steamos*) [ "$family" != arch ] || immutable=true ;;
    esac
    [ ! -e "$root/run/ostree-booted" ] || immutable=true
    # a manager counts when its command is there: found by command -v, or under HIAI_ROOT an executable file in the usual folders
    have() {
      if [ -z "$root" ]; then command -v "$1" > /dev/null 2>&1; return; fi
      for d in /usr/local/sbin /usr/local/bin /usr/sbin /usr/bin /sbin /bin /opt/homebrew/bin /run/current-system/sw/bin; do
        [ -x "$root$d/$1" ] && [ -f "$root$d/$1" ] && return 0
      done
      return 1
    }
    manager=
    case $family in
      debian) want=apt-get ;;
      rhel) want=dnf; have dnf || want=yum ;;
      arch) want=pacman ;;
      suse) want=zypper ;;
      alpine) want=apk ;;
      gentoo) want=emerge ;;
      void) want=xbps-install ;;
      slackware) want=slackpkg ;;
      solus) want=eopkg ;;
      nixos) want=nix ;;
      *) want= ;;
    esac
    if [ -n "$want" ] && have "$want"; then
      if [ "$immutable" = false ] || [ "$family" = nixos ]; then manager=$want; fi
    fi
    environment=bare-metal
    if [ -e "$root/.dockerenv" ] || [ -e "$root/run/.containerenv" ]; then environment=container
    # LXC, nspawn and pods leave no file marker: systemd's note, PID 1's container= variable, a runtime named in PID 1's cgroup
    elif [ -s "$root/run/systemd/container" ]; then environment=container
    elif [ -r "$root/proc/1/environ" ] && tr '\0' '\n' < "$root/proc/1/environ" | grep -q '^container=.'; then environment=container
    elif grep -qE 'docker|lxc|kubepods|containerd|libpod' "$root/proc/1/cgroup" 2> /dev/null; then environment=container
    # only on the real system: a test root cannot answer for the computer that runs the test
    elif [ -z "$root" ] && systemd-detect-virt -c -q 2> /dev/null; then environment=container
    elif grep -qi microsoft "$root/proc/version" 2> /dev/null; then
      if grep -qi 'wsl2\|microsoft-standard' "$root/proc/version" 2> /dev/null; then environment=wsl2; else environment=wsl1; fi
    elif grep -qw hypervisor "$root/proc/cpuinfo" 2> /dev/null; then environment=vm
    # no cpuinfo flag (a guest that hides it): the firmware's vendor and product name say what hosts it
    elif cat "$root/sys/class/dmi/id/sys_vendor" "$root/sys/class/dmi/id/product_name" 2> /dev/null | grep -qiE 'qemu|kvm|vmware|virtualbox|innotek|xen|bochs|parallels|hyper-v|virtual machine|amazon ec2|google compute|openstack'; then environment=vm
    fi
  }

  if [ "${1:-}" = --detect ]; then
    detect_os
    printf 'pretty_name=%s\nfamily_chain=%s\nfamily=%s\npackage_manager=%s\nimmutable=%s\nenvironment=%s\n' \
      "$pretty" "$chain" "$family" "$manager" "$immutable" "$environment"
    return 0
  fi

  # ---- helpers ----
  sha256_of() {
    if command -v sha256sum > /dev/null; then sha256sum "$1" < /dev/null | cut -d ' ' -f 1
    else shasum -a 256 "$1" < /dev/null | cut -d ' ' -f 1; fi
  }
  # listed_sum <file>: its checksum from SHA256SUMS, empty when not listed. Plain sh, no awk: a minimal system (the openSUSE image) has none
  listed_sum() {
    while read -r sum name; do
      if [ "$name" = "$1" ] || [ "$name" = "*$1" ]; then printf '%s' "$sum"; return 0; fi
    done < "$tmp/SHA256SUMS"
  }
  # a download that goes quiet for a minute stops with a message; without this curl waits for ever
  stall="--connect-timeout 30 --speed-limit 1 --speed-time 60"
  # get <file>: download into $tmp, then check it against SHA256SUMS
  get() {
    step="downloading $1"
    recover="curl -fL -o '$1' '$from/$1'"
    echo "downloading $1"
    curl -fL --progress-bar $stall -o "$tmp/$1" "$from/$1" < /dev/null || { echo "install.sh: could not download $from/$1" >&2; return 1; }
    if [ "$sums" = yes ]; then
      step="checking $1 against SHA256SUMS"
      want=$(listed_sum "$1")
      have=$(sha256_of "$tmp/$1")
      if [ -z "$want" ] || [ "$want" != "$have" ]; then
        echo "install.sh: the checksum of $1 does not match SHA256SUMS (wanted ${want:-none listed}, got $have). Nothing was installed." >&2
        return 1
      fi
    fi
  }
  on_path() {
    case ":$PATH:" in
      *":$bin:"*) ;;
      *) echo "$bin is not on your PATH yet. Add this line to ~/.profile, then log out and in:"
         echo '  export PATH="$HOME/.local/bin:$PATH"' ;;
    esac
  }
  # check_version <hi-ai program>: it answers the expected version
  check_version() {
    step="verifying that $1 answers $tag"
    recover="'$1' --version"
    got=$("$1" --version < /dev/null 2>&1) || { echo "install.sh: $1 --version failed: $got" >&2; return 1; }
    [ "$got" = "hi.ai ${tag#v}" ] || { echo "install.sh: $1 says '$got', expected 'hi.ai ${tag#v}'" >&2; return 1; }
  }
  # need_root: sets $sudo ("" as root, else sudo). sudo -n first, then the password from the terminal (stdin may be the script),
  # else it prints the command to run by hand ($recover, as the caller set it) and stops.
  need_root() {
    step="getting administrator rights"
    sudo=
    [ "$(id -u)" != 0 ] || return 0
    recover="sudo $recover"
    command -v sudo > /dev/null || { echo "install.sh: this needs administrator rights and sudo is not installed. Run the line as root, or run: $recover" >&2; return 1; }
    sudo=sudo
    if ! sudo -n true < /dev/null 2> /dev/null; then
      if ( : < /dev/tty ) 2> /dev/null; then
        echo "sudo needs your password to install the packages:"
        sudo -v < /dev/tty
      else
        echo "install.sh: sudo needs a password and there is no terminal to ask in. Run this in a terminal:" >&2
        echo "  $recover" >&2
        return 1
      fi
    fi
  }
  # add_libs: installs what $gone (ldd's "not found" lines) names, with the system's package manager. No row for the system,
  # an immutable system or no manager: no package call, it returns 1.
  add_libs() {
    cmd= sonames=
    if [ "$immutable" = false ] && [ -n "$manager" ] && command -v "$manager" > /dev/null; then
      sonames=$(echo "$gone" | sed -n 's/^[[:space:]]*\([^ ]*\) => not found.*/\1/p' | sort -u | tr '\n' ' ')
      caps=$(printf '%s()(64bit) ' $sonames)
      # one row per package manager; dnf, yum and zypper take the library name itself (a package name changes between releases)
      case $manager in
        dnf | yum) cmd="$manager install -y"; args=$caps ;;
        zypper) cmd="zypper --non-interactive install --no-recommends"; args=$caps ;;
        # no -y: pacman -Sy would refresh the lists without upgrading, a partial upgrade
        pacman) cmd="pacman -S --needed --noconfirm"; args="libx11 libxcb libdrm fontconfig freetype2 fribidi harfbuzz libglvnd mesa wayland alsa-lib" ;;
      esac
    fi
    [ -n "$cmd" ] && [ -n "$sonames" ] || return 1
    recover="$cmd $(printf "'%s' " $args)"
    need_root || return 1
    step="installing the libraries the window needs"
    echo "installing the system libraries the window needs: $sonames"
    pm=0
    $sudo $cmd $args < /dev/null || pm=$?
    [ "$pm" -ne 0 ] || return 0
    {
      if [ "$manager" = zypper ]; then
        # An unknown repository key makes the refresh skip that repository; importing keys is the person's decision, so
        # --gpg-auto-import-keys is not passed. Exit 106 means "installed, a repository was skipped": that is success.
        if [ "$pm" -eq 106 ]; then echo "zypper skipped a repository it could not refresh; the libraries are installed."; return 0; fi
        # any other failure: once more from the lists already on disk
        echo "zypper stopped; trying again without refreshing the repositories."
        pm=0
        $sudo zypper --non-interactive --no-refresh install --no-recommends $args < /dev/null || pm=$?
        if [ "$pm" -eq 0 ] || [ "$pm" -eq 106 ]; then return 0; fi
        echo "If zypper stopped on an unknown repository key, run  sudo zypper refresh  once, answer its question, then run the install line again." >&2
        return 1
      fi
      [ "$manager" != pacman ] || echo "If pacman could not find a package, its package lists are old: update the system first with  sudo pacman -Syu" >&2
      return 1
    }
  }
  # check_libs <program> [fix]: every library it links resolves (ldd where there is one, with $libpath in front for the AppImage's own);
  # with fix, a missing one is installed first. $libpath goes to ldd only: a package manager must not load the AppImage's libraries.
  check_libs() {
    step="verifying the libraries of $1"
    recover="install your system's WebKitGTK 4.1 and GTK 3 packages (${manager:-with your package manager}), then run the install line again"
    command -v ldd > /dev/null || return 0
    gone=$(LD_LIBRARY_PATH="${libpath:+$libpath:}${LD_LIBRARY_PATH:-}" ldd "$1" < /dev/null 2>&1 | grep 'not found' || true)
    [ -n "$gone" ] || return 0
    if [ "${2:-}" = fix ]; then
      rc=0
      add_libs || rc=$?
      if [ "$rc" -eq 0 ]; then
        step="verifying the libraries of $1"
        recover="install your system's WebKitGTK 4.1 and GTK 3 packages (${manager:-with your package manager}), then run the install line again"
        gone=$(LD_LIBRARY_PATH="${libpath:+$libpath:}${LD_LIBRARY_PATH:-}" ldd "$1" < /dev/null 2>&1 | grep 'not found' || true)
        [ -n "$gone" ] || return 0
      fi
    fi
    echo "install.sh: $1 is missing libraries:" >&2
    echo "$gone" >&2
    case $gone in
      *GLIBC*)
        echo "This system's C library is older than the AppImage needs; no package fixes that." >&2
        recover="use a newer release of your system, then run the install line again" ;;
    esac
    if [ "${rc:-0}" -ne 0 ]; then return "$rc"; fi
    return 1
  }

  # ---- what to install, decided before any download ----
  step="checking this system"
  os=$(uname -s)
  arch=$(uname -m)
  # a Terminal that runs under Rosetta says x86_64 on Apple silicon
  if [ "$os" = Darwin ] && [ "$(sysctl -n hw.optional.arm64 2> /dev/null)" = 1 ]; then arch=arm64; fi
  display=${DISPLAY:-}${WAYLAND_DISPLAY:-}
  case "$os-$arch" in
    Darwin-arm64) kind=dmg ;;
    Darwin-*)
      # shortcut: the release has an Apple silicon build only, add an x86_64 macOS job to packages.yml when an Intel Mac needs it
      echo "install.sh: hi.ai is built for Macs with Apple silicon (M1 and newer) only so far." >&2
      return 1 ;;
    Linux-x86_64)
      detect_os
      if [ "$family" = alpine ]; then
        # the window and the AppImage need glibc; the static server runs on musl
        kind=server
        note="This is Alpine Linux, which has no glibc, so only the server is installed (no window)."
      elif [ "$family" = nixos ]; then
        # an AppImage and a deb cannot run on NixOS (no /lib64 loader); the static server can
        kind=server
        note="This is NixOS, where the window cannot run, so only the server is installed (no window)."
      elif [ -z "$display" ]; then
        kind=server
        note="This terminal has no desktop session, so only the server is installed."
      elif [ "$manager" = apt-get ]; then kind=deb
      else kind=appimage; fi ;;
    *)
      echo "install.sh: there is no hi.ai package for $os on $arch yet." >&2
      return 1 ;;
  esac

  # ---- which release ----
  step="finding the release"
  if [ -n "${HIAI_VERSION:-}" ]; then tag=$HIAI_VERSION
  elif [ -n "${HIAI_FROM:-}" ]; then echo "install.sh: HIAI_FROM needs HIAI_VERSION too." >&2; return 1
  else
    recover="curl -fsSLI -o /dev/null -w '%{url_effective}' $releases/latest"
    url=$(curl -fsSLI $stall -o /dev/null -w '%{url_effective}' "$releases/latest" < /dev/null) || { echo "install.sh: could not reach GitHub." >&2; return 1; }
    tag=${url##*/}
  fi
  # exactly vN.N.N: the tag goes into a URL and a path
  case $tag in *[!0-9.v]*) tag=bad ;; esac
  printf '%s' "$tag" | grep -Eq '^v[0-9]+\.[0-9]+\.[0-9]+$' || { echo "install.sh: that is not a release name like v0.1.3." >&2; return 1; }
  from=${HIAI_FROM:-$releases/download/$tag}
  echo "installing hi.ai $tag"
  [ -z "$root" ] || echo "Test run: this system is read below $root, not /."
  [ -z "${HIAI_FROM:-}" ] || echo "Installing from $HIAI_FROM, not from the official releases."

  step="preparing a download folder"
  tmp=$(mktemp -d)
  # apt reads the package as its own user
  chmod 755 "$tmp"

  step="downloading SHA256SUMS"
  recover="curl -fL -o SHA256SUMS '$from/SHA256SUMS'"
  sums=yes
  if ! curl -fsL $stall -o "$tmp/SHA256SUMS" "$from/SHA256SUMS" < /dev/null; then
    status=$(curl -sSIL $stall -o /dev/null -w '%{http_code}' "$from/SHA256SUMS" < /dev/null 2> /dev/null || true)
    case $tag in
      v0.1.0 | v0.1.1 | v0.1.2) [ "$status" = 404 ] ;;
      *) false ;;
    esac || { echo "install.sh: could not fetch SHA256SUMS from $from (HTTP ${status:-no answer}); it is needed to check the files. Nothing was installed." >&2; return 1; }
    rm -f "$tmp/SHA256SUMS"
    sums=no
    echo "warning: $tag has no SHA256SUMS (a release from before they existed), so its files are not checked."
  elif [ ! -s "$tmp/SHA256SUMS" ]; then
    echo "install.sh: SHA256SUMS from $from is empty, so the files cannot be checked. Nothing was installed." >&2
    return 1
  fi

  # ---- install ----
  case $kind in
    dmg)
      file=hi.ai-macos-aarch64.dmg
      get $file
      step="opening the disk image"
      recover="open '$tmp/$file'"
      mkdir "$tmp/disk"
      hdiutil attach -quiet -nobrowse -readonly -mountpoint "$tmp/disk" "$tmp/$file" < /dev/null
      trap 'code=$?; hdiutil detach -quiet "$tmp/disk" < /dev/null 2> /dev/null || true; finish $code' EXIT
      step="copying hi.ai.app"
      apps=/Applications
      [ -w "$apps" ] || { apps=$HOME/Applications; mkdir -p "$apps"; }
      recover="ditto '$tmp/disk/hi.ai.app' '$apps/hi.ai.app'"
      rm -rf "$apps/hi.ai.app"
      ditto "$tmp/disk/hi.ai.app" "$apps/hi.ai.app"
      check_version "$apps/hi.ai.app/Contents/MacOS/hi-ai"
      # the one command on a Mac: hi-ai and hi.ai in $bin point into the app, so they follow every update
      # shortcut: built from how links and PATH work, not run on a Mac here; the tool may not find the app's updater through a link, check on a Mac
      step="adding the hi.ai command"
      mkdir -p "$bin"
      ln -sf "$apps/hi.ai.app/Contents/MacOS/hi-ai" "$bin/hi-ai"
      ln -sf hi-ai "$bin/hi.ai"
      echo "installed $apps/hi.ai.app. Open it from Launchpad, or here with: open -a hi.ai"
      on_path
      ;;
    server)
      file=hi-ai-linux-x86_64
      get $file
      step="copying hi-ai"
      mkdir -p "$bin"
      recover="install -m 755 '$tmp/$file' '$bin/hi-ai'"
      # shortcut: the server alone does not update itself, run the install line again for a new release
      install -m 755 "$tmp/$file" "$bin/hi-ai"
      check_version "$bin/hi-ai" || {
        [ "$family" != nixos ] || echo "install.sh: on NixOS only the server alone can run, and it did not. Nothing else works there yet, and nothing was verified." >&2
        return 1
      }
      echo "installed $bin/hi-ai, the server alone. $note"
      echo "Start it with: hi-ai serve   then open http://127.0.0.1:8650 in a browser (from another computer: ssh -L 8650:127.0.0.1:8650 here)."
      on_path
      ;;
    deb)
      file=hi.ai-linux-amd64.deb
      get $file
      deb=$tmp/$file
      apt="env DEBIAN_FRONTEND=noninteractive NEEDRESTART_MODE=a apt-get"
      recover="$apt install -y --reinstall --allow-downgrades '$deb'"
      # shortcut: no dpkg conffile options, the deb ships nothing in /etc; add them when it does
      need_root
      # old package lists point at removed dependency versions, on a rolling system within days
      step="refreshing the package lists"
      $sudo $apt update -q < /dev/null || echo "apt could not refresh every package list, installing anyway"
      # reinstall repairs a broken install of the same version; downgrades follow HIAI_VERSION
      step="installing the package"
      $sudo $apt install -y -q --reinstall --allow-downgrades "$deb" < /dev/null
      # the packaged files themselves, not whatever PATH finds first
      step="finding the installed package"
      window=$root/usr/bin/hi-ai-window
      for packaged in "$root/usr/bin/hi-ai" "$window"; do
        [ -x "$packaged" ] || { echo "install.sh: apt-get finished, but $packaged is not there. The package is not installed." >&2; return 1; }
      done
      check_version "$root/usr/bin/hi-ai"
      check_libs "$window"
      other=$(command -v hi-ai 2> /dev/null || true)
      if [ -n "$other" ] && [ "$other" != "$root/usr/bin/hi-ai" ]; then
        echo "Note: $other comes first on your PATH, so typing hi-ai starts that copy, not the package. Remove it with: rm '$other'"
      fi
      echo "installed hi.ai. Open it from your app menu, or here with: hi-ai-window"
      ;;
    appimage)
      file=hi.ai-linux-x86_64.AppImage
      get $file
      step="copying the AppImage"
      mkdir -p "$bin" "$HOME/.local/share/applications" "$HOME/.local/share/icons/hicolor/128x128/apps"
      recover="install -m 755 '$tmp/$file' '$bin/hi.ai.AppImage'"
      install -m 755 "$tmp/$file" "$bin/hi.ai.AppImage"
      # the icon is cosmetic: a failed download, or one SHA256SUMS does not confirm, is left out and never fails the install
      if curl -fsSL $stall -o "$tmp/hi.ai.png" "$from/hi.ai.png" < /dev/null 2> /dev/null; then
        if [ "$sums" != yes ] || [ "$(listed_sum hi.ai.png)" = "$(sha256_of "$tmp/hi.ai.png")" ]; then
          cp "$tmp/hi.ai.png" "$HOME/.local/share/icons/hicolor/128x128/apps/hi.ai.png" || true
        fi
      fi
      # quoted: a desktop entry splits Exec at spaces, and a home folder may have one
      run="\"$bin/hi.ai.AppImage\""
      # an AppImage mounts itself with FUSE 2; without it, it unpacks itself on each start instead
      if ! ( ldconfig -p || "$root/sbin/ldconfig" -p || "$root/usr/sbin/ldconfig" -p ) 2> /dev/null | grep -q 'libfuse\.so\.2'; then run="env APPIMAGE_EXTRACT_AND_RUN=1 $run"; fi
      printf '[Desktop Entry]\nType=Application\nName=hi.ai\nComment=Better results from the AI coding agents you already use\nExec=%s\nIcon=hi.ai\nTerminal=false\nCategories=Development;\n' "$run" > "$HOME/.local/share/applications/hi.ai.desktop"
      # unpacking needs no FUSE; the server and the window program inside are the ones the AppImage starts
      step="unpacking the AppImage to verify it"
      recover="'$bin/hi.ai.AppImage' --appimage-extract"
      (cd "$tmp" && "$bin/hi.ai.AppImage" --appimage-extract usr > /dev/null < /dev/null)
      check_version "$tmp/squashfs-root/usr/bin/hi-ai"
      libpath="$tmp/squashfs-root/usr/lib" check_libs "$tmp/squashfs-root/usr/bin/hi-ai-window" fix
      echo "installed $bin/hi.ai.AppImage. Open it from your app menu, or here with: $run"
      on_path
      ;;
  esac
  step="done"
  echo "hi.ai $tag is installed and verified."
}

main "$@"
# the function and its call sit in one brace group: a download cut anywhere, even right after main's closing brace, leaves it
# unclosed, a syntax error, so nothing runs
}
