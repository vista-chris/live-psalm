#!/usr/bin/env node
'use strict';

/**
 * electron-builder 24.13.3 launches the NSIS uninstaller helper with ONLY
 * __COMPAT_LAYER in its environment. Windows then has no TEMP/TMP/SystemRoot
 * and NSIS reports "Error writing temporary file. Make sure your temp folder is
 * valid." Merge the normal process environment before that spawn.
 *
 * This is intentionally idempotent and scoped to the installed builder file
 * used by this project's Windows installer command.
 */
const fs = require('fs');
const path = require('path');

const winePath = require.resolve('app-builder-lib/out/wine.js');
const marker = '__LP_MERGED_ENV__';
let source = fs.readFileSync(winePath, 'utf8');

if (!source.includes(marker)) {
  const needle =
    'if (process.platform === "win32") {\n' +
    '        if (options.timeout == null) {';
  const replacement =
    'if (process.platform === "win32") {\n' +
    '        // __LP_MERGED_ENV__: keep TEMP/TMP/SystemRoot/PATH when setting __COMPAT_LAYER.\n' +
    '        options.env = { ...process.env, ...(options.env || {}) };\n' +
    '        if (options.timeout == null) {';
  if (!source.includes(needle)) {
    throw new Error(`Unsupported electron-builder wine.js layout: ${winePath}`);
  }
  source = source.replace(needle, replacement);
  fs.writeFileSync(winePath, source, 'utf8');
  console.log(`Patched electron-builder Windows child environment: ${path.relative(process.cwd(), winePath)}`);
} else {
  console.log('electron-builder Windows child environment already patched.');
}
