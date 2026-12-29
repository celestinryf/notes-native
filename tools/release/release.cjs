'use strict';

const fs = require('fs');
const path = require('path');

const ROOT = path.join(__dirname, '..', '..');
const ALLOWED_ASSET_LICENCES = ['OFL-1.1', 'MIT', 'ISC', 'Apache-2.0', 'BSD-2-Clause'];
const ASSET_DIRS = ['crates/notes-app/assets/fonts', 'crates/notes-app/assets/icons', 'crates/notes-core/assets/katex', 'crates/notes-core/assets/symbols'];

function velopackVersion(cargoToml) {
  const found = /^velopack\s*=\s*"=([^"]+)"\s*$/m.exec(cargoToml);
  return found ? found[1] : null;
}

function workspaceVersion(cargoToml) {
  let inSection = false;
  for (const raw of cargoToml.split('\n')) {
    const line = raw.trim();
    if (line.startsWith('[')) {
      inSection = line === '[workspace.package]';
      continue;
    }
    const found = inSection && /^version\s*=\s*"([^"]+)"\s*$/.exec(line);
    if (found) return found[1];
  }
  return null;
}

function tagProblem(tag, version) {
  if (tag === `v${version}`) return null;
  return `the tag ${tag} does not match version ${version} in Cargo.toml (expected v${version})`;
}

function isPrerelease(version) {
  return version.startsWith('0.') || version.includes('-');
}

function licenceOf(text) {
  const head = text.slice(0, 600);
  if (/SIL Open Font License,? Version 1\.1/i.test(head)) return 'OFL-1.1';
  if (/^\s*(The )?MIT License/i.test(head)) return 'MIT';
  if (/^\s*ISC License/i.test(head)) return 'ISC';
  if (/Licensed under the Apache License,? Version 2\.0/i.test(head)) return 'Apache-2.0';
  if (/^\s*Copyright .*\s+All rights reserved\.\s+Redistribution and use in source and binary forms/i.test(head) && !/neither the name/i.test(text)) return 'BSD-2-Clause';
  return null;
}

function familyOf(licenceFile) {
  const stem = licenceFile.replace(/\.txt$/, '');
  const dash = stem.indexOf('-');
  return dash < 0 ? null : stem.slice(dash + 1);
}

function assetNotices(dirs, read = (file) => fs.readFileSync(file, 'utf8'), list = (dir) => fs.readdirSync(dir)) {
  const problems = [];
  const parts = [];
  for (const dir of dirs) {
    const names = list(dir).sort();
    const licences = names.filter((name) => /^LICENSE/.test(name) || /\.txt$/.test(name));
    const fonts = names.filter((name) => /\.(ttf|otf)$/i.test(name));
    const covered = new Set();
    for (const file of licences) {
      const text = read(path.join(dir, file));
      const licence = licenceOf(text);
      if (!licence || !ALLOWED_ASSET_LICENCES.includes(licence)) {
        problems.push(`${dir}/${file}: the licence is not one of ${ALLOWED_ASSET_LICENCES.join(', ')}`);
        continue;
      }
      const family = familyOf(file);
      for (const font of fonts) if (family && font.startsWith(family)) covered.add(font);
      parts.push(`${dir}/${file} (${licence})\n\n${text.trim()}\n`);
    }
    for (const font of fonts) if (!covered.has(font)) problems.push(`${dir}/${font}: no licence file names its family`);
    if (fonts.length === 0 && licences.length === 0) problems.push(`${dir}: no licence file`);
  }
  return { text: parts.join('\n'), problems };
}

function main(argv) {
  const [command, arg] = argv;
  const version = workspaceVersion(fs.readFileSync(path.join(ROOT, 'Cargo.toml'), 'utf8'));
  if (!version) {
    console.error('release: Cargo.toml has no version under [workspace.package]');
    return 1;
  }
  if (command === 'version') {
    const problem = arg ? tagProblem(arg, version) : null;
    if (problem) {
      console.error(`release: ${problem}`);
      return 1;
    }
    console.log(version);
    return 0;
  }
  if (command === 'velopack') {
    const pinned = velopackVersion(fs.readFileSync(path.join(ROOT, 'Cargo.toml'), 'utf8'));
    if (!pinned) {
      console.error('release: Cargo.toml does not pin velopack to one exact version (velopack = "=x.y.z")');
      return 1;
    }
    console.log(pinned);
    return 0;
  }
  if (command === 'prerelease') {
    console.log(String(isPrerelease(version)));
    return 0;
  }
  if (command === 'assets') {
    const { text, problems } = assetNotices(ASSET_DIRS.map((dir) => path.join(ROOT, dir)));
    for (const problem of problems) console.error(`release: ${problem}`);
    if (problems.length > 0) return 1;
    if (arg) fs.writeFileSync(arg, text);
    else process.stdout.write(text);
    return 0;
  }
  console.error('usage: node tools/release/release.cjs version [tag] | velopack | prerelease | assets [file]');
  return 2;
}

if (require.main === module) process.exitCode = main(process.argv.slice(2));

module.exports = { velopackVersion, workspaceVersion, tagProblem, isPrerelease, licenceOf, familyOf, assetNotices, main, ALLOWED_ASSET_LICENCES };
