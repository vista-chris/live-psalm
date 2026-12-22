#!/usr/bin/env node
'use strict';

// Validates the native Direct3D 11 renderer without requiring manual windows:
// 1. headless self-test renders one program texture and compares two projectors
// 2. line-control protocol creates a real projector window, paints a scene and
//    reports one shared program presentation.

const assert = require('assert');
const fs = require('fs');
const net = require('net');
const http = require('http');
const os = require('os');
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
  const ndiTimers = new Set();
  const ndiSockets = new Set();
  let ndiConnectionCount = 0;
  const ndiServer = net.createServer(socket => {
    ndiConnectionCount += 1;
    ndiSockets.add(socket);
    let started = false;
    socket.on('error', () => {});
    socket.on('close', () => ndiSockets.delete(socket));
    socket.on('data', request => {
      if (started || !request.toString('latin1').includes('\r\n\r\n')) return;
      started = true;
      socket.write('HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\nConnection: keep-alive\r\n\r\n');
      let sequence = 0;
      const frameWidth = 32;
      const frameHeight = 18;
      const payload = Buffer.alloc(frameWidth * frameHeight * 4);
      for (let i = 0; i < frameWidth * frameHeight; i++) {
        payload[i * 4] = 230;
        payload[i * 4 + 1] = 70;
        payload[i * 4 + 2] = 20;
        payload[i * 4 + 3] = 255;
      }
      const sendFrame = () => {
        if (socket.destroyed) return;
        const header = Buffer.alloc(24);
        header.write('LPR1', 0, 'ascii');
        header.writeUInt32LE(frameWidth, 4);
        header.writeUInt32LE(frameHeight, 8);
        header.writeUInt32LE(1, 12);
        header.writeUInt32LE(payload.length, 16);
        header.writeUInt32LE(++sequence, 20);
        socket.write(Buffer.concat([header, payload]));
      };
      sendFrame();
      const timer = setInterval(sendFrame, 16);
      ndiTimers.add(timer);
      socket.on('close', () => { clearInterval(timer); ndiTimers.delete(timer); });
    });
  });
  await new Promise((resolve, reject) => {
    ndiServer.once('error', reject);
    ndiServer.listen(0, '127.0.0.1', resolve);
  });
  const ndiUrl = `http://127.0.0.1:${ndiServer.address().port}/raw`;
  // A tiny 24-bit BMP exercises the WIC -> Direct2D image layer decoder.
  const imagePath = path.join(os.tmpdir(), `live-psalms-native-test-${process.pid}.bmp`);
  const width = 8;
  const height = 8;
  const rowBytes = Math.ceil((width * 3) / 4) * 4;
  const image = Buffer.alloc(54 + rowBytes * height);
  image.write('BM', 0);
  image.writeUInt32LE(image.length, 2);
  image.writeUInt32LE(54, 10);
  image.writeUInt32LE(40, 14);
  image.writeInt32LE(width, 18);
  image.writeInt32LE(height, 22);
  image.writeUInt16LE(1, 26);
  image.writeUInt16LE(24, 28);
  image.writeUInt32LE(rowBytes * height, 34);
  for (let y = 0; y < height; y++) {
    for (let x = 0; x < width; x++) {
      const offset = 54 + y * rowBytes + x * 3;
      image[offset] = 40;
      image[offset + 1] = (x < width / 2 ? 80 : 200);
      image[offset + 2] = 230;
    }
  }
  fs.writeFileSync(imagePath, image);
  const videoPath = path.join(os.tmpdir(), `live-psalms-native-video-test-${process.pid}.mp4`);
  const generatedVideo = spawnSync('ffmpeg', [
    '-y', '-f', 'lavfi', '-i', 'testsrc=size=64x64:rate=30', '-t', '0.5',
    '-pix_fmt', 'yuv420p', '-c:v', 'libx264', videoPath
  ], { stdio: 'ignore' });
  const hasVideo = generatedVideo.status === 0 && fs.existsSync(videoPath);
  const cleanupImage = () => {
    try { fs.unlinkSync(imagePath); } catch {}
    try { fs.unlinkSync(videoPath); } catch {}
    for (const timer of ndiTimers) clearInterval(timer);
    for (const socket of ndiSockets) socket.destroy();
    ndiServer.close();
  };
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
    assert.strictEqual(ready.renderer, '0.30.0');
    const fontPath = path.join(process.env.WINDIR || 'C:\\Windows', 'Fonts', 'georgia.ttf');
    const hasFont = fs.existsSync(fontPath);
    const fontAlias = 'LP Test Georgia';
    send([
      'scene-begin 1920 1080',
      ...(hasFont ? [`register-font ${Buffer.from(fontAlias).toString('base64')} ${Buffer.from(fontPath).toString('base64')}`] : []),
      'background-gradient 6 8 18 255 20 25 40 255 135',
      `background-image ${Buffer.from(imagePath).toString('base64')}`,
      'layer-solid 0.25 0.25 0.5 0.5 25 76 204 255 24',
      'layer-gradient 0.68 0.08 0.24 0.12 10 25 76 255 120 30 180 255 90 12 1',
      `layer-image 0.06 0.06 0.16 0.16 0 ${Buffer.from(imagePath).toString('base64')}`,
      `layer-text 0.25 0.35 0.5 0.3 42 700 1 0 250 250 250 255 ${Buffer.from(hasFont ? fontAlias : 'Segoe UI').toString('base64')} ${Buffer.from('LIVE').toString('base64')} 10 1.25 1 0.65 20 30 50 255 16`,
      ...(hasVideo ? [`layer-media 0.40 0.10 0.25 0.45 0 1 ${Buffer.from(videoPath).toString('base64')}`] : []),
      'layer-camera 0.72 0.25 0.22 0.35 0 1 0',
      `layer-capture 0.05 0.72 0.20 0.20 0 ${Buffer.from('screen:0:0').toString('base64')}`,
      `layer-ndi 0.76 0.52 0.22 0.35 0 ${Buffer.from(ndiUrl).toString('base64')}`,
      'layer-solid 0.60 0.78 0.12 0.12 250 180 20 255 0 1',
      'layer-animation 3 1 300 0 1 1',
      'layer-text-style 3 1',
      'layer-crop 2 0.05 0.05 0.05 0.05',
      'layer-clip 2 12',
      'layer-blur 2 4',
      'layer-flip-vertical 2 1',
      'scene-commit'
    ]);
    const scene = await waitForEvent('scene');
    assert.strictEqual(scene.layers, hasVideo ? 9 : 8);
    send(['projector-add window']);
    const projector = await waitForEvent('projector');
    assert.strictEqual(projector.count, 1);
    await new Promise(resolve => setTimeout(resolve, 300));
    events.length = 0;
    send(['present']);
    const presented = await waitForEvent('presented');
    assert.strictEqual(presented.ok, true);
    assert.strictEqual(presented.animated, true);
    if (hasVideo) {
      assert.ok(presented.mediaFrames > 0, `Media Foundation decoded a native video frame: ${stderr}`);
    }
    assert.ok(presented.captureFrames > 0, 'GDI captured a native desktop frame');
    assert.ok(presented.ndiFrames > 0, `NDI raw frame reached the native texture: ${stderr}`);
    if (hasFont) assert.ok(presented.registeredFonts > 0, 'native custom font alias registered');
    assert.strictEqual(presented.projectors, 1);
    assert.strictEqual(presented.program, '640x360');
    assert.ok(ready.framePort > 0, 'native program frame server is listening');
    const encoderFrame = await new Promise((resolve, reject) => {
      const request = http.get(`http://127.0.0.1:${ready.framePort}/program/raw`, response => {
        let buffered = Buffer.alloc(0);
        response.on('data', chunk => {
          buffered = Buffer.concat([buffered, chunk]);
          if (buffered.length >= 24) {
            const payload = buffered.readUInt32LE(16);
            if (buffered.length < 24 + payload) return;
            request.destroy();
            resolve({
              magic: buffered.toString('ascii', 0, 4),
              width: buffered.readUInt32LE(4),
              height: buffered.readUInt32LE(8),
              format: buffered.readUInt32LE(12),
              payload,
              receivedPayload: buffered.subarray(24, 24 + payload).length
            });
          }
        });
        response.on('error', () => {});
      });
      request.on('error', error => {
        if (error.code !== 'ECONNRESET') reject(error);
      });
      setTimeout(() => reject(new Error('Timed out waiting for native encoder raw frame')), 4000);
    });
    assert.deepStrictEqual(encoderFrame, {
      magic: 'LPR1', width: 640, height: 360, format: 1, payload: 640 * 360 * 4,
      receivedPayload: 640 * 360 * 4
    });
    for (const socket of ndiSockets) socket.destroy();
    await new Promise(resolve => setTimeout(resolve, 1400));
    assert.ok(ndiConnectionCount >= 2, 'NDI raw client reconnects after the receiver drops');
    events.length = 0;
    send(['scene-begin 1920 1080', 'background 0 0 0 255', 'transition 1 180', 'scene-commit']);
    const transitionScene = await waitForEvent('scene');
    assert.strictEqual(transitionScene.layers, 0);
    send(['present']);
    const transitionFrame = await waitForEvent('presented');
    assert.strictEqual(transitionFrame.ok, true);
    send(['projector-clear', 'quit']);
    await new Promise(resolve => child.once('exit', resolve));
    return { ready, scene, presented };
  } finally {
    if (child.exitCode === null) child.kill();
    cleanupImage();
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
