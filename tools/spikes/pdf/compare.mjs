import { spawnSync } from 'node:child_process';
import { existsSync, mkdirSync, readdirSync, rmSync, writeFileSync } from 'node:fs';
import { basename, join } from 'node:path';
import { createCanvas, loadImage } from '@napi-rs/canvas';
import { drawFile } from './pdfjs.mjs';

const [files, out, percent = '100'] = process.argv.slice(2);
const program = 'target/release/pdf-spike';
const LIBRARIES = ['hayro', 'pdfium'];
const LIMIT = 32;
if (!process.env.PDFIUM_DIR) throw new Error('set PDFIUM_DIR to the folder of the PDFium library');
mkdirSync(out, { recursive: true });

async function grey(path, width, height) {
  const image = await loadImage(path);
  const canvas = createCanvas(width, height);
  const context = canvas.getContext('2d');
  context.drawImage(image, 0, 0);
  const { data } = context.getImageData(0, 0, width, height);
  const flat = [new Float32Array(width * height), new Float32Array(width * height), new Float32Array(width * height)];
  for (let i = 0; i < width * height; i += 1) for (let c = 0; c < 3; c += 1) flat[c][i] = data[i * 4 + c];
  return flat.map((channel) => blur(channel, width, height));
}

function blurLine(from, to, start, step, length) {
  let sum = 0;
  let count = 0;
  for (let at = -2; at < length; at += 1) {
    if (at + 2 < length) {
      sum += from[start + (at + 2) * step];
      count += 1;
    }
    if (at - 3 >= 0) {
      sum -= from[start + (at - 3) * step];
      count -= 1;
    }
    if (at >= 0) to[start + at * step] = sum / count;
  }
}

function blur(from, width, height) {
  const across = new Float32Array(from.length);
  const to = new Float32Array(from.length);
  for (let y = 0; y < height; y += 1) blurLine(from, across, y * width, 1, width);
  for (let x = 0; x < width; x += 1) blurLine(across, to, x, width, height);
  return to;
}

async function difference(ours, theirs) {
  const [a, b] = [await loadImage(ours), await loadImage(theirs)];
  const [width, height] = [Math.min(a.width, b.width), Math.min(a.height, b.height)];
  if (Math.abs(a.width - b.width) > 2 || Math.abs(a.height - b.height) > 2) return { size: `${a.width}x${a.height} against ${b.width}x${b.height}`, share: 1 };
  const [left, right] = [await grey(ours, width, height), await grey(theirs, width, height)];
  let differs = 0;
  for (let i = 0; i < width * height; i += 1) {
    if (left.some((channel, c) => Math.abs(channel[i] - right[c][i]) > LIMIT)) differs += 1;
  }
  return { share: differs / (width * height) };
}

const results = {};
for (const file of readdirSync(files).filter((name) => name.endsWith('.pdf')).sort()) {
  const path = join(files, file);
  const name = basename(file, '.pdf');
  const password = name.startsWith('password') ? ['notes'] : [];
  results[name] = {};
  for (const who of [...LIBRARIES, 'pdfjs']) for (let page = 1; page <= 3; page += 1) rmSync(join(out, `${name}-${page}-${who}.png`), { force: true });
  try {
    await drawFile(path, Number(percent), out, password[0]);
  } catch (error) {
    results[name].pdfjs = String(error.message ?? error).slice(0, 90);
  }
  for (const library of LIBRARIES) {
    const run = spawnSync(program, ['draw', library, path, percent, out, ...password], { encoding: 'utf8', timeout: 20000 });
    if (run.status !== 0) results[name][library] = { failed: run.signal ?? run.stderr.trim().split('\n').at(-1).slice(0, 90) };
    for (let page = 1; page <= 3; page += 1) {
      const [ours, theirs] = [library, 'pdfjs'].map((who) => join(out, `${name}-${page}-${who}.png`));
      if (existsSync(ours) !== existsSync(theirs)) results[name][`${library} ${page}`] = existsSync(ours) ? 'only the library drew it' : 'only pdf.js drew it';
      if (!existsSync(ours) || !existsSync(theirs)) continue;
      const found = await difference(ours, theirs);
      results[name][`${library} ${page}`] = found.size ?? `${(found.share * 100).toFixed(2)}%`;
    }
  }
  console.log(name, JSON.stringify(results[name]));
}
writeFileSync(join(out, 'differences.json'), `${JSON.stringify(results, null, 2)}\n`);
