#!/bin/sh
# install.sh: copies hi-ai to ~/.local/bin and offers the app menu entry. Run it from the unpacked folder.
# It writes ~/.local/bin/hi-ai and, only after your yes, the files `hi-ai desktop install` lists.
# Nothing runs as root and nothing is downloaded.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
bin=$HOME/.local/bin
[ -f "$here/hi-ai" ] || { echo "install.sh: no hi-ai file next to this script; run it from the unpacked folder"; exit 1; }
mkdir -p "$bin"
# install writes a new file, so a hi-ai that is running keeps working until you start it again
install -m 755 "$here/hi-ai" "$bin/hi-ai"
echo "installed $bin/hi-ai"
case ":$PATH:" in
  *":$bin:"*) ;;
  *) echo "$bin is not on your PATH. Add this line to ~/.profile, then log out and in (or run it in this terminal):"
     echo '  export PATH="$HOME/.local/bin:$PATH"' ;;
esac
printf 'Add hi.ai to your app menu now (hi-ai desktop install)? [y/N] '
a=
read -r a || true
case $a in
  [yY]*) "$bin/hi-ai" desktop install ;;
  *) echo "skipped; add it later with: hi-ai desktop install" ;;
esac
echo "next: hi-ai doctor"
