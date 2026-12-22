#!/usr/bin/env node
'use strict';

/**
 * NSIS needs its own temporary folder. The user's normal TEMP path is rejected
 * on this Windows setup ("Error writing temporary file. Make sure your temp
 * folder is valid."), so run electron-builder with a workspace-local TEMP/TMP.
 *
 * ensure-electron-builder-env.cjs also keeps this TEMP/TMP when electron-builder
 * launches the NSIS uninstaller helper with __COMPAT_LAYER=RunAsInvoker.
 */
const fs = require('fs');
const path = require('path');
const { spawnSync } = require('child_process');

const root = path.resolve(__dirname, '..');
const nsisTemp = path.join(root, 'build', 'nsis-temp');
fs.mkdirSync(nsisTemp, { recursive: true });

const cli = path.join(root, 'node_modules', 'electron-builder', 'out', 'cli', 'cli.js');
const result = spawnSync(process.execPath, [cli, ...process.argv.slice(2)], {
  cwd: root,
  stdio: 'inherit',
  env: { ...process.env, TEMP: nsisTemp, TMP: nsisTemp }
});

if (result.error) throw result.error;
if (result.signal) {
  console.error(`electron-builder terminated by ${result.signal}`);
  process.exit(1);
}
process.exit(result.status ?? 1);
