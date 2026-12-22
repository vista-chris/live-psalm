'use strict';

/**
 * Parent side of the native broadcast renderer control protocol.
 *
 * The class is deliberately Electron-free so its framing, acknowledgements and
 * shutdown can be tested with the real renderer binary from `node --test`.
 */
class NativeRendererHost {
  constructor(executablePath, options = {}) {
    if (!executablePath) throw new Error('NativeRendererHost needs an executable path.');
    this.executablePath = executablePath;
    this.size = options.size || '1280x720';
    this.spawnImpl = options.spawnImpl || require('child_process').spawn;
    this.child = null;
    this.ready = null;
    this.waiters = new Set();
    this.nextWaiterId = 1;
    this.stderr = '';
    this.stdoutBuffer = '';
    this.exit = null;
    this.projectorCount = 0;
    this.framePort = 0;
  }

  start() {
    if (this.ready) return this.ready;
    let resolveReady;
    let rejectReady;
    this.ready = new Promise((resolve, reject) => {
      resolveReady = resolve;
      rejectReady = reject;
    });
    const child = this.spawnImpl(this.executablePath, ['--control', '--size', this.size], {
      stdio: ['pipe', 'pipe', 'pipe'],
      windowsHide: true
    });
    this.child = child;
    child.stderr?.on('data', chunk => {
      this.stderr = (this.stderr + chunk.toString()).slice(-10000);
    });
    child.stdout?.on('data', chunk => this._onStdout(chunk.toString()));
    child.on('error', error => {
      rejectReady(error);
      this._rejectAll(error);
      this.ready = null;
    });
    child.on('exit', (code, signal) => {
      this.exit = { code, signal };
      const error = new Error(
        `Native renderer stopped (code=${code}, signal=${signal || 'none'})${this.stderr ? `: ${this.stderr}` : ''}`
      );
      this._rejectAll(error);
      if (this.child === child) {
        this.child = null;
        this.ready = null;
      }
    });
    child.stdin?.on('error', () => {});

    const readyWaiter = this._waitFor('ready', () => true, 8000);
    readyWaiter.then(resolveReady, error => {
      rejectReady(error);
      if (this.child === child) {
        try { child.kill(); } catch {}
        this.child = null;
        this.ready = null;
      }
    });
    return this.ready;
  }

  _onStdout(chunk) {
    this.stdoutBuffer += chunk;
    let newline;
    while ((newline = this.stdoutBuffer.indexOf('\n')) >= 0) {
      const line = this.stdoutBuffer.slice(0, newline).trim();
      this.stdoutBuffer = this.stdoutBuffer.slice(newline + 1);
      if (!line) continue;
      let event;
      try {
        event = JSON.parse(line);
      } catch {
        continue;
      }
      this._emit(event);
    }
  }

  _emit(event) {
    if (event.event === 'projector') {
      this.projectorCount = Number(event.count) || 0;
    }
    if (event.event === 'ready') this.framePort = Number(event.framePort) || 0;
    for (const waiter of [...this.waiters]) {
      if (waiter.event === event.event && waiter.predicate(event)) {
        clearTimeout(waiter.timer);
        this.waiters.delete(waiter);
        waiter.resolve(event);
      }
    }
  }

  _waitFor(event, predicate = () => true, timeoutMs = 6000) {
    return new Promise((resolve, reject) => {
      const waiter = {
        event,
        predicate,
        resolve,
        reject,
        timer: setTimeout(() => {
          this.waiters.delete(waiter);
          reject(new Error(
            `Timed out waiting for native renderer event "${event}"` +
            (this.stderr ? `: ${this.stderr}` : '')
          ));
        }, timeoutMs)
      };
      this.waiters.add(waiter);
    });
  }

  _rejectAll(error) {
    for (const waiter of [...this.waiters]) {
      clearTimeout(waiter.timer);
      this.waiters.delete(waiter);
      waiter.reject(error);
    }
  }

  _sendLine(line) {
    if (!this.child || !this.child.stdin || this.child.stdin.destroyed) {
      throw new Error('Native renderer is not running.');
    }
    this.child.stdin.write(`${String(line).replace(/[\r\n]+/g, ' ')}\n`);
  }

  async applyScene(lines) {
    if (!Array.isArray(lines) || lines.length === 0) throw new Error('Scene commands are required.');
    await this.start();
    const waiter = this._waitFor('scene');
    for (const line of lines) this._sendLine(line);
    return waiter;
  }

  async addProjector({ fullscreen = false, monitor = 0, bounds = null } = {}) {
    await this.start();
    const expected = this.projectorCount + 1;
    const waiter = this._waitFor('projector', event => Number(event.count) === expected);
    const line = bounds
      ? `projector-add bounds ${Math.round(bounds.x || 0)} ${Math.round(bounds.y || 0)} ` +
        `${Math.round(bounds.width || 1280)} ${Math.round(bounds.height || 720)}`
      : `projector-add ${fullscreen ? 'fullscreen' : 'window'} ${Math.max(0, Math.floor(monitor))}`;
    this._sendLine(line);
    return waiter;
  }

  async clearProjectors() {
    if (!this.child) return { event: 'projector', count: 0 };
    const waiter = this._waitFor('projector', event => Number(event.count) === 0);
    this._sendLine('projector-clear');
    return waiter;
  }

  async removeProjector(index) {
    await this.start();
    if (!Number.isInteger(index) || index < 0 || index >= this.projectorCount) {
      throw new Error(`Native projector index ${index} is not open.`);
    }
    const expected = this.projectorCount - 1;
    const waiter = this._waitFor('projector', event => Number(event.count) === expected);
    this._sendLine(`projector-remove ${index}`);
    return waiter;
  }

  async present() {
    await this.start();
    const waiter = this._waitFor('presented', event => event.ok === true);
    this._sendLine('present');
    return waiter;
  }

  async stop() {
    const child = this.child;
    if (!child) return;
    this.waiters.forEach(waiter => {
      clearTimeout(waiter.timer);
      this.waiters.delete(waiter);
    });
    try { this._sendLine('quit'); } catch {}
    await new Promise(resolve => {
      if (child.exitCode !== null) return resolve();
      const timer = setTimeout(() => {
        try { child.kill(); } catch {}
        resolve();
      }, 1200);
      child.once('exit', () => {
        clearTimeout(timer);
        resolve();
      });
    });
    if (this.child === child) this.child = null;
    this.ready = null;
    this.projectorCount = 0;
  }
}

module.exports = { NativeRendererHost };
