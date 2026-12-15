'use strict';
const { notesAppSource, seeded, writeFixture } = require('./source.cjs');

const ZONES = ['America/Los_Angeles', 'Asia/Tokyo', 'Europe/London', 'Australia/Lord_Howe', 'Pacific/Kiritimati'];
process.env.TZ = ZONES[0];
const { commit: source, shared } = notesAppSource(process.argv[2]);
const H = shared('helpers.mts');
const locale = new Intl.DateTimeFormat().resolvedOptions().locale;
if (locale !== 'en-US') throw new Error('run with en-US as the default locale; got ' + locale);
const { rand, pick } = seeded(20261215);

const SECOND = 1000, MINUTE = 60 * SECOND, HOUR = 60 * MINUTE, DAY = 24 * HOUR;
const NOWS = [
  Date.UTC(2026, 9, 13, 19, 0),
  Date.UTC(2026, 0, 1, 8, 30),
  Date.UTC(2026, 11, 31, 23, 50),
  Date.UTC(2027, 0, 1, 0, 10),
  Date.UTC(2026, 2, 8, 9, 59),
  Date.UTC(2026, 10, 1, 8, 59),
  Date.UTC(2024, 1, 29, 12, 0),
];
const STEPS = [0, 1, 44, 45, 59, 60, 61].map((s) => s * SECOND)
  .concat([1, 59, 60, 61, 119].map((m) => m * MINUTE))
  .concat([1, 2, 23, 24, 25, 47, 48].map((h) => h * HOUR))
  .concat([1, 2, 6, 7, 8, 30, 200, 365, 366, 800].map((d) => d * DAY));

const when = [];
for (const zone of ZONES) {
  process.env.TZ = zone;
  for (const now of NOWS) {
    const offsets = STEPS.flatMap((s) => [s, -s]).concat(Array.from({ length: 30 }, () => Math.round((rand() - 0.5) * 900 * DAY)));
    for (const offset of offsets) {
      const ts = now - offset;
      when.push({ zone, now, ts, relativeTime: H.relativeTime(ts, now), formatWhen: H.formatWhen(ts, now) });
    }
  }
  for (const bad of [8.64e15 + 1, -8.64e15 - 1]) {
    when.push({ zone, now: NOWS[0], ts: bad, relativeTime: H.relativeTime(bad, NOWS[0]), formatWhen: H.formatWhen(bad, NOWS[0]) });
  }
}

const TITLES = ['apple', 'Apple', 'APPLE', 'éclair', 'eclair', 'Zebra', 'zebra', 'a b', 'ab', '10', '2', '', 'Ölfass', 'ox', 'résumé', 'resume', 'ß', 'ss', '日本', 'Ελληνικά', '#tag', '_x', 'x'];
const BODIES = ['', 'First line\nmore', '# Heading\nbody', '   '];
const sorts = Array.from({ length: 300 }, () => {
  const notes = Array.from({ length: 1 + Math.floor(rand() * 9) }, (_, i) => ({
    id: 'n' + i,
    title: rand() < 0.2 ? '' : pick(TITLES),
    body: pick(BODIES),
    pinned: rand() < 0.25,
    createdAt: Math.floor(rand() * 5),
    updatedAt: Math.floor(rand() * 5),
  }));
  const order = (key) => H.sortNotes(notes, key).map((n) => n.id);
  return { notes, updated: order('updated'), created: order('created'), title: order('title'), bogus: order('bogus') };
});

const LOCALES = ['en-US', 'en-GB', 'en-CA', 'en-AU', 'fr-FR', 'de-DE', 'es-ES', 'es-AR', 'it-IT', 'nl-NL', 'pt-BR', 'ja-JP', 'zh-CN', 'ko-KR', 'ru-RU', 'ar-EG', 'he-IL', 'hi-IN', 'tr-TR', 'pl-PL', 'th-TH', 'ja-JP-u-ca-japanese', 'zh-TW-u-ca-roc', 'en-US-u-ca-buddhist'];
const inYear = (year) => { const d = new Date(Date.UTC(2000, 5, 1, 9, 30)); d.setUTCFullYear(year); return d; };
const SAMPLE_DATES = [new Date(Date.UTC(2026, 8, 1, 16, 5)), new Date(Date.UTC(2025, 0, 31, 4, 45)), inYear(-1), inYear(0), inYear(77), inYear(999)];
const STYLES = {
  monthDay: { month: 'short', day: 'numeric' },
  fullDate: { year: 'numeric', month: 'short', day: 'numeric' },
  weekdayMonthDay: { weekday: 'short', month: 'short', day: 'numeric' },
  clock: { hour: '2-digit', minute: '2-digit' },
};
const locales = LOCALES.map((tag) => ({
  tag,
  formats: SAMPLE_DATES.map((d) => Object.fromEntries(Object.entries(STYLES).map(([name, options]) => [name, new Intl.DateTimeFormat(tag, { ...options, timeZone: 'UTC' }).format(d)]))),
}));

const out = writeFixture('dates.json', { source, node: process.versions.node, icu: process.versions.icu, cldr: process.versions.cldr, locale, when, sorts, sampleDates: SAMPLE_DATES.map((d) => d.getTime()), locales }, process.argv[3]);
console.log('wrote ' + when.length + ' times, ' + sorts.length + ' sorts and ' + locales.length + ' locales from notes-app ' + source + ' to ' + out);
