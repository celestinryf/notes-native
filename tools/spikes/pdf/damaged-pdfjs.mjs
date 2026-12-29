import { readdirSync } from 'node:fs';
import { join } from 'node:path';
import { draw, open } from './pdfjs.mjs';

const folder = process.argv[2];
const [step, lanes] = [Number(process.argv[3] ?? 0), Number(process.argv[4] ?? 1)];
const LONGEST = 20000;

async function tryFile(name) {
  const doc = await open(join(folder, name));
  const size = (await doc.getPage(1)).getViewport({ scale: 1 });
  if (size.width * size.height > 100_000_000) return { pages: doc.numPages, error: 'page too large for this program' };
  const canvas = await draw(doc, 1, 100);
  const { data } = canvas.getContext('2d').getImageData(0, 0, canvas.width, canvas.height);
  let marked = 0;
  for (let i = 0; i < data.length; i += 4) if (data[i] < 200 || data[i + 1] < 200 || data[i + 2] < 200) marked += 1;
  return { pages: doc.numPages, ink: marked / (data.length / 4) };
}

for (const name of readdirSync(folder).sort().filter((_, index) => index % lanes === step)) {
  const late = new Promise((_, reject) => { setTimeout(() => reject(new Error('stopped after 20 s')), LONGEST).unref(); });
  const found = await Promise.race([tryFile(name), late]).catch((error) => ({ error: String(error.message ?? error).slice(0, 80) }));
  console.log(JSON.stringify({ name, ...found }));
}
process.exit(0);
