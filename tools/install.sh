#!/bin/sh
# install.sh: copies hi-ai to ~/.local/bin and offers the app menu entry. Run it from the unpacked folder.
# It writes ~/.local/bin/hi-ai and, only after your yes, the files `hi-ai desktop install` lists.
# Nothing runs as root and nothing is downloaded.
# Same contract as the install line: it ends with "hi.ai vX.Y.Z is installed and verified." once the installed
# hi-ai answers the version of the one in this folder; if a step stops, it says which one and what to run by hand.
# The function and its call sit in one brace group, as in the install line's script: a file cut anywhere runs nothing.
{
main() {
  set -eu
  here=$(cd "$(dirname "$0")" && pwd)
  step="starting"
  recover=
  trap 'code=$?; [ "$code" -eq 0 ] || { echo "install.sh stopped at the step: $step (exit code $code)." >&2; [ -z "$recover" ] || echo "To finish by hand, run: $recover" >&2; }' EXIT
  [ -n "${HOME:-}" ] || { echo "install.sh: HOME is not set, so there is no place to install for you. Set HOME to your home folder and run this script again." >&2; exit 1; }
  bin=$HOME/.local/bin
  step="finding hi-ai next to this script"
  [ -f "$here/hi-ai" ] || { echo "install.sh: no hi-ai file next to this script; run it from the unpacked folder" >&2; exit 1; }
  step="copying hi-ai to $bin"
  recover="mkdir -p '$bin' && install -m 755 '$here/hi-ai' '$bin/hi-ai'"
  mkdir -p "$bin"
  # install writes a new file, so a hi-ai that is running keeps working until you start it again
  install -m 755 "$here/hi-ai" "$bin/hi-ai"
  echo "installed $bin/hi-ai"
  step="verifying the installed hi-ai"
  recover="'$bin/hi-ai' --version"
  want=$("$here/hi-ai" --version < /dev/null)
  got=$("$bin/hi-ai" --version < /dev/null)
  [ "$got" = "$want" ] || { echo "install.sh: the installed hi-ai says '$got', this folder's says '$want'" >&2; exit 1; }
  if command -v ldd > /dev/null; then
    gone=$(ldd "$bin/hi-ai" < /dev/null 2>&1 | grep 'not found' || true)
    [ -z "$gone" ] || { echo "install.sh: hi-ai is missing libraries:" >&2; echo "$gone" >&2; exit 1; }
  fi
  case ":$PATH:" in
    *":$bin:"*) ;;
    *) echo "$bin is not on your PATH. Add this line to ~/.profile, then log out and in (or run it in this terminal):"
       echo '  export PATH="$HOME/.local/bin:$PATH"' ;;
  esac
  step="adding hi.ai to the app menu"
  recover="'$bin/hi-ai' desktop install"
  printf 'Add hi.ai to your app menu now (hi-ai desktop install)? [y/N] '
  a=
  read -r a || true
  case $a in
    [yY]*) "$bin/hi-ai" desktop install ;;
    *) echo "skipped; add it later with: hi-ai desktop install" ;;
  esac
  echo "next: hi-ai doctor"
  echo "hi.ai v${got#hi.ai } is installed and verified."
}

main "$@"
}
