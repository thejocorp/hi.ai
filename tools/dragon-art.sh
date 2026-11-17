#!/bin/sh
# Makes the switch pictures in web/dragon/ from the two originals in art/dragon/: crop, scale and a round mask, nothing
# painted. Each comes as WebP with a PNG fallback, at 44 px and at 88 px (2x). ImageMagick runs in a container
# (Docker or Podman), so no tool is needed on this computer:  sh tools/dragon-art.sh
set -eu
cd "$(git rev-parse --show-toplevel)"
run=$(command -v docker || command -v podman) || { echo "dragon-art: neither docker nor podman is installed"; exit 1; }
mkdir -p web/dragon
"$run" run --rm -v "$PWD:/w" -w /w debian:trixie sh -ec '
  apt-get update -qq >/dev/null && apt-get install -y -qq imagemagick webp >/dev/null
  # name  crop (WxH+X+Y, a square on the picture)
  while read -r name crop; do
    d=${crop%%x*}
    convert "art/dragon/$name.jpg" -crop "$crop" +repage \
      \( -size ${d}x${d} xc:'gray(0)' -fill 'gray(255)' -draw "circle $((d/2)),$((d/2)) $((d/2)),0" \) -alpha off -compose CopyOpacity -composite \
      -strip /tmp/$name.png
    for s in 44 88; do
      suffix=; [ $s = 88 ] && suffix=-2x
      convert /tmp/$name.png -filter Lanczos -resize ${s}x${s} -strip web/dragon/$name$suffix.png
      convert web/dragon/$name$suffix.png -define webp:lossless=false -quality 90 web/dragon/$name$suffix.webp
    done
  done <<LIST
sleeping 2048x2048+27+0
fire 1758x1758+330+0
LIST
'
ls -l web/dragon
