'use strict';
const fs = require('fs');
const os = require('os');
const path = require('path');
const { notesAppSource, seeded, wellFormed, writeFixture } = require('./source.cjs');

const { commit: source, load } = notesAppSource(process.argv[2], ['src']);
const { NoteIndex, indexNoteOf } = load('note-index.mts');
const { rand, pick } = seeded(20261221);
const CASES = 8;
const STEPS = 24;

const COMMON = ['garden', 'birds', 'people', 'world', 'the', 'Hello', 'İstanbul', 'οδος', 'émile', '😀 smile', 'a"b', "it's", '日本語の文', 'naïve', 'ab', 'ΣΊΣΥΦΟΣ'];
const RARE = Array.from({ length: 40 }, (_, i) => 'q' + 'zxjvkwyp'.slice(i % 5, i % 5 + 3) + String.fromCharCode(97 + (i % 26)) + i);
const NAMES = ['Report', 'sub/Report.md', 'Plan B.txt', 'notes/Plan B.txt', 'Data.CSV', 'deep/a/Ünï.md', 'x.y.z', '.hidden'];
const SPACES = [' ', '\n', '  ', '\t'];
const ID_CHARS = '0123456789abcdef';

function makeId(n) {
  if (rand() < 0.25) return 'n' + n;
  return Array.from({ length: 8 }, () => pick(ID_CHARS)).join('');
}

function linkTo(ids) {
  const kind = Math.floor(rand() * 9);
  const id = ids.length ? pick(ids) : 'n1';
  if (kind === 0) return 'note://' + id;
  if (kind === 1) return 'NOTE://' + id.toUpperCase();
  if (kind === 2) return '[see](note://' + id + ')';
  if (kind === 3) return 'note://' + id + 'x'.repeat(130);
  if (kind === 4) return 'note://' + id.slice(0, 2) + '\u0000' + id.slice(2);
  if (kind === 5) return '[[' + pick(NAMES) + (rand() < 0.3 ? '|label' : '') + ']]';
  if (kind === 6) return '[file](' + encodeURI(pick(NAMES)) + (rand() < 0.3 ? '#part' : '') + ')';
  if (kind === 7) return '`[[' + pick(NAMES) + ']]`';
  return 'note://note://' + id.slice(0, 3);
}

function text(ids, length) {
  const parts = [];
  for (let i = 0; i < length; i++) {
    const r = rand();
    if (r < 0.15) parts.push(linkTo(ids));
    else if (r < 0.35) parts.push(pick(RARE));
    else parts.push(pick(COMMON));
  }
  return parts.map((p) => p + pick(SPACES)).join('');
}

function note(id, ids) {
  const locked = rand() < 0.1;
  const raw = { id, title: rand() < 0.4 ? text(ids, 1 + Math.floor(rand() * 3)) : '', body: text(ids, 2 + Math.floor(rand() * 14)), tags: rand() < 0.3 ? [pick(['zebra', 'émile', 'work', pick(RARE)])] : [] };
  return indexNoteOf(locked ? { ...raw, lock: { salt: 's' } } : raw);
}

function queries() {
  const out = COMMON.slice();
  for (let i = 0; i < 14; i++) out.push(pick(RARE));
  out.push(pick(RARE) + ' ' + pick(COMMON), pick(RARE).toUpperCase(), pick(RARE).slice(0, 3), pick(RARE) + ' ' + pick(RARE));
  out.push('xyz', 'hel', 'zebra the', 'i̇stanbul', 'ÉMILE people', 'a\u0000bc', '\uD83Dxyz', 'x\uDE00yz', 'note://', 'report', 'plan b', '');
  return out.map((q) => q.toWellFormed());
}

function probes(notes) {
  const ids = notes.map((n) => n.id);
  const out = [];
  for (let i = 0; i < 6 && ids.length; i++) {
    const id = pick(ids);
    out.push([pick([id, id.toUpperCase(), id.slice(0, 2), id.slice(0, 1) + 'Z']), []]);
  }
  out.push(['n1', []], ['N1', []], ['x'.repeat(128), []], ['x'.repeat(129), []], ['', []], ['a\u0000b', []]);
  for (let i = 0; i < 4; i++) {
    const name = pick(NAMES).split('/').pop().toLowerCase();
    out.push([pick(ids.length ? ids : ['n1']), pick([[name], [name.replace(/\.[^.]*$/, '')], [name, 'nothing.md'], ['plan b']])]);
  }
  return out;
}

const sorted = (list) => (list === null ? null : list.slice().sort());

function answers(index, qs, ps) {
  return {
    size: index.size(),
    candidates: qs.map((q) => sorted(index.candidates(q))),
    incoming: ps.map(([id, names]) => sorted(index.incoming(id, names))),
  };
}

function runCase(dir, number) {
  const file = path.join(dir, 'case-' + number + '.sqlite');
  let index = new NoteIndex(file);
  let next = 1;
  let notes = [];
  const qs = queries();
  const steps = [];
  const record = (step, result) => {
    const ps = probes(notes);
    steps.push({ ...step, result, probes: ps, answers: answers(index, qs, ps) });
  };
  const fresh = (count) => {
    const ids = notes.map((n) => n.id);
    return Array.from({ length: count }, () => note(makeId(next++), ids));
  };
  for (let step = 0; step < STEPS; step++) {
    const r = step === 0 ? 0 : rand();
    if (r < 0.2) {
      const keep = notes.filter(() => rand() < 0.85);
      const all = keep.map((n) => (rand() < 0.2 ? note(n.id, keep.map((k) => k.id)) : n)).concat(fresh(step === 0 ? 40 : Math.floor(rand() * 8)));
      const cut = Math.floor(rand() * all.length);
      const parts = [all.slice(0, cut), all.slice(Math.max(0, cut - 3))];
      const seen = new Set();
      const changed = parts.map((part) => index.syncPart(part, seen));
      const removed = index.removeUnseen(seen);
      notes = all;
      record({ op: 'sync', parts }, { changed, removed });
    } else if (r < 0.75) {
      const ids = notes.map((n) => n.id);
      const edits = notes.filter(() => rand() < 0.15).map((n) => (rand() < 0.2 ? n : note(n.id, ids)));
      const added = fresh(Math.floor(rand() * 4));
      const dropped = notes.filter(() => rand() < 0.08).map((n) => n.id).concat(rand() < 0.3 ? ['missing-' + step] : []);
      const purge = rand() < 0.4;
      const change = { notes: edits.concat(added), dropped };
      index.apply(change, purge);
      const byId = new Map(notes.map((n) => [n.id, n]));
      for (const n of change.notes) byId.set(n.id, n);
      for (const id of dropped) byId.delete(id);
      notes = Array.from(byId.values());
      record({ op: 'apply', change, purge }, null);
    } else if (r < 0.9) {
      record({ op: 'purge' }, index.purgeIfPending());
    } else {
      index.close();
      index = new NoteIndex(file);
      record({ op: 'reopen' }, null);
    }
  }
  index.close();
  return { queries: qs, steps };
}

const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'index-fixtures-'));
try {
  const cases = Array.from({ length: CASES }, (_, n) => runCase(dir, n));
  const out = writeFixture('index.json', wellFormed({ source, cases }), process.argv[3]);
  console.log('wrote ' + out + ' from notes-app ' + source);
} finally {
  fs.rmSync(dir, { recursive: true, force: true });
}
