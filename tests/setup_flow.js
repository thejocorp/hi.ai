// Headless check of the Setup chooser, Express, Manual, Skip for now, Dragon mode and step 1 (v0.1.3). Not part of tools/ci (it needs a browser).
//   HI_AI_ADDR=127.0.0.1:8699 HOME=$(mktemp -d) hi-ai serve --dry &      # a real test copy with its own port and an empty home, never your own hi.ai
//   NODE_PATH=<folder with playwright-core> HI_AI_BIN=<hi-ai> node tests/setup_flow.js http://127.0.0.1:8699
// The flow, skip, hardware, platform, setup, sign-in, verify and brain routes are the real ones. Only what needs the internet or a download
// is answered here: the update check, the small model and the first answer. Step 1 is also run against fixture servers (HI_AI_BIN) for
// five hardware profiles and five platform cases. Exits 1 on a miss.
const { chromium } = require('playwright-core');
const fs = require('fs'), os = require('os'), path = require('path'), cp = require('child_process');
let base = process.argv[2] || 'http://127.0.0.1:8699';
const servers = [];
// with HI_AI_BIN every test gets its own real server, a fresh port and an empty home, so no test sees another one's choices
async function fresh() {
  if (!process.env.HI_AI_BIN) return;
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'hiai-flow-')), port = 8740 + servers.length;
  const srv = cp.spawn(process.env.HI_AI_BIN, ['serve', '--dry'], { env: { ...process.env, HI_AI_ADDR: '127.0.0.1:' + port, HOME: dir }, stdio: 'ignore' });
  servers.push({ srv, dir }); base = 'http://127.0.0.1:' + port;
  for (let i = 0; i < 40; i++) { try { if ((await fetch(base + '/setup/flow.json')).ok) return; } catch (e) { /* not up yet */ } await new Promise(r => setTimeout(r, 250)); }
}
const STEPS = ['computer', 'models', 'brain', 'harness', 'helper', 'voice', 'git', 'phone', 'updates'];
let bad = 0;
const check = (ok, msg) => { if (!ok) { bad++; console.log('FAIL ' + msg); } };

// what is answered here: the downloads and the network; posts records every write the page made
function mock() { return { posts: [], small: false }; }
const reset = async page => { for (const x of STEPS) await page.request.post(base + '/setup/skip', { data: { step: x, skip: false }, headers: { origin: base } }); };
const states = async page => Object.fromEntries((await (await page.request.get(base + '/setup/flow.json')).json()).steps.map(x => [x.step, x.state]));
async function open(browser, m, dragon) {
  await fresh();
  const ctx = await browser.newContext({ viewport: { width: 1280, height: 900 } });
  await ctx.addInitScript(d => { try { localStorage.setItem('hi.ai.guide', d ? 'off' : 'on'); } catch (e) { /* kept as is */ } }, !!dragon);
  const page = await ctx.newPage(), json = (route, body, status) => route.fulfill({ status: status || 200, contentType: 'application/json', body: JSON.stringify(body) });
  await page.route('**/*', route => {
    const r = route.request(), p = new URL(r.url()).pathname, post = r.method() === 'POST', body = post ? (r.postData() ? JSON.parse(r.postData()) : {}) : null;
    if (post) m.posts.push(p);
    // the model download is not run here, so once it is "done" the real flow answer is shown with Models done
    if (p === '/setup/flow.json' && m.small) { return route.fetch().then(async res => { const f = await res.json(); const x = f.steps.find(q => q.step === 'models'); if (x && x.state !== 'skipped') { x.state = 'done'; x.reason = 'ready'; x.needs = null; } f.current = (f.steps.find(q => q.state === 'todo') || {}).step || null; return json(route, f); }); }
    if (p === '/setup/small-model' && post) { m.small = true; return json(route, {}); }
    if (p === '/setup/small-model.json' && m.small) return json(route, { running: false, done: 1, total: 1, error: null, set_up: true, answers: true });
    if (p === '/updates/check' && post) return json(route, {});
    if (p === '/setup/first-answer' && post) return json(route, { question: 'What is hi.ai?', answer: 'A place where your agents work together.' });
    return route.continue();
  });
  page.on('pageerror', e => check(false, 'page error: ' + e.message));
  await reset(page); await page.goto(base + '/setup'); await page.waitForTimeout(600);
  return { ctx, page };
}
const vis = (page, id) => page.locator('#' + id).isVisible();
// Brain (S108): every memory option is listed once, OpenViking has one install button, and every visible button of the step acts.
// Downloads and installs are answered here with an empty reply; a button that posts or changes the step counts as acting.
async function brainCheck(page, tag) {
  const posts = [];
  await page.route('**/*', route => {
    const r = route.request(), p = new URL(r.url()).pathname;
    if (r.method() === 'POST') posts.push(p);
    if (r.method() === 'POST' && (p.startsWith('/brain/viking/') || p === '/setup/local/embed/begin')) return route.fulfill({ status: 200, contentType: 'application/json', body: '{}' });
    return route.continue();
  });
  const card = page.locator('#brainchoice');
  await page.waitForSelector('#brainopts .offer', { timeout: 5000 }).catch(() => 0);
  const names = await card.locator('#brainopts > .offer > b').allInnerTexts();
  check(names.length === 3 && new Set(names).size === 3, `${tag}: each brain option must appear once: ${names}`);
  check(names.includes('Notes only') && (names.includes('Notes and search by meaning') || names.includes('Notes and meaning search')) && names.includes('Other memory tools'), `${tag}: a brain option is missing: ${names}`);
  check(await card.locator('button:visible', { hasText: 'OpenViking' }).count() <= 1, `${tag}: OpenViking has more than one button`);
  const total = await card.locator('button:visible').count();
  for (let i = 0; i < total; i++) {
    const b = card.locator('button:visible').nth(i);
    if (!(await b.count()) || await b.isDisabled() || await b.getAttribute('aria-pressed') === 'true') continue;
    const label = (await b.innerText()).trim(), before = await card.innerText(), sent = posts.length;
    await b.click({ timeout: 3000 }).catch(e => check(false, `${tag}: brain button "${label}" cannot be clicked: ${e.message.split('\n')[0]}`));
    await page.waitForTimeout(400);
    check(posts.length > sent || (await card.innerText()) !== before, `${tag}: brain button "${label}" does nothing`);
  }
  check(await page.locator('#brainchoice [data-items="brain"]').count() === 0, `${tag}: the brain step has a second card`);
}

(async () => {
  const browser = await chromium.launch({ executablePath: process.env.CHROME || undefined, args: ['--no-sandbox'] });

  { // Guided, first visit: the chooser offers three choices and the step bar shows the nine steps
    const m = mock(), { ctx, page } = await open(browser, m);
    check(await vis(page, 'chooser'), 'Guided: the chooser must show while steps are todo');
    for (const id of ['pick-express', 'pick-manual', 'pick-skip']) check(await vis(page, id), `Guided: ${id} missing`);
    check(await page.locator('#stepbar li').count() === 9, 'the step bar must show nine steps');
    check(!(await vis(page, 'wizard')) && !(await vis(page, 'express')), 'Guided: only the chooser at first');
    const harness = await page.locator('#stepbar li').nth(3).innerText();
    check(/Harness/.test(harness), 'step four is Harness');
    await ctx.close();
  }

  { // Express: one summary, one yes, steps run, a real first answer; opt-in steps stay off, sign-in steps are listed as needs you
    const m = mock(), { ctx, page } = await open(browser, m);
    await page.click('#pick-express'); await page.waitForSelector('#xyes:enabled');
    const rows = await page.locator('#xrows li').allInnerTexts();
    check(rows.length === 9, `Express lists ${rows.length} rows, not nine`);
    check(rows.some(r => /Voice/.test(r) && /off/i.test(r)) && rows.some(r => /Phone/.test(r) && /off/i.test(r)), 'Express: voice and phone must stay off');
    check(rows.some(r => /Git/.test(r) && /needs you/i.test(r)), 'Express: git must be listed as needs you');
    check(m.posts.length === 0, 'Express must write nothing before the yes: ' + m.posts);
    await page.click('#xyes'); await page.waitForSelector('#xanswer:not([hidden])', { timeout: 15000 });
    check((await page.locator('#answer').innerText()).includes('agents work together'), 'Express must end with a real first answer');
    check(m.posts.includes('/setup/small-model') && m.posts.includes('/brain/choose') && m.posts.includes('/updates/check'), 'Express ran its steps: ' + m.posts);
    check(!m.posts.some(p => /voice|phone|git|signin|install/.test(p)), 'Express touched an opt-in or sign-in step: ' + m.posts);
    { const st = await states(page); check(st.brain === 'done' && st.git === 'todo' && st.voice === 'todo', 'Express left the wrong states: ' + JSON.stringify(st)); }
    await ctx.close();
  }

  { // Manual: one step at a time with three parts, Back, Skip, Next; skipping all lands in the app
    const m = mock(), { ctx, page } = await open(browser, m);
    await page.click('#pick-manual');
    check(await vis(page, 'wizard') && await vis(page, 'wiznav'), 'Manual: the wizard must show');
    for (const part of ['wiz-what', 'wiz-why', 'wiz-skip']) check((await page.locator('#' + part).innerText()).length > 10, `Manual: ${part} is empty`);
    check(/Step 1 of 9/i.test(await page.locator('#wiz-h').innerText()), 'Manual opens on the first open step: ' + await page.locator('#wiz-h').innerText());
    // the computer is read (done) but every later step is untouched: a first-time person still starts at step 1
    await page.goto(base + '/setup'); await page.waitForTimeout(600); await page.click('#pick-manual');
    check(/Step 1 of 9/i.test(await page.locator('#wiz-h').innerText()), 'Manual must start at step 1 for a person who has not been through Setup: ' + await page.locator('#wiz-h').innerText());
    check(!(await vis(page, 'wizskip')), 'the computer step has no Skip');
    await page.click('#wiznext'); check(/Step 2 of 9/i.test(await page.locator('#wiz-h').innerText()), 'Next goes to step two');
    await page.click('#wizback'); check(/Step 1 of 9/i.test(await page.locator('#wiz-h').innerText()), 'Back goes to step one');
    await page.click('#wiznext');
    for (let i = 0; i < 9 && !page.url().endsWith('/idea'); i++) { await page.waitForTimeout(500); if (page.url().endsWith('/idea')) break; await page.click(await vis(page, 'wizskip') ? '#wizskip' : '#wiznext', { timeout: 3000 }).catch(() => 0); } // a step that is already done has no Skip
    await page.waitForURL('**/idea', { timeout: 5000 }).catch(() => 0);
    check(page.url().endsWith('/idea'), 'Manual: skipping every step must land in the app: ' + page.url());
    { const st = await states(page); check(STEPS.filter(s => s !== 'computer').every(s => st[s] === 'skipped' || st[s] === 'done'), 'Manual: every step should be skipped or already done: ' + JSON.stringify(st)); }
    await ctx.close();
  }

  { // Skip for now: straight to the app, every step stays todo, the chooser comes back, Setup shows what is left, Setup can reopen the chooser
    const m = mock(), { ctx, page } = await open(browser, m);
    await page.click('#pick-skip'); await page.waitForURL('**/idea', { timeout: 5000 }).catch(() => 0);
    check(page.url().endsWith('/idea'), 'Skip for now goes to the app');
    check(!Object.values(await states(page)).includes('skipped') && m.posts.length === 0, 'Skip for now must change nothing');
    await page.goto(base + '/setup'); await page.waitForTimeout(600);
    check(await vis(page, 'chooser'), 'the chooser must come back');
    check(/Still open/.test(await page.locator('#chooser-left').innerText()), 'the chooser must say what is left');
    // a finished flow shows the whole page and a way back to the chooser: skipping every step ends it
    for (const s of STEPS.slice(1)) await page.request.post(base + '/setup/skip', { data: { step: s, skip: true }, headers: { origin: base } });
    await page.reload(); await page.waitForTimeout(600);
    check(!(await vis(page, 'chooser')) && await vis(page, 'reopenbtn'), 'all done: the page shows with a way to reopen the chooser');
    await page.click('#reopenbtn'); check(await vis(page, 'chooser'), 'Reopen brings the chooser back');
    await ctx.close();
  }

  { // keyboard only: Tab to a control, Enter or Space to press it; after each move focus sits in the step panel and the live text changes
    const m = mock(), { ctx, page } = await open(browser, m);
    const tabTo = async id => { for (let i = 0; i < 80; i++) { if (await page.evaluate(i2 => document.activeElement && document.activeElement.id === i2, id)) return true; await page.keyboard.press('Tab'); } return false; };
    const live = () => page.locator('#live').innerText(), focus = () => page.evaluate(() => document.activeElement.id);
    check(await tabTo('pick-manual'), 'keyboard: Tab never reached Manual');
    let before = await live(); await page.keyboard.press('Enter');
    check(await focus() === 'wizard' && /Step 1 of 9/i.test(await live()) && await live() !== before, `keyboard: Manual must focus the step panel and say Step 1, focus ${await focus()}, live "${await live()}"`);
    check(await tabTo('wiznext'), 'keyboard: Tab never reached Next');
    before = await live(); await page.keyboard.press('Enter');
    check(await focus() === 'wizard' && /Step 2 of 9/i.test(await live()) && await live() !== before, `keyboard: Next must move focus to the step panel and say Step 2, focus ${await focus()}, live "${await live()}"`);
    check(await tabTo('wizback'), 'keyboard: Tab never reached Back');
    before = await live(); await page.keyboard.press('Enter');
    check(await focus() === 'wizard' && /Step 1 of 9/i.test(await live()) && await live() !== before, `keyboard: Back must say Step 1, focus ${await focus()}, live "${await live()}"`);
    await tabTo('wiznext'); await page.keyboard.press('Enter'); // step 2, where Skip exists
    check(await tabTo('wizskip'), 'keyboard: Tab never reached Skip');
    before = await live(); await page.keyboard.press('Space'); await page.waitForTimeout(300);
    check((await states(page)).models === 'skipped' && await focus() === 'wizard' && /Step 3 of 9/i.test(await live()) && await live() !== before, `keyboard: Skip must skip Models and land on step 3, focus ${await focus()}, live "${await live()}"`);
    await ctx.close();
  }

  { // Dragon: the nine-step page, no chooser, every step visible
    const m = mock(), { ctx, page } = await open(browser, m, true);
    check(!(await vis(page, 'chooser')) && !(await vis(page, 'wizard')), 'Dragon: no chooser, no wizard');
    check(await page.locator('#stepbar li').count() === 9, 'Dragon: nine steps in the bar');
    check(await page.locator('[data-step]:visible').count() >= 5, 'Dragon: the steps are all on the page');
    await ctx.close();
  }

  { // Brain (S108) in Dragon, on the default computer
    const m = mock(), { ctx, page } = await open(browser, m, true);
    await brainCheck(page, 'Brain/Dragon');
    await ctx.close();
  }

  // Step 1 on five hardware profiles and five platform cases: every row has a word, nothing reads undefined, null or empty
  if (process.env.HI_AI_BIN) {
    const root = path.join(__dirname, 'fixtures'), base0 = JSON.parse(fs.readFileSync(path.join(root, 'contracts', 'platform.json'), 'utf8'));
    const plat = (o, from) => ({ ...base0, ...o, from: from || base0.from });
    const cases = {
      'plain-linux': plat({ environment: 'bare-metal', environment_detail: null }),
      container: plat({ environment: 'container', environment_detail: 'docker', session: 'none', package_managers: [], package_manager: null }),
      wsl2: plat({ environment: 'wsl2', environment_detail: 'wsl', session: 'none' }),
      macos: plat({ os: 'macos', pretty_name: 'macOS 15.1 Sequoia', id: 'macos', version: '15.1', codename: 'Sequoia', family_chain: ['macos'], family: null, arch: 'arm64', kernel: '24.1.0', environment: 'bare-metal', environment_detail: null, package_manager: 'brew', package_managers: ['brew'], session: 'none', package: 'dmg', line: 'macOS 15.1 Sequoia · arm64 · brew', unread: {} }, {}),
      windows: plat({ os: 'windows', pretty_name: 'Windows 11 Pro', id: 'windows', version: '10.0.22631', codename: null, family_chain: ['windows'], family: null, kernel: null, environment: 'bare-metal', environment_detail: null, package_manager: 'winget', package_managers: ['winget'], session: 'none', package: 'msi', line: 'Windows 11 Pro · x86_64 · winget', unread: { kernel: 'not read on Windows' } }, {}),
    };
    const profiles = fs.readdirSync(path.join(root, 'hardware')).filter(f => f.endsWith('.json'));
    const jobs = [...profiles.map(f => [f, 'plain-linux']), ...Object.keys(cases).filter(c => c !== 'plain-linux').map(c => [profiles[0], c])];
    let port = 8720;
    for (const [prof, kind] of jobs) for (const dragon of [false, true]) {
      const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'hiai-step1-')), cdir = path.join(dir, 'c');
      fs.cpSync(path.join(root, 'contracts'), cdir, { recursive: true });
      fs.copyFileSync(path.join(root, 'hardware', prof), path.join(cdir, 'hardware.json'));
      fs.writeFileSync(path.join(cdir, 'platform.json'), JSON.stringify(cases[kind]));
      const my = port++, srv = cp.spawn(process.env.HI_AI_BIN, ['serve', '--dry'], { env: { ...process.env, HI_AI_FIXTURES: cdir, HI_AI_ADDR: '127.0.0.1:' + my, HOME: path.join(dir, 'home') }, stdio: 'ignore' });
      for (let i = 0; i < 40; i++) { try { if ((await fetch(`http://127.0.0.1:${my}/platform.json`)).ok) break; } catch (e) { /* not up yet */ } await new Promise(r => setTimeout(r, 250)); }
      const ctx = await browser.newContext({ viewport: { width: 1280, height: 900 } });
      await ctx.addInitScript(d => { try { localStorage.setItem('hi.ai.guide', d ? 'off' : 'on'); } catch (e) { /* kept as is */ } }, dragon);
      const page = await ctx.newPage(), tag = `${prof}/${kind}/${dragon ? 'dragon' : 'guided'}`;
      page.on('pageerror', e => check(false, tag + ' page error: ' + e.message));
      await page.goto(`http://127.0.0.1:${my}/setup`); await page.waitForTimeout(800);
      if (dragon) await brainCheck(page, tag);
      if (!dragon) { if (await page.locator('#pick-manual').isVisible()) await page.click('#pick-manual'); }
      const text = await page.evaluate(() => { const e = document.querySelector('#computerline'), f = document.querySelector('#computerfacts'), v = document.querySelector('#computerverdict'), d = document.querySelector('#computerdetail'); return [e, f, v, d].map(x => x ? x.textContent : ''); });
      const all = text.join('\n');
      check(text[0].trim().length > 10, `${tag}: the system line is empty`);
      check(!/\b(undefined|null|NaN)\b/.test(all) && !/\{[a-z]+\}/.test(all), `${tag}: a value is missing: ${all.match(/.{0,30}(undefined|null|NaN|\{[a-z]+\}).{0,20}/)}`);
      const empty = await page.evaluate(() => [...document.querySelectorAll('#computerdetail dt')].filter(dt => { const dd = dt.nextElementSibling; return !dd || dd.tagName !== 'DD' || !dd.textContent.trim(); }).length);
      check(empty === 0, `${tag}: ${empty} detail rows have no value`);
      if (process.env.PICS && ['gtx-and-arc-16gb.json', 'no-card-8gb.json', 'apple-m-series-16gb.json'].includes(prof) && kind === (prof.startsWith('apple') ? 'macos' : 'plain-linux')) { // the Apple profile is shown with a Mac
        const dir2 = path.join(process.env.PICS, prof.replace('.json', '')); fs.mkdirSync(dir2, { recursive: true });
        // Guided: the Manual wizard on step 1; Dragon: the step 1 card of the whole page
        if (!dragon) for (let i = 0; i < 9 && !/Step 1 of 9/i.test(await page.locator('#wiz-h').innerText()); i++) { await page.click('#wizback'); await page.waitForTimeout(200); }
        for (const w of [1280, 390]) { await page.setViewportSize({ width: w, height: 900 }); await page.waitForTimeout(300); const shot = path.join(dir2, `${dragon ? 'dragon' : 'manual'}-${w}.png`); if (dragon) await page.locator('#step-computer').screenshot({ path: shot }); else await page.screenshot({ path: shot, fullPage: true }); }
      }
      await ctx.close(); srv.kill(); fs.rmSync(dir, { recursive: true, force: true });
    }
  } else console.log('step 1 profiles skipped: set HI_AI_BIN');


  // Voice: the first question, nothing pre-selected, Yes opens the options and the microphone button, No saves "off"; three computers, both modes
  if (process.env.HI_AI_BIN) {
    const root = path.join(__dirname, 'fixtures'), offer = fs.readFileSync(path.join(root, 'contracts', 'voice', 'options.json'), 'utf8');
    let port = 8780;
    for (const prof of ['no-card-8gb.json', 'gtx-and-arc-16gb.json', 'apple-m-series-16gb.json']) for (const dragon of [false, true]) {
      const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'hiai-voice-')), cdir = path.join(dir, 'c');
      fs.cpSync(path.join(root, 'contracts'), cdir, { recursive: true });
      fs.copyFileSync(path.join(root, 'hardware', prof), path.join(cdir, 'hardware.json'));
      const my = port++, srv = cp.spawn(process.env.HI_AI_BIN, ['serve', '--dry'], { env: { ...process.env, HI_AI_FIXTURES: cdir, HI_AI_ADDR: '127.0.0.1:' + my, HOME: path.join(dir, 'home') }, stdio: 'ignore' });
      for (let i = 0; i < 40; i++) { try { if ((await fetch(`http://127.0.0.1:${my}/platform.json`)).ok) break; } catch (e) { /* not up yet */ } await new Promise(r => setTimeout(r, 250)); }
      const ctx = await browser.newContext({ viewport: { width: 1280, height: 900 } }), tag = `voice ${prof}/${dragon ? 'dragon' : 'guided'}`, posts = [];
      await ctx.addInitScript(d => { try { localStorage.setItem('hi.ai.guide', d ? 'off' : 'on'); } catch (e) { /* kept as is */ } window.__mic = 0; navigator.mediaDevices && (navigator.mediaDevices.getUserMedia = () => { window.__mic++; return Promise.reject(new Error('no microphone in a test')); }); }, dragon);
      const page = await ctx.newPage();
      page.on('pageerror', e => check(false, tag + ' page error: ' + e.message));
      await page.route('**/voice/choose', route => { posts.push(route.request().postData()); route.fulfill({ contentType: 'application/json', body: offer }); });
      await page.goto(`http://127.0.0.1:${my}/setup`); await page.waitForTimeout(800);
      if (!dragon) { await page.click('#pick-manual'); await page.evaluate(() => goStep('voice')); await page.waitForTimeout(300); }
      const pressed = id => page.locator('#' + id).getAttribute('aria-pressed');
      check(await vis(page, 'voiceask') && await pressed('voiceyes') === 'false' && await pressed('voiceno') === 'false', `${tag}: nothing may be pre-selected`);
      check(!(await vis(page, 'voicebody')), `${tag}: the options show before the person says yes`);
      await page.click('#voiceyes'); await page.waitForTimeout(300);
      check(await vis(page, 'voicebody') && await vis(page, 'voicemic') && await pressed('voiceyes') === 'true', `${tag}: Yes must show the options and the microphone button`);
      check(await page.locator('#voiceopts .path').count() >= 3 && !posts.length && await page.evaluate(() => window.__mic) === 0, `${tag}: Yes must not save or touch the microphone`);
      const text = await page.locator('#voice').innerText();
      check(!/\b(undefined|null|NaN)\b/.test(text) && !/\{[a-z]+\}/.test(text), `${tag}: a value is missing: ${text.match(/.{0,30}(undefined|null|NaN|\{[a-z]+\}).{0,20}/)}`);
      if (process.env.PICS) { const d2 = path.join(process.env.PICS, prof.replace('.json', '')); fs.mkdirSync(d2, { recursive: true }); for (const w of [1280, 390]) { await page.setViewportSize({ width: w, height: 900 }); await page.waitForTimeout(300); await page.locator('#voice').screenshot({ path: path.join(d2, `${dragon ? 'dragon' : 'guided'}-${w}-voice.png`) }); } }
      check(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth + 1), `${tag}: sideways scroll`);
      await page.click('#voiceno'); await page.waitForTimeout(300);
      check(!(await vis(page, 'voicebody')) && await vis(page, 'voiceoff') && posts.length === 1 && /"choice":"off"/.test(posts[0]), `${tag}: No must save off and end the step: ${posts}`);
      await ctx.close(); srv.kill(); fs.rmSync(dir, { recursive: true, force: true });
    }
  }
  // Step 7 Git (S112): identity and a forge token against a fake forge on 127.0.0.1, a temp HOME and a temp git config
  if (process.env.HI_AI_BIN) for (const dragon of [false, true]) {
    const tag = 'git/' + (dragon ? 'dragon' : 'guided'), dir = fs.mkdtempSync(path.join(os.tmpdir(), 'hiai-git-')), seen = [];
    const forge = require('http').createServer((rq, rs) => {
      seen.push(rq.method + ' ' + rq.url + ' ' + (rq.headers.authorization || ''));
      const good = rq.url === '/api/v1/user' && rq.headers.authorization === 'token good-token-1';
      rs.writeHead(good ? 200 : 401, { 'content-type': 'application/json' }); rs.end(JSON.stringify(good ? { login: 'ann' } : { message: 'echo good-token-1' }));
    });
    await new Promise(r => forge.listen(0, '127.0.0.1', r));
    const faddr = 'http://127.0.0.1:' + forge.address().port, my = 8790 + (dragon ? 1 : 0), gitconfig = path.join(dir, 'gitconfig');
    const srv = cp.spawn(process.env.HI_AI_BIN, ['serve', '--dry'], { env: { ...process.env, HI_AI_ADDR: '127.0.0.1:' + my, HOME: path.join(dir, 'home'), GIT_CONFIG_GLOBAL: gitconfig, XDG_CONFIG_HOME: path.join(dir, 'xdg') }, stdio: 'ignore' });
    const gb = 'http://127.0.0.1:' + my;
    for (let i = 0; i < 40; i++) { try { if ((await fetch(gb + '/setup/flow.json')).ok) break; } catch (e) { /* not up yet */ } await new Promise(r => setTimeout(r, 250)); }
    const ctx = await browser.newContext({ viewport: { width: 1280, height: 900 } });
    await ctx.addInitScript(d => { try { localStorage.setItem('hi.ai.guide', d ? 'off' : 'on'); } catch (e) { /* kept as is */ } }, dragon);
    const page = await ctx.newPage(), urls = [];
    page.on('pageerror', e => check(false, tag + ' page error: ' + e.message)); page.on('request', r => urls.push(r.url()));
    await page.goto(gb + '/setup'); await page.waitForTimeout(800);
    if (!dragon) { await page.click('#pick-manual'); await page.locator('#stepbar li').nth(6).click(); await page.waitForTimeout(300); }
    const shot = async what => { if (!process.env.PICS) return; fs.mkdirSync(process.env.PICS, { recursive: true }); for (const w of [1280, 390]) { await page.setViewportSize({ width: w, height: 900 }); await page.waitForTimeout(250); await page.locator('#git').screenshot({ path: path.join(process.env.PICS, `${dragon ? 'dragon' : 'guided'}-${w}-${what}.png`) }); } await page.setViewportSize({ width: 1280, height: 900 }); };
    check(await vis(page, 'gitid') && await vis(page, 'gitforge'), tag + ': the identity and forge forms must show');
    await shot('git');
    await page.fill('#gitname', 'Ann Test'); await page.fill('#gitemail', 'bad'); await page.click('#gitid button[type=submit]'); await page.waitForTimeout(300);
    check(!fs.existsSync(gitconfig), tag + ': a bad email must write nothing');
    await page.fill('#gitemail', '1+ann@users.noreply.example.org'); await page.click('#gitid button[type=submit]'); await page.waitForTimeout(800);
    const cfg = fs.existsSync(gitconfig) ? fs.readFileSync(gitconfig, 'utf8') : '';
    check(/name = Ann Test/.test(cfg) && /email = 1\+ann@users\.noreply\.example\.org/.test(cfg), tag + ': the identity must land in git config: ' + cfg);
    check(/Ann Test/.test(await page.locator('#gitidmsg').innerText()), tag + ': the identity needs a saved line');
    await page.selectOption('#forgekind', 'forgejo'); await page.fill('#forgeaddr', faddr); await page.fill('#forgetoken', 'wrong-token-2'); await page.click('#gitforge button[type=submit]'); await page.waitForTimeout(800);
    let said = await page.locator('#forgemsg').innerText();
    check(/refused the token|Token refused/i.test(said) && !/good-token-1|wrong-token-2|echo/.test(said), tag + ': a wrong token must say why and echo nothing: ' + said);
    await shot('git-refused');
    await page.fill('#forgetoken', 'good-token-1'); await page.click('#gitforge button[type=submit]'); await page.waitForTimeout(800);
    if (await page.locator('#forgemsg button').count()) { await page.click('#forgemsg button'); await page.waitForTimeout(800); }
    said = await page.locator('#forgemsg').innerText();
    check(/ann/.test(said) && /does not report scopes|No scopes reported/.test(said) && !/good-token-1/.test(said) && !/\b(undefined|null|NaN)\b/.test(said), tag + ': a good token must show the account and scopes, never the token: ' + said);
    check(await page.inputValue('#forgetoken') === '' && !urls.some(u => /good-token-1|wrong-token-2/.test(u)), tag + ': the token must leave the field and never ride in a URL');
    check(seen.some(l => l === 'GET /api/v1/user token good-token-1'), tag + ': the forge must see one call with the token: ' + seen);
    await page.fill('#forgeaddr', 'http://git.example.org'); await page.fill('#forgetoken', 'abc'); await page.click('#gitforge button[type=submit]'); await page.waitForTimeout(500);
    check(/https/.test(await page.locator('#forgemsg').innerText()), tag + ': an http address to another host must be refused');
    const body = await page.locator('#git').innerText();
    check(!/\b(undefined|null|NaN)\b/.test(body) && !/\{[a-z]+\}/.test(body), tag + ': a value is missing on the step');
    await shot('git-done');
    await page.setViewportSize({ width: 390, height: 900 });
    const overflow = await page.evaluate(() => document.documentElement.scrollWidth > 392);
    check(!overflow, tag + ': no sideways scroll at 390');
    await ctx.close(); srv.kill(); forge.close(); fs.rmSync(dir, { recursive: true, force: true });
  }
  // Step 2 Models on three hardware profiles, Guided and Dragon: the verdict, the local list, the free list with its warning, no missing value
  if (process.env.HI_AI_BIN) {
    const root = path.join(__dirname, 'fixtures');
    let port = 8760;
    for (const prof of ['no-card-8gb.json', 'gtx-and-arc-16gb.json', 'apple-m-series-16gb.json']) for (const dragon of [false, true]) {
      const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'hiai-models-')), cdir = path.join(dir, 'c');
      fs.cpSync(path.join(root, 'contracts'), cdir, { recursive: true });
      fs.copyFileSync(path.join(root, 'hardware', prof), path.join(cdir, 'hardware.json'));
      // a third row whose address holds ACCOUNT_ID, so the account field can be checked
      const of = path.join(cdir, 'setup', 'offers.json'), off = JSON.parse(fs.readFileSync(of, 'utf8'));
      off.free.push({ ...off.free[0], id: 'provider-c', name: 'Provider C', base_url: 'https://api.provider-c.example/accounts/ACCOUNT_ID/v1', data_terms: { says: 'no_training', quote: null, source_url: null, checked: '2026-11-17' } });
      fs.writeFileSync(of, JSON.stringify(off));
      const my = port++, srv = cp.spawn(process.env.HI_AI_BIN, ['serve', '--dry'], { env: { ...process.env, HI_AI_FIXTURES: cdir, HI_AI_ADDR: '127.0.0.1:' + my, HOME: path.join(dir, 'home') }, stdio: 'ignore' });
      for (let i = 0; i < 40; i++) { try { if ((await fetch(`http://127.0.0.1:${my}/platform.json`)).ok) break; } catch (e) { /* not up yet */ } await new Promise(r => setTimeout(r, 250)); }
      const ctx = await browser.newContext({ viewport: { width: 1280, height: 900 } });
      await ctx.addInitScript(d => { try { localStorage.setItem('hi.ai.guide', d ? 'off' : 'on'); } catch (e) { /* kept as is */ } }, dragon);
      const page = await ctx.newPage(), tag = `models ${prof}/${dragon ? 'dragon' : 'guided'}`, posts = [];
      page.on('pageerror', e => check(false, tag + ' page error: ' + e.message));
      page.on('request', r => { if (r.method() === 'POST') posts.push(new URL(r.url()).pathname); });
      await page.goto(`http://127.0.0.1:${my}/setup`); await page.waitForTimeout(900);
      if (!dragon) { await page.click('#pick-manual'); await page.click('#stepbar li:nth-child(2) a'); await page.waitForTimeout(300); }
      const text = await page.evaluate(() => ['start', 'free', 'local'].map(id => document.getElementById(id).innerText + ' ' + document.getElementById(id).textContent).join('\n'));
      check(!/\b(undefined|null|NaN)\b/.test(text) && !/\{[a-z]+\}/.test(text), `${tag}: a value is missing: ${text.match(/.{0,30}(undefined|null|NaN|\{[a-z]+\}).{0,20}/)}`);
      check((await page.locator('#mverdict').innerText()).trim().length > 20, `${tag}: the verdict is empty`);
      check(await page.locator('#freelist > li').count() === 3, `${tag}: three free rows expected`);
      const warn = page.locator('#freelist li[data-row="provider-a"] [data-terms="may_train"]');
      check(await warn.isVisible() && /Provider A may use free tier prompts/.test(await warn.innerText()), `${tag}: the may_train warning with its quote must show`);
      const order = await page.evaluate(() => { const li = document.querySelector('#freelist li[data-row="provider-a"]'), w = li.querySelector('[data-terms]'), f = li.querySelector('form'); return !!(w.compareDocumentPosition(f) & Node.DOCUMENT_POSITION_FOLLOWING); });
      check(order, `${tag}: the warning must come before the key field`);
      check(await page.locator('#freelist li[data-row="provider-b"] form').count() === 0 && /no longer free/i.test(await page.locator('#freelist li[data-row="provider-b"]').innerText()), `${tag}: a withdrawn row has no key field and says so`);
      check(await page.locator('#freelist li[data-row="provider-a"] label:has-text("Account ID")').count() === 0 && await page.locator('#freelist li[data-row="provider-c"] label:has-text("Account ID")').count() === 1, `${tag}: only the ACCOUNT_ID row asks for an account id`);
      const rep = await page.getAttribute('#freelist li[data-row="provider-a"] a[href*="template=outdated.yml"]', 'href');
      check(rep && new URL(rep).searchParams.get('provider') === 'provider-a' && !/key/i.test(rep), `${tag}: Report outdated carries the row id: ${rep}`);
      check(/not stated/.test(await page.locator('#freelist li[data-row="provider-a"]').innerText()), `${tag}: a null limit says not stated`);
      // local list: a download below Recommended asks first and names the speed; Insufficient sits behind Show anyway
      await page.evaluate(() => { document.getElementById('localbox').open = true; });
      const hidden = await page.locator('#localhidden').isVisible(), more = page.locator('#localmore');
      if (await more.isVisible()) { check(!hidden, `${tag}: Insufficient must be folded`); await more.click(); check(await page.locator('#localhidden').isVisible(), `${tag}: Show anyway must open the list`); }
      const slow = page.locator('#localfits li', { has: page.locator('text=/Runs slowly|Slow/') }).locator('button.go').first();
      if (await slow.count() && await slow.isEnabled()) { await slow.click(); check(/tokens/.test(await page.locator('#localfits .warnline').first().innerText()) && !posts.includes('/setup/small-model'), `${tag}: the confirm names the speed and nothing downloads yet`); }
      if (process.env.PICS) {
        const d2 = path.join(process.env.PICS, prof.replace('.json', '')); fs.mkdirSync(d2, { recursive: true });
        for (const w of [1280, 390]) { await page.setViewportSize({ width: w, height: 900 }); await page.waitForTimeout(300);
          check(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth + 1), `${tag} ${w}: sideways scroll`);
          const nm = x => path.join(d2, `${dragon ? 'dragon' : 'guided'}-${w}-${x}.png`), sec = id => page.locator('#' + id);
          await page.evaluate(() => scrollTo(0, 0));
          await sec('start').screenshot({ path: nm('opens') });
          await sec('free').screenshot({ path: nm('free-may-train') });
          if (await page.locator('#localfits .warnline').count()) await sec('local').screenshot({ path: nm('download-confirm') }); }
      }
      await ctx.close(); srv.kill(); fs.rmSync(dir, { recursive: true, force: true });
    }

    // the key test against a fake provider on this computer: no real key, no real provider
    const http = require('http'), GOOD = 'fake-good-key-for-test';
    const prov = http.createServer((q, r) => { let b = ''; q.on('data', c => { b += c; }); q.on('end', () => {
      const ok = ((q.method === 'POST' && q.url === '/v1/chat/completions') || (q.method === 'GET' && q.url === '/v1/models')) && q.headers.authorization === 'Bearer ' + GOOD;
      r.writeHead(ok ? 200 : 401, { 'content-type': 'application/json' }); r.end(JSON.stringify(ok ? { choices: [{ message: { content: 'ok' } }], data: [{ id: 'model-a' }] } : { error: 'bad key with secret text' })); }); });
    await new Promise(r => prov.listen(8795, '127.0.0.1', r));
    const off = JSON.parse(fs.readFileSync(path.join(root, 'contracts', 'setup', 'offers.json'), 'utf8'));
    off.free[0].base_url = 'http://127.0.0.1:8795/v1';
    for (const dragon of [false, true]) {
      const m = mock(), { ctx, page } = await open(browser, m, dragon);
      await page.route('**/setup/offers.json', route => route.fulfill({ contentType: 'application/json', body: JSON.stringify(off) }));
      await page.reload(); await page.waitForTimeout(900);
      if (!dragon) { await page.click('#pick-manual'); await page.click('#stepbar li:nth-child(2) a'); await page.waitForTimeout(300); }
      const row = page.locator('#freelist li[data-row="provider-a"]'), tag = `key test ${dragon ? 'dragon' : 'guided'}`;
      await row.locator('input[type=password]').fill('fake-wrong-key');
      await row.locator('button[type=submit]').click(); await page.waitForTimeout(700);
      const bad1 = await row.locator('[role=status]').innerText();
      check(/rejected/i.test(bad1) && !/secret text|fake-wrong/.test(bad1), `${tag}: a wrong key says rejected in plain words: ${bad1}`);
      await row.locator('input[type=password]').fill(GOOD);
      await row.locator('button[type=submit]').click(); await page.waitForTimeout(700);
      const keep = row.locator('[role=status] button');
      if (await keep.count()) { await keep.click(); await page.waitForTimeout(700); }
      const okText = await row.locator('[role=status]').innerText();
      check(/works/i.test(okText), `${tag}: a working key says it works: ${okText}`);
      const html = await page.content(), vals = await page.evaluate(() => [...document.querySelectorAll('input')].map(i => i.value).join('|'));
      check(!html.includes(GOOD) && !vals.includes(GOOD) && !page.url().includes(GOOD), `${tag}: the key must not stay on the page`);
      if (process.env.PICS) { const d2 = path.join(process.env.PICS, 'fake-provider'); fs.mkdirSync(d2, { recursive: true }); for (const w of [1280, 390]) { await page.setViewportSize({ width: w, height: 900 }); await row.screenshot({ path: path.join(d2, `${dragon ? 'dragon' : 'guided'}-${w}-key-test-result.png`) }); } }
      await ctx.close();
    }
    prov.close();
  } else console.log('step 2 profiles skipped: set HI_AI_BIN');
  // S109 Harness step on three hardware profiles, Guided and Dragon, against the fixture catalog: free and local ranks open source first,
  // a plan puts its maker's agent first, the full list is folded and searchable, nothing reads undefined, null, NaN or {placeholder}
  if (process.env.HI_AI_BIN) {
    const root = path.join(__dirname, 'fixtures');
    let port = 8780;
    for (const prof of ['no-card-8gb.json', 'gtx-and-arc-16gb.json', 'apple-m-series-16gb.json']) for (const dragon of [false, true]) {
      const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'hiai-harness-')), cdir = path.join(dir, 'c');
      fs.cpSync(path.join(root, 'contracts'), cdir, { recursive: true });
      fs.copyFileSync(path.join(root, 'hardware', prof), path.join(cdir, 'hardware.json'));
      // the fixture plan names made-up agents; here its rows name agents of the fixture catalog
      const offersFile = path.join(cdir, 'setup', 'offers.json'), offers = JSON.parse(fs.readFileSync(offersFile, 'utf8'));
      offers.plans[0].agent = 'codex'; offers.plans[0].harnesses = [{ bin: 'opencode', how: 'plan_sign_in', provider_terms: 'not_allowed', quote: 'Other tools may not use this plan.', source_url: 'https://provider-a.example/legal', checked: '2026-11-17' }, { bin: 'codex', how: 'runs_own_cli', provider_terms: 'allowed', quote: null, source_url: 'https://provider-a.example/plans', checked: '2026-11-17' }, { bin: 'hermes', how: 'plan_sign_in', provider_terms: 'allowed', quote: null, source_url: 'https://provider-a.example/plans', checked: '2026-11-17' }];
      fs.writeFileSync(offersFile, JSON.stringify(offers));
      const my = port++, srv = cp.spawn(process.env.HI_AI_BIN, ['serve', '--dry'], { env: { ...process.env, HI_AI_FIXTURES: cdir, HI_AI_ADDR: '127.0.0.1:' + my, HOME: path.join(dir, 'home') }, stdio: 'ignore' });
      for (let i = 0; i < 40; i++) { try { if ((await fetch(`http://127.0.0.1:${my}/platform.json`)).ok) break; } catch (e) { /* not up yet */ } await new Promise(r => setTimeout(r, 250)); }
      const ctx = await browser.newContext({ viewport: { width: 1280, height: 900 } });
      await ctx.addInitScript(d => { try { localStorage.setItem('hi.ai.guide', d ? 'off' : 'on'); } catch (e) { /* kept as is */ } }, dragon);
      const page = await ctx.newPage(), tag = `harness ${prof}/${dragon ? 'dragon' : 'guided'}`, mode = dragon ? 'dragon' : 'guided', first = () => page.locator('#rankrows li b').first().innerText().then(t => t.replace(/\s*Recommended\s*$/i, '').trim());
      page.on('pageerror', e => check(false, tag + ' page error: ' + e.message));
      await page.goto(`http://127.0.0.1:${my}/setup`); await page.waitForTimeout(800);
      if (!dragon) { await page.click('#pick-manual'); await page.evaluate(() => goStep('harness')); await page.waitForTimeout(500); }
      const shot = async (w, what) => { if (!process.env.PICS) return; const d2 = path.join(process.env.PICS, prof.replace('.json', '')); fs.mkdirSync(d2, { recursive: true }); await page.setViewportSize({ width: w, height: 900 }); await page.waitForTimeout(300); const out = path.join(d2, `${mode}-${w}-harness${what}.png`); if (dragon) await page.locator('#agentdir').screenshot({ path: out }); else await page.screenshot({ path: out, fullPage: true }); };
      const clean = async step => { const t = await page.locator('#agentdir').innerText(); check(!/\b(undefined|null|NaN)\b/.test(t) && !/\{[a-z]+\}/.test(t), `${tag} ${step}: a value is missing: ${t.match(/.{0,30}(undefined|null|NaN|\{[a-z]+\}).{0,20}/)}`); };
      check(await page.locator('#rankrows li').count() > 0, `${tag}: no agent is ranked`);
      check(await page.locator('[data-use=free]').getAttribute('aria-pressed') === 'true', `${tag}: free and local is the recommended start`);
      check(dragon || /Recommended/i.test(await page.locator('#usebtns').innerText()), `${tag}: the recommended choice is not marked`);
      const openFirst = await page.evaluate(async () => { const c = await (await fetch('/catalog.json')).json(); return c.agents.filter(a => a.group === 'open' && /^(MIT|Apache)/.test(a.licence)).map(a => a.name); });
      check(openFirst.includes(await first()), `${tag}: free and local must rank an open source agent first: ${await first()}`);
      check(!(await page.locator('#alldir').evaluate(e => e.open)), `${tag}: the full list must be folded`);
      await clean('open'); await shot(1280, ''); await shot(390, '');
      check(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth), `${tag}: sideways scroll at 390`);
      await page.setViewportSize({ width: 1280, height: 900 });
      await page.click('[data-use=plan]'); check(await page.locator('#planrow').isVisible() && await page.locator('#rankrows li').count() === 0, `${tag}: a plan asks which one before it ranks`);
      const maker = ['codex', 'Codex CLI'];
      await page.selectOption('#planpick', 'plan-a');
      check(await first() === maker[1], `${tag}: a plan must rank its own agent first: ${await first()}`);
      check(/does not allow/i.test(await page.locator('#rankrows li').last().innerText()) || /not allowed/i.test(await page.locator('#rankrows li').last().innerText()), `${tag}: the agent the provider forbids must come last and say so`);
      await clean('plan'); await shot(1280, '-plan'); await shot(390, '-plan');
      await page.click('#alldir summary'); await page.fill('#dirsearch', maker[1].toLowerCase());
      check(await page.locator('#dirbox .dir li:visible').count() >= 1 && await page.locator('#dirnone').isHidden(), `${tag}: the search must keep the agent it names`);
      await page.fill('#dirsearch', 'zzzzqq'); check(await page.locator('#dirbox .dir li:visible').count() === 0 && await page.locator('#dirnone').isVisible(), `${tag}: the search must say when nothing matches`);
      await page.fill('#dirsearch', maker[1].toLowerCase()); await clean('list'); await shot(1280, '-all'); await shot(390, '-all');
      await ctx.close(); srv.kill(); fs.rmSync(dir, { recursive: true, force: true });
    }
  } else console.log('harness profiles skipped: set HI_AI_BIN');

  await browser.close(); for (const x of servers) { x.srv.kill(); fs.rmSync(x.dir, { recursive: true, force: true }); }
  console.log(bad ? `setup flow: ${bad} failed` : 'setup flow: ok');
  process.exit(bad ? 1 : 0);
})();
