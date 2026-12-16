// Headless check of the Pro Mode switch (the dragon button, S122) on every page that shows a guide. Not part of tools/ci (it needs a browser).
//   HI_AI_ADDR=127.0.0.1:8699 HOME=$(mktemp -d) hi-ai serve --dry &      # a test server, never your own hi.ai
//   NODE_PATH=<folder with playwright-core> node tests/pro_mode.js http://127.0.0.1:8699
// Pro Mode (Dragon mode) on: no guide surface is visible and the menu speaks the Dragon deck. Off: the guided path is back. A reload keeps the choice. Exits 1 on a miss.
const { chromium } = require('playwright-core');
const fs = require('fs'), path = require('path');
const base = process.argv[2] || 'http://127.0.0.1:8650';
const pages = [...fs.readFileSync(path.join(__dirname, '..', 'web', 'guide.js'), 'utf8').matchAll(/^    '(\/[a-z]*)': \{$/gm)].map(m => m[1]);
if (!pages.includes('/setup')) pages.push('/setup');
// every surface Pro Mode must hide: guide cards, Setup welcome, calm cards, git guide, model and dependency tips, first run line
const SURFACES = '.guide, .git-guide, p.firstrun, #first, #later, #smallcount, .rec, .dep, .tip';
let bad = 0;
const check = (ok, msg) => { if (!ok) { bad++; console.log('FAIL ' + msg); } };
const leaks = t => (t.match(/\b(undefined|null|NaN)\b|\{[a-zA-Z_.-]+\}/) || [''])[0]; // a value that never filled in, as shown text

(async () => {
  const browser = await chromium.launch({ executablePath: process.env.CHROME || undefined, args: ['--no-sandbox'] });
  const ctx = await browser.newContext();
  const page = await ctx.newPage();
  const visible = () => page.evaluate(sel => [...document.querySelectorAll(sel)].filter(e => {
    const s = getComputedStyle(e), r = e.getBoundingClientRect();
    return !e.hidden && s.display !== 'none' && s.visibility !== 'hidden' && r.width > 0 && r.height > 0;
  }).map(e => e.id || e.className), SURFACES);
  const sw = () => page.locator('.guide-switch');
  // Setup's first-run chooser stands in for the guide (its CSS hides the guide while the chooser shows)
  const guideShown = async () => page.url().endsWith('/setup') ? page.locator('#chooser').isVisible() : (await visible()).length > 0;
  const menu = async () => (await page.locator('header.top nav a[href="/turn"]').innerText()).split('\n')[0]; // the count badge sits on its own line
  const settle = async () => { await page.waitForFunction(() => !hiaiSweep.active && !document.querySelector('.dragon-stage,.dragon-smoke'), null, { timeout: 15000 }); await page.waitForTimeout(1000); }; // the dragon's story and its fire: clicks during it wait, so wait it out
  const state = async () => (await sw().getAttribute('aria-checked'));
  const errs = []; // console and page errors of the page under test
  page.on('console', m => { if (m.type() === 'error') errs.push(m.text()); });
  page.on('pageerror', e => errs.push(e.message));
  await page.setViewportSize({ width: 1280, height: 720 });
  const shown = () => page.evaluate(() => document.body.innerText);
  // a fresh home is a first run: Idea sends it to Setup, and Setup's chooser shows no guide. Skip the steps and look around (hi.ai.look)
  await page.addInitScript(() => { try { sessionStorage.setItem('hi.ai.look', '1'); } catch (e) { /* private window: the first run page may redirect */ } });
  for (const s of ['models', 'brain', 'harness', 'helper', 'voice', 'git', 'phone', 'updates']) await page.request.post(base + '/setup/skip', { data: { step: s, skip: true }, headers: { origin: base } });
  for (const p of pages) {
    errs.length = 0;
    await page.goto(base + p); await sw().waitFor();
    await page.waitForTimeout(700);
    check(await state() === 'false', `${p}: first run default must be guided (switch unchecked)`);
    check(await sw().getAttribute('role') === 'switch' && await sw().getAttribute('aria-label') === 'Dragon mode' && (await sw().getAttribute('title')).length > 10, `${p}: switch needs role, the name Dragon mode and a tip`);
    check(await menu() === 'Open tasks', `${p}: Guided deck in the menu: ${await menu()}`);
    check(await guideShown(), `${p}: guided default shows a guide surface`);
    { // the words: no raw value on screen, the switch changes the text without a reload, typed text survives it
      const field = page.locator('input:not([type]), input[type=text], input[type=search], textarea').filter({ visible: true }).first();
      const probe = (await field.count()) > 0;
      if (probe) { await field.evaluate(e => e.setAttribute('data-probe', '1')); await page.locator('[data-probe]').fill('kept words'); }
      await page.evaluate(() => { window.__noReload = 1; });
      const guidedText = await shown();
      check(!leaks(guidedText), `${p}: Guided text shows ${leaks(guidedText)}`);
      await sw().focus(); await page.keyboard.press('Space'); await settle();
      const dragonText = await shown();
      check(!leaks(dragonText), `${p}: Dragon text shows ${leaks(dragonText)}`);
      if (dragonText.length < guidedText.length) check(dragonText !== guidedText, `${p}: Dragon text is shorter but no text changed`);
      check(await page.evaluate(() => window.__noReload === 1), `${p}: the switch reloaded the page`);
      if (probe) check(await page.locator('[data-probe]').inputValue() === 'kept words', `${p}: typed text lost on the switch`);
      if (process.env.PICS) await page.screenshot({ path: path.join(process.env.PICS, (p === '/' ? 'index' : p.slice(1)) + '-dragon-1280.png'), fullPage: true });
      await page.keyboard.press('Space'); await settle();
      check(!leaks(await shown()), `${p}: Guided text back shows ${leaks(await shown())}`);
      if (probe) check(await page.locator('[data-probe]').inputValue() === 'kept words', `${p}: typed text lost on the switch back`);
    }
    await sw().focus(); await page.keyboard.press('Space'); // keyboard, no reload
    await settle();
    check(await state() === 'true', `${p}: Space turns Dragon mode on`);
    check(await menu() === 'Queue', `${p}: Dragon deck in the menu: ${await menu()}`);
    check(await page.evaluate(() => document.documentElement.dataset.deck === 'dragon' && localStorage.getItem('hi.ai.guide') === 'off'), `${p}: the old Guide key reads off`);
    check((await visible()).length === 0, `${p}: Dragon mode on, still visible: ${await visible()}`);
    await page.keyboard.press('Space'); await settle();
    check(await state() === 'false' && await guideShown() && await menu() === 'Open tasks', `${p}: Dragon mode off brings the guide and the Guided words back`);
    if (p === pages[0]) { // three clicks inside one fire: the last ask wins, the fire's own late swap must not undo it
      const fire = await page.evaluate(() => { const b = document.querySelector('.guide-switch'); b.click(); const on = !!hiaiSweep.active; b.click(); b.click(); return on; });
      await settle();
      check(await state() === String(!fire), `${p}: three fast clicks (fire ${fire}) must end on the last ask, got aria-checked ${await state()}`);
      if (!fire) { await sw().focus(); await page.keyboard.press('Space'); await settle(); }
    }
    await page.keyboard.press('Space'); await settle();
    await page.reload(); await sw().waitFor(); await page.waitForTimeout(700);
    check(await state() === 'true' && (await visible()).length === 0 && await menu() === 'Queue', `${p}: choice held after reload, visible: ${await visible()}`);
    await page.keyboard.press('Tab'); // leave focus alone; turn off for the next page
    await sw().focus(); await page.keyboard.press('Space'); await settle();
    check(errs.length === 0, `${p}: console error: ${errs.join(' | ')}`);
    console.log('ok ' + p);
  }
  await browser.close();
  console.log(bad ? `${bad} failed` : `pro mode: ${pages.length} pages ok`);
  process.exit(bad ? 1 : 0);
})();
