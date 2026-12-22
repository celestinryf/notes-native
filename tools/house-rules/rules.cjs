'use strict';

const EM_DASH = '\u2014';
const CODE_FILE = /\.(rs|c?js|mjs|ts)$/;
const SKIPPED = [/(^|\/)tests\/fixtures\//, /^tools\/house-rules\//];
const LINE_COMMENT = /^\s*(\/\/|\/\*|\*\/)/;
const SUPPRESSIONS = [
  /^\s*#!?\[\s*(allow|expect)\s*\(/,
  /^\s*#\[\s*ignore\b/,
  /^\s*#!?\[\s*cfg_attr\s*\([^\]]*\b(allow|ignore|expect)\b/,
  /eslint-disable/,
  /@ts-(ignore|expect-error|nocheck)/,
];
const ATTRIBUTION = [/co-authored-by:[^\n]*(claude|anthropic)/i, /generated with \[?claude/i];

function lineViolations(file, text) {
  if (SKIPPED.some((pattern) => pattern.test(file))) return [];
  const found = [];
  if (text.includes(EM_DASH)) found.push('em dash');
  if (CODE_FILE.test(file)) {
    if (LINE_COMMENT.test(text)) found.push('code comment');
    if (SUPPRESSIONS.some((pattern) => pattern.test(text))) found.push('suppressed check');
  }
  return found;
}

function headerPath(text) {
  const unquoted = text.startsWith('"') && text.endsWith('"') ? text.slice(1, -1) : text;
  return unquoted.replace(/^b\//, '');
}

function addedLines(diff) {
  const lines = [];
  let file = null;
  let next = 0;
  let inHeader = false;
  for (const raw of diff.split('\n')) {
    if (raw.startsWith('diff --git ')) {
      inHeader = true;
      file = null;
      continue;
    }
    if (inHeader) {
      if (raw.startsWith('+++ ')) file = raw === '+++ /dev/null' ? null : headerPath(raw.slice(4));
      if (!raw.startsWith('@@')) continue;
      inHeader = false;
    }
    const hunk = /^@@ -\d+(?:,\d+)? \+(\d+)(?:,\d+)? @@/.exec(raw);
    if (hunk) {
      next = Number(hunk[1]);
      continue;
    }
    if (file === null) continue;
    if (raw.startsWith('+')) {
      lines.push({ file, line: next, text: raw.slice(1) });
      next += 1;
    } else if (!raw.startsWith('-') && !raw.startsWith('\\')) {
      next += 1;
    }
  }
  return lines;
}

function diffViolations(diff) {
  return addedLines(diff).flatMap(({ file, line, text }) =>
    lineViolations(file, text).map((rule) => ({ where: `${file}:${line}`, rule, text: text.trim() })),
  );
}

function fileViolations(file, content) {
  return content.split('\n').flatMap((text, index) =>
    lineViolations(file, text).map((rule) => ({ where: `${file}:${index + 1}`, rule, text: text.trim() })),
  );
}

function commitViolations(commits) {
  return commits.flatMap(({ sha, message, author = '' }) =>
    ATTRIBUTION.some((pattern) => pattern.test(message)) || /claude|anthropic/i.test(author) ? [{ where: `commit ${sha.slice(0, 12)}`, rule: 'AI attribution', text: message.split('\n')[0] }] : [],
  );
}

module.exports = { addedLines, diffViolations, fileViolations, commitViolations, lineViolations };
