// The Setup page, checked without a browser (S115, S117). Run by tools/ci: node tests/setup_page.js. Exits 1 on a miss.
const fs = require('fs'), path = require('path');
const web = path.join(__dirname, '..', 'web');
const html = fs.readFileSync(path.join(web, 'setup.html'), 'utf8'), deck = JSON.parse(fs.readFileSync(path.join(web, 'deck.json'), 'utf8'));
let bad = 0;
const check = (ok, msg) => { if (!ok) { bad++; console.log('FAIL ' + msg); } };
const heads = [...html.matchAll(/<h2[^>]*>([^<]*)<\/h2>/g)].map(m => m[1].trim());
// S115: the removed parts are gone from the page
for (const h of ['Your system', 'Sign-in', 'Welcome to hi.ai', 'Not set up yet']) check(!heads.includes(h), `the heading "${h}" is still on the page`);
for (const id of ['first', 'later', 'os', 'here', 'signins', 'wiz', 'answerbox']) check(!new RegExp(`id="${id}"`).test(html), `#${id} is still on the page`);
check(heads.filter(h => h === 'This computer').length === 1, 'This computer must appear once');
for (const path of ['/setup/system']) check(!html.includes(path), `the page still calls ${path}`);
// S115 acceptance: every named heading is gone, and every moved function sits inside the step that owns it
for (const h of ['Agents for the terminal', 'Connections', 'Agents on this computer that hi.ai does not use yet', 'Checks', 'Starter']) check(!heads.includes(h), `the heading "${h}" is still on the page`);
check(!/starterCard|\$\('starter'\)|id="starter"|id="cards"|id="checks"/.test(html), 'the starter, the cards or the checks block is still on the page');
const section = step => { const m = html.match(new RegExp(`<section[^>]*data-step="${step}"[^>]*>([\\s\\S]*?)</section>`)); return m ? m[1] : ''; };
for (const [step, needles] of [['harness', ['id="signbox"', 'id="dirbox"', 'id="codemapst"', 'data-items="harness"']], ['voice', ['id="hexst"', 'data-items="voice"', 'id="voiceask"', 'id="voicemic"']], ['phone', ['id="meshst"', 'id="phoneshow"', 'id="phonepair"', 'id="phoneon"']], ['git', ['data-items="git"']], ['computer', ['data-items="computer"']]])
  for (const n of needles) check(section(step).includes(n) || (step === 'computer' && html.includes(n)), `${n} is not in the ${step} step`);
check(html.includes('Code map: agents look up where things are in your code instead of reading whole files. Saves usage. Optional.') && deck['setup.codemap.line'].guided === 'Code map: agents look up where things are in your code instead of reading whole files. Saves usage. Optional.', 'S118: the code map line is not exact');
// S108: OpenViking is shown once (in the meaning option), the brain step has no card of its own, and the stale-note rule is on the page
check(!html.includes('data-items="brain"') && !/viking: 'brain'/.test(html), 'the brain step still has a second OpenViking card');
check(section('brain').includes('data-deck="setup.brain.stale"') && deck['setup.brain.stale'].guided.includes('check-again date'), 'the stale-note rule is not in the brain step');
for (const k of ['setup.brain.rec', 'setup.brain.dev', 'setup.brain.dev.line', 'setup.brain.dev.names']) check(deck[k] && deck[k].guided && deck[k].dragon, 'the deck lacks ' + k);
check(html.includes('/agents/verify.json?bins=') && html.includes("'/setup/signin.json'"), 'the page does not read the verify or sign-in answers');
// S117: Express, Manual and "Skip for now" are back for Guided, on the nine steps, in the page and in the deck
for (const id of ['chooser', 'pick-express', 'pick-manual', 'pick-skip', 'express', 'xyes', 'wizard', 'wiznav', 'wizback', 'wizskip', 'wiznext', 'answer']) check(new RegExp(`id="${id}"`).test(html), `#${id} is missing`);
for (const [k, g] of [['setup.choose.express', 'Express'], ['setup.choose.manual', 'Manual'], ['setup.choose.skip', 'Skip for now']]) check(deck[k] && deck[k].guided === g && deck[k].dragon, `the deck lacks ${g}`);
check(html.includes("'/setup/first-answer'"), 'Express does not end with the first answer');
// the flow: nine steps, each with a name in both versions, and the step cards carry their token
const steps = ['computer', 'models', 'brain', 'harness', 'helper', 'voice', 'git', 'phone', 'updates'];
for (const s of steps) for (const part of ['what', 'why', 'skip']) check(deck[`setup.manual.${s}.${part}`] && deck['setup.step.' + s], `Manual: step ${s} lacks its ${part} text or its name`);
for (const v of ['computer', 'models.local', 'models.cloud', 'brain.notes', 'harness', 'helper', 'voice', 'git', 'phone', 'updates', 'done', 'kept']) for (const q of ['does', 'installs', 'cost', 'leaves']) if (q === 'does' || !['done', 'kept'].includes(v)) check(deck[`setup.ex.${v}.${q}`], `Express: ${v} lacks its ${q} line`);
check(html.includes("'/setup/flow.json'") && html.includes("'/setup/skip'"), 'the page does not read the flow or post a skip');
// S112: the Git step has the identity form, the forge form and the two routes, and keeps its words in the deck
for (const id of ['gitid', 'gitname', 'gitemail', 'gitforge', 'forgekind', 'forgeaddr', 'forgetoken', 'forgemsg']) check(section('git').includes(`id="${id}"`), `#${id} is not in the git step`);
check(html.includes("'/setup/git-identity'") && html.includes("'/setup/forge-test'"), 'the page does not call the git identity or forge test routes');
check(html.includes('prefillGitId(d)') && html.includes("d.user_name && !$('gitname').value") && html.includes("d.user_name\n    ? row('ok', 'user.name'"), 'S112: the git step must show the identity git reads and fill the form with it');
check(section('git').includes('data-deck="setup.git.fg.uses"') && deck['setup.git.fg.uses'].guided.includes("your project's remote") && deck['setup.git.fg.uses'].dragon, 'S112: the forge uses line is missing or has no Dragon version');
check(/git repository/.test(deck['setup.ex.brain.notes.does'].guided) && /search index/.test(deck['setup.ex.brain.notes.does'].guided) && /git/.test(deck['setup.ex.brain.notes.does'].dragon) && /search index/.test(deck['setup.ex.brain.notes.does'].dragon), 'S108: the notes option must name the vault in git and the search index');
check(section('voice').includes('data-deck="setup.hex.remove"') && deck['setup.hex.remove'].guided.includes('does not remove') && deck['setup.hex.remove'].dragon, 'S111: the Speak button has no uninstall line');
check(html.includes("'/setup/signin/gh'") && html.includes('gitHubSignIn(d)') && deck['setup.git.fg.gh.btn'].guided && deck['setup.git.fg.gh.btn'].dragon, 'S112: the GitHub sign-in button is missing or has no deck text');
check(/id="forgetoken" type="password"/.test(html) && !/localStorage[^;]*forgetoken/.test(html), 'the forge token field must be a password field and never stored in the browser');
for (const k of Object.keys(deck).filter(k => k.startsWith('setup.git.'))) check(deck[k].guided && deck[k].dragon, `${k} lacks a version`);
// S105 to S106: the Models step has its parts, and the key goes through the one test route
for (const id of ['mverdict', 'localbox', 'localfits', 'localmore', 'freelist']) check(new RegExp(`id="${id}"`).test(html), `Models: #${id} is missing`);
check(html.includes("'/setup/key-test'") && !html.includes("'/setup/model-server'"), 'Models: a key must go through /setup/key-test, never be saved untested');
check(html.includes('outdated_url') && !/fetch\([^)]*outdated/.test(html), 'Models: Report outdated is a link, not a server call');
for (const k of ['setup.models.free.terms.may-train', 'setup.models.key.ok', 'setup.models.row.confirm', 'setup.models.free.report']) check(deck[k] && deck[k].guided && deck[k].dragon, `Models: the deck lacks ${k}`);
// S106: the training disclaimer sits above the free list, with the report callout
check(/id="freewarn"[\s\S]*id="freecallout"[\s\S]*id="freelist"/.test(html), 'Models: the free view lacks its disclaimer or callout before the list');
check(deck['setup.models.free.warn'].guided.includes('pay with your data') && deck['setup.models.free.callout'].guided.includes('report it as a bug with one click'), 'Models: the disclaimer or callout text differs from the box');
// S105: every key field carries the care line and where the key lives
check(html.includes('id="srvkeynotes"') && html.includes("'setup.models.key.care'") && /fillKeyNotes\(\);\s*loadFlow/.test(html), 'Models: the key fields lack the care line and the store line');
check(/Never paste it in chats, screenshots or repos/.test(deck['setup.models.key.care'].guided) && /revoke it at the provider/.test(deck['setup.models.key.care'].dragon), 'Models: the care line differs from the box');
check(deck['setup.models.key.store'].guided.includes('In the system keyring') && deck['setup.models.key.store'].guided.includes('a file only you can read'), 'Models: the store line differs from the box');
// S105: optional headers go with the form, are cleared after a working add and are never kept in the browser
check(html.includes('id="srvheaders"') && /\$\('srvheaders'\)\.value = ''/.test(html) && !/localStorage[^;]*srvheaders/.test(html) && deck['setup.models.headers.help'].guided.includes('never shown again'), 'Models: the optional headers field is missing or leaks');
// S109: the harness ranking, run on made-up agents: free and local puts open source first, a plan puts its own agent first and the forbidden one last
{
  const m = html.match(/\/\/ harness-rank:start([\s\S]*?)\/\/ harness-rank:end/);
  check(!!m, 'S109: the harness ranking block is missing');
  const rank = m && new Function(m[1] + '; return harnessRank;')();
  const ag = (bin, group, licence, installed) => ({ bin, name: bin, group, licence, installed: !!installed, maker: 'm', best: 'b' });
  const agents = [ag('maker-a', 'maker', 'Proprietary', true), ag('maker-b', 'maker', 'Apache-2.0'), ag('maker-open', 'maker', 'Apache-2.0'), ag('hermes', 'open', 'MIT'), ag('open-a', 'open', 'MIT'), ag('open-b', 'open', 'MIT', true), ag('closed-c', 'open', 'Proprietary'), ag('sh', 'shell', 'MIT')];
  if (rank) {
    const free = rank('free', '', agents, [], []).map(r => r.a.bin);
    check(free[0] === 'open-b' && free.indexOf('maker-open') > free.indexOf('hermes') && free.indexOf('hermes') > free.indexOf('open-a') && free.indexOf('hermes') < free.indexOf('maker-a') && free[free.length - 1] === 'sh', 'S109: free and local must rank open source first, Hermes next, shell helpers last: ' + free);
    const plans = [{ id: 'p', agent: 'maker-b', harnesses: [{ bin: 'open-a', how: 'plan_sign_in', provider_terms: 'not_allowed', quote: 'no' }, { bin: 'hermes', how: 'plan_sign_in', provider_terms: 'allowed' }, { bin: 'maker-b', how: 'runs_own_cli', provider_terms: 'allowed' }] }];
    const sub = rank('plan', 'p', agents, [], plans);
    check(sub[0].a.bin === 'maker-b' && sub[0].why === 'own' && sub[sub.length - 1].a.bin === 'open-a' && sub[sub.length - 1].terms === 'not_allowed', 'S109: a plan must rank its own agent first and a forbidden one last');
    check(rank('plan', 'maker-a', agents, [], [])[0].a.bin === 'maker-a' && rank('plan', '', agents, [], []).length === 0, 'S109: without a catalog plan the maker agent leads, and no pick shows nothing');
    check(rank('free', '', agents, [{ bin: 'open-a', endpoints: ['anthropic'] }], []).findIndex(r => r.a.bin === 'open-a') > 2, 'S109: an agent whose endpoints exclude the OpenAI form is not ranked as one that takes any endpoint');
  }
  check(html.includes("'/setup/offers.json'") && html.includes("'/setup/connection'") && /id="alldir"/.test(html) && /id="dirsearch"/.test(html), 'S109: the page must read the offers, add an agent through the connection route and keep the full list folded with a search');
}
// S110: the Helper step has Off, Local and Cloud, a model, one line on what uses it, and the judge under it; every text has both versions
{
  const h = section('helper');
  for (const n of ['data-helper="off"', 'data-helper="local"', 'data-helper="cloud"', 'id="helpermodel"', 'id="jopts"']) check(h.includes(n), `S110: ${n} is not in the helper step`);
  for (const k of ['setup.helper.title', 'setup.helper.uses', 'setup.helper.lead', 'setup.helper.rec']) check(deck[k] && deck[k].guided && deck[k].dragon, `S110: the deck lacks ${k}`);
  check(/post\('\/setup\/connection', \{ key: 'idea'/.test(html), 'S110: a helper choice must be saved through /setup/connection');
}
// S113: the Phone step. Network is no longer a check; the mesh is asked of its tool, the pairing code is asked only on a click and hides itself
{
  const phoneJs = (html.match(/async function showPairing\([\s\S]*?\n}\n/) || [''])[0];
  check(!/data-items="phone"/.test(html) && !/mesh: 'phone'/.test(html), 'S113: the phone step still takes checks from the list');
  check(html.includes("'/setup/mesh.json'") && html.includes("'/phone.json'"), 'S113: the Phone step does not read the mesh or the phone state');
  check(phoneJs.includes("'/phone/link.json'") && !/'\/phone\/link\.json'/.test(html.replace(phoneJs, '')), 'S113: the pairing link is asked only inside showPairing');
  check(!/<img id="phoneqr"[^>]*\ssrc=/.test(html), 'S113: the QR code has a source before the click');
  check(/PAIR_SHOWN_MS = 60000/.test(html) && /window\.addEventListener\('pagehide', hidePairing\)/.test(html) && /hidePairing\(\);\n  if \(v === 'manual'/.test(html), 'S113: the pairing code must hide after 60 seconds, on leaving the page and on a step change');
  check(!/console\.(log|error|warn|info)\([^)]*(link|qr|pair)/i.test(html), 'S113: the pairing code must never be logged');
  check(/id="meshcheck"/.test(html) && /id="meshlinks"/.test(html) && /tailscale\.com/.test(html) && /zerotier\.com/.test(html), 'S113: the no-mesh help needs its links and a recheck button');
  for (const k of ['setup.phone.mesh.none', 'setup.phone.mesh.found', 'setup.phone.mesh.off', 'setup.phone.code.show', 'setup.phone.code.hide', 'setup.phone.code.ran', 'setup.phone.switch.rec']) check(deck[k] && deck[k].guided && deck[k].dragon, 'S113: the deck lacks ' + k);
  check(deck['setup.phone.switch.rec'].guided.startsWith('Recommended:') && deck['setup.phone.switch.rec'].dragon.startsWith('Recommended:'), 'S113: the switch must mark its recommended choice');
}
// S25: the notice address field in the Phone step
{
  for (const id of ['noticeaddr', 'noticesave', 'noticetest', 'noticeremove', 'noticest']) check(html.includes(`id="${id}"`), 'S25: the Phone step lacks ' + id);
  check(/<label><span data-deck="setup\.phone\.notice\.label">[^<]*<\/span><input id="noticeaddr"/.test(html), 'S25: the notice address needs a label');
  check(/post\('\/phone\/notice', \{ address \}\)/.test(html) && /post\('\/phone\/notice\/test'\)/.test(html), 'S25: the field must save and test through the notice routes');
  check(!/console\.(log|error|warn|info)\([^)]*notice/i.test(html) && !/noticeaddr'\)\.value\s*[^=;]*(textContent|innerHTML)/.test(html), 'S25: the address must never be logged or shown again');
  for (const k of ['title', 'lead', 'rec', 'label', 'ph', 'rule', 'sends', 'save', 'test', 'remove', 'off', 'on', 'saved', 'removed', 'test.ok', 'test.none', 'empty']) check(deck['setup.phone.notice.' + k] && deck['setup.phone.notice.' + k].guided && deck['setup.phone.notice.' + k].dragon, 'S25: the deck lacks setup.phone.notice.' + k);
  check(deck['setup.phone.notice.rec'].guided.startsWith('Recommended:') && deck['setup.phone.notice.rec'].dragon.startsWith('Recommended:'), 'S25: the notice must mark its recommended choice');
  const sends = deck['setup.phone.notice.sends'];
  check(/never sent/.test(sends.guided) && /never sent/.test(sends.dragon) && /https:\/\//.test(deck['setup.phone.notice.rule'].dragon), 'S25: the Dragon text must keep the facts of what is sent');
}
// S107: the Subscriptions part of the Models step reads the plans, runs on the fixture plans, and keeps the words plain
{
  for (const id of ['subs', 'planempty', 'planlist', 'planmap', 'planmsg']) check(new RegExp(`id="${id}"`).test(html), `Subscriptions: #${id} is missing`);
  check(/<section[^>]*id="subs"[^>]*data-step="models"/.test(html), 'Subscriptions: the part is not in the Models step');
  check(!html.includes("group('Subscriptions'"), 'Subscriptions: the old cloud list still shows its own subscriptions');
  check(html.includes("'/setup/offers.json'") && html.includes("'/setup/signin.json'") && html.includes("'/setup/signin/' + encodeURIComponent(p.agent)"), 'Subscriptions: the page does not read the plans or start a sign-in');
  for (const k of ['setup.plans.title', 'setup.plans.lead', 'setup.plans.empty', 'setup.plans.map.title', 'setup.plans.map.plan', 'setup.plans.map.agents', 'setup.plans.map.jobs', 'setup.plans.signin.btn', 'setup.plans.terms.no', 'setup.plans.checked.stale', 'setup.plans.ns'])
    check(deck[k] && deck[k].guided && deck[k].dragon, 'Subscriptions: the deck lacks ' + k);
  for (const k of Object.keys(deck).filter(k => k.startsWith('setup.plans.'))) check(!/undefined|null|NaN/.test(deck[k].guided + deck[k].dragon), 'Subscriptions: ' + k + ' holds a bad word');
  check(/id="planempty"[^>]*hidden/.test(html) && deck['setup.plans.empty'].guided.startsWith('No plan is in the catalog yet.'), 'Subscriptions: the empty line is missing');
  const m = html.match(/\/\/ subs:start([\s\S]*?)\/\/ subs:end/);
  check(!!m, 'Subscriptions: the block is missing');
  const sub = m && new Function('deckT', 'fill', 'has', 'stale', 'day', m[1] + '; return { planWords, planTerms, planHow };')(
    (k, g) => g, (k, g, v) => Object.entries(v || {}).reduce((t, [a, b]) => t.replace('{' + a + '}', b), g), v => v != null && v !== '', () => false, d => d);
  if (sub) {
    const plans = JSON.parse(fs.readFileSync(path.join(__dirname, 'fixtures', 'contracts', 'setup', 'offers.json'), 'utf8')).plans;
    const names = { 'agent-a': 'Agent A', 'agent-b': 'Agent B', 'agent-c': 'Agent C' };
    const none = sub.planWords(plans[0], names, []);
    const signed = sub.planWords(plans[0], names, [{ id: 'agent-a', name: 'Agent A', can_sign_in: true }]);
    const key = sub.planWords(plans[1], names, []);
    check(none.usable.join() === 'Agent A,Agent B', 'Subscriptions: a forbidden agent is listed as usable: ' + none.usable);
    check(none.rows.some(r => r.text === 'Agent C: Signs in with this plan. Not allowed by the provider: Other tools may not sign people in with plan credentials.'), 'Subscriptions: the forbidden row lacks its quote');
    check(none.signText.includes('agent-a login') && signed.signText === '', 'Subscriptions: a sign-in with no button must show its command, and a button hides the text');
    check(none.price === 'Price: $10 a month' && none.limits === 'Limits: a usage window that resets every few hours', 'Subscriptions: price or limits differ from the row: ' + none.price);
    check(key.price === 'Price: not stated' && key.limits === 'Limits: not stated', 'Subscriptions: a null price or limit must read not stated');
    check(key.agent === 'No agent program in this plan.' && key.signText === 'This plan has no agent to sign in.' && key.usable.join() === 'Agent B', 'Subscriptions: a plan without an agent is wrong: ' + key.usable);
    check(['runs_own_cli', 'plan_sign_in', 'plan_key'].every(how => sub.planHow({ how })), 'Subscriptions: a harness how has no words');
    // the link addresses are not shown as words, so they are left out of the text check
    const shown = w => JSON.stringify(w, (k, v) => (k === 'source' || k === 'priceSource' ? undefined : v));
    for (const w of [none, signed, key]) check(!/undefined|null|NaN|\{[a-z]+\}/.test(shown(w)), 'Subscriptions: a plan shows undefined, null, NaN or a placeholder');
  }
}
// S122: every Brain option id the server sends has a deck name, and the Guided text of each server line equals the Rust text (a changed Rust line must change the deck)
{
  const rs = fs.readFileSync(path.join(__dirname, '..', 'src', 'brainchoice.rs'), 'utf8');
  const ids = [...rs.matchAll(/\{"id": "([a-z]+)", "name": "([^"]+)", "offered": (true|false)/g)];
  check(ids.length === 3, 'brainchoice.rs: expected 3 option ids, found ' + ids.length);
  for (const [, id, name] of ids) {
    check(deck[`setup.brain.o.${id}.name`] && deck[`setup.brain.o.${id}.name`].guided === name, `the brain option ${id} has no deck name equal to the server name`);
    if (id !== 'other') for (const q of ['about', 'leaves']) check(deck[`setup.brain.o.${id}.${q}`], `the brain option ${id} has no ${q} key`);
  }
  const lines = Object.keys(deck).filter(k => /^setup\.brain\.(o\.(notes|meaning)\.(about|leaves)|reason\.|mneeds|need\.)/.test(k));
  check(lines.length >= 15, 'too few brain line keys: ' + lines.length);
  for (const k of lines) for (const piece of /\.need\.(viking|writer)/.test(k) ? [deck[k].guided.slice(0, 60)] : deck[k].guided.split(/\{[a-z]+\}/)) check(rs.includes(piece.replace(/ ?\.$/, '')), `${k}: the server text no longer holds "${piece.slice(0, 50)}"`);
}
// S112 and S122: the git rows take their words from the deck and redraw on a mode switch
for (const k of ['found', 'missing', 'nover', 'notfound', 'notset', 'sshkey', 'nopub', 'cli', 'optional']) check(deck['setup.git.' + k] && html.includes(`'setup.git.${k}'`), 'the git rows do not use setup.git.' + k);
check(/hiaiDeck\.onChange\(\(\) => \{ if \(gitData\) renderGit\(gitData\)/.test(html), 'a mode switch does not redraw the git rows');
// S114 + S119: the Updates step has its panel, Check now, the notes and the community links, all with both texts
for (const id of ['updbox', 'updlinks']) check(section('updates').includes(`id="${id}"`), `Updates: #${id} is not in the updates step`);
check(html.includes("'/updates.json'") && html.includes("'/updates/check'") && html.includes('community'), 'Updates: the page does not read the update check, post Check now or read the community links');
check(html.includes('window.hiaiStart') && html.includes("phase: 'offer'"), 'Updates: Update now must exist only inside the window and use the update sheet');
for (const k of Object.keys(deck).filter(k => k.startsWith('setup.updates.'))) check(deck[k].guided && deck[k].dragon, `${k} lacks a version`);
for (const k of ['check', 'now', 'bug', 'donate', 'share', 'community.note', 'notes', 'command']) check(deck['setup.updates.' + k], `Updates: the deck lacks ${k}`);
console.log(bad ? `setup page: ${bad} failed` : 'setup page: ok');
process.exit(bad ? 1 : 0);
