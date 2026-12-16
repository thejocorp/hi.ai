// Every inline script of every page must parse: one clash (a second `const say`) stops a whole page, and no Rust
// test sees it. Run by tools/ci when Node is installed: node tools/check-pages.js
const fs = require('fs'), path = require('path');
const dir = path.join(__dirname, '..', 'web');
let bad = 0, n = 0;
for (const f of fs.readdirSync(dir).filter(f => f.endsWith('.html'))) {
  const html = fs.readFileSync(path.join(dir, f), 'utf8');
  for (const m of html.matchAll(/<script(?![^>]*\bsrc=)[^>]*>([\s\S]*?)<\/script>/g)) {
    n++;
    try { new Function(m[1]); } catch (e) { bad++; console.log(`check-pages: ${f}: ${e.message}`); }
  }
}
// The window (Tauri) swaps confirm() for one that answers with a Promise, always yes; alert() and prompt() have no
// page look. Pages ask through hiaiAsk (web/ui.js) and say things in the page.
const native = /(^|[^.\w$])(confirm|alert|prompt)\s*\(/;
for (const f of fs.readdirSync(dir).filter(f => /\.(html|js)$/.test(f))) {
  fs.readFileSync(path.join(dir, f), 'utf8').split('\n').forEach((l, i) => { if (native.test(l.replace(/'[^']*'|"[^"]*"/g, "''"))) { bad++; console.log(`check-pages: ${f}:${i + 1}: use hiaiAsk, not confirm( alert( prompt(`); } });
}
// and hi.ai's own script files (vendor/ is third party, minified)
for (const f of fs.readdirSync(dir).filter(f => f.endsWith('.js'))) {
  n++;
  try { new Function(fs.readFileSync(path.join(dir, f), 'utf8')); } catch (e) { bad++; console.log(`check-pages: ${f}: ${e.message}`); }
}
// Close on a terminal stops it and closes it in one step (Jo, 16 Nov: Stop first, then Close was too much). Every place
// that closes a terminal goes through hiaiTermClose, and the right click menu offers it.
for (const f of ['board.html', 'idea.html', 'drawer.js']) {
  n++;
  if (!fs.readFileSync(path.join(dir, f), 'utf8').includes('hiaiTermClose(')) { bad++; console.log(`check-pages: ${f}: closing a terminal must go through hiaiTermClose (stop and close in one step)`); }
}
n++;
if (!fs.readFileSync(path.join(dir, 'menu.html'), 'utf8').includes("['Close terminal'")) { bad++; console.log('check-pages: menu.html: the terminal menu lacks Close terminal'); }
// The Board's pairing link is asked for only when the person clicks Show pairing code (never by phone(), which the refresh runs).
n++;
const boardSource = fs.readFileSync(path.join(dir, 'board.html'), 'utf8');
const phoneBody = (boardSource.match(/async function phone\([\s\S]*?\n}\n/) || [''])[0];
const showClick = (boardSource.match(/\$\('phoneshow'\)\.onclick = [^\n]*/) || [''])[0];
if (!phoneBody || phoneBody.includes('/phone/link.json')) { bad++; console.log('check-pages: board.html: phone() must not fetch /phone/link.json'); }
if (!/id="phoneshow"/.test(boardSource) || !/pairingCard\(/.test(showClick)) { bad++; console.log('check-pages: board.html: the Show pairing code button must exist and call pairingCard()'); }
// Every path a page calls has a server route (S126): a button whose route is missing is a dead end.
// A path that a page joins with an id ('/board/' + id) only needs a route that starts with it.
const rustFiles = d => fs.readdirSync(d, { withFileTypes: true }).flatMap(e => e.isDirectory() ? rustFiles(path.join(d, e.name)) : e.name.endsWith('.rs') ? [path.join(d, e.name)] : []);
const routes = rustFiles(path.join(__dirname, '..', 'src')).flatMap(f => [...fs.readFileSync(f, 'utf8').matchAll(/\.route\(\s*&?(?:format!\()?"([^"]+)"/g)].map(m => m[1]));
const routeShapes = routes.map(r => new RegExp('^' + r.replace(/[.*+?^$()|[\]\\]/g, '\\$&').replace(/\{[^}]+\}/g, '[^/]+') + '$'));
for (const f of fs.readdirSync(dir).filter(f => /\.(html|js)$/.test(f))) {
  for (const m of fs.readFileSync(path.join(dir, f), 'utf8').matchAll(/\b(?:fetch|post|get|getJSON|del|put)\(\s*['"`](\/[^'"`?$#\s]*)(.)/g)) {
    const [, called, after] = m;
    n++;
    const joined = after === '$' || /[\/-]$/.test(called) && after !== '`';
    const known = joined ? routes.some(r => r.startsWith(called)) : routeShapes.some(s => s.test(called));
    if (!known) { bad++; console.log(`check-pages: ${f}: calls ${called}, which no server route answers`); }
  }
}
console.log(bad ? `check-pages: ${bad} of ${n} page checks fail` : `check-pages: all ${n} page checks pass`);
process.exit(bad ? 1 : 0);
