#!/usr/bin/env node
'use strict';

/*
 * Starts the Electron app with a working sandbox policy.
 *
 * On Linux, Chromium needs a setuid-root chrome-sandbox helper.  The copy in
 * node_modules is owned by the developer and is not setuid, so Electron aborts
 * at startup before any JavaScript runs.  Only in that case (and only when the
 * helper is genuinely unusable) do we pass --no-sandbox.  A packaged .deb has
 * a correct helper and keeps the sandbox.
 */

const { spawn } = require('child_process');
const fs = require('fs');
const path = require('path');

const electronBinary = require('electron');
const projectRoot = path.join(__dirname, '..');

function sandboxUsable() {
  if (process.platform !== 'linux') return true;
  const helper = path.join(path.dirname(electronBinary), 'chrome-sandbox');
  try {
    if (fs.existsSync(helper)) {
      const stats = fs.statSync(helper);
      return stats.uid === 0 && (stats.mode & 0o4000) !== 0;
    }
  } catch {
    return false;
  }
  try {
    return fs.readFileSync('/proc/sys/kernel/apparmor_restrict_unprivileged_userns', 'utf8').trim() !== '1';
  } catch {
    return true;
  }
}

const args = [projectRoot, ...process.argv.slice(2)];
if (!sandboxUsable()) {
  console.warn('[security] chrome-sandbox is not usable here; starting Electron with --no-sandbox.');
  console.warn('[security] Run `npm run start:sandboxed` after fixing chrome-sandbox to keep the sandbox.');
  args.push('--no-sandbox');
}

if (process.env.LP_DRY_RUN === '1') {
  // Used by the docs and by CI to verify the sandbox decision without
  // opening a window.
  console.log(JSON.stringify({ binary: electronBinary, args }));
  process.exit(0);
}

const child = spawn(electronBinary, args, { stdio: 'inherit', env: process.env });
child.on('exit', (code, signal) => {
  if (signal) process.kill(process.pid, signal);
  else process.exit(code ?? 0);
});
