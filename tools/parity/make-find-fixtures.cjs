'use strict';
const { notesAppSource, seeded, wellFormed, writeFixture } = require('./source.cjs');

const ALPHABETS = [
  ['a', 'b', 'A', 'B', ' '],
  ['a', 'A'],
  ['k', 'K', '\u212a', 's', 'S', '\u017f', 'ß', '\u1e9e', 'x', ' '],
  ['e', 'é', 'É', 'e\u0301', '\u0301', 'à', 'À', 'å', 'Å', '\u212b', 'ç', ' ', '-'],
  ['σ', 'ς', 'Σ', 'ι', 'Ι', '\u0345', '\u1fbe', 'Ω', '\u2126', 'ω', 'µ', 'μ', 'Μ', '\u0390', '\u1fd3', ' '],
  ['i', 'I', 'İ', 'ı', 'i\u0307', 's', 't', ' '],
  ['😀', '👍', '👍🏽', '👩‍💻', '🇫🇷', 'a', ' ', '\ufe0f'],
  ['.', '*', '+', '?', '^', '$', '{', '}', '(', ')', '|', '[', ']', '\\', '/', '-', '1', 'a', ' '],
  ['_', 'a', '1', '²', 'Ⅷ', 'ⅷ', 'Ⓐ', 'ⓐ', '日', '本', '語', '،', 'ع', ' ', '.'],
  ['𐐀', '𐐨', '𝐀', '𝟙', '𠮷', 'a', ' '],
  ['the', 'The', 'cat', 'CAT', 'x', ' ', '\n', '\r\n', '\t', '\u00a0', ',', '.'],
];
const OPTIONS = [
  { matchCase: false, wholeWord: false },
  { matchCase: true, wholeWord: false },
  { matchCase: false, wholeWord: true },
  { matchCase: true, wholeWord: true },
];
const SEED = 20261228;
const CASES = 2400;
const LAST_CODE_POINT = 0x10ffff;

const changesCase = (c) => c.toLowerCase() !== c || c.toUpperCase() !== c;

function findCases({ findOffsets, isQueryText }) {
  const { rand, pick } = seeded(SEED);
  const below = (n) => Math.floor(rand() * n);
  const write = (alphabet, most) => Array.from({ length: below(most + 1) }, () => pick(alphabet)).join('');
  const cut = (points) => { const from = below(points.length); return points.slice(from, from + 1 + below(4)); };
  const recase = (c) => {
    const changed = pick([c, c, c.toUpperCase(), c.toLowerCase()]);
    return [...changed].length === 1 ? changed : c;
  };
  return Array.from({ length: CASES }, () => {
    const alphabet = rand() < 0.15 ? ALPHABETS.flat() : pick(ALPHABETS);
    const text = write(alphabet, 40);
    const points = [...text];
    const query = rand() < 0.75 ? cut(points).map(recase).join('') : write(alphabet, 3);
    const slice = rand() < 0.6 ? [...query].map(recase).join('') : cut(points).join('');
    return { text, query, slice, offsets: OPTIONS.map((o) => findOffsets(text, query, o)), same: OPTIONS.map((o) => isQueryText(slice, query, o)) };
  });
}

function caseGroups(findOffsets) {
  const letters = Array.from({ length: LAST_CODE_POINT + 1 }, (_, code) => String.fromCodePoint(code)).filter((c) => c.isWellFormed() && changesCase(c));
  const text = letters.join('');
  return letters.map((letter) => findOffsets(text, letter).map((at) => String.fromCodePoint(text.codePointAt(at))).join(''));
}

const { commit: source, load } = notesAppSource(process.argv[2], ['src/renderer']);
const find = load('renderer/find-text.ts');
console.log('wrote', writeFixture('find.json', wellFormed({ source, caseGroups: [...new Set(caseGroups(find.findOffsets))], cases: findCases(find) })));
