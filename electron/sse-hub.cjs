'use strict';

/**
 * sse-hub.cjs — bounded Server-Sent-Events fan-out for the LAN displays.
 *
 * The old implementation kept a Set of responses and called res.write() for
 * every payload.  Node buffers whatever the socket cannot take, so one tablet
 * that stopped reading (sleeping screen, weak Wi-Fi) could grow the desktop
 * app's memory without limit while the other displays stayed fine.  It also
 * cached every payload type, including multi-megabyte camera relay frames.
 *
 * This hub gives every client:
 *   - a bounded queue (bytes and message count),
 *   - last-value-wins coalescing per message type (a display only needs the
 *     newest slide, not a backlog),
 *   - backpressure awareness (stop writing until 'drain'),
 *   - a hard disconnect when even the coalesced state cannot fit,
 *   - a shared, bounded replay cache for newly connected displays.
 *
 * High-frequency types (camera frames, meters, countdown ticks) are droppable
 * and are never cached; authoritative state (slide, theme, emergency, settings)
 * is kept and coalesced.
 */

const HIGH_FREQUENCY_TYPES = new Set([
  'MEDIA_STATUS',
  'CAMERA_RELAY_FRAME',
  'CAMERA_RELAY_REQUEST',
  'COUNTDOWN_TICK'
]);

/** Types that must not be dropped while a client is behind. */
const CRITICAL_TYPES = new Set(['EMERGENCY_STATE_CHANGE', 'APP_SETTINGS_UPDATE']);

const KEEPALIVE_FRAME = ': keepalive\n\n';

class SseClient {
  constructor(hub, res, meta = {}) {
    this.hub = hub;
    this.res = res;
    this.meta = meta;
    this.queue = [];
    this.queuedBytes = 0;
    this.blocked = false;
    this.closed = false;
    this.dropped = 0;
    this.sent = 0;
    this.connectedAt = Date.now();
    this.lastWriteAt = this.connectedAt;

    this.drainAttached = false;
    this.onDrain = () => {
      this.drainAttached = false;
      this.blocked = false;
      this.flush();
    };
    if (typeof res.once === 'function') {
      res.once('close', () => this.hub.removeClient(this, 'client-close'));
      res.once('error', () => this.hub.removeClient(this, 'client-error'));
    }
  }

  /** Sends one envelope now, or queues it when the socket is backed up. */
  send(envelope) {
    if (this.closed) return;
    const pending = Number(this.res.writableLength) || 0;
    if (pending + envelope.bytes > this.hub.maxQueueBytes) {
      // A single frame bigger than the whole budget must not be buffered.
      if (HIGH_FREQUENCY_TYPES.has(envelope.type)) {
        this.dropped += 1;
        this.hub.droppedMessages += 1;
        return;
      }
      if (this.blocked || pending > 0) {
        // Node already holds unflushed data; treat the client as blocked so
        // the queue budget keeps applying.
        this.blocked = true;
        this.attachDrain();
        this.enqueue(envelope);
        return;
      }
    }
    if (this.blocked) {
      this.enqueue(envelope);
      return;
    }
    this.writeNow(envelope.data);
  }

  attachDrain() {
    if (this.drainAttached || this.closed || typeof this.res.once !== 'function') return;
    this.drainAttached = true;
    this.res.once('drain', this.onDrain);
  }

  writeNow(data) {
    if (this.closed) return;
    try {
      const ok = this.res.write(data);
      this.lastWriteAt = Date.now();
      this.sent += 1;
      if (ok === false) {
        this.blocked = true;
        this.attachDrain();
      }
    } catch {
      this.hub.removeClient(this, 'write-error');
    }
  }

  flush() {
    if (this.closed) return;
    this.blocked = false;
    while (!this.closed && !this.blocked && this.queue.length > 0) {
      const envelope = this.queue.shift();
      this.queuedBytes -= envelope.bytes;
      this.writeNow(envelope.data);
    }
  }

  enqueue(envelope) {
    // Coalesce by type: a display needs the newest slide, not every slide
    // that piled up while its socket was blocked.
    for (let i = 0; i < this.queue.length; i += 1) {
      if (this.queue[i].type === envelope.type) {
        this.queuedBytes -= this.queue[i].bytes;
        this.queue[i] = envelope;
        this.queuedBytes += envelope.bytes;
        this.trim();
        return;
      }
    }
    this.queue.push(envelope);
    this.queuedBytes += envelope.bytes;
    this.trim();
  }

  trim() {
    const hub = this.hub;
    if (this.queuedBytes <= hub.maxQueueBytes && this.queue.length <= hub.maxQueueMessages) {
      return;
    }

    // Drop the oldest droppable entries first.
    for (let i = 0; i < this.queue.length && this.queuedBytes > hub.maxQueueBytes; ) {
      const entry = this.queue[i];
      if (CRITICAL_TYPES.has(entry.type)) {
        i += 1;
        continue;
      }
      this.queue.splice(i, 1);
      this.queuedBytes -= entry.bytes;
      this.dropped += 1;
      hub.droppedMessages += 1;
    }

    // Still too big: enforce the message-count ceiling the same way.
    while (this.queue.length > hub.maxQueueMessages) {
      const index = this.queue.findIndex((entry) => !CRITICAL_TYPES.has(entry.type));
      if (index < 0) break;
      const [entry] = this.queue.splice(index, 1);
      this.queuedBytes -= entry.bytes;
      this.dropped += 1;
      hub.droppedMessages += 1;
    }

    // A single frame larger than the whole budget is dropped at enqueue time;
    // if authoritative state still cannot fit, this client is too far behind.
    if (this.queuedBytes > hub.maxQueueBytes) {
      this.hub.removeClient(this, 'queue-overflow');
    }
  }
}

class SseHub {
  constructor(options = {}) {
    this.maxQueueBytes = options.maxQueueBytes ?? 1024 * 1024;
    this.maxQueueMessages = options.maxQueueMessages ?? 256;
    this.maxCacheBytes = options.maxCacheBytes ?? 512 * 1024;
    this.maxCachedEntries = options.maxCachedEntries ?? 64;
    this.keepaliveMs = options.keepaliveMs ?? 15000;

    /** @type {Set<SseClient>} */
    this.clients = new Set();
    /** @type {Map<string, {type: string, data: string, bytes: number}>} */
    this.cache = new Map();
    this.cachedBytes = 0;
    this.droppedMessages = 0;
    this.disconnected = 0;
    this.keepaliveTimer = null;
    this.log = options.log || (() => {});
  }

  start() {
    if (this.keepaliveTimer) return;
    this.keepaliveTimer = setInterval(() => {
      for (const client of this.clients) {
        if (!client.blocked) client.writeNow(KEEPALIVE_FRAME);
      }
    }, this.keepaliveMs);
    if (typeof this.keepaliveTimer.unref === 'function') this.keepaliveTimer.unref();
  }

  stop() {
    if (this.keepaliveTimer) {
      clearInterval(this.keepaliveTimer);
      this.keepaliveTimer = null;
    }
    for (const client of [...this.clients]) this.removeClient(client, 'hub-stop');
  }

  addClient(res, meta = {}) {
    const client = new SseClient(this, res, meta);
    this.clients.add(client);
    return client;
  }

  removeClient(client, reason = 'unknown') {
    if (!client || client.closed) return;
    client.closed = true;
    this.clients.delete(client);
    this.disconnected += 1;
    if (reason === 'queue-overflow' || reason === 'write-error') {
      this.log(`SSE client disconnected (${reason}) from ${client.meta.ip || 'unknown'}`);
    }
    try {
      if (typeof client.res.removeListener === 'function') {
        client.res.removeListener('drain', client.onDrain);
      }
    } catch {
      /* already gone */
    }
    try {
      if (typeof client.res.end === 'function' && !client.res.writableEnded) client.res.end();
    } catch {
      /* already gone */
    }
    try {
      if (typeof client.res.destroy === 'function') client.res.destroy();
    } catch {
      /* already gone */
    }
  }

  /** Sends the cached authoritative state to a newly connected display. */
  replay(client) {
    for (const envelope of this.cache.values()) {
      client.send(envelope);
    }
  }

  cacheEnvelope(type, data, bytes) {
    // High-frequency payloads are live-only; they are useless as history and
    // can be very large (camera relay frames are data URLs).
    if (HIGH_FREQUENCY_TYPES.has(type)) return;
    if (bytes > this.maxCacheBytes) return;
    const existing = this.cache.get(type);
    if (existing) this.cachedBytes -= existing.bytes;
    this.cache.set(type, { type, data, bytes });
    this.cachedBytes += bytes;
    while (this.cache.size > this.maxCachedEntries || this.cachedBytes > this.maxCacheBytes) {
      const oldestKey = this.cache.keys().next().value;
      if (oldestKey === undefined) break;
      const oldest = this.cache.get(oldestKey);
      this.cache.delete(oldestKey);
      this.cachedBytes -= oldest.bytes;
    }
  }

  /**
   * Broadcasts a broadcast-bus payload (the same object used by
   * BroadcastChannel/IPC).  Returns the number of clients that were written to
   * or queued.
   */
  broadcast(payload) {
    if (!payload || typeof payload.type !== 'string') return 0;
    if (payload.type === 'REQUEST_INITIAL_STATE') return 0;

    let data;
    try {
      data = `data: ${JSON.stringify(payload)}\n\n`;
    } catch {
      return 0;
    }
    const envelope = { type: payload.type, data, bytes: Buffer.byteLength(data) };
    this.cacheEnvelope(payload.type, data, envelope.bytes);

    for (const client of this.clients) {
      client.send(envelope);
    }
    return this.clients.size;
  }

  stats() {
    let queuedBytes = 0;
    for (const client of this.clients) queuedBytes += client.queuedBytes;
    return {
      clients: this.clients.size,
      queuedBytes,
      droppedMessages: this.droppedMessages,
      disconnected: this.disconnected,
      cachedEntries: this.cache.size,
      cachedBytes: this.cachedBytes
    };
  }
}

module.exports = { SseHub, SseClient, HIGH_FREQUENCY_TYPES, CRITICAL_TYPES };
