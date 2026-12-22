#!/usr/bin/env node
'use strict';

// Validates the D3D11 renderer core without opening a visible projector:
// one program scene is rendered once, then two independent destination
// textures are verified to contain identical projected pixels.

const assert = require('assert');
const path = require('path');
const { spawnSync } = require('child_process');

const root = path.join(__dirname, '..');
const renderer = path.join(
  root,
  'native',
  'render',
  process.platform === 'win32' ? 'live_psalms_renderer.exe' : 'live_psalms_renderer'
);

if (process.platform !== 'win32') {
  console.log('native renderer: Direct3D 11 renderer test is Windows-only; skipped.');
  process.exit(0);
}

const status = spawnSync(renderer, ['--status'], { encoding: 'utf8' });
assert.strictEqual(status.status, 0, status.stderr || status.stdout);
const statusInfo = JSON.parse(status.stdout.trim());
assert.strictEqual(statusInfo.ok, true);
assert.strictEqual(statusInfo.backend, 'Direct3D 11');
assert.ok(statusInfo.capabilities.includes('shared-program-texture'));

const selftest = spawnSync(renderer, ['--selftest'], { encoding: 'utf8' });
assert.strictEqual(selftest.status, 0, selftest.stderr || selftest.stdout);
const result = JSON.parse(selftest.stdout.trim());
assert.strictEqual(result.ok, true, selftest.stdout);
assert.strictEqual(result.backend, 'Direct3D 11');
assert.strictEqual(result.renderedProgramOnce, true);
assert.strictEqual(result.projectors, 2);
assert.strictEqual(result.projectedPixelsMatch, true);
assert.ok(result.textPixels > 20, 'DirectWrite text must appear in the program texture');

console.log(
  `native renderer ok — ${result.backend}, ${result.hardware ? 'hardware' : 'WARP'}, ` +
    `${result.projectors} projectors sampled one program texture`
);
