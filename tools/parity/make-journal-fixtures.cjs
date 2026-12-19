'use strict';
const fs = require('fs');
const os = require('os');
const path = require('path');
const { notesAppSource, seeded, wellFormed, writeFixture } = require('./source.cjs');

const { commit: source, load } = notesAppSource(process.argv[2], ['src']);
const { Store } = load('store.mts');
const { rand, pick } = seeded(20261218);
const START = 1_765_700_000_000;
const CASES = 40;
const TEN_MINUTES = 10 * 60 * 1000;
const WORDS = ['a', 'Plan', 'émoji 🎉', 'line\nbreak', '#tag x', ''];

function runCase() {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'journal-fixture-'));
  let now = START;
  const clock = () => now;
  try {
    const store = new Store(dir, { now: clock }).load();
    const steps = 1 + Math.floor(rand() * 30);
    for (let i = 0; i < steps; i++) {
      now += rand() < 0.1 ? TEN_MINUTES + 1 : Math.floor(rand() * 5000);
      const notes = store.notes.map((n) => n.id);
      const folders = store.folders.map((f) => f.id);
      const note = () => pick(notes);
      const roll = rand();
      if (roll < 0.3 || !notes.length) store.create({ title: pick(WORDS), body: pick(WORDS), tags: pick(['a b', '', 'x']), pinned: rand() < 0.3, folderId: rand() < 0.3 ? pick(folders) || null : null });
      else if (roll < 0.5) store.update(note(), { title: pick(WORDS), body: pick(WORDS) + i });
      else if (roll < 0.58) store.togglePin(note());
      else if (roll < 0.66) store.trash(note());
      else if (roll < 0.7) store.destroy(note());
      else if (roll < 0.8) store.createFolder({ name: pick(WORDS) || 'F', parentId: rand() < 0.4 ? pick(folders) || null : null });
      else if (roll < 0.86 && folders.length) store.renameFolder(pick(folders), pick(WORDS) + i);
      else if (roll < 0.94) store.setSettings({ theme: pick(['light', 'dark', 'system']), fontSize: 12 + Math.floor(rand() * 10) });
      else store.update(note(), { folderId: pick(folders) || null });
    }
    const read = (name) => (fs.existsSync(path.join(dir, name)) ? fs.readFileSync(path.join(dir, name), 'utf8') : null);
    const files = { notesJson: read('notes.json'), journal: read('notes.journal') };
    const loaded = new Store(dir, { now: clock }).load();
    const library = JSON.parse(JSON.stringify({ notes: loaded.notes, folders: loaded.folders, vaults: loaded.vaults, settings: loaded.settings }));
    return { now, steps, ...files, library };
  } finally {
    fs.rmSync(dir, { recursive: true, force: true });
  }
}

const cases = Array.from({ length: CASES }, runCase);
const records = cases.reduce((sum, c) => sum + (c.journal ? c.journal.split('\n').length - 1 : 0), 0);
const out = writeFixture('journal.json', wellFormed({ source, cases }), process.argv[3]);
console.log('wrote ' + cases.length + ' libraries with ' + records + ' journal records from notes-app ' + source + ' to ' + out);
