'use strict';

const assert = require('node:assert/strict');
const http = require('node:http');
const test = require('node:test');
const { NativeBrowserSourceServer } = require('../electron/native-browser-source-server.cjs');

test('native browser source server forwards the latest LPR1 RGBA frame', async () => {
  const server = new NativeBrowserSourceServer();
  await server.start();
  try {
    const url = 'https://example.com/animated';
    const rawUrl = server.urlFor(url);
    const first = await new Promise((resolve, reject) => {
      const request = http.get(rawUrl, response => {
        let buffered = Buffer.alloc(0);
        response.on('data', chunk => {
          buffered = Buffer.concat([buffered, chunk]);
          if (buffered.length >= 24) {
            const width = buffered.readUInt32LE(4);
            const height = buffered.readUInt32LE(8);
            const payload = buffered.readUInt32LE(16);
            if (buffered.length >= 24 + payload) {
              request.destroy();
              resolve({ magic: buffered.toString('ascii', 0, 4), width, height, payload });
            }
          }
        });
        response.on('error', () => {});
      });
      request.on('error', reject);
      setTimeout(() => server.publish(url, 2, 1, new Uint8Array([255, 0, 0, 255, 0, 255, 0, 255])), 20);
    });
    assert.deepEqual(first, { magic: 'LPR1', width: 2, height: 1, payload: 8 });
  } finally {
    await server.stop();
  }
});
