'use strict';
const fs = require('fs');
const path = require('path');
const { execFileSync } = require('child_process');

function notesAppSource(dir, reads = ['src/shared']) {
  const notesApp = dir || path.join(require('os').homedir(), 'notes-app');
  const git = (...args) => execFileSync('git', ['-C', notesApp, ...args], { encoding: 'utf8' }).trim();
  if (git('status', '--porcelain', '--', ...reads) !== '') throw new Error('notes-app has uncommitted changes in ' + reads.join(', ') + '; generate from a committed state');
  const load = (rel) => require(path.join(notesApp, 'src', rel));
  return { commit: git('rev-parse', 'HEAD'), shared: (name) => load(path.join('shared', name)), load };
}

function seeded(start) {
  let seed = start;
  const rand = () => { seed = (seed * 1103515245 + 12345) % 2147483648; return seed / 2147483648; };
  const pick = (list) => list[Math.floor(rand() * list.length)];
  return { rand, pick };
}

const wellFormed = (v) => JSON.parse(JSON.stringify(v, (_, x) => (typeof x === 'string' ? x.toWellFormed() : x)));

function writeFixture(name, data, outPath) {
  const out = outPath || path.join(__dirname, '..', '..', 'crates', 'notes-core', 'tests', 'fixtures', name);
  fs.mkdirSync(path.dirname(out), { recursive: true });
  fs.writeFileSync(out, JSON.stringify(data));
  return out;
}

module.exports = { notesAppSource, seeded, wellFormed, writeFixture };
