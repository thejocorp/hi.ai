// The copy deck (S122): web/deck.json holds every shared word twice, one for Guided mode and one for Dragon mode, under
// "<page>.<item>". An element takes its words with data-deck="menu.setup" (its text) or data-deck-title / -aria-label /
// -placeholder (that attribute); text a script builds goes through hiaiDeck.t(key, guidedText) or hiaiDeck.mark(el, key,
// attribute). The Guided words stay in the page, so a page without the deck still reads; Dragon mode hides the marked
// words until the deck has loaded (the early line in menu.html and ui.css), so the wrong words never show. The mode is
// kept in the old Guide key of this browser, where 'off' means Dragon mode. hiaiDragon plays the change: fire burns the
// guides away and the words swap under cover; plain and instant when motion is reduced.
// deck:begin
const hiaiDeck = (() => {
  const KEY = 'hi.ai.guide', ATTRS = ['title', 'aria-label', 'placeholder'], later = [];
  const stored = () => { try { return localStorage.getItem(KEY) === 'off' ? 'dragon' : 'guided'; } catch (e) { return 'guided'; } };
  let table = null, mode = stored();
  const t = (key, guided) => { const e = table && table[key]; return e && e[mode] ? e[mode] : guided || ''; };
  const apply = (root = document) => {
    if (!table) return;
    root.querySelectorAll('[data-deck]').forEach(e => { const s = t(e.getAttribute('data-deck')); if (s) e.textContent = s; });
    for (const a of ATTRS) root.querySelectorAll('[data-deck-' + a + ']').forEach(e => { const s = t(e.getAttribute('data-deck-' + a)); if (s) e.setAttribute(a, s); });
  };
  const fire = () => { apply(); later.forEach(f => f()); };
  const mark = (el, key, attr) => { el.setAttribute(attr ? 'data-deck-' + attr : 'data-deck', key); const s = t(key); if (s) { if (attr) el.setAttribute(attr, s); else el.textContent = s; } return el; };
  const set = next => {
    mode = next;
    try { localStorage.setItem(KEY, mode === 'dragon' ? 'off' : 'on'); } catch (e) { /* private window: holds for this page only */ }
    document.documentElement.dataset.deck = mode;
    fire();
  };
  // The colours of the fire come from the pictures, not from the code (the colour rule keeps hex out of it): the warm pixels of
  // Jo's binary fire, the glow of the baby asleep on the book, in bands from the brightest down. No usable picture: the design's own colours.
  const flame = typeof Image === 'function' ? Object.assign(new Image(), { decoding: 'async', src: '/dragon/flame.webp' }) : null;
  const hex = c => '#' + c.map(v => v.toString(16).padStart(2, '0')).join('');
  const mean = px => px.length ? hex([0, 1, 2].map(i => Math.round(px.reduce((a, p) => a + p[i], 0) / px.length))) : hex([0, 0, 0]);
  const heatFrom = px => {
    const lum = p => p[0] * .3 + p[1] * .59 + p[2] * .11, up = px.slice().sort((a, b) => lum(a) - lum(b));
    const warm = px.filter(p => p[0] > p[2] + 60 && lum(p) > 60).sort((a, b) => lum(b) - lum(a));
    const src = warm.length > 30 ? warm : up.slice().reverse(), n = src.length;
    const band = (from, to) => mean(src.slice(Math.floor(n * from), Math.max(Math.floor(n * from) + 1, Math.floor(n * to))));
    const heat = [band(0, .1), band(.1, .45), band(.45, 1)];
    return { ground: mean(up.slice(0, Math.ceil(up.length * .2))), ink: heat[1], signal: heat[0], heat };
  };
  const looks = {};
  const palette = next => {
    if (looks[next]) return looks[next];
    try {
      const img = next === 'dragon' ? flame : document.querySelector('.guide-switch .d-book');
      if (img && img.complete && img.naturalWidth) {
        const c = document.createElement('canvas'); c.width = c.height = 44;
        const x = c.getContext('2d', { willReadFrequently: true }); x.drawImage(img, 0, 0, 44, 44);
        const d = x.getImageData(0, 0, 44, 44).data, px = [];
        for (let i = 0; i < d.length; i += 4) if (d[i + 3] > 200) px.push([d[i], d[i + 1], d[i + 2]]);
        c.width = 0;
        if (px.length > 100) return (looks[next] = heatFrom(px));
      }
    } catch (e) { /* a picture that cannot be read: the design's colours */ }
    const css = getComputedStyle(document.documentElement), v = k => (css.getPropertyValue(k) || '').trim();
    return { ground: v('--ground'), ink: v('--ink'), signal: v('--signal'), heat: [v('--signal')] };
  };
  // go: change to the other mode. The fire rises, the words swap under full cover, the cover breaks up.
  const go = (next, swap) => {
    const calm = matchMedia('(prefers-reduced-motion: reduce)').matches;
    if (calm || document.hidden) return Promise.resolve(swap());
    return hiaiSweep(palette(next), swap);
  };
  const ready = () => { document.documentElement.dataset.deckdone = ''; fire(); };
  fetch('/deck.json').then(r => r.ok ? r.json() : null).then(d => { if (d) table = d; }).catch(() => {}).then(ready);
  return { t, apply, mark, set, go, heatFrom, palette, onChange: f => later.push(f), mode: () => mode };
})();
// deck:end

// The status bar on every page, like an editor's status line: running tasks, the brain, the version.
(() => {
  const bar = document.createElement('footer');
  bar.className = 'status';
  bar.innerHTML = '<span class="run"><i></i><b>idle</b><span class="vh" hidden>Nothing is running.</span></span><span class="brain"></span><span class="ver">hi.ai v__VERSION__</span>';
  document.body.append(bar);
  const run = bar.querySelector('.run'), brain = bar.querySelector('.brain');
  // words with a value after them are written again when the mode changes
  const showBrain = () => { if (brain.dataset.v) brain.textContent = hiaiDeck.t('ui.brain', 'brain: ') + brain.dataset.v; };
  hiaiDeck.onChange(() => { showBrain(); const u = bar.querySelector('.update'); if (u) u.textContent = hiaiDeck.t('ui.update', 'update to v') + u.dataset.v; });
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
  // The update sheet. The app window answers every click on "update to" through hiaiUpdateProgress({phase, percent, version,
  // notes, error}) (src/updates.rs Progress); the page asks the window by going to /app-update, which the window catches and
  // the page stays as it is. No answer in 8 seconds is an answer too: the sheet says so.
  let sheet = null, silent = 0;
  const fill = (t, v = {}) => t.replace(/\{(\w+)\}/g, (m, k) => v[k] ?? '');
  const closeSheet = () => { clearTimeout(silent); if (sheet) sheet.close(); };
  const askApp = what => {
    clearTimeout(silent);
    silent = setTimeout(() => window.hiaiUpdateProgress({ phase: 'failed', error: hiaiDeck.t('ui.upd.silent', 'The app did not answer. Close hi.ai and open it again.') }), 8000);
    location.href = '/app-update' + (what ? '?' + what : '');
  };
  window.hiaiUpdateProgress = p => {
    clearTimeout(silent);
    const v = { v: p.version || '', n: p.percent ?? 0 };
    const text = {
      checking: () => hiaiDeck.t('ui.upd.checking', 'Looking for a newer release.'),
      offer: () => hiaiDeck.t('ui.upd.offer', 'hi.ai v{v} is ready.'),
      downloading: () => hiaiDeck.t('ui.upd.downloading', 'Downloading hi.ai v{v}, {n} %.'),
      installing: () => hiaiDeck.t('ui.upd.installing', 'Installing hi.ai v{v}.'),
      restarting: () => hiaiDeck.t('ui.upd.restarting', 'hi.ai closes and opens again.'),
      newest: () => hiaiDeck.t('ui.upd.newest', 'hi.ai v{v} is the newest release.'),
      restart: () => p.version ? hiaiDeck.t('ui.upd.restart', 'hi.ai v{v} is installed. Restart to finish the update.') : hiaiDeck.t('ui.upd.restart.none', 'A newer hi.ai is installed. Restart to finish the update.'),
      done: () => hiaiDeck.t('ui.upd.done', 'hi.ai v{v} is installed and running.'),
      failed: null
    }[p.phase];
    const lines = [text ? fill(text(), v) : p.error || hiaiDeck.t('ui.upd.failed', 'The update did not work.')];
    if (p.phase === 'offer') {
      if (p.notes) lines.push(p.notes);
      lines.push(hiaiDeck.t('ui.upd.offer.body', 'Update now closes hi.ai, installs it and opens it again. Tasks on the board stop; their work so far stays in their worktrees.'));
    }
    if (!sheet) {
      sheet = document.createElement('dialog');
      sheet.className = 'ask'; sheet.id = 'update-sheet';
      sheet.addEventListener('cancel', e => { if (/^(downloading|installing|restarting)$/.test(sheet.dataset.phase)) e.preventDefault(); });
      document.body.append(sheet);
    }
    const mk = (t, fn) => Object.assign(document.createElement('button'), { type: 'button', textContent: t, onclick: fn });
    const bar2 = Object.assign(document.createElement('div'), { className: 'askbar' });
    const close = mk(hiaiDeck.t('ui.upd.close', 'Close'), closeSheet);
    if (p.phase === 'offer') bar2.append(mk(hiaiDeck.t('ui.upd.yes', 'Update now'), () => { hiaiUpdateProgress({ phase: 'checking' }); askApp('go'); }), mk(hiaiDeck.t('ui.upd.later', 'Later'), closeSheet));
    else if (p.phase === 'restart') bar2.append(mk(hiaiDeck.t('ui.upd.restart.yes', 'Restart now'), () => { hiaiUpdateProgress({ phase: 'restarting' }); askApp('restart'); }), mk(hiaiDeck.t('ui.upd.later', 'Later'), closeSheet));
    else if (p.phase === 'failed') bar2.append(mk(hiaiDeck.t('ui.upd.again', 'Try again'), () => { hiaiUpdateProgress({ phase: 'checking' }); askApp(''); }), close);
    else if (/^(newest|done)$/.test(p.phase)) bar2.append(close);
    sheet.dataset.phase = p.phase;
    sheet.setAttribute('aria-label', lines[0]);
    sheet.replaceChildren(...lines.map(t => Object.assign(document.createElement('p'), { textContent: t })), bar2);
    if (!sheet.open) sheet.showModal();
    (bar2.querySelector('button') || sheet).focus();
  };
  // the app window calls this when a newer release is ready, or, with restart, when a newer one is already installed
  // (someone ran the update outside); a click opens the sheet, the page stays
  window.hiaiUpdate = (version, restart) => {
    let link = bar.querySelector('.update');
    if (!link) {
      link = document.createElement('a');
      link.className = 'update';
      link.href = '/app-update';
      link.addEventListener('click', e => {
        e.preventDefault();
        if (link.dataset.restart) hiaiUpdateProgress({ phase: 'restart', version: link.dataset.v });
        else { hiaiUpdateProgress({ phase: 'checking' }); askApp(''); }
      });
      bar.querySelector('.ver').before(link);
    }
    link.dataset.v = version || ''; link.dataset.restart = restart ? '1' : '';
    link.textContent = restart ? hiaiDeck.t('ui.restart', 'restart to finish the update') : hiaiDeck.t('ui.update', 'update to v') + version;
  };
  fetch('/graph').then(r => r.json()).then(r => { brain.dataset.v = r.brain; showBrain(); }).catch(() => {});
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
    const pick = (label, key, sel) => { const l = document.createElement('label'); l.append(hiaiDeck.mark(Object.assign(document.createElement('span'), { textContent: label }), key), sel); sw.insertBefore(l, sw.querySelector('.manage')); };
    const set = body => fetch('/projects/current', { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify(body) }).then(() => location.reload());
    const ps = document.createElement('select');
    ps.append(hiaiDeck.mark(opt('', 'All projects'), 'ui.all-projects'), ...d.projects.map(p => opt(p.id, p.name)));
    ps.value = d.current || '';
    ps.onchange = () => set({ id: ps.value });
    pick('project', 'ui.project', ps);
    if (d.here && d.worktrees.length > 1) {
      const ws = document.createElement('select');
      ws.append(...d.worktrees.map((w, i) => opt(i ? w.folder : '', w.branch || w.folder.split('/').pop())));
      ws.value = d.here.worktree || '';
      ws.onchange = () => set({ id: d.current, folder: ws.value });
      pick('worktree', 'ui.worktree', ws);
    }
  };
  if (sw) { window.hiaiSwitch = draw; fetch('/projects.json').then(r => r.ok ? r.json() : null).then(draw).catch(() => {}); }
  const brandLink = document.querySelector('header.top h1 a');
  if (brandLink && !brandLink.querySelector('img.app-icon')) {
    const ic = Object.assign(document.createElement('img'), {
      className: 'app-icon',
      src: '/icon-ai-' + (document.documentElement.dataset.design || 'rust') + '.svg',
      alt: '',
      width: 56,
      height: 56,
      decoding: 'async',
    });
    const logoImg = brandLink.querySelector('img.logo');
    logoImg ? brandLink.insertBefore(ic, logoImg) : brandLink.prepend(ic);
  }
  const titleBar = document.querySelector('header.top .title');
  if (titleBar && !document.querySelector('.win-ctls')) {
    const ctls = Object.assign(document.createElement('div'), { className: 'win-ctls' });
    const mk = (cmd, title, cls, path) => {
      const b = Object.assign(document.createElement('button'), { type: 'button', className: cls || '', title });
      b.setAttribute('aria-label', title);
      b.innerHTML = '<svg viewBox="0 0 12 12" width="12" height="12" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">' + path + '</svg>';
      b.onclick = () => { location.href = '/app-win?cmd=' + cmd; };
      return b;
    };
    ctls.append(
      mk('min', 'Minimise window', 'win-min', '<line x1="2" y1="6" x2="10" y2="6"/>'),
      mk('max', 'Maximise or restore window', 'win-max', '<rect x="2.2" y="2.2" width="7.6" height="7.6" rx="1"/>'),
      mk('close', 'Quit hi.ai', 'win-close', '<line x1="2.5" y1="2.5" x2="9.5" y2="9.5"/><line x1="9.5" y1="2.5" x2="2.5" y2="9.5"/>')
    );
    document.body.append(ctls);
    for (const d of ['n', 's', 'w', 'e', 'nw', 'ne', 'sw', 'se']) {
      const r = Object.assign(document.createElement('div'), { className: 'win-resize win-r-' + d });
      r.setAttribute('aria-hidden', 'true');
      r.addEventListener('mousedown', ev => { if (ev.button === 0) { ev.preventDefault(); location.href = '/app-win?cmd=resize-' + d; } });
      document.body.append(r);
    }
    const dragSkip = 'a,button,input,select,textarea,.guide-switch,.win-ctls';
    titleBar.addEventListener('mousedown', ev => {
      if (ev.button !== 0 || !document.documentElement.classList.contains('in-window') || ev.target.closest(dragSkip)) return;
      if (ev.detail >= 2) { ev.preventDefault(); location.href = '/app-win?cmd=max'; return; }
      const sx = ev.clientX, sy = ev.clientY;
      const stop = () => { removeEventListener('mousemove', move); removeEventListener('mouseup', stop); removeEventListener('blur', stop); };
      const move = mv => {
        if (Math.hypot(mv.clientX - sx, mv.clientY - sy) < 4) return;
        stop();
        location.href = '/app-win?cmd=drag';
      };
      addEventListener('mousemove', move);
      addEventListener('mouseup', stop);
      addEventListener('blur', stop);
    });
  }
  const nav = document.querySelector('header.top .rail nav');
  if (nav) {
    const edge = () => nav.classList.toggle('atend', nav.scrollLeft + nav.clientWidth >= nav.scrollWidth - 2);
    nav.addEventListener('scroll', edge, { passive: true });
    addEventListener('resize', edge);
    edge();
  }
})();

// The design change sweep (S121), about 1.5 s: code rises from the bottom in the new design's colours and covers the
// window, the design lands under full cover, then the cover breaks up block by block. One canvas, drawn with plain blits
// from a picture of the digit field made once; never touches the terminals; pointer-events none. The characters are
// only 0 and 1, in the new design's own colours. A short crossfade when motion is reduced. Always on (Jo, 28 Nov).
// sweep:begin
const SWEEP_MS = { rise: 620, swap: 650, hold: 760, end: 1500 };
// where the sweep is in time: how far the rise and the break up are, whether the design should land now, whether it is over
const hiaiSweepPhase = t => ({ rise: Math.min(1, t / SWEEP_MS.rise), breakUp: Math.min(1, Math.max(0, (t - SWEEP_MS.hold) / (SWEEP_MS.end - SWEEP_MS.hold))), swap: t >= SWEEP_MS.swap, over: t >= SWEEP_MS.end });
// the first 4 real frames of the sweep are timed; a slow machine (no GPU compositing) gets bigger cells and half the characters
const hiaiSweepPlan = probeMs => probeMs > 24
  ? { cell: 24, fill: .5, block: 6, scale: 1, light: true }
  : { cell: 16, fill: .85, block: 4, scale: Math.min(globalThis.devicePixelRatio || 1, 2), light: false };
// The cover is only the digits 0 and 1, in columns of three depths (many small dim ones, fewer large bright ones, a few outlined),
// drawn in the new design's own colours. The two digits are drawn once per style into a small sheet, then copied.
// [size, colour role, alpha, glow, outline]: far, middle and near, each dim, mid, bright
const HIAI_DIGITS = [[11, 'signal', .35], [11, 'signal', .55], [11, 'signal', .8], [17, 'signal', .45], [17, 'signal', .7], [17, 'ink', .9],
  [28, 'signal', .5, 1], [28, 'signal', .9, 1], [28, 'ink', 1, 1], [28, 'signal', .8, 0, 1]];
const HIAI_SLOT = 48;
function hiaiDigits(sheet, palette, mono, scale) {
  const k = HIAI_SLOT * scale; sheet.width = 2 * k; sheet.height = HIAI_DIGITS.length * k;
  const sx = sheet.getContext('2d'); if (!sx) return false; sx.textAlign = 'center'; sx.textBaseline = 'middle';
  HIAI_DIGITS.forEach(([size, role, alpha, glow, line], i) => {
    sx.font = size * scale + 'px ' + mono; sx.globalAlpha = alpha; sx.fillStyle = sx.strokeStyle = palette[role];
    sx.shadowColor = palette.signal; sx.shadowBlur = glow ? 9 * scale : 0;
    for (let d = 0; d < 2; d++) (line ? sx.strokeText : sx.fillText).call(sx, String(d), d * k + k / 2, i * k + k / 2);
  });
  return true;
}
function hiaiField(ax, sheet, W, H, density, scale) {
  const k = HIAI_SLOT * scale, layers = [[0, .9], [3, .5], [6, .22]]; // first style of each depth, share of its columns drawn
  layers.forEach(([first, share], li) => {
    const size = HIAI_DIGITS[first][0], pitch = size * .74, row = size * 1.08, box = size + (li === 2 ? 18 : 4);
    for (let x = Math.random() * pitch; x < W; x += pitch) {
      if (Math.random() > share * density) continue;
      const outline = li === 2 && Math.random() < .2, len = (.25 + Math.random() * .85) * H, y0 = (Math.random() * 1.1 - .3) * H;
      for (let y = y0; y < y0 + len; y += row) {
        const f = (y - y0) / len, style = outline ? 9 : first + (f < .5 ? 0 : f < .85 ? 1 : 2);
        const [bx, by] = [(Math.random() < .5 ? 0 : 1) * k + k / 2 - box * scale / 2, style * k + k / 2 - box * scale / 2];
        ax.drawImage(sheet, bx, by, box * scale, box * scale, x - box / 2 + size * .37, y - box / 2 + row / 2, box, box);
      }
    }
  });
}
function hiaiSweep(palette, swap) {
  if (hiaiSweep.active) return Promise.resolve(swap());
  hiaiSweep.active = true;
  return new Promise(done => {
    const style = (el, css) => { el.style.cssText = css; el.setAttribute('aria-hidden', 'true'); document.body.append(el); return el; };
    if (matchMedia('(prefers-reduced-motion: reduce)').matches) {
      const veil = style(document.createElement('div'), 'position:fixed;top:0;left:0;width:100%;height:100%;z-index:40;pointer-events:none;opacity:0');
      veil.style.background = palette.ground; // a bad value is dropped by the browser, not parsed into the rule
      veil.animate([{ opacity: 0 }, { opacity: 1 }], { duration: 120, fill: 'forwards' }).finished
        .then(() => swap())
        .then(() => veil.animate([{ opacity: 1 }, { opacity: 0 }], { duration: 160, fill: 'forwards' }).finished)
        .catch(() => {}).then(() => { veil.remove(); hiaiSweep.active = false; done(); });
      return;
    }
    const cv = style(document.createElement('canvas'), 'position:fixed;top:0;left:0;z-index:40;pointer-events:none'), cx = cv.getContext('2d');
    if (!cx) { cv.remove(); hiaiSweep.active = false; return done(swap()); }
    const W = innerWidth, H = innerHeight, probe = [];
    const mono = (getComputedStyle(document.documentElement).getPropertyValue('--mono') || '').trim() || 'monospace';
    const heat = palette.heat && palette.heat.length ? palette.heat : [palette.signal]; // the flame colours of the leading edge
    let plan, atlas, sheet, sheetScale, cols, rows, lag, thr, t0, landed = false, swapped, raf, last = 0;
    const end = () => {
      cancelAnimationFrame(raf); clearTimeout(guard);
      cv.remove(); cv.width = cv.height = 0; for (const c of [atlas, sheet]) if (c) c.width = c.height = 0; // freed, not only hidden
      hiaiSweep.active = false;
      Promise.resolve(landed ? swapped : swap()).then(() => done(), () => done());
    };
    const guard = setTimeout(end, SWEEP_MS.end + 1500); // a hidden tab stops requestAnimationFrame; the design still lands
    const build = ms => {
      plan = hiaiSweepPlan(ms);
      const { cell, scale } = plan;
      cols = Math.ceil(W / cell); rows = Math.ceil(H / cell);
      cv.width = cols * cell * scale; cv.height = rows * cell * scale; cv.style.width = cols * cell + 'px'; cv.style.height = rows * cell + 'px';
      cx.setTransform(scale, 0, 0, scale, 0, 0); cx.font = (cell - 3) + 'px ' + mono; cx.textBaseline = 'top';
      atlas = atlas || document.createElement('canvas'); atlas.width = cv.width; atlas.height = cv.height;
      const ax = atlas.getContext('2d'); if (!ax) return false;
      ax.setTransform(scale, 0, 0, scale, 0, 0); ax.fillStyle = palette.ground; ax.fillRect(0, 0, cols * cell, rows * cell);
      if (!sheet || sheetScale !== scale) { sheet = sheet || document.createElement('canvas'); sheetScale = scale; if (!hiaiDigits(sheet, palette, mono, scale)) return false; }
      hiaiField(ax, sheet, cols * cell, rows * cell, plan.fill, scale);
      lag = Array.from({ length: cols }, () => Math.random() * .35);
      const blocks = Math.ceil(rows / plan.block);
      thr = Array.from({ length: cols * blocks }, (_, i) => ((i % blocks) / blocks) * .55 + Math.random() * .45);
      return true;
    };
    const blit = (c, y0, y1) => { const { cell, scale } = plan; cx.globalAlpha = 1; // glyph() leaves a fade behind
      if (y1 > y0) cx.drawImage(atlas, c * cell * scale, y0 * cell * scale, cell * scale, (y1 - y0) * cell * scale, c * cell, y0 * cell, cell, (y1 - y0) * cell); };
    const glyph = (c, r, alpha) => { cx.globalAlpha = alpha; cx.fillText(Math.random() < .5 ? '0' : '1', c * plan.cell, r * plan.cell + 1); };
    const frame = now => {
      if (!plan) { if (!build(0)) return end(); raf = requestAnimationFrame(frame); return; } // the clock starts on the next frame, after the build
      if (t0 === undefined) t0 = now;
      else if (!plan.light && probe.length < 4) { // the first 4 real frames decide once: slow ones switch to the light plan
        probe.push(now - last);
        if (probe.length === 4 && probe.sort((x, y) => x - y)[2] > 24) { if (!build(99)) return end(); probe.length = 4; }
      }
      last = now;
      const t = now - t0, ph = hiaiSweepPhase(t), { cell, block } = plan;
      if (ph.over) return end();
      if (!landed && ph.swap) { landed = true; swapped = swap(); }
      cx.clearRect(0, 0, cols * cell, rows * cell);
      if (!ph.breakUp) {
        for (let c = 0; c < cols; c++) {
          const rise = Math.min(1, Math.max(0, (ph.rise - lag[c]) / .65)), top = Math.max(0, rows - Math.round(rise * (rows + 3)));
          blit(c, top, rows);
          if (rise < 1) for (let k = 1; k <= 3; k++) if (top - k >= 0) { cx.fillStyle = heat[(k - 1) % heat.length]; glyph(c, top - k, 1 - k * .28); }
        }
      } else {
        const blocks = Math.ceil(rows / block);
        for (let c = 0; c < cols; c++) for (let k = 0; k < blocks; k++) {
          const left = thr[c * blocks + k] - ph.breakUp;
          if (left > .05) blit(c, k * block, Math.min(rows, (k + 1) * block));
          else if (left > 0) { // the block rewrites itself once more before it goes
            cx.globalAlpha = 1; cx.fillStyle = palette.ground; cx.fillRect(c * cell, k * block * cell, cell, block * cell);
            cx.fillStyle = palette.signal; for (let r = k * block; r < Math.min(rows, (k + 1) * block); r++) glyph(c, r, .9);
          }
        }
      }
      cx.globalAlpha = 1;
      raf = requestAnimationFrame(frame);
    };
    raf = requestAnimationFrame(frame);
  });
}
// sweep:end

// The design (S89): one icon in the status bar opens the six designs. A pick changes the page at once, without a reload:
// the colours, the logo, the code line and the module heads, the page icon, the phone's browser bar, and through the
// event 'hiai-design' the open terminals and the diff view. A pick from the list sweeps (hiaiSweep); without the sweep the browser wipes it in from the
// status bar upward (ui.css). The sweep hides the change under cover; with reduced motion a short crossfade does, in opacity only.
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
    const appIcon = document.querySelector('img.app-icon');
    if (appIcon) appIcon.src = '/icon-ai-' + id + '.svg';
    const img = document.querySelector('img.logo');
    if (!img) return;
    const [, , w, h] = ((logo.match(/viewBox="([^"]+)"/) || [])[1] || '').split(/\s+/).map(Number);
    img.src = '/logo-' + id + '.svg';
    if (w && h) img.width = Math.round(28 * w / h);
    await Promise.all([img.decode().catch(() => {}), appIcon ? appIcon.decode().catch(() => {}) : Promise.resolve()]);
  };
  // applies at once, then keeps the pick; a failed save leaves the design on this page and says so
  let picks = 0, wanted; // a later pick wins: an earlier sweep neither lands nor saves after it; wanted is the design the latest pick asked for
  const choose = async (id, sweep) => {
    if (id === (wanted === undefined ? root.dataset.design : wanted)) return; // the same pick again must not cancel the first one's save
    const n = ++picks, was = wanted; wanted = id; // taken before the fetch: picks are ordered by click, not by the fetch that returns first. A pick of the design already shown cancels a sweep on its way to another
    const [d, l, logo] = await Promise.all([data(), lineData(), logoText(id)]);
    if (!l[id]) { if (n === picks) wanted = was; return; }
    if (id === root.dataset.design) return;
    // the window says "still" where its engine would stop on a view transition (desktop/window/src/main.rs page_js)
    const calm = matchMedia('(prefers-reduced-motion: reduce)').matches;
    const colours = d.palettes[d.languages.find(x => x.id === id).palette], palette = colours && { ground: colours.ground.hex, ink: colours.ink.hex, signal: colours.signal.hex };
    const keep = () => fetch('/look', { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify({ design: id }) }).then(r => r.status, () => 0);
    let saving;
    // the sweep: only for a pick the person made on this page; a page load or the window's start call never sweeps.
    // The save starts under full cover, so the window's title bar and icons change while the code covers the page.
    if (sweep && !document.hidden && palette) await hiaiSweep(palette, () => n === picks && apply(id, d, l, logo).then(() => { if (n === picks) saving = keep(); }));
    else if (document.startViewTransition && !(window.hiaiStart || {}).still && !calm) await document.startViewTransition(() => apply(id, d, l, logo)).updateCallbackDone;
    else await apply(id, d, l, logo);
    if (n !== picks) return;
    const ok = await (saving || keep());
    // 403 on a phone that only watches: the pick shows here but is not kept (the computer's "Phone may type" switch)
    note.textContent = ok === 200 ? '' : ok === 403 ? 'The design was not saved: this device may only watch.' : 'The design was not saved.'; note.hidden = ok === 200;
  };
  window.hiaiDesign = id => choose(id);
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
      logoText(l.id).catch(() => { delete svgs[l.id]; }); new Image().src = '/logo-' + l.id + '.svg'; new Image().src = '/icon-ai-' + l.id + '.svg';
      const row = Object.assign(document.createElement('div'), { tabIndex: -1, onclick: () => { close(true); choose(l.id, true); } }), sw = Object.assign(document.createElement('span'), { className: 'sw' });
      row.setAttribute('role', 'menuitemradio'); row.setAttribute('aria-checked', String(l.id === root.dataset.design));
      sw.append(...['ground', 'ink', 'signal'].map(k => Object.assign(document.createElement('i'), { style: 'background:' + d.palettes[l.palette][k].hex })));
      row.append(sw, l.name);
      return row;
    });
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
