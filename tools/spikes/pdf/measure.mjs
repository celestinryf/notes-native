import { spawn } from 'node:child_process';
import { mkdirSync, readdirSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';

const [files, out, part = 'all'] = process.argv.slice(2);
const program = 'target/release/pdf-spike';
const LIBRARIES = ['hayro', 'pdfium'];
const TIME_LIMIT = 20000;
const MEMORY_LIMIT = 6 * 1024 ** 3;
if (!process.env.PDFIUM_DIR) throw new Error('set PDFIUM_DIR to the folder of the PDFium library');
mkdirSync(out, { recursive: true });

const REUSED_MEMORY = { GLIBC_TUNABLES: 'glibc.malloc.mmap_threshold=1073741824:glibc.malloc.trim_threshold=4294967296:glibc.malloc.top_pad=268435456' };

function run(args, limit = TIME_LIMIT, env = {}) {
  return new Promise((resolve) => {
    const start = performance.now();
    const child = spawn('prlimit', [`--as=${MEMORY_LIMIT}`, '--core=0', program, ...args], { stdio: ['ignore', 'pipe', 'pipe'], env: { ...process.env, ...env } });
    let text = '';
    let errors = '';
    let late = false;
    const timer = setTimeout(() => {
      late = true;
      child.kill('SIGKILL');
    }, limit);
    child.stdout.on('data', (chunk) => { text += chunk; });
    child.stderr.on('data', (chunk) => { errors += chunk; });
    child.on('close', (status, signal) => {
      clearTimeout(timer);
      const lines = text.trim().split('\n').filter((line) => line.startsWith('{')).map((line) => JSON.parse(line));
      const crash = late ? `stopped after ${limit / 1000} s` : signal ?? (status === 0 ? null : `exit ${status}`);
      resolve({ ...Object.assign({}, ...lines), crash, errors: errors.trim().split('\n').at(-1).slice(0, 160), seconds: (performance.now() - start) / 1000 });
    });
  });
}

const pdfs = (folder) => readdirSync(join(files, folder)).filter((name) => name.endsWith('.pdf')).sort();
const password = (name) => (name.startsWith('password') ? ['notes'] : []);
const round = (value) => (typeof value === 'number' ? Math.round(value * 100) / 100 : value);
const keep = (name, value) => writeFileSync(join(out, `${name}.json`), `${JSON.stringify(value, null, 2)}\n`);

async function check() {
  for (const library of LIBRARIES) {
    const found = await run(['check', library, join(files, 'simple')], 60000);
    if (found.crash) throw new Error(`${library} did not draw the simple files: ${found.errors}`);
    console.log(library, 'drew every simple file');
  }
}

async function times() {
  const result = {};
  for (const [label, env] of [['new memory', {}], ['reused memory', REUSED_MEMORY]]) {
    for (const name of pdfs('simple')) {
      for (const library of LIBRARIES) {
        const found = await run(['time', library, join(files, 'simple', name), ...password(name)], 120000, env);
        if (found.crash || !(found.ink300 > 0)) throw new Error(`${library} ${name}: ${found.crash} ${found.errors}`);
        result[`${name} ${library} ${label}`] = found;
        console.log(label.padEnd(14), name.padEnd(24), library.padEnd(7), ['open', 'first100', 'draw100', 'draw300'].map((key) => `${key} ${round(found[key])}`).join('  '));
      }
    }
  }
  keep('times', result);
}

async function memory() {
  const result = {};
  for (const library of LIBRARIES) {
    result[library] = await run(['memory', library, join(files, 'simple', 'text-500.pdf')]);
    result[`${library} scans`] = await run(['memory', library, join(files, 'scan-100.pdf')], 60000);
    result[`${library} in a worker`] = await run(['remote', library, join(files, 'simple', 'text-1.pdf')], TIME_LIMIT, REUSED_MEMORY);
    console.log(library, JSON.stringify(result[library]), JSON.stringify(result[`${library} scans`]), JSON.stringify(result[`${library} in a worker`]));
  }
  keep('memory', result);
}

async function damaged() {
  const result = {};
  for (const name of pdfs('damaged')) {
    for (const library of LIBRARIES) {
      const found = await run(['try', library, join(files, 'damaged', name)]);
      result[`${name} ${library}`] = found;
      console.log(name.padEnd(34), library.padEnd(7), found.crash ?? found.error ?? (found.pages === 0 ? 'no pages' : found.ink < 0.0005 ? 'blank' : `drew ${found.drawn} of ${found.pages}, ink ${round(found.ink)}`), `${round(found.seconds)} s`, `${Math.round((found.peak ?? 0) / 1024)} MB`, found.crash ? found.errors : '');
    }
  }
  keep('damaged', result);
}

const MUTATED = ['text-1', 'form', 'comments', 'fonts-missing', 'right-to-left', 'vector'];

function outcome(found, whole) {
  if (found.crash) return 'crashed';
  if (found.error) return 'refused';
  if (found.pages === 0) return 'no pages';
  if (found.ink < 0.0005) return 'blank';
  return Math.abs(found.ink - whole) <= whole * 0.2 ? 'near the original' : 'partly drawn';
}

async function mutants() {
  const result = {};
  const waiting = pdfs('mutants').flatMap((name) => LIBRARIES.map((library) => [name, library]));
  const lane = async () => {
    for (let next = waiting.pop(); next; next = waiting.pop()) result[next.join(' ')] = await run(['try', next[1], join(files, 'mutants', next[0])]);
  };
  await Promise.all([lane(), lane(), lane(), lane()]);
  for (const library of LIBRARIES) {
    const whole = [];
    for (const name of MUTATED) whole.push((await run(['try', library, join(files, 'simple', `${name}.pdf`)])).ink);
    const counts = {};
    let slowest = 0;
    for (const [index, name] of pdfs('mutants').entries()) {
      const found = result[`${name} ${library}`];
      found.outcome = outcome(found, whole[index % MUTATED.length]);
      counts[found.outcome] = (counts[found.outcome] ?? 0) + 1;
      slowest = Math.max(slowest, found.seconds);
    }
    console.log(library, JSON.stringify(counts), `slowest ${round(slowest)} s`);
  }
  keep('mutants', result);
}

const parts = { check, times, memory, damaged, mutants };
for (const [name, work] of Object.entries(parts)) if (part === 'all' || part === name) await work();
