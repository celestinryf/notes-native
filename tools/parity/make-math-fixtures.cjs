'use strict';
const crypto = require('crypto');
const fs = require('fs');
const path = require('path');
const vm = require('vm');
const { notesAppSource, seeded, wellFormed, writeFixture } = require('./source.cjs');

const TREE_FILE = path.join(__dirname, '..', '..', 'crates', 'notes-core', 'assets', 'katex', 'tree.js');

function loadEngine(files) {
  const context = vm.createContext({});
  for (const file of files) vm.runInContext(fs.readFileSync(file, 'utf8'), context, { filename: file });
  vm.runInContext(fs.readFileSync(TREE_FILE, 'utf8'), context, { filename: 'tree.js' });
  return context.notesMath;
}

const PIECES = [
  String.raw`\frac{a}{b}`, String.raw`\tfrac{1}{2}`, String.raw`\dfrac{x+1}{x-1}`, String.raw`\sqrt{2}`, String.raw`\sqrt[3]{x}`,
  String.raw`\sum_{i=1}^{n} i`, String.raw`\int_0^\infty e^{-x}\,dx`, String.raw`\prod_{k} k`, String.raw`\lim_{x \to 0} \frac{\sin x}{x}`,
  String.raw`\begin{pmatrix} a & b \\ c & d \end{pmatrix}`, String.raw`\begin{bmatrix} 1 & 0 \\ 0 & 1 \end{bmatrix}`, String.raw`\begin{cases} x & x > 0 \\ -x & \text{otherwise} \end{cases}`,
  String.raw`\left( \frac{a}{b} \right)`, String.raw`\left[ x \right]`, String.raw`\left\{ y \right\}`, String.raw`\bigl( z \bigr)`, String.raw`\lvert v \rvert`,
  String.raw`\hat{x}`, String.raw`\vec{v}`, String.raw`\bar{y}`, String.raw`\widehat{abc}`, String.raw`\overline{AB}`, String.raw`\tilde{n}`, String.raw`\dot{q}`,
  String.raw`\text{speed}`, String.raw`\mathrm{m/s}`, String.raw`\mathbf{F}`, String.raw`\mathcal{L}`, String.raw`\mathbb{R}`,
  String.raw`\ce{H2O}`, String.raw`\ce{CH4 + 2O2 -> CO2 + 2H2O}`, String.raw`\ce{Fe^{2+}}`, String.raw`\ce{A <=> B}`,
  String.raw`a\,b`, String.raw`a\;b`, String.raw`a\quad b`, String.raw`a\!b`, String.raw`x^2 + y^2 = z^2`, String.raw`\alpha + \beta \geq \gamma`,
  String.raw`e^{i\pi} + 1 = 0`, String.raw`\binom{n}{k}`, String.raw`\overbrace{a+b}^{n}`, String.raw`\underbrace{x+y}_{m}`, String.raw`\xrightarrow{f}`,
  String.raw`\color{red}{x}`, String.raw`\boxed{E = mc^2}`, String.raw`\cancel{x}`, String.raw`\not= 0`, String.raw`f'(x)`,
];

const FIXED = [
  ['', false], ['   ', true], [String.raw`\fracc{1}{2}`, false], [String.raw`\frac{1}{`, true], [String.raw`x^`, false], [String.raw`\left( x`, false],
  [String.raw`\begin{matrix} a & b`, true], [String.raw`\def\loop{\loop}\loop`, false], [String.raw`\href{https://example.com}{link}`, false],
  [String.raw`\url{https://example.com}`, false], [String.raw`\includegraphics{a.png}`, false], [String.raw`\htmlClass{x}{y}`, false],
  [String.raw`\rule{2em}{1em}`, false], [String.raw`\kern{100em} x`, true], [String.raw`\ce{->}`, false], [String.raw`\ce{H2O`, false],
  [String.raw`\mathrm{A}^{\mathrm{B}}_{\mathrm{C}}`, true], [String.raw`\sqrt{\sqrt{\sqrt{x}}}`, true], [String.raw`\frac{\frac{1}{2}}{\frac{3}{4}}`, true],
  [String.raw`\ce{A\bond{x}B}`, false], [String.raw`\ce{\bond{?}}`, true],
  ['\\frac{1}{'.repeat(12) + 'x' + '}'.repeat(12), true], ['\\sqrt{'.repeat(15) + 'x' + '}'.repeat(15), false],
  ['\uFEFF', false], ['x\uFEFF', false], ['\u0085', false], ['\u00A0x\u3000', true],
  ['\\left\uD83D\uDE00 x \\right)', false], ['\\fracc{1} ' + '\uD835\uDC65'.repeat(12), false],
  [String.raw`a \\ bb`, true], [String.raw`x \newline yy`, false],
  [String.raw`\begin{array}{c|c:c} a & b & c \\ \hline d & e & f \\ \hdashline g & h & i \end{array}`, true], [String.raw`\begin{array}{r} 1 \\ 22 \end{array}`, false],
  [String.raw`\colorbox{yellow}{x}`, false], [String.raw`\fcolorbox{red}{yellow}{x}`, true],
  [String.raw`\clap{x}y`, false], [String.raw`\llap{x}y`, false], [String.raw`\rlap{x}y`, false], [String.raw`\angl{n}`, false],
  [String.raw`\smash{y} + \phantom{x}y`, false], [String.raw`\left( \begin{matrix} 1 \\ 2 \\ 3 \\ 4 \end{matrix} \right)`, true],
  [String.raw`\underline{x} \cancel{xy} \bcancel{z} \xcancel{w} \sout{abc}`, false],
  [String.raw`\mathsf{A}\mathtt{B}\mathfrak{C}\mathscr{D}\mathit{E}`, false], [String.raw`\boldsymbol{x}\textbf{b}\textit{i}\textsf{s}\texttt{t}`, false],
  [String.raw`\Huge x \tiny y`, false], [String.raw`\big( \Big[ \bigg\{ \Bigg|`, true], [String.raw`\overset{!}{=} \raisebox{0.25em}{x} \operatorname{f}`, false],
  [String.raw`\sum\limits_{i=1}^{n} x_i`, false],
  [String.raw`\textcircled{a} \text{\yen} \mathsfit{w}`, false],
  [String.raw`\left\{ \rule{1pt}{6em} \right\|`, false],
  ['\u{1d504}\u{1d56c}\u{1d538}\u{1d5a0}\u{1d608}\u{1d5d4}\u{1d63c}', false],
  ['\\text{\u{1d504}\u{1d56c}\u{1d538}\u{1d49c}\u{1d5a0}\u{1d608}\u{1d5d4}\u{1d63c}}', false],
];

function codeSpanEnd(s, at) {
  let run = 0;
  while (s[at + run] === '`') run++;
  for (let i = at + run; i < s.length; i++) {
    if (s[i] !== '`') continue;
    let close = 0;
    while (s[i + close] === '`') close++;
    if (close === run) return i + close;
    i += close - 1;
  }
  return at + run;
}

function sampleFormulas(text, mathAt) {
  const found = [];
  let kept = '';
  let from = 0;
  for (let i = 0; i < text.length; i++) {
    const c = text[i];
    if (c === '`') { i = codeSpanEnd(text, i) - 1; continue; }
    if (c === '\\') {
      if (text[i + 1] === '$') { kept += text.slice(from, i); from = i + 1; }
      i++;
      continue;
    }
    const span = c === '$' ? mathAt(text, i) : null;
    if (!span) continue;
    kept += text.slice(from, i) + span.latex.replace(/\s+/g, ' ').trim();
    found.push([span.latex, span.display]);
    from = span.end;
    i = span.end - 1;
  }
  return { found, kept: kept + text.slice(from) };
}

const PAGE_PX = 16;

function inventory(layouts) {
  const classes = new Set();
  const styles = new Set();
  for (const laid of layouts) {
    for (const node of laid.nodes || []) {
      for (const name of node.classes || []) if (name) classes.add(name);
      for (const key of Object.keys(node.style || {})) styles.add(key);
    }
  }
  return { classes: [...classes].sort(), styles: [...styles].sort() };
}

const FACE_FAMILIES = ['KaTeX_Main', 'KaTeX_Math', 'KaTeX_AMS', 'KaTeX_Caligraphic', 'KaTeX_Fraktur', 'KaTeX_SansSerif', 'KaTeX_Script', 'KaTeX_Typewriter', 'KaTeX_Size1', 'KaTeX_Size2', 'KaTeX_Size3', 'KaTeX_Size4', 'Times New Roman'];

function measurePage() {
  const out = document.getElementById('out');
  const faceOf = (style) => [style.fontFamily.split(',')[0].trim().replace(/"/g, ''), style.fontWeight, style.fontStyle].join(' ');
  const faces = {};
  const faceMetrics = (style) => {
    const key = faceOf(style);
    if (!faces[key]) {
      const probe = document.createElement('span');
      probe.style.cssText = 'font-family:' + style.fontFamily + ';font-weight:' + style.fontWeight + ';font-style:' + style.fontStyle + ';font-size:100px;line-height:normal';
      probe.textContent = 'x';
      const mark = document.createElement('span');
      mark.style.cssText = 'display:inline-block;width:0;height:0';
      document.body.append(probe, mark);
      const box = probe.getBoundingClientRect();
      const baseline = mark.getBoundingClientRect().bottom;
      const line = document.createElement('div');
      line.style.cssText = 'line-height:1.2;font-family:' + style.fontFamily + ';font-weight:' + style.fontWeight + ';font-style:' + style.fontStyle + ';font-size:100px';
      const lineMark = document.createElement('span');
      lineMark.style.cssText = 'display:inline-block;width:0;height:0';
      line.append('x', lineMark);
      document.body.append(line);
      const lineBox = line.getBoundingClientRect();
      const lineBaseline = lineMark.getBoundingClientRect().bottom;
      faces[key] = { ascent: (baseline - box.top) / 100, descent: (box.bottom - baseline) / 100, strutAscent: (lineBaseline - lineBox.top) / 100, strutDescent: (lineBox.bottom - lineBaseline) / 100 };
      probe.remove();
      mark.remove();
      line.remove();
    }
    return faces[key];
  };
  const measure = (html) => {
    out.innerHTML = html;
    const root = out.querySelector('.katex-html') || out.firstElementChild;
    const mark = document.createElement('span');
    mark.style.cssText = 'display:inline-block;width:0;height:0';
    root.prepend(mark);
    const baseline = mark.getBoundingClientRect().bottom;
    const bases = [...root.querySelectorAll(':scope > .katex-base')];
    const left = bases.length ? Math.min(...bases.map((b) => b.getBoundingClientRect().left)) : root.getBoundingClientRect().left;
    const texts = [];
    const walker = document.createTreeWalker(root, NodeFilter.SHOW_TEXT);
    for (let node = walker.nextNode(); node; node = walker.nextNode()) if (node.data !== '') texts.push(node);
    const marks = texts.map((node) => {
      const at = document.createElement('span');
      at.style.cssText = 'display:inline-block;width:0;height:0';
      node.parentNode.insertBefore(at, node);
      return at;
    });
    const glyphs = texts.map((node, i) => {
      const range = document.createRange();
      range.selectNodeContents(node);
      const box = range.getBoundingClientRect();
      const style = getComputedStyle(node.parentElement);
      faceMetrics(style);
      return { text: node.data, face: faceOf(style), size: parseFloat(style.fontSize) / 16, x: (box.left - left) / 16, width: box.width / 16, y: (marks[i].getBoundingClientRect().bottom - baseline) / 16 };
    });
    marks.forEach((at) => at.remove());
    const boxes = [];
    const place = (kind, x, y, width, height) => boxes.push({ kind, x: (x - left) / 16, y: (y - baseline) / 16, width: width / 16, height: height / 16 });
    for (const svg of root.querySelectorAll('svg')) {
      const box = svg.getBoundingClientRect();
      place('svg', box.left, box.top, box.width, box.height);
    }
    for (const element of root.querySelectorAll('*')) {
      if (element.closest('svg')) continue;
      const style = getComputedStyle(element);
      const [top, right, bottom, leftSide] = ['Top', 'Right', 'Bottom', 'Left'].map((side) => (style['border' + side + 'Style'] === 'none' ? 0 : parseFloat(style['border' + side + 'Width'])));
      const fill = style.backgroundColor;
      if (fill && fill !== 'rgba(0, 0, 0, 0)' && fill !== 'transparent') {
        const area = element.getBoundingClientRect();
        place('fill', area.left, area.top, area.width, area.height);
      }
      if (!(top || right || bottom || leftSide)) continue;
      const box = element.getBoundingClientRect();
      if (top) place('rule', box.left, box.top, box.width, top);
      if (bottom) place('rule', box.left, box.bottom - bottom, box.width, bottom);
      if (leftSide) place('rule', box.left, box.top, leftSide, box.height);
      if (right) place('rule', box.right - right, box.top, right, box.height);
    }
    mark.remove();
    const rects = bases.map((b) => b.getBoundingClientRect());
    const extent = rects.length ? { width: (Math.max(...rects.map((r) => r.right)) - left) / 16, height: (baseline - Math.min(...rects.map((r) => r.top))) / 16, depth: (Math.max(...rects.map((r) => r.bottom)) - baseline) / 16 } : null;
    return { glyphs, boxes, extent };
  };
  return { measure, faces, faceMetrics };
}

async function measureInElectron(notesApp, katexDir, cases, options) {
  const { createRequire } = require('module');
  const fromApp = createRequire(path.join(notesApp, 'package.json'));
  const { _electron } = fromApp('playwright-core');
  const dir = fs.mkdtempSync(path.join(require('os').tmpdir(), 'math-layout-'));
  const dist = path.join(katexDir, 'dist');
  const href = (file) => 'file://' + path.join(dist, file).split(path.sep).join('/');
  fs.writeFileSync(path.join(dir, 'main.js'), "const { app, BrowserWindow } = require('electron');\napp.whenReady().then(() => new BrowserWindow({ width: 1600, height: 1000, show: false }).loadFile(process.env.MATH_PAGE));\n");
  fs.writeFileSync(path.join(dir, 'page.html'), '<!doctype html><html><head><meta charset="utf-8"><link rel="stylesheet" href="' + href('katex.min.css') + '"><script src="' + href('katex.min.js') + '"></script><script src="' + href('contrib/mhchem.min.js') + '"></script><style>body{margin:0;font-size:' + PAGE_PX + 'px}.katex{font-size:' + PAGE_PX + 'px}#out{white-space:nowrap;padding:20px}</style></head><body><div id="out"></div></body></html>');
  const app = await _electron.launch({ executablePath: fromApp('electron'), args: ['--force-device-scale-factor=1', path.join(dir, 'main.js')], env: { ...process.env, MATH_PAGE: path.join(dir, 'page.html') } });
  try {
    const page = await app.firstWindow();
    await page.waitForLoadState('load');
    const scale = await page.evaluate(async () => {
      await Promise.all([...document.fonts].map((face) => face.load()));
      return window.devicePixelRatio;
    });
    if (scale !== 1) throw new Error('the page draws at a device scale of ' + scale + ', not 1, so borders would snap differently');
    await page.evaluate('globalThis.measurePage = ' + measurePage.toString() + '; globalThis.measured = measurePage();');
    const glyphs = [];
    for (const [tex, display] of cases) {
      const measuredCase = await page.evaluate(([source, displayMode, opts]) => {
        let html;
        try {
          html = katex.renderToString(source, { ...opts, displayMode, output: 'html' });
        } catch {
          return null;
        }
        return globalThis.measured.measure(html);
      }, [tex, display, options]);
      glyphs.push(measuredCase);
    }
    const faces = await page.evaluate((families) => {
      for (const fontFamily of families) {
        for (const fontWeight of ['400', '700']) {
          for (const fontStyle of ['normal', 'italic']) globalThis.measured.faceMetrics({ fontFamily, fontWeight, fontStyle });
        }
      }
      return globalThis.measured.faces;
    }, FACE_FAMILIES);
    return { glyphs, faces };
  } finally {
    await app.close();
    fs.rmSync(dir, { recursive: true, force: true });
  }
}

const noteBodies = (shots) => [...shots.matchAll(/\bn\('[^']+', '[^']*', String\.raw`([\s\S]*?)`/g)].map((m) => m[1]);

async function main() {
  const notesApp = process.argv[2] || path.join(require('os').homedir(), 'notes-app');
  const { commit: source, shared } = notesAppSource(notesApp, ['src/shared', 'scripts/shots.js', 'package.json', 'pnpm-lock.yaml']);
  const { KATEX_OPTIONS, formulaErrorText, mathAt, mathAsText } = shared('math.mts');
  const katexDir = process.argv[4] || path.dirname(path.dirname(require.resolve('katex/dist/katex.min.js', { paths: [notesApp] })));
  const version = JSON.parse(fs.readFileSync(path.join(katexDir, 'package.json'), 'utf8')).version;
  const declared = JSON.parse(fs.readFileSync(path.join(notesApp, 'package.json'), 'utf8')).dependencies.katex;
  const locked = fs.readFileSync(path.join(notesApp, 'pnpm-lock.yaml'), 'utf8').includes('\n  katex@' + version + ':\n');
  if (version !== declared || !locked) throw new Error('the KaTeX in ' + katexDir + ' is ' + version + ', but notes-app declares ' + declared + (locked ? '' : ' and its lockfile has no katex@' + version));
  const files = { katex: path.join(katexDir, 'dist', 'katex.min.js'), mhchem: path.join(katexDir, 'dist', 'contrib', 'mhchem.min.js') };
  const sha256 = (file) => crypto.createHash('sha256').update(fs.readFileSync(file)).digest('hex');
  const engine = loadEngine([files.katex, files.mhchem]);
  const options = Object.fromEntries(Object.entries(KATEX_OPTIONS).filter(([key]) => key !== 'output'));
  const shots = fs.readFileSync(path.join(notesApp, 'scripts', 'shots.js'), 'utf8');
  const samples = noteBodies(shots).flatMap((body) => {
    const { found, kept } = sampleFormulas(body, mathAt);
    if (kept !== mathAsText(body, true)) throw new Error('the formula scan no longer reads a sample note the way notes-app does');
    return found;
  });

  const { rand, pick } = seeded(20261224);
  const generated = Array.from({ length: 48 }, () => {
    const parts = Array.from({ length: 1 + Math.floor(rand() * 3) }, () => pick(PIECES));
    return [parts.join(pick([' + ', ' = ', ' \\cdot ', ' '])), rand() < 0.5];
  });

  const all = [...PIECES.map((tex, i) => [tex, i % 3 === 0]), ...FIXED, ...samples, ...generated];
  const measured = await measureInElectron(notesApp, katexDir, all.map(([tex, display]) => [tex.trim(), display]), options);
  const cases = all.map(([tex, display], i) => {
    const trimmed = tex.trim();
    const layout = JSON.parse(engine.layout(trimmed, display, options));
    const message = trimmed ? engine.error(trimmed, options) : null;
    const found = measured.glyphs[i];
    return { tex, display, layout, message, mathError: message === null ? null : formulaErrorText(message), glyphs: found && found.glyphs, boxes: found && found.boxes, extent: found && found.extent };
  });

  const listed = inventory(cases.map((c) => c.layout));
  const out = writeFixture('math.json', wellFormed({
    source,
    katex: version,
    sha256: { katex: sha256(files.katex), mhchem: sha256(files.mhchem) },
    options: KATEX_OPTIONS,
    samples: samples.map(([tex]) => tex),
    layoutPx: PAGE_PX,
    faces: measured.faces,
    inventory: listed,
    cases,
  }), process.argv[3]);
  console.log(`wrote ${cases.length} cases (${samples.length} from the sample notes) to ${out}`);
  console.log(`classes (${listed.classes.length}): ${listed.classes.join(' ')}`);
  console.log(`style keys (${listed.styles.length}): ${listed.styles.join(' ')}`);
}

if (require.main === module) {
  main().catch((err) => {
    console.error(err);
    process.exit(1);
  });
}

module.exports = { sampleFormulas, noteBodies, loadEngine, inventory, PIECES, FIXED };
