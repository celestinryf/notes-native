'use strict';
const fs = require('fs');
const os = require('os');
const path = require('path');
const { stripTypeScriptTypes } = require('module');
const { notesAppSource, seeded, wellFormed, writeFixture } = require('./source.cjs');

const notesApp = process.argv[2] || path.join(os.homedir(), 'notes-app');
const { commit: source, shared } = notesAppSource(notesApp, ['src']);
const H = shared('helpers.mts');
const { rand, pick } = seeded(20261228);

function between(file, from, to) {
  const text = fs.readFileSync(path.join(notesApp, 'src', file), 'utf8');
  const start = text.indexOf(from);
  const end = text.indexOf(to, start);
  if (start < 0 || end < 0) throw new Error(file + ' no longer holds ' + JSON.stringify(from) + ' before ' + JSON.stringify(to));
  return text.slice(start, end);
}

const code = between('main.mts', 'const safeAttachmentName', "handle('attachments:pick'");
const labelLine = between('renderer/attachments.ts', 'for (const it of ok) insertLinkIntoNote(', '\n');
const label = new Function('it', 'return ' + labelLine.slice(labelLine.indexOf('(', labelLine.indexOf('insertLinkIntoNote')) + 1, labelLine.indexOf(', it.href')));
const openedName = between('main.mts', "const raw = String(href || '').replace(/^attachment", 'if (!name) return');

const NAMES = [
  'report.pdf', 'Report.PDF', 'archive.tar.gz', 'Makefile', '.gitignore', '.env.local', '...', '..a', 'a..', 'trailing dot.', 'CON.txt', 'con', 'aux.tar.gz', 'COM1', 'lpt9.log',
  'party 🎉.pdf', '🎉', 'été à Paris.pdf', 'e\u0301te\u0301.pdf', '日本語.pdf', 'a(b.pdf', 'a)b.pdf', '(2) scan (final).pdf', '100% done.pdf', 'a%20b.pdf', '%2e%2e.pdf', 'C# notes.pdf',
  'what?.pdf', 'a:b.pdf', 'a<b>.pdf', 'a|b.pdf', 'a*b*.pdf', 'say "hi".pdf', "it's.pdf", 'my_file_name.pdf', '_draft_.pdf', '[draft] plan.pdf', '$5 and $6.pdf', '$x$.pdf', 'R&amp;D.pdf',
  'a  b.pdf', ' lead.pdf', 'tail .pdf', '   .pdf', '~~old~~.pdf', '`code`.pdf', 'a\\b.pdf', 'www.example.com.pdf', '!bang.pdf', '1. first.pdf', '# title.pdf', 'x'.repeat(120) + '.pdf', '😀'.repeat(90) + '.pdf',
  'a.pdf ', 'a.b c', 'a.b:c', '==marked==.pdf', '~!@#$^&()_+-=;,.pdf', '\u200bzero.pdf', 'tab\tname.pdf',
];
const PIECES = ['a', 'B', 'scan', ' ', '  ', '.', '..', '_', '(', ')', '[', ']', '%', '%20', '#', '&', '$', '~', '`', '🎉', 'é', 'con', 'nul', '-', '+', '=', "'", '!', ';', ',', '@', '{', '}', '^', '.pdf', '.TXT', '.md'];
while (NAMES.length < 600) {
  const name = Array.from({ length: 1 + Math.floor(rand() * 7) }, () => pick(PIECES)).join('');
  if (name !== '.' && name !== '..') NAMES.push(name);
}

const attachDir = path.join(path.sep, 'attachments');
const make = (onDisk) => new Function('fs', 'path', 'H', 'ATTACH_DIR', stripTypeScriptTypes(code) + '\nreturn { addAttachment, safeAttachmentName };')(onDisk, path, H, attachDir);
const attached = NAMES.map((file) => {
  const taken = [];
  const onDisk = { mkdirSync() {}, existsSync: (p) => taken.includes(path.basename(p)), copyFileSync(_from, to) { taken.push(path.basename(to)); }, statSync: () => ({ size: 0 }) };
  const { addAttachment, safeAttachmentName } = make(onDisk);
  const copies = [1, 2, 3].map(() => {
    const it = addAttachment(path.join(path.sep, 'from', file));
    return { name: it.name, href: it.href, label: label(it), opens: safeAttachmentName(it.name) !== null };
  });
  return { file, copies };
});

const HREFS = [
  'attachment://../notes.json', 'attachment://..%2Fnotes.json', 'attachment://%2e%2e/notes.json', 'attachment://%2E%2E%2Fnotes.json', 'attachment://..', 'attachment://%2e%2e', 'attachment://.', 'attachment://...',
  'attachment:///etc/passwd', 'attachment://%2Fetc%2Fpasswd', 'attachment://C:/Windows/win.ini', 'attachment://C%3A%5CWindows%5Cwin.ini', 'attachment://..%5Cnotes.json', 'attachment://a%5Cb.pdf',
  'attachment://CON.txt', 'attachment://nul', 'attachment://report.pdf', 'ATTACHMENT://report.pdf', 'attachment://a%20b.pdf', 'attachment://a b.pdf', 'attachment://party%20%F0%9F%8E%89.pdf', 'attachment://%',
  'attachment://%ff', 'attachment://', 'attachment:report.pdf', 'attachment://sub/report.pdf', 'attachment://report.pdf/', 'attachment://x.pdf.', 'attachment://x.pdf%20', 'attachment://x.pdf:evil', 'attachment://a%00.pdf',
  'attachment://.gitignore', 'attachment://attachment://x.pdf',
];
const { safeAttachmentName } = make(fs);
const nameOf = new Function('href', 'safeAttachmentName', stripTypeScriptTypes(openedName) + '\nreturn name;');
const opened = HREFS.map((href) => ({ href, name: nameOf(href, safeAttachmentName) }));
const out = writeFixture('attachments.json', wellFormed({ source, attached, opened }), process.argv[3]);
console.log('wrote the names and links notes-app ' + source + ' makes for ' + NAMES.length + ' files to ' + out);
