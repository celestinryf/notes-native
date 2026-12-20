'use strict';
const fs = require('fs');
const path = require('path');

const [notesAppDir, lucideDir] = process.argv.slice(2);
if (!notesAppDir || !lucideDir) throw new Error('usage: node tools/icons/make-icons.cjs <notes-app dir> <lucide-static package dir>');

const script = fs.readFileSync(path.join(notesAppDir, 'scripts', 'make-icons.js'), 'utf8');
const list = /const NAMES = (\[[\s\S]*?\]);/.exec(script);
if (!list) throw new Error('scripts/make-icons.js has no NAMES list');
const names = JSON.parse(list[1].replace(/'/g, '"').replace(/,\s*\]$/, ']'));

const version = JSON.parse(fs.readFileSync(path.join(lucideDir, 'package.json'), 'utf8')).version;
const lock = fs.readFileSync(path.join(notesAppDir, 'pnpm-lock.yaml'), 'utf8');
const locked = /\n {2}lucide-static@([\d.]+):/.exec(lock);
if (!locked || locked[1] !== version) throw new Error('notes-app locks lucide-static ' + (locked && locked[1]) + ', the package given is ' + version);

const out = path.join(__dirname, '..', '..', 'crates', 'notes-app', 'assets', 'icons');
fs.rmSync(out, { recursive: true, force: true });
fs.mkdirSync(out, { recursive: true });
for (const name of names) {
  const svg = fs.readFileSync(path.join(lucideDir, 'icons', name + '.svg'), 'utf8');
  const inner = /<svg[^>]*>([\s\S]*)<\/svg>/.exec(svg)[1].replace(/\s*\n\s*/g, '').trim();
  fs.writeFileSync(
    path.join(out, name + '.svg'),
    '<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round">' + inner + '</svg>\n',
  );
}
fs.copyFileSync(path.join(lucideDir, 'LICENSE'), path.join(out, 'LICENSE'));
console.log('wrote ' + names.length + ' icons from lucide-static ' + version + ' to ' + out);
