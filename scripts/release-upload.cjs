#!/usr/bin/env node
'use strict';

const { spawnSync } = require('node:child_process');
const { tagFor } = require('./version.cjs');

const files = [
  'dist_electron/LivePsalms-Setup.exe',
  'dist_electron/LivePsalms-Windows-Portable.exe',
  'dist_electron/LivePsalms-Ubuntu-amd64.deb'
];
const tag = tagFor();
console.log(`Uploading release assets to ${tag}: ${files.join(', ')}`);

const result = spawnSync('gh', ['release', 'upload', tag, ...files, '--clobber'], {
  stdio: 'inherit',
  shell: process.platform === 'win32'
});
if (result.error) {
  console.error(`Could not run gh: ${result.error.message}`);
  process.exitCode = 1;
} else if (result.status !== 0) {
  console.error(`gh release upload exited with status ${result.status}`);
  process.exitCode = result.status || 1;
}
