"""Draws the two animated pictures of the README from one palette of three colours: background, text, accent.
  hero: the line fn main() {println!("hello world");} is retyped as "hi.ai", then two agents work side by side.
  how:  the hi-ai server, the window, and what the server does with what is already on the computer.
Built for every place that shows a picture through an img tag, a phone among them:
  - every letter has its own x position, so no font width can make letters overlap;
  - the picture is the finished picture when nothing animates; the animation retypes and replays it;
  - the animation changes opacity, x, width, fill and stroke, and moves dots along a path; it never moves a clip
    path or a text length, which some phone browsers do not redraw.
The only colours in the file are the three given. No script, no font file, no outside address.
usage: python3 -I tools/readme-art.py cycle hero > docs/hero.svg   the six designs in turn, html first, the typing in each (the README picture)
       python3 -I tools/readme-art.py cycle how > docs/how.svg     the same six designs on the same clock (the README picture)
       python3 -I tools/readme-art.py hero|how [DESIGN] > docs/hero.svg
       DESIGN is a language id from web/designs.json (default: the default design of that file, html).
       The three colours are read from that file, so a change there and one run redraws both pictures.
"""
import json
import pathlib
import re
import sys
import tomllib

ROOT = pathlib.Path(__file__).resolve().parent.parent
DESIGNS = ROOT / "web" / "designs.json"
VERSION = "hi.ai v" + tomllib.loads((ROOT / "Cargo.toml").read_text())["package"]["version"]

W = 880
MONO = "ui-monospace,SFMono-Regular,'DejaVu Sans Mono',Menlo,Consolas,monospace"
EASE = "0.22 1 0.36 1"  # ease-out: quick start, soft landing
BLINK = 0.53  # seconds on, seconds off: the usual terminal cursor
CELL = 0.6  # the step of one letter in font sizes; letter k is drawn at x0 + k * step whatever its font measures


def num(v):
    return ("%.2f" % v).rstrip("0").rstrip(".")


def frac(v):
    """a key time: a loop can be long, so two decimals would round letters of the typing onto one frame"""
    return ("%.5f" % v).rstrip("0").rstrip(".")


def esc(s):
    return s.replace("&", "&amp;").replace("<", "&lt;").replace(" ", " ")


class Picture:
    def __init__(self, ground, text, accent, loop, height, still=False, base=0.0, slot=None, reset=None):
        self.still = still  # the finished picture with no animation
        # a picture that is one slot of a longer loop: its story starts at `base` seconds, must end inside `slot`,
        # and every value is put back to its first frame at `reset` (while the slot is hidden), so each turn starts clean
        self.base, self.slot, self.reset = base, slot or loop, reset
        for c in (ground, text, accent):
            assert re.fullmatch(r"#[0-9A-Fa-f]{6}", c), "colours are given as #RRGGBB: " + c
        self.G, self.T, self.A, self.loop, self.H = ground.upper(), text.upper(), accent.upper(), loop, height

    def animate(self, attr, frames, smooth=False):
        """frames are (second, value) over one story; the value holds until the next frame, or glides to it (ease-out) when smooth"""
        if self.still:
            return ""
        v0, last = frames[0][1], frames[-1][1]
        frames = [(t + self.base, v) for t, v in frames]
        assert frames[-1][0] <= self.base + self.slot - 0.5, "the story is longer than its slot: " + attr
        if frames[0][0] > 0:
            frames = [(0, v0)] + frames  # the first frame holds until the story starts
        if self.reset is not None:
            if smooth:
                frames.append((self.reset - 0.01, last))
            frames.append((self.reset, v0))
        if smooth and frames[-1][0] < self.loop:
            frames = frames + [(self.loop, frames[-1][1])]  # a gliding animation must end at key time 1
        keys = ";".join(frac(min(t, self.loop) / self.loop) for t, _ in frames)
        vals = ";".join(str(v) for _, v in frames)
        mode = ' calcMode="discrete"' if not smooth else ' calcMode="spline" keySplines="' + ";".join([EASE] * (len(frames) - 1)) + '"'
        return f'<animate attributeName="{attr}" dur="{num(self.loop)}s" repeatCount="indefinite"{mode} keyTimes="{keys}" values="{vals}"/>'

    def text(self, x, y, s, size, fill, weight=400, style="", extra="", inner=""):
        """a line of letters, each at its own x"""
        xs = " ".join(num(x + k * size * CELL) for k in range(len(s)))
        st = f' font-style="{style}"' if style else ""
        return f'<text x="{xs}" y="{num(y)}" font-size="{num(size)}" font-weight="{weight}" fill="{fill}"{st}{extra}>{esc(s)}{inner}</text>'

    def typed(self, x, y, s, size, fill, start, per_second, weight=400, erase=None):
        """a line that types itself letter by letter; with erase=(second, per_second) it is deleted again. Returns (svg, end)"""
        out = []
        for k, ch in enumerate(s):
            if ch == " ":
                continue
            frames = [(0, 0), (start + k / per_second, 1)]
            if erase:
                frames.append((erase[0] + (len(s) - 1 - k) / erase[1], 0))
            # the finished picture keeps a line only when it is not erased
            out.append(self.text(x + k * size * CELL, y, ch, size, fill, weight, extra=f' opacity="{0 if erase else 1}"', inner=self.animate("opacity", frames)))
        return "".join(out), (erase[0] + len(s) / erase[1] if erase else start + len(s) / per_second)

    def caret(self, x, y, size, moves, shown, blink=None):
        """the block that leads the typing: moves are (second, letters typed so far); hidden in the finished picture.
        With blink=(from, to) it then blinks on the spot like a terminal cursor, and goes out at shown[1]."""
        w = size * CELL
        xs = self.animate("x", [(t, num(x + k * w)) for t, k in moves])
        frames = [(0, 0), (shown[0], 1)]
        if blink:
            t, on = blink[0], 1
            while t < blink[1]:
                t += BLINK
                on ^= 1
                frames.append((t, on))
        seen = self.animate("opacity", frames + [(shown[1], 0)])
        return f'<rect x="{num(x)}" y="{num(y - size * 0.82)}" width="{num(w)}" height="{num(size * 1.05)}" fill="{self.A}" opacity="0">{xs}{seen}</rect>'

    def at(self, start, ramp=0.2):
        """opens a group that is there in the finished picture and shows from `start` in the animation"""
        return f'<g>{self.animate("opacity", [(0, 0), (start, 0), (start + ramp, 1)], smooth=True)}'

    def svg(self, title, desc, body):
        svg = (f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {W} {self.H}" width="{W}" height="{self.H}" role="img" '
               f'font-family="{MONO}" aria-labelledby="t d"><title id="t">{title}</title><desc id="d">{desc}</desc>'
               f'<rect width="{W}" height="{self.H}" rx="14" fill="{self.G}"/>' + "".join(body) + "</svg>")
        found = {c.upper() for c in re.findall(r"#[0-9A-Fa-f]{6}", svg)}
        assert found <= {self.G, self.T, self.A}, "a colour besides the three: " + str(found)
        assert not re.search(r"clip|textLength|<style|filter|mask|foreignObject|<script", svg), "a feature a phone viewer may skip"
        return svg


def steps(start, n, rate, first=0):
    return [(start + k / rate, first + k + 1) for k in range(n)]


def hero(p):
    G, T, A = p.G, p.T, p.A
    out = [f'<rect x=".5" y=".5" width="{W - 1}" height="{p.H - 1}" rx="13.5" fill="none" stroke="{T}"/>']
    # the title line, typed like the logo: code in the text colour, the string in the accent colour
    X, Y, S = 28, 52, 27
    c = S * CELL
    head, t1 = p.typed(X, Y, 'fn main() {println!("', S, T, 0.4, 20)
    hello, t2 = p.typed(X + 21 * c, Y, "hello world", S, A, t1, 15, erase=(t1 + 1.3, 26))
    name, t3 = p.typed(X + 21 * c, Y, "hi.ai", S, A, t2 + 0.25, 7, weight=700)
    tail, t4 = p.typed(X + 26 * c, Y, '");}', S, T, t3 + 0.1, 16)
    moves = (steps(0.4, 21, 20) + steps(t1, 11, 15, 21) + [(t1 + 1.3 + k / 26, 31 - k) for k in range(11)]
             + steps(t2 + 0.25, 5, 7, 21) + steps(t3 + 0.1, 4, 16, 26))
    out += [head, hello, name, tail, p.caret(X, Y, S, [(0, 0)] + moves, (0.2, p.slot - 0.8), blink=(t4 + 0.4, p.slot - 0.8))]
    out.append(f'<path d="M0 78.5H{W}M180.5 78.5V376M0 376.5H{W}" stroke="{T}" fill="none"/>')

    # the window under it: the menu, two terminals, three facts, the status line
    out.append(f'<rect x="10" y="108" width="160" height="26" rx="5" fill="{T}"/>')
    y = 100
    for group, items in [("work", ["Cockpit", "Plan & Board", "Graph Canvas", "Research"]), ("harness", ["Brain & Context", "Skills & Hooks"]), ("system", ["CLI Agents", "Setup"])]:
        out.append(p.text(20, y, "mod", 11, A) + p.text(20 + 4 * 11 * CELL, y, group, 11, T))
        for item in items:
            y += 26
            out.append(p.text(20, y, item, 13, G if item == "Cockpit" else T, 700 if item == "Cockpit" else 400))
        y += 30 if group != "harness" else 28
    P1, P2, PY, PW, PH, SAY = 196, 538, 92, 332, 216, 14
    A0 = t4 + 2.4  # the pause: "hi.ai" stands alone and is read before the agents start
    ask1, a1 = p.typed(P1 + 14, PY + 58, "> add a rate limit to login", SAY, T, A0, 22)
    B0 = a1 + 1.4
    ask2, b1 = p.typed(P2 + 14, PY + 58, "> review the change in wt-login", SAY, T, B0, 24)
    DONE = b1 + 2.6
    for px, who in [(P1, "builder"), (P2, "reviewer")]:
        out.append(f'<rect x="{px}.5" y="{PY}.5" width="{PW}" height="{PH}" rx="8" fill="none" stroke="{T}"/><path d="M{px} {PY + 32}.5h{PW + 1}" stroke="{T}"/>')
        out.append(p.text(px + 14, PY + 21, f"{who} wt-login", 12.5, T, 700))
        out.append(f'<rect x="{px + PW - 112}.5" y="{PY + 12}.5" width="60" height="7" rx="3.5" fill="none" stroke="{T}"/>')
    out += [ask1, ask2, p.caret(P1 + 14, PY + 58, SAY, [(0, 0)] + steps(A0, 27, 22), (A0 - 0.2, a1 + 0.3)),
            p.caret(P2 + 14, PY + 58, SAY, [(0, 0)] + steps(B0, 31, 24), (B0 - 0.2, b1 + 0.3))]
    # the context each agent has used; the bar is full-length in the finished picture and grows in the animation
    for px, at, width, label in [(P1, a1 + 1.8, 25, "24 %"), (P2, b1 + 1.0, 9, " 9 %")]:
        w = num(width * 0.58)
        out.append(f'<rect x="{px + PW - 111}" y="{PY + 13.5}" width="{w}" height="5" rx="2.5" fill="{A}">{p.animate("width", [(0, 0), (at - 1.3, 0), (at, w)], smooth=True)}</rect>')
        out.append(p.at(at) + p.text(px + PW - 42, PY + 20, label, 12, T) + "</g>")
    said = [(P1, 0, a1 + 0.3, "reads src/auth.rs", T), (P1, 1, a1 + 0.8, "edits src/auth.rs  +34 -12", T), (P1, 2, a1 + 1.3, "runs cargo test", T), (P1, 3, a1 + 1.8, "191 passed", A),
            (P2, 0, b1 + 0.3, "reads the diff", T), (P2, 1, b1 + 0.8, "1 finding  src/auth.rs:42", A),
            (P1, 4, b1 + 1.3, "fixes it, tests again", T), (P1, 5, b1 + 1.8, "192 passed", A), (P2, 2, b1 + 2.3, "no findings left", T)]
    for px, row, at, line, colour in said:
        out.append(p.at(at, 0.15) + p.text(px + 14, PY + 82 + row * 22, "  " + line, SAY, colour) + "</g>")
    # three facts the window shows next to the terminals
    CY = 322
    for cx, cw, label, value in [(196, 210, "START LOAD", "50,515 tokens"), (418, 210, "BRAIN", "3 notes, 412 tokens")]:
        out.append(f'<rect x="{cx}.5" y="{CY}.5" width="{cw}" height="44" rx="6" fill="none" stroke="{T}"/>' + p.text(cx + 12, CY + 17, label, 10.5, A, 700) + p.text(cx + 12, CY + 35, value, 13, T))
    out.append(f'<rect x="640.5" y="{CY}.5" width="229" height="44" rx="6" fill="none" stroke="{T}">{p.animate("stroke", [(0, T), (DONE - 0.4, T), (DONE, A)], smooth=True)}</rect>' + p.text(652, CY + 17, "PROOF", 10.5, A, 700))
    out.append(f'<g opacity="0">{p.animate("opacity", [(0, 1), (DONE, 0)])}{p.text(652, CY + 35, "waiting for the tests", 13, T)}</g>')
    out.append(f'<g>{p.animate("opacity", [(0, 0), (DONE, 1)])}{p.text(652, CY + 35, "tests pass, merged", 13, T)}</g>')
    # the status line: a dot, how many agents run, the design palette
    SY = 394
    out.append(f'<circle cx="24" cy="{SY - 4}" r="4" fill="{T}">{p.animate("fill", [(0, T), (A0 - 0.3, T), (A0, A), (DONE - 0.3, A), (DONE, T)], smooth=True)}</circle>')
    out.append(f'<g>{p.animate("opacity", [(0, 1), (A0, 0), (DONE, 1)])}{p.text(38, SY, "idle", 12, T)}</g>')
    out.append(f'<g opacity="0">{p.animate("opacity", [(0, 0), (A0, 1), (B0, 0)])}{p.text(38, SY, "1 running", 12, T)}</g>')
    out.append(f'<g opacity="0">{p.animate("opacity", [(0, 0), (B0, 1), (DONE, 0)])}{p.text(38, SY, "2 running", 12, T)}</g>')
    ver = W - 20 - len(VERSION) * 12 * CELL
    out.append(p.text(150, SY, "brain: vault", 12, T) + p.text(ver, SY, VERSION, 12, T))
    px = ver - 28  # a palette: a round board with a dot for each colour
    out.append(f'<circle cx="{num(px + 8)}" cy="{SY - 4}" r="7.5" fill="none" stroke="{T}" stroke-width="1.4"/>'
               + "".join(f'<circle cx="{num(px + dx)}" cy="{SY - 4 + dy}" r="1.7" fill="{col}"/>' for dx, dy, col in [(4.5, -1.5, A), (8, -3.7, T), (11.5, -1.5, A)]))
    return p.svg("hi.ai", 'The line fn main() {println!("hello world");} is retyped until it prints "hi.ai". Then two agents work side by side in their own terminals: one builds a change, the other reviews it, the tests pass and the change is merged.', out)


def how(p):
    G, T, A = p.G, p.T, p.A

    def box(x, y, w, h, inner=""):
        return f'<rect x="{x}.5" y="{y}.5" width="{w}" height="{h}" rx="8" fill="{G}" stroke="{T}">{inner}</rect>'

    def dot(path, start, seconds, fill):
        """a dot that runs along the path once per loop and is not there otherwise"""
        a, b = frac((p.base + start) / p.loop), frac((p.base + start + seconds) / p.loop)
        move = f'<animateMotion dur="{num(p.loop)}s" repeatCount="indefinite" calcMode="spline" keySplines="0 0 1 1;0.4 0 0.2 1;0 0 1 1" keyTimes="0;{a};{b};1" keyPoints="0;0;1;1" path="{path}"/>'
        return f'<circle r="3.6" fill="{fill}" opacity="0">{p.animate("opacity", [(0, 0), (start, 1), (start + seconds, 0)])}{move}</circle>'

    out = [f'<rect x="6.5" y="20.5" width="724" height="402" rx="10" fill="none" stroke="{T}"/>',
           f'<rect x="18" y="12" width="124" height="17" fill="{G}"/>' + p.text(24, 25, "your computer", 12, A, 700),
           box(28, 46, 248, 64) + p.text(42, 74, "hi-ai", 17, A, 700) + p.text(42, 96, "one program, written in Rust", 12, T),
           box(440, 46, 270, 64) + p.text(454, 74, "the window", 17, T, 700) + p.text(454, 96, "or any browser on this computer", 12, T),
           f'<path d="M277 78.5H440" stroke="{T}" stroke-width="1.5"/>' + p.text(300, 69, "127.0.0.1 only", 12, T),
           dot("M440 78.5H277", 0.3, 1.0, A) + dot("M277 78.5H440", 10.6, 1.0, A)]
    ROWS = [("starts", "your agents, one terminal each", "// as they are installed"), ("reads", "their session logs", "// tokens, turn by turn"),
            ("writes", "hooks, after your yes", "// rules that hold"), ("makes", "one git worktree per task", "// review, then merge"),
            ("keeps", "notes in git", "// one memory for every agent")]
    ys = [156 + 52 * i for i in range(len(ROWS))]
    SPEED = 260  # pixels a second, so a dot on a long way is no faster than one on a short way
    out.append(f'<path d="M52.5 111V{ys[-1]}.5" stroke="{T}" stroke-width="1.5" fill="none"/>')
    for i, (y, (verb, thing, why)) in enumerate(zip(ys, ROWS)):
        arrive = 1.5 + 1.7 * i + 1.2
        travel = (y - 9) / SPEED
        # the wire runs through to the box; the verb sits on it with its own ground and the dot passes behind that
        out.append(f'<path d="M52.5 {y}.5H150" stroke="{T}" stroke-width="1.5"/>' + dot(f"M52.5 111V{y}.5H150", arrive - travel, travel, A))
        out.append(f'<rect x="76" y="{y - 10}" width="{num(len(verb) * 13 * CELL + 12)}" height="20" fill="{G}"/>' + p.text(82, y + 5, verb, 13, A, 700))
        out.append(box(150, y - 17, 286, 34, p.animate("stroke", [(0, T), (arrive - 0.3, T), (arrive, A), (arrive + 1.3, T)], smooth=True)) + p.text(162, y + 5, thing, 13, T))
        out.append(p.text(452, y + 5, why, 12, T, style="italic"))
    LEAVE = f"M436.5 {ys[0] + 10}H444V{ys[0] + 22}.5H812V{ys[0] + 37}"
    out += [f'<path d="{LEAVE}" stroke="{T}" stroke-width="1.5" stroke-dasharray="4 4" fill="none"/>',
            f'<rect x="752.5" y="{ys[0] + 37}.5" width="120" height="52" rx="8" fill="none" stroke="{T}" stroke-dasharray="4 4"/>',
            p.text(762, ys[0] + 60, "the agents'", 12, T) + p.text(762, ys[0] + 77, "own services", 12, T),
            dot(LEAVE, 3.0, 1.6, A),
            p.text(28, 410, "// hi.ai itself sends nothing about you or your work anywhere", 12, T, style="italic"),
            p.caret(28 + 62 * 12 * CELL + 4, 410, 12, [(0, 0)], (0.2, p.slot - 0.8), blink=(0.2, p.slot - 0.8))]
    return p.svg("How hi.ai works", "The hi-ai server and the window talk over 127.0.0.1 only, both on your computer. The server starts your agents as their own programs, one terminal each, reads their session logs, writes hooks after your yes, makes one git worktree per task and keeps notes in git. The agents talk to their own services as they always do.", out)


def colours(design=None):
    data = json.loads(DESIGNS.read_text())
    lang = next((x for x in data["languages"] if x["id"] == (design or data["default"])), None)
    if lang is None:
        sys.exit("no design " + design + " in web/designs.json")
    palette = data["palettes"][lang["palette"]]
    return palette["ground"]["hex"], palette["ink"]["hex"], palette["signal"]["hex"]


def cycle(kind="hero", seconds=15.0):
    """the six designs of web/designs.json, html first, one after the other, each shown for `seconds`. Every design is the
    whole animated picture (kind: hero or how) on one clock: the loop is the length of the six slots, so every picture
    of the README shows the same design at any moment, and the typing plays from the start of each loop."""
    data = json.loads(DESIGNS.read_text())
    order = [data["default"]] + [x["id"] for x in data["languages"] if x["id"] != data["default"]]
    n, total = len(order), len(order) * seconds
    H = 400 if kind == "hero" else 432
    groups, allowed = [], set()
    for k, design in enumerate(order):
        g, t, a = colours(design)
        allowed |= {g, t, a}
        pic = Picture(g, t, a, total, H, base=k * seconds, slot=seconds, reset=(k + 1) * seconds + 0.6 if k < n - 1 else None)
        inner = (hero(pic) if kind == "hero" else how(pic))
        inner = inner[inner.index(">", inner.index("<svg")) + 1: inner.rindex("</svg>")]
        inner = re.sub(r'<title id="t">.*?</title><desc id="d">.*?</desc>', "", inner)
        # a design fades in over the one before it (later groups lie on top); the last fades out onto the first,
        # which is already back at its start, so the loop closes without a jump
        f, o = 0.5, (k + 1) * seconds
        e = 0.01  # a jump that happens under the design that covers it
        if k == 0:
            frames = [(0, 1), (o + f, 1), (o + f + e, 0), (total - f - e, 0), (total - f, 1), (total, 1)]
        elif k < n - 1:
            frames = [(0, 0), (k * seconds, 0), (k * seconds + f, 1), (o + f, 1), (o + f + e, 0), (total, 0)]
        else:
            frames = [(0, 0), (k * seconds, 0), (k * seconds + f, 1), (total - f, 1), (total, 0)]
        keys = ";".join(frac(t / total) for t, _ in frames)
        vals = ";".join(str(v) for _, v in frames)
        anim = (f'<animate attributeName="opacity" dur="{num(total)}s" repeatCount="indefinite" calcMode="spline" '
                f'keySplines="{";".join([EASE] * (len(frames) - 1))}" keyTimes="{keys}" values="{vals}"/>')
        groups.append(f'<g opacity="{1 if k == 0 else 0}">{anim}{inner}</g>')
    title, desc = (("hi.ai", 'The line fn main() {println!("hello world");} is retyped until it prints "hi.ai". Then two agents work side by side in their own terminals: one builds a change, the other reviews it, the tests pass and the change is merged.')
                   if kind == "hero" else ("How hi.ai works", "The hi-ai server and the window talk over 127.0.0.1 only, both on your computer. The server starts your agents as their own programs, one terminal each, reads their session logs, writes hooks after your yes, makes one git worktree per task and keeps notes in git. The agents talk to their own services as they always do."))
    svg = (f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {W} {H}" width="{W}" height="{H}" role="img" '
           f'font-family="{MONO}" aria-labelledby="t d"><title id="t">{title}</title><desc id="d">{desc} The designs change in turn, html first.</desc>'
           + "".join(groups) + "</svg>")
    found = {c.upper() for c in re.findall(r"#[0-9A-Fa-f]{6}", svg)}
    assert found <= allowed, "a colour not in web/designs.json: " + str(found - allowed)
    return svg


if __name__ == "__main__":
    if sys.argv[1:2] in (["cycle"], ["cycle", "hero"], ["cycle", "how"]):
        print(cycle(sys.argv[2] if len(sys.argv) == 3 else "hero"))
        sys.exit(0)
    if sys.argv[1:2] == ["still"]:
        g, t, a = colours()
        print(hero(Picture(g, t, a, 14.5, 400, still=True)))
        sys.exit(0)
    if len(sys.argv) not in (2, 3) or sys.argv[1] not in ("hero", "how"):
        sys.exit(__doc__)
    g, t, a = colours(sys.argv[2] if len(sys.argv) == 3 else None)
    print(hero(Picture(g, t, a, 14.5, 400)) if sys.argv[1] == "hero" else how(Picture(g, t, a, 12.0, 432)))
