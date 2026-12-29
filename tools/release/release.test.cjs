'use strict';
const test = require('node:test');
const assert = require('node:assert/strict');
const { execFileSync, spawnSync } = require('child_process');
const fs = require('fs');
const path = require('path');
const { velopackVersion, workspaceVersion, tagProblem, isPrerelease, licenceOf, familyOf, assetNotices } = require('./release.cjs');

const SCRIPT = path.join(__dirname, 'release.cjs');
const ROOT = path.join(__dirname, '..', '..');

test('the version comes from [workspace.package] and nowhere else', () => {
  const toml = '[package]\nversion = "9.9.9"\n\n[workspace.package]\nedition = "2024"\nversion = "0.3.1"\n\n[workspace.dependencies]\nversion = "1"\n';
  assert.equal(workspaceVersion(toml), '0.3.1');
  assert.equal(workspaceVersion('[workspace]\nmembers = []\n'), null);
});

test('every crate takes its version from the workspace', () => {
  for (const crate of ['notes-app', 'notes-core']) {
    const toml = fs.readFileSync(path.join(ROOT, 'crates', crate, 'Cargo.toml'), 'utf8');
    assert.match(toml, /^version\.workspace = true$/m, crate);
    assert.doesNotMatch(toml, /^version = "/m, crate);
  }
});

test('a tag that differs from Cargo.toml is refused', () => {
  assert.equal(tagProblem('v0.1.0', '0.1.0'), null);
  for (const tag of ['v0.1.1', '0.1.0', 'v0.1', 'v0.1.0-rc1', 'release-0.1.0']) {
    assert.match(tagProblem(tag, '0.1.0'), /does not match version 0\.1\.0/, tag);
  }
});

test('the command line fails for a tag that differs and prints the version for one that matches', () => {
  const version = workspaceVersion(fs.readFileSync(path.join(ROOT, 'Cargo.toml'), 'utf8'));
  assert.equal(execFileSync(process.execPath, [SCRIPT, 'version', `v${version}`], { encoding: 'utf8' }).trim(), version);
  assert.equal(execFileSync(process.execPath, [SCRIPT, 'version'], { encoding: 'utf8' }).trim(), version);
  const wrong = spawnSync(process.execPath, [SCRIPT, 'version', 'v99.0.0'], { encoding: 'utf8' });
  assert.equal(wrong.status, 1);
  assert.match(wrong.stderr, new RegExp(`the tag v99\\.0\\.0 does not match version ${version.replace(/\./g, '\\.')}`));
});

test('versions below 1.0 and versions with a suffix are pre-releases', () => {
  assert.equal(isPrerelease('0.1.0'), true);
  assert.equal(isPrerelease('1.0.0-beta.1'), true);
  assert.equal(isPrerelease('1.0.0'), false);
  assert.equal(isPrerelease('2.3.4'), false);
});

test('asset licences are recognised by their own text', () => {
  assert.equal(licenceOf('Copyright 2018 X\n\nThis Font Software is licensed under the SIL Open Font License, Version 1.1.'), 'OFL-1.1');
  assert.equal(licenceOf('The MIT License (MIT)\n\nCopyright (c) 2013'), 'MIT');
  assert.equal(licenceOf('MIT License\n\nCopyright'), 'MIT');
  assert.equal(licenceOf('ISC License\n\nCopyright (c) 2026 Lucide'), 'ISC');
  assert.equal(licenceOf('mhchem.min.js is the mhchem extension.\n\nLicensed under the Apache License, Version 2.0 (the "License");'), 'Apache-2.0');
  const bsd = 'Copyright (c) 2021, X\nAll rights reserved.\n\nRedistribution and use in source and binary forms, with or without\nmodification, are permitted';
  assert.equal(licenceOf(bsd), 'BSD-2-Clause');
  assert.equal(licenceOf(bsd + '\n3. Neither the name of X'), null);
  assert.equal(licenceOf('GNU GENERAL PUBLIC LICENSE\nVersion 3, 29 June 2007'), null);
  assert.equal(licenceOf('GNU AFFERO GENERAL PUBLIC LICENSE\nVersion 3'), null);
  assert.equal(familyOf('OFL-Geist.txt'), 'Geist');
  assert.equal(familyOf('MIT-KaTeX.txt'), 'KaTeX');
  assert.equal(familyOf('LICENSE'), null);
});

function fake(files) {
  const read = (file) => files[file];
  const list = (dir) => Object.keys(files).filter((f) => path.dirname(f) === dir).map((f) => path.basename(f));
  return { read, list };
}

test('a font under GPL, or with no licence file for its family, fails the check', () => {
  const dir = 'fonts';
  const good = fake({ [path.join(dir, 'OFL-Geist.txt')]: 'This Font Software is licensed under the SIL Open Font License, Version 1.1.', [path.join(dir, 'Geist-Regular.ttf')]: '' });
  assert.deepEqual(assetNotices([dir], good.read, good.list).problems, []);
  const gpl = fake({ [path.join(dir, 'GPL-Odd.txt')]: 'GNU GENERAL PUBLIC LICENSE\nVersion 3', [path.join(dir, 'Odd-Regular.ttf')]: '' });
  const problems = assetNotices([dir], gpl.read, gpl.list).problems;
  assert.equal(problems.length, 2);
  assert.match(problems[0], /GPL-Odd\.txt: the licence is not one of OFL-1\.1, MIT, ISC/);
  assert.match(problems[1], /Odd-Regular\.ttf: no licence file names its family/);
  const bare = fake({ [path.join(dir, 'Lonely-Regular.ttf')]: '' });
  assert.match(assetNotices([dir], bare.read, bare.list).problems[0], /Lonely-Regular\.ttf/);
});

test('the fonts and icons that ship all have an allowed licence, and the notices hold each licence text', () => {
  const run = spawnSync(process.execPath, [SCRIPT, 'assets'], { encoding: 'utf8' });
  assert.equal(run.status, 0, run.stderr);
  for (const name of ['OFL-Geist.txt (OFL-1.1)', 'OFL-Fraunces.txt (OFL-1.1)', 'MIT-KaTeX.txt (MIT)', 'icons/LICENSE (ISC)', 'katex/LICENSE (MIT)', 'katex/LICENSE-mhchem (Apache-2.0)', 'symbols/LICENSE (BSD-2-Clause)']) {
    assert.ok(run.stdout.includes(name), name);
  }
});

test('the vpk tool is installed at the exact velopack version Cargo.toml pins', () => {
  assert.equal(velopackVersion('[workspace.dependencies]\nsha2 = "0.11.3"\nvelopack = "=1.3.39-g8d2844f"\n'), '1.3.39-g8d2844f');
  assert.equal(velopackVersion('velopack = "1.3.39"\n'), null, 'a range is not one exact version');
  const pinned = velopackVersion(fs.readFileSync(path.join(ROOT, 'Cargo.toml'), 'utf8'));
  assert.match(pinned, /^\d+\.\d+\.\d+/);
  assert.equal(execFileSync(process.execPath, [SCRIPT, 'velopack'], { encoding: 'utf8' }).trim(), pinned);
  const workflow = fs.readFileSync(path.join(ROOT, '.github', 'workflows', 'release.yml'), 'utf8');
  assert.doesNotMatch(workflow, /VPK_VERSION|--version\s+"?\d/, 'the workflow takes the vpk version from Cargo.toml');
});
