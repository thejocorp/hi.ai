"""Writes web/designs.css, web/logo-<id>.svg, the icons web/icon-{ai,hi,ai-small}-<id>.svg and the KDE title bar schemes
desktop/hi-ai-<id>.colors from web/designs.json and web/lines.json, or checks them.
usage: python3 -I tools/designs.py [--check]"""
import html
import json
import pathlib
import re
import sys
import xml.etree.ElementTree as ET

ROOT = pathlib.Path(__file__).resolve().parent.parent
DESIGNS_JSON = ROOT / "web" / "designs.json"
DESIGNS_CSS = ROOT / "web" / "designs.css"
LINES_JSON = ROOT / "web" / "lines.json"
FONT_DIRS = (
    pathlib.Path("/usr/share/fonts/truetype/noto"),
    pathlib.Path("/usr/share/fonts/noto"),
)
LOGO_SIZE = 100
SVG_NS = "{http://www.w3.org/2000/svg}"
PAGES = (
    "agents", "board", "brain", "budget", "canvas", "checker", "code", "idea",
    "index", "projects", "reports", "requests", "research", "seat", "setup", "turn",
)
CLASSES = {"rk", "rt", "ri", "rp", "rs", ""}
HEX_RE = re.compile(r"^#[0-9A-F]{6}$")
HEADER = (
    "/* Written by tools/designs.py from web/designs.json. "
    "Change that file and run python3 -I tools/designs.py; do not edit this one. */"
)


def luminance(hex_str):
    rgb = [int(hex_str[i:i + 2], 16) / 255.0 for i in (1, 3, 5)]
    lin = [c / 12.92 if c <= 0.04045 else ((c + 0.055) / 1.055) ** 2.4 for c in rgb]
    return 0.2126 * lin[0] + 0.7152 * lin[1] + 0.0722 * lin[2]


def contrast(a, b):
    la, lb = luminance(a), luminance(b)
    return (max(la, lb) + 0.05) / (min(la, lb) + 0.05)


def check_designs(data):
    faults = []
    if not isinstance(data, dict):
        return ["designs.json: root must be an object"], None
    langs = data.get("languages")
    palettes = data.get("palettes")
    default = data.get("default")
    if not isinstance(langs, list) or len(langs) != 6:
        faults.append("designs.json: languages must list exactly six designs")
        return faults, None
    if not isinstance(palettes, dict):
        faults.append("designs.json: palettes must be an object")
        return faults, None

    resolved = []
    seen = set()
    for item in langs:
        if not isinstance(item, dict) or not isinstance(item.get("id"), str) or not isinstance(item.get("palette"), str):
            faults.append("designs.json: each language needs id and palette")
            continue
        lid, pname = item["id"], item["palette"]
        if lid in seen:
            faults.append(f"designs.json: duplicate language id {lid}")
        seen.add(lid)
        pal = palettes.get(pname)
        if not isinstance(pal, dict):
            faults.append(f"designs.json: {lid} names unknown palette {pname}")
            continue
        hexes = {}
        ok = True
        for role in ("ground", "ink", "signal"):
            entry = pal.get(role)
            hx = entry.get("hex") if isinstance(entry, dict) else None
            if not isinstance(hx, str) or not HEX_RE.fullmatch(hx):
                faults.append(f"designs.json: palette {pname} {role} hex must be uppercase #RRGGBB")
                ok = False
            else:
                hexes[role] = hx
        if not ok:
            continue
        ink_r = contrast(hexes["ink"], hexes["ground"])
        if ink_r < 4.5:
            faults.append(f"designs.json: {lid} ink on ground is {ink_r:.2f}:1, below 4.5:1")
        sig_r = contrast(hexes["signal"], hexes["ground"])
        mark_var = "var(--signal)" if sig_r >= 3.0 else "var(--ink)"
        mark_hex = hexes["signal"] if sig_r >= 3.0 else hexes["ink"]
        mark_r = contrast(mark_hex, hexes["ground"])
        if mark_r < 3.0:
            faults.append(f"designs.json: {lid} mark on ground is {mark_r:.2f}:1, below 3:1")
        resolved.append((lid, hexes["ground"], hexes["ink"], hexes["signal"], mark_var))

    if not isinstance(default, str) or default not in seen:
        faults.append(f"designs.json: default {default!r} is not a language id")
    return faults, (resolved if not faults and len(resolved) == 6 else None)


# the {ai} app icon of web/icon-ai.svg in one design: a ground tile, ink braces, signal letters; the page favicon
ICON_AI = (
    '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 1024 1024">\n'
    '<rect x="72" y="72" width="880" height="880" rx="200" fill="{ground}"/>\n'
    '<g transform="translate(512 512) scale(.84) translate(-512 -512)">\n'
    '<g fill="none" stroke="{ink}" stroke-width="64" stroke-linecap="round" stroke-linejoin="round">'
    '<path d="M288 287C240 287 212 300 212 345V440C212 480 195 505 158 512C195 519 212 544 212 584V679C212 724 240 737 288 737"/>'
    '<path d="M736 287 C784 287 812 300 812 345 V440 C812 480 829 505 866 512 C829 519 812 544 812 584 V679 C812 724 784 737 736 737"/></g>\n'
    '<g fill="none" stroke="{signal}" stroke-width="64" stroke-linecap="round" stroke-linejoin="round">'
    '<path d="M380 485C398 466 425 464 455 464C505 464 532 490 532 540V652"/><path d="M650 470V652"/></g>\n'
    '<path fill="{signal}" fill-rule="evenodd" d="M532 527H445C383 527 340 557 340 606C340 653 378 684 432 684C470 684 505 668 532 640Z '
    'M406 597A43 35 0 1 0 492 597A43 35 0 1 0 406 597Z"/>\n'
    '<circle cx="650" cy="372" r="35" fill="{signal}"/>\n'
    "</g>\n</svg>\n"
)


# the {hi} start icon (the launcher): the same tile and braces, "hi" in signal
ICON_HI = (
    '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 1024 1024">\n'
    '<rect x="72" y="72" width="880" height="880" rx="200" fill="{ground}"/>\n'
    '<g transform="translate(512 512) scale(.84) translate(-512 -512)">\n'
    '<g fill="none" stroke="{ink}" stroke-width="64" stroke-linecap="round" stroke-linejoin="round">'
    '<path d="M288 287C240 287 212 300 212 345V440C212 480 195 505 158 512C195 519 212 544 212 584V679C212 724 240 737 288 737"/>'
    '<path d="M736 287 C784 287 812 300 812 345 V440 C812 480 829 505 866 512 C829 519 812 544 812 584 V679 C812 724 784 737 736 737"/></g>\n'
    '<g fill="none" stroke="{signal}" stroke-width="64" stroke-linecap="round" stroke-linejoin="round">'
    '<path d="M375 372V652"/><path d="M375 560C375 500 412 463 462 463C512 463 548 498 548 548V652"/><path d="M650 470V652"/></g>\n'
    '<circle cx="650" cy="372" r="35" fill="{signal}"/>\n'
    "</g>\n</svg>\n"
)

# {ai} for 16 and 22 px (title bar, menus): no tile, the signs fill the square
ICON_AI_SMALL = (
    '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 1024 1024">\n'
    '<g transform="translate(512 512) scale(1.27) translate(-512 -512)">\n'
    '<g fill="none" stroke="{ink}" stroke-width="64" stroke-linecap="round" stroke-linejoin="round">'
    '<path d="M288 287C240 287 212 300 212 345V440C212 480 195 505 158 512C195 519 212 544 212 584V679C212 724 240 737 288 737"/>'
    '<path d="M736 287 C784 287 812 300 812 345 V440 C812 480 829 505 866 512 C829 519 812 544 812 584 V679 C812 724 784 737 736 737"/></g>\n'
    '<g fill="none" stroke="{signal}" stroke-width="64" stroke-linecap="round" stroke-linejoin="round">'
    '<path d="M380 485C398 466 425 464 455 464C505 464 532 490 532 540V652"/><path d="M650 470V652"/></g>\n'
    '<path fill="{signal}" fill-rule="evenodd" d="M532 527H445C383 527 340 557 340 606C340 653 378 684 432 684C470 684 505 668 532 640Z '
    'M406 597A43 35 0 1 0 492 597A43 35 0 1 0 406 597Z"/>\n'
    '<circle cx="650" cy="372" r="35" fill="{signal}"/>\n'
    "</g>\n</svg>\n"
)

ICONS = (("icon-ai", ICON_AI), ("icon-hi", ICON_HI), ("icon-ai-small", ICON_AI_SMALL))


def render_icon(ground, ink, signal, shape=ICON_AI):
    return shape.format(ground=ground, ink=ink, signal=signal)


# KDE colour scheme for hi.ai's own window (title bar and its buttons): every key is one of the three colours.
# Selection is ink with ground letters; danger (negative, neutral) is mark, as on the pages.
SCHEME_KEYS = (
    "BackgroundNormal", "BackgroundAlternate", "ForegroundNormal", "ForegroundInactive", "ForegroundActive",
    "ForegroundLink", "ForegroundVisited", "ForegroundNegative", "ForegroundNeutral", "ForegroundPositive",
    "DecorationFocus", "DecorationHover",
)
SCHEME_GROUPS = ("Header", "Header][Inactive", "Window", "View", "Button", "Tooltip", "Complementary")


def rgb_triplet(hex_str):
    return ",".join(str(int(hex_str[i:i + 2], 16)) for i in (1, 3, 5))


def render_scheme(name, ground, ink, mark):
    g, i, m = rgb_triplet(ground), rgb_triplet(ink), rgb_triplet(mark)
    out = [
        "# X-hi-ai=1",
        "# Written by tools/designs.py from web/designs.json; do not edit. KDE draws hi.ai's title bar from it,",
        "# the desktop's own scheme stays as it is.",
        "",
        "[General]",
        f"ColorScheme=hi.ai {name}",
        f"Name=hi.ai {name}",
        "",
        "[WM]",
    ]
    out += [f"{k}={v}" for k, v in (
        ("activeBackground", g), ("activeBlend", g), ("activeForeground", i),
        ("inactiveBackground", g), ("inactiveBlend", g), ("inactiveForeground", i),
    )]
    for group in SCHEME_GROUPS:
        out += ["", f"[Colors:{group}]"]
        out += [f"{k}={g if k.startswith('Background') else m if k in ('ForegroundNegative', 'ForegroundNeutral') else i}" for k in SCHEME_KEYS]
    out += ["", "[Colors:Selection]"]
    out += [f"{k}={i if k.startswith('Background') else g}" for k in SCHEME_KEYS]
    return "\n".join(out) + "\n"


def generated(resolved, names):
    """every file written from designs.json alone: path relative to the repo and its text"""
    out = []
    for lid, ground, ink, signal, mark in resolved:
        for stem, shape in ICONS:
            out.append((f"web/{stem}-{lid}.svg", render_icon(ground, ink, signal, shape)))
        out.append((f"desktop/hi-ai-{lid}.colors", render_scheme(names[lid], ground, ink, signal if mark == "var(--signal)" else ink)))
    return out


def check_icons(resolved, names):
    faults = []
    for rel, text in generated(resolved, names):
        try:
            current = (ROOT / rel).read_text(encoding="utf-8")
        except OSError:
            faults.append(f"{rel}: missing; run python3 -I tools/designs.py")
            continue
        if current != text:
            faults.append(f"{rel}: differs from web/designs.json; run python3 -I tools/designs.py")
    return faults


def render_css(default_id, resolved):
    out = [HEADER]
    for lid, ground, ink, signal, mark in resolved:
        sel = f":root,:root[data-design={lid}]" if lid == default_id else f":root[data-design={lid}]"
        out.append(f"{sel}{{--ground:{ground};--ink:{ink};--signal:{signal};--mark:{mark};color-scheme:dark}}")
    return "\n".join(out) + "\n"


def join_tokens(tokens, label, faults):
    if not isinstance(tokens, list) or not tokens:
        faults.append(f"lines.json: {label} must be a non-empty list of [class, text]")
        return None
    parts = []
    for pair in tokens:
        if not isinstance(pair, list) or len(pair) != 2 or not all(isinstance(x, str) for x in pair):
            faults.append(f"lines.json: {label} has a malformed token")
            return None
        cls, text = pair
        if cls not in CLASSES:
            faults.append(f"lines.json: {label} has unknown class {cls!r}")
        if text == "":
            faults.append(f"lines.json: {label} has an empty text token")
        parts.append(text)
    return "".join(parts)


def check_lines(data, lang_ids):
    faults = []
    if not isinstance(data, dict):
        return ["lines.json: root must be an object"]
    page_texts = {}
    for lid in lang_ids:
        entry = data.get(lid)
        if not isinstance(entry, dict):
            faults.append(f"lines.json: missing language {lid}")
            continue
        logo = entry.get("logo")
        if not isinstance(logo, str) or logo.count("hi ai") != 1:
            faults.append(f"lines.json: {lid} logo must hold 'hi ai' exactly once")
        # the status line's word for "nothing runs" in this language (optional; without it the line says idle)
        idle = entry.get("idle")
        if idle is not None and (not isinstance(idle, str) or not idle.strip() or len(idle) > 16):
            faults.append(f"lines.json: {lid} idle must be a short text of 1 to 16 characters")
        head = entry.get("head")
        head_text = join_tokens(head, f"{lid}.head", faults)
        if head_text is not None:
            if not re.search(r"\bwork\b", head_text):
                faults.append(f"lines.json: {lid}.head must contain the word 'work'")
            if any(isinstance(p, list) and len(p) == 2 and p[0] == "rs" for p in head):
                faults.append(f"lines.json: {lid}.head must not use class 'rs'")
        pages = entry.get("pages")
        if not isinstance(pages, dict):
            faults.append(f"lines.json: {lid} lacks pages")
            continue
        expected = set(PAGES)
        actual = set(pages.keys())
        for missing in sorted(expected - actual):
            faults.append(f"lines.json: {lid} lacks page {missing}")
        for extra in sorted(actual - expected):
            faults.append(f"lines.json: {lid} has unknown page {extra}")
        page_texts[lid] = {}
        for p in PAGES:
            if p in pages:
                txt = join_tokens(pages[p], f"{lid}.pages.{p}", faults)
                if txt is not None:
                    page_texts[lid][p] = txt
    rust_pages = page_texts.get("rust", {})
    for lid in lang_ids:
        if lid == "rust" or lid not in page_texts:
            continue
        for p, txt in page_texts[lid].items():
            rtxt = rust_pages.get(p)
            if rtxt is not None and len(txt) > len(rtxt):
                faults.append(f"lines.json: {lid}.pages.{p} ({len(txt)} chars) is longer than rust ({len(rtxt)})")
    return faults


def find_font(weight):
    name = f"NotoSansMono-{weight}.ttf"
    for d in FONT_DIRS:
        p = d / name
        if p.is_file():
            return p
    raise FileNotFoundError(f"cannot find {name} in {', '.join(str(d) for d in FONT_DIRS)}")


def render_logo(logo_line, ink, signal):
    from fontTools.pens.svgPathPen import SVGPathPen
    from fontTools.pens.transformPen import TransformPen
    from fontTools.ttLib import TTFont

    fonts = {w: TTFont(str(find_font(w))) for w in ("Regular", "Bold")}
    before, after = logo_line.split("hi ai", 1)
    parts = [(p, c, w) for p, c, w in ((before, ink, "Regular"), ("hi ai", signal, "Bold"), (after, ink, "Regular")) if p]
    x, paths = 0.0, []
    for text, colour, weight in parts:
        font = fonts[weight]
        glyphs, cmap, s = font.getGlyphSet(), font.getBestCmap(), LOGO_SIZE / font["head"].unitsPerEm
        top = font["hhea"].ascent * s
        d = []
        for ch in text:
            pen = SVGPathPen(glyphs)
            glyphs[cmap[ord(ch)]].draw(TransformPen(pen, (s, 0, 0, -s, x, top)))
            d.append(pen.getCommands())
            x += glyphs[cmap[ord(ch)]].width * s
        paths.append(f'<path fill="{colour}" d="{" ".join(p for p in d if p)}"/>')
    reg = fonts["Regular"]
    s = LOGO_SIZE / reg["head"].unitsPerEm
    height = (reg["hhea"].ascent - reg["hhea"].descent) * s
    desc = html.escape(logo_line, quote=False)
    return (
        f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {x:.0f} {height:.0f}" role="img" aria-label="hi.ai">'
        f'<title>hi.ai</title><desc>{desc}</desc>{"".join(paths)}</svg>\n'
    )


def valid_viewbox(raw):
    parts = raw.split()
    if len(parts) != 4:
        return False
    try:
        vals = [float(n) for n in parts]
    except ValueError:
        return False
    return vals[2] > 0 and vals[3] > 0


def check_logos(resolved, ldata):
    faults = []
    for lid, _, ink, signal, _ in resolved:
        rel = f"web/logo-{lid}.svg"
        path = ROOT / rel
        try:
            text = path.read_text(encoding="utf-8")
        except OSError:
            faults.append(f"{rel}: missing; run python3 -I tools/designs.py")
            continue
        try:
            root = ET.fromstring(text)
        except ET.ParseError as e:
            faults.append(f"{rel}: invalid SVG ({e})")
            continue
        if root.tag != f"{SVG_NS}svg":
            faults.append(f"{rel}: root must be <svg>")
            continue
        desc = root.find(f"{SVG_NS}desc")
        want_line = ldata[lid]["logo"]
        if desc is None or (desc.text or "") != want_line:
            faults.append(f"{rel}: <desc> differs from lines.json ({lid}.logo); run python3 -I tools/designs.py")
        fills = [el.attrib.get("fill") for el in root.iter() if "fill" in el.attrib]
        if any(el.tag == f"{SVG_NS}path" and "fill" not in el.attrib for el in root.iter()):
            faults.append(f"{rel}: path lacks fill attribute")
        elif set(fills) != {ink, signal}:
            faults.append(f"{rel}: fills must be {ink} and {signal}, got {sorted(set(fills))}")
        if not valid_viewbox(root.attrib.get("viewBox", "")):
            faults.append(f"{rel}: invalid viewBox {root.attrib.get('viewBox')!r}")
    return faults


def load_json(path, name, faults):
    try:
        return json.loads(path.read_text(encoding="utf-8"))
    except (OSError, json.JSONDecodeError) as e:
        faults.append(f"{name}: {e}")
        return None


def main():
    args = sys.argv[1:]
    if args not in ([], ["--check"]):
        print("usage: python3 -I tools/designs.py [--check]", file=sys.stderr)
        return 2
    faults = []
    ddata = load_json(DESIGNS_JSON, "web/designs.json", faults)
    resolved = None
    if ddata is not None:
        dfaults, resolved = check_designs(ddata)
        faults.extend(dfaults)
    ldata = load_json(LINES_JSON, "web/lines.json", faults)
    lang_ids = (
        [item["id"] for item in ddata["languages"]]
        if isinstance(ddata, dict) and isinstance(ddata.get("languages"), list)
        and all(isinstance(x, dict) and isinstance(x.get("id"), str) for x in ddata["languages"])
        else []
    )
    names = {item["id"]: item.get("name", item["id"]) for item in ddata["languages"]} if lang_ids else {}
    line_faults = check_lines(ldata, lang_ids) if (ldata is not None and len(lang_ids) == 6) else []
    faults.extend(line_faults)

    if args == []:
        if faults or resolved is None or ldata is None:
            for f in faults:
                print(f, file=sys.stderr)
            return 1
        DESIGNS_CSS.write_text(render_css(ddata["default"], resolved), encoding="utf-8")
        try:
            for lid, _, ink, signal, _ in resolved:
                svg = render_logo(ldata[lid]["logo"], ink, signal)
                (ROOT / "web" / f"logo-{lid}.svg").write_text(svg, encoding="utf-8")
            for rel, text in generated(resolved, names):
                (ROOT / rel).write_text(text, encoding="utf-8")
        except (ImportError, FileNotFoundError) as e:
            print(f"designs: cannot write logos: {e}", file=sys.stderr)
            return 1
        return 0

    if resolved is not None:
        expected = render_css(ddata["default"], resolved)
        try:
            current = DESIGNS_CSS.read_text(encoding="utf-8")
        except OSError as e:
            faults.append(f"web/designs.css: {e}")
        else:
            if current != expected:
                faults.append("web/designs.css differs from web/designs.json; run python3 -I tools/designs.py")
        faults.extend(check_icons(resolved, names))
    if resolved is not None and ldata is not None and not line_faults:
        faults.extend(check_logos(resolved, ldata))
    if faults:
        for f in faults:
            print(f)
        return 1
    print("designs: six designs, their lines, logos and icons check out")
    return 0


if __name__ == "__main__":
    sys.exit(main())
