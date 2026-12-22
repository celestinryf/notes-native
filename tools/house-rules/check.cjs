'use strict';

const { execFileSync } = require('child_process');
const fs = require('fs');
const path = require('path');
const { diffViolations, fileViolations, commitViolations } = require('./rules.cjs');

function git(args, cwd) {
  return execFileSync('git', args, { cwd, encoding: 'utf8', maxBuffer: 256 * 1024 * 1024 });
}

function resolveBase(cwd, requested) {
  const base = requested || 'origin/main';
  try {
    return git(['merge-base', base, 'HEAD'], cwd).trim();
  } catch {
    return null;
  }
}

function commitsSince(cwd, base) {
  const log = git(['log', '--format=%H%x00%an <%ae>%x00%B%x01', `${base}..HEAD`], cwd);
  return log
    .split('\x01')
    .map((entry) => entry.replace(/^\n/, ''))
    .filter((entry) => entry.includes('\x00'))
    .map((entry) => {
      const [sha, author, message] = entry.split('\x00');
      return { sha, author, message };
    });
}

function check(cwd, requested) {
  const base = resolveBase(cwd, requested);
  if (base === null) {
    return { base: null, violations: [] };
  }
  const diff = git(['-c', 'core.quotePath=false', 'diff', '--unified=0', '--no-color', '--no-ext-diff', base], cwd);
  const untracked = git(['ls-files', '--others', '--exclude-standard', '-z'], cwd).split('\0').filter(Boolean);
  const violations = [
    ...diffViolations(diff),
    ...untracked.flatMap((file) => fileViolations(file, fs.readFileSync(path.join(cwd, file), 'utf8'))),
    ...commitViolations(commitsSince(cwd, base)),
  ];
  return { base, violations };
}

function main() {
  const cwd = process.cwd();
  const requested = process.env.HOUSE_RULES_BASE;
  if (requested && /^0+$/.test(requested)) {
    console.log('house-rules: this push has no earlier commit to compare with');
    return;
  }
  const { base, violations } = check(cwd, requested);
  if (base === null) {
    console.error(`house-rules: no common base with ${requested || 'origin/main'}, so there is nothing to compare`);
    process.exitCode = requested ? 1 : 0;
    return;
  }
  for (const v of violations) console.error(`${v.where}: ${v.rule}: ${v.text}`);
  if (violations.length > 0) {
    console.error(`house-rules: ${violations.length} problem(s) against ${base.slice(0, 12)}. Fix the cause; never suppress a check.`);
    process.exitCode = 1;
    return;
  }
  console.log(`house-rules: clean against ${base.slice(0, 12)}`);
}

if (require.main === module) main();

module.exports = { check };
