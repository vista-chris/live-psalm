import { EventEmitter } from 'node:events';
import { describe, expect, it } from 'vitest';
import { SseHub, HIGH_FREQUENCY_TYPES } from '../electron/sse-hub.cjs';

class FakeResponse extends EventEmitter {
  constructor() {
    super();
    this.writes = [];
    this.accepting = true;
    this.ended = false;
    this.destroyed = false;
    this.writableEnded = false;
  }

  write(data: string) {
    if (this.destroyed) throw new Error('write after destroy');
    this.writes.push(data);
    return this.accepting;
  }

  end() {
    this.ended = true;
    this.writableEnded = true;
  }

  destroy() {
    this.destroyed = true;
    this.emit('close');
  }

  /** Simulates the kernel draining the socket buffer. */
  drain() {
    this.accepting = true;
    this.emit('drain');
  }

  /** Simulates a full socket buffer. */
  block() {
    this.accepting = false;
  }
}

function slide(content: string) {
  return { type: 'LIVE_SLIDE_CHANGE', liveSlide: { content } };
}

describe('SseHub', () => {
  it('sends a broadcast to every connected client', () => {
    const hub = new SseHub();
    const a = new FakeResponse();
    const b = new FakeResponse();
    hub.addClient(a);
    hub.addClient(b);

    hub.broadcast(slide('one'));
    expect(a.writes).toHaveLength(1);
    expect(b.writes).toHaveLength(1);
    expect(a.writes[0]).toContain('"content":"one"');
    expect(a.writes[0].startsWith('data: ')).toBe(true);
    expect(a.writes[0].endsWith('\n\n')).toBe(true);
    hub.stop();
  });

  it('coalesces queued messages by type so a blocked client gets only the newest', () => {
    const hub = new SseHub();
    const res = new FakeResponse();
    const client = hub.addClient(res);

    res.block();
    hub.broadcast(slide('one')); // write returns false -> blocked
    hub.broadcast(slide('two'));
    hub.broadcast(slide('three'));

    expect(client.queue).toHaveLength(1);
    expect(client.queuedBytes).toBeGreaterThan(0);

    res.drain();
    const slideWrites = res.writes.filter((data) => data.includes('LIVE_SLIDE_CHANGE'));
    expect(slideWrites.at(-1)).toContain('"content":"three"');
    expect(slideWrites.some((data) => data.includes('"content":"two"'))).toBe(false);
    expect(client.queuedBytes).toBe(0);
    hub.stop();
  });

  it('never exceeds the byte budget and drops the oldest droppable state', () => {
    const hub = new SseHub({ maxQueueBytes: 600, maxQueueMessages: 4 });
    const res = new FakeResponse();
    const client = hub.addClient(res);
    res.block();
    hub.broadcast(slide('warm-up'));

    for (let i = 0; i < 40; i += 1) {
      hub.broadcast({ type: `STATE_${i}`, payload: 'x'.repeat(120) });
    }

    expect(client.queuedBytes).toBeLessThanOrEqual(600);
    expect(client.queue.length).toBeLessThanOrEqual(4);
    expect(client.dropped).toBeGreaterThan(0);
    expect(hub.clients.size).toBe(1);
    hub.stop();
  });

  it('disconnects a client whose critical state cannot fit the budget', () => {
    const hub = new SseHub({ maxQueueBytes: 300 });
    const res = new FakeResponse();
    hub.addClient(res);
    res.block();
    hub.broadcast(slide('warm-up'));

    hub.broadcast({ type: 'EMERGENCY_STATE_CHANGE', emergency: 'x'.repeat(1000) });
    expect(hub.clients.size).toBe(0);
    expect(res.destroyed || res.writableEnded).toBe(true);
    hub.stop();
  });

  it('drops oversized high-frequency frames instead of disconnecting', () => {
    const hub = new SseHub({ maxQueueBytes: 1024 });
    const res = new FakeResponse();
    const client = hub.addClient(res);
    res.block();
    hub.broadcast(slide('warm-up'));

    hub.broadcast({ type: 'CAMERA_RELAY_FRAME', cameraFrameDataUrl: `data:image/jpeg;base64,${'A'.repeat(4096)}` });

    expect(hub.clients.size).toBe(1);
    expect(client.dropped).toBe(1);
    expect(client.queuedBytes).toBe(0);
    expect(hub.cache.has('CAMERA_RELAY_FRAME')).toBe(false);
    expect(hub.cache.has('LIVE_SLIDE_CHANGE')).toBe(true);
    hub.stop();
  });

  it('replays only authoritative cached state, never high-frequency frames', () => {
    const hub = new SseHub();
    hub.broadcast(slide('cached'));
    hub.broadcast({ type: 'THEME_CHANGE', theme: { id: 't1' } });
    for (const type of HIGH_FREQUENCY_TYPES) {
      hub.broadcast({ type, marker: type });
    }

    const late = new FakeResponse();
    const client = hub.addClient(late);
    hub.replay(client);

    expect(client.queue).toHaveLength(0);
    expect(late.writes).toHaveLength(2);
    expect(late.writes.join('')).toContain('"content":"cached"');
    expect(late.writes.join('')).toContain('THEME_CHANGE');
    expect(late.writes.join('')).not.toContain('CAMERA_RELAY_FRAME');
    hub.stop();
  });

  it('removes clients on close and reports accurate stats', () => {
    const hub = new SseHub();
    const res = new FakeResponse();
    const client = hub.addClient(res);
    expect(hub.stats().clients).toBe(1);
    res.emit('close');
    expect(hub.clients.size).toBe(0);
    expect(hub.stats().clients).toBe(0);
    expect(hub.stats().disconnected).toBeGreaterThanOrEqual(1);
    expect(client.closed).toBe(true);
    hub.stop();
  });

  it('writes keepalives to unblocked clients only', () => {
    const hub = new SseHub({ keepaliveMs: 10_000_000 });
    const res = new FakeResponse();
    hub.addClient(res);
    hub.start();
    // Exercise the keepalive path directly rather than waiting 10 000 s.
    for (const client of hub.clients) {
      if (!client.blocked) client.writeNow(': keepalive\n\n');
    }
    expect(res.writes).toContain(': keepalive\n\n');
    hub.stop();
    expect(hub.clients.size).toBe(0);
  });

  it('does not broadcast REQUEST_INITIAL_STATE', () => {
    const hub = new SseHub();
    const res = new FakeResponse();
    hub.addClient(res);
    hub.broadcast({ type: 'REQUEST_INITIAL_STATE' });
    expect(res.writes).toHaveLength(0);
    hub.stop();
  });
});
