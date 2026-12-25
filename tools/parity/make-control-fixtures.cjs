'use strict';
const path = require('path');
const { notesAppSource, seeded, writeFixture } = require('./source.cjs');

const notesAppDir = process.argv[2] || path.join(require('os').homedir(), 'notes-app');
const { commit: source, load } = notesAppSource(notesAppDir, ['src/control.mts', 'src/control-client.mts', 'src/shared', 'test/helpers/control-host.js']);
const { handleLine, COMMAND_NAMES } = load('control.mts');
const { TOKEN, fakeHost, row } = require(path.join(notesAppDir, 'test', 'helpers', 'control-host.js'));
const { rand, pick } = seeded(20261225);

const rows = [
  row('1', 'Media Server - Reference', { path: 'C:\\Users\\me\\Notes\\Projects\\media-server\\Media Server - Reference.md', kind: 'markdown' }),
  row('2', 'Groceries'),
  row('3', 'Old media notes', { trashed: true }),
  row('4', 'Media plan'),
  row('5', '2024'),
  row('6', 'true'),
  row('7', 'Draft', { trashed: true }),
  row('8', 'Draft'),
  row('9', 'Caf\u00e9 \u{1F600} notes', { path: '/home/me/Notes/caf\u00e9.md' }),
  row('10', 'Untitled'),
  row('11', 'Untitled'),
  row('12', 'Plan', { keepOutOfHistory: true, path: '/home/me/Notes/Plan.md' }),
];

const texts = ['', ' ', 'media', 'MEDIA', 'projects/media-server', 'c:/users/me/notes', 'draft', 'Draft', 'untitled', '2024', 'true', 'caf\u00e9', '\u{1F600}', 'plan', 'nothing here', '  media  '];
const numbers = [0, 1, 2, 3, -1, 2.5, 200, 201, 100000, 1e21, -1e21];
const numberTexts = ['1', '5', '0', '-3', '2.5', 'many', '', ' 2', '999999999999999999999'];
const flags = [true, false, 'true', 'false', 'yes', 'perhaps', 1, null];
const urls = ['', '   ', 'https://github.com/celestinryf/notes-backup', 'https://github.com/a/b.git', 'https://github.com/a/b/', 'http://github.com/a/b', 'git@github.com:a/b.git', 'https://user@github.com/a/b', 'https://github.com/-a/b', 'https://github.com/a/b.git.git', 'https://github.com/Some-Owner/repo.name_1', 5, null];
const ids = ['1', '2', '3', '7', '10', 'missing', '', 7];
const paths = ['/home/me/Notes/Plan.md', '/HOME/ME/NOTES/PLAN.MD', 'c:\\users\\me\\notes\\projects\\media-server\\media server - reference.md', 'C:/Users/me/Notes/Projects/media-server/Media Server - Reference.md', 'nowhere.md'];

function argsFor(command) {
  const args = {};
  const maybe = (name, values, chance = 0.5) => { if (rand() < chance) args[name] = pick(values); };
  switch (command) {
    case 'notes.find':
      maybe('query', rand() < 0.85 ? texts : [5, null, ['a']]);
      maybe('limit', rand() < 0.5 ? numbers : numberTexts, 0.4);
      maybe('includeTrashed', flags, 0.3);
      break;
    case 'history.keepOut':
      maybe('on', flags, 0.85);
      maybe('id', ids, 0.35);
      maybe('path', paths, 0.25);
      maybe('title', texts.concat(['Groceries', 'Draft', 'Untitled', 'Media plan']), 0.4);
      break;
    case 'history.remote.set':
      maybe('url', urls, 0.9);
      break;
    default:
      maybe('extra', ['x', 1, true], 0.2);
  }
  return args;
}

const lines = [
  'not json',
  '[1]',
  '"text"',
  '{}',
  'null',
  JSON.stringify({ command: 'status' }),
  JSON.stringify({ token: 7, command: 'status' }),
  JSON.stringify({ token: TOKEN.slice(0, 8), command: 'ping' }),
  JSON.stringify({ token: TOKEN, command: 'ping' }),
  JSON.stringify({ token: TOKEN, command: 'status', args: [1] }),
  JSON.stringify({ token: TOKEN, command: 'status', args: 'x' }),
  JSON.stringify({ token: TOKEN, command: 7 }),
  'POST / HTTP/1.1\r',
];
const names = COMMAND_NAMES.concat(['nope', '__proto__', 'constructor', 'toString', '']);
for (let i = 0; i < 600; i++) {
  const command = pick(names);
  const token = rand() < 0.05 ? 'b'.repeat(64) : TOKEN;
  const request = { token, command, args: argsFor(command) };
  if (rand() < 0.05) delete request.args;
  lines.push(JSON.stringify(request));
}

(async () => {
  const cases = [];
  for (const line of lines) {
    const host = fakeHost(rows);
    const reply = await handleLine(line, TOKEN, host);
    cases.push({ line, reply, calls: host.calls });
  }
  const commands = (await handleLine(JSON.stringify({ token: TOKEN, command: 'commands' }), TOKEN, fakeHost([]))).result;
  console.log('wrote', writeFixture('control.json', { source, token: TOKEN, rows, commands, cases }));
})();
