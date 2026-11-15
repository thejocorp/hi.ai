#!/usr/bin/env python3
"""usage: tools/check-agent-places.py docs/agent-places-proof.md   The proof for the skills and hooks places in
src/catalog.rs: run it before a release and whenever a tool changes its folders. For every row `| agent | field | value | address | quote |` it fetches the address
and passes the row only when the page text contains the value. Only https and only hosts on the list below."""
import re, sys, urllib.request
HOSTS = ("github.com", "raw.githubusercontent.com", "docs.anthropic.com", "code.claude.com", "developers.openai.com",
         "geminicli.com", "antigravity.google", "qwenlm.github.io", "kiro.dev", "docs.github.com", "cursor.com",
         "hermes-agent.nousresearch.com", "opencode.ai", "docs.cline.bot", "kilo.ai", "docs.continue.dev",
         "docs.augmentcode.com", "docs.factory.ai", "aider.chat", "block.github.io", "ampcode.com", "docs.openhands.dev",
         "charm.land", "plandex.ai", "docs.mistral.ai", "moonshotai.github.io", "pi.dev", "docs.kilo.ai")
cache, bad, ok, skipped = {}, 0, 0, 0
def page(url):
    if url not in cache:
        raw = re.sub(r"^https://github\.com/([^/]+/[^/]+)/blob/", r"https://raw.githubusercontent.com/\1/", url)
        try:
            req = urllib.request.Request(raw, headers={"User-Agent": "docs-check"})
            cache[url] = urllib.request.urlopen(req, timeout=20).read(3_000_000).decode("utf-8", "replace")
        except Exception as e:
            cache[url] = "ERROR %s" % str(e)[:60]
    return cache[url]
for line in open(sys.argv[1]):
    cells = [c.strip().strip("`") for c in line.strip().strip("|").split("|")]
    if len(cells) < 4 or cells[1] not in ("rules", "skills", "hooks"):
        continue
    agent, field, value, url = cells[:4]
    if value in ("None", "", "-"):
        skipped += 1; continue
    m = re.match(r"https://([^/]+)/", url + "/")
    if not m or not m.group(1).endswith(HOSTS):
        bad += 1; print("FAIL %s %s: address not https or host not on the list: %s" % (agent, field, url[:70])); continue
    text = page(url)
    core = value.lstrip("~").lstrip("/").replace("*.json", "").rstrip("/")
    if text.startswith("ERROR"):
        bad += 1; print("FAIL %s %s: page did not load (%s): %s" % (agent, field, text[6:], url[:80]))
    elif core in text:
        ok += 1
    else:
        bad += 1; print("FAIL %s %s: the page does not contain %s: %s" % (agent, field, core, url[:80]))
print("passed %d, failed %d, empty on purpose %d" % (ok, bad, skipped))
sys.exit(1 if bad else 0)
