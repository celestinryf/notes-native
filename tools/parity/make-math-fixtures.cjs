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

const noteBodies = (shots) => [...shots.matchAll(/\bn\('[^']+', '[^']*', String\.raw`([\s\S]*?)`/g)].map((m) => m[1]);

function main() {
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
  const cases = all.map(([tex, display]) => {
    const trimmed = tex.trim();
    const layout = JSON.parse(engine.layout(trimmed, display, options));
    const message = trimmed ? engine.error(trimmed, options) : null;
    return { tex, display, layout, message, mathError: message === null ? null : formulaErrorText(message) };
  });

  const out = writeFixture('math.json', wellFormed({
    source,
    katex: version,
    sha256: { katex: sha256(files.katex), mhchem: sha256(files.mhchem) },
    options: KATEX_OPTIONS,
    samples: samples.map(([tex]) => tex),
    cases,
  }), process.argv[3]);
  console.log(`wrote ${cases.length} cases (${samples.length} from the sample notes) to ${out}`);
}

if (require.main === module) main();

module.exports = { sampleFormulas, noteBodies, loadEngine, PIECES, FIXED };
