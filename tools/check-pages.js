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
console.log(bad ? `check-pages: ${bad} of ${n} page scripts do not parse` : `check-pages: all ${n} page scripts parse`);
process.exit(bad ? 1 : 0);
