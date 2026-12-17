'use strict';

/**
 * Bounded, ordered media transport for one encoder input.
 *
 * Renderer packets arrive through IPC invoke.  A write resolves only after the
 * packet is handed to the Node stream/socket and, when the write reported
 * backpressure, the stream's 'drain' event has arrived.  The renderer therefore
 * cannot push an unbounded number of packets into this process.
 *
 * Policies:
 *  - 'bytes' (WebM): never drop/coalesce/reorder a chunk.  Overflow is fatal.
 *  - 'audio' (ADTS packets): never drop/reorder a packet.  Overflow is fatal.
 *  - 'video' (H.264 access units): on queue overflow, switch to
 *    "awaiting keyframe", drop queued and incoming non-key packets, and accept
 *    the next keyframe (IDR) before resuming normal frames.  A caller that
 *    awaits `write()` receives an acknowledgement telling it a keyframe is
 *    needed, so the encoder can request one.
 *
 * The transport also tracks readiness (a WebCodecs socket may not be connected
 * yet), outstanding writes, queue high-water marks, drains and drops.
 */

class MediaTransportError extends Error {
  constructor(message, code = 'transport-error') {
    super(message);
    this.name = 'MediaTransportError';
    this.code = code;
  }
}

class MediaTransport {
  constructor({
    label = 'media',
    mode = 'bytes',
    maxQueuedBytes = 8 * 1024 * 1024,
    maxQueuedPackets = 2048,
    endSinkOnShutdown = false,
    onFatal = null,
    onInfo = null,
    sink = null
  } = {}) {
    this.label = label;
    this.mode = mode;
    this.maxQueuedBytes = Math.max(1, Number(maxQueuedBytes) || 1);
    this.maxQueuedPackets = Math.max(1, Number(maxQueuedPackets) || 1);
    this.endSinkOnShutdown = Boolean(endSinkOnShutdown);
    this.onFatal = typeof onFatal === 'function' ? onFatal : null;
    this.onInfo = typeof onInfo === 'function' ? onInfo : null;

    this.sink = null;
    this.ready = false;
    this.queue = [];
    this.queuedBytes = 0;
    this.inFlight = null;
    this.inFlightBytes = 0;
    this.writing = false;
    this.writeInProgress = false;
    this.callbackDone = false;
    this.drainPending = false;
    this.closed = false;
    this.shuttingDown = false;
    this.failed = null;
    this.awaitingKeyframe = false;
    this.infoDropped = false;
    this.sequence = 0;

    this.stats = {
      packetsReceived: 0,
      packetsWritten: 0,
      bytesWritten: 0,
      droppedPackets: 0,
      droppedBytes: 0,
      keyframesWritten: 0,
      recoveries: 0,
      drains: 0,
      backpressureEvents: 0,
      maxQueuedBytes: 0,
      maxQueuedPackets: 0,
      shutdowns: 0
    };

    this.readyWaiters = new Set();
    this.flushWaiters = new Set();

    this.handleDrain = () => {
      if (!this.drainPending) return;
      this.drainPending = false;
      this.stats.drains += 1;
      this.maybeFinishWrite();
    };
    this.handleSinkError = (error) => {
      const message = error && error.message ? error.message : String(error);
      this.fail(
        new MediaTransportError(`${this.label} connection failed: ${message}`, 'sink-error')
      );
    };
    this.handleSinkClose = () => {
      if (this.closed || this.failed || this.shuttingDown) return;
      this.fail(
        new MediaTransportError(`${this.label} connection closed unexpectedly.`, 'disconnected')
      );
    };

    if (sink) this.attachSink(sink);
  }

  attachSink(sink) {
    if (!sink || typeof sink.write !== 'function') {
      throw new TypeError('MediaTransport requires a writable sink.');
    }
    if (this.sink || this.closed || this.failed) return false;
    if (sink.destroyed || sink.writableEnded) return false;
    this.sink = sink;
    this.ready = true;
    sink.on('drain', this.handleDrain);
    sink.on('error', this.handleSinkError);
    sink.on('close', this.handleSinkClose);
    for (const waiter of [...this.readyWaiters]) {
      clearTimeout(waiter.timer);
      this.readyWaiters.delete(waiter);
      waiter.resolve();
    }
    return true;
  }

  waitForReady(timeoutMs = 10000) {
    if (this.ready) return Promise.resolve();
    if (this.failed) return Promise.reject(this.failed);
    if (this.closed) {
      return Promise.reject(new MediaTransportError(`${this.label} transport is closed.`, 'closed'));
    }
    return new Promise((resolve, reject) => {
      const waiter = { resolve, reject, timer: null };
      waiter.timer = setTimeout(() => {
        this.readyWaiters.delete(waiter);
        reject(
          new MediaTransportError(
            `${this.label} connection was not ready within ${Math.max(0, Number(timeoutMs) || 0)} ms.`,
            'not-ready'
          )
        );
      }, Math.max(0, Number(timeoutMs) || 0));
      if (typeof waiter.timer.unref === 'function') waiter.timer.unref();
      this.readyWaiters.add(waiter);
    });
  }

  write(packet, { key = false } = {}) {
    if (this.failed) return Promise.reject(this.failed);
    if (this.closed || this.shuttingDown) {
      return Promise.reject(
        new MediaTransportError(`${this.label} transport is shutting down.`, 'closed')
      );
    }
    if (!this.ready || !this.sink) {
      return Promise.reject(
        new MediaTransportError(`${this.label} connection is not ready.`, 'not-ready')
      );
    }

    let buffer;
    try {
      buffer = Buffer.isBuffer(packet) ? packet : Buffer.from(packet);
    } catch {
      return Promise.reject(
        new MediaTransportError(`${this.label} packet is not binary data.`, 'invalid-packet')
      );
    }
    const bytes = buffer.length;
    const sequence = ++this.sequence;
    const isKey = this.mode === 'video' && key === true;
    this.stats.packetsReceived += 1;

    if (this.mode === 'video') {
      if (this.awaitingKeyframe && !isKey) {
        this.recordDrop(buffer);
        return Promise.resolve({
          accepted: false,
          dropped: true,
          needKeyframe: true,
          sequence,
          key: false
        });
      }

      const wouldOverflow =
        bytes > this.maxQueuedBytes ||
        this.queuedBytes + bytes > this.maxQueuedBytes ||
        this.queue.length >= this.maxQueuedPackets;
      if (wouldOverflow) {
        if (bytes > this.maxQueuedBytes) {
          const error = new MediaTransportError(
            `${this.label} packet is ${bytes} bytes, above the ${this.maxQueuedBytes} byte queue limit.`,
            'overflow'
          );
          this.fail(error);
          return Promise.reject(error);
        }
        this.beginVideoRecovery(
          `${this.label} queue exceeded ${Math.round(this.maxQueuedBytes / 1024)} KiB; dropping until the next keyframe.`
        );
        if (!isKey) {
          this.recordDrop(buffer);
          return Promise.resolve({
            accepted: false,
            dropped: true,
            needKeyframe: true,
            sequence,
            key: false
          });
        }
      }
    } else if (
      bytes > this.maxQueuedBytes ||
      this.queuedBytes + bytes > this.maxQueuedBytes ||
      this.queue.length >= this.maxQueuedPackets
    ) {
      const error = new MediaTransportError(
        `${this.label} queue overflow (${this.queuedBytes + bytes} bytes queued, limit ${this.maxQueuedBytes}). ` +
          'Media cannot be dropped safely, so the stream must stop.',
        'overflow'
      );
      this.fail(error);
      return Promise.reject(error);
    }

    const item = {
      buffer,
      bytes,
      key: isKey,
      sequence,
      resolve: null,
      reject: null
    };
    const promise = new Promise((resolve, reject) => {
      item.resolve = resolve;
      item.reject = reject;
    });
    this.queue.push(item);
    this.queuedBytes += bytes;
    this.updateHighWater();

    if (this.mode === 'video') {
      if (this.awaitingKeyframe && isKey) {
        this.awaitingKeyframe = false;
        this.infoDropped = false;
      }
    }

    this.pump();
    return promise;
  }

  recordDrop(buffer) {
    this.stats.droppedPackets += 1;
    this.stats.droppedBytes += buffer.length;
  }

  beginVideoRecovery(message) {
    if (this.awaitingKeyframe) return;
    this.awaitingKeyframe = true;
    this.infoDropped = false;
    this.stats.recoveries += 1;
    if (this.onInfo) {
      try {
        this.onInfo(message);
      } catch {
        /* logging must not break transport */
      }
    }
    const dropped = this.queue;
    this.queue = [];
    this.queuedBytes = 0;
    for (const item of dropped) {
      this.recordDrop(item.buffer);
      item.resolve({
        accepted: false,
        dropped: true,
        needKeyframe: true,
        sequence: item.sequence,
        key: false
      });
    }
    this.updateHighWater();
    this.pump();
  }

  pump() {
    if (this.closed || this.failed || this.writing || !this.sink) return;
    const item = this.queue.shift();
    if (!item) {
      this.maybeResolveIdle();
      return;
    }
    this.queuedBytes -= item.bytes;
    this.inFlight = item;
    this.inFlightBytes = item.bytes;
    this.writing = true;
    this.writeInProgress = true;
    this.callbackDone = false;
    this.drainPending = false;

    let returned;
    try {
      returned = this.sink.write(item.buffer, (error) => {
        this.callbackDone = true;
        if (error) {
          const message = error && error.message ? error.message : String(error);
          this.fail(
            new MediaTransportError(`${this.label} write failed: ${message}`, 'write-error')
          );
          return;
        }
        if (!this.writeInProgress) this.maybeFinishWrite();
      });
    } catch (error) {
      this.writeInProgress = false;
      const message = error && error.message ? error.message : String(error);
      this.fail(new MediaTransportError(`${this.label} write failed: ${message}`, 'write-error'));
      return;
    }

    this.writeInProgress = false;
    if (returned === false) {
      this.drainPending = true;
      this.stats.backpressureEvents += 1;
    }
    this.maybeFinishWrite();
  }

  maybeFinishWrite() {
    if (!this.writing || this.writeInProgress || !this.callbackDone || this.drainPending) return;
    const item = this.inFlight;
    if (!item) return;
    this.inFlight = null;
    this.inFlightBytes = 0;
    this.writing = false;
    this.stats.packetsWritten += 1;
    this.stats.bytesWritten += item.bytes;
    if (item.key) this.stats.keyframesWritten += 1;
    item.resolve({
      accepted: true,
      dropped: false,
      needKeyframe: false,
      sequence: item.sequence,
      key: item.key
    });
    this.pump();
    this.maybeResolveIdle();
  }

  maybeResolveIdle() {
    if (this.failed || this.queue.length > 0 || this.writing || this.inFlight) return;
    for (const waiter of [...this.flushWaiters]) {
      clearTimeout(waiter.timer);
      this.flushWaiters.delete(waiter);
      waiter.resolve();
    }
  }

  updateHighWater() {
    this.stats.maxQueuedBytes = Math.max(this.stats.maxQueuedBytes, this.queuedBytes);
    this.stats.maxQueuedPackets = Math.max(this.stats.maxQueuedPackets, this.queue.length);
  }

  fail(error, { notify = true } = {}) {
    if (this.failed || this.closed) return;
    const failure =
      error instanceof MediaTransportError
        ? error
        : new MediaTransportError(error && error.message ? error.message : String(error));
    this.failed = failure;
    const queued = this.queue;
    this.queue = [];
    this.queuedBytes = 0;
    this.updateHighWater();
    for (const waiter of [...this.flushWaiters]) {
      clearTimeout(waiter.timer);
      this.flushWaiters.delete(waiter);
      waiter.reject(failure);
    }
    for (const waiter of [...this.readyWaiters]) {
      clearTimeout(waiter.timer);
      this.readyWaiters.delete(waiter);
      waiter.reject(failure);
    }
    const inFlight = this.inFlight;
    this.inFlight = null;
    this.inFlightBytes = 0;
    this.writing = false;
    for (const item of queued) item.reject(failure);
    if (inFlight) inFlight.reject(failure);
    if (notify && this.onFatal) {
      try {
        this.onFatal(failure);
      } catch {
        /* the owner reports the failure; transport must not throw */
      }
    }
  }

  getStats() {
    return {
      label: this.label,
      mode: this.mode,
      ready: this.ready,
      closed: this.closed,
      shuttingDown: this.shuttingDown,
      failed: this.failed ? this.failed.message : null,
      errorCode: this.failed ? this.failed.code : null,
      queuedPackets: this.queue.length,
      queuedBytes: this.queuedBytes,
      inFlightBytes: this.inFlightBytes,
      outstandingBytes: this.queuedBytes + this.inFlightBytes,
      awaitingKeyframe: this.awaitingKeyframe,
      ...this.stats
    };
  }

  async shutdown({ timeoutMs = 5000 } = {}) {
    if (this.closed) return this.getStats();
    if (this.failed) throw this.failed;
    this.shuttingDown = true;
    this.stats.shutdowns += 1;
    const limit = Math.max(0, Number(timeoutMs) || 0);

    const waitIdle = () =>
      new Promise((resolve, reject) => {
        this.maybeResolveIdle();
        if (this.failed) {
          reject(this.failed);
          return;
        }
        if (this.queue.length === 0 && !this.writing && !this.inFlight) {
          resolve();
          return;
        }
        const waiter = { resolve, reject, timer: null };
        waiter.timer = setTimeout(() => {
          this.flushWaiters.delete(waiter);
          const error = new MediaTransportError(
            `${this.label} did not flush within ${limit} ms.`,
            'shutdown-timeout'
          );
          this.fail(error, { notify: false });
          reject(error);
        }, limit);
        if (typeof waiter.timer.unref === 'function') waiter.timer.unref();
        this.flushWaiters.add(waiter);
      });

    try {
      await waitIdle();
      if (this.endSinkOnShutdown && this.sink && !this.sink.destroyed && !this.sink.writableEnded) {
        await new Promise((resolve) => {
          let settled = false;
          const finish = () => {
            if (settled) return;
            settled = true;
            clearTimeout(timer);
            resolve();
          };
          const timer = setTimeout(finish, Math.min(1000, limit));
          if (typeof timer.unref === 'function') timer.unref();
          this.sink.once('finish', finish);
          this.sink.once('close', finish);
          try {
            this.sink.end(finish);
          } catch {
            finish();
          }
        });
      }
      if (this.failed) throw this.failed;
    } finally {
      if (this.sink) {
        this.sink.removeListener('drain', this.handleDrain);
        this.sink.removeListener('error', this.handleSinkError);
        this.sink.removeListener('close', this.handleSinkClose);
      }
      this.closed = true;
      this.ready = false;
      for (const waiter of [...this.readyWaiters]) {
        clearTimeout(waiter.timer);
        this.readyWaiters.delete(waiter);
        waiter.reject(
          new MediaTransportError(`${this.label} transport was shut down.`, 'shutdown')
        );
      }
    }
    return this.getStats();
  }
}

module.exports = {
  MediaTransport,
  MediaTransportError
};
