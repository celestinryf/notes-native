'use strict';
const fs = require('fs');
const os = require('os');
const path = require('path');
const { notesAppSource, seeded, writeFixture } = require('./source.cjs');

const { commit: source, load } = notesAppSource(process.argv[2], ['src']);
const { Store } = load('store.mts');
const { rand, pick } = seeded(20261218);
const CASES = 80;
const OPS = 14;

const NAMES = ['Plan', 'plan', 'Report 2024', 'Report', 'Meeting: notes?', 'émoji 🎉', '  spaced  out ', 'a.b', 'x.', '.dot', 'Untitled', 'Plan 2', 'con', 'Deep', 'node_modules', 'Ünïcode', 'tab\there', 'ok'];
const EXTS = ['.md', '.md', '.md', '.txt', '.MD', '.png', '.markdown', '', '.mdlock'];
const BODIES = ['# Heading\ntext\n', 'Same first line', 'Same first line', '', '---\ntags: [a, B]\n---\nBody #inline\n', 'line one\r\nline two\r\n', '#tag only', '﻿with a mark\n', 'Plan', 'x'.repeat(130)];
const TAGS = ['a, b', '', 'Work', 'a', 'new, Work'];
const LOCK = JSON.stringify({ notesLock: 1, tags: ['sealed'], lock: { v: 1, kdf: 'scrypt', N: 16384, salt: 'AA==', iv: 'AA==', tag: 'AA==', ct: 'AA==' } });

const rel = (root, p) => (p ? path.relative(root, p).split(path.sep).join('/') : null);
const byUnits = (a, b) => (a < b ? -1 : a > b ? 1 : 0);

function tree() {
  const files = {};
  const dirs = [''];
  const count = 1 + Math.floor(rand() * 7);
  for (let i = 0; i < count; i++) {
    const parent = pick(dirs);
    if (rand() < 0.3) { dirs.push((parent ? parent + '/' : '') + (pick(NAMES).replace(/[\t:?]/g, '').trim().replace(/[. ]+$/, '') || 'd')); continue; }
    const ext = pick(EXTS);
    const name = ((pick(NAMES).replace(/[\t:?]/g, '').trim() || 'f') + ext).replace(/[. ]+$/, '') || 'f';
    const file = (parent ? parent + '/' : '') + name;
    if (Object.keys(files).concat(dirs).some((k) => k.toLowerCase() === file.toLowerCase())) continue;
    files[file] =ext === '.mdlock' ? (rand() < 0.7 ? LOCK : 'not a lock') : pick(BODIES);
  }
  return { dirs: dirs.filter(Boolean), files };
}

function plant(root, t) {
  for (const d of t.dirs) fs.mkdirSync(path.join(root, d), { recursive: true });
  for (const [f, text] of Object.entries(t.files)) {
    fs.mkdirSync(path.dirname(path.join(root, f)), { recursive: true });
    fs.writeFileSync(path.join(root, f), text);
  }
}

function diskFiles(root) {
  const out = [];
  const walk = (dir) => {
    for (const e of fs.readdirSync(dir, { withFileTypes: true })) {
      const full = path.join(dir, e.name);
      if (e.isDirectory()) { out.push([rel(root, full) + '/', null]); walk(full); } else out.push([rel(root, full), fs.readFileSync(full, 'utf8')]);
    }
  };
  walk(root);
  return out.sort((a, b) => byUnits(a[0], b[0]));
}

function liveNotes(store) {
  return store.notes.filter((n) => n.filePath).sort((a, b) => byUnits(a.filePath, b.filePath));
}

function diskFolders(store) {
  return store.folders.filter((f) => f.dirPath).sort((a, b) => byUnits(a.dirPath, b.dirPath));
}

function snapshot(store, root) {
  const dirOf = (id) => { const f = id ? store.getFolder(id) : null; return f ? rel(root, f.dirPath) : null; };
  return {
    files: diskFiles(root),
    notes: liveNotes(store).map((n) => ({ file: rel(root, n.filePath), title: n.title, body: n.body, tags: n.tags, folder: dirOf(n.folderId), trashed: !!n.trashedAt, from: rel(root, n.trashedFrom) })),
    folders: diskFolders(store).map((f) => ({ dir: rel(root, f.dirPath), name: f.name, parent: dirOf(f.parentId) })),
  };
}

function randomOp(store) {
  const notes = liveNotes(store);
  const folders = diskFolders(store);
  const anyNote = () => Math.floor(rand() * notes.length);
  const anyFolder = () => (folders.length && rand() < 0.8 ? Math.floor(rand() * folders.length) : null);
  const kinds = ['create', 'create', 'title', 'body', 'tags', 'move', 'trash', 'restore', 'destroy', 'folder', 'renameFolder', 'moveFolder', 'deleteFolder', 'outside'];
  const kind = pick(kinds);
  if (kind === 'create') return { op: kind, title: rand() < 0.5 ? pick(NAMES) : null, body: pick(BODIES), tags: rand() < 0.4 ? pick(TAGS) : null, folder: anyFolder() };
  if (kind === 'folder') return { op: kind, name: pick(NAMES), parent: anyFolder() };
  if (kind === 'outside') return { op: kind, file: pick(NAMES).replace(/[\t:?]/g, '').trim() + pick(['.md', '.txt']), text: pick(BODIES) };
  if (['renameFolder', 'moveFolder', 'deleteFolder'].includes(kind)) {
    if (!folders.length) return { op: 'rescan' };
    const folder = Math.floor(rand() * folders.length);
    return { op: kind, folder, name: pick(NAMES), parent: anyFolder() };
  }
  if (!notes.length) return { op: 'rescan' };
  const note = anyNote();
  if (kind === 'title') return { op: kind, note, title: pick(NAMES) };
  if (kind === 'body') return { op: kind, note, body: pick(BODIES) };
  if (kind === 'tags') return { op: kind, note, tags: pick(TAGS) };
  if (kind === 'move') return { op: kind, note, folder: anyFolder() };
  return { op: kind, note };
}

async function apply(store, root, vaultId, o) {
  const notes = liveNotes(store);
  const folders = diskFolders(store);
  const note = o.note === undefined ? null : notes[o.note];
  const folderAt = (i) => (i === null || i === undefined ? null : folders[i]);
  switch (o.op) {
    case 'create': { const f = folderAt(o.folder); const data = { body: o.body, folderId: f ? f.id : null }; if (o.title !== null) data.title = o.title; if (o.tags !== null) data.tags = o.tags; return store.create(data); }
    case 'title': return store.update(note.id, { title: o.title });
    case 'body': return store.update(note.id, { body: o.body });
    case 'tags': return store.update(note.id, { tags: o.tags });
    case 'move': { const f = folderAt(o.folder); return store.update(note.id, { folderId: f ? f.id : null }); }
    case 'trash': return store.trash(note.id);
    case 'restore': return store.restore(note.id);
    case 'destroy': return store.destroy(note.id);
    case 'folder': { const p = folderAt(o.parent); return store.createFolder({ name: o.name, parentId: p ? p.id : null }); }
    case 'renameFolder': return store.renameFolder(folderAt(o.folder).id, o.name);
    case 'moveFolder': { const p = folderAt(o.parent); const r = store.moveFolder(folderAt(o.folder).id, p ? p.id : null); if (r.error) throw Object.assign(new Error(r.error), { code: 'EMOVE' }); return r; }
    case 'deleteFolder': { const r = store.deleteFolder(folderAt(o.folder).id); if (r && r.error) throw Object.assign(new Error(r.error), { code: 'EDELETE' }); return r; }
    case 'outside': fs.writeFileSync(path.join(root, o.file), o.text); return store.scanVault(vaultId);
    case 'rescan': return store.scanVault(vaultId);
    default: throw new Error('unknown op ' + o.op);
  }
}

async function main() {
  const cases = [];
  const scratch = fs.mkdtempSync(path.join(os.tmpdir(), 'notes-vault-fixtures-'));
  try {
    for (let c = 0; c < CASES; c++) {
      const home = c % 2 === 0;
      const t = tree();
      const root = path.join(scratch, 'v' + c, 'vault');
      fs.mkdirSync(root, { recursive: true });
      plant(root, t);
      let clock = 1_000_000;
      const store = new Store(path.join(scratch, 'v' + c, 'data'), { now: () => (clock += 1000) }).load();
      const vault = home ? store.addHomeVault(root) : store.addVault({ path: root, name: 'Vault' });
      await store.scanVault(vault.id);
      const steps = [{ op: 'scan', after: snapshot(store, root) }];
      for (let i = 0; i < OPS; i++) {
        const o = randomOp(store);
        let error = null;
        try { await apply(store, root, vault.id, o); } catch (err) { error = err.code || 'ERR'; }
        steps.push(Object.assign({}, o, { error, after: snapshot(store, root) }));
      }
      cases.push({ home, tree: t, steps });
    }
  } finally {
    fs.rmSync(scratch, { recursive: true, force: true });
  }
  const pieces = ['a', 'Plan', '.', '..', ' ', 'md', 'txt', 'é', '🎉', '2', 'x.y', 'MD', '.trash'];
  const names = ['', '.', '..', '...', '.md', '..md', 'a.', 'a..', '.a.', 'a.b.c', ' .md', 'x .md'];
  for (let i = 0; i < 400; i++) names.push(Array.from({ length: 1 + Math.floor(rand() * 5) }, () => pick(pieces)).join(''));
  const extnames = names.map((n) => [n, path.extname(n)]);
  const out = writeFixture('vault-answers.json', { source, extnames, cases }, process.argv[3]);
  console.log('wrote ' + cases.length + ' cases to ' + out);
}

main();
