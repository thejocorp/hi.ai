#!/bin/sh
# Installs hi.ai from the newest release on GitHub. Paste this into a terminal:
#   curl -fsSL https://github.com/thejocorp/hi.ai-releases/releases/latest/download/install.sh | sh
# Debian, Ubuntu and their relatives get the deb package (sudo asks for your password once), other Linux desktops the
# AppImage in ~/.local/bin, a Linux without a desktop the server alone, a Mac the app in Applications.
# HIAI_VERSION=v0.1.1 installs that release instead of the newest, also an older one. Run the line again to reinstall.
set -eu
releases=https://github.com/thejocorp/hi.ai-releases/releases
if [ -n "${HIAI_VERSION:-}" ]; then from=$releases/download/$HIAI_VERSION; else from=$releases/latest/download; fi
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
# apt reads the package as its own user
chmod 755 "$tmp"
get() {
  echo "downloading $1"
  curl -fL --progress-bar -o "$tmp/$1" "$from/$1" || { echo "install.sh: could not download $from/$1"; exit 1; }
}
bin=$HOME/.local/bin
on_path() {
  case ":$PATH:" in
    *":$bin:"*) ;;
    *) echo "$bin is not on your PATH yet. Add this line to ~/.profile, then log out and in:"
       echo '  export PATH="$HOME/.local/bin:$PATH"' ;;
  esac
}

arch=$(uname -m)
# a Terminal that runs under Rosetta says x86_64 on Apple silicon
if [ "$(uname -s)" = Darwin ] && [ "$(sysctl -n hw.optional.arm64 2> /dev/null)" = 1 ]; then arch=arm64; fi
case "$(uname -s)-$arch" in
  Darwin-arm64)
    get hi.ai-macos-aarch64.dmg
    mkdir "$tmp/disk"
    hdiutil attach -quiet -nobrowse -readonly -mountpoint "$tmp/disk" "$tmp/hi.ai-macos-aarch64.dmg"
    trap 'hdiutil detach -quiet "$tmp/disk"; rm -rf "$tmp"' EXIT
    apps=/Applications
    [ -w "$apps" ] || { apps=$HOME/Applications; mkdir -p "$apps"; }
    rm -rf "$apps/hi.ai.app"
    ditto "$tmp/disk/hi.ai.app" "$apps/hi.ai.app"
    echo "installed $apps/hi.ai.app. Open it from Launchpad, or here with: open -a hi.ai"
    ;;
  Darwin-*)
    # shortcut: the release has an Apple silicon build only, add an x86_64 macOS job to packages.yml when an Intel Mac needs it
    echo "install.sh: hi.ai is built for Macs with Apple silicon (M1 and newer) only so far."
    exit 1
    ;;
  Linux-x86_64)
    if [ -z "${DISPLAY:-}${WAYLAND_DISPLAY:-}" ]; then
      # shortcut: the server alone does not update itself, run the install line again for a new release
      get hi-ai-linux-x86_64
      mkdir -p "$bin"
      install -m 755 "$tmp/hi-ai-linux-x86_64" "$bin/hi-ai"
      echo "installed $bin/hi-ai, the server alone, since this terminal has no desktop session."
      echo "Start it with: hi-ai serve   then open http://127.0.0.1:8650 in a browser (from another computer: ssh -L 8650:127.0.0.1:8650 here)."
      on_path
    elif command -v apt-get > /dev/null; then
      get hi.ai-linux-amd64.deb
      sudo=; [ "$(id -u)" = 0 ] || sudo=sudo
      # old package lists point at removed dependency versions, on a rolling system within days
      $sudo apt-get update -q || echo "apt could not refresh every package list, installing anyway"
      # reinstall repairs a broken install of the same version; downgrades follow HIAI_VERSION
      $sudo apt-get install -y --reinstall --allow-downgrades "$tmp/hi.ai-linux-amd64.deb"
      echo "installed hi.ai. Open it from your app menu, or here with: hi-ai-window"
    else
      get hi.ai-linux-x86_64.AppImage
      mkdir -p "$bin" "$HOME/.local/share/applications" "$HOME/.local/share/icons/hicolor/128x128/apps"
      install -m 755 "$tmp/hi.ai-linux-x86_64.AppImage" "$bin/hi.ai.AppImage"
      curl -fsSL -o "$HOME/.local/share/icons/hicolor/128x128/apps/hi.ai.png" "$from/hi.ai.png" || true
      # quoted: a desktop entry splits Exec at spaces, and a home folder may have one
      run="\"$bin/hi.ai.AppImage\""
      # an AppImage mounts itself with FUSE 2; without it, it unpacks itself on each start instead
      if ! ldconfig -p 2> /dev/null | grep -q 'libfuse\.so\.2'; then run="env APPIMAGE_EXTRACT_AND_RUN=1 $run"; fi
      printf '[Desktop Entry]\nType=Application\nName=hi.ai\nComment=Better results from the AI coding agents you already use\nExec=%s\nIcon=hi.ai\nTerminal=false\nCategories=Development;\n' "$run" > "$HOME/.local/share/applications/hi.ai.desktop"
      echo "installed $bin/hi.ai.AppImage. Open it from your app menu, or here with: $run"
      on_path
    fi
    ;;
  *)
    echo "install.sh: there is no hi.ai build for $(uname -s) on $(uname -m) yet."
    exit 1
    ;;
esac
