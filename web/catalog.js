// The directory of command line agents (/catalog.json), drawn on the Agents and Setup pages.
// agentDirectory(box, {install}) : install(agent, askBox, button) is given on Setup only; there an install runs in its terminal after a yes.
(function () {
  const GROUPS = [['maker', 'Coding agents by the model makers'], ['open', 'Open and bring-your-own-key agents'], ['shell', 'Shell helpers (pipes and one-liners, they do not edit a repo)']];
  const mk = (tag, cls, text) => { const e = document.createElement(tag); if (cls) e.className = cls; if (text != null) e.textContent = text; return e; };
  const css = `.dir h3{margin:18px 0 6px;font:500 13px var(--mono);color:var(--dim);letter-spacing:.04em}
.dir ul{list-style:none;margin:0;padding:0}
.dir li{display:grid;grid-template-columns:minmax(0,1fr) auto;gap:4px 14px;padding:12px 0;border-top:1px solid var(--line)}
.dir .nm{font:500 15px var(--mono)}.dir .nm small{font:12px var(--mono);color:var(--dim);margin-left:8px}
.dir .st{font:12px var(--mono);align-self:start;padding:2px 8px;border-radius:999px;border:1px solid var(--line);color:var(--dim)}
.dir .st.on{border-color:var(--accent);color:var(--text)}
.dir .best{grid-column:1/-1;font-size:14px;line-height:1.45}
.dir .note{grid-column:1/-1;font-size:13px;color:var(--dim);font-style:italic;margin:0}
.dir .cmds{grid-column:1/-1;display:flex;flex-wrap:wrap;gap:6px}
.dir button{color:var(--text);background:transparent;border:1px solid var(--line);border-radius:8px;cursor:pointer}
.dir .cmds button,.dir .act button:not(.go){font:12px var(--mono);padding:3px 9px;max-width:100%;overflow-wrap:anywhere;text-align:left}
.dir button:hover{border-color:var(--accent)}.dir button.go{border-color:var(--live)}
.dir .act{grid-column:1/-1;display:flex;gap:10px;flex-wrap:wrap;align-items:center;font-size:13px}
.dir .act a{color:var(--accent)}
.dir .ask{grid-column:1/-1}
.dir .retired{font-size:13px;color:var(--dim);margin-top:14px}`;
  if (!document.getElementById('dir-css')) { const st = mk('style'); st.id = 'dir-css'; st.textContent = css; document.head.append(st); }

  window.agentDirectory = async function (box, opts) {
    opts = opts || {};
    let d;
    try { d = await (await fetch('/catalog.json')).json(); } catch { box.replaceChildren(mk('p', 'sub', 'The list of agents could not load.')); return; }
    const status = mk('p', 'sub', ''); status.setAttribute('role', 'status');
    const copy = async t => { try { await navigator.clipboard.writeText(t); status.textContent = 'Copied: ' + t; } catch { status.textContent = t; } };
    const chip = (label, cmd) => { const b = mk('button', '', label + cmd); b.type = 'button'; b.title = 'Copy ' + cmd; b.onclick = () => copy(cmd); return b; };
    const n = d.agents.filter(a => a.installed).length;
    const root = mk('div', 'dir');
    root.append(mk('p', 'sub', d.agents.length + ' agents, ' + n + ' installed on this computer. Install commands are for ' + d.system + '. Facts from each tool\'s own docs, checked ' + d.checked + '.'), status);
    for (const [g, title] of GROUPS) {
      const list = d.agents.filter(a => a.group === g).sort((a, b) => (b.installed - a.installed) || a.name.localeCompare(b.name));
      if (!list.length) continue;
      const ul = mk('ul');
      for (const a of list) {
        const li = mk('li'), nm = mk('div', 'nm', a.name); nm.append(mk('small', '', a.bin + ' · ' + a.maker + ' · ' + a.licence));
        const st = mk('span', 'st' + (a.installed ? ' on' : ''), a.installed ? 'installed' : 'not installed'); if (a.path) st.title = a.path;
        li.append(nm, st, mk('div', 'best', a.best));
        if (a.note) li.append(mk('div', 'note', a.note));
        const cmds = mk('div', 'cmds');
        [['one-shot: ', a.oneshot], ['plan first: ', a.plan], ['resume: ', a.resume], ['rules file: ', a.rules]].forEach(([l, c]) => { if (c) cmds.append(chip(l, c)); });
        if (cmds.children.length) li.append(cmds);
        const act = mk('div', 'act'), link = mk('a', '', 'Repo and docs'); link.href = a.repo; link.target = '_blank'; link.rel = 'noopener noreferrer'; act.append(link);
        const ask = mk('div', 'ask'); ask.hidden = true;
        if (a.install) {
          act.append(chip('install: ', a.install));
          if (opts.install && !a.installed) { const b = mk('button', 'go', 'Install'); b.type = 'button'; b.onclick = () => opts.install(a, ask, b); act.append(b); }
        } else act.append(mk('span', 'sub', 'No install command confirmed for this system; see its docs.'));
        li.append(act, ask); ul.append(li);
      }
      root.append(mk('h3', '', title), ul);
    }
    if (d.retired && d.retired.length) root.append(mk('p', 'retired', 'Retired: ' + d.retired.map(r => r.name + ' (' + r.note + ')').join('; ') + '.'));
    box.replaceChildren(root);
  };
})();
