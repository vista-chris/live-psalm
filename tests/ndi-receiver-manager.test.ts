import { EventEmitter } from 'node:events';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import {
  NdiReceiverManager,
  buildNdiReceiverArgs,
  normalizeNdiOptions
} from '../electron/ndi-receiver-manager.cjs';

class FakeChild extends EventEmitter {
  stdout = new EventEmitter();
  stderr = new EventEmitter();
  killed: string[] = [];
  exitCode: number | null = null;

  kill(signal = 'SIGTERM') {
    this.killed.push(signal);
    return true;
  }

  line(payload: unknown) {
    this.stdout.emit('data', Buffer.from(`${JSON.stringify(payload)}\n`));
  }

  ready(port: number) {
    this.line({
      ok: true,
      event: 'ready',
      url: `http://127.0.0.1:${port}/videofeed`
    });
  }

  crash(code: number | null = 1, signal: string | null = null) {
    this.exitCode = code;
    this.emit('close', code, signal);
  }
}

function makeManager(overrides: Record<string, unknown> = {}) {
  const children: FakeChild[] = [];
  const spawn = vi.fn((_bin: string, _args: string[], _options?: unknown) => {
    const child = new FakeChild();
    children.push(child);
    return child;
  });
  const notifications: any[] = [];
  const manager = new NdiReceiverManager({
    spawn,
    getBinary: () => '/fake/ndi_receiver',
    notify: (payload: any) => notifications.push(payload),
    startupTimeoutMs: 1000,
    recoveryBaseDelayMs: 100,
    recoveryMaxDelayMs: 400,
    stableAfterMs: 10_000,
    killGraceMs: 0,
    ...overrides
  });
  return { manager, spawn, children, notifications };
}

const flush = () => Promise.resolve();

beforeEach(() => {
  vi.useFakeTimers();
});

afterEach(() => {
  vi.clearAllTimers();
  vi.useRealTimers();
});

describe('NdiReceiverManager ownership and startup', () => {
  it('shares one receiver between concurrent owners and passes configured quality', async () => {
    const { manager, spawn, children } = makeManager();
    const options = {
      quality: 65,
      fps: 24,
      maxWidth: 960,
      behavior: 'reset',
      timeout: 'clear3s',
      bandwidth: 'highest',
      avSync: 'network',
      hardwareAcceleration: true,
      framesync: true,
      fixAlphaBlending: true,
      latencyMode: 'lowest',
      enableAudio: false
    };

    const first = manager.start({
      key: 'ndi:A',
      sourceName: 'Camera A',
      ownerId: 1,
      options
    });
    const second = manager.start({
      key: 'ndi:A',
      sourceName: 'Camera A',
      ownerId: 2,
      options: { quality: 100 }
    });
    expect(spawn).toHaveBeenCalledTimes(1);
    expect(spawn.mock.calls[0][1]).toEqual([
      '--serve',
      'Camera A',
      '--quality',
      '65',
      '--fps',
      '24',
      '--max-width',
      '960',
      '--bandwidth',
      'highest',
      '--behavior',
      'reset',
      '--timeout',
      'clear3s',
      '--av-sync',
      'network',
      '--framesync',
      '--hardware-acceleration',
      '--fix-alpha-blending',
      '--latency-mode',
      'lowest',
      '--disable-audio'
    ]);
    expect(manager.get('ndi:A')).toMatchObject({ refs: 2, state: 'starting' });

    children[0].ready(50123);
    const [a, b] = await Promise.all([first, second]);
    expect(a).toEqual({
      native: true,
      engine: 'ndi',
      streamUrl: 'http://127.0.0.1:50123/videofeed',
      audioUrl: null
    });
    expect(b).toEqual(a);
    expect(manager.get('ndi:A')).toMatchObject({ refs: 2, state: 'ready' });

    manager.releaseOwner(1);
    expect(children[0].killed).toEqual([]);
    expect(manager.get('ndi:A')).toMatchObject({ refs: 1 });

    manager.stop('ndi:A', 2);
    expect(children[0].killed).toEqual(['SIGTERM']);
    expect(manager.get('ndi:A')).toBeNull();
  });

  it('cleans a receiver up when its last owner stops before readiness', async () => {
    const { manager, children, spawn, notifications } = makeManager();
    const pending = manager.start({
      key: 'ndi:starting',
      sourceName: 'Starting source',
      ownerId: 7
    });
    expect(spawn).toHaveBeenCalledTimes(1);
    expect(manager.get('ndi:starting')).toMatchObject({ state: 'starting', refs: 1 });

    manager.stop('ndi:starting', 7);
    await expect(pending).resolves.toMatchObject({
      native: false,
      error: expect.stringMatching(/stopped before/i)
    });
    expect(children[0].killed).toEqual(['SIGTERM']);
    expect(manager.get('ndi:starting')).toBeNull();

    // Late events from the killed generation must not restart or notify.
    children[0].ready(40000);
    children[0].crash(1);
    await vi.advanceTimersByTimeAsync(10_000);
    expect(spawn).toHaveBeenCalledTimes(1);
    expect(notifications).toEqual([]);
  });

  it('resolves a startup failure with the receiver error and leaves no timer running', async () => {
    const { manager, children, spawn } = makeManager();
    const pending = manager.start({
      key: 'ndi:missing',
      sourceName: 'Missing source',
      ownerId: 5
    });
    children[0].line({ ok: false, error: 'NDI source not found: Missing source' });
    await expect(pending).resolves.toEqual({
      native: false,
      error: 'NDI source not found: Missing source'
    });
    expect(manager.get('ndi:missing')).toMatchObject({ state: 'failed' });
    expect(children[0].killed).toEqual(['SIGTERM']);
    await vi.advanceTimersByTimeAsync(60_000);
    expect(spawn).toHaveBeenCalledTimes(1);
  });

  it('releases all of a destroyed webContents owner references', async () => {
    const { manager, children } = makeManager();
    manager.start({ key: 'ndi:A', sourceName: 'A', ownerId: 11 });
    manager.start({ key: 'ndi:A', sourceName: 'A', ownerId: 11 });
    manager.start({ key: 'ndi:A', sourceName: 'A', ownerId: 12 });
    children[0].ready(40100);
    expect(manager.get('ndi:A')).toMatchObject({ refs: 3 });

    manager.releaseOwner(11);
    expect(manager.get('ndi:A')).toMatchObject({ refs: 1 });
    expect(children[0].killed).toEqual([]);

    manager.releaseOwner(12);
    expect(children[0].killed).toEqual(['SIGTERM']);
    expect(manager.get('ndi:A')).toBeNull();
  });
});

describe('NdiReceiverManager source options', () => {
  it('normalizes and serializes the OBS-style NDI source settings', () => {
    expect(normalizeNdiOptions({})).toEqual({
      quality: 80,
      fps: 30,
      maxWidth: 1280,
      behavior: 'reset',
      timeout: 'frame',
      bandwidth: 'highest',
      avSync: 'source_timing',
      hardwareAcceleration: false,
      framesync: false,
      fixAlphaBlending: false,
      latencyMode: 'normal',
      enableAudio: true
    });
    expect(buildNdiReceiverArgs('Cam', { bandwidth: 'audio_only', behavior: 'keepalive' })).toEqual([
      '--serve',
      'Cam',
      '--quality',
      '80',
      '--fps',
      '30',
      '--max-width',
      '1280',
      '--bandwidth',
      'audio_only',
      '--behavior',
      'keepalive',
      '--timeout',
      'frame',
      '--av-sync',
      'source_timing',
      '--latency-mode',
      'normal',
      '--enable-audio'
    ]);
  });

  it('keeps a Pause/Keepalive receiver alive after the last viewer leaves and reuses it', async () => {
    const { manager, spawn, children } = makeManager();
    const options = { behavior: 'pause' as const };
    const first = manager.start({ key: 'ndi:pause', sourceName: 'Pause Cam', ownerId: 1, options });
    children[0].ready(51000);
    await first;

    manager.stop('ndi:pause', 1);
    expect(children[0].killed).toEqual([]);
    expect(manager.get('ndi:pause')).toMatchObject({
      state: 'paused',
      refs: 0,
      streamUrl: 'http://127.0.0.1:51000/videofeed'
    });

    const again = await manager.start({ key: 'ndi:pause', sourceName: 'Pause Cam', ownerId: 2, options });
    expect(again).toMatchObject({ native: true, streamUrl: 'http://127.0.0.1:51000/videofeed' });
    expect(spawn).toHaveBeenCalledTimes(1);
    expect(manager.get('ndi:pause')).toMatchObject({ state: 'ready', refs: 1 });

    manager.shutdownAll();
    expect(children[0].killed).toEqual(['SIGTERM']);
  });

  it('restarts an active receiver when settings change so new options apply immediately', async () => {
    const { manager, children, spawn, notifications } = makeManager();
    const first = manager.start({ key: 'ndi:live', sourceName: 'Live Cam', ownerId: 1 });
    children[0].ready(52000);
    await first;

    manager.reconfigureAll({ quality: 50, bandwidth: 'highest', framesync: true });
    expect(children[0].killed).toEqual(['SIGTERM']);
    expect(spawn).toHaveBeenCalledTimes(2);
    expect(spawn.mock.calls[1][1]).toContain('--framesync');
    expect(spawn.mock.calls[1][1]).toContain('highest');
    expect(manager.get('ndi:live')).toMatchObject({ state: 'recovering', refs: 1 });
    expect(notifications[0]).toMatchObject({ state: 'recovering' });

    children[1].ready(52001);
    expect(manager.get('ndi:live')).toMatchObject({
      state: 'ready',
      streamUrl: 'http://127.0.0.1:52001/videofeed'
    });
    expect(notifications.at(-1)).toMatchObject({
      state: 'ready',
      streamUrl: 'http://127.0.0.1:52001/videofeed',
      recovered: true
    });
  });

  it('reaps a paused receiver after the idle timeout', async () => {
    const { manager, children } = makeManager({ idleTimeoutMs: 1000 });
    const first = manager.start({
      key: 'ndi:idle',
      sourceName: 'Idle Cam',
      ownerId: 1,
      options: { behavior: 'pause' }
    });
    children[0].ready(53000);
    await first;

    manager.stop('ndi:idle', 1);
    expect(manager.get('ndi:idle')).toMatchObject({ state: 'paused' });
    expect(children[0].killed).toEqual([]);
    await vi.advanceTimersByTimeAsync(1001);
    expect(children[0].killed).toEqual(['SIGTERM']);
    expect(manager.get('ndi:idle')).toBeNull();
  });

  it('relays native audio packets and timeout/resume notifications', async () => {
    const { manager, children, notifications } = makeManager();
    const first = manager.start({
      key: 'ndi:audio',
      sourceName: 'Audio Cam',
      ownerId: 23,
      options: { enableAudio: true, timeout: 'clear3s' }
    });
    children[0].ready(54000);
    await first;

    children[0].line({
      ok: true,
      event: 'audio',
      sampleRate: 48000,
      channels: 2,
      samples: 2,
      timestamp: 12345,
      timecode: 23456,
      pcm: 'AAAAAA=='
    });
    expect(notifications.at(-1)).toMatchObject({
      key: 'ndi:audio',
      state: 'audio',
      sampleRate: 48000,
      channels: 2,
      samples: 2,
      timestamp: 12345,
      timecode: 23456,
      pcm: 'AAAAAA==',
      ownerIds: ['23']
    });

    children[0].line({ ok: true, event: 'timeout' });
    expect(notifications.at(-1)).toMatchObject({ key: 'ndi:audio', state: 'timeout' });
    children[0].line({ ok: true, event: 'resumed' });
    expect(notifications.at(-1)).toMatchObject({
      key: 'ndi:audio',
      state: 'ready',
      streamUrl: 'http://127.0.0.1:54000/videofeed',
      recovered: true,
      timeoutResumed: true
    });
    expect(manager.get('ndi:audio')).toMatchObject({ state: 'ready', refs: 1 });
  });
});

describe('NdiReceiverManager crash recovery', () => {
  it('detects a crash, notifies the renderer and recovers with a new stream URL', async () => {
    const { manager, children, spawn, notifications } = makeManager();
    const first = manager.start({ key: 'ndi:A', sourceName: 'A', ownerId: 1 });
    children[0].ready(41000);
    await first;

    children[0].crash(null, 'SIGKILL');
    expect(manager.get('ndi:A').state).toBe('recovering');
    expect(notifications[0]).toMatchObject({
      key: 'ndi:A',
      state: 'recovering',
      attempt: 1,
      maxAttempts: 3
    });
    expect(notifications[0].error).toMatch(/stopped unexpectedly/i);

    await vi.advanceTimersByTimeAsync(100);
    expect(spawn).toHaveBeenCalledTimes(2);
    expect(children[1].killed).toEqual([]);
    children[1].ready(41002);

    expect(manager.get('ndi:A')).toMatchObject({
      state: 'ready',
      streamUrl: 'http://127.0.0.1:41002/videofeed'
    });
    expect(notifications[1]).toMatchObject({
      key: 'ndi:A',
      state: 'ready',
      streamUrl: 'http://127.0.0.1:41002/videofeed',
      recovered: true
    });
  });

  it('treats the native source-disconnected error as a receiver failure', async () => {
    const { manager, children, notifications } = makeManager();
    const first = manager.start({ key: 'ndi:A', sourceName: 'A', ownerId: 1 });
    children[0].ready(42000);
    await first;

    children[0].line({ ok: false, error: 'The NDI source disconnected.' });
    expect(manager.get('ndi:A').state).toBe('recovering');
    expect(notifications[0]).toMatchObject({
      state: 'recovering',
      error: 'The NDI source disconnected.'
    });
    expect(children[0].killed).toEqual(['SIGTERM']);
  });

  it('bounds recovery after repeated crashes and reports a fatal receiver error', async () => {
    const { manager, children, spawn, notifications } = makeManager();
    const first = manager.start({ key: 'ndi:A', sourceName: 'A', ownerId: 1 });
    children[0].ready(43000);
    await first;

    children[0].crash(1);
    await vi.advanceTimersByTimeAsync(100);
    expect(spawn).toHaveBeenCalledTimes(2);
    children[1].crash(1);
    await vi.advanceTimersByTimeAsync(200);
    expect(spawn).toHaveBeenCalledTimes(3);
    children[2].crash(1);
    await vi.advanceTimersByTimeAsync(400);
    expect(spawn).toHaveBeenCalledTimes(4);
    children[3].crash(1);

    expect(manager.get('ndi:A')).toMatchObject({
      state: 'failed',
      recoveryAttempts: 3
    });
    expect(notifications.at(-1)).toMatchObject({
      key: 'ndi:A',
      state: 'error',
      retryExhausted: true,
      attempts: 3,
      maxAttempts: 3
    });
    await vi.advanceTimersByTimeAsync(60_000);
    expect(spawn).toHaveBeenCalledTimes(4);
  });
});

describe('NdiReceiverManager shutdown', () => {
  it('kills starting and ready receivers on application shutdown without recovery', async () => {
    const { manager, children, spawn, notifications } = makeManager();
    const starting = manager.start({ key: 'ndi:start', sourceName: 'One', ownerId: 1 });
    const ready = manager.start({ key: 'ndi:ready', sourceName: 'Two', ownerId: 2 });
    children[1].ready(44000);
    await ready;

    manager.shutdownAll();
    await expect(starting).resolves.toMatchObject({
      native: false,
      error: expect.stringMatching(/shutting down/i)
    });
    expect(children.map(child => child.killed)).toEqual([['SIGTERM'], ['SIGTERM']]);
    expect(manager.get('ndi:start')).toBeNull();
    expect(manager.get('ndi:ready')).toBeNull();

    children[0].crash(1);
    children[1].crash(1);
    await vi.advanceTimersByTimeAsync(60_000);
    expect(spawn).toHaveBeenCalledTimes(2);
    expect(notifications).toEqual([]);
  });
});
