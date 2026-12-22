'use strict';
const { notesAppSource, seeded, wellFormed, writeFixture } = require('./source.cjs');

const { commit: source, shared } = notesAppSource(process.argv[2]);
const { diffText, diffCounts, diffSummary, foldUnchanged } = shared('text-diff.mts');
const { rand, pick } = seeded(20261222);
const SHORT = 500;

const WORDS = ['the', 'cat', 'sat', 'on', 'mat', 'Budget', 'review', 'March', '10', '3rd', '2024', 'café', 'très', 'Ünïcode', 'καλημέρα', 'κόσμε', '日本語', '中文', 'snake_case', 'x', 'e\u0301', 'n\u0303o', '🎉', '👍🏽', '٣٤', 'Ⅻ', '²', 'ǅ', 'ʰ', 'क\u0903', 'a\u200Bb'];
const PUNCT = ['.', ',', '!', '?', ';', ':', '-', '(', ')', '"', "'", '#', '*', '`', '\u2026', '\u2013', '\u00AB'];
const SPACES = [' ', ' ', ' ', '  ', '\t', '\u00A0', '\u3000', '\u2028', '\uFEFF', '\u0085'];
const BREAKS = ['\n', '\n', '\n\n', '\r\n', '\r\n\r\n'];

function sentence() {
  const n = 1 + Math.floor(rand() * 9);
  let out = '';
  for (let i = 0; i < n; i++) {
    out += pick(WORDS);
    if (rand() < 0.2) out += pick(PUNCT);
    if (i < n - 1) out += pick(SPACES);
  }
  return out + (rand() < 0.6 ? pick(PUNCT) : '');
}

function paragraphs(count) {
  return Array.from({ length: count }, () => Array.from({ length: 1 + Math.floor(rand() * 3) }, sentence).join(' '));
}

function joinParas(paras) {
  let out = '';
  paras.forEach((p, i) => { out += p; if (i < paras.length - 1) out += pick(BREAKS); });
  return out;
}

function tokensOf(text) {
  return text.match(/\s+|[\p{L}\p{N}_]+|[^\s\p{L}\p{N}_]/gu) || [];
}

function editTokens(text, edits) {
  const t = tokensOf(text);
  for (let e = 0; e < edits; e++) {
    const at = Math.floor(rand() * (t.length + 1));
    const r = rand();
    if (r < 0.35) t.splice(at, 0, pick(WORDS), pick(SPACES));
    else if (r < 0.6 && t.length) t.splice(Math.min(at, t.length - 1), 1 + Math.floor(rand() * 3));
    else if (t.length) t[Math.min(at, t.length - 1)] = pick(rand() < 0.7 ? WORDS : PUNCT);
  }
  return t.join('');
}

function mutate(before) {
  const r = rand();
  if (r < 0.08) return before;
  if (r < 0.14) return '';
  if (r < 0.45) return editTokens(before, 1 + Math.floor(rand() * 3));
  if (r < 0.6) return editTokens(before, 4 + Math.floor(rand() * 12));
  if (r < 0.7) {
    const paras = before.split(/\r?\n/);
    if (paras.length > 2) { const [moved] = paras.splice(Math.floor(rand() * paras.length), 1); paras.splice(Math.floor(rand() * (paras.length + 1)), 0, moved); }
    return paras.join(pick(['\n', '\r\n']));
  }
  if (r < 0.8) return joinParas(paragraphs(1 + Math.floor(rand() * 4)));
  if (r < 0.88) return before.replace(/\n/g, '\r\n');
  if (r < 0.94) return before.toUpperCase();
  return before + pick(BREAKS) + sentence();
}

function record(before, after) {
  const segments = diffText(before, after);
  const context = Math.floor(rand() * 5);
  const minLines = 1 + Math.floor(rand() * 6);
  return {
    before,
    after,
    segments,
    counts: diffCounts(segments),
    summary: diffSummary(diffCounts(segments)),
    folded: foldUnchanged(segments),
    context,
    minLines,
    foldedWith: foldUnchanged(segments, context, minLines),
  };
}

function linesText(n, stem) {
  return Array.from({ length: n }, (_, i) => stem + ' ' + i + (i % 7 === 0 ? ' word' : '')).join('\n');
}

const cases = [];
for (let i = 0; i < 360; i++) {
  const before = rand() < 0.06 ? '' : joinParas(paragraphs(1 + Math.floor(rand() * 5)));
  cases.push(record(before, mutate(before)));
}
for (let i = 0; i < 40; i++) {
  const before = linesText(10 + Math.floor(rand() * 50), pick(['line', 'row', 'item']));
  const lines = before.split('\n');
  const changes = 1 + Math.floor(rand() * 3);
  for (let c = 0; c < changes; c++) lines[Math.floor(rand() * lines.length)] = sentence();
  cases.push(record(before, lines.join('\n')));
}

const rebuild = (recipe) => {
  const items = [];
  for (let i = 0; i < recipe.n; i++) {
    if (recipe.drop.includes(i)) continue;
    const swap = recipe.swap.find(([at]) => at === i);
    items.push(swap ? swap[1] : recipe.stem + i + recipe.end);
  }
  return items.join(recipe.sep) + recipe.tail;
};
const recipe = (n, stem, sep, more = {}) => ({ n, stem, end: '', sep, drop: [], swap: [], tail: '', ...more });
const pairs = [
  ['word limit falls back to lines', recipe(10000, 'line ', '\n', { end: ' word' }), recipe(10000, 'line ', '\n', { end: ' word', swap: [[10, 'changed line']], tail: '\nextra' })],
  ['shared ends do not count', recipe(40000, 'w', ' ', { tail: ' tea' }), recipe(40000, 'w', ' ', { tail: ' coffee' })],
  ['unrelated words pass the edit distance', recipe(9000, 'old', ' '), recipe(9000, 'new', ' ')],
  ['edit distance exactly at the cap', recipe(5000, 'w', ' '), recipe(5000, 'w', ' ', { drop: Array.from({ length: 1500 }, (_, i) => i * 3 + 1) })],
  ['edit distance one word over the cap', recipe(5000, 'w', ' '), recipe(5000, 'w', ' ', { drop: Array.from({ length: 1501 }, (_, i) => i * 3 + 1) })],
  ['line diff past the word limit', recipe(25000, 'p ', '\n'), recipe(25000, 'p ', '\n', { swap: [[3, 'q'], [9000, 'r s'], [24999, 't']], drop: [12000, 12001] })],
  ['line diff past both limits', recipe(12000, 'a', '\n'), recipe(12000, 'b', '\n')],
];
const brief = (s) => {
  const text = s.text;
  return { kind: s.kind, length: text.length, text: text.length <= SHORT ? text : null, lines: s.lines };
};
const long = pairs.map(([name, a, b]) => {
  const segments = diffText(rebuild(a), rebuild(b));
  return { name, before: a, after: b, segments: segments.map(brief), counts: diffCounts(segments), folded: foldUnchanged(segments).map(brief) };
});

console.log('wrote', writeFixture('text-diff.json', wellFormed({ source, cases, long })));
