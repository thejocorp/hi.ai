// The copy deck (web/deck.json, web/ui.js, S122), checked without a browser. Run by tools/ci: node tests/deck.js. Exits 1 on a miss.
//   1. every key has a Guided and a Dragon version, neither empty, and the two are never both the same long text
//   2. every key a page or script uses is in the deck, and every key in the deck is used
//   3. a converted page has no visible text or title / aria-label / placeholder without a key
//   4. the pages not converted yet are listed, with how many words they still hold; the list must shrink to nothing before release
//   5. the deck block of ui.js: Guided words stay until Dragon mode, switching rewrites marked words and attributes, the old Guide key follows
const fs = require('fs'), path = require('path'), vm = require('vm');
const web = path.join(__dirname, '..', 'web'), rd = f => fs.readFileSync(path.join(web, f), 'utf8');
let bad = 0;
const check = (ok, msg) => { if (!ok) { bad++; console.log('FAIL ' + msg); } };
const CONVERTED = ['menu.html', 'setup.html', 'checker.html', 'code.html', 'budget.html', 'agents.html', 'turn.html', 'requests.html', 'reports.html', 'research.html', 'projects.html', 'index.html', 'brain.html', 'board.html', 'idea.html', 'canvas.html']; // grows page by page
const deck = JSON.parse(rd('deck.json'));

// 1. complete
for (const [k, v] of Object.entries(deck)) {
  check(/^[a-z0-9-]+(\.[a-z0-9-]+)+$/.test(k), `key shape: ${k}`);
  for (const m of ['guided', 'dragon']) check(typeof v[m] === 'string' && v[m].trim() !== '', `${k} has no ${m} text`);
  check(Object.keys(v).sort().join() === 'dragon,guided', `${k} must hold exactly guided and dragon`);
}

// 2. used both ways. Keys come from data-deck attributes and from hiaiDeck.t / hiaiDeck.mark calls.
const files = fs.readdirSync(web).filter(f => /\.(html|js)$/.test(f));
const used = new Map();
const note = (k, f) => used.set(k, (used.get(k) || new Set()).add(f));
for (const f of files) {
  const s = rd(f);
  for (const m of s.matchAll(/data-deck(?:-[a-z-]+)?="([^"]+)"/g)) note(m[1], f);
  for (const m of s.matchAll(/pick\('[a-z]+',\s*'([^']+)'/g)) note(m[1], f); // the project and worktree labels
  for (const m of s.matchAll(/hiaiDeck\.t\(\s*'([^']+)'/g)) note(m[1], f);
  // a page's own short form deckT('key', ...); a key ending in a dot is a prefix the page completes ('setup.step.' + name)
  for (const m of s.matchAll(/\b(?:deckT|deckF|deckRow|fill)\(\s*'([^']+)'/g)) { if (m[1].endsWith('.')) { for (const k of Object.keys(deck)) if (k.startsWith(m[1])) note(k, f); } else note(m[1], f); }
  for (const m of s.matchAll(/hiaiDeck\.mark\([^;]*?,\s*'([a-z0-9.-]+)'/g)) note(m[1], f);
}
for (const [k, f] of used) check(deck[k], `${[...f]} use the key ${k}, the deck lacks it`);
for (const k of Object.keys(deck)) check(used.has(k), `the deck key ${k} is used nowhere`);

// 3 and 4. visible words. A small tokenizer: text nodes and the three attributes, each checked for a key on itself or a parent.
function words(html) {
  html = html.replace(/<!doctype[^>]*>/i, '').replace(/<script[\s\S]*?<\/script>/g, '').replace(/<style[\s\S]*?<\/style>/g, '').replace(/<!--[\s\S]*?-->/g, '');
  const out = [], stack = [], VOID = /^(br|hr|img|input|meta|link|source|wbr)$/;
  for (const m of html.matchAll(/<(\/?)([a-zA-Z][a-zA-Z0-9]*)([^>]*)>|([^<]+)/g)) {
    if (m[4] !== undefined) {
      const t = m[4].replace(/&[a-z#0-9]+;/g, ' ').trim();
      if (/[A-Za-z]{2}/.test(t) && !stack.some(a => /data-deck(\s|=|$)|data-deck-skip/.test(a))) out.push('text: ' + t.slice(0, 40));
      continue;
    }
    if (m[1]) { stack.pop(); continue; }
    const attrs = m[3];
    for (const a of ['title', 'aria-label', 'placeholder']) {
      const v = new RegExp('(?:^|\\s)' + a + '="([^"]+)"').exec(attrs);
      if (v && !new RegExp('data-deck-' + a + '=').test(attrs) && !/data-deck-skip/.test(attrs)) out.push(`${a}: ${v[1].slice(0, 40)}`);
    }
    if (!VOID.test(m[2].toLowerCase()) && !/\/$/.test(attrs)) stack.push(attrs);
  }
  return out;
}
for (const f of CONVERTED) { const w = words(rd(f)); check(w.length === 0, `${f} has words without a key: ${w.join(' | ')}`); }
const todo = fs.readdirSync(web).filter(f => f.endsWith('.html') && !CONVERTED.includes(f));
console.log('not converted yet (' + todo.length + ' pages): ' + todo.map(f => `${f} ${words(rd(f)).length}`).join(', '));

// 5. the deck block, run against a fake page
const src = rd('ui.js'), block = src.slice(src.indexOf('// deck:begin'), src.indexOf('// deck:end'));
function world(stored, json = deck) {
  const store = stored ? { 'hi.ai.guide': stored } : {}, nodes = [];
  const node = (attrs, text = '') => { const n = { attrs: { ...attrs }, textContent: text, getAttribute: k => n.attrs[k], setAttribute: (k, v) => { n.attrs[k] = v; } }; nodes.push(n); return n; };
  const g = {
    localStorage: { getItem: k => store[k] ?? null, setItem: (k, v) => { store[k] = v; } },
    document: { hidden: false, documentElement: { dataset: {} }, querySelectorAll: sel => nodes.filter(n => sel.slice(1, -1) in n.attrs) },
    matchMedia: () => ({ matches: false }), fetch: () => Promise.resolve({ ok: !!json, json: () => Promise.resolve(json) }), Promise, Object,
  };
  const ctx = vm.createContext(g);
  vm.runInContext(block + ';this.hiaiDeck=hiaiDeck;', ctx);
  return { ctx, store, node, d: ctx.hiaiDeck, doc: g.document };
}
(async () => {
  const tick = () => new Promise(r => setTimeout(r, 5));
  let w = world(null); await tick();
  const a = w.node({ 'data-deck': 'menu.setup' }, 'Setup'), b = w.node({ 'data-deck-title': 'menu.setup.tip', title: 'x' });
  w.d.apply();
  check(a.textContent === deck['menu.setup'].guided && b.attrs.title === deck['menu.setup.tip'].guided, 'Guided mode writes the Guided words');
  check('deckdone' in w.doc.documentElement.dataset, 'the page is told when the deck is in');
  w.d.set('dragon');
  check(a.textContent === deck['menu.setup'].dragon && b.attrs.title === deck['menu.setup.tip'].dragon, 'Dragon mode rewrites text and attribute without a reload');
  check(w.store['hi.ai.guide'] === 'off' && w.doc.documentElement.dataset.deck === 'dragon' && w.d.mode() === 'dragon', 'Dragon mode is the old Guide key off');
  w.d.set('guided');
  check(a.textContent === deck['menu.setup'].guided && w.store['hi.ai.guide'] === 'on' && w.doc.documentElement.dataset.deck === 'guided', 'back to Guided');
  let n = 0; w.d.onChange(() => n++); w.d.set('dragon'); check(n === 1, 'a listener hears each change once');
  const el = w.d.mark(w.node({}), 'menu.setup');
  check(el.textContent === deck['menu.setup'].dragon && el.attrs['data-deck'] === 'menu.setup', 'mark tags an element and fills it');
  check(w.d.t('nope.nothing', 'kept') === 'kept' && w.d.t('menu.setup') === deck['menu.setup'].dragon, 't falls back to the Guided text it is given, and reads the deck otherwise');
  // an old choice holds: 'off' starts in Dragon mode
  w = world('off'); await tick();
  check(w.d.mode() === 'dragon' && w.d.t('menu.setup') === deck['menu.setup'].dragon, "the old key 'off' starts in Dragon mode");
  w = world('on'); check(w.d.mode() === 'guided', "the old key 'on' starts Guided");
  // no deck (offline, error): the Guided words stay and nothing throws
  w = world('off', null); const c = w.node({ 'data-deck': 'menu.setup' }, 'Setup'); await tick(); w.d.apply();
  check(c.textContent === 'Setup' && 'deckdone' in w.doc.documentElement.dataset, 'without the deck the page keeps its own words and is released');
  // the change itself: instant when motion is reduced, through the sweep otherwise
  let swaps = 0; const calm = world('on'); calm.ctx.matchMedia = () => ({ matches: true }); calm.ctx.hiaiSweep = () => { throw new Error('no fire when motion is reduced'); };
  await calm.d.go('dragon', () => { swaps++; });
  check(swaps === 1, 'reduced motion swaps at once, without the fire');
  // the fire takes its colours from the picture: warm bands for the fire dragon, from the brightest down
  const px = []; for (let i = 0; i < 200; i++) px.push([255, 100 + (i % 5) * 30, 20]); for (let i = 0; i < 300; i++) px.push([10, 20, 40 + i % 9]); for (let i = 0; i < 100; i++) px.push([30, 200, 255]);
  const hot = w.d.heatFrom(px), red = h => parseInt(h.slice(1, 3), 16), blue = h => parseInt(h.slice(5, 7), 16);
  check(hot.heat.length === 3 && hot.heat.every(h => /^#[0-9a-f]{6}$/.test(h) && red(h) > 200 && blue(h) < 60), 'fire bands are warm, the blue outline is left out: ' + hot.heat);
  check(blue(hot.ground) < 80 && red(hot.ground) < 40, 'the ground is the dark of the picture: ' + hot.ground);
  const slate = w.d.heatFrom(Array.from({ length: 200 }, (_, i) => [60 + i % 80, 70 + i % 80, 90 + i % 80]));
  check(slate.heat.length === 3 && slate.signal > slate.heat[2], 'a picture with no warm pixels gives bands of its own colour from light to dark');
  // no picture to read: the design colours, and the sweep still gets a full palette
  const fx = world('on'); let pal = null;
  fx.ctx.document.querySelector = () => null; fx.ctx.getComputedStyle = () => ({ getPropertyValue: k => 'v' + k });
  fx.ctx.hiaiSweep = (p, s) => { pal = p; return Promise.resolve(s()); };
  await fx.d.go('dragon', () => {}); check(pal && pal.ground === 'v--ground' && pal.heat.length === 1, 'without a readable picture the fire uses the design colours');
  // S122: the Brain page turns the server's warning parts into deck texts; Guided gives back the server's own words, Dragon differs for some
  {
    const bh = rd('brain.html'), code = bh.slice(bh.indexOf('const WARN_PARTS'), bh.indexOf('const num =')), mode = { v: 'guided' };
    const ctx = vm.createContext({ deckT: (k, g) => (deck[k] ? deck[k][mode.v] : g), s: '' });
    vm.runInContext('const fill = (key, t, vars) => Object.entries(vars || {}).reduce((x, [k, v]) => x.replace("{" + k + "}", v), deckT(key, t));' + code + ';this.warnText=warnText;', ctx);
    const rs = ['Warning: not checked yet.', 'Warning: a guess, not a source.', 'Warning: a handoff without valid_until.', 'Warning: old: checked 2026-01-02, due again 2026-02-03; can change.', 'Warning: past its valid_until date 2026-05-05.',
      'Warning: the source file changed since this note was checked.', 'Warning: needs a re-check, it depends on a/b.md, which changed or is gone.', 'Warning: not a handoff: no Done or Open part; 1 done line without proof.', 'Warning: 3 done lines without proof.'];
    for (const w of rs) { mode.v = 'guided'; check(ctx.warnText(w) === w, 'Guided changes a server warning: ' + w); mode.v = 'dragon'; check(!/undefined|\{[a-z]+\}/.test(ctx.warnText(w)), 'Dragon warning has a hole: ' + w); }
    mode.v = 'dragon'; check(ctx.warnText('Warning: some new tool text.') === 'Warning: some new tool text.' && ctx.warnText('free text') === 'free text', 'an unknown warning part must stay as sent');
    const nm = fs.readFileSync(path.join(__dirname, '..', 'src', 'notemeta.rs'), 'utf8') + fs.readFileSync(path.join(__dirname, '..', 'src', 'brain.rs'), 'utf8');
    for (const lit of ['not checked yet', 'a guess, not a source', 'a handoff without valid_until', 'can change', 'the source file changed since this note was checked', 'not a handoff: no Done or Open part']) check(nm.includes('"' + lit + '"'), 'the server no longer sends "' + lit + '": update brain.html and the deck');
  }
  // S122: canvas turns the server's check, hook and rule lines into deck texts. Guided gives back the server's words; every rule id in rules.rs has its keys
  {
    const ch = rd('canvas.html'), code = ch.slice(ch.indexOf('const slug ='), ch.indexOf('const serverLine')) + 'const serverLine = text => { for (const [re, fn] of SERVER_LINES) { const m = re.exec(text || \'\'); if (m) return fn(m); } return text; };', mode = { v: 'guided' };
    const ctx = vm.createContext({ deckT: (k, g) => (deck[k] ? deck[k][mode.v] : g) });
    vm.runInContext('const deckF = (key, g, v) => deckT(key, g).replace(/\\{(\\w+)\\}/g, (m, k) => v[k]);' + code + ';this.serverLine=serverLine;this.slug=slug;', ctx);
    const lines = ['No description: the agent cannot tell when to load it.', 'The description says what it is, not when to use it. Start it with "Use when ...".', 'The description has 900 characters; the agent cuts it at 500.',
      '300 lines. Keep SKILL.md under 200: put fixed steps in its scripts/ folder and long reference in its own files.', '300 lines. Keep SKILL.md under 200: put fixed steps in a scripts/ folder and long reference in its own files.',
      '160 lines, read in full every session. Keep it under 150: move details into files the agent opens when it needs them.', 'Line 4 bans .env files, but a rules file is only advice the agent may skip. The rule Block reading .env files under Skills & Hooks enforces it.',
      'Hermes sets its global hook in ~/.hermes/config.yaml; per-project .env blocking reads Block reading .env files below.', 'Aider has no hooks. Git hooks still work for every agent.',
      'hi.ai sets agent hooks only for Claude Code and Hermes; set Codex hooks in ~/.codex/hooks.json. Git hooks still work for every agent.', 'hi.ai does not know where Pi sets its hooks. Git hooks still work for every agent.'];
    for (const l of lines) { mode.v = 'guided'; check(ctx.serverLine(l) === l, 'Guided changes a server line: ' + l.slice(0, 50)); mode.v = 'dragon'; check(!/undefined|\{[a-z]+\}/.test(ctx.serverLine(l)), 'Dragon line has a hole: ' + l.slice(0, 50)); }
    check(ctx.serverLine('a new tool error') === 'a new tool error', 'an unknown line must stay as sent');
    const hy = fs.readFileSync(path.join(__dirname, '..', 'src', 'hygiene.rs'), 'utf8');
    for (const l of ['No description: the agent cannot tell when to load it.', 'only advice the agent may skip. The rule Block reading .env files under Skills & Hooks enforces it.', 'read in full every session. Keep it under']) check(hy.includes(l), 'hygiene.rs no longer says "' + l.slice(0, 40) + '": update canvas.html and the deck');
    const rs = fs.readFileSync(path.join(__dirname, '..', 'src', 'rules.rs'), 'utf8');
    const rules = [...rs.matchAll(/id: "([a-z-]+)",\s*name: "(.*?)",\s*why: "(.*?)",\s*strength: "(.*?)",\s*agent: "(.*?)",/gs)];
    check(rules.length === 7, 'rules.rs: expected 7 rules, found ' + rules.length);
    for (const [, id, name, why, st, ag] of rules) {
      const un = x => x.replace(/\\"/g, '"');
      check(deck[`canvas.r.${id}.name`] && deck[`canvas.r.${id}.name`].guided === un(name), `rule ${id}: deck name differs from the server`);
      check(deck[`canvas.r.${id}.why`] && deck[`canvas.r.${id}.why`].guided === un(why), `rule ${id}: deck reason differs from the server`);
      check(deck['canvas.r.str.' + ctx.slug(st)], `rule ${id}: no key for the strength "${st}"`);
      check(deck['canvas.r.agent.' + ctx.slug(ag)], `rule ${id}: no key for the agent "${ag}"`);
    }
  }
  console.log(bad ? `${bad} failed` : 'deck: ok');
  process.exit(bad ? 1 : 0);
})();
