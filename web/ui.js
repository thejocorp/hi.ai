// The status bar on every page, like an editor's status line: running tasks, the brain, the version.
(() => {
  const bar = document.createElement('footer');
  bar.className = 'status';
  bar.innerHTML = '<span class="run"><i></i><b>idle</b><span class="vh" hidden>Nothing is running.</span></span><span class="brain"></span><span class="ver">hi.ai v__VERSION__</span>';
  document.body.append(bar);
  const run = bar.querySelector('.run'), brain = bar.querySelector('.brain');
  // with nothing running the line says "idle" in the design's language (data-idle, from web/lines.json); the hover and a
  // screen reader say it in plain words
  let running = 0;
  const show = window.hiaiIdle = () => {
    const b = run.querySelector('b'), word = !running && document.documentElement.dataset.idle;
    run.classList.toggle('on', running > 0);
    b.textContent = running ? running + ' running' : word || 'idle';
    if (word) b.setAttribute('aria-hidden', 'true'); else b.removeAttribute('aria-hidden');
    run.querySelector('.vh').hidden = !word;
    run.title = running ? '' : 'Nothing is running.';
  };
  show();
  hiaiDesigns(bar);
  // the app window calls this when a newer release is ready (desktop/window); a click asks there to install it, the page stays
  window.hiaiUpdate = version => {
    let link = bar.querySelector('.update');
    if (!link) {
      link = document.createElement('a');
      link.className = 'update';
      link.href = '/app-update';
      bar.querySelector('.ver').before(link);
    }
    link.textContent = 'update to v' + version;
  };
  fetch('/graph').then(r => r.json()).then(r => { brain.textContent = 'brain: ' + r.brain; }).catch(() => {});
  const tick = () => fetch('/board.json').then(r => r.json()).then(b => {
    menuTerms(b.cards || [], b.agents || []);
    running = (b.cards || []).filter(c => c.column === 'running').length;
    show();
  }).catch(() => {});
  // after an install the server starts again and the pages it serves change; a page from the earlier start reloads,
  // except while someone types in it
  const serverStart = '__SERVER_START__';
  const fresh = () => fetch('/server-start').then(r => r.ok ? r.text() : serverStart).then(id => {
    if (id !== serverStart && !document.activeElement?.matches('input,textarea,[contenteditable="true"]')) location.reload();
  }).catch(() => {});
  tick();
  setInterval(() => { if (!document.hidden) { tick(); fresh(); } }, 5000);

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
  const nav = document.querySelector('header.top .rail nav');
  if (nav) {
    const edge = () => nav.classList.toggle('atend', nav.scrollLeft + nav.clientWidth >= nav.scrollWidth - 2);
    nav.addEventListener('scroll', edge, { passive: true });
    addEventListener('resize', edge);
    edge();
  }
})();

// The switch effect: 0 and 1 sweep down the page in the new design's signal colour, 420 ms, one canvas, drawn in solid
// colour only (no tint). It never touches the terminals; pointer-events none. The setting is kept in this browser.
const rainOn = () => { try { return localStorage.getItem('hi.ai.rain') !== 'off'; } catch (e) { return true; } };
const rainSet = on => { try { localStorage.setItem('hi.ai.rain', on ? 'on' : 'off'); } catch (e) { /* private window: holds for this page only */ } };
function hiaiRain(color, swap) {
  return new Promise(done => {
    const cv = Object.assign(document.createElement('canvas'), { width: innerWidth, height: innerHeight }), cx = cv.getContext('2d');
    cv.setAttribute('aria-hidden', 'true');
    cv.style.cssText = 'position:fixed;inset:0;width:100%;height:100%;z-index:40;pointer-events:none';
    document.body.append(cv);
    const cell = 16, cols = Math.ceil(cv.width / cell), rows = Math.ceil(cv.height / cell), trail = 9, D = 420;
    const lag = Array.from({ length: cols }, () => Math.random() * .3), t0 = performance.now();
    let swapped = null;
    cx.font = '14px monospace'; cx.fillStyle = color; cx.textBaseline = 'top';
    const frame = now => {
      const p = (now - t0) / D;
      if (p >= 1) { cv.remove(); done(swapped || swap()); return; }
      if (!swapped && p >= .45) swapped = swap();
      cx.clearRect(0, 0, cv.width, cv.height);
      for (let c = 0; c < cols; c++) {
        const head = Math.floor(Math.max(0, p - lag[c]) / .7 * (rows + trail));
        for (let r = Math.max(0, head - trail); r < Math.min(rows, head); r++) cx.fillText(Math.random() < .5 ? '0' : '1', c * cell, r * cell);
      }
      requestAnimationFrame(frame);
    };
    requestAnimationFrame(frame);
  });
}

// The design (S89): one icon in the status bar opens the six designs. A pick changes the page at once, without a reload:
// the colours, the logo, the code line and the module heads, the page icon, the phone's browser bar, and through the
// event 'hiai-design' the open terminals and the diff view. Where the browser can, the new design is wiped in from the
// status bar upward over the old one (ui.css); the old picture never fades, so no colour in between shows.
function hiaiDesigns(bar) {
  const root = document.documentElement, btn = Object.assign(document.createElement('button'), { type: 'button', className: 'design', title: 'Choose another design.' });
  const note = Object.assign(document.createElement('span'), { className: 'designnote', hidden: true });
  note.setAttribute('role', 'status');
  btn.setAttribute('aria-haspopup', 'menu'); btn.setAttribute('aria-expanded', 'false'); btn.setAttribute('aria-label', btn.title);
  btn.innerHTML = '<svg viewBox="0 0 16 16" width="14" height="14" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M8 1.6C4.4 1.6 1.6 4.3 1.6 7.7c0 3.5 2.8 6.7 6.1 6.7.9 0 1.5-.5 1.5-1.3 0-.4-.15-.7-.4-1-.25-.3-.4-.6-.4-1 0-.8.6-1.4 1.4-1.4h1.6c1.8 0 3-1.3 3-3.1C14.4 4.1 11.5 1.6 8 1.6z"/><circle cx="4.72" cy="8.93" r="1.2"/><circle cx="5.89" cy="5.24" r="1.2"/><circle cx="9.72" cy="4.74" r="1.2"/></svg>';
  bar.insertBefore(note, bar.querySelector('.ver')); bar.insertBefore(btn, bar.querySelector('.ver'));
  let designs = null, lines = null, menu = null;
  const svgs = {};
  const data = () => designs || (designs = fetch('/designs.json').then(r => r.json()));
  const lineData = () => lines || (lines = fetch('/lines.json').then(r => r.json()));
  const logoText = id => svgs[id] || (svgs[id] = fetch('/logo-' + id + '.svg').then(r => r.text()));
  const label = d => { const l = d.languages.find(l => l.id === root.dataset.design); if (l) btn.title = 'Design: ' + l.name + '. Choose another design.'; btn.setAttribute('aria-label', btn.title); };
  data().then(label).catch(() => { designs = null; });
  // a code line or a module head: [class, text] pairs as spans, "work" in a head stands for its module
  const paint = (el, pieces, head) => el.replaceChildren(...pieces.map(([c, t]) => {
    if (head) t = t.replaceAll('work', head);
    return c ? Object.assign(document.createElement('span'), { className: c, textContent: t }) : document.createTextNode(t);
  }));
  const apply = async (id, d, l, logo) => {
    root.dataset.design = id;
    if (l[id].idle) root.dataset.idle = l[id].idle; else delete root.dataset.idle;
    if (window.hiaiIdle) hiaiIdle();
    const icon = document.querySelector('link[rel=icon]'), meta = document.querySelector('meta[name=theme-color]');
    if (icon) icon.href = '/icon-ai-' + id + '.svg';
    if (meta) meta.content = getComputedStyle(root).getPropertyValue('--ground').trim();
    const line = l[id].pages[location.pathname.slice(1) || 'index'];
    if (line) document.querySelectorAll('p.sig code').forEach(c => paint(c, line));
    document.querySelectorAll('[data-head]').forEach(s => paint(s, l[id].head, s.dataset.head));
    label(d);
    dispatchEvent(new Event('hiai-design'));
    const img = document.querySelector('img.logo');
    if (!img) return;
    const [, , w, h] = ((logo.match(/viewBox="([^"]+)"/) || [])[1] || '').split(/\s+/).map(Number);
    img.src = '/logo-' + id + '.svg';
    if (w && h) img.width = Math.round(28 * w / h);
    await img.decode().catch(() => {});
  };
  // applies at once, then keeps the pick; a failed save leaves the design on this page and says so
  const choose = window.hiaiDesign = async id => {
    const [d, l, logo] = await Promise.all([data(), lineData(), logoText(id)]);
    if (!l[id] || id === root.dataset.design) return;
    // the window says "still" where its engine would stop on a view transition (desktop/window/src/main.rs page_js)
    const calm = matchMedia('(prefers-reduced-motion: reduce)').matches;
    const accent = (d.palettes[d.languages.find(x => x.id === id).palette] || {}).signal;
    // the rain is the wipe: one canvas of 0 and 1 in the new design's signal colour, the design lands under it half way
    if (rainOn() && !calm && !document.hidden && accent) await hiaiRain(accent.hex, () => apply(id, d, l, logo));
    else if (document.startViewTransition && !(window.hiaiStart || {}).still && !calm) await document.startViewTransition(() => apply(id, d, l, logo)).updateCallbackDone;
    else await apply(id, d, l, logo);
    const ok = await fetch('/look', { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify({ design: id }) }).then(r => r.status, () => 0);
    // 403 on a phone that only watches: the pick shows here but is not kept (the computer's "Phone may type" switch)
    note.textContent = ok === 200 ? '' : ok === 403 ? 'The design was not saved: this device may only watch.' : 'The design was not saved.'; note.hidden = ok === 200;
  };
  const close = back => {
    if (!menu) return;
    menu.remove(); menu = null; btn.setAttribute('aria-expanded', 'false');
    if (back) btn.focus();
  };
  const open = async () => {
    const d = await data().catch(() => null);
    if (!d || menu) return;
    lineData().catch(() => { lines = null; });
    menu = Object.assign(document.createElement('div'), { className: 'designs' });
    menu.setAttribute('role', 'menu'); menu.setAttribute('aria-label', 'Designs');
    const rows = d.languages.map(l => {
      logoText(l.id).catch(() => { delete svgs[l.id]; }); new Image().src = '/logo-' + l.id + '.svg';
      const row = Object.assign(document.createElement('div'), { tabIndex: -1, onclick: () => { close(true); choose(l.id); } }), sw = Object.assign(document.createElement('span'), { className: 'sw' });
      row.setAttribute('role', 'menuitemradio'); row.setAttribute('aria-checked', String(l.id === root.dataset.design));
      sw.append(...['ground', 'ink', 'signal'].map(k => Object.assign(document.createElement('i'), { style: 'background:' + d.palettes[l.palette][k].hex })));
      row.append(sw, l.name);
      return row;
    });
    const rb = Object.assign(document.createElement('div'), { tabIndex: -1, textContent: 'Binary rain on a switch', onclick: () => { rainSet(!rainOn()); rb.setAttribute('aria-checked', String(rainOn())); } });
    rb.setAttribute('role', 'menuitemcheckbox'); rb.setAttribute('aria-checked', String(rainOn()));
    rows.push(rb);
    menu.append(...rows);
    menu.onkeydown = e => {
      const i = rows.indexOf(document.activeElement), go = n => rows[(n + rows.length) % rows.length].focus();
      const keys = { ArrowDown: () => go(i + 1), ArrowUp: () => go(i - 1), Home: () => go(0), End: () => go(rows.length - 1), Enter: () => rows[i] && rows[i].click(), ' ': () => rows[i] && rows[i].click(), Escape: () => close(true), Tab: () => close(true) };
      if (keys[e.key]) { e.preventDefault(); e.stopPropagation(); keys[e.key](); }
    };
    document.body.append(menu); btn.setAttribute('aria-expanded', 'true');
    (rows.find(r => r.getAttribute('role') === 'menuitemradio' && r.getAttribute('aria-checked') === 'true') || rows[0]).focus();
  };
  btn.onclick = () => { if (menu) close(true); else open(); };
  document.addEventListener('pointerdown', e => { if (menu && !menu.contains(e.target) && !btn.contains(e.target)) close(false); });
}

// Live badges in the menu (S72), from real data only: terminals that run and wait, the focused pane's context,
// agents found on PATH, and Setup while something needed is missing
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
function menuTerms(cards, agents) {
  const live = cards.filter(c => c.live), waits = live.filter(c => (c.questions || []).length).length;
  badge('/idea', live.length ? String(live.length) : '', false, (live.length === 1 ? 'terminal runs' : 'terminals run') + (waits ? ', ' + waits + ' waiting for you' : ''), waits ? waits + ' waiting for you' : '');
  // the pane Cockpit had in focus last, the same share it shows over that pane
  let id = null; try { id = JSON.parse(localStorage.getItem('hi.ai.ws.tab')); } catch { /* private window */ }
  const c = live.find(c => c.id === id);
  if (!c) { badge('/brain', ''); return; }
  const exe = ((agents || []).find(a => a.key === c.agent) || {}).exe || (c.agent || '').split('/')[0];
  fetch('/board/' + c.id + '/session.json').then(r => r.json()).then(s => {
    const ok = s && !s.none && !s.error;
    const used = ok ? s.context_now : 0;
    // shortcut: Claude Code keeps 200k tokens (1M when the agent key names 1m) when session.window is absent; other agents show the bar only when session.window is known
    const win = ok ? (s.window || (exe === 'claude' ? (/1m/i.test(c.agent) ? 1e6 : 2e5) : 0)) : 0;
    badge('/brain', used && win ? Math.round(used / win * 100) + ' %' : '', false, 'context of the focused terminal');
  }).catch(() => {});
}
Promise.all(['/catalog.json', '/setup/connections.json'].map(u => fetch(u).then(r => r.ok ? r.json() : null).catch(() => null))).then(([cat, con]) => {
  const n = cat ? cat.agents.filter(a => a.installed).length : null;
  if (n !== null) badge('/agents', n ? n + ' found' : 'none', !n, n ? '' : 'no agent installed');
  if (n !== null && con) badge('/setup', !n || !con.choices.length ? 'action' : '', true, 'something needed is missing');
});
window.hiaiTurnBadge = n => badge('/turn', n ? String(n) : '', true, 'items wait for you');
fetch('/turn.json').then(r => r.ok ? r.json() : null).then(d => {
  if (d && Array.isArray(d.items)) window.hiaiTurnBadge(d.items.length);
}).catch(() => {});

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
    // a one line field centres the button, a taller one keeps it at the first line (the button is 28 px)
    new ResizeObserver(() => wrap.style.setProperty('--enh-top', (field.offsetHeight < 64 ? (field.offsetHeight - 28) / 2 : 6) + 'px')).observe(field);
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
