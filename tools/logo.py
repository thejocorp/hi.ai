"""Draws the hi.ai logo as outlines, so it looks the same without the font: fn main() {println!("hi ai");}
The code in #639CC5, the name in #EB2F33, no frame, made for the #03203D ground. Font: Noto Sans Mono (OFL).
usage: python3 -I tools/logo.py > web/logo.svg"""
from fontTools.pens.svgPathPen import SVGPathPen
from fontTools.pens.transformPen import TransformPen
from fontTools.ttLib import TTFont

FONTS = "/usr/share/fonts/truetype/noto/NotoSansMono-"
CODE, NAME, SIZE = "#639CC5", "#EB2F33", 100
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
