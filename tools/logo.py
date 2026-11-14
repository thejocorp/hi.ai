"""Draws the hi.ai logo as outlines, so it looks the same without the font: fn main() {println!("hi ai");}
Dark mode: the code in #BEDEF3, the name in #CF2F2F, for the #090401 ground. Light mode: #639CC5 and #EB2F33, for the
#03203D ground. No frame. Font: Noto Sans Mono (OFL).
usage: python3 -I tools/logo.py > web/logo.svg ; python3 -I tools/logo.py light > web/logo-light.svg"""
import sys

from fontTools.pens.svgPathPen import SVGPathPen
from fontTools.pens.transformPen import TransformPen
from fontTools.ttLib import TTFont

FONTS = "/usr/share/fonts/truetype/noto/NotoSansMono-"
CODE, NAME = ("#639CC5", "#EB2F33") if sys.argv[1:] == ["light"] else ("#BEDEF3", "#CF2F2F")
SIZE = 100
PARTS = [('fn main() {println!("', CODE, "Regular"), ("hi ai", NAME, "Bold"), ('");}', CODE, "Regular")]

x, paths = 0.0, []
for text, colour, weight in PARTS:
    font = TTFont(f"{FONTS}{weight}.ttf")
    glyphs, cmap, s = font.getGlyphSet(), font.getBestCmap(), SIZE / font["head"].unitsPerEm
    top = font["hhea"].ascent * s
    d = []
    for ch in text:
        pen = SVGPathPen(glyphs)
        glyphs[cmap[ord(ch)]].draw(TransformPen(pen, (s, 0, 0, -s, x, top)))
        d.append(pen.getCommands())
        x += glyphs[cmap[ord(ch)]].width * s
    paths.append(f'<path fill="{colour}" d="{" ".join(p for p in d if p)}"/>')
height = (font["hhea"].ascent - font["hhea"].descent) * s
print(f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {x:.0f} {height:.0f}" role="img" aria-label="hi.ai">'
      f'<title>hi.ai</title>{"".join(paths)}</svg>')
