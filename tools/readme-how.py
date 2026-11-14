"""Draws the "How it works" picture of the README: the window talks to the hi-ai server on this computer only, and
the server does five things with what is already there. One picture per mode, in that mode's three colours
(web/ui.css), every other shade mixed from them as there. The dots move by SMIL inside the file: no script, no font
file, no outside address.
usage: python3 -I tools/readme-how.py dark > docs/how-dark.svg ; python3 -I tools/readme-how.py light > docs/how-light.svg"""
import sys

LIGHT = sys.argv[1:] == ["light"]
GROUND, BLUE, RED = ("#03203D", "#639CC5", "#EB2F33") if LIGHT else ("#090401", "#BEDEF3", "#CF2F2F")
LINE_MIX, PUNCT_MIX = (26, 68) if LIGHT else (22, 45)
T = 12.0  # seconds for one loop
W, H = 880, 432
MONO = "ui-monospace,SFMono-Regular,'DejaVu Sans Mono',Menlo,Consolas,monospace"


def mix(a, percent, b):
    ca, cb = [int(a[i:i + 2], 16) for i in (1, 3, 5)], [int(b[i:i + 2], 16) for i in (1, 3, 5)]
    return "#%02X%02X%02X" % tuple(round(x * percent / 100 + y * (100 - percent) / 100) for x, y in zip(ca, cb))


PANEL, LINE, TEXT, PUNCT = mix(BLUE, 8, GROUND), mix(BLUE, LINE_MIX, GROUND), mix(BLUE, 14, "#FFFFFF"), mix(BLUE, PUNCT_MIX, GROUND)


def num(v):
    return ("%.3f" % v).rstrip("0").rstrip(".")


def anim(attr, frames):
    """one value over the whole loop: frames are (second, value), the value holds until the next frame"""
    frames = [(0, frames[0][1])] + frames if frames[0][0] > 0 else frames
    times, values = ";".join(num(t / T) for t, _ in frames), ";".join(str(v) for _, v in frames)
    return f'<animate attributeName="{attr}" dur="{num(T)}s" repeatCount="indefinite" calcMode="discrete" keyTimes="{times}" values="{values}"/>'


def text(x, y, s, size, fill, weight=400):
    width = num(len(s) * size * 0.6)  # every letter gets the same step, whatever monospace font the reader has
    s = s.replace(" ", " ").replace("&", "&amp;")
    return f'<text x="{num(x)}" y="{num(y)}" font-size="{num(size)}" font-weight="{weight}" fill="{fill}" textLength="{width}">{s}</text>'


def box(x, y, w, h, extra="", inner=""):
    return f'<rect x="{x}.5" y="{y}.5" width="{w}" height="{h}" rx="8" fill="{PANEL}" stroke="{LINE}"{extra}>{inner}</rect>'


def dot(path, start, seconds, fill):
    """a dot that runs along the path once per loop, from `start` for `seconds`, and is not there otherwise"""
    a, b = num(start / T), num((start + seconds) / T)
    move = f'<animateMotion dur="{num(T)}s" repeatCount="indefinite" calcMode="linear" keyTimes="0;{a};{b};1" keyPoints="0;0;1;1" path="{path}"/>'
    return f'<circle r="3.2" fill="{fill}" opacity="0">{anim("opacity", [(0, 0), (start, 1), (start + seconds, 0)])}{move}</circle>'


out = [f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {W} {H}" width="{W}" height="{H}" role="img" font-family="{MONO}">',
       # the dots are the only thing that moves; a reader who asked for less motion gets the same picture without them
       '<title>How hi.ai works</title><style>@media (prefers-reduced-motion:reduce){circle{display:none}}</style>',
       f'<rect width="{W}" height="{H}" rx="12" fill="{GROUND}"/>']

# everything inside this frame is on the person's own computer
out.append(f'<rect x="6.5" y="18.5" width="724" height="404" rx="10" fill="none" stroke="{LINE}"/>')
out.append(f'<rect x="18" y="11" width="96" height="15" fill="{GROUND}"/>' + text(24, 22, "your computer", 10.5, BLUE))

# the server and the window, and the only way between them
out.append(box(28, 44, 248, 62) + text(42, 71, "hi-ai", 15, RED, 700) + text(42, 91, "one program, written in Rust", 10.5, BLUE))
out.append(box(440, 44, 270, 62) + text(454, 71, "the window", 15, TEXT, 600) + text(454, 91, "or any browser on this computer", 10.5, BLUE))
out.append(f'<path d="M277 75.5H440" stroke="{LINE}" stroke-width="1.5"/>' + text(314, 66, "127.0.0.1 only", 10.5, PUNCT))
out.append(dot("M440 75.5H277", 0.3, 1.0, BLUE) + dot("M277 75.5H440", 10.6, 1.0, BLUE))

# what the server does with what is already on the computer, one row each
ROWS = [("starts", "your agents, one terminal each", "// the real programs, as installed"),
        ("reads", "their session logs", "// tokens, turn by turn"),
        ("writes", "hooks, after your yes", "// rules that hold"),
        ("makes", "one git worktree per task", "// review, then merge"),
        ("keeps", "notes in git", "// one memory for every agent")]
ys = [150 + 52 * i for i in range(len(ROWS))]
SPEED = 260  # pixels a second, so a dot on a long way is no faster than one on a short way
out.append(f'<path d="M52.5 107V{ys[-1]}.5" stroke="{LINE}" stroke-width="1.5" fill="none"/>')
for i, (y, (verb, thing, why)) in enumerate(zip(ys, ROWS)):
    arrive = 1.5 + 1.7 * i + 1.2
    travel = (y - 9) / SPEED  # the way down from the server and across to the box, in seconds
    # the wire runs through to the box and the verb sits on it with its own ground; the dot is drawn before that
    # ground, so it passes behind the word and never across its letters
    out.append(f'<path d="M52.5 {y}.5H150" stroke="{LINE}" stroke-width="1.5"/>' + dot(f"M52.5 107V{y}.5H150", arrive - travel, travel, BLUE))
    out.append(f'<rect x="78" y="{y - 9}" width="{num(len(verb) * 7.5 + 12)}" height="18" fill="{GROUND}"/>' + text(84, y + 4, verb, 12.5, BLUE))
    out.append(box(150, y - 17, 286, 34, inner=anim("stroke", [(0, LINE), (arrive, BLUE), (arrive + 1.3, LINE)])) + text(162, y + 4, thing, 12.5, TEXT))
    out.append(text(452, y + 4, why, 11.5, PUNCT))

# the agents talk to their own services as they always do: the one line that leaves the computer, and not hi.ai's
LEAVE = f"M436.5 {ys[0] + 10}H444V{ys[0] + 22}.5H812V{ys[0] + 37}"
out.append(f'<path d="{LEAVE}" stroke="{LINE}" stroke-width="1.5" stroke-dasharray="4 4" fill="none"/>')
out.append(f'<rect x="752.5" y="{ys[0] + 37}.5" width="120" height="50" rx="8" fill="none" stroke="{LINE}" stroke-dasharray="4 4"/>')
out.append(text(764, ys[0] + 58, "the agents'", 11, TEXT) + text(764, ys[0] + 74, "own services", 11, TEXT))
out.append(dot(LEAVE, 3.0, 1.6, RED))

out.append(text(28, 409, "// hi.ai itself sends nothing about you or your work anywhere", 11.5, PUNCT))
out.append("</svg>")
print("".join(out))
