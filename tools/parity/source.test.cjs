'use strict';
const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('fs');
const os = require('os');
const path = require('path');
const { writeFixture, seeded } = require('./source.cjs');

const vmGlobal = (engine) => engine.layout.constructor('return globalThis')();

test('a fixture goes to the output path it is given and leaves the committed fixture alone', () => {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'parity-out-'));
  try {
    const committed = path.join(__dirname, '..', '..', 'crates', 'notes-core', 'tests', 'fixtures', 'parity.json');
    const before = fs.statSync(committed).mtimeMs;
    const out = path.join(dir, 'nested', 'parity.json');
    assert.equal(writeFixture('parity.json', { probe: 1 }, out), out);
    assert.deepEqual(JSON.parse(fs.readFileSync(out, 'utf8')), { probe: 1 });
    assert.equal(fs.statSync(committed).mtimeMs, before);
  } finally {
    fs.rmSync(dir, { recursive: true, force: true });
  }
});

test('without an output path a fixture goes next to the Rust tests', () => {
  const name = 'probe-' + process.pid + '.json';
  const expected = path.join(__dirname, '..', '..', 'crates', 'notes-core', 'tests', 'fixtures', name);
  try {
    assert.equal(writeFixture(name, [1, 2]), expected);
    assert.deepEqual(JSON.parse(fs.readFileSync(expected, 'utf8')), [1, 2]);
  } finally {
    fs.rmSync(expected, { force: true });
  }
});

test('the seeded generator repeats the same sequence for the same seed and stays in [0, 1)', () => {
  const a = seeded(20261214);
  const b = seeded(20261214);
  const draws = Array.from({ length: 1000 }, () => a.rand());
  assert.deepEqual(draws, Array.from({ length: 1000 }, () => b.rand()));
  assert.ok(draws.every((x) => x >= 0 && x < 1));
  assert.notDeepEqual(draws.slice(0, 10), Array.from({ length: 10 }, seeded(20261215).rand));
});

test('the Markdown generator refuses to run when its copy of wikiLinkRule no longer matches notes-app', () => {
  const { WIKI_RULE_COPY, checkWikiRuleCopy, wikiRuleText } = require('./make-markdown-fixtures.cjs');
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'parity-wiki-'));
  try {
    const lines = Array.from({ length: 202 }, (_, i) => 'line ' + (i + 1)).concat(WIKI_RULE_COPY.split('\n'), ['after']);
    fs.mkdirSync(path.join(dir, 'src', 'editor'), { recursive: true });
    fs.writeFileSync(path.join(dir, 'src', 'editor', 'index.ts'), lines.join('\n'));
    assert.equal(wikiRuleText(dir), WIKI_RULE_COPY);
    assert.doesNotThrow(() => checkWikiRuleCopy(wikiRuleText(dir)));
    assert.throws(() => checkWikiRuleCopy(WIKI_RULE_COPY.replace('0x28', '0x29')), /no longer matches/);
    fs.writeFileSync(path.join(dir, 'src', 'editor', 'index.ts'), ['moved'].concat(lines).join('\n'));
    assert.throws(() => checkWikiRuleCopy(wikiRuleText(dir)), /no longer matches/);
  } finally {
    fs.rmSync(dir, { recursive: true, force: true });
  }
});

test('the palette generator repeats for a seed, covers every query shape and only counts unlocked bodies', () => {
  const { paletteCases, bodyMatch } = require('./make-palette-fixtures.cjs');
  const calls = [];
  const palette = {
    queryOf: (q) => q.replace(/^\s*>\s*/, '').trim(),
    rank: (query, commands, notes) => {
      calls.push({ query, notes });
      const q = query.replace(/^\s*>\s*/, '').trim();
      return [...commands, ...(notes || []).filter((n) => q && n.matches(q))];
    },
  };
  const cases = paletteCases(palette, 7, 300);
  assert.deepEqual(cases, paletteCases(palette, 7, 300));
  assert.notDeepEqual(cases, paletteCases(palette, 8, 300));
  assert.equal(cases.length, 300);
  for (const c of cases) {
    assert.deepEqual(Object.keys(c), ['query', 'queryOf', 'commands', 'notes', 'ranked']);
    assert.equal(c.queryOf, palette.queryOf(c.query));
    assert.ok(c.commands.every((x) => typeof x.title === 'string' && typeof x.keywords === 'string'));
    assert.ok(c.notes === null || c.notes.every((n) => !('matches' in n)), 'the fixture keeps no functions');
  }
  assert.ok(cases.some((c) => /^\s*>/.test(c.query)));
  assert.ok(cases.some((c) => c.queryOf === '' && !/^\s*>/.test(c.query)));
  assert.ok(cases.some((c) => c.notes === null));
  assert.ok(cases.some((c) => c.notes && c.notes.some((n) => n.locked)));
  assert.equal(bodyMatch({ locked: true, body: 'the plan' }, 'plan'), false);
  assert.equal(bodyMatch({ locked: false, body: 'The PLAN' }, 'plan'), true);
  assert.equal(calls.length, 900, "rank runs once per case");
});

test('the math generator walks a note the way notes-app does, skipping code spans and escaped dollars', () => {
  const { sampleFormulas, noteBodies } = require('./make-math-fixtures.cjs');
  const mathAt = (src, pos) => {
    const end = src.indexOf('$', pos + 1);
    return end > pos + 1 ? { end: end + 1, latex: src.slice(pos + 1, end), display: false } : null;
  };
  const { found, kept } = sampleFormulas('Use $a  b$ here, not `$c$` or \\$d, then $e$.', mathAt);
  assert.deepEqual(found, [['a  b', false], ['e', false]]);
  assert.equal(kept, 'Use a b here, not `$c$` or $d, then e.');
  assert.deepEqual(sampleFormulas('no math here', mathAt), { found: [], kept: 'no math here' });
  const shots = "n('n-a', 'A', String.raw`$x$`, {}),\n  n('n-b', 'B', 'plain', {}),\n  file('x.tex', String.raw`$y$`)";
  assert.deepEqual(noteBodies(shots), ['$x$']);
});

test('the math tree names every kind of KaTeX node it can meet', () => {
  const { loadEngine } = require('./make-math-fixtures.cjs');
  const katexFile = path.join(__dirname, '..', '..', 'crates', 'notes-core', 'assets', 'katex', 'katex.min.js');
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'parity-math-'));
  try {
    const grab = path.join(dir, 'grab.js');
    fs.writeFileSync(grab, 'globalThis.domTree = katex.__domTree;');
    const engine = loadEngine([katexFile, grab]);
    const { kindOf } = engine;
    const tree = vmGlobal(engine).domTree;
    assert.equal(kindOf(new tree.Span([], [])), 'span');
    assert.equal(kindOf(new tree.SymbolNode('x')), 'symbol');
    assert.equal(kindOf(new tree.SvgNode([])), 'svg');
    assert.equal(kindOf(new tree.PathNode('sqrtMain')), 'path');
    assert.equal(kindOf(new tree.LineNode({})), 'line');
    assert.equal(kindOf({ href: 'https://example.com', classes: [], attributes: {}, children: [], style: {} }), 'anchor');
    assert.equal(kindOf({ src: 'a.png', alt: 'a', classes: [], style: {} }), 'img');
    assert.equal(kindOf({ classes: [], children: [], height: 0 }), 'fragment');
  } finally {
    fs.rmSync(dir, { recursive: true, force: true });
  }
});

test('the math generator lists every class and style key its trees use, once each and sorted', () => {
  const { inventory } = require('./make-math-fixtures.cjs');
  const listed = inventory([
    { nodes: [{ classes: ['mord', ''], style: { height: '1em' } }, { classes: ['katex', 'mord'], style: {} }] },
    { threw: 'boom' },
    { nodes: [{ style: { top: '0' } }] },
  ]);
  assert.deepEqual(listed, { classes: ['katex', 'mord'], styles: ['height', 'top'] });
  assert.deepEqual(inventory([]), { classes: [], styles: [] });
});
