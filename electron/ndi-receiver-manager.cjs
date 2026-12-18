'use strict';

/**
 * Owns ndi_receiver child processes for a renderer session.
 *
 * One receiver is shared by every scene/renderer that asks for the same
 * `ndi://` source key.  The manager therefore tracks:
 *   - initialization (spawn, startup timeout, ready event);
 *   - ownership per Electron webContents (and a total refcount);
 *   - intentional shutdown before the receiver became ready;
 *   - crashes/disconnects after ready, and a bounded number of restarts with
 *     exponential backoff;
 *   - the configured JPEG quality, output fps and max width passed to the
 *     receiver;
 *   - renderer notifications for recovering/error/recovered states.
 *
 * The child protocol is the JSON-lines stdout of native/ndi_receiver.c:
 *   ready event  {"ok":true,"event":"ready","url":"http://127.0.0.1:PORT/videofeed"}
 *   fatal error {"ok":false,"error":"..."}
 */

function clampInt(value, min, max, fallback) {
  const number = Number(value);
  if (!Number.isFinite(number)) return fallback;
  return Math.min(max, Math.max(min, Math.round(number)));
}

function normalizeNdiOptions(options = {}) {
  const behavior = ['pause', 'keepalive', 'reset'].includes(options.behavior)
    ? options.behavior
    : 'reset';
  const timeout = ['frame', 'clear3s'].includes(options.timeout)
    ? options.timeout
    : 'frame';
  const bandwidth = ['highest', 'lowest', 'audio_only'].includes(options.bandwidth)
    ? options.bandwidth
    : 'highest';
  const avSync = ['source_timing', 'network'].includes(options.avSync)
    ? options.avSync
    : 'source_timing';
  const latencyMode = ['normal', 'low', 'lowest'].includes(options.latencyMode)
    ? options.latencyMode
    : 'normal';
  return {
    quality: clampInt(options.quality, 1, 100, 80),
    fps: clampInt(options.fps, 1, 60, 30),
    maxWidth: clampInt(options.maxWidth, 0, 3840, 1280),
    behavior,
    timeout,
    bandwidth,
    avSync,
    hardwareAcceleration: Boolean(options.hardwareAcceleration),
    framesync: Boolean(options.framesync),
    fixAlphaBlending: Boolean(options.fixAlphaBlending),
    latencyMode,
    enableAudio: options.enableAudio !== false
  };
}

function buildNdiReceiverArgs(sourceName, options = {}) {
  const normalized = normalizeNdiOptions(options);
  return [
    '--serve',
    String(sourceName),
    '--quality',
    String(normalized.quality),
    '--fps',
    String(normalized.fps),
    '--max-width',
    String(normalized.maxWidth),
    '--bandwidth',
    normalized.bandwidth,
    '--behavior',
    normalized.behavior,
    '--timeout',
    normalized.timeout,
    '--av-sync',
    normalized.avSync,
    ...(normalized.framesync ? ['--framesync'] : []),
    ...(normalized.hardwareAcceleration ? ['--hardware-acceleration'] : []),
    ...(normalized.fixAlphaBlending ? ['--fix-alpha-blending'] : []),
    '--latency-mode',
    normalized.latencyMode,
    normalized.enableAudio ? '--enable-audio' : '--disable-audio'
  ];
}

class NdiReceiverManager {
  constructor({
    spawn,
    getBinary,
    missingMessage = () => 'NDI receiver binary not found.',
    notify = () => {},
    startupTimeoutMs = 12_000,
    maxRecoveryAttempts = 3,
    recoveryBaseDelayMs = 500,
    recoveryMaxDelayMs = 5_000,
    stableAfterMs = 30_000,
    killGraceMs = 2_000,
    idleTimeoutMs = 120_000,
    now = () => Date.now(),
    setTimeout: setTimeoutFn = (fn, ms) => setTimeout(fn, ms),
    clearTimeout: clearTimeoutFn = (timer) => clearTimeout(timer)
  } = {}) {
    if (typeof spawn !== 'function') throw new TypeError('NdiReceiverManager requires spawn().');
    if (typeof getBinary !== 'function') throw new TypeError('NdiReceiverManager requires getBinary().');
    this.spawn = spawn;
    this.getBinary = getBinary;
    this.missingMessage = missingMessage;
    this.notify = typeof notify === 'function' ? notify : () => {};
    this.startupTimeoutMs = startupTimeoutMs;
    this.maxRecoveryAttempts = maxRecoveryAttempts;
    this.recoveryBaseDelayMs = recoveryBaseDelayMs;
    this.recoveryMaxDelayMs = recoveryMaxDelayMs;
    this.stableAfterMs = stableAfterMs;
    this.killGraceMs = killGraceMs;
    this.idleTimeoutMs = idleTimeoutMs;
    this.now = now;
    this._setTimeout = setTimeoutFn;
    this._clearTimeout = clearTimeoutFn;
    this.entries = new Map();
  }

  _timer(fn, ms) {
    const timer = this._setTimeout(fn, ms);
    if (timer && typeof timer.unref === 'function') timer.unref();
    return timer;
  }

  _clear(entry, name) {
    const timer = entry[name];
    if (timer !== null && timer !== undefined) {
      this._clearTimeout(timer);
      entry[name] = null;
    }
  }

  _clearTimers(entry) {
    this._clear(entry, 'startupTimer');
    this._clear(entry, 'recoveryTimer');
    this._clear(entry, 'killTimer');
    this._clear(entry, 'idleTimer');
  }

  _notify(payload) {
    try {
      this.notify({ ...payload });
    } catch {
      /* renderer notification must never break receiver ownership */
    }
  }

  _entrySnapshot(entry) {
    return {
      key: entry.key,
      source: entry.sourceName,
      state: entry.state,
      refs: entry.refs,
      owners: [...entry.owners.entries()].map(([ownerId, count]) => ({ ownerId, count })),
      recoveryAttempts: entry.recoveryAttempts,
      streamUrl: entry.streamUrl,
      audioUrl: entry.audioUrl,
      error: entry.lastError || undefined
    };
  }

  get(key) {
    const entry = this.entries.get(key);
    return entry ? this._entrySnapshot(entry) : null;
  }

  _createEntry(key, sourceName, options) {
    return {
      key,
      sourceName,
      options: normalizeNdiOptions(options),
      refs: 0,
      owners: new Map(),
      proc: null,
      state: 'starting',
      streamUrl: null,
      audioUrl: null,
      lastError: '',
      waiters: [],
      recoveryAttempts: 0,
      readyAt: null,
      hasBeenReady: false,
      startupTimer: null,
      recoveryTimer: null,
      killTimer: null,
      idleTimer: null,
      stderrTail: '',
      stopping: false,
      generation: 0
    };
  }

  _addOwner(entry, ownerId) {
    const id = ownerId === undefined || ownerId === null ? 'unknown' : String(ownerId);
    entry.owners.set(id, (entry.owners.get(id) || 0) + 1);
    entry.refs += 1;
  }

  _removeOwnerCount(entry, ownerId, count) {
    const id = ownerId === undefined || ownerId === null ? 'unknown' : String(ownerId);
    const current = entry.owners.get(id) || 0;
    const removed = Math.min(current, count);
    if (removed <= 0) return 0;
    if (removed === current) entry.owners.delete(id);
    else entry.owners.set(id, current - removed);
    entry.refs = Math.max(0, entry.refs - removed);
    return removed;
  }

  _resolveWaiters(entry, result) {
    const waiters = entry.waiters;
    entry.waiters = [];
    for (const resolve of waiters) resolve({ ...result });
  }

  _terminate(entry, proc) {
    if (!proc) return;
    try {
      proc.kill('SIGTERM');
    } catch {
      /* process may already be gone */
    }
    if (this.killGraceMs <= 0) return;
    this._clear(entry, 'killTimer');
    entry.killTimer = this._timer(() => {
      entry.killTimer = null;
      if (entry.proc !== proc) return;
      try {
        proc.kill('SIGKILL');
      } catch {
        /* already gone */
      }
    }, this.killGraceMs);
  }

  _destroyEntry(entry, reason) {
    if (entry.stopping) return;
    entry.stopping = true;
    entry.generation += 1;
    const proc = entry.proc;
    entry.proc = null;
    if (this.entries.get(entry.key) === entry) this.entries.delete(entry.key);
    this._clear(entry, 'startupTimer');
    this._clear(entry, 'recoveryTimer');
    this._clear(entry, 'idleTimer');
    entry.state = 'stopped';
    entry.streamUrl = null;
    entry.audioUrl = null;
    entry.lastError = reason;
    this._resolveWaiters(entry, { native: false, error: reason });
    this._terminate(entry, proc);
  }

  _releaseEntry(entry, reason) {
    if (entry.refs > 0) return;
    // Pause/Keepalive sources stay alive while nobody is viewing them. Their
    // native receiver is already idle-skipping when no frame-hub client is
    // attached (Pause); Keepalive asks the receiver to keep processing frames.
    // Reset is the historical stop-and-restart-on-next-acquire behaviour.
    if (
      entry.options.behavior !== 'reset' &&
      entry.state === 'ready' &&
      entry.proc &&
      !entry.stopping
    ) {
      entry.state = 'paused';
      this._clear(entry, 'idleTimer');
      entry.idleTimer = this._timer(() => {
        entry.idleTimer = null;
        if (entry.refs <= 0 && entry.state === 'paused' && !entry.stopping) {
          this._destroyEntry(entry, 'NDI receiver idle timeout.');
        }
      }, this.idleTimeoutMs);
      return;
    }
    this._destroyEntry(entry, reason);
  }

  stop(key, ownerId) {
    const entry = this.entries.get(key);
    if (!entry) return false;
    if (ownerId === undefined) {
      entry.owners.clear();
      entry.refs = 0;
    } else {
      this._removeOwnerCount(entry, ownerId, 1);
    }
    if (entry.refs <= 0) {
      if (ownerId === undefined) this._destroyEntry(entry, 'NDI receiver was stopped.');
      else this._releaseEntry(entry, 'NDI receiver was stopped before it finished.');
    }
    return true;
  }

  releaseOwner(ownerId) {
    const id = ownerId === undefined || ownerId === null ? 'unknown' : String(ownerId);
    for (const entry of [...this.entries.values()]) {
      const count = entry.owners.get(id) || 0;
      if (count <= 0) continue;
      entry.owners.delete(id);
      entry.refs = Math.max(0, entry.refs - count);
      if (entry.refs <= 0) {
        this._releaseEntry(entry, 'NDI receiver owner was destroyed.');
      }
    }
  }

  reconfigureAll(options) {
    const normalized = normalizeNdiOptions(options);
    for (const entry of [...this.entries.values()]) {
      if (entry.stopping) continue;
      if (JSON.stringify(entry.options) === JSON.stringify(normalized)) continue;
      if (entry.refs <= 0) {
        // Paused sources have no live stream URL in use; the next acquire
        // starts a fresh receiver with the new settings.
        this._destroyEntry(entry, 'NDI receiver settings changed.');
        continue;
      }
      if (entry.state === 'failed') {
        entry.options = normalized;
        continue;
      }
      if (
        entry.state === 'ready' ||
        entry.state === 'recovering' ||
        entry.state === 'starting'
      ) {
        this._restartWithOptions(entry, normalized);
      } else {
        entry.options = normalized;
      }
    }
  }

  _restartWithOptions(entry, options) {
    if (entry.stopping) return;
    const oldProc = entry.proc;
    entry.options = options;
    if (oldProc) this._terminate(entry, oldProc);
    entry.generation += 1;
    entry.proc = null;
    this._clear(entry, 'startupTimer');
    this._clear(entry, 'recoveryTimer');
    this._clear(entry, 'idleTimer');
    entry.state = 'recovering';
    entry.streamUrl = null;
    entry.audioUrl = null;
    entry.lastError = '';
    entry.recoveryAttempts = 0;
    entry.readyAt = null;
    this._notify({
      key: entry.key,
      source: entry.sourceName,
      state: 'recovering',
      attempt: 0,
      maxAttempts: this.maxRecoveryAttempts
    });
    this._launch(entry, true);
  }

  shutdownAll() {
    for (const entry of [...this.entries.values()]) {
      this._destroyEntry(entry, 'Application is shutting down.');
    }
  }

  start({ key, sourceName, ownerId, options } = {}) {
    if (!key || !sourceName) {
      return Promise.resolve({ native: false, error: 'An NDI source name is required.' });
    }
    let entry = this.entries.get(key);
    if (entry && entry.sourceName !== sourceName) {
      return Promise.resolve({
        native: false,
        error: `NDI receiver key "${key}" is already owned by another source.`
      });
    }

    if (entry && entry.state === 'paused' && options) {
      const requested = normalizeNdiOptions(options);
      if (JSON.stringify(requested) !== JSON.stringify(entry.options)) {
        this._destroyEntry(entry, 'NDI receiver settings changed.');
        entry = null;
      }
    }

    const created = !entry;
    if (created) {
      entry = this._createEntry(key, sourceName, options);
      this.entries.set(key, entry);
    }
    this._addOwner(entry, ownerId);

    if (entry.state === 'paused' && entry.streamUrl && entry.proc) {
      this._clear(entry, 'idleTimer');
      entry.state = 'ready';
      return Promise.resolve({
        native: true,
        engine: 'ndi',
        streamUrl: entry.streamUrl,
        audioUrl: entry.audioUrl
      });
    }

    if (entry.state === 'ready' && entry.streamUrl) {
      return Promise.resolve({
        native: true,
        engine: 'ndi',
        streamUrl: entry.streamUrl,
        audioUrl: entry.audioUrl
      });
    }

    if (entry.state === 'failed') {
      // An explicit new acquire after the recovery budget was exhausted is a
      // fresh operator request: start the attempt counter again.
      entry.options = normalizeNdiOptions(options || entry.options);
      entry.state = 'starting';
      entry.lastError = '';
      entry.audioUrl = null;
      entry.recoveryAttempts = 0;
      entry.hasBeenReady = false;
      entry.readyAt = null;
      return new Promise((resolve) => {
        entry.waiters.push(resolve);
        this._launch(entry, false);
      });
    }

    if (created) {
      return new Promise((resolve) => {
        entry.waiters.push(resolve);
        this._launch(entry, false);
      });
    }

    return new Promise((resolve) => {
      entry.waiters.push(resolve);
    });
  }

  _launch(entry, recovering) {
    if (entry.stopping || entry.refs <= 0) return;
    this._clear(entry, 'startupTimer');
    this._clear(entry, 'recoveryTimer');
    this._clear(entry, 'killTimer');
    const bin = this.getBinary();
    if (!bin) {
      this._handleLaunchFailure(entry, this.missingMessage());
      return;
    }

    entry.state = recovering ? 'recovering' : 'starting';
    entry.streamUrl = null;
    entry.audioUrl = null;
    entry.lastError = '';
    const generation = ++entry.generation;
    let proc;
    try {
      proc = this.spawn(bin, buildNdiReceiverArgs(entry.sourceName, entry.options), {
        stdio: ['ignore', 'pipe', 'pipe']
      });
    } catch (error) {
      this._handleLaunchFailure(
        entry,
        error && error.message ? error.message : 'Could not start the NDI receiver.'
      );
      return;
    }
    if (!proc) {
      this._handleLaunchFailure(entry, 'Could not start the NDI receiver.');
      return;
    }
    entry.proc = proc;
    entry.stderrTail = '';
    let outBuffer = '';

    entry.startupTimer = this._timer(() => {
      entry.startupTimer = null;
      if (entry.proc !== proc || entry.generation !== generation) return;
      this._handleLaunchFailure(
        entry,
        'Timed out waiting for the NDI source. Make sure it is online and its name matches.'
      );
    }, this.startupTimeoutMs);

    const handleLine = (line) => {
      if (!line || entry.proc !== proc || entry.generation !== generation) return;
      let info;
      try {
        info = JSON.parse(line);
      } catch {
        return;
      }
      if (!info || typeof info !== 'object') return;
      if (info.ok && info.event === 'ready' && typeof info.url === 'string') {
        this._clear(entry, 'startupTimer');
        entry.state = 'ready';
        entry.streamUrl = info.url;
        entry.audioUrl = typeof info.audioUrl === 'string' ? info.audioUrl : null;
        entry.lastError = '';
        entry.readyAt = this.now();
        const wasRecovering = recovering || entry.recoveryAttempts > 0;
        entry.hasBeenReady = true;
        this._resolveWaiters(entry, {
          native: true,
          engine: 'ndi',
          streamUrl: info.url,
          audioUrl: entry.audioUrl
        });
        if (wasRecovering) {
          this._notify({
            key: entry.key,
            source: entry.sourceName,
            state: 'ready',
            streamUrl: info.url,
            audioUrl: entry.audioUrl,
            recovered: true
          });
        }
        return;
      }
      if (info.ok && info.event === 'audio' && typeof info.pcm === 'string') {
        this._notify({
          key: entry.key,
          source: entry.sourceName,
          state: 'audio',
          sampleRate: info.sampleRate,
          channels: info.channels,
          samples: info.samples,
          timestamp: info.timestamp,
          timecode: info.timecode,
          pcm: info.pcm,
          ownerIds: [...entry.owners.keys()]
        });
        return;
      }
      if (info.ok && info.event === 'timeout') {
        this._notify({ key: entry.key, source: entry.sourceName, state: 'timeout' });
        return;
      }
      if (info.ok && info.event === 'resumed' && entry.state === 'ready' && entry.streamUrl) {
        this._notify({
          key: entry.key,
          source: entry.sourceName,
          state: 'ready',
          streamUrl: entry.streamUrl,
          audioUrl: entry.audioUrl,
          recovered: true,
          timeoutResumed: true
        });
        return;
      }
      if (info.ok === false) {
        const message =
          typeof info.error === 'string' && info.error
            ? info.error
            : 'The NDI receiver reported an error.';
        if (entry.state === 'starting' || entry.state === 'recovering') {
          this._handleLaunchFailure(entry, message);
        } else if (entry.state === 'ready') {
          this._handleProcessFailure(entry, proc, message);
        }
      }
    };

    if (proc.stdout) {
      proc.stdout.on('data', (chunk) => {
        if (entry.proc !== proc || entry.generation !== generation) return;
        outBuffer += chunk.toString('utf8');
        let newline;
        while ((newline = outBuffer.indexOf('\n')) >= 0) {
          const line = outBuffer.slice(0, newline).trim();
          outBuffer = outBuffer.slice(newline + 1);
          handleLine(line);
        }
      });
    }
    if (proc.stderr) {
      proc.stderr.on('data', (chunk) => {
        if (entry.proc !== proc) return;
        entry.stderrTail = (entry.stderrTail + chunk.toString('utf8')).slice(-2000);
      });
    }
    if (typeof proc.once === 'function') {
      proc.once('error', (error) => {
        if (entry.proc !== proc || entry.generation !== generation) return;
        this._handleProcessFailure(
          entry,
          proc,
          error && error.message ? error.message : 'The NDI receiver failed to start.'
        );
      });
      proc.once('close', (code, signal) => {
        if (entry.proc !== proc || entry.stopping || entry.generation !== generation) return;
        const detail = signal
          ? `signal ${signal}`
          : code !== null && code !== undefined
          ? `exit code ${code}`
          : 'closing';
        const message = entry.stderrTail.trim()
          ? `The NDI receiver stopped unexpectedly (${detail}): ${entry.stderrTail.trim()}`
          : `The NDI receiver stopped unexpectedly (${detail}).`;
        this._handleProcessFailure(entry, proc, message);
      });
    }
  }

  _handleProcessFailure(entry, proc, message) {
    if (entry.proc !== proc) return;
    entry.proc = null;
    this._clear(entry, 'startupTimer');
    this._clear(entry, 'killTimer');
    this._terminate(entry, proc);
    const state = entry.state;
    entry.streamUrl = null;
    entry.audioUrl = null;
    this._clear(entry, 'idleTimer');
    if (state === 'paused') {
      // A background receiver failed while nobody was viewing it. Keep the
      // entry so the next acquire retries it, but do not wake its owners.
      entry.state = 'failed';
      entry.lastError = message;
      entry.readyAt = null;
      return;
    }
    if (state === 'starting' || state === 'recovering') {
      this._handleLaunchFailure(entry, message);
      return;
    }
    if (state !== 'ready') return;
    if (entry.readyAt !== null && this.now() - entry.readyAt >= this.stableAfterMs) {
      entry.recoveryAttempts = 0;
    }
    entry.state = 'recovering';
    entry.lastError = message;
    this._scheduleRecovery(entry, message);
  }

  _handleLaunchFailure(entry, message) {
    const proc = entry.proc;
    if (proc) {
      entry.proc = null;
      this._terminate(entry, proc);
    } else {
      // A failed spawn may never have produced a process; stop any escalation.
      this._clear(entry, 'killTimer');
    }
    this._clear(entry, 'startupTimer');
    entry.streamUrl = null;
    entry.lastError = message;

    if (entry.state === 'recovering') {
      this._scheduleRecovery(entry, message);
      return;
    }
    this._failEntry(entry, message, { retryExhausted: false, notify: false });
  }

  _scheduleRecovery(entry, message) {
    if (entry.stopping || entry.refs <= 0) return;
    if (entry.recoveryAttempts >= this.maxRecoveryAttempts) {
      this._failEntry(entry, message, { retryExhausted: true, notify: true });
      return;
    }
    entry.recoveryAttempts += 1;
    entry.state = 'recovering';
    entry.lastError = message;
    const attempt = entry.recoveryAttempts;
    this._notify({
      key: entry.key,
      source: entry.sourceName,
      state: 'recovering',
      error: message,
      attempt,
      maxAttempts: this.maxRecoveryAttempts
    });
    const delay = Math.min(
      this.recoveryMaxDelayMs,
      this.recoveryBaseDelayMs * 2 ** Math.max(0, attempt - 1)
    );
    this._clear(entry, 'recoveryTimer');
    entry.recoveryTimer = this._timer(() => {
      entry.recoveryTimer = null;
      if (entry.stopping || entry.refs <= 0) return;
      if (this.entries.get(entry.key) !== entry) return;
      this._launch(entry, true);
    }, delay);
  }

  _failEntry(entry, message, { retryExhausted, notify }) {
    const proc = entry.proc;
    entry.proc = null;
    this._clearTimers(entry);
    entry.state = 'failed';
    entry.streamUrl = null;
    entry.audioUrl = null;
    entry.lastError = message;
    entry.readyAt = null;
    this._terminate(entry, proc);
    this._resolveWaiters(entry, { native: false, error: message });
    if (notify) {
      this._notify({
        key: entry.key,
        source: entry.sourceName,
        state: 'error',
        error: message,
        retryExhausted: Boolean(retryExhausted),
        attempts: entry.recoveryAttempts,
        maxAttempts: this.maxRecoveryAttempts
      });
    }
  }
}

module.exports = {
  NdiReceiverManager,
  normalizeNdiOptions,
  buildNdiReceiverArgs
};
