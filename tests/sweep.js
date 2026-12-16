// The design change sweep (web/ui.js, S121), checked without a browser: the block between "sweep:begin" and
// "sweep:end" runs against a fake page. Run by tools/ci: node tests/sweep.js. Exits 1 on a miss.
const fs = require('fs'), path = require('path'), vm = require('vm');
const src = fs.readFileSync(path.join(__dirname, '..', 'web', 'ui.js'), 'utf8');
const block = src.slice(src.indexOf('// sweep:begin'), src.indexOf('// sweep:end'));
let bad = 0;
const check = (ok, msg) => { if (!ok) { bad++; console.log('FAIL ' + msg); } };

// 1. load safety, read from the source: only the picker row sweeps; the window start call and a page load never do
check(/window\.hiaiDesign = id => choose\(id\);/.test(src), 'window.hiaiDesign (called on load by the window) must not sweep');
check(/choose\(l\.id, true\)/.test(src), 'the picker row must ask for the sweep');
check((src.match(/hiaiSweep\(/g) || []).length === 3 && /if \(sweep && !document\.hidden/.test(src) && !/rainOn|Code sweep/.test(src), 'hiaiSweep must run only behind the sweep flag, and is never switched off');
check(/if \(calm \|\| document\.hidden\) return Promise\.resolve\(swap\(\)\);\n    return hiaiSweep\(palette\(next\)/.test(src), 'the dragon fire (S122) must also stay behind reduced motion');

// 2. the fake page: a manual clock, a canvas that counts its work
const layout = e => { // any read that forces a layout throws: the sweep must not make one
  for (const k of ['offsetWidth', 'offsetHeight', 'clientWidth', 'clientHeight', 'innerText', 'scrollHeight']) Object.defineProperty(e, k, { get() { throw new Error('layout read: ' + k); } });
  e.getBoundingClientRect = () => { throw new Error('layout read: getBoundingClientRect'); };
  return e;
};
function world({ calm = false, frameMs = 16.7, noCtx = false } = {}) {
  const w = { canvases: [], timers: [], rafs: [], now: 0, removed: [], draws: 0, faded: 0, fills: 0, animations: [], chars: '' };
  let ctxs = 0; const ctx = () => { if (noCtx === true || (noCtx === 'late' && ctxs++ > 0)) return null; const c = { globalAlpha: 1, setTransform() {}, clearRect() {}, fillRect() { w.fills++; }, fillText(ch) { w.draws++; w.chars += ch; }, strokeText(ch) { w.chars += ch; }, drawImage() { w.draws++; if (c.globalAlpha !== 1) w.faded++; }, scale() {} }; return c; };
  const el = tag => {
    const e = layout({ tag, style: {}, attrs: {}, setAttribute(k, v) { e.attrs[k] = v; }, remove() { e.gone = true; w.removed.push(e); }, width: 1, height: 1, getContext: ctx,
      animate: (frames, o) => { w.animations.push(frames); return { finished: Promise.resolve() }; } });
    if (tag === 'canvas') w.canvases.push(e);
    return e;
  };
  const g = {
    document: { createElement: el, body: layout({ append() {} }), documentElement: layout({}) },
    matchMedia: () => ({ matches: calm }), getComputedStyle: () => ({ getPropertyValue: () => '' }),
    innerWidth: 320, innerHeight: 200, globalThis: {}, Math, Promise, Array, setTimeout: () => 0, clearTimeout() {}, cancelAnimationFrame() {},
    requestAnimationFrame: f => { w.rafs.push(f); return w.rafs.length; },
  };
  w.run = () => { while (w.rafs.length && w.now < 10000) { w.now += frameMs; const f = w.rafs.shift(); f(w.now); } };
  w.ctx = vm.createContext(g);
  vm.runInContext(block + ';this.hiaiSweep=hiaiSweep;this.hiaiSweepPhase=hiaiSweepPhase;this.hiaiSweepPlan=hiaiSweepPlan;this.SWEEP_MS=SWEEP_MS;', w.ctx);
  return w;
}
const palette = { ground: 'g', ink: 'i', signal: 's' };

(async () => {
  // 3. the time line: rise, hold, break up, over, in about 1.5 s
  const w0 = world(), { hiaiSweepPhase: phase, hiaiSweepPlan: plan } = w0.ctx;
  check(phase(0).rise === 0 && phase(620).rise === 1 && !phase(300).swap && phase(650).swap, 'rise ends at 620 ms and the design lands under full cover');
  check(phase(700).breakUp === 0 && phase(1130).breakUp > .4 && phase(1130).breakUp < .6 && !phase(1499).over && phase(1500).over, 'break up runs 760 to 1500 ms');
  check(w0.ctx.SWEEP_MS.end >= 1400 && w0.ctx.SWEEP_MS.end <= 1600, 'about 1.5 s in total');
  // 4. slow frames: fewer characters
  check(plan(40).light && plan(40).fill < plan(10).fill && plan(40).cell > plan(10).cell, 'slow measured frames give bigger cells and fewer characters');
  check(!plan(16.7).light, 'normal frames keep the full sweep');

  // 5. a full run: swaps once, under cover, frees its canvases, lets the next one start
  for (const frameMs of [16.7, 60]) {
    const w = world({ frameMs }); let swaps = 0, swapAt = null; const firstAt = frameMs;
    const p = w.ctx.hiaiSweep(palette, () => { swaps++; swapAt = w.now; });
    check(w.canvases.length === 1, 'one canvas only');
    w.run(); await p;
    check(swaps === 1, `frame ${frameMs} ms: the design lands exactly once (${swaps})`);
    check(swapAt !== null && w.canvases[0].gone && w.canvases[0].width === 0 && w.canvases.length === 3 && w.canvases.every(c => c.width === 0), `frame ${frameMs} ms: canvases removed and emptied`);
    check(w.rafs.length === 0 && !w.ctx.hiaiSweep.active, `frame ${frameMs} ms: no frame left queued, sweep free for the next`);
    check(w.draws > 0, 'something was drawn');
    check(w.faded === 0, `frame ${frameMs} ms: every drawImage at full opacity, faded: ${w.faded}`);
    if (frameMs === 60) check(w.draws < 25000, 'slow machine draws less: ' + w.draws);
    // the first 4 real frames chose the plan: 16 px cells normally (320 wide), 24 px cells when slow (14 cells, 336)
    check(w.canvases[0].style.width === (frameMs === 60 ? '336px' : '320px'), `frame ${frameMs} ms: the plan from the first 4 real frames (${w.canvases[0].style.width})`);
    check(swapAt >= firstAt + frameMs + 650, `frame ${frameMs} ms: the clock starts on the first frame after the build (swap at ${swapAt}, built at ${firstAt})`);
    check(w.chars.length > 0 && /^[01]*$/.test(w.chars), `frame ${frameMs} ms: only the digits 0 and 1 are ever drawn as text`);
  }
  // 5b. no layout read from the click to the end (the stub throws on offset, client, innerText, getBoundingClientRect: the runs above passed)
  // 5c. no 2d context: the design still lands, the canvas goes, the sweep is free
  { const w = world({ noCtx: true }); let swaps = 0; await w.ctx.hiaiSweep(palette, () => { swaps++; });
    check(swaps === 1 && w.canvases[0].gone && !w.ctx.hiaiSweep.active, 'no 2d context: lands once, canvas removed, sweep free'); }
  // 5d. the atlas or the sheet gives no context (the main canvas did): the design lands at once, no cover left, sweep free
  { const w = world({ noCtx: 'late' }); let swaps = 0; const p = w.ctx.hiaiSweep(palette, () => { swaps++; }); w.run(); await p;
    check(swaps === 1 && w.canvases[0].gone && !w.ctx.hiaiSweep.active && w.rafs.length === 0, 'no atlas context: lands once, canvas removed, sweep free'); }
  // 6. reduced motion: no canvas, a crossfade in opacity only, the design still lands once
  { const w = world({ calm: true }); let swaps = 0;
    await w.ctx.hiaiSweep(palette, () => { swaps++; });
    check(w.canvases.length === 0 && swaps === 1 && w.animations.length === 2 && w.animations.every(a => a.every(f => Object.keys(f).join() === 'opacity')), 'reduced motion: crossfade by opacity, no canvas'); }
  // 7. a second pick while one sweeps lands at once and starts no second canvas
  { const w = world(); let n = 0; const p = w.ctx.hiaiSweep(palette, () => { n++; }); await w.ctx.hiaiSweep(palette, () => { n += 10; }); w.run(); await p;
    check(n === 11 && w.canvases.filter(c => c.style.cssText).length === 1, 'overlapping pick: applied at once, one canvas'); }
  // 8. two picks in a row (the real choose): the last one stays on screen and is the one saved
  { const cs = src.slice(src.indexOf('  let picks = 0'), src.indexOf('  window.hiaiDesign = id'));
    const shown = [], saved = [], sweeps = [];
    const g = { root: { dataset: { design: 'rust' } }, data: async () => ({ palettes: { p: { ground: { hex: 'g' }, ink: { hex: 'i' }, signal: { hex: 's' } } }, languages: ['css', 'html', 'rust'].map(id => ({ id, palette: 'p' })) }),
      lineData: async () => ({ css: { pages: {} }, html: { pages: {} }, rust: { pages: {} } }), logoText: async () => '', rainOn: () => true, document: { hidden: false },
      matchMedia: () => ({ matches: false }), window: {}, note: { textContent: '' },
      apply: async id => { g.root.dataset.design = id; shown.push(id); },
      hiaiSweep: (pal, swap) => sweeps.length ? Promise.resolve(swap()) : new Promise(r => sweeps.push(() => r(swap()))), // like the real one: a second pick lands at once
      fetch: async (u, o) => { saved.push(JSON.parse(o.body).design); return { status: 200 }; } };
    const ctx = vm.createContext(g); vm.runInContext(cs + ';this.choose=choose;', ctx);
    const a = ctx.choose('css', true); await new Promise(r => setImmediate(r));
    const b = ctx.choose('html', true); await new Promise(r => setImmediate(r));
    sweeps.forEach(f => f()); await Promise.all([a, b]);
    check(g.root.dataset.design === 'html' && saved.join() === 'html', `two picks: html stays on screen and is the one saved (shown ${shown}, saved ${saved})`);
  }
  // 9. the same design picked twice during the break-up: the first pick still saves (once); picks are ordered by click, not by fetch
  for (const slowFirst of [false, true]) {
    const saved = [], sweeps = [], shown = []; let calls = 0;
    const g = { root: { dataset: { design: 'rust' } }, data: async () => { if (slowFirst && calls++ === 0) await new Promise(r => setTimeout(r, 30)); return { palettes: { p: { ground: { hex: 'g' }, ink: { hex: 'i' }, signal: { hex: 's' } } }, languages: ['css', 'html', 'rust'].map(id => ({ id, palette: 'p' })) }; },
      lineData: async () => ({ css: { pages: {} }, html: { pages: {} }, rust: { pages: {} } }), logoText: async () => '', rainOn: () => true, document: { hidden: false },
      matchMedia: () => ({ matches: false }), window: {}, note: { textContent: '' },
      apply: async id => { g.root.dataset.design = id; shown.push(id); },
      hiaiSweep: (pal, swap) => sweeps.length ? Promise.resolve(swap()) : new Promise(r => sweeps.push(() => r(swap()))),
      fetch: async (u, o) => { saved.push(JSON.parse(o.body).design); return { status: 200 }; } };
    const ctx = vm.createContext(g); vm.runInContext(src.slice(src.indexOf('  let picks = 0'), src.indexOf('  window.hiaiDesign = id')) + ';this.choose=choose;', ctx);
    const a = ctx.choose(slowFirst ? 'css' : 'html', true); await new Promise(r => setImmediate(r));
    const b = ctx.choose(slowFirst ? 'html' : 'html', true); await new Promise(r => setTimeout(r, 60));
    sweeps.forEach(f => f()); await Promise.all([a, b]);
    check(g.root.dataset.design === 'html' && saved.join() === 'html', `${slowFirst ? 'a slow first fetch' : 'the same design twice'}: html on screen and saved once (shown ${shown}, saved ${saved})`);
  }
  console.log(bad ? `sweep: ${bad} checks failed` : 'sweep: all checks passed');
  process.exit(bad ? 1 : 0);
})();
