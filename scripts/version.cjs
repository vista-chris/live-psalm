#!/usr/bin/env node
'use strict';

const fs = require('node:fs');
const path = require('node:path');

const root = path.resolve(__dirname, '..');
const semver = /^\d+\.\d+\.\d+(?:[-+][0-9A-Za-z.-]+)?$/;

function readFile(name) {
  return fs.readFileSync(path.join(root, name), 'utf8');
}

function readPackage() {
  return JSON.parse(readFile('package.json'));
}

function readVersion() {
  return readPackage().version;
}

function tagFor(version = readVersion()) {
  return `v${version}`;
}

function check() {
  const errors = [];
  const version = readVersion();
  if (!semver.test(version)) errors.push(`package.json version is not semver: ${version}`);

  const lock = JSON.parse(readFile('package-lock.json'));
  if (lock.version !== version) {
    errors.push(`package-lock.json version ${lock.version} does not match package.json ${version}`);
  }
  if (lock.packages?.['']?.version !== version) {
    errors.push(`package-lock.json root package version ${lock.packages?.['']?.version} does not match ${version}`);
  }

  const versionFile = readFile('VERSION').trim();
  if (versionFile !== version) {
    errors.push(`VERSION contains ${versionFile}, expected ${version}`);
  }

  const changelog = readFile('CHANGELOG.md');
  const heading = new RegExp(`^## \\[${version.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')}\\]`, 'm');
  if (!heading.test(changelog)) {
    errors.push(`CHANGELOG.md has no "## [${version}]" section`);
  }

  if (errors.length > 0) {
    for (const error of errors) console.error(`version check: ${error}`);
    return false;
  }
  console.log(`OK: version ${version} matches package.json, package-lock.json, VERSION and CHANGELOG.md`);
  return true;
}

function checkTag(tag) {
  const expected = tagFor();
  if (tag !== expected) {
    console.error(`Tag ${tag || '(missing)'} does not match package version (${expected}).`);
    return false;
  }
  console.log(`OK: tag ${tag} matches package version`);
  return true;
}

function main() {
  const [command = 'show', argument] = process.argv.slice(2);
  if (command === 'show') {
    process.stdout.write(`${readVersion()}\n`);
    return;
  }
  if (command === 'tag') {
    process.stdout.write(`${tagFor()}\n`);
    return;
  }
  if (command === 'check') {
    process.exitCode = check() ? 0 : 1;
    return;
  }
  if (command === 'check-tag') {
    process.exitCode = checkTag(argument) ? 0 : 1;
    return;
  }
  console.error('Usage: node scripts/version.cjs <show|tag|check|check-tag> [tag]');
  process.exitCode = 1;
}

if (require.main === module) main();

module.exports = { readVersion, tagFor, check, checkTag };
