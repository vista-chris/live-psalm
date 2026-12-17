import { describe, expect, it, vi } from 'vitest';
import { createRequire } from 'node:module';
import { EventEmitter } from 'node:events';

const require = createRequire(import.meta.url);
const { MediaTransport } = require('../electron/media-transport.cjs') as {
  MediaTransport: any;
};

class FakeSink extends EventEmitter {
  destroyed = false;
  writableEnded = false;
  returns = true;
  writes: Buffer[] = [];
  callbacks: Array<(error?: Error | null) => void> = [];
  endCallback: (() => void) | null = null;

  write(buffer: Buffer, callback: (error?: Error | null) => void) {
    this.writes.push(Buffer.from(buffer));
    this.callbacks.push(callback);
    return this.returns;
  }

  completeNext(error?: Error) {
    const callback = this.callbacks.shift();
    if (callback) callback(error || null);
  }

  end(callback?: () => void) {
    this.writableEnded = true;
    this.endCallback = callback || null;
  }

  finishEnd() {
    const callback = this.endCallback;
    this.endCallback = null;
    this.emit('finish');
    callback?.();
  }
}

describe('MediaTransport', () => {
  it('requires a ready connection before accepting media', async () => {
    const transport = new MediaTransport({ label: 'test', mode: 'bytes' });
    await expect(transport.write(Buffer.from('x'))).rejects.toMatchObject({ code: 'not-ready' });

    const ready = transport.waitForReady(1000);
    const sink = new FakeSink();
    expect(transport.attachSink(sink)).toBe(true);
    await ready;
    expect(transport.attachSink(new FakeSink())).toBe(false);

    const write = transport.write(Buffer.from('x'));
    sink.completeNext();
    await expect(write).resolves.toMatchObject({ accepted: true });
    await transport.shutdown();
  });

  it('never drops a byte-stream packet when the bounded queue overflows', async () => {
    const sink = new FakeSink();
    sink.returns = false;
    const onFatal = vi.fn();
    const transport = new MediaTransport({
      label: 'WebM',
      mode: 'bytes',
      maxQueuedBytes: 4,
      maxQueuedPackets: 8,
      sink,
      onFatal
    });

    const first = transport.write(Buffer.from('1234'));
    const second = transport.write(Buffer.from('5678'));
    const overflow = transport.write(Buffer.from('abcd'));

    await expect(overflow).rejects.toMatchObject({ code: 'overflow' });
    await expect(first).rejects.toMatchObject({ code: 'overflow' });
    await expect(second).rejects.toMatchObject({ code: 'overflow' });
    expect(onFatal).toHaveBeenCalledTimes(1);
    expect(transport.getStats().droppedPackets).toBe(0);
    expect(transport.getStats().failed).toMatch(/queue overflow/i);
  });

  it('waits for drain and preserves packet ordering under a slow consumer', async () => {
    const sink = new FakeSink();
    sink.returns = false;
    const transport = new MediaTransport({
      label: 'WebM',
      mode: 'bytes',
      maxQueuedBytes: 1024,
      sink
    });

    const a = transport.write(Buffer.from('a'));
    const b = transport.write(Buffer.from('b'));
    const c = transport.write(Buffer.from('c'));
    expect(sink.writes.map((entry) => entry.toString())).toEqual(['a']);

    sink.completeNext();
    expect(sink.writes.map((entry) => entry.toString())).toEqual(['a']);
    sink.emit('drain');
    expect(sink.writes.map((entry) => entry.toString())).toEqual(['a', 'b']);
    sink.completeNext();
    sink.emit('drain');
    expect(sink.writes.map((entry) => entry.toString())).toEqual(['a', 'b', 'c']);

    sink.completeNext();
    sink.emit('drain');
    await expect(Promise.all([a, b, c])).resolves.toHaveLength(3);
    const stats = transport.getStats();
    expect(stats.drains).toBe(3);
    expect(stats.backpressureEvents).toBe(3);
    expect(stats.maxQueuedPackets).toBeGreaterThanOrEqual(2);
    expect(stats.queuedPackets).toBe(0);
    await transport.shutdown();
  });

  it('drops queued non-key video until a recovery keyframe is accepted', async () => {
    const sink = new FakeSink();
    sink.returns = false;
    const onInfo = vi.fn();
    const transport = new MediaTransport({
      label: 'H.264',
      mode: 'video',
      maxQueuedBytes: 10,
      maxQueuedPackets: 1,
      sink,
      onInfo
    });

    const first = transport.write(Buffer.from('11111'), { key: false });
    const queued = transport.write(Buffer.from('22222'), { key: false });
    const dropped = transport.write(Buffer.from('33333'), { key: false });
    const keyframe = transport.write(Buffer.from('KEY!!'), { key: true });

    await expect(queued).resolves.toMatchObject({ accepted: false, dropped: true, needKeyframe: true });
    await expect(dropped).resolves.toMatchObject({ accepted: false, dropped: true, needKeyframe: true });
    expect(onInfo).toHaveBeenCalledWith(expect.stringMatching(/dropping until the next keyframe/i));
    expect(sink.writes.map((entry) => entry.toString())).toEqual(['11111']);

    sink.completeNext();
    sink.emit('drain');
    expect(sink.writes.map((entry) => entry.toString())).toEqual(['11111', 'KEY!!']);
    sink.completeNext();
    sink.emit('drain');

    await expect(first).resolves.toMatchObject({ accepted: true });
    await expect(keyframe).resolves.toMatchObject({ accepted: true, key: true });
    const stats = transport.getStats();
    expect(stats.droppedPackets).toBe(2);
    expect(stats.recoveries).toBe(1);
    expect(stats.keyframesWritten).toBe(1);
    expect(stats.awaitingKeyframe).toBe(false);
    await transport.shutdown();
  });

  it('rejects pending and future writes when the connection drops', async () => {
    const sink = new FakeSink();
    sink.returns = true;
    const onFatal = vi.fn();
    const transport = new MediaTransport({ label: 'AAC', mode: 'audio', sink, onFatal });

    const pending = transport.write(Buffer.from('packet'));
    sink.emit('error', new Error('socket reset'));
    await expect(pending).rejects.toMatchObject({ code: 'sink-error' });
    await expect(transport.write(Buffer.from('next'))).rejects.toMatchObject({ code: 'sink-error' });
    expect(onFatal).toHaveBeenCalledTimes(1);
    expect(transport.getStats().failed).toMatch(/socket reset/);
  });

  it('flushes outstanding writes and ends the sink on shutdown', async () => {
    const sink = new FakeSink();
    sink.returns = false;
    const transport = new MediaTransport({
      label: 'H.264',
      mode: 'video',
      sink,
      endSinkOnShutdown: true
    });

    const write = transport.write(Buffer.from('frame'), { key: true });
    let stopped = false;
    const shutdown = transport.shutdown().then(() => {
      stopped = true;
    });
    await Promise.resolve();
    expect(stopped).toBe(false);

    sink.completeNext();
    sink.emit('drain');
    await expect(write).resolves.toMatchObject({ accepted: true });
    await Promise.resolve();
    expect(sink.writableEnded).toBe(true);
    expect(stopped).toBe(false);
    sink.finishEnd();
    await shutdown;
    expect(stopped).toBe(true);

    await expect(transport.write(Buffer.from('late'))).rejects.toMatchObject({ code: 'closed' });
  });
});
