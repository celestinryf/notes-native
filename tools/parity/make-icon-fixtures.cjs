'use strict';
const path = require('path');
const { notesAppSource, writeFixture } = require('./source.cjs');

const { commit: source, load } = notesAppSource(process.argv[2], ['src/icon.mts']);
const { drawIconBitmap } = load('icon.mts');
const SIZES = [1, 2, 7, 16, 22, 24, 32, 44, 48, 64];
const bitmaps = Object.fromEntries(SIZES.map((size) => [size, Buffer.from(drawIconBitmap(size)).toString('base64')]));
const out = writeFixture('icon.json', { source, bitmaps }, path.join(__dirname, '..', '..', 'crates', 'notes-app', 'tests', 'fixtures', 'icon.json'));
console.log('wrote', out);
