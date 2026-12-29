'use strict';
const fs = require('fs');
const os = require('os');
const path = require('path');
const { createRequire } = require('module');
const { notesAppSource, seeded, writeFixture } = require('./source.cjs');

const [notesApp, outPath] = process.argv.slice(2);
if (!notesApp) throw new Error('usage: node make-word-fixtures.cjs <notes-app> [out]');
const { commit: source, load } = notesAppSource(notesApp, ['src']);
const { toMarkdown } = load('convert.mts');
const fromNotesApp = createRequire(path.join(path.resolve(notesApp), 'package.json'));
const JSZip = createRequire(fromNotesApp.resolve('mammoth'))('jszip');

const { rand, pick } = seeded(20261229);
const CASES = 150;
const chance = (p) => rand() < p;
const upTo = (n) => Math.floor(rand() * (n + 1));
const many = (n, make) => Array.from({ length: n }, (_, i) => make(i)).join('');

const W = 'http://schemas.openxmlformats.org/wordprocessingml/2006/main';
const R = 'http://schemas.openxmlformats.org/officeDocument/2006/relationships';
const NAMESPACES = Object.entries({
  w: W,
  r: R,
  w14: 'http://schemas.microsoft.com/office/word/2010/wordml',
  wp: 'http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing',
  a: 'http://schemas.openxmlformats.org/drawingml/2006/main',
  pic: 'http://schemas.openxmlformats.org/drawingml/2006/picture',
  v: 'urn:schemas-microsoft-com:vml',
  mc: 'http://schemas.openxmlformats.org/markup-compatibility/2006',
}).map(([prefix, uri]) => ` xmlns:${prefix}="${uri}"`).join('');
const PIXEL = 'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==';

const escaped = (s) => s.replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;').replace(/"/g, '&quot;');
const val = (name, value) => `<w:${name} w:val="${value}"/>`;
const text = (s) => `<w:t xml:space="preserve">${escaped(s)}</w:t>`;
const run = (inside, look = '') => `<w:r>${look ? `<w:rPr>${look}</w:rPr>` : ''}${inside}</w:r>`;
const words = (s, look) => run(text(s), look);
const paragraph = (inside, look = '') => `<w:p>${look ? `<w:pPr>${look}</w:pPr>` : ''}${inside}</w:p>`;
const styled = (style, inside) => paragraph(inside, val('pStyle', style));
const inList = (list, depth, inside) => paragraph(inside, `<w:numPr>${val('ilvl', depth)}${val('numId', list)}</w:numPr>`);
const cell = (inside, props = '') => `<w:tc>${props ? `<w:tcPr>${props}</w:tcPr>` : ''}${inside}</w:tc>`;
const row = (cells, props = '') => `<w:tr>${props ? `<w:trPr>${props}</w:trPr>` : ''}${cells.join('')}</w:tr>`;
const table = (rows) => `<w:tbl><w:tblPr/>${rows.join('')}</w:tbl>`;
const field = (code, inside) => run('<w:fldChar w:fldCharType="begin"/>') + run(`<w:instrText xml:space="preserve">${escaped(code)}</w:instrText>`) + run('<w:fldChar w:fldCharType="separate"/>') + inside + run('<w:fldChar w:fldCharType="end"/>');
const picture = (id, props = '') => run(`<w:drawing><wp:inline><wp:docPr id="1" name="x"${props}/><a:graphic><a:graphicData><pic:pic><pic:blipFill><a:blip r:embed="${id}"/></pic:blipFill></pic:pic></a:graphicData></a:graphic></wp:inline></w:drawing>`);

function document(body, { styles = [], lists = [], links = {}, pictures = {}, notes = null } = {}) {
  const level = ({ format, start = 1, style }, depth) => `<w:lvl w:ilvl="${depth}">${val('start', start)}${val('numFmt', format)}${style ? val('pStyle', style) : ''}</w:lvl>`;
  const relationships = [
    ...Object.entries(links).map(([id, target]) => [id, 'hyperlink', target, ' TargetMode="External"']),
    ...Object.keys(pictures).map((id) => [id, 'image', `media/${id}.png`, '']),
  ];
  const styleXml = ([id, name, type = 'paragraph', basedOn]) => `<w:style w:type="${type}" w:styleId="${id}">${val('name', name)}${basedOn ? val('basedOn', basedOn) : ''}</w:style>`;
  const parts = {
    'word/document.xml': `<w:document${NAMESPACES}><w:body>${body}<w:sectPr/></w:body></w:document>`,
    'word/styles.xml': `<w:styles${NAMESPACES}>${styles.map(styleXml).join('')}</w:styles>`,
    'word/numbering.xml': `<w:numbering${NAMESPACES}>${lists.map((l, i) => (l.levels ? `<w:abstractNum w:abstractNumId="${i + 1}">${l.levels.map(level).join('')}</w:abstractNum>` : '')).join('')}${lists.map((l, i) => `<w:num w:numId="${i + 1}">${val('abstractNumId', l.like || i + 1)}${l.restart ? `<w:lvlOverride w:ilvl="0">${val('startOverride', l.restart)}</w:lvlOverride>` : ''}</w:num>`).join('')}</w:numbering>`,
    'word/_rels/document.xml.rels': `<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">${relationships.map(([id, type, target, mode]) => `<Relationship Id="${id}" Type="${R}/${type}" Target="${escaped(target)}"${mode}/>`).join('')}</Relationships>`,
  };
  if (notes) parts['word/footnotes.xml'] = `<w:footnotes${NAMESPACES}>${notes.map((n, i) => `<w:footnote w:id="${i + 1}">${n}</w:footnote>`).join('')}</w:footnotes>`;
  return { parts, media: Object.fromEntries(Object.entries(pictures).map(([id, data]) => [`word/media/${id}.png`, data])) };
}

const STYLES = [
  ['Titre1', 'heading 1'], ['Titre2', 'Heading 2'], ['Heading3', 'heading 3'], ['Heading6', 'heading 6'], ['Quote', 'Quote'], ['Normal', 'Normal'],
  ['Fort', 'Strong', 'character'], ['Lien', 'Hyperlink', 'character'],
];
const PLAIN = ['alpha', 'Beta', 'caf\u00e9', '\u6f22\u5b57', '\ud83d\ude00', 'Tom & Jerry', 'a < b', '  spaced  ', 'tab\tinside', '\u00a0held\u00a0', 'snake_case', '*starred*', '[boxed]', '`code`', 'C:\\dir', '1. first', '# no heading', '- dash', '+ plus', '=== line', '> more', '50%', "it's", '"quoted"', ' ', 'two  gaps', 'end.'];
const MARKED = PLAIN.filter((s) => !/^[^\p{L}\p{N}\s]|[^\p{L}\p{N}\s]$/u.test(s));
const LOOKS = ['', '', '', val('b', 1), '<w:b/>', '<w:i/>', '<w:b/><w:i/>', val('b', 0), '<w:u w:val="single"/>', val('color', 'FF0000'), val('rStyle', 'Fort')];

function random() {
  const lists = [];
  const pictures = {};
  const links = { web: 'https://example.test/a?b=1&c=(2)', mail: 'mailto:ana@example.test', spaced: 'https://example.test/a b', script: 'javascript:alert(1)', file: 'file:///etc/passwd' };
  const looked = () => {
    const look = pick(LOOKS);
    return words(pick(look ? MARKED : PLAIN), look);
  };
  const piece = () => {
    if (chance(0.08)) return run(`${text(pick(PLAIN))}<w:br/>${text(pick(PLAIN))}`);
    if (chance(0.06)) return run('<w:br w:type="page"/>');
    if (chance(0.06)) return `<w:del>${run('<w:delText>gone</w:delText>')}</w:del>`;
    if (chance(0.06)) return `<w:ins>${looked()}</w:ins>`;
    if (chance(0.04)) return `<w:moveFrom>${words('moved away')}</w:moveFrom><w:moveTo>${words('moved here')}</w:moveTo>`;
    if (chance(0.08)) return ` <w:hyperlink r:id="${pick(Object.keys(links))}">${words(pick(['site', 'the page', 'here_now']), val('rStyle', 'Lien'))}</w:hyperlink>${words(' ')}`;
    if (chance(0.04)) return field(' HYPERLINK "https://example.test/field" ', words('field link'));
    if (chance(0.05)) {
      const id = `p${Object.keys(pictures).length + 1}`;
      pictures[id] = PIXEL;
      return picture(id, pick(['', ' descr="A [cat] on_a mat"', ' title="Only a title"', ' descr=" " title="Second"']));
    }
    if (chance(0.03)) return run(val('commentReference', 1));
    return looked();
  };
  const line = () => many(1 + upTo(3), piece);
  const filled = () => { for (;;) { const made = line(); if (made.replace(/<w:moveFrom>.*?<\/w:moveFrom>/g, '').split('<w:br/>').every((part) => /<w:t [^>]*>[^<]*[^\s<]/.test(part))) return made; } };
  const simple = () => many(1 + upTo(2), looked);
  const list = () => {
    lists.push({ levels: Array.from({ length: 5 }, () => ({ format: pick(['bullet', 'decimal', 'lowerLetter', 'upperRoman']) })) });
    let depth = chance(0.6) ? 0 : upTo(3);
    return many(1 + upTo(6), () => {
      depth = Math.max(0, Math.min(4, depth + pick([-2, -1, 0, 0, 0, 1])));
      return inList(lists.length, depth, filled());
    });
  };
  const grid = () => {
    const columns = 1 + upTo(3);
    return table(Array.from({ length: 1 + upTo(3) }, () => row(Array.from({ length: columns }, () => cell(paragraph(chance(0.85) ? simple() : ''))))));
  };
  const blocks = [
    () => paragraph(line()), () => paragraph(line()), () => paragraph(''),
    () => styled(pick(['Titre1', 'Titre2', 'Heading3', 'Heading4', 'Heading6', 'Quote', 'Normal', 'Unknown']), simple()),
    () => list() + paragraph(words('between')),
    () => grid() + (chance(0.5) ? paragraph(words('after')) : ''),
    () => paragraph(words('kept from a joined line '), '<w:rPr><w:del/></w:rPr>'),
    () => `<w:sdt><w:sdtContent>${paragraph(line())}</w:sdtContent></w:sdt>`,
  ];
  return document(many(1 + upTo(6), () => pick(blocks)()), { styles: STYLES, lists, links, pictures });
}

const NUMBERS = { levels: [{ format: 'decimal' }, { format: 'lowerLetter' }, { format: 'bullet' }] };
const NAMED = {
  'a report': document(
    styled('Titre1', words('Field report')) + paragraph(words('Rain fell on ') + words('nine', '<w:b/>') + words(' of ten days. See ') + `<w:hyperlink r:id="web">${words('the data')}</w:hyperlink>` + words('.')) +
    styled('Titre2', words('Tools')) + inList(1, 0, words('Tent')) + inList(1, 1, words('Poles')) + inList(1, 1, words('Pegs')) + inList(1, 0, words('Stove')) +
    table([row([cell(paragraph(words('Day'))), cell(paragraph(words('Rain')))]), row([cell(paragraph(words('Monday'))), cell(paragraph(words('4 mm')))])]) + paragraph(picture('map', ' descr="Map of the site"')),
    { styles: STYLES, lists: [NUMBERS], links: { web: 'https://example.test/data' }, pictures: { map: PIXEL } }),
  'numbers go on after a paragraph': document(inList(1, 0, words('one')) + inList(1, 0, words('two')) + paragraph(words('A word between.')) + inList(1, 0, words('three')), { lists: [NUMBERS] }),
  'a list that starts at five': document(inList(1, 0, words('five')) + inList(1, 0, words('six')), { lists: [{ levels: [{ format: 'decimal', start: 5 }] }] }),
  'a second list right after the first': document(inList(1, 0, words('one')) + inList(1, 0, words('two')) + inList(2, 0, words('one again')), { lists: [NUMBERS, { like: 1, restart: 1 }] }),
  'lists inside lists': document(inList(1, 0, words('A')) + inList(1, 1, words('A a')) + inList(1, 2, words('dot')) + inList(1, 1, words('A b')) + inList(1, 0, words('B')) + inList(1, 1, words('B a')), { lists: [NUMBERS] }),
  'a list seven levels deep': document(many(7, (depth) => inList(1, depth, words(`level ${depth + 1}`))), { lists: [{ levels: Array.from({ length: 9 }, () => ({ format: 'bullet' })) }] }),
  'joined cells': document(table([
    row([cell(paragraph(words('Name')), val('gridSpan', 2)), cell(paragraph(words('Age')), val('vMerge', 'restart'))]),
    row([cell(paragraph(words('Ana'))), cell(paragraph(words('Lopez'))), cell(paragraph(''), '<w:vMerge/>')]),
    row([cell(paragraph(words('Bo'))), cell(paragraph(words('Berg'))), cell(paragraph(words('41')))]),
  ])),
  'a short first row': document(table([row([cell(paragraph(words('Costs')))]), row([cell(paragraph(words('Rent'))), cell(paragraph(words('1200')))])])),
  'two heading rows': document(table([row([cell(paragraph(words('a')))], '<w:tblHeader/>'), row([cell(paragraph(words('b')))], '<w:tblHeader/>'), row([cell(paragraph(words('c')))])])),
  'full cells': document(table([
    row([cell(paragraph(words('two')) + paragraph(words('lines'))), cell(styled('Titre1', words('Big')))]),
    row([cell(inList(1, 0, words('one')) + inList(1, 1, words('inner')) + inList(1, 0, words('two'))), cell(paragraph(words('a|b') + run('<w:br/>') + words('c')))]),
  ]), { styles: STYLES, lists: [NUMBERS] }),
  'a table in a table': document(table([row([cell(table([row([cell(paragraph(words('in'))), cell(paragraph(words('side')))])])), cell(paragraph(words('out')))])])),
  'struck text': document(paragraph(words('old', '<w:strike/>') + words(' new'))),
  'a heading style of my own': document(styled('Mine', words('Chapter')) + styled('Heading', words('Pages heading')), { styles: [['Mine', 'My chapters', 'paragraph', 'Titre1'], ...STYLES] }),
  'a line break in a heading': document(styled('Titre1', words('One') + run('<w:br/>') + words('Two')), { styles: STYLES }),
  'a line break at the end of bold text': document(paragraph(run(`${text('Note:')}<w:br/>`, '<w:b/>') + words('read this') + run('<w:br/>', '<w:b/>') + words('twice'))),
  'a list that starts at its third level': document(inList(1, 2, words('deep')) + inList(1, 2, words('deep too')) + inList(1, 1, words('middle')) + inList(1, 0, words('top')), { lists: [{ levels: [{ format: 'bullet' }, { format: 'bullet' }, { format: 'decimal' }] }] }),
  'an empty line in a list': document(inList(1, 0, words('one')) + inList(1, 0, words(' ')) + inList(1, 0, words('two')), { lists: [NUMBERS] }),
  'a line break at the start of a list item': document(inList(1, 0, words('one')) + inList(1, 0, run(`<w:br/>${text('two')}`)), { lists: [NUMBERS] }),
  'links inside the document': document(paragraph(words('See ') + `<w:hyperlink w:anchor="ch2">${words('chapter 2')}</w:hyperlink>` + words(' and ') + field(' HYPERLINK \\l "ch3" ', words('chapter 3')) + words('.')) + paragraph('<w:bookmarkStart w:id="0" w:name="ch2"/>' + words('Chapter 2'))),
  'a field link with a tip': document(paragraph(field(' HYPERLINK "https://example.test/a" \\o "A tip" ', words('here')))),
  'a bookmark in bold text': document(paragraph(words('be', '<w:b/>') + '<w:bookmarkStart w:id="0" w:name="x"/>' + words('fore', '<w:b/>'))),
  'footnotes': document(paragraph(words('Rain') + run('<w:footnoteReference w:id="2"/>') + words(' and wind') + run('<w:footnoteReference w:id="1"/>') + words('.')), { notes: [paragraph(words(' Second.')), paragraph(words(' First, with ') + words('weight', '<w:b/>') + words('.')) + paragraph(words('More.'))] }),
  'checkboxes': document(
    paragraph(`<w:sdt><w:sdtPr><w14:checkbox><w14:checked w14:val="1"/></w14:checkbox></w:sdtPr><w:sdtContent>${words('\u2612')}</w:sdtContent></w:sdt>` + words(' Paid')) +
    paragraph(`<w:sdt><w:sdtPr><w14:checkbox><w14:checked w14:val="0"/></w14:checkbox></w:sdtPr><w:sdtContent>${words('\u2610')}</w:sdtContent></w:sdt>` + words(' Sent')) +
    inList(1, 0, `<w:sdt><w:sdtPr><w14:checkbox><w14:checked w14:val="1"/></w14:checkbox></w:sdtPr><w:sdtContent>${words('\u2612')}</w:sdtContent></w:sdt>` + words('Packed')), { lists: [{ levels: [{ format: 'bullet' }] }] }),
  'an empty numbered line': document(inList(1, 0, words('one')) + inList(1, 0, '') + inList(1, 0, words('three')) + inList(1, 0, ''), { lists: [NUMBERS] }),
  'marks beside letters': document(paragraph(words('Total:', '<w:b/>') + words('5 euros, ') + words('see') + words('(this)', '<w:i/>') + words(' and ') + words('gone.', '<w:strike/>') + words('kept')) + paragraph(words('Read ', '<w:b/>') + `<w:hyperlink r:id="web">${words('it', '<w:b/>')}</w:hyperlink>` + words('now'))
    , { links: { web: 'https://example.test/' } }),
  'an exclamation mark before a link': document(paragraph(words('Wow!') + `<w:hyperlink r:id="web">${words('here')}</w:hyperlink>`), { links: { web: 'https://example.test/' } }),
  'an empty line inside bold text': document(paragraph(run(`${text('above')}<w:br/><w:br/>${text('below')}`, '<w:b/>'))),
  'a picture described on two lines': document(paragraph(picture('one', ' descr="A dog&#xA;&#xA;Description automatically generated"')), { pictures: { one: PIXEL } }),
  'a heading that ends in a number sign': document(styled('Titre1', words('Learn C #')), { styles: STYLES }),
  'bars and dashes on lines': document(paragraph(run(`${text('a|b')}<w:br/>${text('|--|--|')}<w:br/>${text('c|d')}`))),
  'a simple field': document(paragraph(words('Figure ') + `<w:fldSimple w:instr=" SEQ Figure ">${words('3')}</w:fldSimple>` + words(': the bridge') + run(`<w:cr/>${text('below')}`))),
  'signs that Markdown reads': document(paragraph(words('<b>not bold</b> &amp; ~~kept~~ costs $5 or $6')) + paragraph(words('1) not a list'))),
  'one picture used twice': document(paragraph(picture('one')) + paragraph(picture('one')), { pictures: { one: PIXEL } }),
  'raised and lowered letters': document(paragraph(words('E = mc') + words('2', val('vertAlign', 'superscript')) + words(', H') + words('2', val('vertAlign', 'subscript')) + words('O'))),
  'tracked changes': document(
    paragraph(words('The rent is ') + `<w:del>${run('<w:delText>900</w:delText>')}</w:del><w:ins>${words('950')}</w:ins>` + words('.')) + paragraph(words('Two lines '), '<w:rPr><w:del/></w:rPr>') + paragraph(words('made one.')) +
    table([row([cell(paragraph(words('kept')))]), row([cell(paragraph(words('row gone')))], '<w:del/>')])),
  'a text box': document(paragraph(words('Beside') + run(`<mc:AlternateContent><mc:Choice Requires="wps"/><mc:Fallback><w:pict><v:shape><v:textbox><w:txbxContent>${paragraph(words('In the box'))}</w:txbxContent></v:textbox></v:shape></w:pict></mc:Fallback></mc:AlternateContent>`))),
  'a linked picture': document(paragraph(run(`<w:drawing><wp:inline><wp:docPr descr="Logo"><a:hlinkClick r:id="web"/></wp:docPr><a:graphic><a:graphicData><pic:pic><pic:blipFill><a:blip r:embed="one"/></pic:blipFill></pic:pic></a:graphicData></a:graphic></wp:inline></w:drawing>`)), { links: { web: 'https://example.test/' }, pictures: { one: PIXEL } }),
};

async function converted(scratch, { parts, media }) {
  const zip = new JSZip();
  for (const [name, xml] of Object.entries(parts)) zip.file(name, xml);
  for (const [name, data] of Object.entries(media)) zip.file(name, Buffer.from(data, 'base64'));
  const filePath = path.join(scratch, 'case.docx');
  fs.writeFileSync(filePath, await zip.generateAsync({ type: 'nodebuffer', compression: 'DEFLATE' }));
  const pictures = path.join(scratch, 'pictures');
  fs.rmSync(pictures, { recursive: true, force: true });
  fs.mkdirSync(pictures);
  const { markdown } = await toMarkdown({ filePath, fileKind: 'docx' }, { parent: scratch, folder: () => 'pictures' });
  return { parts, media, markdown };
}

async function main() {
  const scratch = fs.mkdtempSync(path.join(os.tmpdir(), 'notes-word-fixtures-'));
  try {
    const named = {};
    for (const [name, made] of Object.entries(NAMED)) named[name] = await converted(scratch, made);
    const cases = [];
    for (let i = 0; i < CASES; i++) cases.push(await converted(scratch, random()));
    const out = writeFixture('word.json', { source, named, random: cases }, outPath);
    console.log(`wrote ${Object.keys(named).length} named and ${cases.length} random documents to ${out}`);
  } finally {
    fs.rmSync(scratch, { recursive: true, force: true });
  }
}

main();
