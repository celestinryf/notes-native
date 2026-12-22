'use strict';
const { notesAppSource, seeded, wellFormed, writeFixture } = require('./source.cjs');

const TITLES = [
  'New note', 'New tab', 'Close this tab', 'Filter the note list', 'Hide the sidebar', 'Show the note list', 'Command palette', 'All notes', 'Pinned', 'Reminders', 'Trash',
  'Folder: Plans', 'Book: Recipes', 'Tag: #work', 'Switch to dark', 'Zoom in', 'Actual size', 'Settings…', 'Sync now', 'Show the tips again', 'Export all notes…',
];
const KEYWORDS = ['', '', 'search notes title text tags', 'auto hide float compact zen', 'commands search everything', 'theme dark light mode', 'zoom 100% reset text size', 'git push pull github backup'];
const WORDS = ['plan', 'Plan', 'planning', 'Q4', 'meeting', 'notes', 'café', 'Résumé', 'tab', 'list', 'side', 'bar', 'dark', 'zoom', 'Sam', 'groceries', 'ideas', 'draft', 'été', 'ÉTÉ', 'naïve', '日本', 'x', 'trip'];
const QUERY_BITS = ['', '>', '> ', ' >', '  >  ', 'p', 'pl', 'plan', 'PLAN', 'new', 'new t', 'tab', 'cl', 'clt', 'nt', 'hide', 'side', 'list', 'fil', 'zoom', 'sw d', 'café', 'cafe', 'é', 'sam', 'q4', 'draft', '日本', 'x', 'xyz', 'tr', 'trash', ' ', '\t', '\u00a0', 'ideas plan', 'a', 'e'];

const SEED = 20261223;

function paletteCases(palette, seed = SEED, count = 800) {
  const { rand, pick } = seeded(seed);
  const sentence = (n) => Array.from({ length: n }, () => pick(WORDS)).join(' ');
  const commandsFor = () => Array.from({ length: Math.floor(rand() * 18) }, (_, i) => ({ id: 'c' + i, title: rand() < 0.7 ? pick(TITLES) : sentence(1 + Math.floor(rand() * 3)), keywords: pick(KEYWORDS) }));
  const notesFor = () => Array.from({ length: Math.floor(rand() * 20) }, (_, i) => ({ id: 'n' + i, title: sentence(1 + Math.floor(rand() * 4)), body: sentence(Math.floor(rand() * 8)), locked: rand() < 0.15 }));
  const queryFor = () => {
    const r = rand();
    if (r < 0.15) return pick(QUERY_BITS);
    if (r < 0.3) return pick(['', '>', ' > ']) + pick(QUERY_BITS);
    if (r < 0.45) return pick(TITLES).slice(0, 1 + Math.floor(rand() * 6));
    if (r < 0.6) return pick(WORDS).slice(0, 1 + Math.floor(rand() * 5));
    return pick(QUERY_BITS) + pick(['', ' ', '  ']) + pick(QUERY_BITS);
  };
  const cases = [];
  for (let i = 0; i < count; i++) {
    const commands = commandsFor();
    const notes = rand() < 0.1 ? null : notesFor();
    const query = queryFor();
    const items = notes && notes.map((n) => ({ ...n, matches: (q) => bodyMatch(n, q) }));
    const ranked = palette.rank(query, commands, items).map((it) => it.id);
    cases.push({ query, queryOf: palette.queryOf(query), commands, notes, ranked });
  }
  return cases;
}

const bodyMatch = (n, q) => !n.locked && n.body.toLowerCase().includes(q.toLowerCase());

if (require.main === module) {
  const { commit: source, load } = notesAppSource(process.argv[2], ['src/shared', 'src/renderer']);
  const { NotesPalette } = load('renderer/palette.ts');
  console.log('wrote', writeFixture('palette.json', wellFormed({ source, cases: paletteCases(NotesPalette) })));
}

module.exports = { paletteCases, bodyMatch };
