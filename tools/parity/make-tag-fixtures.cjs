'use strict';
const fs = require('fs');
const path = require('path');
const { notesAppSource, writeFixture } = require('./source.cjs');

const RED = '<span style="color:#c62828">';

const COMMANDS = [
  ['underline', 'one two three', 'two', 'one <u>two</u> three'],
  ['highlight', 'one two three', 'two', 'one <mark>two</mark> three'],
  ['color-red', 'one two three', 'two', `one ${RED}two</span> three`],
  ['underline', 'a **b** c', 'a **b** c', '<u>a **b** c</u>'],
  ['highlight', 'see [text](https://a.b) here', 'xt](https://a.b) he', 'see [te<mark>xt</mark>](https://a.b) <mark>he</mark>re'],
  ['underline', '- one\n- two', 'one\n- two', '- <u>one</u>\n- <u>two</u>'],
  ['color-red', '- [ ] one\n- [x] two', 'one\n- [x] two', `- [ ] ${RED}one</span>\n- [x] ${RED}two</span>`],
  ['underline', '# A title', 'title', '# A <u>title</u>'],
  ['highlight', '> a quote', 'quote', '> a <mark>quote</mark>'],
  ['underline', '| a | b |\n| --- | --- |\n| c | d |', 'c', '| a | b |\n| --- | --- |\n| <u>c</u> | d |'],
  ['color-red', 'x\n\ny', 'x\n\ny', `${RED}x</span>\n\n${RED}y</span>`],
];

const TAGS = ['u', 'mark', 'sub', 'sup', 'kbd', 'small', 'b', 'strong', 'i', 'em', 's', 'del'];

const DRAWN = [
  ...TAGS.map((tag) => `one <${tag}>two</${tag}> three`),
  'one<br>two',
  'one <span style="color:red">two</span> three',
  'one <span style="background-color:#ff0">two</span> three',
  '<details>\n<summary>Title</summary>\n\nText\n\n</details>',
  '<details open><summary>Title</summary>\nText\n</details>',
];

function editorOf(notesApp, jsdomDir) {
  const { JSDOM } = require(require.resolve('jsdom', { paths: [jsdomDir] }));
  const bundle = fs.readFileSync(path.join(notesApp, 'src', 'renderer', 'vendor', 'editor.bundle.js'), 'utf8');
  const { window } = new JSDOM('<!doctype html><body><div id="host"></div></body>', { runScripts: 'outside-only', pretendToBeVisual: true });
  window.eval(bundle + ';window.NotesEditor = NotesEditor;');
  return { window, editor: window.NotesEditor.create(window.document.getElementById('host'), {}) };
}

function savedBy(editor, note) {
  const lossless = editor.setMarkdown(note);
  const rendered = editor.getMarkdown();
  return { note, opensAs: lossless ? 'rendered' : 'source', saved: lossless ? rendered : note, rendered };
}

function make(notesApp, jsdomDir) {
  const { commit } = notesAppSource(notesApp, ['src/editor', 'src/renderer']);
  const { window, editor } = editorOf(notesApp, jsdomDir);
  const commands = COMMANDS.map(([format, text, selected, note]) => ({ format, text, selected, ...savedBy(editor, note) }));
  const drawn = DRAWN.map((note) => savedBy(editor, note));
  window.close();
  return { commit, commands, drawn };
}

const [notesApp, jsdomDir] = process.argv.slice(2);
if (!notesApp || !jsdomDir) throw new Error('usage: node tools/parity/make-tag-fixtures.cjs <notes-app dir> <a folder with jsdom 26 installed>');
console.log('wrote ' + writeFixture('tags.json', make(path.resolve(notesApp), path.resolve(jsdomDir))));
