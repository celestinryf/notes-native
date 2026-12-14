'use strict';
const fs = require('fs');
const path = require('path');

const notesApp = process.argv[2] || path.join(require('os').homedir(), 'notes-app');
const out = process.argv[3] || path.join(__dirname, '..', '..', 'crates', 'notes-core', 'tests', 'fixtures', 'parity.json');
const H = require(path.join(notesApp, 'src', 'shared', 'helpers.mts'));
const M = require(path.join(notesApp, 'src', 'shared', 'math.mts'));
const FM = require(path.join(notesApp, 'src', 'shared', 'front-matter.mts'));

const TOKENS = [
  'a', 'b', 'Z', 'word', '5', '10', ' ', '  ', '\t', '\n', '\n\n', '\r\n', '\r', '$', '$$', '\\', '\\$', '`', '```', '~~~', '~~',
  '*', '**', '_', '__', '#', '# ', '## ', '- ', '* ', '1. ', '[ ] ', '[x] ', '> ', '|', '[', ']', '(', ')', '[[', ']]', '![', '](',
  '<', '>', '<b>', '&amp;', '&lt;', '---', '---\n', 'tags: [x, Y]\n', 'tag: z\n', '  - q\n', ':', '#tag', '#a/b-', ' #9', 'note://0123abcd-ef',
  'https://x.y/p?q#h', 'http://localhost:3000', '127.0.0.1', '[::1]', 'mailto:a@b', 'é', 'İ', 'Σ', '😀', '\u2028', '\ufeff', '\u00a0', '\u0085',
  'Ctrl', '+', 'Alt', 'Shift', 'Cmd', 'F9', 'Tags: #a #b', '[InternetShortcut]', 'URL=', 'C:\\', '/', '%20', '%E0', 'GH001', '[rejected]',
  'Authentication failed', 'push failed', '.md', 'con', '.', '!', '?', ',', 'Introduction', 'x^2', '\\frac{1}{2}', '"', "'",
];

let seed = 20261214;
const rand = () => { seed = (seed * 1103515245 + 12345) % 2147483648; return seed / 2147483648; };
const pick = (list) => list[Math.floor(rand() * list.length)];
const COUNT = 700;
const inputs = [];
for (let i = 0; i < COUNT; i++) {
  const n = 1 + Math.floor(rand() * 24);
  inputs.push(Array.from({ length: n }, () => pick(TOKENS)).join(''));
}

const wellFormed = (v) => JSON.parse(JSON.stringify(v, (_, x) => (typeof x === 'string' ? x.toWellFormed() : x)));
const accel = (r) => (r.ok ? { ok: r.value } : { err: r.reason });

function outputs(s) {
  const dollar = s.indexOf('$');
  const book = H.splitAtHeadings(s, 'F');
  const git = H.gitErrorText(s);
  return {
    mathAt: dollar === -1 ? null : M.mathAt(s, dollar),
    mathAsTextKeep: M.mathAsText(s, true),
    mathAsTextDrop: M.mathAsText(s, false),
    hasMath: M.hasMath(s),
    mathOpeners: M.mathOpeners(s),
    escapeMathOpeners: M.escapeMathOpeners(s),
    inlineLatexForSaving: M.inlineLatexForSaving(s),
    displayLatexForSaving: M.displayLatexForSaving(s),
    blockLatexForSaving: M.blockLatexForSaving(s),
    formulaErrorText: M.formulaErrorText(s),
    splitFrontMatter: H.splitFrontMatter(s),
    noteTags: FM.noteTags(s),
    frontMatterTags: FM.frontMatterTags(s),
    inlineTags: FM.inlineTags(s),
    setNoteTagsSome: FM.setNoteTags(s, ['a', 'B c', 'true']),
    setNoteTagsNone: FM.setNoteTags(s, []),
    firstLine: H.firstLine(s),
    deriveTitle: H.deriveTitle({ title: '', body: s }),
    snippetUntitled: H.snippet({ title: '', body: s }),
    snippetTitled: H.snippet({ title: 'T', body: s }, 40),
    plainTex: H.plainTextFromMarkdown(s),
    plainSkip: H.plainTextFromMarkdown(s, 'skip'),
    parseTags: H.parseTags(s),
    toggleTask0: H.toggleTaskAt(s, 0),
    toggleTask1: H.toggleTaskAt(s, 1),
    countWords: H.countWords(s),
    countLines: H.countLines(s),
    tokenize: H.tokenize(s),
    matchesQuery: H.matchesQuery({ title: 't', body: s, tags: ['x'] }, 'a b'),
    matchExcerpt: H.matchExcerpt({ title: '', body: s, tags: ['ab'] }, 'a'),
    matchExcerptWord: H.matchExcerpt({ title: 'T', body: s, tags: [] }, 'word z'),
    speechChunks: H.speechChunks(s, 30),
    noteToMarkdown: H.noteToMarkdown({ title: '', body: s, tags: ['k'] }),
    markdownToNote: H.markdownToNote('n.md', s),
    mailto: H.mailtoFor({ title: '', body: s }, 200),
    noteLinkIds: H.noteLinkIds(s),
    wikiLinkTarget: H.wikiLinkTarget(s),
    wikiLinkName: H.wikiLinkName(s),
    wikiLinkLabel: H.wikiLinkLabel(s),
    vaultLinks: H.vaultLinks(s),
    safeFilename: H.safeFilename(s),
    webLinkTarget: H.webLinkTarget(s),
    webAddressFrom: H.webAddressFrom(s),
    localPageAddress: H.localPageAddress(s),
    webLinkName: H.webLinkName(s),
    isOpenableLink: H.isOpenableLink(s),
    headingTitle: H.headingTitle(s),
    book: { name: book.name, level: book.level, pages: book.pages },
    fuzzyFixed: H.fuzzyScore('ab', s),
    fuzzySelf: H.fuzzyScore(Array.from(s).slice(0, 3).join(''), s),
    truncate10: H.truncate(s, 10),
    acceleratorWin: accel(H.parseAccelerator(s, false)),
    acceleratorMac: accel(H.parseAccelerator(s, true)),
    displayWin: H.displayAccelerator(s, false),
    displayMac: H.displayAccelerator(s, true),
    gitError: git && git.text,
    isRecycleBinPath: H.isRecycleBinPath(s),
    extOf: H.extOf(s),
    fileNameOf: H.fileNameOf(s),
    imageBaseFor: H.imageBaseFor({ filePath: s }),
    stemOf: H.stemOf(s),
    linkLeaf: H.linkLeaf(s),
    isLoopbackHost: H.isLoopbackHost(s),
  };
}

const source = require('child_process').execFileSync('git', ['-C', notesApp, 'rev-parse', 'HEAD'], { encoding: 'utf8' }).trim();
const dirty = require('child_process').execFileSync('git', ['-C', notesApp, 'status', '--porcelain', 'src/shared'], { encoding: 'utf8' }).trim() !== '';
if (dirty) throw new Error('notes-app has uncommitted changes in src/shared; generate from a committed state');
const MULTILINE = ['plainTex', 'plainSkip', 'snippetUntitled', 'snippetTitled', 'matchExcerpt', 'matchExcerptWord'];
const SEPARATOR = /[\u2028\u2029]/;
const separatorFree = (input) => {
  const replaced = input.replace(new RegExp(SEPARATOR, 'g'), 'x');
  const all = outputs(replaced);
  return { input: replaced, out: Object.fromEntries(MULTILINE.map((name) => [name, all[name]])) };
};
const cases = inputs.map((input) => wellFormed(SEPARATOR.test(input) ? { input, out: outputs(input), separatorFree: separatorFree(input) } : { input, out: outputs(input) }));
fs.mkdirSync(path.dirname(out), { recursive: true });
const EMPHASIS_TOKENS = ['_', '__', '*', '**', '~~', 'a', 'b', 'c', ' ', '(', ')', '\\_', '\\*', '`', '.', '\n', '#', '# ', '- ', '🎉', 'é'];
const FOCUSED_COUNT = 2000;
const focused = Array.from({ length: FOCUSED_COUNT }, () => {
  const input = Array.from({ length: 2 + Math.floor(rand() * 14) }, () => pick(EMPHASIS_TOKENS)).join('');
  return wellFormed({ input, out: { headingTitle: H.headingTitle(input), plainTex: H.plainTextFromMarkdown(input), firstLine: H.firstLine(input) } });
});
const MARKS = ['_', '__', '*', '**', '~~'];
const FILLS = ['🎉', '🎉🎉', '🎉a', 'é', 'a', 'ab', ' ', 'a b'];
const BEFORE = ['', 'a', ' ', '('];
const BETWEEN = ['', ' x ', 'x', '\n'];
for (const mark of MARKS) {
  for (const fill of FILLS) {
    for (const before of BEFORE) {
      for (const between of BETWEEN) {
        for (const after of ['', mark + 'y' + mark, mark, 'y' + mark]) {
          const input = before + mark + fill + mark + between + after;
          focused.push(wellFormed({ input, out: { headingTitle: H.headingTitle(input), plainTex: H.plainTextFromMarkdown(input), firstLine: H.firstLine(input) } }));
        }
      }
    }
  }
}
fs.writeFileSync(out, JSON.stringify({ source, seed: 20261214, count: COUNT, cases, focused }));
console.log('wrote ' + cases.length + ' cases from notes-app ' + source + ' to ' + out);
