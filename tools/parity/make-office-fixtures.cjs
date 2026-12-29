'use strict';
const fs = require('fs');
const os = require('os');
const path = require('path');
const { createRequire } = require('module');
const { notesAppSource, seeded, writeFixture } = require('./source.cjs');
const { xlsFile } = require('./xls-file.cjs');

const [notesApp, markitdown, outPath] = process.argv.slice(2);
if (!markitdown) throw new Error('usage: node make-office-fixtures.cjs <notes-app> <markitdown program> [out]');
process.env.NOTES_APP_MARKITDOWN_BIN = path.resolve(markitdown);
const { commit: source, load } = notesAppSource(notesApp, ['src']);
const F = load('files.mts');
if (!load('markitdown.mts').available()) throw new Error('MarkItDown does not run from ' + markitdown);
const fromNotesApp = createRequire(path.join(path.resolve(notesApp), 'package.json'));
const mammoth = fromNotesApp('mammoth');
const JSZip = createRequire(fromNotesApp.resolve('mammoth'))('jszip');

const { rand, pick } = seeded(20261228);
const WORD_CASES = 160;
const SHEET_CASES = 24;
const AT_ONCE = 4;
const chance = (p) => rand() < p;
const upTo = (n) => Math.floor(rand() * (n + 1));
const many = (n, make) => Array.from({ length: n }, make).join('');

const W = 'http://schemas.openxmlformats.org/wordprocessingml/2006/main';
const W_STRICT = 'http://purl.oclc.org/ooxml/wordprocessingml/main';
const W14 = 'http://schemas.microsoft.com/office/word/2010/wordml';
const R = 'http://schemas.openxmlformats.org/officeDocument/2006/relationships';
const V = 'urn:schemas-microsoft-com:vml';
const MC = 'http://schemas.openxmlformats.org/markup-compatibility/2006';
const PACKAGE = 'http://schemas.openxmlformats.org/package/2006/relationships';

const WORDS = ['alpha', 'Beta', 'caf\u00e9', '\u6f22\u5b57', '\ud83d\ude00', 'a &amp; b', '&lt;tag&gt;', '&#233;t&#xE9;', '  spaced  ', 'line\r\nbreak', 'lone\rreturn', 'next\u0085line', 'sep\u2028line', '&#13;', 'tab\tinside', '&quot;q&quot;', "it's", '', ' ', '1,200.50'];
const SYMBOLS = ['F061', 'F057', 'f070', '0061', 'F04A', '56', 'F0B7', 'F0B3', 'F0E0', 'F0FC', '0020', 'F0FF', '1F'];

function maker(w, usesNotes) {
  const e = (name, attrs, ...inside) => `<${w}${name}${attrs ? ' ' + attrs : ''}${inside.length ? '>' + inside.join('') + `</${w}${name}>` : '/>'}`;
  const at = w === '' ? 'x:' : w;
  const val = (v) => `${at}val="${v}"`;
  const words = () => many(1 + upTo(2), () => pick(WORDS));
  const t = () => e('t', chance(0.5) ? 'xml:space="preserve"' : '', words());
  const inline = [
    t, t, t, t,
    () => e('tab'),
    () => e('br', chance(0.3) ? `${at}type="page"` : ''),
    () => e('cr'),
    () => e('noBreakHyphen'),
    () => e('softHyphen'),
    () => e('sym', `${at}font="${pick(['Symbol', 'SYMBOL', 'Wingdings', 'Wingdings 2', 'Wingdings 3', 'Webdings', 'Arial'])}" ${at}char="${pick(SYMBOLS)}"`),
    () => e('delText', '', 'gone'),
    () => e('fldChar', `${at}fldCharType="${pick(['begin', 'separate', 'end'])}"`),
    () => e('instrText', '', ' HYPERLINK "http://x.test" '),
    () => e('lastRenderedPageBreak'),
    () => (usesNotes ? e(pick(['footnoteReference', 'endnoteReference']), `${at}id="${1 + upTo(3)}"`) : ''),
    () => e('drawing', '', '<unknown><p>drawn</p></unknown>'),
  ];
  const run = () => e('r', '', chance(0.3) ? e('rPr', '', e('b'), e('rStyle', val('Strong'))) : '', many(1 + upTo(2), () => pick(inline)()));
  const textBox = (depth) => e('pict', '', `<v:shape><v:textbox>${e('txbxContent', '', blocks(depth + 2, 1 + upTo(1)))}</v:textbox></v:shape>`);
  const holders = [
    (d) => e('hyperlink', chance(0.5) ? `${at}anchor="here"` : '', runs(d + 1)),
    (d) => e('ins', `${at}id="1"`, runs(d + 1)),
    () => e('del', `${at}id="1"`, e('r', '', e('delText', '', 'deleted'), e('t', '', 'deleted too'))),
    (d) => e('moveFrom', '', runs(d + 1)),
    (d) => e('moveTo', '', runs(d + 1)),
    (d) => e('smartTag', '', runs(d + 1)),
    (d) => e('customXml', '', runs(d + 1)),
    (d) => e('sdt', '', chance(0.5) ? e('sdtPr', '', e('alias', val('x'))) : '', e('sdtContent', '', runs(d + 1))),
    (d) => e('sdt', '', e('sdtPr', '', `<w14:checkbox><w14:checked w14:val="${upTo(1)}"/></w14:checkbox>`), e('sdtContent', '', runs(d + 1))),
    () => e('bookmarkStart', `${at}id="0" ${at}name="${pick(['_GoBack', 'spot'])}"`) + e('bookmarkEnd', `${at}id="0"`),
    () => e('proofErr', `${at}type="spellStart"`),
    (d) => (d < 4 ? e('r', '', textBox(d)) : ''),
    (d) => (d < 4 ? e('r', '', `<mc:AlternateContent><mc:Choice Requires="wps">${t()}</mc:Choice>${chance(0.8) ? `<mc:Fallback>${textBox(d)}${t()}</mc:Fallback>` : ''}</mc:AlternateContent>`) : ''),
    () => '<!-- a comment -->',
    () => 'loose text',
  ];
  const runs = (depth) => many(1 + upTo(2), () => (depth < 5 && chance(0.35) ? pick(holders)(depth) : run()));
  const paragraph = (depth) => {
    const props = [];
    if (chance(0.3)) props.push(e('pStyle', val('Heading1')));
    if (chance(0.15)) props.push(e('numPr', '', e('ilvl', val(0)), e('numId', val(1))));
    if (chance(0.15)) props.push(e('rPr', '', chance(0.6) ? e('del', `${at}id="2"`) : e('ins', `${at}id="2"`)));
    return e('p', '', props.length || chance(0.2) ? e('pPr', '', ...props) : '', chance(0.12) ? '' : runs(depth));
  };
  const cell = (depth) => {
    const props = [];
    if (chance(0.25)) props.push(e('gridSpan', val(pick([1, 2, 3, '', 'x']))));
    if (chance(0.35)) props.push(e('vMerge', chance(0.4) ? val('restart') : chance(0.5) ? val('continue') : ''));
    return e('tc', '', props.length ? e('tcPr', '', ...props) : '', blocks(depth + 1, 1));
  };
  const row = (depth) => e('tr', '', chance(0.12) ? e('trPr', '', e('del', `${at}id="3"`)) : '', many(1 + upTo(3), () => cell(depth)));
  const table = (depth) => e('tbl', '', e('tblPr', ''), e('tblGrid', '', e('gridCol')), many(1 + upTo(3), () => row(depth) + (chance(0.06) ? e('bookmarkStart', `${at}id="4" ${at}name="${pick(['_GoBack', 'row'])}"`) : '') + (chance(0.05) ? e('sdt', '', e('sdtContent', '', row(depth))) : '')));
  const block = (depth) => {
    if (depth < 3 && chance(0.2)) return table(depth);
    if (depth < 4 && chance(0.06)) return e('sdt', '', e('sdtContent', '', blocks(depth + 1, 1)));
    if (chance(0.04)) return e('altChunk', `r:id="none"`);
    return paragraph(depth);
  };
  const blocks = (depth, n) => many(n, () => block(depth)) + (chance(0.3) ? '\n  ' : '');
  return { e, at, blocks };
}

const spaces = (w, uri) => `xmlns${w === '' ? '' : ':' + w.slice(0, -1)}="${uri}" xmlns:x="${uri}" xmlns:w14="${W14}" xmlns:r="${R}" xmlns:v="${V}" xmlns:mc="${MC}"`;
const relationships = (list) => `<?xml version="1.0"?><Relationships xmlns="${PACKAGE}">${list.map(([type, target], i) => `<Relationship Id="rId${i}" Type="${R}/${type}" Target="${target}"/>`).join('')}</Relationships>`;

function wordParts() {
  const w = pick(['w:', 'w:', 'w:', 'ns0:', '']);
  const uri = chance(0.1) ? W_STRICT : W;
  const usesNotes = chance(0.3);
  const { e, at, blocks } = maker(w, usesNotes);
  const heading = chance(0.8) ? '<?xml version="1.0" encoding="UTF-8" standalone="yes"?>\r\n' : chance(0.5) ? '\ufeff' : '';
  const main = pick(['word/document.xml', 'word/document.xml', 'word/document2.xml', 'main.xml']);
  const dir = main.includes('/') ? 'word/' : '';
  const parts = { [main]: `${heading}<${w}document ${spaces(w, uri)}>${e('body', '', blocks(0, 1 + upTo(4)), e('sectPr'))}</${w}document>` };
  if (main !== 'word/document.xml' || chance(0.6)) parts['_rels/.rels'] = relationships([['officeDocument', chance(0.3) ? '/' + main : main]]);
  if (usesNotes) {
    const list = [];
    for (const kind of ['footnote', 'endnote']) {
      const separator = e(kind, `${at}type="separator" ${at}id="-1"`, e('p', '', e('r', '', e('separator'))));
      const notes = [1, 2, 3].map((id) => e(kind, `${at}id="${id}"`, e('p', '', e('r', '', e(kind + 'Ref'), e('t', '', ` ${kind} ${id}`))), blocks(3, upTo(1))));
      const file = pick([`${kind}s.xml`, `notes/${kind}s.xml`]);
      parts[(file.startsWith('notes') ? dir : 'word/') + file] = `<${w}${kind}s ${spaces(w, uri)}>${separator}${notes.join('')}</${w}${kind}s>`;
      if (dir !== '' || file.startsWith('notes')) list.push([kind + 's', file]);
    }
    if (list.length) parts[`${dir}_rels/${main.slice(dir.length)}.rels`] = relationships(list);
  }
  return { parts, w, uri };
}

async function zipped(parts) {
  const zip = new JSZip();
  for (const [name, text] of Object.entries(parts)) zip.file(name, text);
  return zip.generateAsync({ type: 'nodebuffer', compression: 'DEFLATE' });
}

async function referencesOf(file) {
  const found = [];
  const walk = (node) => {
    if (node.type === 'noteReference' && !found.some((f) => f[0] === node.noteType && f[1] === node.noteId)) found.push([node.noteType, node.noteId]);
    (node.children || []).forEach(walk);
  };
  await mammoth.convertToHtml({ path: file }, { transformDocument: (document) => { walk(document); return { ...document, children: [] }; } });
  return found.sort((a, b) => (a[0] === b[0] ? 0 : a[0] === 'footnote' ? -1 : 1));
}

async function wordCase(scratch, at, { parts, w, uri }) {
  const file = path.join(scratch, `case-${at}.docx`);
  fs.writeFileSync(file, await zipped(parts));
  const { body } = await F.readDocxText(file);
  let notes = '';
  for (const [kind, id] of await referencesOf(file)) {
    const part = Object.entries(parts).find(([name]) => name.endsWith(kind + 's.xml'))[1];
    const inside = new RegExp(`<${w}${kind} [^>]*:id="${id}">([^]*?)</${w}${kind}>`).exec(part);
    if (!inside) continue;
    const alone = path.join(scratch, `note-${at}.docx`);
    fs.writeFileSync(alone, await zipped({ 'word/document.xml': `<${w}document ${spaces(w, uri)}><${w}body>${inside[1]}</${w}body></${w}document>` }));
    notes += (await F.readDocxText(alone)).body;
  }
  return { parts, body, notes };
}

const NAMES = ['Budget', 'Sheet 2', 'P&L', '\u0424\u0438\u043d', 'caf\u00e9'];
const CELL_WORDS = ['rent', 'Food & drink', 'caf\u00e9 au lait', '\u6f22\u5b57', '<b>bold</b>', 'one  two', 'snake_case', '*starred*', '007', 'word '.repeat(30).trim(), 'multi\nline', '7%'];
const DATE = 14;
const MOMENT = 22;

function randomCells() {
  const cells = [];
  const [rows, columns] = [1 + upTo(7), 1 + upTo(5)];
  const [top, left] = [chance(0.3) ? upTo(4) : 0, chance(0.3) ? upTo(3) : 0];
  for (let row = 0; row < rows; row++) {
    for (let column = 0; column < columns; column++) {
      if (chance(0.25)) continue;
      const place = { row: top + row, column: left + column };
      if (row === 0) cells.push({ ...place, value: `Head ${column}` });
      else {
        const make = pick([
          () => ({ value: pick(CELL_WORDS) }),
          () => ({ value: pick(CELL_WORDS) }),
          () => ({ value: upTo(100000) }),
          () => ({ value: Math.round(rand() * 1e6) / 1e3 }),
          () => ({ value: chance(0.5) }),
          () => ({ value: 40000 + upTo(9000), format: DATE }),
          () => ({ value: 40000 + upTo(9000) + upTo(1439) / 1440, format: MOMENT }),
        ]);
        cells.push({ ...place, ...make() });
      }
    }
  }
  return cells;
}

const randomSheets = () => NAMES.slice(0, 1 + upTo(NAMES.length - 1)).map((name) => ({ name, cells: chance(0.1) ? [] : randomCells() }));
const escaped = (s) => s.replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;').replace(/"/g, '&quot;');
const letter = (column) => String.fromCharCode(65 + column);

function xlsxParts(sheets) {
  const main = 'http://schemas.openxmlformats.org/spreadsheetml/2006/main';
  const shared = [];
  const cellXml = ({ row, column, value, format }) => {
    const at = `r="${letter(column)}${row + 1}"${format ? ` s="${[0, DATE, MOMENT].indexOf(format)}"` : ''}`;
    if (typeof value === 'number') return `<c ${at}>${chance(0.2) ? '<f>1+1</f>' : ''}<v>${value}</v></c>`;
    if (typeof value === 'boolean') return `<c ${at} t="b"><v>${value ? 1 : 0}</v></c>`;
    const text = `<t xml:space="preserve">${escaped(value)}</t>`;
    if (chance(0.3)) return `<c ${at} t="inlineStr"><is>${text}</is></c>`;
    shared.push(chance(0.2) ? `<si><r>${text}</r></si>` : `<si>${text}</si>`);
    return `<c ${at} t="s"><v>${shared.length - 1}</v></c>`;
  };
  const rowsOf = (cells) => [...new Set(cells.map((c) => c.row))].map((row) => `<row r="${row + 1}">${cells.filter((c) => c.row === row).map(cellXml).join('')}</row>`).join('');
  const parts = {
    '[Content_Types].xml': `<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/><Override PartName="/xl/styles.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.styles+xml"/><Override PartName="/xl/sharedStrings.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sharedStrings+xml"/>${sheets.map((_, i) => `<Override PartName="/xl/worksheets/sheet${i + 1}.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/>`).join('')}</Types>`,
    '_rels/.rels': relationships([['officeDocument', 'xl/workbook.xml']]),
    'xl/_rels/workbook.xml.rels': relationships([...sheets.map((_, i) => ['worksheet', `worksheets/sheet${i + 1}.xml`]), ['styles', 'styles.xml'], ['sharedStrings', 'sharedStrings.xml']]),
    'xl/workbook.xml': `<workbook xmlns="${main}" xmlns:r="${R}"><sheets>${sheets.map((s, i) => `<sheet name="${escaped(s.name)}" sheetId="${i + 1}" r:id="rId${i}"/>`).join('')}</sheets></workbook>`,
    'xl/styles.xml': `<styleSheet xmlns="${main}"><fonts count="1"><font/></fonts><fills count="1"><fill><patternFill patternType="none"/></fill></fills><borders count="1"><border/></borders><cellStyleXfs count="1"><xf/></cellStyleXfs><cellXfs count="3">${[0, DATE, MOMENT].map((id) => `<xf numFmtId="${id}" fontId="0" fillId="0" borderId="0" xfId="0" applyNumberFormat="1"/>`).join('')}</cellXfs></styleSheet>`,
  };
  sheets.forEach((s, i) => { parts[`xl/worksheets/sheet${i + 1}.xml`] = `<worksheet xmlns="${main}"><sheetData>${rowsOf(s.cells)}</sheetData></worksheet>`; });
  parts['xl/sharedStrings.xml'] = `<sst xmlns="${main}">${shared.join('')}</sst>`;
  return parts;
}

async function sheetText(file) {
  const { body } = await F.readOfficeText(file);
  if (body === undefined) throw new Error('notes-app could not read ' + file);
  return body;
}

async function inGroups(items, work) {
  const done = [];
  for (let at = 0; at < items.length; at += AT_ONCE) done.push(...(await Promise.all(items.slice(at, at + AT_ONCE).map((item, i) => work(item, at + i)))));
  return done;
}

async function main() {
  const scratch = fs.mkdtempSync(path.join(os.tmpdir(), 'notes-office-fixtures-'));
  try {
    const word = await inGroups(Array.from({ length: WORD_CASES }, wordParts), (made, i) => wordCase(scratch, i, made));
    const xlsx = await inGroups(Array.from({ length: SHEET_CASES }, () => xlsxParts(randomSheets())), async (parts, i) => {
      const file = path.join(scratch, `book-${i}.xlsx`);
      fs.writeFileSync(file, await zipped(parts));
      return { parts, body: await sheetText(file) };
    });
    const xls = await inGroups(Array.from({ length: SHEET_CASES }, () => xlsFile(randomSheets())), async (bytes, i) => {
      const file = path.join(scratch, `old-${i}.xls`);
      fs.writeFileSync(file, bytes);
      return { file: bytes.toString('base64'), body: await sheetText(file) };
    });
    const out = writeFixture('office.json', { source, word, xlsx, xls }, outPath);
    console.log(`wrote ${word.length} Word, ${xlsx.length} xlsx and ${xls.length} xls cases to ${out}`);
  } finally {
    fs.rmSync(scratch, { recursive: true, force: true });
  }
}

main();
