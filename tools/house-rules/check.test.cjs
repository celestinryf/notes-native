'use strict';
const test = require('node:test');
const assert = require('node:assert/strict');
const { execFileSync } = require('child_process');
const fs = require('fs');
const os = require('os');
const path = require('path');
const { addedLines, diffViolations, fileViolations, commitViolations, lineViolations } = require('./rules.cjs');
const { check } = require('./check.cjs');

const DASH = '\u2014';

function diffOf(file, lines, start = 1) {
  return [`diff --git a/${file} b/${file}`, `--- a/${file}`, `+++ b/${file}`, `@@ -0,0 +${start},${lines.length} @@`, ...lines.map((l) => `+${l}`)].join('\n');
}

test('clean Rust and JavaScript lines pass', () => {
  assert.deepEqual(lineViolations('crates/a/src/lib.rs', 'let url = "https://example.com";'), []);
  assert.deepEqual(lineViolations('tools/x.cjs', "const a = 1; // not at line start is left alone"), []);
  assert.deepEqual(lineViolations('README.md', '# Title'), []);
});

test('an em dash fails in any file', () => {
  assert.deepEqual(lineViolations('notes.md', `one ${DASH} two`), ['em dash']);
  assert.deepEqual(lineViolations('crates/a/src/lib.rs', `let s = "a ${DASH} b";`), ['em dash']);
});

test('line comments fail in code files only', () => {
  for (const text of ['// note', '    /// doc', '//! crate doc', '/* block', ' */']) {
    assert.deepEqual(lineViolations('crates/a/src/lib.rs', text), ['code comment'], text);
  }
  assert.deepEqual(lineViolations('tools/x.mjs', '  // note'), ['code comment']);
  assert.deepEqual(lineViolations('.github/workflows/check.yml', '# yaml comment'), []);
});

test('suppressed checks fail', () => {
  for (const text of ['#[allow(dead_code)]', '#![allow(clippy::all)]', '#[expect(unused)]', '#[ignore]', '#[cfg_attr(windows, ignore)]']) {
    assert.deepEqual(lineViolations('crates/a/src/lib.rs', text), ['suppressed check'], text);
  }
  assert.deepEqual(lineViolations('tools/x.cjs', 'x(); /* eslint-disable-line */'), ['suppressed check']);
  assert.deepEqual(lineViolations('src/x.ts', 'y(); /* @ts-ignore */'), ['suppressed check']);
});

test('generated fixtures and the files of this tool are skipped', () => {
  assert.deepEqual(lineViolations('crates/notes-core/tests/fixtures/parity.json', `"a ${DASH} b"`), []);
  assert.deepEqual(lineViolations('tools/house-rules/rules.cjs', '  /eslint-disable/,'), []);
});

test('an attribute named inside a string is not a suppression', () => {
  assert.deepEqual(lineViolations('crates/a/src/gen.rs', 'out.push_str("#[allow(x)]");'), []);
});

test('added lines carry their new line numbers and skip removed ones', () => {
  const diff = [
    'diff --git a/a.rs b/a.rs',
    '--- a/a.rs',
    '+++ b/a.rs',
    '@@ -3,2 +3,3 @@',
    '-old',
    '+new one',
    ' kept',
    '+new two',
    'diff --git a/gone.rs b/gone.rs',
    '--- a/gone.rs',
    '+++ /dev/null',
    '@@ -1 +0,0 @@',
    '-// removed comment',
  ].join('\n');
  assert.deepEqual(addedLines(diff), [
    { file: 'a.rs', line: 3, text: 'new one' },
    { file: 'a.rs', line: 5, text: 'new two' },
  ]);
});

test('an added line that starts with ++ is not read as a file header', () => {
  const diff = diffOf('a.rs', ['++ y', '// hidden']);
  assert.deepEqual(addedLines(diff), [
    { file: 'a.rs', line: 1, text: '++ y' },
    { file: 'a.rs', line: 2, text: '// hidden' },
  ]);
  assert.equal(diffViolations(diff).length, 1);
});

test('a quoted path from git keeps its code rules', () => {
  const diff = ['diff --git "a/caf\u00e9.rs" "b/caf\u00e9.rs"', '--- "a/caf\u00e9.rs"', '+++ "b/caf\u00e9.rs"', '@@ -0,0 +1 @@', '+// note'].join('\n');
  assert.deepEqual(diffViolations(diff), [{ where: 'caf\u00e9.rs:1', rule: 'code comment', text: '// note' }]);
});

test('diff violations point at file and line', () => {
  const found = diffViolations(diffOf('crates/a/src/lib.rs', ['fn a() {}', '// why'], 10));
  assert.deepEqual(found, [{ where: 'crates/a/src/lib.rs:11', rule: 'code comment', text: '// why' }]);
});

test('whole-file scan covers new untracked files', () => {
  assert.deepEqual(fileViolations('tools/new.cjs', `ok();\n// hi\nx ${DASH} y`), [
    { where: 'tools/new.cjs:2', rule: 'code comment', text: '// hi' },
    { where: 'tools/new.cjs:3', rule: 'em dash', text: `x ${DASH} y` },
  ]);
});

test('commit attribution fails and plain commits pass', () => {
  const sha = 'a'.repeat(40);
  assert.deepEqual(commitViolations([{ sha, message: 'fix(core): keep undo\n' }]), []);
  assert.equal(commitViolations([{ sha, message: 'feat: x\n\nCo-Authored-By: Claude <noreply@anthropic.com>' }]).length, 1);
  assert.equal(commitViolations([{ sha, message: 'feat: x\n\nGenerated with [Claude Code](https://claude.com)' }]).length, 1);
  assert.deepEqual(commitViolations([{ sha, message: 'feat: x\n\nCo-Authored-By: Pat <pat@example.com>' }]), []);
  assert.equal(commitViolations([{ sha, author: 'Claude <noreply@anthropic.com>', message: 'feat: x\n' }]).length, 1);
  assert.deepEqual(commitViolations([{ sha, author: 'Pat <pat@example.com>', message: 'feat: x\n' }]), []);
});

function repo() {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'house-rules-'));
  const run = (...args) => execFileSync('git', args, { cwd: dir, encoding: 'utf8', env: { ...process.env, GIT_CONFIG_GLOBAL: os.devNull, GIT_CONFIG_NOSYSTEM: '1' } });
  run('init', '-q', '-b', 'main');
  run('config', 'user.email', 'test@example.com');
  run('config', 'user.name', 'Test');
  run('config', 'commit.gpgsign', 'false');
  fs.writeFileSync(path.join(dir, 'lib.rs'), 'fn a() {}\n');
  fs.writeFileSync(path.join(dir, 'caf\u00e9.rs'), 'fn b() {}\n');
  run('add', '.');
  run('commit', '-q', '-m', 'chore: start');
  return { dir, run };
}

test('a real repo: committed, uncommitted and untracked changes are all checked', () => {
  const { dir, run } = repo();
  try {
    const base = run('rev-parse', 'HEAD').trim();
    assert.deepEqual(check(dir, base).violations, []);
    fs.writeFileSync(path.join(dir, 'lib.rs'), 'fn a() {}\n// committed\n');
    run('commit', '-qam', 'feat: x\n\nCo-Authored-By: Claude <noreply@anthropic.com>');
    fs.appendFileSync(path.join(dir, 'lib.rs'), '#[allow(dead_code)]\n');
    fs.appendFileSync(path.join(dir, 'caf\u00e9.rs'), '// accented path\n');
    fs.writeFileSync(path.join(dir, 'new.cjs'), '// untracked\n');
    const rules = check(dir, base).violations.map((v) => `${v.where} ${v.rule}`).sort();
    assert.equal(rules.length, 5);
    assert.ok(rules.includes('caf\u00e9.rs:2 code comment'));
    assert.ok(rules.includes('lib.rs:2 code comment'));
    assert.ok(rules.includes('lib.rs:3 suppressed check'));
    assert.ok(rules.includes('new.cjs:1 code comment'));
    assert.ok(rules.some((r) => r.startsWith('commit ') && r.endsWith('AI attribution')));
  } finally {
    fs.rmSync(dir, { recursive: true, force: true });
  }
});

test('an unknown base reports no base instead of passing silently', () => {
  const { dir } = repo();
  try {
    assert.deepEqual(check(dir, 'no-such-ref'), { base: null, violations: [] });
  } finally {
    fs.rmSync(dir, { recursive: true, force: true });
  }
});
