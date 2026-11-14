// The status bar on every page, like an editor's status line: running tasks, the brain, the version.
(() => {
  const bar = document.createElement('footer');
  bar.className = 'status';
  bar.innerHTML = '<span class="run"><i></i><b>idle</b></span><span class="brain"></span><span class="ver">hi.ai v__VERSION__</span>';
  document.body.append(bar);
  const run = bar.querySelector('.run'), brain = bar.querySelector('.brain');
  // the two looks (S74): the server keeps the pick, so every page and the window agree; a reload shows it everywhere
  const light = document.documentElement.dataset.theme === 'light';
  // no words: a sun in light mode, a moon in dark mode; the icon shows the mode you are in, a click takes the other
  const SUN = '<circle cx="8" cy="8" r="3"/><path d="M8 1.4v1.7M8 12.9v1.7M1.4 8h1.7M12.9 8h1.7M3.3 3.3l1.2 1.2M11.5 11.5l1.2 1.2M3.3 12.7l1.2-1.2M11.5 4.5l1.2-1.2"/>';
  const MOON = '<path d="M13.6 9.3A5.8 5.8 0 1 1 6.7 2.4a4.6 4.6 0 0 0 6.9 6.9z"/>';
  const mode = Object.assign(document.createElement('button'), { type: 'button', className: 'mode', title: (light ? 'Light' : 'Dark') + ' mode. Click for ' + (light ? 'dark' : 'light') + ' mode.' });
  mode.setAttribute('aria-label', mode.title);
  mode.innerHTML = '<svg viewBox="0 0 16 16" width="14" height="14" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">' + (light ? SUN : MOON) + '</svg>';
  mode.onclick = () => fetch('/look', { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify({ mode: light ? 'dark' : 'light' }) }).then(r => { if (r.ok) location.reload(); });
  bar.insertBefore(mode, bar.querySelector('.ver'));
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
  // draw is also called by the projects page after an add, switch or remove, so the rail never shows a stale list
  const draw = d => {
    if (!d) return;
    sw.querySelectorAll('label').forEach(l => l.remove());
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
  };
  if (sw) { window.hiaiSwitch = draw; fetch('/projects.json').then(r => r.ok ? r.json() : null).then(draw).catch(() => {}); }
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

// One yes or no question for every page. The window's own native question answers with a Promise, which always reads
// as yes, so pages never use it; tools/check-pages.js fails on it. Resolves true or false.
// Escape is no; a destroying question (o.danger) starts on No and gives Yes the red accent.
window.hiaiAsk = (text, o = {}) => new Promise(res => {
  const d = document.createElement('dialog'), mk = (t, fn, cls) => Object.assign(document.createElement('button'), { type: 'button', textContent: t, className: cls || '', onclick: fn });
  const back = document.activeElement, done = v => { d.close(); d.remove(); if (back && back.focus) back.focus(); res(v); };
  const no = mk(o.no || 'No', () => done(false)), yes = mk(o.yes || 'Yes', () => done(true), o.danger ? 'danger' : '');
  d.className = 'ask'; d.setAttribute('aria-label', text);
  d.append(Object.assign(document.createElement('p'), { textContent: text }), Object.assign(document.createElement('div'), { className: 'askbar' }));
  d.lastChild.append(yes, no);
  d.addEventListener('cancel', e => { e.preventDefault(); done(false); });
  document.body.append(d); d.showModal(); (o.danger ? no : yes).focus();
});

// An enhance button at a field where the person writes prose for a model or an agent. A click sends the text and the area
// (what the text is for) to the writer set up in Setup; the field then holds the better text and the button undoes it.
// Mark a field in the page with data-enhance="area", or call hiaiEnhance(field, 'area') for a field a script makes: the
// call returns the wrapper to put where the field went. Areas live in src/idea.rs. Not for names, folders, addresses or numbers.
(() => {
  const SPARK = '<path d="M8 1.6l1.5 4.9 4.9 1.5-4.9 1.5L8 14.4l-1.5-4.9L1.6 8l4.9-1.5z"/>';
  const UNDO = '<path d="M5.6 3.4L2.6 6.5l3 3.1"/><path d="M2.6 6.5h6.2a3.5 3.5 0 0 1 0 7H5.6"/>';
  const svg = d => '<svg viewBox="0 0 16 16" width="16" height="16" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">' + d + '</svg>';
  let on;
  const state = () => on || (on = fetch('/enhance.json').then(r => r.ok ? r.json() : { on: false }).then(d => !!d.on).catch(() => false));
  window.hiaiEnhance = (field, area) => {
    if (field.dataset.enhanced) return field.parentNode;
    field.dataset.enhanced = '1';
    const wrap = Object.assign(document.createElement('span'), { className: 'enh' });
    const btn = Object.assign(document.createElement('button'), { type: 'button', className: 'enhbtn' });
    const err = Object.assign(document.createElement('small'), { className: 'enherr', role: 'status' });
    if (field.parentNode) field.replaceWith(wrap);
    wrap.append(field, btn, err);
    let before = null, after = null, allowed = false, busy = false, quiet = false;
    const draw = () => {
      const undo = before !== null && field.value === after;
      const title = busy ? 'Working on the text' : !allowed ? 'No writing model is set up. Set one up in Setup.' : undo ? 'Undo the enhancement' : 'Enhance this text';
      btn.innerHTML = svg(undo ? UNDO : SPARK);
      btn.title = title; btn.setAttribute('aria-label', busy ? title : !allowed ? 'Enhance this text. Not available: set up a writing model in Setup.' : title);
      btn.setAttribute('aria-disabled', busy || !allowed ? 'true' : 'false');
      btn.setAttribute('aria-busy', busy ? 'true' : 'false');
      btn.classList.toggle('busy', busy); btn.classList.toggle('undo', undo);
    };
    draw();
    state().then(v => { allowed = v; draw(); });
    field.addEventListener('input', () => { if (quiet) return; before = null; err.textContent = ''; draw(); });
    const put = v => { quiet = true; field.value = v; for (const t of ['input', 'change']) field.dispatchEvent(new Event(t, { bubbles: true })); quiet = false; };
    btn.onclick = async () => {
      if (busy || !allowed) return;
      err.textContent = '';
      if (before !== null && field.value === after) { put(before); before = null; draw(); field.focus(); return; }
      const text = field.value.trim();
      if (!text) { err.textContent = 'Write something first.'; return; }
      busy = true; draw();
      try {
        const r = await fetch('/enhance.json', { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify({ area, text }) });
        const d = await r.json().catch(() => ({}));
        if (!r.ok || typeof d.text !== 'string') throw new Error(d.error || 'The text was not improved.');
        if (field.maxLength > 0 && d.text.length > field.maxLength) throw new Error('The better text is longer than this field allows.');
        before = field.value; after = d.text; put(d.text);
      } catch (e) { err.textContent = e.message; }
      busy = false; draw();
    };
    return wrap;
  };
  document.querySelectorAll('[data-enhance]').forEach(f => window.hiaiEnhance(f, f.dataset.enhance));
})();
