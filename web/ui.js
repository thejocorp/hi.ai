// The status bar on every page, like an editor's status line: running tasks, the brain, the version.
(() => {
  const bar = document.createElement('footer');
  bar.className = 'status';
  bar.innerHTML = '<span class="run"><i></i><b>idle</b></span><span class="brain"></span><span class="ver">hi.ai v__VERSION__</span>';
  document.body.append(bar);
  const run = bar.querySelector('.run'), brain = bar.querySelector('.brain');
  fetch('/graph').then(r => r.json()).then(r => { brain.textContent = 'brain: ' + r.brain; }).catch(() => {});
  const tick = () => fetch('/board.json').then(r => r.json()).then(b => {
    menuTerms(b.cards || []);
    const n = (b.cards || []).filter(c => c.column === 'running').length;
    run.classList.toggle('on', n > 0);
    run.querySelector('b').textContent = n ? n + ' running' : 'idle';
  }).catch(() => {});
  tick();
  setInterval(() => { if (!document.hidden) tick(); }, 5000);

  // the project and worktree every page works in, in the card on top of the menu (S72); the board and Cockpit follow it
  const sw = document.querySelector('header.top .switch');
  if (sw) fetch('/projects.json').then(r => r.ok ? r.json() : null).then(d => {
    if (!d) return;
    const opt = (v, t) => Object.assign(document.createElement('option'), { value: v, textContent: t });
    const pick = (label, sel) => { const l = document.createElement('label'); l.append(Object.assign(document.createElement('span'), { textContent: label }), sel); sw.insertBefore(l, sw.querySelector('.manage')); };
    const set = body => fetch('/projects/current', { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify(body) }).then(() => location.reload());
    const ps = document.createElement('select');
    ps.append(opt('', 'All projects'), ...d.projects.map(p => opt(p.id, p.name)));
    ps.value = d.current || '';
    ps.onchange = () => set({ id: ps.value });
    pick('project', ps);
    if (d.here && d.worktrees.length > 1) {
      const ws = document.createElement('select');
      ws.append(...d.worktrees.map((w, i) => opt(i ? w.folder : '', w.branch || w.folder.split('/').pop())));
      ws.value = d.here.worktree || '';
      ws.onchange = () => set({ id: d.current, folder: ws.value });
      pick('worktree', ws);
    }
  }).catch(() => {});
})();

// Live badges in the menu (S72), from real data only: terminals that run and wait, the focused pane's context,
// agents ready, and Setup while something needed is missing
function badge(href, text, red, hint, dot) {
  const a = document.querySelector('header.top nav a[href="' + href + '"]');
  if (!a) return;
  let b = a.querySelector('.badge');
  if (!text) { if (b) b.remove(); return; }
  if (!b) { b = document.createElement('span'); a.append(b); }
  b.className = 'badge' + (red ? ' act' : '');
  b.replaceChildren(text, Object.assign(document.createElement('span'), { className: 'vh', textContent: hint ? ' ' + hint : '' }));
  if (dot) b.append(Object.assign(document.createElement('i'), { title: dot }));
}
function menuTerms(cards) {
  const live = cards.filter(c => c.live), waits = live.filter(c => (c.questions || []).length).length;
  badge('/idea', live.length ? String(live.length) : '', false, (live.length === 1 ? 'terminal runs' : 'terminals run') + (waits ? ', ' + waits + ' waiting for you' : ''), waits ? waits + ' waiting for you' : '');
  // the pane Cockpit had in focus last, the same share it shows over that pane
  let id = null; try { id = JSON.parse(localStorage.getItem('hi.ai.ws.tab')); } catch { /* private window */ }
  const c = live.find(c => c.id === id);
  if (!c) { badge('/brain', ''); return; }
  fetch('/board/' + c.id + '/session.json').then(r => r.json()).then(s => {
    const used = s && !s.none && !s.error ? s.context_now : 0;
    badge('/brain', used ? Math.round(used / (/1m/i.test(c.agent) ? 1e6 : 2e5) * 100) + ' %' : '', false, 'context of the focused terminal');
  }).catch(() => {});
}
Promise.all(['/catalog.json', '/setup/connections.json'].map(u => fetch(u).then(r => r.ok ? r.json() : null).catch(() => null))).then(([cat, con]) => {
  const n = cat ? cat.agents.filter(a => a.installed).length : null;
  if (n !== null) badge('/agents', n ? n + ' ready' : 'none', !n, n ? '' : 'no agent installed');
  if (n !== null && con) badge('/setup', !n || !con.choices.length ? 'action' : '', true, 'something needed is missing');
});

// a new install with no model yet: one line under the title that leads to Get started
if (location.pathname !== '/setup') fetch('/setup/connections.json').then(r => r.ok ? r.json() : null).then(d => {
  if (!d || d.choices.length || !document.querySelector('main')) return;
  const p = Object.assign(document.createElement('p'), { className: 'firstrun' });
  p.append('hi.ai has no model to think with yet. ', Object.assign(document.createElement('a'), { href: '/setup#start', textContent: 'Get started' }), ' takes a few minutes: a subscription agent, an API key or a model on this computer.');
  document.querySelector('main').prepend(p);
}).catch(() => {});

// the guide on every page, with its switch in the title bar, and the terminal drawer
document.head.append(Object.assign(document.createElement('script'), { src: '/guide.js', defer: true }));
document.head.append(Object.assign(document.createElement('script'), { src: '/drawer.js', defer: true }));
