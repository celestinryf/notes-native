'use strict';
const fs = require('fs');
const os = require('os');
const path = require('path');
const { notesAppSource, seeded, wellFormed, writeFixture } = require('./source.cjs');

const { commit: source, load } = notesAppSource(process.argv[2], ['src']);
const { Store } = load('store.mts');
const { rand, pick } = seeded(20261222);
const CASES = 40;
const ROOT = '{root}';

const DIRS = ['', '', 'sub', 'Sub', 'deep/er', 'a b', 'notes', 'notes/old', 'x#y'];
const NAMES = ['Plan', 'plan', 'Report', 'Report 2024', 'Meeting (draft)', 'a#b', 'émoji 🎉', 'Ünïcode', 'index', 'Plan B', 'x.y', '.hidden', 'Notes'];
const EXTS = ['.md', '.md', '.md', '.txt', '.MD', '.png', '.markdown', ''];
const WORDS = ['plain', 'words', 'here', 'garden'];
const TAGS = ['work', 'home', 'ideas', 'later', 'zebra'];
const IDS = '0123456789abcdef';

const randomId = () => Array.from({ length: 8 }, () => pick(IDS)).join('') + '-' + Array.from({ length: 4 }, () => pick(IDS)).join('');
const encode = (p) => p.split('/').map((part) => encodeURIComponent(part).replace(/\(/g, '%28').replace(/\)/g, '%29')).join('/');

function vaultFile() {
  const dir = pick(DIRS);
  return (dir ? dir + '/' : '') + pick(NAMES) + pick(EXTS);
}

function linkText(files, ids) {
  const r = rand();
  const file = files.length ? pick(files) : 'Plan.md';
  const leaf = file.split('/').pop();
  const stem = leaf.replace(/\.[^.]*$/, '') || leaf;
  if (r < 0.12) return 'note://' + (ids.length ? pick(ids) : randomId());
  if (r < 0.18) return 'NOTE://' + (ids.length ? pick(ids) : randomId()).toUpperCase();
  if (r < 0.22) return 'note://' + randomId();
  if (r < 0.34) return '[[' + stem + ']]';
  if (r < 0.40) return '[[' + leaf + (rand() < 0.5 ? '#Heading' : '') + ']]';
  if (r < 0.46) return '[[' + stem + '|Alias]]';
  if (r < 0.52) return '[[' + file.replace(/\.[^./]*$/, '') + ']]';
  if (r < 0.56) return '[[/' + file + ']]';
  if (r < 0.60) return '[[' + stem.toUpperCase() + ']]';
  if (r < 0.70) return '[go](' + encode(file) + ')';
  if (r < 0.76) return '[up](../' + encode(file) + ')';
  if (r < 0.80) return '[abs](/' + encode(file) + (rand() < 0.5 ? '#part' : '') + ')';
  if (r < 0.84) return '[angle](<' + file + '>)';
  if (r < 0.88) return '`[[' + stem + ']]`';
  if (r < 0.92) return '[[Missing note]]';
  return '[web](https://example.com/' + encode(file) + ')';
}

function body(files, ids) {
  const n = 1 + Math.floor(rand() * 6);
  return Array.from({ length: n }, () => (rand() < 0.55 ? linkText(files, ids) : pick(WORDS))).join(pick([' ', '\n']));
}

function library(root) {
  const vaults = [
    { id: 'v1', name: 'One', path: path.join(root, 'v1'), remote: '', autoSync: false, syncMinutes: 0, createdAt: 1 },
    { id: 'v2', name: 'Two', path: path.join(root, 'v2'), remote: '', autoSync: false, syncMinutes: 0, createdAt: 2 },
  ];
  const files = { v1: [], v2: [] };
  const plan = [];
  const count = 4 + Math.floor(rand() * 18);
  for (let i = 0; i < count; i++) {
    const r = rand();
    const id = randomId();
    if (r < 0.3) plan.push({ id, vaultId: null, file: null });
    else {
      const vaultId = r < 0.8 ? 'v1' : 'v2';
      const file = vaultFile();
      if (files[vaultId].some((f) => f.toLowerCase() === file.toLowerCase())) continue;
      files[vaultId].push(file);
      plan.push({ id, vaultId, file });
    }
  }
  const ids = plan.map((p) => p.id);
  const notes = plan.map((p, i) => {
    const note = { id: p.id, title: rand() < 0.3 ? pick(NAMES) : '', body: body(p.vaultId ? files[p.vaultId] : files.v1, ids), tags: rand() < 0.6 ? Array.from(new Set(Array.from({ length: 1 + Math.floor(rand() * 3) }, () => pick(TAGS)))) : [], createdAt: 1000 + i, updatedAt: 2000 + Math.floor(rand() * 50) };
    if (p.vaultId) Object.assign(note, { vaultId: p.vaultId, filePath: path.join(root, p.vaultId, ...p.file.split('/')), fileKind: 'text' });
    if (rand() < 0.12) note.trashedAt = 5000;
    if (!p.vaultId && rand() < 0.08) Object.assign(note, { body: '', lock: { salt: 's', iv: 'i', tag: 't', ct: 'c' } });
    return note;
  });
  return { schemaVersion: 2, notes, folders: [], vaults, settings: {} };
}

const placeholder = (root, value) => JSON.parse(JSON.stringify(value).split(JSON.stringify(root).slice(1, -1)).join(ROOT));

function answersFor(store) {
  const notes = store.notes;
  const related = [];
  for (const n of notes) {
    const limit = pick([undefined, 0, 2, 10]);
    const plain = store.related(n.id, limit);
    const linkers = plain ? plain.incoming.map((x) => x.id) : [];
    const extra = notes.filter(() => rand() < 0.3).map((x) => x.id);
    const linking = Array.from(new Set(linkers.concat(extra)));
    related.push({ id: n.id, limit: limit === undefined ? null : limit, plain, linking, narrowed: store.related(n.id, limit, new Set(linking)) });
  }
  related.push({ id: 'no-such-note', limit: null, plain: store.related('no-such-note'), linking: [], narrowed: store.related('no-such-note', undefined, new Set()) });
  const names = ['plan', 'Plan.md', 'sub/plan', '/sub/plan', 'deep/er/report', 'report 2024', 'missing', 'a#b', 'émoji 🎉', 'notes/old/index', 'x.y', 'x', '.hidden', 'b'];
  const wiki = notes.map((n) => ({ id: n.id, names, answer: store.resolveWikiLinks(n.id, names) }));
  const linkFor = [];
  for (let i = 0; i < notes.length * 3; i++) {
    const a = pick(notes).id;
    const b = rand() < 0.1 ? 'no-such-note' : pick(notes).id;
    linkFor.push({ source: a, target: b, answer: store.wikiLinkFor(a, b) });
  }
  return { related, wiki, linkFor };
}

const scratch = fs.mkdtempSync(path.join(os.tmpdir(), 'related-fixtures-'));
try {
  const cases = [];
  for (let c = 0; c < CASES; c++) {
    const dir = path.join(scratch, 'case-' + c);
    fs.mkdirSync(dir, { recursive: true });
    const lib = library(dir);
    fs.writeFileSync(path.join(dir, 'notes.json'), JSON.stringify(lib));
    const store = new Store(dir, { now: () => 1_765_700_000_000 }).load();
    cases.push(placeholder(dir, { library: lib, answers: answersFor(store) }));
  }
  const out = writeFixture('related.json', wellFormed({ source, root: ROOT, cases }), process.argv[3]);
  console.log('wrote ' + out + ' from notes-app ' + source);
} finally {
  fs.rmSync(scratch, { recursive: true, force: true });
}
