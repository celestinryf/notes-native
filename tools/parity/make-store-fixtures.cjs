'use strict';
const { notesAppSource, seeded, wellFormed, writeFixture } = require('./source.cjs');

const { commit: source, load } = notesAppSource(process.argv[2], ['src']);
const S = load('store.mts');
const { rand, pick } = seeded(20261216);
const NOW = 1_765_700_000_000;
const COUNT = 600;

const ANY = [null, true, false, 0, 1, -1, 2, 7, 18, 333.6, 1.26, 900, 3, 50, 9999, -4.5, 0.25, '', 'x', 'yes', '18', ' 42 ', '0x10', '1e3', 'abc', 'Infinity', '-7', [], ['a'], ['a', 3, 'b'], [5], ['5'], {}, { x: 1 }];
const TIMES = [null, 0, 1, -1, 1_765_000_000_000, 1_700_000_000_123, 'x', '5', true, [], {}];
const WORDS = ['a', 'B', 'Work', '  spaced   out  ', 'tab\there', 'line\nbreak', 'émoji 🎉', '#tag', 'x'.repeat(90), '🎉'.repeat(41), ''];

function maybe(o, key, pool) {
  if (rand() < 0.55) o[key] = pick(pool);
}

const SETTING_POOLS = {
  hotkey: ['ctrl+alt+k', 'garbage', 'Alt+Space', 'cmd+shift+p', 'CommandOrControl+Alt+N', 'Super+N', 5],
  theme: ['system', 'light', 'dark', 'neon'],
  colorScheme: ['notes', 'ocean', 'custom', 'sepia', 'unknown', 'toString'],
  customColors: [{ light: { background: '#AABBCC', text: '#000000', accent: '#ff0000' } }, { dark: { background: '#123', text: '#000000', accent: '#ff0000' } }, { light: 'x', dark: { background: '#0a0b0c', text: '#FFFFFF', accent: '#abcdef' } }, [], 'x'],
  fontSize: [16, 900, 3, '18', 'abc', 12.5, 27.5],
  sort: ['updated', 'created', 'title', 'x'],
  listMode: ['tree', 'list', 'x'],
  listLayout: [0, 1, 2, '1', null],
  lastFolderId: ['f1', '', 7],
  sidebarWidth: [50, 9999, 232, '300', 'wide', 333.6],
  listWidth: [50, 9999, 300, 'wide', 333.6, 220.5],
  expandedFolders: [['a', 'b', 3], 'a', []],
  treeExpanded: [['a', null, 'c'], {}],
  hintsShown: [['a', 3, 'b'], 'a'],
  editorMode: ['source', 'rendered', 'x'],
  editorAlign: ['left', 'center', 'right', 'up'],
  editorWidth: [760, 0, -5, 10, 5000, '900', 'x', 480.5],
  columnLayout: [0, 1, 2, 3, '2'],
  panes: [null, { split: true, ratio: 0.33333, active: 'right', left: { ids: ['a', 'b', 'a', 7], current: 'b' }, right: { ids: ['b', 'c'], current: 'b' } }, { split: false, ratio: 'x', left: { ids: 'a' }, right: { ids: ['z'], current: 'z' } }, { split: 1, ratio: 0.95, active: 'right', left: [], right: { ids: ['q'.repeat(101), 'r'], current: 'r' } }, 'x', []],
  gitRemote: ['  https://example.com/x.git  ', 7, 'y'.repeat(600)],
  ttsVoice: ['Voice', 42, 'v'.repeat(250)],
  ttsRate: [9, 'fast', 1.26, 0.1, '1.5'],
  zoomLevel: [1.3, -9, 9, '2', 'x', null],
  window: [{ x: 10.4, y: 20.6, width: 800, height: 600 }, { width: 1100, height: 720 }, { x: 'a', y: 0, width: 1100, height: 720 }, { x: 0, y: 0, width: 100, height: 600 }, [], 'x'],
  extraKey: ['kept', 3, { nested: true }],
};

function settingsInput() {
  if (rand() < 0.05) return pick(['bad', ['x'], null, 5]);
  const o = {};
  for (const [key, pool] of Object.entries(SETTING_POOLS)) maybe(o, key, pool.concat(rand() < 0.3 ? ANY : []));
  for (const key of ['openAtLogin', 'alwaysOnTop', 'autoUpdate', 'sidebarCollapsed', 'listCollapsed', 'tagsCollapsed', 'gitEnabled']) maybe(o, key, ANY);
  return o;
}

const STICKIES = [{ x: 10.6, y: null, w: 50, h: 5000, color: 'leaf', onTop: false }, { color: 'neon', onTop: 0 }, { x: '3', w: 300.4 }, [], 'x', null];
const LIVES = [{ role: 'host', url: 'http://x', token: 't', port: 8080, pending: 1 }, { role: 'guest', url: 'http://y', port: 'x' }, { role: 'other', url: 'x' }, { role: 'host' }, [], null];
const LOCKS = [{ salt: 's', iv: 'i', tag: 't', ct: 'c', N: 16384 }, { salt: 's', iv: 'i', tag: 't', ct: 'c' }, { salt: '', iv: 'i', tag: 't', ct: 'c' }, [], null];
const TEX = [{ engine: 'xelatex', haltOnError: true, compileOnSave: 'yes' }, { engine: 'context' }, [], 'x', null, {}];

function noteInput() {
  if (rand() < 0.05) return pick([null, 5, 'x', [1, 2], []]);
  const o = {};
  if (rand() < 0.8) o.id = pick(['n1', 'n2', 'abc']);
  maybe(o, 'title', WORDS.concat([42, null]));
  maybe(o, 'body', WORDS.concat([null, 7]));
  maybe(o, 'tags', ['a b', 'A, #b, a', ['x', 'Y', 3, null], 5, '', [], ['#One two']]);
  maybe(o, 'folderId', ['f1', '', 3]);
  maybe(o, 'filePath', ['C:\\notes\\a.md', '', 4]);
  maybe(o, 'fileKind', ['text', 'pdf', 'movie', 3]);
  maybe(o, 'vaultId', ['v1', '', null]);
  maybe(o, 'trashedFrom', ['C:\\x.md', '', 1]);
  maybe(o, 'sticky', STICKIES);
  maybe(o, 'live', LIVES);
  maybe(o, 'lock', LOCKS);
  maybe(o, 'pinned', ANY);
  maybe(o, 'keepOutOfHistory', [true, 'true', 1, false]);
  maybe(o, 'texOptions', TEX);
  for (const key of ['createdAt', 'updatedAt', 'trashedAt', 'fileMtime']) maybe(o, key, TIMES);
  for (const key of ['remindAt', 'remindedAt']) maybe(o, key, TIMES.concat([1_765_000_000_000.6]));
  return o;
}

function folderInput() {
  if (rand() < 0.05) return pick([null, 5, 'x', []]);
  const o = {};
  if (rand() < 0.8) o.id = pick(['f1', 'f2']);
  maybe(o, 'name', WORDS.concat([null, 0, false, 12, ['a', 'b'], { a: 1 }]));
  maybe(o, 'parentId', ['f2', '', 9]);
  maybe(o, 'createdAt', TIMES);
  maybe(o, 'order', [0, 2, 1.5, 'first', null, -3]);
  maybe(o, 'vaultId', ['v1', '']);
  maybe(o, 'dirPath', ['C:\\v\\a', '']);
  maybe(o, 'book', ANY);
  maybe(o, 'pageOrder', [['a', '', 'b', 3], 'a', []]);
  return o;
}

const generated = (input) => !(input && typeof input === 'object' && typeof input.id === 'string' && input.id);
const json = (v) => (v === undefined ? null : JSON.parse(JSON.stringify(v)));
const settings = Array.from({ length: COUNT }, () => { const input = settingsInput(); return { input, out: json(S.sanitizeSettings(input)) }; });
const notes = Array.from({ length: COUNT }, () => { const input = noteInput(); return { input, idGenerated: generated(input), out: json(S.sanitizeNote(input, NOW)) }; });
const folders = Array.from({ length: COUNT }, () => { const input = folderInput(); return { input, idGenerated: generated(input), out: json(S.sanitizeFolder(input, NOW)) }; });
const names = WORDS.concat([null, 0, false, 12, ['a', 'b'], { a: 1 }, ' \t\r\n ', 'a\u00a0b\u2028c']).map((input) => ({ input, out: S.cleanFolderName(input) }));

const out = writeFixture('store.json', wellFormed({ source, now: NOW, settings, notes, folders, names }), process.argv[3]);
console.log('wrote ' + settings.length + ' settings, ' + notes.length + ' notes, ' + folders.length + ' folders and ' + names.length + ' names from notes-app ' + source + ' to ' + out);
