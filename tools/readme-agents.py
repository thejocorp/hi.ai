"""Writes the list of agents in README.md from src/catalog.rs, so the page names exactly what the catalogue names:
each agent with a link to its home, its maker and its licence.
usage: python3 -I tools/readme-agents.py   (rewrites the block between the two agents marks in README.md)"""
import re

START, END = "<!-- agents: written by tools/readme-agents.py -->", "<!-- agents end -->"
source = open("src/catalog.rs").read()
agents = re.findall(r'\.\.cli\(\s*"[^"]*",\s*"([^"]*)",\s*\w+,\s*"([^"]*)",\s*"([^"]*)",\s*"([^"]*)",', source)
assert len(agents) == source.count("..cli("), "an entry of the catalogue is written in a way this script does not read"

page = open("README.md").read()
assert f"lists {len(agents)} agents" in page, f"the text above the list still names another count than {len(agents)}"
before, rest = page.split(START)
after = rest.split(END)[1]
rows = [f"| [{name}]({home}) | {maker} | {licence} |" for name, maker, licence, home in agents]
block = [START, "<details>", f"<summary>All {len(agents)} agents, with maker and licence</summary>", "", "| Agent | Maker | Licence |", "| --- | --- | --- |", *rows, "", "</details>", END]
open("README.md", "w").write(before + "\n".join(block) + after)
print(len(agents), "agents written")
