"""Writes the list of agents in README.md from src/catalog.rs, so the page names exactly what the catalogue names:
each agent with a link to its home, its maker and its licence, grouped by how much hi.ai does for it.
The depth is not in the catalogue as a field. It is read from the code: an agent with an arm in keys() has checked
buttons; the three agents in DEEP also have a reader for their session records (src/session.rs, src/budget.rs).
usage: python3 -I tools/readme-agents.py   (rewrites the block between the two agents marks in README.md)"""
import re

START, END = "<!-- agents: written by tools/readme-agents.py -->", "<!-- agents end -->"
# shortcut: this set is kept by hand; upgrade to a catalogue field when a fourth agent gets a session reader
DEEP = {"claude", "agy", "hermes"}
source = open("src/catalog.rs").read()
agents = re.findall(r'\.\.cli\(\s*"([^"]*)",\s*"([^"]*)",\s*(\w+),\s*"([^"]*)",\s*"([^"]*)",\s*"([^"]*)",', source)
assert len(agents) == source.count("..cli("), "an entry of the catalogue is written in a way this script does not read"
keyed = set(re.findall(r'^\s*"(\w+)" => Some\(Keys \{', source, re.M))
assert DEEP <= keyed, "an agent in DEEP has no checked buttons in keys()"
assert keyed <= {b for b, *_ in agents}, "keys() names an agent that is not in the catalogue"

TIERS = [
    ("Session adapters", "Buttons, start modes where the tool has them, and the tokens of every turn read from its session records",
     lambda b, g: b in DEEP),
    ("Checked buttons", "The row of buttons types the keys checked in a named version; the tokens of each turn are not read yet",
     lambda b, g: b in keyed and b not in DEEP),
    ("Catalogue", "hi.ai starts it in a terminal with the install command, sign-in, plan, resume and one-shot commands from the catalogue; no buttons, no token counts",
     lambda b, g: b not in keyed and g != "Shell"),
    ("Shell tools", "Pipes and one-liners for the shell, listed with the same facts; they do not edit a project",
     lambda b, g: g == "Shell"),
]

page = open("README.md").read()
assert f"lists {len(agents)} agents" in page, f"the text above the list still names another count than {len(agents)}"
before, rest = page.split(START)
after = rest.split(END)[1]
block = [START, "<details>", f"<summary>All {len(agents)} agents, grouped by what hi.ai does for each</summary>", ""]
used = 0
for title, what, pick in TIERS:
    rows = [f"| [{n}]({h}) | {m} | {l} |" for b, n, g, m, l, h in agents if pick(b, g)]
    used += len(rows)
    block += [f"**{title} ({len(rows)}).** {what}.", "", "| Agent | Maker | Licence |", "| --- | --- | --- |", *rows, ""]
assert used == len(agents)
block += ["</details>", END]
open("README.md", "w").write(before + "\n".join(block) + after)
print(len(agents), "agents written")
