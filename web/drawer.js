// The terminal drawer (S72): one shell over any page; Ctrl+` or the menu's Terminal button opens and closes it.
// Setup runs its installs and sign ins here after the person's yes. The shell is an ordinary hi.ai terminal, so the
// board shows it too; the drawer finds it again on the next page while it runs.
(() => {
  const el = document.createElement('section');
  el.id = 'drawer'; el.className = 'drawer'; el.hidden = true; el.setAttribute('aria-label', 'Terminal');
  el.innerHTML = '<div class="dhead"><b>Terminal</b><span class="state" role="status"></span><span class="dtools"></span><button type="button" class="dclose tbtn" aria-label="Close terminal" title="Close terminal"><svg viewBox="0 0 16 16" width="12" height="12" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" aria-hidden="true"><path d="M3.5 3.5l9 9M12.5 3.5l-9 9"/></svg></button></div><div class="dterm"></div>';
  document.body.append(el);
  const btn = document.querySelector('header.top .termbtn'), title = el.querySelector('b'), state = el.querySelector('.state'), box = el.querySelector('.dterm');
  let term = null, fit = null, sock = null, id = null, seq = 0, ended = false, onEnd = null, folder = '';
  const say = m => { state.textContent = m; };
  addEventListener('hiai-design', () => { if (term) term.options.theme = hiaiTermTheme(); });
  el.querySelector('.dtools').append(...hiaiTermTools(() => term, () => ({ id, agent: 'shell', folder }), say));
  const load = (tag, attrs) => new Promise((ok, no) => document.head.append(Object.assign(document.createElement(tag), attrs, { onload: ok, onerror: no })));
  async function xterm() {
    if (!document.querySelector('link[href="/vendor/xterm.css"]')) load('link', { rel: 'stylesheet', href: '/vendor/xterm.css' });
    if (!window.Terminal) await load('script', { src: '/vendor/xterm.js' });
    if (!window.FitAddon) await load('script', { src: '/vendor/addon-fit.js' });
  }
  const fitNow = () => { if (fit && !el.hidden) try { fit.fit(); } catch { /* not laid out yet */ } };
  function show(on) {
    el.hidden = !on; if (btn) btn.setAttribute('aria-expanded', String(on));
    if (on) { fitNow(); if (term) term.focus(); } else if (btn) btn.focus();
  }
  // attach(title, terminal id, then): shows that terminal; then(exit code) runs once when it ends
  async function attach(name, tid, then) {
    const mine = ++seq; await xterm(); if (mine !== seq) return;
    if (sock) { sock.close(); sock = null; }
    if (!term) {
      term = new Terminal({ fontSize: 14, lineHeight: 1.2, fontFamily: 'ui-monospace, "DejaVu Sans Mono", "Liberation Mono", monospace', cursorBlink: true, scrollback: 5000, theme: hiaiTermTheme() });
      fit = new FitAddon.FitAddon(); term.loadAddon(fit); term.open(box); hiaiTermKeys(term, say); term.hiaiClose = closeIt;
      term.onData(d => { if (!term.quiet && sock && sock.readyState === 1) sock.send(JSON.stringify({ input: d })); });
      term.onResize(({ cols, rows }) => { if (sock && sock.readyState === 1) sock.send(JSON.stringify({ resize: [cols, rows] })); });
      new ResizeObserver(fitNow).observe(box);
    }
    id = tid; ended = false; onEnd = then || null; title.textContent = name; state.textContent = '';
    show(true); connect(tid, mine);
  }
  function connect(tid, mine) {
    if (mine !== seq) return;
    const s = new WebSocket((location.protocol === 'https:' ? 'wss://' : 'ws://') + location.host + '/term/' + tid + '/ws');
    sock = s; s.binaryType = 'arraybuffer'; const feed = hiaiTermFeed(term);
    s.onopen = () => { state.textContent = ''; term.reset(); s.send(JSON.stringify({ resize: [term.cols, term.rows] })); };
    s.onmessage = e => {
      if (typeof e.data !== 'string') { feed(new Uint8Array(e.data)); return; }
      ended = true; const code = JSON.parse(e.data).exit;
      state.textContent = code === 0 ? 'Finished.' : 'Ended with code ' + code + '.';
      if (onEnd) { const f = onEnd; onEnd = null; f(code); }
    };
    s.onclose = () => { if (mine === seq && !ended) { state.textContent = 'Reconnecting.'; setTimeout(() => connect(tid, mine), 1000); } };
  }
  // a shell in the folder the menu's switcher points at, or the drawer's last one while it still runs
  async function shell() {
    const [p, b] = await Promise.all(['/projects.json', '/board.json'].map(u => fetch(u).then(r => r.json()).catch(() => ({}))));
    let last = null; try { last = JSON.parse(sessionStorage.getItem('hi.ai.drawer')); } catch { /* private window */ }
    if (last && (b.cards || []).some(c => c.id === last.id && c.live)) return attach(last.name, last.id);
    const r = await fetch('/board/new', { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify({ agent: 'shell/default', folder: folder = (p.here && p.here.folder) || '', session: true, task: '' }) });
    const j = await r.json().catch(() => ({}));
    if (!r.ok) { title.textContent = 'Terminal'; show(true); state.textContent = j.error || 'The terminal did not start.'; return; }
    const name = 'shell' + (p.here ? ' in ' + p.here.name : '');
    // only the drawer's own shell is found again; Setup's install terminals end by themselves
    try { sessionStorage.setItem('hi.ai.drawer', JSON.stringify({ id: j.id, name })); } catch { /* private window */ }
    attach(name, j.id);
  }
  // a second press while the first shell still starts would start another one
  let starting = null;
  function toggle() { if (!el.hidden) show(false); else if (id && !ended) show(true); else if (!starting) starting = shell().finally(() => { starting = null; }); }
  const closeIt = () => id && !ended ? hiaiTermClose(id, () => { ended = true; show(false); }) : show(false);
  el.querySelector('.dclose').onclick = closeIt;
  if (btn) btn.onclick = toggle;
  document.addEventListener('keydown', e => { if (e.ctrlKey && e.code === 'Backquote') { e.preventDefault(); e.stopPropagation(); toggle(); } }, true);
  window.hiDrawer = { attach, toggle };
})();
