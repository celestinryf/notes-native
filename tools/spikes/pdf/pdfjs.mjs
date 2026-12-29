import { mkdirSync, readFileSync, writeFileSync } from 'node:fs';
import { basename, dirname, join } from 'node:path';
import { createRequire } from 'node:module';
import { createCanvas } from '@napi-rs/canvas';
import * as pdfjs from 'pdfjs-dist/legacy/build/pdf.mjs';

const root = dirname(createRequire(import.meta.url).resolve('pdfjs-dist/package.json'));

export async function open(file, password) {
  return pdfjs.getDocument({
    data: new Uint8Array(readFileSync(file)),
    password,
    cMapUrl: `${root}/cmaps/`,
    cMapPacked: true,
    standardFontDataUrl: `${root}/standard_fonts/`,
    wasmUrl: `${root}/wasm/`,
    iccUrl: `${root}/iccs/`,
    verbosity: 0,
  }).promise;
}

export async function draw(doc, number, percent) {
  const page = await doc.getPage(number);
  const viewport = page.getViewport({ scale: ((96 / 72) * percent) / 100 });
  const canvas = createCanvas(Math.max(1, Math.floor(viewport.width)), Math.max(1, Math.floor(viewport.height)));
  const canvasContext = canvas.getContext('2d');
  canvasContext.fillStyle = 'white';
  canvasContext.fillRect(0, 0, canvas.width, canvas.height);
  await page.render({ canvas, canvasContext, viewport, annotationMode: pdfjs.AnnotationMode.ENABLE }).promise;
  return canvas;
}

export async function drawFile(file, percent, folder, password) {
  mkdirSync(folder, { recursive: true });
  const doc = await open(file, password);
  const pages = Math.min(3, doc.numPages);
  for (let number = 1; number <= pages; number += 1) {
    const canvas = await draw(doc, number, percent);
    writeFileSync(join(folder, `${basename(file, '.pdf')}-${number}-pdfjs.png`), canvas.toBuffer('image/png'));
  }
  await doc.loadingTask.destroy();
}
