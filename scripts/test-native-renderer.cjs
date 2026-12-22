#!/usr/bin/env node
'use strict';

// Validates the native Direct3D 11 renderer without requiring manual windows:
// 1. headless self-test renders one program texture and compares two projectors
// 2. line-control protocol creates a real projector window, paints a scene and
//    reports one shared program presentation.

const assert = require('assert');
const path = require('path');
const { spawn, spawnSync } = require('child_process');

const root = path.join(__dirname, '..');
const renderer = path.join(
  root,
  'native',
  'render',
  process.platform === 'win32' ? 'live_psalms_renderer.exe' : 'live_psalms_renderer'
);

async function testControlProtocol() {
  const child = spawn(renderer, ['--control', '--size', '640x360'], { stdio: ['pipe', 'pipe', 'pipe'] });
  let buffer = '';
  let stderr = '';
  const events = [];
  const waiters = [];
  child.stderr.on('data', chunk => {
    stderr += chunk.toString();
  });
  child.stdout.on('data', chunk => {
    buffer += chunk.toString();
    let newline;
    while ((newline = buffer.indexOf('\n')) >= 0) {
      const line = buffer.slice(0, newline).trim();
      buffer = buffer.slice(newline + 1);
      if (!line) continue;
      const event = JSON.parse(line);
      events.push(event);
      for (const waiter of [...waiters]) {
        if (waiter.event === event.event) {
          waiters.splice(waiters.indexOf(waiter), 1);
          waiter.resolve(event);
        }
      }
    }
  });
  const waitForEvent = (event, timeoutMs = 6000) => {
    const existing = events.find(item => item.event === event);
    if (existing) return Promise.resolve(existing);
    return new Promise((resolve, reject) => {
      const waiter = { event, resolve };
      waiters.push(waiter);
      setTimeout(() => {
        const index = waiters.indexOf(waiter);
        if (index >= 0) waiters.splice(index, 1);
        reject(new Error(`Timed out waiting for native ${event}: ${stderr || JSON.stringify(events)}`));
      }, timeoutMs);
    });
  };
  const send = lines => child.stdin.write(`${lines.join('\n')}\n`);

  try {
    const ready = await waitForEvent('ready');
    assert.strictEqual(ready.backend, 'Direct3D 11');
    assert.strictEqual(ready.renderer, '0.3.0');
    send([
      'scene-begin 1920 1080',
      'background 6 8 18 255',
      'layer-solid 0.25 0.25 0.5 0.5 25 76 204 255',
      `layer-text 0.25 0.35 0.5 0.3 42 700 1 0 250 250 250 255 ${Buffer.from('Segoe UI').toString('base64')} ${Buffer.from('LIVE').toString('base64')}`,
      'scene-commit'
    ]);
    const scene = await waitForEvent('scene');
    assert.strictEqual(scene.layers, 2);
    send(['projector-add window']);
    const projector = await waitForEvent('projector');
    assert.strictEqual(projector.count, 1);
    events.length = 0;
    send(['present']);
    const presented = await waitForEvent('presented');
    assert.strictEqual(presented.ok, true);
    assert.strictEqual(presented.projectors, 1);
    assert.strictEqual(presented.program, '640x360');
    send(['projector-clear', 'quit']);
    await new Promise(resolve => child.once('exit', resolve));
    return { ready, scene, presented };
  } finally {
    if (child.exitCode === null) child.kill();
  }
}

(async () => {
  if (process.platform !== 'win32') {
    console.log('native renderer: Direct3D 11 renderer test is Windows-only; skipped.');
    return;
  }

  const status = spawnSync(renderer, ['--status'], { encoding: 'utf8' });
  assert.strictEqual(status.status, 0, status.stderr || status.stdout);
  const statusInfo = JSON.parse(status.stdout.trim());
  assert.strictEqual(statusInfo.ok, true);
  assert.strictEqual(statusInfo.backend, 'Direct3D 11');
  assert.ok(statusInfo.capabilities.includes('shared-program-texture'));
  assert.ok(statusInfo.capabilities.includes('line-control-protocol'));

  const selftest = spawnSync(renderer, ['--selftest'], { encoding: 'utf8' });
  assert.strictEqual(selftest.status, 0, selftest.stderr || selftest.stdout);
  const result = JSON.parse(selftest.stdout.trim());
  assert.strictEqual(result.ok, true, selftest.stdout);
  assert.strictEqual(result.backend, 'Direct3D 11');
  assert.strictEqual(result.renderedProgramOnce, true);
  assert.strictEqual(result.projectors, 2);
  assert.strictEqual(result.projectedPixelsMatch, true);
  assert.ok(result.textPixels > 20, 'DirectWrite text must appear in the program texture');

  const control = await testControlProtocol();
  console.log(
    `native renderer ok — ${result.backend}, ${result.hardware ? 'hardware' : 'WARP'}, ` +
      `${result.projectors} projectors sampled one program texture; ` +
      `control protocol presented ${control.presented.program}`
  );
})().catch(error => {
  console.error(error);
  process.exitCode = 1;
});
