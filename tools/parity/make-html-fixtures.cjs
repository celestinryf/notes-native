'use strict';
const crypto = require('crypto');
const fs = require('fs');
const path = require('path');
const { stripTypeScriptTypes } = require('module');
const { notesAppSource, wellFormed, writeFixture } = require('./source.cjs');
const { EDGES, checkWikiRuleCopy, makeParser, randomNotes, wikiRuleText } = require('./make-markdown-fixtures.cjs');

const HTML_TOKENS = new Set(['html_block', 'html_inline']);

function addWikiLinksOf(notesApp, helpers) {
  const source = fs.readFileSync(path.join(notesApp, 'src', 'editor', 'index.ts'), 'utf8');
  const from = source.indexOf('const WIKI_LINK_AT = ');
  const to = source.indexOf('function lineEdge(');
  if (from < 0 || to < from) throw new Error('notes-app src/editor/index.ts no longer keeps addWikiLinks between WIKI_LINK_AT and lineEdge; find it again');
  const code = stripTypeScriptTypes(source.slice(from, to));
  return new Function('isRecord', 'wikiLinkLabel', code + '\nreturn addWikiLinks;')(helpers.isRecord, helpers.wikiLinkLabel);
}

function holdsHtml(tokens, md) {
  return tokens.some((t) => (HTML_TOKENS.has(t.type) && !md.isTaskBox(t)) || (t.children && holdsHtml(t.children, md)));
}

function keepEveryWordOfAltTexts(md) {
  const asText = md.renderer.renderInlineAsText.bind(md.renderer);
  const written = {
    text_special: (t) => t.content,
    code_inline: (t) => t.content,
    math_inline: (t) => t.markup + t.content + t.markup,
    math_dollar: () => '$',
  };
  md.renderer.renderInlineAsText = (tokens, options, env) => tokens.map((t) => (written[t.type] ? written[t.type](t) : asText([t], options, env))).join('');
}

function normalise(html) {
  return html
    .replace(/<(ul|ol)([^>]*) class="contains-task-list">/g, '<$1$2 data-type="taskList">')
    .replace(/<li class="task-list-item">(\n<p>)?<input class="task-list-item-checkbox"( checked="")?( disabled="" )type="checkbox">/g, (_, p, checked) =>
      '<li data-type="taskItem" data-checked="' + Boolean(checked) + '">' + (p || '') + '<input type="checkbox"' + (checked ? ' checked=""' : '') + ' disabled="">');
}

const SAMPLES = [
  '# Trip *plan*\n\nA **bold** and _slanted_ line\nwith a break, ~~gone~~ and `code <b>`.\n\n---\n',
  '- [ ] pack\n- [x] book **train**\n- plain\n',
  '1. one\n2. two\n\n   more of two\n\n7) seven\n',
  '- [ ] loose\n\n- [X] boxes\n',
  '> quote\n>\n> - in a list\n>   > deeper\n',
  '```js title="a b"\nlet a = "<b>";\n```\n\n```\nplain\n```\n\n    indented & kept\n',
  '| Left | Right | Mid | None |\n| :-- | --: | :-: | --- |\n| a \\| b | **1** | `c` | |\n| [x](y) |\n',
  '| only | head |\n| - | - |\n',
  '[site](https://example.com/a?b=1&c=2 "The \\"site\\"") <https://example.com/ü> <me@example.com> [note](note://1b4e28ba-2fa1-11d2-883f-0016d3cca427)\n',
  '[bad](javascript:alert(1)) [bad](vbscript:x) [file](file:///etc/passwd) [data](data:text/html,x) ![data](data:image/png;base64,AA==)\n',
  '![a *b* `c` & "d"](pic.png "T & t") ![my picture](my picture.png) ![](x.png)\n',
  '[[Plan]] [[Plan#Later|the "plan"]] ![[pic.png|300]] ![[Plan.pdf]] [[a & b]]\n',
  'Energy $E = mc^2$ and $$\\frac{a}{b}$$ in a line, \\$5 stays.\n\n$$\n\\sum_{i=1}^{n} i\n$$\n',
  '- $x$\n- item\n\n  $$\n  \\ce{H2O}\n  $$\n',
  '$\\fracc{1}{2}$ is a mistake & $a < b$ is not.\n',
  '$\\href{javascript:alert(1)}{x}$ $\\text{<b>&}$\n',
];

const DOCUMENTS = [
  ['Plan', '<p>x</p>', ''],
  ['a <b> & "c" \'d\'', '', ''],
  ['', '<p class="katexish">no formula</p>', ''],
  ['Formula', '<p><span class="katex">x</span></p>', ''],
  ['Error', '<p><span class="katex-error">x</span></p>', ''],
  ['Print', '<p>x</p>', '@media print{body{margin:0}}'],
];

function main() {
  const notesApp = process.argv[2] || path.join(require('os').homedir(), 'notes-app');
  const count = Number(process.argv[3] || 1600);
  const seed = Number(process.argv[4] || 20261228);
  const { commit: source, shared, load } = notesAppSource(notesApp, ['src/shared', 'src/editor', 'src/convert.mts', 'src/renderer/vendor/katex']);
  checkWikiRuleCopy(wikiRuleText(notesApp));
  const katex = require(require.resolve('katex', { paths: [notesApp] }));
  require(require.resolve('katex/contrib/mhchem', { paths: [notesApp] }));
  const { KATEX_OPTIONS } = shared('math.mts');
  const formula = (latex, displayMode) => katex.renderToString(latex.trim(), Object.assign({ displayMode }, KATEX_OPTIONS));
  const md = makeParser(notesApp, shared, {
    inline: formula,
    block: (latex) => '<div class="math-block">' + formula(latex, true) + '</div>\n',
    dollar: () => '$',
  });
  addWikiLinksOf(notesApp, shared('helpers.mts'))(md);
  keepEveryWordOfAltTexts(md);
  md.isTaskBox = (t) => t.content.startsWith('<input class="task-list-item-checkbox"');
  const { splitFrontMatter } = shared('front-matter.mts');
  const { htmlDocument } = load('convert.mts');
  const texts = [...EDGES, ...SAMPLES, ...randomNotes(count, seed)];
  const cases = [];
  for (const text of texts) {
    const { body } = splitFrontMatter(text);
    if (holdsHtml(md.parse(body, {}), md)) continue;
    cases.push([text, normalise(md.render(body))]);
  }
  const documents = DOCUMENTS.map(([title, body, css]) => {
    const html = htmlDocument(title, body, css);
    return { title, body, css, start: html.slice(0, 1200), length: html.length, sha256: crypto.createHash('sha256').update(html).digest('hex') };
  });
  console.log('wrote', writeFixture('html.json', wellFormed({ source, cases, documents }), process.argv[5]), cases.length, 'cases without raw HTML of', texts.length);
}

if (require.main === module) main();
