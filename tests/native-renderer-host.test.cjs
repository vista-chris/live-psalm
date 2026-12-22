'use strict';

const assert = require('node:assert/strict');
const path = require('node:path');
const test = require('node:test');
const { NativeRendererHost } = require('../electron/native-renderer-host.cjs');

const executable = path.join(
  __dirname,
  '..',
  'native',
  'render',
  process.platform === 'win32' ? 'live_psalms_renderer.exe' : 'live_psalms_renderer'
);

test('native renderer host frames scenes, projectors and presentation', { skip: process.platform !== 'win32' }, async () => {
  const host = new NativeRendererHost(executable, { size: '640x360' });
  try {
    const ready = await host.start();
    assert.equal(ready.backend, 'Direct3D 11');
    assert.equal(ready.protocol, 1);

    const scene = await host.applyScene([
      'scene-begin 1920 1080',
      'background 6 8 18 255',
      'layer-solid 0.25 0.25 0.5 0.5 25 76 204 255',
      `layer-text 0.25 0.35 0.5 0.3 42 700 1 0 250 250 250 255 ${Buffer.from('Segoe UI').toString('base64')} ${Buffer.from('LIVE').toString('base64')}`,
      'scene-commit'
    ]);
    assert.equal(scene.layers, 2);

    const projector = await host.addProjector({ fullscreen: false });
    assert.equal(projector.count, 1);
    const presented = await host.present();
    assert.equal(presented.ok, true);
    assert.equal(presented.projectors, 1);
    assert.equal(presented.program, '640x360');

    const second = await host.addProjector({ fullscreen: false });
    assert.equal(second.count, 2);
    assert.equal(second.index, 1);
    const removed = await host.removeProjector(0);
    assert.equal(removed.count, 1);
    assert.equal(removed.removed, 0);
    assert.equal(host.projectorCount, 1);

    const cleared = await host.clearProjectors();
    assert.equal(cleared.count, 0);
    await host.stop();
    assert.equal(host.child, null);
  } finally {
    await host.stop();
  }
});
