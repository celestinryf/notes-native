'use strict';
const { notesAppSource, seeded, writeFixture } = require('./source.cjs');

const { commit: source, shared } = notesAppSource(process.argv[2]);
const { MENU_COMMANDS, macAccelerator } = shared('menu-commands.mts');
const { shortcutText } = shared('primary-key.mts');
const { rand, pick } = seeded(20261222);

const sections = Object.entries(MENU_COMMANDS).map(([name, entries]) => ({ name, entries: entries.map((e) => (e === 'separator' ? 'separator' : { id: e.id, label: e.label, keys: e.keys, fromAnyWindow: !!e.fromAnyWindow })) }));
const keysPool = [...'ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789,.;/=-`\'[]\\'].concat(['F1', 'F12', 'Enter', 'Tab', 'Up', 'PageDown', 'Space', 'Del']);
const modifierPool = ['Ctrl', 'Shift', 'Alt'];
const accelerators = [];
for (let i = 0; i < 400; i++) {
  const keys = [...modifierPool.filter(() => rand() < 0.5), pick(keysPool)].join('+');
  accelerators.push({ keys, mac: macAccelerator(keys) });
}
const texts = [];
const words = ['Ctrl', 'Alt', 'Shift', 'Ctrl+Y', 'Ctrl+Space', 'Ctrl+Shift+[', 'Ctrl+Alt+]', 'Ctrl+Shift+Del', 'XCtrl', 'Ctrlx', 'Alt+F', 'press', '+', ' ', 'then', 'or'];
for (let i = 0; i < 300; i++) {
  const text = Array.from({ length: 1 + Math.floor(rand() * 6) }, () => pick(words)).join(pick(['', ' ', '+']));
  texts.push({ text, mac: shortcutText(text, true) });
}
console.log('wrote', writeFixture('menu-commands.json', { source, sections, accelerators, texts }));
