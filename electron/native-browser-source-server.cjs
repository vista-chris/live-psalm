'use strict';

const http = require('http');

/**
 * Loopback LPR1 raw-frame server for browser scene sources.
 *
 * The Electron browser-source capture manager publishes the latest RGBA frame
 * for a URL; the native renderer consumes it through the same non-blocking
 * `/raw` client used for NDI. Slow consumers only skip updates; producers are
 * never blocked by a socket.
 */
class NativeBrowserSourceServer {
  constructor() {
    this.server = null;
    this.port = 0;
    this.latest = new Map();
    this.clients = new Map();
  }

  async start() {
    if (this.server && this.port) return this;
    this.server = http.createServer((request, response) => this._handle(request, response));
    await new Promise((resolve, reject) => {
      this.server.once('error', reject);
      this.server.listen(0, '127.0.0.1', resolve);
    });
    this.port = this.server.address().port;
    return this;
  }

  urlFor(url) {
    if (!this.port) return null;
    return `http://127.0.0.1:${this.port}/browser/${encodeURIComponent(url)}/raw`;
  }

  publish(url, width, height, rgba) {
    if (!url || !width || !height) return;
    const payload = Buffer.from(rgba);
    if (payload.length !== width * height * 4) return;
    const frame = { width, height, payload, sequence: (this.latest.get(url)?.sequence || 0) + 1 };
    this.latest.set(url, frame);
    const set = this.clients.get(url);
    if (!set) return;
    for (const response of set) {
      if (response.destroyed) continue;
      // Keep only the newest frame: never queue stale full-resolution frames.
      if (response.writableLength > Math.max(4 * 1024 * 1024, payload.length * 3)) continue;
      this._writeFrame(response, frame);
    }
  }

  _writeFrame(response, frame) {
    const header = Buffer.alloc(24);
    header.write('LPR1', 0, 'ascii');
    header.writeUInt32LE(frame.width, 4);
    header.writeUInt32LE(frame.height, 8);
    header.writeUInt32LE(1, 12);
    header.writeUInt32LE(frame.payload.length, 16);
    header.writeUInt32LE(frame.sequence, 20);
    response.write(header);
    response.write(frame.payload);
  }

  _handle(request, response) {
    let pathname = '/';
    try {
      pathname = new URL(request.url || '/', 'http://127.0.0.1').pathname;
    } catch {}
    const match = pathname.match(/^\/browser\/(.+)\/raw$/);
    if (!match) {
      response.writeHead(404);
      response.end();
      return;
    }
    let url = '';
    try {
      url = decodeURIComponent(match[1]);
    } catch {}
    if (!url) {
      response.writeHead(400);
      response.end();
      return;
    }
    response.writeHead(200, {
      'Content-Type': 'application/octet-stream',
      'Cache-Control': 'no-store',
      Connection: 'keep-alive'
    });
    let set = this.clients.get(url);
    if (!set) {
      set = new Set();
      this.clients.set(url, set);
    }
    set.add(response);
    const latest = this.latest.get(url);
    if (latest) this._writeFrame(response, latest);
    const cleanup = () => {
      set.delete(response);
      if (set.size === 0 && this.clients.get(url) === set) this.clients.delete(url);
    };
    request.on('close', cleanup);
    response.on('close', cleanup);
    response.on('error', () => {});
  }

  async stop() {
    for (const set of this.clients.values()) {
      for (const response of set) {
        try { response.destroy(); } catch {}
      }
    }
    this.clients.clear();
    this.latest.clear();
    if (!this.server) return;
    const server = this.server;
    this.server = null;
    this.port = 0;
    await new Promise(resolve => server.close(resolve));
  }
}

module.exports = { NativeBrowserSourceServer };
