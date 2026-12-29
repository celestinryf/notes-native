'use strict';
const fs = require('fs');
const path = require('path');
const { createRequire } = require('module');

const [notesApp] = process.argv.slice(2);
if (!notesApp) throw new Error('usage: node make-symbols.cjs <notes-app>');
const fromNotesApp = createRequire(path.join(path.resolve(notesApp), 'package.json'));
const table = createRequire(fromNotesApp.resolve('mammoth')).resolve('dingbat-to-unicode');
const fonts = require(path.join(path.dirname(table), 'dingbats.js')).default;

const FIRST = 32;
const LAST = 255;
const NONE = 0xfffd;
const out = path.join(__dirname, '..', '..', 'crates', 'notes-core', 'assets', 'symbols');

const codes = Array.from({ length: LAST - FIRST + 1 }, (_, i) => FIRST + i);
const shown = Object.fromEntries(Object.entries(fonts).map(([font, chars]) => [font, String.fromCodePoint(...codes.map((code) => chars[code] || NONE))]));
fs.mkdirSync(out, { recursive: true });
fs.writeFileSync(path.join(out, 'symbols.json'), JSON.stringify(shown, null, 1) + '\n');
fs.copyFileSync(path.join(path.dirname(table), '..', 'LICENSE'), path.join(out, 'LICENSE'));
console.log(`wrote ${Object.keys(shown).length} symbol fonts`);
