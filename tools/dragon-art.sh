#!/bin/sh
# Makes the dragon pictures in web/dragon/ from Jo's originals in art/dragon/ (28 Nov 2026): the baby asleep on the book
# (the Guided switch), the big awake head that breathes fire, the whole tamed dragon that rests in the corner (Dragon
# mode), and the binary fire. The glowing dragons are drawn on black: "unscreen" turns the black into see-through (alpha =
# the brightest channel, colour divided by it), so they glow on every design's ground. The book stays solid: the black
# around it is flood filled away from the corners. The small flame.webp gives the fire's colours to the sweep (web/ui.js).
# It uses ImageMagick 7 on this computer, or a container (Docker or Podman) without it:  sh tools/dragon-art.sh
set -eu
cd "$(git rev-parse --show-toplevel)"
body='
  t=$(mktemp -d)
  unscreen() { magick "$1" \( +clone -separate -evaluate-sequence Max -level 6%,100% -write mpr:a +delete \) \( +clone mpr:a -compose DivideSrc -composite \) -delete 0 mpr:a -alpha off -compose CopyOpacity -composite "$2"; }
  magick art/dragon/book.jpg -crop 1800x1800+124+40 +repage "$t/book.png"
  unscreen "$t/book.png" "$t/glow.png"
  magick "$t/book.png" -alpha set -fuzz 4% -fill none -draw "color 2,2 floodfill" -draw "color 1797,2 floodfill" -draw "color 2,1797 floodfill" -draw "color 1797,1797 floodfill" \
    \( +clone -alpha extract -morphology Erode Disk:2 -blur 0x2 \) -alpha off -compose CopyOpacity -composite "$t/solid.png"
  magick "$t/glow.png" "$t/solid.png" -compose Over -composite "$t/book.png"
  for s in 120 240 360; do
    suffix=; [ $s = 240 ] && suffix=-2x; [ $s = 360 ] && suffix=-3x
    magick "$t/book.png" -filter Lanczos -resize ${s}x${s} -unsharp 0x0.6+0.6+0 -strip -quality 90 "web/dragon/book$suffix.webp"
  done
  unscreen art/dragon/whole.jpg "$t/whole.png"; magick "$t/whole.png" -trim +repage -resize 1100x -strip -quality 85 web/dragon/whole.webp
  magick art/dragon/flame.jpg -resize 88x62! -strip -quality 90 web/dragon/flame.webp
  rm -r "$t"
'
mkdir -p web/dragon
if command -v magick >/dev/null; then
  sh -ec "$body"
else
  run=$(command -v docker || command -v podman) || { echo "dragon-art: install ImageMagick 7, Docker or Podman"; exit 1; }
  "$run" run --rm -v "$PWD:/w" -w /w debian:trixie sh -ec "apt-get update -qq >/dev/null && apt-get install -y -qq imagemagick >/dev/null; $body"
fi
python3 -I tools/dragon-cutout.py
ls -l web/dragon
