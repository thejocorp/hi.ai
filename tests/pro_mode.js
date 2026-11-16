// Headless check of the Pro Mode switch on every page that shows a guide. Not part of tools/ci (it needs a browser).
//   HI_AI_ADDR=127.0.0.1:8699 HOME=$(mktemp -d) hi-ai serve --dry &      # a test server, never your own hi.ai
//   NODE_PATH=<folder with playwright-core> node tests/pro_mode.js http://127.0.0.1:8699
// Pro Mode on: no guide surface is visible. Off: the guided path is back. A reload keeps the choice. Exits 1 on a miss.
const { chromium } = require('playwright-core');
const fs = require('fs'), path = require('path');
const base = process.argv[2] || 'http://127.0.0.1:8650';
const pages = [...fs.readFileSync(path.join(__dirname, '..', 'web', 'guide.js'), 'utf8').matchAll(/^    '(\/[a-z]*)': \{$/gm)].map(m => m[1]);
if (!pages.includes('/setup')) pages.push('/setup');
// every surface Pro Mode must hide: guide cards, Setup welcome, calm cards, git guide, model and dependency tips, first run line
const SURFACES = '.guide, .git-guide, p.firstrun, #first, #later, #smallcount, .rec, .dep, .tip';
let bad = 0;
const check = (ok, msg) => { if (!ok) { bad++; console.log('FAIL ' + msg); } };

(async () => {
  const browser = await chromium.launch({ executablePath: process.env.CHROME || undefined, args: ['--no-sandbox'] });
  const ctx = await browser.newContext();
  const page = await ctx.newPage();
  const visible = () => page.evaluate(sel => [...document.querySelectorAll(sel)].filter(e => {
    const s = getComputedStyle(e), r = e.getBoundingClientRect();
    return !e.hidden && s.display !== 'none' && s.visibility !== 'hidden' && r.width > 0 && r.height > 0;
  }).map(e => e.id || e.className), SURFACES);
  const sw = () => page.locator('.guide-switch');
  const state = async () => (await sw().getAttribute('aria-checked'));
  for (const p of pages) {
    await page.goto(base + p); await sw().waitFor();
    await page.waitForTimeout(700);
    check(await state() === 'false', `${p}: first run default must be guided (switch unchecked)`);
    check(await sw().getAttribute('role') === 'switch' && /Pro Mode/.test(await sw().innerText()), `${p}: switch needs role and the label Pro Mode`);
    check((await visible()).length > 0, `${p}: guided default shows a guide surface`);
    await sw().focus(); await page.keyboard.press('Space'); // keyboard, no reload
    await page.waitForTimeout(300);
    check(await state() === 'true', `${p}: Space turns Pro Mode on`);
    check((await visible()).length === 0, `${p}: Pro Mode on, still visible: ${await visible()}`);
    await page.keyboard.press('Space'); await page.waitForTimeout(300);
    check(await state() === 'false' && (await visible()).length > 0, `${p}: Pro Mode off brings the guide back`);
    await page.keyboard.press('Space'); await page.waitForTimeout(300);
    await page.reload(); await sw().waitFor(); await page.waitForTimeout(700);
    check(await state() === 'true' && (await visible()).length === 0, `${p}: choice held after reload, visible: ${await visible()}`);
    await page.keyboard.press('Tab'); // leave focus alone; turn off for the next page
    await sw().focus(); await page.keyboard.press('Space'); await page.waitForTimeout(200);
    console.log('ok ' + p);
  }
  await browser.close();
  console.log(bad ? `${bad} failed` : `pro mode: ${pages.length} pages ok`);
  process.exit(bad ? 1 : 0);
})();
