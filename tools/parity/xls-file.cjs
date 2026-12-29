'use strict';

const SECTOR = 512;
const END = 0xfffffffe;
const FREE = 0xffffffff;
const FAT_SECTOR = 0xfffffffd;

const u16 = (...n) => { const b = Buffer.alloc(n.length * 2); n.forEach((v, i) => b.writeUInt16LE(v, i * 2)); return b; };
const u32 = (...n) => { const b = Buffer.alloc(n.length * 4); n.forEach((v, i) => b.writeUInt32LE(v >>> 0, i * 4)); return b; };
const f64 = (n) => { const b = Buffer.alloc(8); b.writeDoubleLE(n); return b; };
const record = (type, ...parts) => { const data = Buffer.concat(parts); return Buffer.concat([u16(type, data.length), data]); };
const unicode = (s) => Buffer.concat([u16(s.length), Buffer.from([1]), Buffer.from(s, 'utf16le')]);
const shortUnicode = (s) => Buffer.concat([Buffer.from([s.length, 1]), Buffer.from(s, 'utf16le')]);
const begin = (kind) => record(0x809, u16(0x600, kind, 0x0dbb, 0x07cc), u32(0, 0x06));
const finish = () => record(0x0a);

const FORMATS = [0, 14, 22];

function cellRecord({ row, column, value, format }) {
  const at = u16(row, column, 15 + FORMATS.indexOf(format || 0));
  if (typeof value === 'number') return record(0x203, at, f64(value));
  if (typeof value === 'boolean') return record(0x205, at, Buffer.from([value ? 1 : 0, 0]));
  return record(0x204, at, unicode(value));
}

function globals(names, offsets) {
  const font = record(0x31, u16(200, 0, 0x7fff, 400, 0), Buffer.from([0, 0, 0, 0]), shortUnicode('Arial'));
  const style = (format) => record(0xe0, u16(0, format, 0xfff5, 0x20), Buffer.alloc(12));
  const cell = (format) => record(0xe0, u16(0, format, 0x01, 0x20), Buffer.alloc(12));
  return Buffer.concat([
    begin(5),
    record(0x42, u16(1200)),
    record(0x22, u16(0)),
    ...Array.from({ length: 5 }, () => font),
    ...Array.from({ length: 15 }, () => style(0)),
    ...FORMATS.map(cell),
    ...names.map((name, i) => record(0x85, u32(offsets[i]), u16(0), shortUnicode(name))),
    finish(),
  ]);
}

function sheetStream(cells) {
  const rows = Math.max(0, ...cells.map((c) => c.row + 1));
  const columns = Math.max(0, ...cells.map((c) => c.column + 1));
  return Buffer.concat([begin(0x10), record(0x200, u32(0, rows), u16(0, columns, 0)), ...cells.map(cellRecord), finish()]);
}

function workbookStream(sheets) {
  const names = sheets.map((s) => s.name);
  const bodies = sheets.map((s) => sheetStream(s.cells));
  let at = globals(names, names.map(() => 0)).length;
  const offsets = bodies.map((b) => { const here = at; at += b.length; return here; });
  return Buffer.concat([globals(names, offsets), ...bodies]);
}

function directoryEntry(name, type, { child = FREE, start = 0, size = 0 } = {}) {
  const entry = Buffer.alloc(128);
  if (name) {
    entry.write(name, 0, 'utf16le');
    entry.writeUInt16LE((name.length + 1) * 2, 64);
  }
  entry[66] = type;
  entry[67] = 1;
  u32(FREE, FREE, child).copy(entry, 68);
  u32(start, size).copy(entry, 116);
  return entry;
}

function compoundFile(streamName, stream) {
  const size = Math.max(stream.length, 4096);
  const body = Buffer.concat([stream, Buffer.alloc(Math.ceil(size / SECTOR) * SECTOR - stream.length)]);
  const bodySectors = body.length / SECTOR;
  const fatSectors = Math.ceil((bodySectors + 2) / (SECTOR / 4 - 1)) + 1;
  const directoryAt = fatSectors;
  const bodyAt = fatSectors + 1;
  const fat = [];
  for (let i = 0; i < fatSectors; i++) fat.push(FAT_SECTOR);
  fat.push(END);
  for (let i = 0; i < bodySectors; i++) fat.push(i + 1 < bodySectors ? bodyAt + i + 1 : END);
  while (fat.length < (fatSectors * SECTOR) / 4) fat.push(FREE);
  const header = Buffer.concat([
    Buffer.from('d0cf11e0a1b11ae1', 'hex'),
    Buffer.alloc(16),
    u16(0x3e, 3, 0xfffe, 9, 6, 0, 0, 0),
    u32(0, fatSectors, directoryAt, 0, 4096, END, 0, END, 0),
    u32(...Array.from({ length: 109 }, (_, i) => (i < fatSectors ? i : FREE))),
  ]);
  const directory = Buffer.concat([
    directoryEntry('Root Entry', 5, { child: 1, start: END }),
    directoryEntry(streamName, 2, { start: bodyAt, size }),
    directoryEntry('', 0),
    directoryEntry('', 0),
  ]);
  return Buffer.concat([header, u32(...fat), directory, body]);
}

const xlsFile = (sheets) => compoundFile('Workbook', workbookStream(sheets));

module.exports = { xlsFile };
