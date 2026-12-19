'use strict';
const fs = require('fs');
const os = require('os');
const path = require('path');
const { notesAppSource, seeded, writeFixture } = require('./source.cjs');

process.env.NOTES_APP_MARKITDOWN_BIN = path.join(os.tmpdir(), 'no-markitdown-' + process.pid);
const { commit: source, load } = notesAppSource(process.argv[2], ['src']);
const { Store } = load('store.mts');
const F = load('files.mts');
const H = load('shared/helpers.mts');
if (load('markitdown.mts').available()) throw new Error('MarkItDown must be off so sheet text does not depend on this computer');
const { rand, pick } = seeded(20261219);
const CASES = 60;
const OPS = 24;
const FIRST_TIME = 1_700_000_000;

const NAMES = ['notes.md', 'Plan.txt', 'data.csv', 'page.html', 'dev.url', 'scan.pdf', 'photo.png', 'report.rtf', 'old.doc', 'budget.xlsx', 'sheet.ods', 'blob.dat', 'Makefile', 'README', 'weird name.MD'];
const CONTENTS = {
  heading: '# Title\n\nbody\n',
  plain: 'plain text',
  empty: '',
  crlf: 'line one\r\nline two\r\n',
  bom: '\ufeff# Marked\n',
  latin1: [0x63, 0x61, 0x66, 0xe9],
  nul: [0x68, 0x00, 0x69],
  rtf: '{\\rtf1\\ansi Hello \\b world\\b0\\par second line}',
  rtfEscapes: "{\\rtf1 caf\\'e9 \\u8364? price}",
};
const TITLES = ['My file', ''];
const TAGS = [['a', 'b'], 'x, y'];

const bytesOf = (content) => (typeof content === 'string' ? Buffer.from(content, 'utf8') : Buffer.from(content));

const STARTS = { plain: 'hello\n', empty: '', nul: [0x68, 0x00, 0x69], lateNul: Buffer.concat([Buffer.alloc(8192, 0x61), Buffer.from([0])]), edgeNul: Buffer.concat([Buffer.alloc(8191, 0x61), Buffer.from([0])]), missing: null, dir: null };

function kinds(scratch) {
  const exts = new Set(['pdf', ...F.TEXT_EXT, ...H.WORD_EXT, ...H.SHEET_EXT, ...H.IMAGE_EXT, 'dat', 'bin', 'xyz', 'md5', 'docxx']);
  const names = [];
  for (const ext of exts) names.push('f.' + ext, 'F.' + ext.toUpperCase());
  names.push('Makefile', 'README', 'archive.tar.gz', '.env', 'no-ext.', 'deep.md/inner');
  const out = [];
  let n = 0;
  for (const name of names) {
    for (const [label, content] of Object.entries(STARTS)) {
      const dir = path.join(scratch, 'kinds', String(n++));
      const file = path.join(dir, name);
      fs.mkdirSync(path.dirname(file), { recursive: true });
      if (label === 'dir') fs.mkdirSync(file);
      else if (content !== null) fs.writeFileSync(file, bytesOf(content));
      out.push([name, label, F.kindOf(file)]);
    }
  }
  return out;
}

async function extracted(scratch) {
  const out = [];
  const dir = path.join(scratch, 'extracted');
  fs.mkdirSync(dir, { recursive: true });
  for (const name of NAMES) {
    const kind = F.kindOf(path.join(dir, name));
    if (kind !== 'docx' && kind !== 'sheet') continue;
    for (const [label, content] of Object.entries(CONTENTS)) {
      const file = path.join(dir, label + '-' + name);
      fs.writeFileSync(file, bytesOf(content));
      const read = await F.readNoteText(kind, file);
      out.push([path.extname(name).slice(1).toLowerCase(), label, read.body === undefined ? null : read.body]);
    }
  }
  return out;
}

function write(root, name, label, time) {
  const file = path.join(root, name);
  fs.writeFileSync(file, bytesOf(CONTENTS[label]));
  fs.utimesSync(file, time, time);
}

function snapshot(store, root) {
  const rel = (p) => (p ? path.relative(root, p).split(path.sep).join('/') : null);
  return {
    notes: store.notes.map((n) => ({
      file: rel(n.filePath), title: n.title, body: n.body, tags: n.tags, kind: n.fileKind, trashed: !!n.trashedAt,
      noMtime: n.fileMtime === null, fresh: n.fileMtime === F.mtimeOf(n.filePath),
    })),
    fileNotes: store.fileNotes().map((n) => store.notes.indexOf(n)),
    outside: store.textFilesOutsideHome().map((r) => rel(r.filePath)),
  };
}

function randomOp(store) {
  const anyNote = () => Math.floor(rand() * store.notes.length);
  const kind = pick(['link', 'link', 'link', 'linkAgain', 'relink', 'refresh', 'refresh', 'trash', 'restore', 'write', 'write', 'remove', 'marked', 'fill', 'reopen']);
  if (kind === 'link') {
    const o = { op: kind, name: pick(NAMES), dotted: rand() < 0.2 };
    if (rand() < 0.3) o.title = pick(TITLES);
    if (rand() < 0.3) o.tags = pick(TAGS);
    return o;
  }
  const linkedName = () => (store.notes.length && rand() < 0.6 ? path.basename(store.notes[anyNote()].filePath) : pick(NAMES));
  if (kind === 'write') return { op: kind, name: linkedName(), content: pick(Object.keys(CONTENTS)) };
  if (kind === 'remove') return { op: kind, name: linkedName() };
  if (kind === 'reopen') return { op: kind };
  if (!store.notes.length) return { op: 'link', name: pick(NAMES), dotted: false };
  if (kind === 'relink') {
    const o = { op: kind, note: anyNote(), name: pick(NAMES) };
    if (rand() < 0.4) o.body = pick(['relinked body', '']);
    return o;
  }
  return { op: kind, note: anyNote() };
}

async function apply(state, root, o) {
  const { store } = state;
  const note = o.note === undefined ? null : store.notes[o.note];
  switch (o.op) {
    case 'link': {
      const target = o.dotted ? root + '/sub/../' + o.name : path.join(root, o.name);
      const opts = {};
      if (o.title !== undefined) opts.title = o.title;
      if (o.tags !== undefined) opts.tags = o.tags;
      return { result: store.notes.indexOf(await store.linkFile(target, opts)) };
    }
    case 'linkAgain': return { result: store.notes.indexOf(await store.linkFile(note.filePath)) };
    case 'relink': store.relinkFileNote(note.id, path.join(root, o.name), o.body); return {};
    case 'refresh': return { result: await store.refreshFileNote(note.id) };
    case 'trash': store.trash(note.id); return {};
    case 'restore': store.restore(note.id); return {};
    case 'write': o.time = state.nextTime(); write(root, o.name, o.content, o.time); return {};
    case 'remove': fs.rmSync(path.join(root, o.name), { force: true }); return {};
    case 'marked': return { result: store.markFileWritten(note.id) === null };
    case 'fill': await store.fillFileText(note.id); return {};
    case 'reopen': state.store = state.open(); return {};
    default: throw new Error('unknown op ' + o.op);
  }
}

async function main() {
  const scratch = fs.mkdtempSync(path.join(os.tmpdir(), 'notes-linked-fixtures-'));
  const cases = [];
  let kindAnswers, texts;
  try {
    kindAnswers = kinds(scratch);
    texts = await extracted(scratch);
    for (let c = 0; c < CASES; c++) {
      const root = path.join(scratch, 'c' + c, 'files');
      fs.mkdirSync(root, { recursive: true });
      let time = FIRST_TIME;
      const planted = [];
      for (const name of NAMES) {
        if (rand() < 0.6) {
          const label = pick(Object.keys(CONTENTS));
          write(root, name, label, (time += 10));
          planted.push([name, label, time]);
        }
      }
      let clock = 1_000_000;
      const dataDir = path.join(scratch, 'c' + c, 'data');
      const state = { open: () => new Store(dataDir, { now: () => (clock += 1000) }).load(), nextTime: () => (time += 10) };
      state.store = state.open();
      const steps = [];
      for (let i = 0; i < OPS; i++) {
        const o = randomOp(state.store);
        let error = null;
        let outcome = {};
        try { outcome = await apply(state, root, o); } catch (err) { error = err.code || 'ERR'; }
        steps.push(Object.assign({}, o, { error, result: outcome.result === undefined ? null : outcome.result, after: snapshot(state.store, root) }));
      }
      cases.push({ planted, steps });
    }
  } finally {
    fs.rmSync(scratch, { recursive: true, force: true });
  }
  const bytesBy = (table) => Object.fromEntries(Object.entries(table).map(([label, content]) => [label, content === null ? null : Array.from(bytesOf(content))]));
  const out = writeFixture('linked.json', { source, contents: bytesBy(CONTENTS), starts: bytesBy(STARTS), kinds: kindAnswers, texts, cases }, process.argv[3]);
  console.log('wrote ' + cases.length + ' cases and ' + kindAnswers.length + ' kinds to ' + out);
}

main();
