'use strict';
const fs = require('fs');
const os = require('os');
const path = require('path');
const { execFileSync } = require('child_process');
const { notesAppSource, writeFixture } = require('./source.cjs');

const { commit: source, load } = notesAppSource(process.argv[2], ['src']);
const { Store } = load('store.mts');
const NOW = 1_765_700_060_000;
const FILES = ['notes.json', 'dashboards.json', 'recent.json'];

const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'dashboard-fixture-'));
try {
  execFileSync('cargo', ['run', '--quiet', '--locked', '-p', 'notes-core', '--example', 'save_dashboards', '--', dir], { cwd: path.join(__dirname, '..', '..'), stdio: 'inherit' });
  const read = () => Object.fromEntries(FILES.map((name) => [name, fs.readFileSync(path.join(dir, name), 'utf8')]));
  const saved = read();
  const store = new Store(dir, { now: () => NOW }).load();
  if (store.loadError || store.saveBlocked) throw new Error('notes-app could not open the library: ' + (store.loadError || store.saveBlocked));
  store.setSettings({ theme: 'dark' });
  store.save();
  const after = read();
  if (after['notes.json'] === saved['notes.json']) throw new Error('notes-app did not save the library again');
  const out = writeFixture('dashboards.json', { source, saved, after }, process.argv[3]);
  console.log('wrote a library the port saved and notes-app ' + source + ' saved again to ' + out);
} finally {
  fs.rmSync(dir, { recursive: true, force: true });
}
