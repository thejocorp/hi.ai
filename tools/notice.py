"""Writes the Rust part of NOTICE.md from the two lock files, through `cargo metadata`, so the page names exactly the
packages hi.ai is built from: first the ones its Cargo.toml files name, with what each is for, then every package of
both lock files with its version, licence and link. The rest of NOTICE.md (web libraries, programs, models) is by hand.
usage: python3 -I tools/notice.py   (rewrites the block between the two crates marks in NOTICE.md)"""
import json, subprocess

START, END = "<!-- crates: written by tools/notice.py -->", "<!-- crates end -->"
TREES = [("server", "Cargo.toml"), ("window", "desktop/window/Cargo.toml")]
# what each package the Cargo.toml files name is for; a new dependency stops this script until it has a line here
PURPOSE = {
    "axum": "the HTTP server and the WebSocket link between a page and its terminal",
    "tokio": "the async runtime for tasks, processes, timers and files",
    "portable-pty": "a real terminal for every agent",
    "futures-util": "streams a model server's answer back through the relay",
    "reqwest": "downloads and calls to model servers",
    "serde": "settings and state as JSON",
    "serde_json": "JSON",
    "ring": "sha256 checks of downloads and the signature of the model list",
    "keyring": "your keys in the system keyring",
    "ksni": "the tray icon on Linux",
    "qrcode": "the code that pairs a phone",
    "tungstenite": "the WebSocket client in the terminal tests, not in the program",
    "tauri": "the optional desktop window",
    "tauri-build": "builds the desktop window",
    "tauri-plugin-single-instance": "a second start of the window hands over to the first",
    "tauri-plugin-window-state": "the window keeps its size and place",
    "tauri-plugin-dialog": "the window's close question",
    "tauri-plugin-opener": "links from the window open in your browser",
    "gtk": "the window's title bar colours on Linux",
    "gdkx11": "the X11 window property KDE reads for the title bar colours",
}


def cell(s):
    return " ".join(str(s).split()).replace("|", "\\|")


def link(p):
    return p.get("repository") or p.get("homepage") or f"https://crates.io/crates/{p['name']}"


packages, direct = {}, {}
for tree, manifest in TREES:
    out = subprocess.run(["cargo", "metadata", "--format-version", "1", "--locked", "--manifest-path", manifest],
                         capture_output=True, text=True, check=True).stdout
    meta = json.loads(out)
    ids = {p["id"]: p for p in meta["packages"]}
    members = set(meta["workspace_members"])
    for p in meta["packages"]:
        if p["id"] not in members:
            packages.setdefault((p["name"], p["version"]), [p, set()])[1].add(tree)
    for node in meta["resolve"]["nodes"]:
        if node["id"] in members:
            for d in node["deps"]:
                p = ids[d["pkg"]]
                direct.setdefault(p["name"], [p, set()])[1].add(tree)

missing = sorted(set(direct) - set(PURPOSE))
assert not missing, f"no PURPOSE line yet for {missing}"
unused = sorted(set(PURPOSE) - set(direct))
assert not unused, f"PURPOSE names packages no Cargo.toml uses: {unused}"
nolicence = sorted(f"{n} {v}" for (n, v), (p, _) in packages.items() if not p.get("license"))
assert not nolicence, f"no licence field: {nolicence}"

both = lambda trees: " and ".join(t for t, _ in TREES if t in trees)
block = [START, "", "### Rust packages hi.ai names in its Cargo.toml files", ""]
block += [f"- [{n}]({link(p)}) {p['version']}, {cell(p['license'])}: {PURPOSE[n]} ({both(t)})." for n, (p, t) in sorted(direct.items())]
block += ["", f"### All {len(packages)} Rust packages in Cargo.lock and desktop/window/Cargo.lock", "",
          "The lock files hold the packages of every platform, so some are used only on Windows or macOS.", "",
          "<details>", f"<summary>Name, version, licence and the lock file that holds it</summary>", "",
          "| Package | Version | Licence | Lock file |", "| --- | --- | --- | --- |"]
block += [f"| [{n}]({link(p)}) | {v} | {cell(p['license'])} | {both(t)} |" for (n, v), (p, t) in sorted(packages.items())]
block += ["", "</details>", "", END]

page = open("NOTICE.md").read()
before, rest = page.split(START)
after = rest.split(END)[1]
open("NOTICE.md", "w").write(before + "\n".join(block) + after)
print(len(direct), "direct packages,", len(packages), "packages in all written")
