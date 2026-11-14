"""Draws the animated header of the README: the line fn main() {println!("hello world");} is retyped as "hi ai",
then the app shows two agents at work side by side, one building and one reviewing, until the tests pass.
One picture per mode, in that mode's three colours (web/ui.css); every other shade is mixed from them as there.
The animation is SMIL inside the file, which is what a README shows; no script, no font file, no outside address.
usage: python3 -I tools/readme-art.py dark > docs/hero-dark.svg ; python3 -I tools/readme-art.py light > docs/hero-light.svg"""
import sys

LIGHT = sys.argv[1:] == ["light"]
GROUND, BLUE, RED = ("#03203D", "#639CC5", "#EB2F33") if LIGHT else ("#090401", "#BEDEF3", "#CF2F2F")
LINE_MIX, PUNCT_MIX = (26, 68) if LIGHT else (22, 45)
T = 20.0  # seconds for one loop
W, H = 880, 400
MONO = "ui-monospace,SFMono-Regular,'DejaVu Sans Mono',Menlo,Consolas,monospace"


def mix(a, percent, b):
    ca, cb = [int(a[i:i + 2], 16) for i in (1, 3, 5)], [int(b[i:i + 2], 16) for i in (1, 3, 5)]
    return "#%02X%02X%02X" % tuple(round(x * percent / 100 + y * (100 - percent) / 100) for x, y in zip(ca, cb))


PANEL, LINE, TEXT, PUNCT = mix(BLUE, 8, GROUND), mix(BLUE, LINE_MIX, GROUND), mix(BLUE, 14, "#FFFFFF"), mix(BLUE, PUNCT_MIX, GROUND)
ids = iter(range(1000))


def num(v):
    return ("%.3f" % v).rstrip("0").rstrip(".")


def anim(attr, frames, discrete=True):
    """one value over the whole loop: frames are (second, value), the value holds until the next frame"""
    frames = sorted(frames)
    if frames[0][0] > 0:
        frames.insert(0, (0, frames[0][1]))
    times = ";".join(num(t / T) for t, _ in frames)
    values = ";".join(str(v) for _, v in frames)
    mode = ' calcMode="discrete"' if discrete else ""
    return f'<animate attributeName="{attr}" dur="{num(T)}s" repeatCount="indefinite"{mode} keyTimes="{times}" values="{values}"/>'


def fade(at, out=T - 0.8, ramp=0.35):
    """nothing until `at`, then there until the picture fades out before the loop starts again"""
    assert at + ramp < out, "the loop is too short for this line"
    return anim("opacity", [(0, 0), (at, 0), (at + ramp, 1), (out, 1), (out + 0.5, 0), (T, 0)], discrete=False)


def text(x, y, s, size, fill, weight=400, extra=""):
    cell = size * 0.6  # every letter gets the same step, whatever monospace font the reader has
    width = num(len(s) * cell)
    s = s.replace(" ", " ").replace("&", "&amp;")
    return f'<text x="{num(x)}" y="{num(y)}" font-size="{num(size)}" font-weight="{weight}" fill="{fill}" textLength="{width}"{extra}>{s}</text>'


def typed(x, y, s, size, fill, start, per_second, weight=400, erase=None):
    """a line that types itself letter by letter; with erase=(second, per_second) it is deleted again"""
    cell, n, i = size * 0.6, len(s), next(ids)
    frames = [(0, 0)] + [(start + k / per_second, num((k + 1) * cell)) for k in range(n)]
    end = start + n / per_second
    if erase:
        frames += [(erase[0] + k / erase[1], num((n - 1 - k) * cell)) for k in range(n)]
        end = erase[0] + n / erase[1]
    clip = f'<clipPath id="c{i}"><rect x="{num(x)}" y="{num(y - size)}" width="0" height="{num(size * 1.4)}">{anim("width", frames)}</rect></clipPath>'
    return clip + text(x, y, s, size, fill, weight, f' clip-path="url(#c{i})"'), end


def caret(x, y, size, moves, shown):
    """the red block that leads the typing: moves are (second, letters typed so far)"""
    cell = size * 0.6
    xs = anim("x", [(t, num(x + k * cell)) for t, k in moves])
    seen = anim("opacity", [(0, 0), (shown[0], 1), (shown[1], 0)])
    return f'<rect x="{num(x)}" y="{num(y - size * 0.86)}" width="{num(cell)}" height="{num(size * 1.1)}" fill="{RED}" opacity="0">{xs}{seen}</rect>'


def steps(start, n, per_second, first=0):
    return [(start + k / per_second, first + k + 1) for k in range(n)]


out = [f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {W} {H}" width="{W}" height="{H}" role="img" font-family="{MONO}" aria-labelledby="t d">',
       '<title id="t">hi.ai</title>',
       '<desc id="d">The line fn main() {println!("hello world");} is retyped until it prints "hi ai". Then two agents work side by side in their own terminals: one builds a change, the other reviews it, the tests pass and the change is merged.</desc>',
       f'<rect width="{W}" height="{H}" rx="14" fill="{GROUND}"/><rect x=".5" y=".5" width="{W - 1}" height="{H - 1}" rx="13.5" fill="none" stroke="{LINE}"/>']

# the title line, typed like the logo: code in blue, the string in red
X, Y, S = 28, 42, 21
head, t1 = typed(X, Y, 'fn main() {println!("', S, BLUE, 0.5, 14)
hello, t2 = typed(X + 21 * S * 0.6, Y, "hello world", S, RED, t1, 12, erase=(t1 + 1.7, 22))
name, t3 = typed(X + 21 * S * 0.6, Y, "hi ai", S, RED, t2 + 0.12, 10, weight=700)
tail, t4 = typed(X + 26 * S * 0.6, Y, '");}', S, BLUE, t3 + 0.1, 14)
moves = steps(0.5, 21, 14) + steps(t1, 11, 12, 21) + [(t1 + 1.7 + k / 22, 31 - k) for k in range(11)] + steps(t2 + 0.12, 5, 10, 21) + steps(t3 + 0.1, 4, 14, 26)
out += [head, hello, name, tail, caret(X, Y, S, [(0, 0)] + moves, (0.2, t4 + 0.5))]

# the app under it, as the real window is laid out: the menu, two terminals, three facts, the status line
APP = t4 + 0.4
out.append(f'<g opacity="0">{fade(APP)}')
out.append(f'<path d="M0 64.5H{W}M170.5 64.5V376M0 376.5H{W}" stroke="{LINE}" fill="none"/>')
out.append(f'<rect x="10" y="97" width="150" height="24" rx="6" fill="{PANEL}"/>')
y = 90
for group, items in [("work", ["Cockpit", "Plan & Board", "Graph Canvas", "Research"]), ("harness", ["Brain & Context", "Skills & Hooks"]), ("system", ["CLI Agents", "Setup"])]:
    out.append(text(20, y, "mod", 10.5, BLUE) + text(20 + 4 * 6.3, y, group, 10.5, TEXT))
    for item in items:
        y += 24
        out.append(text(20, y, item, 11.5, TEXT if item == "Cockpit" else BLUE))
    y += 34

P1, P2, PY, PW, PH = 186, 531, 80, 333, 222
SAY = 12.5
for px, who in [(P1, "builder"), (P2, "reviewer")]:
    out.append(f'<rect x="{px}.5" y="{PY}.5" width="{PW}" height="{PH}" rx="10" fill="{GROUND}" stroke="{LINE}"/><path d="M{px} {PY + 30}.5h{PW + 1}" stroke="{LINE}"/>')
    out.append(text(px + 14, PY + 20, f"{who} · wt-login", 11, BLUE))
    out.append(f'<rect x="{px + PW - 104}" y="{PY + 14}" width="60" height="4" rx="2" fill="{LINE}"/><rect x="{px + PW - 80}" y="{PY + 11}" width="1" height="10" fill="{PUNCT}"/>')
A0 = APP + 0.9
ask1, a1 = typed(P1 + 14, PY + 56, "> add a rate limit to login", SAY, TEXT, A0, 17)
B0 = a1 + 3.2
ask2, b1 = typed(P2 + 14, PY + 56, "> review the change in wt-login", SAY, TEXT, B0, 19)
out += [ask1, ask2]
out.append(caret(P1 + 14, PY + 56, SAY, [(0, 0)] + steps(A0, 27, 17), (A0 - 0.3, a1 + 0.4)))
out.append(caret(P2 + 14, PY + 56, SAY, [(0, 0)] + steps(B0, 31, 19), (B0 - 0.3, b1 + 0.4)))
# the context each agent has used, with the mark at 40 %
out.append(f'<rect x="{P1 + PW - 104}" y="{PY + 14}" width="0" height="4" rx="2" fill="{BLUE}">{anim("width", [(0, 0), (a1, 0), (a1 + 2.3, 14.4), (T, 14.4)], discrete=False)}</rect>')
out.append(f'<g opacity="0">{fade(a1 + 2.3)}{text(P1 + PW - 36, PY + 20, "24 %", 10.5, BLUE)}</g>')
out.append(f'<rect x="{P2 + PW - 104}" y="{PY + 14}" width="0" height="4" rx="2" fill="{BLUE}">{anim("width", [(0, 0), (b1, 0), (b1 + 1.2, 5.4), (T, 5.4)], discrete=False)}</rect>')
out.append(f'<g opacity="0">{fade(b1 + 1.2)}{text(P2 + PW - 36, PY + 20, " 9 %", 10.5, BLUE)}</g>')
said = [(P1, 0, a1 + 0.3, "  reads src/auth.rs", BLUE), (P1, 1, a1 + 0.9, "  edits src/auth.rs   +34 -12", BLUE), (P1, 2, a1 + 1.6, "  runs cargo test", BLUE), (P1, 3, a1 + 2.3, "  191 passed", TEXT),
        (P2, 0, b1 + 0.3, "  reads the diff", BLUE), (P2, 1, b1 + 0.9, "  1 finding   src/auth.rs:42", TEXT),
        (P1, 4, b1 + 1.6, "  fixes it, tests again", BLUE), (P1, 5, b1 + 2.3, "  192 passed", TEXT), (P2, 2, b1 + 2.9, "  no findings left", BLUE)]
for px, row, at, line, colour in said:
    out.append(f'<g opacity="0">{fade(at, ramp=0.2)}{text(px + 14, PY + 78 + row * 22, line, SAY, colour)}</g>')
DONE = b1 + 3.4

# three facts the app shows next to the terminals
CY = 318
for cx, cw, label, value in [(186, 210, "START LOAD", "50,515 tokens"), (408, 210, "BRAIN", "3 notes · 412 tokens")]:
    out.append(f'<rect x="{cx}.5" y="{CY}.5" width="{cw}" height="44" rx="8" fill="{PANEL}" stroke="{LINE}"/>' + text(cx + 12, CY + 17, label, 9, BLUE) + text(cx + 12, CY + 34, value, 12, TEXT))
out.append(f'<rect x="630.5" y="{CY}.5" width="234" height="44" rx="8" fill="{PANEL}" stroke="{LINE}">{anim("stroke", [(0, LINE), (DONE, BLUE)])}</rect>' + text(642, CY + 17, "PROOF", 9, BLUE))
out.append(f'<g>{anim("opacity", [(0, 1), (DONE, 0)])}{text(642, CY + 34, "waiting for the tests", 12, PUNCT)}</g>')
out.append(f'<g opacity="0">{anim("opacity", [(0, 0), (DONE, 1)])}{text(642, CY + 34, "tests pass · merged into main", 12, TEXT)}</g>')

# the status line, with the moon of dark mode or the sun of light mode
SY = 392
out.append(f'<circle cx="24" cy="{SY - 4}" r="3.5" fill="{RED}">{anim("fill", [(0, PUNCT), (A0, RED), (DONE, PUNCT)])}</circle>')
out.append(f'<g>{anim("opacity", [(0, 1), (A0, 0), (DONE, 1)])}{text(36, SY, "idle", 10.5, BLUE)}</g>')
out.append(f'<g opacity="0">{anim("opacity", [(0, 0), (A0, 1), (B0, 0)])}{text(36, SY, "1 running", 10.5, TEXT)}</g>')
out.append(f'<g opacity="0">{anim("opacity", [(0, 0), (B0, 1), (DONE, 0)])}{text(36, SY, "2 running", 10.5, TEXT)}</g>')
out.append(text(126, SY, "brain: vault", 10.5, BLUE) + text(W - 20 - 12 * 6.3, SY, "hi.ai v0.1.0", 10.5, BLUE))
ICON = '<circle cx="8" cy="8" r="3"/><path d="M8 1.4v1.7M8 12.9v1.7M1.4 8h1.7M12.9 8h1.7M3.3 3.3l1.2 1.2M11.5 11.5l1.2 1.2M3.3 12.7l1.2-1.2M11.5 4.5l1.2-1.2"/>' if LIGHT else '<path d="M13.6 9.3A5.8 5.8 0 1 1 6.7 2.4a4.6 4.6 0 0 0 6.9 6.9z"/>'
out.append(f'<g transform="translate({W - 20 - 12 * 6.3 - 26} {SY - 10}) scale(.8)" fill="none" stroke="{BLUE}" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round">{ICON}</g>')
out.append("</g></svg>")
print("".join(out))
