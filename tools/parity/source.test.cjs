'use strict';
const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('fs');
const os = require('os');
const path = require('path');
const { writeFixture, seeded } = require('./source.cjs');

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
