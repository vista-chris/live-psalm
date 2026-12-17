import { describe, expect, it, vi } from 'vitest';
import { MediaTransportSender } from '../src/services/mediaTransportSender';

function deferred<T>() {
  let resolve!: (value: T) => void;
  let reject!: (error: unknown) => void;
  const promise = new Promise<T>((res, rej) => {
    resolve = res;
    reject = rej;
  });
  return { promise, resolve, reject };
}

function makeSender(overrides: Partial<ConstructorParameters<typeof MediaTransportSender>[0]> = {}) {
  const calls: Array<{ channel: string; args: any[] }> = [];
  const pending: Array<ReturnType<typeof deferred<any>>> = [];
  const invoke = vi.fn((channel: string, ...args: any[]) => {
    const next = deferred<any>();
    pending.push(next);
    calls.push({ channel, args });
    return next.promise;
  });
  const onError = vi.fn();
  const onInfo = vi.fn();
  const onKeyframeNeeded = vi.fn();
  const sender = new MediaTransportSender({
    label: 'test lane',
    channel: 'stream-video-chunk',
    mode: 'video',
    invoke,
    maxQueuedBytes: 1024,
    maxQueuedPackets: 8,
    onError,
    onInfo,
    onKeyframeNeeded,
    ...overrides
  });
  return { sender, invoke, calls, pending, onError, onInfo, onKeyframeNeeded };
}

const bytes = (value: string) => new TextEncoder().encode(value);

describe('MediaTransportSender', () => {
  it('keeps one invoke in flight and preserves packet order', async () => {
    const { sender, calls, pending } = makeSender({ mode: 'bytes', channel: 'stream-data' });
    const flush = sender.flush();

    sender.enqueue(bytes('one'));
    sender.enqueue(bytes('two'));
    sender.enqueue(bytes('three'));
    expect(calls.map((call) => new TextDecoder().decode(call.args[0]))).toEqual(['one']);

    pending[0].resolve({ accepted: true });
    await Promise.resolve();
    expect(calls.map((call) => new TextDecoder().decode(call.args[0]))).toEqual(['one', 'two']);
    pending[1].resolve({ accepted: true });
    await Promise.resolve();
    expect(calls.map((call) => new TextDecoder().decode(call.args[0]))).toEqual([
      'one',
      'two',
      'three'
    ]);
    pending[2].resolve({ accepted: true });
    await flush;

    const stats = sender.getStats();
    expect(stats.packetsSent).toBe(3);
    expect(stats.queuedPackets).toBe(0);
    expect(stats.maxQueuedPackets).toBeGreaterThanOrEqual(2);
  });

  it('forwards presentation timing with WebCodecs packets', async () => {
    const video = makeSender({ mode: 'video' });
    video.sender.enqueue(bytes('v'), true, { timestampUs: 33_333, durationUs: 33_333 });
    expect(video.calls[0].args[1]).toBe(true);
    expect(video.calls[0].args[2]).toEqual({ timestampUs: 33_333, durationUs: 33_333 });
    video.pending[0].resolve({ accepted: true });
    await video.sender.flush();

    const audio = makeSender({
      mode: 'audio',
      channel: 'stream-audio-chunk'
    });
    audio.sender.enqueue(bytes('a'), false, { timestampUs: 40_000, durationUs: 21_333 });
    expect(audio.calls[0].args[1]).toEqual({ timestampUs: 40_000, durationUs: 21_333 });
    audio.pending[0].resolve({ accepted: true });
    await audio.sender.flush();
  });

  it('reports end-to-end transport acknowledgement latency', async () => {
    vi.useFakeTimers();
    try {
      const { sender, pending } = makeSender({ mode: 'audio', channel: 'stream-audio-chunk' });
      sender.enqueue(bytes('one'));
      vi.advanceTimersByTime(20);
      pending[0].resolve({ accepted: true });
      await Promise.resolve();
      expect(sender.getStats()).toMatchObject({
        latencySamples: 1,
        lastLatencyMs: 20,
        averageLatencyMs: 20,
        maxLatencyMs: 20
      });

      sender.enqueue(bytes('two'));
      vi.advanceTimersByTime(30);
      pending[1].resolve({ accepted: true });
      await Promise.resolve();
      expect(sender.getStats()).toMatchObject({
        latencySamples: 2,
        lastLatencyMs: 30,
        averageLatencyMs: 25,
        maxLatencyMs: 30
      });
    } finally {
      vi.useRealTimers();
    }
  });

  it('fails explicitly instead of dropping arbitrary WebM packets on overflow', async () => {
    const { sender, calls, pending, onError } = makeSender({
      mode: 'bytes',
      channel: 'stream-data',
      maxQueuedBytes: 4,
      maxQueuedPackets: 2
    });
    sender.enqueue(bytes('aaaa'));
    sender.enqueue(bytes('bbbb'));
    sender.enqueue(bytes('cccc'));
    const first = sender.flush();
    expect(calls).toHaveLength(1);
    expect(onError).toHaveBeenCalledWith(expect.stringMatching(/queue overflow/i));
    await expect(first).rejects.toThrow(/queue overflow/i);
    expect(sender.getStats().failed).toMatch(/queue overflow/i);
    pending[0]?.resolve({ accepted: true });
  });

  it('drops video non-keyframes and resumes only after a keyframe', async () => {
    const { sender, calls, pending, onInfo, onKeyframeNeeded } = makeSender({
      mode: 'video',
      maxQueuedBytes: 10,
      maxQueuedPackets: 1
    });

    sender.enqueue(bytes('11111'), false);
    sender.enqueue(bytes('22222'), false);
    sender.enqueue(bytes('33333'), false);
    expect(onInfo).toHaveBeenCalledWith(expect.stringMatching(/dropping until the next keyframe/i));
    expect(onKeyframeNeeded).toHaveBeenCalledTimes(1);

    sender.enqueue(bytes('44444'), false);
    sender.enqueue(bytes('KEY!!'), true);
    pending[0].resolve({ accepted: true });
    await Promise.resolve();
    expect(calls).toHaveLength(2);
    expect(calls[1].args[1]).toBe(true);
    pending[1].resolve({ accepted: true });
    await sender.flush();

    const stats = sender.getStats();
    expect(stats.packetsDropped).toBe(3);
    expect(stats.recoveries).toBe(1);
    expect(stats.keyframes).toBe(1);
    expect(stats.awaitingKeyframe).toBe(false);
  });

  it('recovers from a receiver-side drop acknowledgement and requests a keyframe', async () => {
    const { sender, calls, pending, onKeyframeNeeded } = makeSender();
    sender.enqueue(bytes('pframe'), false);
    pending[0].resolve({ accepted: false, dropped: true, needKeyframe: true });
    await Promise.resolve();
    expect(onKeyframeNeeded).toHaveBeenCalledTimes(1);

    sender.enqueue(bytes('pf2'), false);
    sender.enqueue(bytes('idr'), true);
    expect(calls).toHaveLength(2);
    expect(calls[1].args[1]).toBe(true);
    pending[1].resolve({ accepted: true, key: true });
    await sender.flush();
    expect(sender.getStats().keyframes).toBe(1);
    expect(sender.getStats().packetsDropped).toBe(2);
  });

  it('reports a transport rejection as an explicit error and rejects flush', async () => {
    const { sender, pending, onError } = makeSender({ mode: 'audio', channel: 'stream-audio-chunk' });
    sender.enqueue(bytes('adts'));
    const flush = sender.flush();
    pending[0].reject(new Error('connection not ready'));

    await expect(flush).rejects.toThrow(/connection not ready/i);
    expect(onError).toHaveBeenCalledWith(expect.stringMatching(/connection not ready/i));
    expect(sender.getStats().failed).toMatch(/connection not ready/i);
    sender.enqueue(bytes('late'));
    expect(sender.getStats().queuedPackets).toBe(0);
  });
});
