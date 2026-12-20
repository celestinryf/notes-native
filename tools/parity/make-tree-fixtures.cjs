'use strict';
const fs = require('fs');
const os = require('os');
const path = require('path');
const { notesAppSource, seeded, writeFixture } = require('./source.cjs');

const { commit: source, load } = notesAppSource(process.argv[2], ['src']);
const { Store } = load('store.mts');
const { treeItems, TREE_NOTE_LIMIT } = load('renderer/tree-items.ts');
const { rand, pick } = seeded(20261220);
const CASES = 320;
const MAX_FOLDERS = 7;
const MAX_DEPTH = 3;
const MAX_NOTES = 30;

const NAMES = ['Work', 'work', 'Home', 'Archive', 'B', 'a', 'Zed', 'Ideas', 'Plans 2', 'Plans 10'];
const TITLES = ['Alpha', 'alpha', 'Beta', 'Zulu', 'Mango', 'kiwi', 'Note 2', 'Note 10', ''];
const BODIES = ['', 'First line\nmore', '# Heading\n\ntext', 'plain'];
const VAULTS = [{ id: 'home', path: '/vaults/home', home: true }, { id: 'other', path: '/vaults/other' }];

const chance = (p) => rand() < p;
const count = (max) => Math.floor(rand() * (max + 1));
const noteCount = () => {
  const r = rand();
  return r < 0.7 ? Math.floor((r / 0.7) * (TREE_NOTE_LIMIT + 1)) : TREE_NOTE_LIMIT + 1 + Math.floor(((r - 0.7) / 0.3) * (MAX_NOTES - TREE_NOTE_LIMIT));
};
const subset = (list, p) => list.filter(() => chance(p));

function shuffled(list) {
  const out = list.slice();
  for (let i = out.length - 1; i > 0; i--) {
    const j = Math.floor(rand() * (i + 1));
    [out[i], out[j]] = [out[j], out[i]];
  }
  return out;
}

function library() {
  const folders = [];
  const depth = new Map();
  const n = Math.floor(rand() * (MAX_FOLDERS + 1));
  for (let i = 0; i < n; i++) {
    const parent = pick([null, ...folders, ...folders]);
    const id = 'f' + i;
    const d = parent && depth.get(parent.id) < MAX_DEPTH ? depth.get(parent.id) + 1 : 0;
    depth.set(id, d);
    const f = { id, name: pick(NAMES), createdAt: Math.floor(rand() * 5) };
    if (d > 0) f.parentId = parent.id;
    if (chance(0.25)) f.order = Math.floor(rand() * 4);
    if (chance(0.25)) f.book = true;
    folders.push(f);
  }
  const notes = [];
  let next = 0;
  const addNotes = (folderId) => {
    const ids = [];
    for (let i = noteCount(); i > 0; i--) {
      const id = 'n' + next++;
      ids.push(id);
      const note = { id, title: pick(TITLES), body: pick(BODIES), createdAt: Math.floor(rand() * 20), updatedAt: Math.floor(rand() * 20) };
      if (folderId) note.folderId = folderId;
      if (chance(0.2)) note.pinned = true;
      if (chance(0.1)) note.trashedAt = 100;
      if (chance(0.05)) note.lock = { salt: 's', iv: 'i', tag: 't', ct: 'c' };
      if (chance(0.1)) note.remindAt = 500 + Math.floor(rand() * 10);
      if (chance(0.05)) note.sticky = { color: 'leaf' };
      if (chance(0.15)) note.vaultId = pick(VAULTS).id;
      notes.push(note);
    }
    return ids;
  };
  addNotes(null);
  for (const f of folders) {
    const ids = addNotes(f.id);
    if (f.book && chance(0.8)) f.pageOrder = shuffled(subset(ids, 0.6)).concat(chance(0.2) ? ['gone'] : []);
  }
  if (chance(0.1)) notes.push({ id: 'n' + next++, title: 'Lost', folderId: 'missing', createdAt: 1, updatedAt: 1 });
  return { schemaVersion: 2, settings: { sort: pick(['updated', 'created', 'title']) }, vaults: chance(0.5) ? VAULTS : [], folders, notes: shuffled(notes) };
}

function flatten(nodes) {
  return nodes.flatMap((n) => [n, ...flatten(n.children)]);
}

function compact(item) {
  if (item.kind === 'folder') return Object.assign({}, item, { node: item.node.id });
  if (item.kind === 'note') return Object.assign({}, item, { note: item.note.id });
  return item;
}

function byIds(outline) {
  const rows = {};
  const ids = (list) => list.map((row) => { rows[row.id] = row; return row.id; });
  const notes = Object.fromEntries(Object.entries(outline.notes).map(([key, list]) => [key, ids(list)]));
  return { notes, pinned: ids(outline.pinned), rows };
}

function treeCase(store, doc) {
  const sort = pick([null, 'updated', 'created', 'title']);
  const folderIds = doc.folders.map((f) => f.id);
  const folders = chance(0.3) ? subset(['', ...folderIds, 'missing'], 0.5) : null;
  const outline = store.noteOutline(sort || undefined, folders || undefined);
  const tree = store.folderTree();
  const nodes = flatten(tree);
  const noteIds = doc.notes.map((n) => n.id);
  const deep = Object.values(outline.notes).flatMap((rows) => rows.filter((n) => !n.pinned).slice(TREE_NOTE_LIMIT)).map((n) => n.id);
  const currentId = deep.length && chance(0.4) ? pick(deep) : pick([null, 'missing', ...noteIds, ...noteIds]);
  const clicked = pick([null, 'n:', 'p:', 'p:', 'x:']);
  const input = {
    scope: nodes.length && chance(0.25) ? pick(nodes).id : null,
    open: subset(folderIds, 0.6),
    showAll: subset(['', ...folderIds], 0.2),
    here: subset(folderIds, 0.3),
    revealing: chance(0.3),
    currentId,
    activeKey: currentId && clicked ? clicked + currentId : null,
    headings: Array.from({ length: count(5) }, (_, i) => ({ level: 1 + Math.floor(rand() * 6), text: 'h' + i })),
  };
  const { items, active, revealed } = treeItems(Object.assign({}, input, {
    outline, tree, scope: input.scope ? nodes.find((n) => n.id === input.scope) : null,
    open: new Set(input.open), showAll: new Set(input.showAll), here: new Set(input.here),
  }));
  return { sort, folders, outline: byIds(outline), tree, input, items: items.map(compact), active, revealed };
}

function main() {
  const scratch = fs.mkdtempSync(path.join(os.tmpdir(), 'notes-tree-fixtures-'));
  const cases = [];
  try {
    for (let c = 0; c < CASES; c++) {
      const doc = library();
      const dataDir = path.join(scratch, 'c' + c);
      fs.mkdirSync(dataDir, { recursive: true });
      fs.writeFileSync(path.join(dataDir, 'notes.json'), JSON.stringify(doc));
      const store = new Store(dataDir, { now: () => 1_000_000 }).load();
      cases.push(Object.assign({ library: doc }, treeCase(store, doc)));
    }
  } finally {
    fs.rmSync(scratch, { recursive: true, force: true });
  }
  const out = writeFixture('tree.json', { source, cases }, process.argv[3]);
  console.log('wrote ' + cases.length + ' cases from notes-app ' + source + ' to ' + out);
}

main();
