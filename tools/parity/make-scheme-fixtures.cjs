'use strict';
const { notesAppSource, seeded, writeFixture } = require('./source.cjs');

const { commit: source, shared } = notesAppSource(process.argv[2]);
const T = shared('themes.mts');

const { rand, pick } = seeded(20261223);
const hex = () => '#' + Math.floor(rand() * 0x1000000).toString(16).padStart(6, '0');
const randomSeed = () => ({ background: hex(), text: hex(), accent: hex() });

const premade = Object.keys(T.SCHEMES).filter((id) => !T.SCHEMES[id].builtIn);
const schemes = Object.keys(T.SCHEMES).map((id) => {
  const s = T.SCHEMES[id];
  return s.builtIn ? { id, name: s.name, builtIn: true } : { id, name: s.name, light: s.light, dark: s.dark };
});

const derived = [];
for (const id of premade) for (const mode of ['light', 'dark']) derived.push({ seed: T.SCHEMES[id][mode], tokens: T.derive(T.SCHEMES[id][mode]) });
for (const mode of ['light', 'dark']) derived.push({ seed: T.BUILT_IN_SEEDS[mode], tokens: T.derive(T.BUILT_IN_SEEDS[mode]) });
const edges = ['#000000', '#ffffff', '#777777', '#808080', '#7f7f7f', '#f47b3e', '#ff0000', '#00ff00', '#0000ff'];
for (const background of edges) for (const text of edges) { const seed = { background, text, accent: pick(edges) }; derived.push({ seed, tokens: T.derive(seed) }); }
for (let i = 0; i < 300; i++) { const seed = randomSeed(); derived.push({ seed, tokens: T.derive(seed) }); }

const customs = [
  null,
  { light: randomSeed() },
  { dark: randomSeed() },
  { light: randomSeed(), dark: randomSeed() },
  { light: { background: '#f2f5f7', text: '#1b2530', accent: '#2b6cb0' }, dark: { background: '#141a21', text: '#e3e9ef', accent: '#5b9bd5' } },
];
const ids = Object.keys(T.SCHEMES).concat(['custom', 'dracula', '']);
const modes = ['light', 'dark', 'sideways'];

const resolved = [];
const windows = [];
const seeds = [];
const swatches = [];
for (const id of ids) {
  for (const customColors of customs) {
    for (const mode of modes) {
      seeds.push({ id, customColors, mode, seed: T.seedsOf(id, customColors, mode) });
      swatches.push({ id, customColors, mode, swatch: T.swatch(id, customColors, mode) });
    }
    for (const mode of ['light', 'dark']) {
      const settings = { colorScheme: id, customColors };
      resolved.push({ settings, mode, tokens: T.resolve(settings, mode) });
      windows.push({ settings, mode, colors: T.windowColors(settings, mode) });
    }
  }
}

const rawCustoms = [
  null, 'nope', 7, [], {},
  { light: { background: '#FFFFFF', text: '#000000', accent: '#FF0000' }, dark: { background: '#000' } },
  { dark: { background: '#000' } },
  { light: { background: '#abcdef', text: '#123456', accent: '#ABCDEF' } },
  { light: { background: 'abcdef', text: '#123456', accent: '#abcdef' } },
  { light: { background: '#abcdeg', text: '#123456', accent: '#abcdef' }, dark: { background: '#101010', text: '#eeeeee', accent: '#ff8800' } },
  { light: { background: '#abc', text: '#123456', accent: '#abcdef' } },
  { light: { background: '#abcdef1', text: '#123456', accent: '#abcdef' } },
  { light: { background: 1, text: '#123456', accent: '#abcdef' } },
  { light: null, dark: 'x' },
];
const cleaned = rawCustoms.map((input) => ({ input, output: T.cleanCustom(input) }));
const schemeIds = ids.concat(['__proto__', 'toString', 'Notes', 'CUSTOM']).map((id) => [id, T.cleanSchemeId(id, null), T.cleanSchemeId(id, customs[1])]);

const out = writeFixture('themes.json', {
  source,
  builtIn: T.BUILT_IN,
  custom: T.CUSTOM,
  tokens: T.TOKENS,
  builtInSeeds: T.BUILT_IN_SEEDS,
  schemes,
  derived,
  resolved,
  windows,
  seeds,
  swatches,
  cleaned,
  customs,
  schemeIds,
});
console.log('wrote ' + out + ' from notes-app ' + source);
