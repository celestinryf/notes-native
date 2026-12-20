'use strict';
const fs = require('fs');
const path = require('path');
const { notesAppSource, seeded, writeFixture } = require('./source.cjs');

const notesApp = process.argv[2];
const { commit: source, load } = notesAppSource(notesApp, ['src']);
const { TOKENS, contrast } = load('shared/themes.mts');
const root = notesApp || path.join(require('os').homedir(), 'notes-app');
const css = fs.readFileSync(path.join(root, 'src', 'renderer', 'styles.css'), 'utf8');
const main = fs.readFileSync(path.join(root, 'src', 'main.mts'), 'utf8');

function block(selector) {
  const start = css.indexOf(selector + ' {');
  if (start < 0) throw new Error('styles.css has no ' + selector + ' block');
  const body = css.slice(css.indexOf('{', start) + 1, css.indexOf('\n}', start));
  const props = {};
  for (const decl of body.split(';')) {
    const m = /^\s*(--[\w-]+)\s*:\s*([\s\S]+?)\s*$/.exec(decl);
    if (m) props[m[1]] = m[2];
  }
  return props;
}

const light = block(':root');
const dark = Object.assign({}, light, block(':root[data-theme="dark"]'));

function resolve(props, value) {
  return value.replace(/var\((--[\w-]+)\)/g, (_, name) => {
    if (!(name in props)) throw new Error('unknown token ' + name);
    return resolve(props, props[name]);
  });
}

function color(text) {
  let m;
  if (text === 'transparent') return [0, 0, 0, 0];
  if ((m = /^#([0-9a-f]{6})$/i.exec(text))) return [0, 2, 4].map((i) => parseInt(m[1].slice(i, i + 2), 16)).concat(1);
  if ((m = /^rgba\((\d+),\s*(\d+),\s*(\d+),\s*([\d.]+)\)$/.exec(text))) return m.slice(1).map(Number);
  if ((m = /^color-mix\(in srgb, (.+) (\d+)%, transparent\)$/.exec(text))) {
    const [r, g, b, a] = color(m[1]);
    return [r, g, b, (a * Number(m[2])) / 100];
  }
  throw new Error('not a colour: ' + text);
}

const COLORS = [...TOKENS.filter((t) => t !== 'float-shadow'), 'diff-add', 'diff-del'];
const SIZES = ['t-xs', 't-sm', 't-md', 't-lg', 't-xl', 's1', 's2', 's3', 's4', 's5', 's6', 's7', 'r-xs', 'r-sm', 'r-md', 'control-h', 'row-h', 'tab-min'];

const theme = (props) => ({
  colors: Object.fromEntries(COLORS.map((name) => [name, color(resolve(props, props['--' + name]))])),
  floatShadow: resolve(props, props['--float-shadow']),
});

function px(text) {
  const m = /^(\d+)px$/.exec(text);
  if (!m) throw new Error('not a pixel size: ' + text);
  return Number(m[1]);
}

const titleBar = /const TITLE_BAR_H = (\d+);/.exec(main);
if (!titleBar) throw new Error('src/main.mts has no TITLE_BAR_H');

const { rand } = seeded(20261228);
const hex = () => '#' + Math.floor(rand() * 0x1000000).toString(16).padStart(6, '0');
const pairs = Array.from({ length: 400 }, () => {
  const a = hex();
  const b = hex();
  return [a, b, contrast(a, b)];
});
pairs.push(['#000000', '#ffffff', contrast('#000000', '#ffffff')], ['#777777', '#777777', contrast('#777777', '#777777')]);

const out = writeFixture('theme.json', {
  source,
  tokens: TOKENS,
  light: theme(light),
  dark: theme(dark),
  sizes: Object.fromEntries(SIZES.map((name) => [name, px(resolve(light, light['--' + name]))])),
  band: Number(titleBar[1]) + 1,
  contrast: pairs,
}, path.join(__dirname, '..', '..', 'crates', 'notes-app', 'tests', 'fixtures', 'theme.json'));
console.log('wrote ' + out + ' from notes-app ' + source);
