'use strict';

/**
 * Broadcast session registry.
 *
 * Owns the lifecycle of every live stream / recording encoder process and the
 * resources that feed it.  Electron's main process asks this module for a
 * session instead of keeping loose globals such as `activeStreamProcess`.
 *
 * Key invariants:
 *  - At most one stream session and one recording session can be starting or
 *    active at a time.  Concurrent starts are rejected; starts wait for an
 *    in-flight stop to finish before initialising a new encoder.
 *  - Every process, server and socket is attached to its session.  Delayed
 *    events from an old session can never clear or emit for a newer one:
 *    close handlers are bound to the session identity and the process object.
 *  - Stops are single-flight and resolve only after the owned process has
 *    closed (or the bounded force-kill window has expired).
 *  - Start and shutdown have cancellation tokens.  Cancelling a start makes
 *    the start promise settle promptly and kills/disposes any resource that a
 *    slow initializer attaches afterwards.
 *  - Renderer crash/reload, window destruction and application quit use
 *    owner-scoped or global shutdown paths.  Those paths suppress terminal
 *    events so a reloaded renderer never receives stale session events.
 */

const crypto = require('crypto');

class CancellationError extends Error {
  constructor(reason) {
    super(reason || 'Operation cancelled.');
    this.name = 'CancellationError';
    this.cancelled = true;
  }
}

class CancellationToken {
  constructor() {
    this.cancelled = false;
    this.reason = null;
    this.listeners = new Set();
  }

  cancel(reason) {
    if (this.cancelled) return;
    this.cancelled = true;
    this.reason = reason || 'Operation cancelled.';
    const listeners = [...this.listeners];
    this.listeners.clear();
    for (const listener of listeners) {
      try {
        listener(this.reason);
      } catch {
        /* a listener must not break cancellation */
      }
    }
  }

  onCancel(listener) {
    if (typeof listener !== 'function') return () => {};
    if (this.cancelled) {
      listener(this.reason);
      return () => {};
    }
    this.listeners.add(listener);
    return () => this.listeners.delete(listener);
  }

  throwIfCancelled() {
    if (this.cancelled) throw new CancellationError(this.reason);
  }
}

/** Resolves/rejects with `promise`, but rejects promptly when the token cancels. */
function raceWithCancellation(promise, token) {
  if (!token) return Promise.resolve(promise);
  if (token.cancelled) return Promise.reject(new CancellationError(token.reason));
  return new Promise((resolve, reject) => {
    let settled = false;
    const removeListener = token.onCancel((reason) => {
      if (settled) return;
      settled = true;
      reject(new CancellationError(reason));
    });
    Promise.resolve(promise).then(
      (value) => {
        if (settled) return;
        settled = true;
        removeListener();
        resolve(value);
      },
      (error) => {
        if (settled) return;
        settled = true;
        removeListener();
        reject(error);
      }
    );
  });
}

const delay = (ms) =>
  new Promise((resolve) => {
    const timer = setTimeout(resolve, Math.max(0, Number(ms) || 0));
    if (typeof timer.unref === 'function') timer.unref();
  });

const KIND_LABELS = {
  stream: 'A stream',
  recording: 'A recording'
};

class BroadcastSession {
  constructor(registry, { id, kind, ownerId, meta, createdAt }) {
    this.registry = registry;
    this.id = id;
    this.kind = kind;
    this.ownerId = ownerId;
    this.meta = { ...(meta || {}) };
    this.createdAt = createdAt;
    this.startedAt = null;
    this.state = 'starting'; // starting | running | stopping | closed
    this.initToken = new CancellationToken();
    this.shutdownToken = new CancellationToken();
    this.process = null;
    this.knownProcessIds = new Set();
    this.stoppingAt = null;
    this.resources = new Map();
    this.resourceSeq = 0;
    this.webcodecs = {
      server: null,
      audioServer: null,
      videoRes: null,
      audioRes: null,
      port: null
    };
    this.result = null;
    this.error = null;
    this.finalized = false;
    this.finalizing = false;
    this.silent = false;
    this.wasRunning = false;
    this.terminalStateEmitted = false;
    this.endEventEmitted = false;
    this.stopReason = null;
    this.forceKillTimedOut = false;
    this.earlyExit = null;
    this.lastExit = null;
    this.closeWaiters = new Set();
    this.stopPromise = null;
    this.spawnError = null;
    this.childGroups = new Set();
    this.shutdownTiming = {};
    this.flushables = new Set();
    this.mediaFinalization = null;
    this.pendingStopError = null;
  }

  /** Emit an event only while this session is still the live owner. */
  emit(channel, payload) {
    this.registry._emitFromSession(this, channel, payload);
  }

  /**
   * Attach the one encoder process for this session.  Returns false when the
   * session has already been cancelled/finalized (the process is killed).
   */
  attachProcess(proc, options = {}) {
    if (!proc) throw new TypeError('attachProcess requires a child process.');
    if (this.process) throw new Error(`Session ${this.id} already has a process.`);
    if (this.finalized || this.state === 'closed' || this.initToken.cancelled || this.shutdownToken.cancelled) {
      try {
        proc.kill('SIGKILL');
      } catch {
        /* already gone */
      }
      return false;
    }

    this.process = proc;
    if (Number.isInteger(proc.pid) && proc.pid > 0) this.knownProcessIds.add(proc.pid);
    const onClose = typeof options.onClose === 'function' ? options.onClose : null;

    const finish = (code, signal, spawnError) => {
      if (this.finalized) return;
      if (this.process !== proc) return;
      this.process = null;
      this.lastExit = { code, signal };
      let info = {};
      try {
        if (onClose) info = onClose(code, signal, this) || {};
      } catch (error) {
        info = { error: error && error.message ? error.message : String(error) };
      }
      if (spawnError && !info.error) info.error = spawnError.message || String(spawnError);
      this.registry._resolveProcessWaiters(this);
      this.registry._handleProcessExit(this, info);
    };

    proc.once('close', (code, signal) => finish(code, signal));
    // Never let a missing binary / failed kill surface as an uncaught main error.
    proc.on('error', (error) => {
      if (this.process !== proc) return;
      this.spawnError = error;
      if (!proc.pid) finish(null, null, error);
    });
    return true;
  }

  /** Register a disposal callback tied to the session. */
  trackResource(resource) {
    if (!resource || typeof resource.dispose !== 'function') {
      throw new TypeError('trackResource requires an object with dispose().');
    }
    if (
      this.finalized ||
      this.state === 'stopping' ||
      this.initToken.cancelled ||
      this.shutdownToken.cancelled
    ) {
      try {
        resource.dispose();
      } catch {
        /* already disposed */
      }
      return () => {};
    }
    const key = ++this.resourceSeq;
    this.resources.set(key, resource);
    return () => {
      const current = this.resources.get(key);
      if (!current) return;
      this.resources.delete(key);
      try {
        current.dispose();
      } catch {
        /* already disposed */
      }
    };
  }

  trackServer(server, label = 'server') {
    return this.trackResource({
      kind: 'server',
      label,
      dispose: () => {
        try {
          server.close();
        } catch {
          /* already closed */
        }
      }
    });
  }

  trackSocket(socket, label = 'socket') {
    return this.trackResource({
      kind: 'socket',
      label,
      dispose: () => {
        try {
          socket.destroy();
        } catch {
          /* already destroyed */
        }
      }
    });
  }

  /**
   * Register a bounded media transport that must finish its outstanding
   * writes and send EOF to its input socket before the encoder is signalled.
   */
  trackFlushable(flushable) {
    if (!flushable || typeof flushable.shutdown !== 'function') {
      throw new TypeError('trackFlushable requires an object with shutdown().');
    }
    if (this.finalized || this.state === 'stopping' || this.state === 'closed') return () => {};
    this.flushables.add(flushable);
    return () => this.flushables.delete(flushable);
  }

  async flushTransports(timeoutMs) {
    const list = [...this.flushables];
    if (list.length === 0) {
      this.mediaFinalization = { flushed: true, transports: [] };
      return this.mediaFinalization;
    }
    const results = await Promise.all(
      list.map(async (transport) => {
        try {
          const stats = await transport.shutdown({ timeoutMs });
          return { ok: true, stats };
        } catch (error) {
          const message = error && error.message ? error.message : String(error);
          let stats = null;
          try {
            stats = typeof transport.getStats === 'function' ? transport.getStats() : null;
          } catch {
            stats = null;
          }
          return { ok: false, error: message, stats };
        }
      })
    );
    const failure = results.find((result) => !result.ok);
    this.flushables.clear();
    this.mediaFinalization = {
      flushed: !failure,
      ...(failure ? { error: failure.error } : {}),
      transports: results
    };
    return this.mediaFinalization;
  }

  /**
   * Track a helper process group (the native C engine runs FFmpeg in its own
   * process group).  Force termination signals these groups as well so an
   * unreaped child cannot outlive its supervisor.
   */
  trackChildGroup(pid) {
    const value = Number(pid);
    if (!Number.isInteger(value) || value <= 0 || value === process.pid) return;
    this.knownProcessIds.add(value);
    if (this.finalized) {
      try {
        this.registry.killProcessGroup(value, 'SIGKILL');
      } catch {
        /* already gone */
      }
      return;
    }
    this.childGroups.add(value);
  }

  /** Override registry grace periods for this process kind. */
  setShutdownTiming(timing = {}) {
    const next = { ...this.shutdownTiming };
    for (const key of ['eofGraceMs', 'termGraceMs', 'killGraceMs']) {
      if (timing[key] !== undefined && Number.isFinite(Number(timing[key]))) {
        next[key] = Math.max(0, Number(timing[key]));
      }
    }
    this.shutdownTiming = next;
  }

  disposeResources() {
    const resources = [...this.resources.values()];
    this.resources.clear();
    for (const resource of resources) {
      try {
        resource.dispose();
      } catch (error) {
        this.registry.logger?.warn?.(
          `[broadcast] ${this.kind} ${this.id} resource ${resource.kind || ''} dispose failed: ${
            error && error.message ? error.message : String(error)
          }`
        );
      }
    }
  }

  /** True when the session is still writing media for `ownerId`. */
  acceptsMediaFrom(ownerId) {
    if (this.finalized || this.state === 'starting' || this.state === 'closed') return false;
    if (ownerId !== undefined && ownerId !== null && this.ownerId !== ownerId) return false;
    return true;
  }

  /** Resolves true once the process has closed, false after timeout. */
  waitForProcessClose(timeoutMs) {
    if (!this.process || this.finalized) return Promise.resolve(true);
    return new Promise((resolve) => {
      let settled = false;
      const finish = (closed) => {
        if (settled) return;
        settled = true;
        clearTimeout(timer);
        this.closeWaiters.delete(waiter);
        resolve(closed);
      };
      const waiter = () => finish(true);
      this.closeWaiters.add(waiter);
      const timer = setTimeout(
        () => finish(false),
        Math.max(0, Number(timeoutMs) || 0)
      );
      if (typeof timer.unref === 'function') timer.unref();
    });
  }

  kill(signal) {
    const proc = this.process;
    let sent = false;
    if (proc) {
      try {
        sent = proc.kill(signal) !== false;
      } catch (error) {
        this.registry.logger?.warn?.(
          `[broadcast] ${this.kind} ${this.id} kill(${signal}) failed: ${
            error && error.message ? error.message : String(error)
          }`
        );
      }
    }
    // A graceful signal is delivered to the supervisor only: the native
    // engine's own signal handler forwards one SIGINT to its FFmpeg group.
    // Escalating to SIGKILL must also reach the nested group directly.
    if (signal === 'SIGKILL') {
      for (const pid of this.childGroups) {
        try {
          this.registry.killProcessGroup(pid, signal);
        } catch {
          /* group already gone */
        }
      }
    }
    return sent;
  }
}

class BroadcastSessionRegistry {
  constructor(options = {}) {
    this.emit = typeof options.emit === 'function' ? options.emit : () => {};
    this.onActiveChange =
      typeof options.onActiveChange === 'function' ? options.onActiveChange : () => {};
    this.now = typeof options.now === 'function' ? options.now : Date.now;
    this.idFactory = typeof options.idFactory === 'function' ? options.idFactory : null;
    this.logger = options.logger || console;
    this.onSessionCreated =
      typeof options.onSessionCreated === 'function' ? options.onSessionCreated : () => {};
    this.onSessionFinalized =
      typeof options.onSessionFinalized === 'function' ? options.onSessionFinalized : () => {};

    this.flushDelayMs = options.flushDelayMs !== undefined ? Math.max(0, Number(options.flushDelayMs) || 0) : 250;
    this.eofGraceMs = options.eofGraceMs !== undefined ? Math.max(0, Number(options.eofGraceMs) || 0) : 2000;
    this.termGraceMs = options.termGraceMs !== undefined ? Math.max(0, Number(options.termGraceMs) || 0) : 2000;
    this.killGraceMs = options.killGraceMs !== undefined ? Math.max(0, Number(options.killGraceMs) || 0) : 1500;
    this.killSignal = options.killSignal || 'SIGINT';
    this.mediaFlushTimeoutMs =
      options.mediaFlushTimeoutMs !== undefined
        ? Math.max(0, Number(options.mediaFlushTimeoutMs) || 0)
        : 5000;
    this.killProcessGroup =
      typeof options.killProcessGroup === 'function'
        ? options.killProcessGroup
        : (pid, signal) => {
            if (process.platform === 'win32') return false;
            process.kill(-pid, signal);
            return true;
          };

    this.sessions = new Map();
    this.slots = {
      stream: this._createSlot('stream'),
      recording: this._createSlot('recording')
    };
    this.idSeq = 0;
    this.shuttingDown = false;
    this.shutdownInProgress = false;
    this.shutdownAllPromise = null;
    this.lastActive = false;
  }

  _createSlot(kind) {
    return {
      kind,
      activeId: null,
      starting: null, // { session, promise }
      stopping: null // Promise
    };
  }

  _slot(kind) {
    const slot = this.slots[kind];
    if (!slot) throw new Error(`Unknown broadcast session kind: ${kind}`);
    return slot;
  }

  _createId(kind) {
    this.idSeq += 1;
    if (this.idFactory) return String(this.idFactory(kind, this.idSeq));
    return `${kind}-${this.idSeq}-${crypto.randomUUID().slice(0, 8)}`;
  }

  _notifyActivityChange() {
    const active = this.hasActiveSessions();
    if (active === this.lastActive) return;
    this.lastActive = active;
    try {
      this.onActiveChange(active);
    } catch {
      /* callback errors must not break lifecycle */
    }
  }

  _active(kind) {
    const slot = this._slot(kind);
    if (!slot.activeId) return null;
    const session = this.sessions.get(slot.activeId) || null;
    if (session && session.finalized) return null;
    return session;
  }

  getActiveSession(kind, ownerId) {
    const session = this._active(kind);
    if (!session) return null;
    if (ownerId !== undefined && ownerId !== null && session.ownerId !== ownerId) return null;
    return session;
  }

  hasActiveSessions() {
    for (const kind of Object.keys(this.slots)) {
      const slot = this.slots[kind];
      if (slot.activeId) return true;
      if (slot.starting) return true;
    }
    return false;
  }

  describeActive() {
    const result = {};
    for (const kind of Object.keys(this.slots)) {
      const session = this._active(kind) || (this.slots[kind].starting && this.slots[kind].starting.session);
      if (session) {
        result[kind] = {
          id: session.id,
          ownerId: session.ownerId,
          state: session.state
        };
      }
    }
    return result;
  }

  _emitFromSession(session, channel, payload) {
    if (!session || session.finalized || session.silent) return;
    if (!this.sessions.has(session.id)) return;

    if (session.kind === 'stream') {
      if (channel === 'stream-state') {
        if (session.terminalStateEmitted || session.endEventEmitted) return;
        if (
          payload &&
          typeof payload === 'object' &&
          (payload.state === 'ended' || payload.state === 'error')
        ) {
          session.terminalStateEmitted = true;
        }
      }
      if (channel === 'stream-ended') {
        if (session.endEventEmitted) return;
        session.endEventEmitted = true;
      }
    } else if (session.kind === 'recording' && channel === 'recording-ended') {
      if (session.endEventEmitted) return;
      session.endEventEmitted = true;
    }

    let enriched = payload;
    if (payload && typeof payload === 'object' && !Array.isArray(payload)) {
      enriched = { ...payload, sessionId: session.id };
    }
    try {
      this.emit(session, channel, enriched);
    } catch (error) {
      this.logger?.warn?.(
        `[broadcast] ${session.kind} ${session.id} event "${channel}" failed: ${
          error && error.message ? error.message : String(error)
        }`
      );
    }
  }

  _resolveProcessWaiters(session) {
    const waiters = [...session.closeWaiters];
    session.closeWaiters.clear();
    for (const waiter of waiters) {
      try {
        waiter();
      } catch {
        /* waiter is internal */
      }
    }
  }

  _handleProcessExit(session, info) {
    if (session.finalized) return;
    if (session.state === 'starting') {
      // Do not emit terminal events for a session that never started.  The
      // in-flight start call observes earlyExit and returns an error result.
      session.earlyExit = info || {};
      return;
    }
    this._finalizeSession(session, info || {});
  }

  _finalizeSession(session, info = {}) {
    if (session.finalized || session.finalizing) return;
    session.finalizing = true;
    session.state = 'closed';
    if (!info.error && session.pendingStopError) {
      info = { ...info, error: session.pendingStopError };
    }
    session.error = info.error || session.error || null;
    session.disposeResources();
    // Any still-tracked native helper group must not survive its supervisor.
    for (const pid of session.childGroups) {
      try {
        this.killProcessGroup(pid, 'SIGKILL');
      } catch {
        /* already gone */
      }
    }
    session.childGroups.clear();
    this._resolveProcessWaiters(session);

    const slot = this._slot(session.kind);
    if (slot.activeId === session.id) slot.activeId = null;

    const announce = session.wasRunning && !session.silent;
    if (announce) {
      if (session.kind === 'stream') {
        if (!session.terminalStateEmitted) {
          const terminal = info.error
            ? { state: 'error', error: info.error }
            : { state: 'ended' };
          this._emitFromSession(session, 'stream-state', terminal);
        }
        if (!session.endEventEmitted) this._emitFromSession(session, 'stream-ended', {});
      } else if (session.kind === 'recording') {
        if (!session.endEventEmitted) {
          const ended = {
            filePath: info.filePath || session.meta.filePath || '',
            code: info.code !== undefined ? info.code : null,
            success: !info.error
          };
          if (info.error) ended.error = info.error;
          this._emitFromSession(session, 'recording-ended', ended);
        }
      }
    }

    session.finalized = true;
    session.finalizing = false;
    try {
      this.onSessionFinalized(session, info || {});
    } catch (error) {
      this.logger?.warn?.(
        `[broadcast] diagnostics session-finalized hook failed: ${
          error && error.message ? error.message : String(error)
        }`
      );
    }
    this.sessions.delete(session.id);
    this._notifyActivityChange();
  }

  async _abortInitialization(session, failure) {
    // A start that failed/was cancelled must never announce a terminal stream
    // or recording event; the IPC caller receives the failure result instead.
    session.silent = true;
    session.shutdownToken.cancel('initialization-aborted');
    if (session.process) {
      await this._shutdownSession(session, {
        reason: 'initialization-failed',
        silent: true,
        flush: false
      }).catch(() => {});
    } else {
      session.disposeResources();
      this._finalizeSession(session, failure || {});
    }
  }

  async _runStart(slot, session, initialize) {
    let result;
    try {
      result = await raceWithCancellation(Promise.resolve().then(() => initialize(session)), session.initToken);
    } catch (error) {
      result = {
        success: false,
        error: error && error.message ? error.message : String(error),
        cancelled: error instanceof CancellationError || session.initToken.cancelled
      };
    }

    const canActivate =
      !session.initToken.cancelled &&
      !session.earlyExit &&
      session.state === 'starting' &&
      result &&
      result.success !== false;

    if (canActivate) {
      session.state = 'running';
      session.wasRunning = true;
      session.startedAt = this.now();
      session.result = result;
      slot.activeId = session.id;
      slot.starting = null;
      this._notifyActivityChange();
      return { ...result, sessionId: session.id };
    }

    // Start failed, was cancelled, or the encoder exited during startup.
    let failure = result && typeof result === 'object' ? result : {};
    if (failure.success !== false) {
      const reason =
        (session.earlyExit && session.earlyExit.error) ||
        (session.initToken.cancelled ? session.initToken.reason : null) ||
        'The encoder exited during startup.';
      failure = { success: false, error: reason, cancelled: session.initToken.cancelled };
    } else if (session.initToken.cancelled && !failure.error) {
      failure = { ...failure, error: session.initToken.reason || 'Start was cancelled.' };
    }
    if (!session.initToken.cancelled) session.initToken.cancel(failure.error || 'start-failed');
    await this._abortInitialization(session, failure);
    if (slot.starting && slot.starting.session === session) slot.starting = null;
    this._notifyActivityChange();
    return { ...failure, success: false };
  }

  /**
   * Start the one session of `kind`.  `initialize(session)` may await and
   * must observe `session.initToken` before/after awaits.  Its resolved object
   * is returned to the caller (with a sessionId added).
   */
  async startSession(kind, ownerId, initialize, meta = {}) {
    const slot = this._slot(kind);
    const label = KIND_LABELS[kind] || kind;
    if (typeof initialize !== 'function') throw new TypeError('initialize must be a function.');
    if (this.shuttingDown || this.shutdownInProgress) {
      return { success: false, error: 'The application is shutting down.' };
    }
    // A stop in progress (including one cancelling an in-flight start) owns
    // the slot.  Wait for it before deciding whether init can begin.
    if (slot.stopping) {
      try {
        await slot.stopping;
      } catch {
        /* the prior stop reports its own error */
      }
      if (this.shuttingDown || this.shutdownInProgress) {
        return { success: false, error: 'The application is shutting down.' };
      }
      if (slot.starting) {
        return { success: false, error: `${label} is already starting.` };
      }
      if (slot.activeId) {
        return { success: false, error: `${label} is already running.` };
      }
    }
    if (slot.starting) {
      return { success: false, error: `${label} is already starting.` };
    }
    if (slot.activeId) {
      return { success: false, error: `${label} is already running.` };
    }

    const session = new BroadcastSession(this, {
      id: this._createId(kind),
      kind,
      ownerId,
      meta,
      createdAt: this.now()
    });
    const starting = { session, promise: null };
    slot.starting = starting;
    this.sessions.set(session.id, session);
    try {
      this.onSessionCreated(session);
    } catch (error) {
      this.logger?.warn?.(
        `[broadcast] diagnostics session-created hook failed: ${
          error && error.message ? error.message : String(error)
        }`
      );
    }
    this._notifyActivityChange();
    const promise = this._runStart(slot, session, initialize);
    starting.promise = promise;
    return promise;
  }

  /**
   * Stop the active session of `kind`.
   *
   * options.ownerId restricts the stop to a session owned by that renderer;
   * a stale renderer cannot stop a newer window's session.
   */
  stopSession(kind, options = {}) {
    const slot = this._slot(kind);
    if (slot.stopping) return slot.stopping;

    const ownerId = options.ownerId;
    const starting = slot.starting;
    const active = this._active(kind);
    const session = active || (starting && starting.session) || null;
    if (!session) return Promise.resolve({ success: true, sessionId: null });
    if (ownerId !== undefined && ownerId !== null && session.ownerId !== ownerId) {
      return Promise.resolve({ success: true, ignored: true, sessionId: session.id });
    }

    const promise = (async () => {
      let target = this._active(kind);
      if (starting && starting.session === session) {
        session.initToken.cancel(options.reason || 'stop-requested');
        try {
          await starting.promise;
        } catch {
          /* start failure is returned by the start call */
        }
        target = this._active(kind);
      }
      if (!target) return { success: true, sessionId: session.id };
      if (ownerId !== undefined && ownerId !== null && target.ownerId !== ownerId) {
        return { success: true, ignored: true, sessionId: target.id };
      }
      return this._shutdownSession(target, options);
    })();

    slot.stopping = promise;
    const clear = () => {
      if (slot.stopping === promise) slot.stopping = null;
    };
    promise.then(clear, clear);
    return promise;
  }

  _shutdownSession(session, options = {}) {
    if (session.stopPromise) return session.stopPromise;
    if (session.finalized) {
      return Promise.resolve({ success: true, sessionId: session.id });
    }
    session.silent = session.silent || Boolean(options.silent);
    session.stopReason = options.reason || 'stop-requested';
    session.state = 'stopping';
    if (session.stoppingAt === null) session.stoppingAt = this.now();
    session.shutdownToken.cancel(session.stopReason);
    if (options.error) {
      session.pendingStopError = String(options.error);
      session.error = session.pendingStopError;
    }

    const promise = (async () => {
      try {
        if (options.flush !== false && this.flushDelayMs > 0) {
          await delay(this.flushDelayMs);
        }
        if (options.flush !== false) {
          const media = await session.flushTransports(this.mediaFlushTimeoutMs);
          if (!media.flushed && media.error) {
            if (!session.pendingStopError) {
              session.pendingStopError = `Media transport failed to finalize: ${media.error}`;
            }
            if (!session.error) session.error = session.pendingStopError;
          }
        }

        // Seal the producer side.  Keep the process/session discoverable until
        // it has actually closed so final IPC media chunks still route here.
        session.disposeResources();
        const proc = session.process;
        if (proc && proc.stdin && !proc.stdin.destroyed && !proc.stdin.writableEnded) {
          try {
            proc.stdin.end();
          } catch {
            /* already closed */
          }
        }

        const eofGraceMs =
          session.shutdownTiming.eofGraceMs !== undefined
            ? session.shutdownTiming.eofGraceMs
            : this.eofGraceMs;
        const termGraceMs =
          session.shutdownTiming.termGraceMs !== undefined
            ? session.shutdownTiming.termGraceMs
            : this.termGraceMs;
        const killGraceMs =
          session.shutdownTiming.killGraceMs !== undefined
            ? session.shutdownTiming.killGraceMs
            : this.killGraceMs;

        let closed = await session.waitForProcessClose(eofGraceMs);
        if (!closed && session.process) {
          session.kill(this.killSignal);
          closed = await session.waitForProcessClose(termGraceMs);
        }
        if (!closed && session.process) {
          session.kill('SIGKILL');
          closed = await session.waitForProcessClose(killGraceMs);
        }
        if (!closed && session.process) {
          session.forceKillTimedOut = true;
          const message = `${KIND_LABELS[session.kind] || session.kind} process did not close after SIGKILL.`;
          this.logger?.warn?.(`[broadcast] ${message} (session ${session.id})`);
          this._finalizeSession(session, { error: message, forced: true });
        }
        if (!session.finalized) this._finalizeSession(session, {});
        return {
          success: !session.forceKillTimedOut && !session.pendingStopError && !session.error,
          sessionId: session.id,
          ...(session.error ? { error: session.error } : {}),
          ...(session.mediaFinalization ? { media: session.mediaFinalization } : {})
        };
      } catch (error) {
        const message = error && error.message ? error.message : String(error);
        if (!session.finalized) this._finalizeSession(session, { error: message });
        return { success: false, sessionId: session.id, error: message };
      }
    })();
    session.stopPromise = promise;
    return promise;
  }

  /** Stop every session owned by a renderer (crash, reload, destroyed). */
  stopForOwner(ownerId, reason = 'renderer-gone') {
    const tasks = [];
    for (const kind of Object.keys(this.slots)) {
      const slot = this.slots[kind];
      const session =
        this._active(kind) || (slot.starting && slot.starting.session) || null;
      if (!session || session.ownerId !== ownerId) continue;
      // Even if a stop is already in flight, make sure its terminal events
      // cannot leak into the renderer that just went away.
      session.silent = true;
      tasks.push(
        this.stopSession(kind, {
          ownerId,
          reason,
          silent: true,
          flush: false
        })
      );
    }
    return Promise.all(tasks).then((results) => ({ success: true, results }));
  }

  /** Application shutdown: stop both stream and recording, and block new starts. */
  shutdownAll(reason = 'app-quit', options = {}) {
    if (this.shutdownAllPromise) return this.shutdownAllPromise;
    const blockPermanently = options.blockNewStarts !== false;
    if (blockPermanently) this.shuttingDown = true;
    this.shutdownInProgress = true;
    const tasks = [];
    for (const kind of Object.keys(this.slots)) {
      const slot = this.slots[kind];
      const session =
        this._active(kind) || (slot.starting && slot.starting.session) || null;
      if (!session) continue;
      tasks.push(
        this.stopSession(kind, {
          reason,
          silent: true,
          flush: false
        })
      );
    }
    this.shutdownAllPromise = Promise.all(tasks)
      .then((results) => ({ success: true, results }))
      .finally(() => {
        this.shutdownInProgress = false;
        this.shutdownAllPromise = null;
      });
    return this.shutdownAllPromise;
  }
}

module.exports = {
  BroadcastSessionRegistry,
  BroadcastSession,
  CancellationToken,
  CancellationError,
  raceWithCancellation,
  KIND_LABELS
};
