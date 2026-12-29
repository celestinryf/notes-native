'use strict';
const fs = require('fs');
const path = require('path');
const { notesAppSource, seeded, wellFormed, writeFixture } = require('./source.cjs');

const WIKI_RULE_LINES = [203, 222];

const WIKI_RULE_COPY = String.raw`const WIKI_LINK_AT = /^(!?)\[\[([^[\]\n]+?)\]\]/;
const WIKI_LINK_TYPED = /(!?)\[\[([^[\]\n]+)\]\]$/;
const WIKI_LINK_PASTED = /(!?)\[\[([^[\]\n]+)\]\]/g;
const wikiAttrs = (m: RegExpMatchArray) => ({ raw: m[2], embed: m[1] === '!' });
const parsersWithWikiLinks = new WeakSet<MarkdownIt>();

const insideLink = (state: StateInline) => 'linkLevel' in state && typeof state.linkLevel === 'number' && state.linkLevel > 0;

function wikiLinkRule(state: StateInline, silent: boolean) {
  if (silent || insideLink(state)) return false;
  const first = state.src.charCodeAt(state.pos);
  if (first !== 0x5b && first !== 0x21) return false;
  const m = WIKI_LINK_AT.exec(state.src.slice(state.pos, state.posMax));
  if (!m || state.src.charCodeAt(state.pos + m[0].length) === 0x28) return false;
  const token = state.push('wikilink', '', 0);
  token.meta = wikiAttrs(m);
  token.content = m[0];
  state.pos += m[0].length;
  return true;
}`;

const WIKI_LINK_AT = /^(!?)\[\[([^[\]\n]+?)\]\]/;
const insideLink = (state) => 'linkLevel' in state && typeof state.linkLevel === 'number' && state.linkLevel > 0;

function wikiLinkRule(state, silent) {
  if (silent || insideLink(state)) return false;
  const first = state.src.charCodeAt(state.pos);
  if (first !== 0x5b && first !== 0x21) return false;
  const m = WIKI_LINK_AT.exec(state.src.slice(state.pos, state.posMax));
  if (!m || state.src.charCodeAt(state.pos + m[0].length) === 0x28) return false;
  const token = state.push('wikilink', '', 0);
  token.meta = { raw: m[2], embed: m[1] === '!' };
  token.content = m[0];
  state.pos += m[0].length;
  return true;
}

function wikiRuleText(notesApp) {
  const lines = fs.readFileSync(path.join(notesApp, 'src', 'editor', 'index.ts'), 'utf8').split('\n');
  return lines.slice(WIKI_RULE_LINES[0] - 1, WIKI_RULE_LINES[1]).join('\n');
}

function checkWikiRuleCopy(text) {
  if (text !== WIKI_RULE_COPY) throw new Error('wikiLinkRule in notes-app src/editor/index.ts lines ' + WIKI_RULE_LINES.join(' to ') + ' no longer matches the copy in this generator; update the copy and the Rust rule together');
}

const NO_MATH_HTML = { inline: () => '', block: () => '', dollar: () => '' };

function makeParser(notesApp, shared, mathHtml = NO_MATH_HTML) {
  const fromApp = (name) => require(require.resolve(name, { paths: [notesApp] }));
  const markdownit = fromApp('markdown-it');
  const taskLists = fromApp('markdown-it-task-lists');
  const md = markdownit({ html: true, linkify: false, breaks: true });
  md.use(taskLists);
  const { addSpacedImages } = shared('spaced-images.mts');
  addSpacedImages(md);
  md.inline.ruler.before('link', 'wikilink', wikiLinkRule);
  const { addMath } = shared('math.mts');
  addMath(md, mathHtml);
  return md;
}

const CODE_BLOCKS = new Set(['fence', 'code_block', 'html_block', 'math_block']);

function inlineChildren(token, task) {
  const out = [];
  (token.children || []).forEach((c, i) => {
    if (task && i === 0) { out.push(['task', c.content.includes('checked') ? 'x' : ' ']); return; }
    out.push([c.type, c.content]);
  });
  return out;
}

function record(tokens) {
  const blocks = [];
  tokens.forEach((t, i) => {
    if (t.nesting === -1) return;
    const b = { t: t.type, m: t.map };
    if (t.hidden) b.hidden = true;
    if (t.type === 'heading_open') b.tag = t.tag;
    if (t.type === 'ordered_list_open') b.start = t.attrGet('start');
    if (t.type === 'list_item_open' && t.attrGet('class') === 'task-list-item') b.task = true;
    if (t.type === 'fence') b.info = t.info;
    if (t.type === 'th_open' || t.type === 'td_open') b.style = t.attrGet('style');
    if (CODE_BLOCKS.has(t.type)) b.content = t.content;
    if (t.type === 'inline') {
      const item = tokens[i - 2];
      b.i = inlineChildren(t, !!item && item.type === 'list_item_open' && item.attrGet('class') === 'task-list-item' && tokens[i - 1].type === 'paragraph_open');
    }
    blocks.push(b);
  });
  return blocks;
}

function randomNotes(count, seed) {
  const { rand, pick } = seeded(seed);
  const WORDS = ['plan', 'Budget', 'review', 'März', 'café', 'naïve', '日本語', 'καλημέρα', '🎉', '👍🏽', 'snake_case', 'a*b', 'x_y_z', '2024', '3rd', 'e\u0301', 'word', 'note', 'Sam', 'it\'s', '"quoted"', 'path/to', 'C#', '50%', '100$', 'a|b', '~tilde', '\\', '<', '>', '&', '&amp;', '&copy;', '&#35;', '[', ']', '(', ')', '`', '*', '_', '~~', '$', '!', '#', '|'];
  const word = () => pick(WORDS);
  const words = (n) => Array.from({ length: n }, word).join(pick([' ', ' ', ' ', '  ', '\t']));
  const INLINE = [
    () => words(1 + Math.floor(rand() * 4)),
    () => '*' + words(2) + '*',
    () => '_' + words(2) + '_',
    () => '**' + words(2) + '**',
    () => '__' + words(1) + '__',
    () => '***' + word() + '***',
    () => '~~' + words(2) + '~~',
    () => '~' + word() + '~',
    () => '`' + words(2) + '`',
    () => '``a ` b``',
    () => '`unclosed ' + word(),
    () => '[' + words(2) + '](https://example.com/' + word() + ')',
    () => '[' + word() + '](<a b.md> "Title")',
    () => '[' + word() + '][ref]',
    () => '[ref]',
    () => '<https://example.com/x?y=1>',
    () => '<me@example.com>',
    () => '![' + word() + '](pic.png)',
    () => '![' + words(2) + '](my picture.png)',
    () => '![a [b] c](dir/(x) y.jpg)',
    () => '![x](two  spaces.gif "t")',
    () => '![](space .png)',
    () => '![x](data:image/png;base64,AA== x.png)',
    () => '[[' + words(1 + Math.floor(rand() * 2)) + ']]',
    () => '[[Note|' + word() + ']]',
    () => '![[pic one.png]]',
    () => '[[x]](paren)',
    () => '[[]]',
    () => '[[a\nb]]',
    () => '[see [[Inner]] here](u)',
    () => '[[' + word() + ']',
    () => '$x^2$',
    () => '$a + b$',
    () => '$$\\sum_i x_i$$',
    () => '$ not math$',
    () => '$5 and $6',
    () => '\\$5',
    () => '$a\\$b$',
    () => '$x$1',
    () => '`$code$`',
    () => '<span class="x">' + word() + '</span>',
    () => '<!-- note -->',
    () => '<br>',
    () => '&nbsp;',
    () => '\\*not em\\*',
    () => word() + '\\\n' + word(),
    () => word() + '  \n' + word(),
    () => word() + '\n' + word(),
    () => '**',
    () => 'a**b**c',
    () => '_a_b',
    () => 'foo*bar*',
    () => '**🎉**x',
    () => 'x**🎉**',
    () => '*a **b** c*',
    () => '**a *b* c**',
  ];
  const inline = (n) => Array.from({ length: n }, () => pick(INLINE)()).join(pick([' ', ' ', '', ' ']));
  const para = () => inline(1 + Math.floor(rand() * 5));
  const BLOCK = [
    () => para(),
    () => para() + '\n' + para(),
    () => '#'.repeat(1 + Math.floor(rand() * 6)) + ' ' + inline(2),
    () => '## ' + word() + ' ##',
    () => '#' + word(),
    () => '####### ' + word(),
    () => inline(2) + '\n' + pick(['===', '---', '=']),
    () => pick(['-', '*', '+']) + ' ' + para() + '\n' + pick(['-', '*', '+']) + ' ' + para(),
    () => '- ' + para() + '\n  - ' + para() + '\n    - ' + para(),
    () => '- ' + para() + '\n\n- ' + para(),
    () => '1. ' + para() + '\n2. ' + para(),
    () => '3) ' + word() + '\n4) ' + word(),
    () => '- [ ] ' + para() + '\n- [x] ' + para() + '\n- [X] ' + word(),
    () => '- [ ]\n- [x]' + word() + '\n- [ ]  ' + word(),
    () => '* [ ] ' + word() + '\n  * [x] nested ' + word(),
    () => '1. [ ] ' + word(),
    () => '- [ ] ' + word() + '\n\n  more ' + word(),
    () => '-\n  ' + word(),
    () => '> ' + para() + '\n> ' + para(),
    () => '> ' + para() + '\nlazy ' + word(),
    () => '> > ' + word() + '\n> back',
    () => '> - [ ] ' + word() + '\n> - ' + word(),
    () => '```' + pick(['', 'js', 'python title="x"', ' rust ']) + '\n' + words(3) + '\n' + words(2) + '\n```',
    () => '~~~\n' + words(3) + '\n~~~',
    () => '````md\n```\ninner\n```\n````',
    () => '```\nunclosed ' + word(),
    () => '    indented code\n    ' + word(),
    () => '$$\n' + words(2) + '\n$$',
    () => '$$x^2$$',
    () => '$$\n\\frac{a}{b}\n\\\\ c\n$$ trailing',
    () => '$$\nunclosed ' + word(),
    () => '$$a\n\nb$$',
    () => '  $$\n  x\n  $$',
    () => '- $$\n  x\n  $$',
    () => '> $$\n> y\n> $$',
    () => '| A | B |\n| --- | --- |\n| ' + word() + ' | ' + word() + ' |',
    () => '| Left | Right | Mid |\n| :--- | ---: | :---: |\n| a | b | c |\n| d \\| e | f |',
    () => 'A | B\n--|--\n1 | 2\n3',
    () => '| only |\n| --- |',
    () => '| a |\n|---|\n| **b** | extra |',
    () => pick(['---', '***', '___', '- - -', '* * *']),
    () => '<div>\n' + word() + '\n</div>',
    () => '<details>\n<summary>' + word() + '</summary>\n\n' + para() + '\n</details>',
    () => '<!--\ncomment\n-->',
    () => '[ref]: https://example.com/ref "Ref title"',
    () => '\\# not heading',
    () => para() + '\n- ' + word(),
    () => para() + '\n2. ' + word(),
    () => para() + '\n1. ' + word(),
    () => para() + '\n# ' + word(),
    () => para() + '\n$$\nx\n$$',
    () => para() + '\n| a | b |\n| - | - |\n| 1 | 2 |',
    () => '> ' + word() + '\n| a | b |\n| - | - |',
    () => '> ' + word() + '\n$$\nq\n$$',
    () => '> ' + word() + '\n- ' + word(),
    () => '> ' + word() + '\n5) ' + word(),
    () => '> ```\n> code ' + word(),
    () => '- ' + word() + '\n\n      indented in item\n',
    () => '-\t' + word() + '\n\t-\t' + word(),
    () => '1. a\n\n   > quote in item\n   > ' + word(),
    () => '0. zero\n123456789. big',
    () => '- a\n - b\n  - c\n   - d\n    - e',
    () => '* a\n+ b\n- c',
    () => '[x]: <a b> \'t\'\n\n[x] and [X][] and [y][x]',
    () => '[a [b] c](u) [a](<u> "t") [a](u \'t\') [a]( u )',
    () => '<a href="x">' + word() + '</a> <b>x</b> <?php ?> <!DOCTYPE x> <![CDATA[ x ]]>',
    () => '<pre>\n' + word() + '\n</pre>',
    () => '<script>\nx\n</script>',
    () => '<custom-tag>\n\n' + word(),
    () => '&quot; &#x41; &#65; &bogus; &',
    () => 'line one\nline two\n---',
    () => 'a  \\\nb',
    () => '`` ` ``  ` a `  `\nmulti\nline`',
    () => '***strong em*** and **_mixed_** and *__x__*',
    () => '~~a ~~b~~ c~~ and ~~~three~~~',
    () => '$$a$$b and $$ $$ and $a$$b$',
    () => '',
    () => '   ',
  ];
  const notes = [];
  for (let n = 0; n < count; n++) {
    const blocks = Array.from({ length: 1 + Math.floor(rand() * 6) }, () => pick(BLOCK)());
    let text = blocks.join(pick(['\n\n', '\n', '\n\n\n']));
    if (rand() < 0.15) text = '---\ntitle: ' + word() + '\ntags: [a, b]\n---\n' + text;
    if (rand() < 0.15) text = text.replace(/\n/g, '\r\n');
    if (rand() < 0.05) text = text.replace(/\n/g, '\r');
    if (rand() < 0.1) text += '\n';
    notes.push(text);
  }
  return notes;
}

const EDGES = [
  '',
  '**',
  '[[]]',
  '$$',
  '$',
  '```',
  '```js',
  '~~~\n',
  '- [ ]',
  '- [ ] ',
  '- [x] done',
  '>',
  '#',
  '|',
  '\\',
  '***',
  '[]()',
  '![]()',
  '<',
  '\u0000',
  'a\u0000b',
  '\r\n\r\n',
  '# Heading\r\n\r\ntext\r\nmore',
  '---\ntitle: x\n---\n# After front matter\n\ntext',
  '---\nnot: closed\n# heading',
  '# Plan **now**',
  'Times on the ridge loop.\n\n| Day | Note |\n| :-- | --: |\n| Mon | ![ridge](ridge.png) |',
  'emoji flush 🎉*a*🎉 and *🎉a*b and a*🎉*b',
  '*emphasis*🎉 and 🎉*emphasis*',
];

function main() {
  const notesApp = process.argv[2] || path.join(require('os').homedir(), 'notes-app');
  const count = Number(process.argv[3] || 800);
  const seedValue = Number(process.argv[4] || 20261223);
  const { commit: source, shared, load } = notesAppSource(notesApp, ['src/shared', 'src/editor', 'scripts']);
  checkWikiRuleCopy(wikiRuleText(notesApp));
  const md = makeParser(notesApp, shared);
  const { splitFrontMatter } = load(path.join('shared', 'front-matter.mts'));
  const { seed, SCENES } = require(path.join(notesApp, 'scripts', 'shots.js'));
  const samples = seed(Date.UTC(2026, 11, 1)).notes.map((n) => n.body);
  for (const scene of Object.values(SCENES)) samples.push(...Object.values(scene.bodies || {}));
  const texts = [...EDGES.map((t) => ['edge', t]), ...samples.map((t) => ['sample', t]), ...randomNotes(count, seedValue).map((t) => ['random', t])];
  const cases = texts.map(([kind, text]) => {
    const { front, body } = splitFrontMatter(text);
    return { kind, text, front: Buffer.byteLength(front), blocks: record(md.parse(body, {})) };
  });
  console.log('wrote', writeFixture('markdown.json', wellFormed({ source, cases }), process.argv[5]), cases.length, 'cases');
}

if (require.main === module) main();

module.exports = { EDGES, WIKI_RULE_COPY, checkWikiRuleCopy, makeParser, randomNotes, wikiRuleText };
