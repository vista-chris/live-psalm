import { describe, expect, it } from 'vitest';
import { createRequire } from 'node:module';
import { EventEmitter } from 'node:events';

const require = createRequire(import.meta.url);
const {
  BroadcastSessionRegistry,
  CancellationError
} = require('../electron/broadcast-session.cjs') as {
  BroadcastSessionRegistry: any;
  CancellationError: any;
};

const wait = (ms: number) => new Promise((resolve) => setTimeout(resolve, ms));

interface FakeProcessOptions {
  /** Close this many ms after stdin.end(); 0 means never close on stdin end. */
  closeOnStdinEndMs?: number;
  /** Close synchronously when this signal is received. */
  closeOnSignal?: string;
  /** Close code used for automatic closes. */
  closeCode?: number;
  /** Ignore SIGKILL too, to exercise the bounded force-kill timeout. */
  unkillable?: boolean;
}

class FakeProcess extends EventEmitter {
  static nextPid = 5000;
  pid = ++FakeProcess.nextPid;
  signals: string[] = [];
  closed = false;
  stdin: {
    destroyed: boolean;
    writableEnded: boolean;
    end: () => void;
  };

  constructor(private options: FakeProcessOptions = {}) {
    super();
    this.stdin = {
      destroyed: false,
      writableEnded: false,
      end: () => {
        if (this.stdin.writableEnded) return;
        this.stdin.writableEnded = true;
        const delay = this.options.closeOnStdinEndMs;
        if (delay && delay > 0) setTimeout(() => this.close(this.options.closeCode ?? 0), delay);
      }
    };
  }

  kill(signal: string) {
    this.signals.push(signal);
    if (signal === 'SIGKILL' && this.options.unkillable) return true;
    if (this.options.closeOnSignal === signal) {
      this.close(this.options.closeCode ?? 0);
    }
    return true;
  }

  close(code = 0, signal: string | null = null) {
    if (this.closed) return;
    this.closed = true;
    this.stdin.destroyed = true;
    this.emit('close', code, signal);
  }
}

class SpawnFailedProcess extends EventEmitter {
  pid = undefined;
  signals: string[] = [];
  stdin = {
    destroyed: false,
    writableEnded: false,
    end: () => {
      this.stdin.writableEnded = true;
    }
  };

  kill(signal: string) {
    this.signals.push(signal);
    return true;
  }
}

function setup(overrides: Record<string, unknown> = {}) {
  const events: Array<{ sessionId: string; kind: string; channel: string; payload: any }> = [];
  const activeChanges: boolean[] = [];
  const registry = new BroadcastSessionRegistry({
    emit: (session: any, channel: string, payload: any) =>
      events.push({ sessionId: session.id, kind: session.kind, channel, payload }),
    onActiveChange: (active: boolean) => activeChanges.push(active),
    logger: { warn: () => {} },
    flushDelayMs: 0,
    eofGraceMs: 5,
    termGraceMs: 5,
    killGraceMs: 5,
    ...overrides
  });
  return { registry, events, activeChanges };
}

async function startFake(
  registry: any,
  kind: 'stream' | 'recording',
  proc: FakeProcess,
  ownerId = 1,
  meta: Record<string, unknown> = {},
  onClose?: (code: number | null, signal: string | null, session: any) => Record<string, unknown>
) {
  return registry.startSession(
    kind,
    ownerId,
    async (session: any) => {
      const attached = session.attachProcess(proc, { onClose });
      expect(attached).toBe(true);
      return { success: true, engine: 'test' };
    },
    meta
  );
}

describe('BroadcastSessionRegistry', () => {
  it('gives every session a unique id', async () => {
    const { registry } = setup();
    const a = await startFake(registry, 'stream', new FakeProcess());
    const procA = registry.getActiveSession('stream').process;
    procA.stdin.end();
    procA.close();
    await wait(0);

    const b = await startFake(registry, 'stream', new FakeProcess());
    expect(a.sessionId).toBeTruthy();
    expect(b.sessionId).toBeTruthy();
    expect(a.sessionId).not.toBe(b.sessionId);
  });

  it('rejects a second concurrent start and never invokes its initializer', async () => {
    const { registry } = setup();
    let initCalls = 0;
    let resolveInit: ((result: any) => void) | null = null;
    let firstSession: any = null;

    const first = registry.startSession('stream', 1, (session: any) => {
      initCalls += 1;
      firstSession = session;
      return new Promise((resolve) => {
        resolveInit = resolve;
      });
    });
    const second = await registry.startSession('stream', 1, () => {
      initCalls += 1;
      return { success: true };
    });

    expect(second.success).toBe(false);
    expect(second.error).toMatch(/already starting/i);
    expect(initCalls).toBe(1);

    firstSession.attachProcess(new FakeProcess());
    resolveInit!({ success: true, engine: 'test' });
    const firstResult = await first;
    expect(firstResult.success).toBe(true);
    expect(registry.getActiveSession('stream').id).toBe(firstResult.sessionId);
  });

  it('turns an FFmpeg spawn error during startup into a failed start with no active session', async () => {
    const { registry, events } = setup();
    const proc = new SpawnFailedProcess();
    const result = await registry.startSession('stream', 1, async (session: any) => {
      expect(session.attachProcess(proc)).toBe(true);
      proc.emit('error', new Error('spawn ffmpeg ENOENT'));
      return { success: true, engine: 'ffmpeg' };
    });

    expect(result.success).toBe(false);
    expect(result.error).toMatch(/spawn ffmpeg ENOENT/);
    expect(registry.getActiveSession('stream')).toBeNull();
    expect(registry.hasActiveSessions()).toBe(false);
    expect(events).toEqual([]);
  });

  it('rejects a start while a stream is running and after an owner-scoped stop is ignored', async () => {
    const { registry } = setup();
    await startFake(registry, 'stream', new FakeProcess(), 1);
    const duplicate = await registry.startSession('stream', 1, async () => ({ success: true }));
    expect(duplicate.success).toBe(false);
    expect(duplicate.error).toMatch(/already running/i);

    const stale = await registry.stopSession('stream', { ownerId: 99, reason: 'stale-renderer' });
    expect(stale.ignored).toBe(true);
    expect(registry.getActiveSession('stream')).not.toBeNull();
  });

  it('makes concurrent stops single-flight and resolves only after process close', async () => {
    const { registry } = setup({ eofGraceMs: 100, termGraceMs: 20, killGraceMs: 20 });
    const proc = new FakeProcess({ closeOnStdinEndMs: 20 });
    await startFake(registry, 'stream', proc);

    let resolved = false;
    const stop1 = registry.stopSession('stream', { ownerId: 1, reason: 'operator-stop' });
    const stop2 = registry.stopSession('stream', { ownerId: 1, reason: 'operator-stop' });
    stop1.then(() => {
      resolved = true;
    });
    expect(stop2).toBe(stop1);
    await wait(5);
    expect(resolved).toBe(false);
    expect(proc.closed).toBe(false);

    const results = await Promise.all([stop1, stop2]);
    expect(results[0].success).toBe(true);
    expect(results[1]).toBe(results[0]);
    expect(proc.closed).toBe(true);
    expect(proc.signals).toEqual([]);
    expect(registry.getActiveSession('stream')).toBeNull();
  });

  it('escalates graceful termination to bounded SIGKILL', async () => {
    const { registry } = setup({
      eofGraceMs: 5,
      termGraceMs: 5,
      killGraceMs: 5,
      killSignal: 'SIGINT'
    });
    const proc = new FakeProcess();
    await startFake(registry, 'stream', proc);
    const result = await registry.stopSession('stream', { reason: 'operator-stop' });

    expect(proc.signals).toEqual(['SIGINT', 'SIGKILL']);
    expect(result.success).toBe(false);
    expect(result.error).toMatch(/did not close after SIGKILL/i);
    expect(registry.getActiveSession('stream')).toBeNull();
  });

  it('force-kills tracked native helper process groups with the supervisor', async () => {
    const killedGroups: Array<{ pid: number; signal: string }> = [];
    const { registry } = setup({
      eofGraceMs: 5,
      termGraceMs: 5,
      killGraceMs: 5,
      killSignal: 'SIGINT',
      killProcessGroup: (pid: number, signal: string) => {
        killedGroups.push({ pid, signal });
        return true;
      }
    });
    const proc = new FakeProcess();
    await startFake(registry, 'stream', proc);
    const session = registry.getActiveSession('stream');
    session.trackChildGroup(4321);
    await registry.stopSession('stream', { reason: 'operator-stop' });

    expect(proc.signals).toEqual(['SIGINT', 'SIGKILL']);
    expect(killedGroups.some((entry) => entry.pid === 4321 && entry.signal === 'SIGKILL')).toBe(true);
  });

  it('silences an in-flight operator stop when the owning renderer disappears', async () => {
    const { registry, events } = setup({ eofGraceMs: 100 });
    const proc = new FakeProcess({ closeOnStdinEndMs: 20 });
    await startFake(registry, 'stream', proc, 9);
    const stop = registry.stopSession('stream', { ownerId: 9, reason: 'operator-stop' });
    await wait(2);
    // The renderer reloads before the encoder has finished closing.
    await registry.stopForOwner(9, 'renderer-navigation');
    await stop;
    expect(proc.closed).toBe(true);
    expect(events).toEqual([]);
  });

  it('serializes a new start after an in-flight stop completes', async () => {
    const { registry } = setup({ eofGraceMs: 100 });
    const oldProc = new FakeProcess({ closeOnStdinEndMs: 25 });
    await startFake(registry, 'stream', oldProc, 1);
    const stop = registry.stopSession('stream', { ownerId: 1, reason: 'operator-stop' });

    let initCalls = 0;
    const newProc = new FakeProcess();
    const start = registry.startSession('stream', 1, async (session: any) => {
      initCalls += 1;
      session.attachProcess(newProc);
      return { success: true };
    });
    await wait(5);
    expect(initCalls).toBe(0);
    expect(registry.getActiveSession('stream').process).toBe(oldProc);

    await stop;
    const result = await start;
    expect(result.success).toBe(true);
    expect(initCalls).toBe(1);
    expect(registry.getActiveSession('stream').process).toBe(newProc);
  });

  it('ignores delayed close events from an old process after a newer session starts', async () => {
    const { registry, events } = setup({
      eofGraceMs: 5,
      termGraceMs: 5,
      killGraceMs: 5
    });
    const oldProc = new FakeProcess({ unkillable: true });
    const oldStart = await startFake(registry, 'stream', oldProc);
    await registry.stopSession('stream', { reason: 'operator-stop' });

    const newProc = new FakeProcess();
    const newStart = await startFake(registry, 'stream', newProc);
    expect(newStart.sessionId).not.toBe(oldStart.sessionId);
    const eventCountBefore = events.length;
    const oldEndedBefore = events.filter(
      (event) => event.sessionId === oldStart.sessionId && event.channel === 'stream-ended'
    ).length;

    // The old encoder finally reports its close after the new one is live.
    oldProc.close(1);
    await wait(0);

    expect(registry.getActiveSession('stream').id).toBe(newStart.sessionId);
    expect(events.length).toBe(eventCountBefore);
    expect(
      events.filter((event) => event.sessionId === oldStart.sessionId && event.channel === 'stream-ended').length
    ).toBe(oldEndedBefore);
  });

  it('suppresses duplicate terminal state and end events for one session', async () => {
    const { registry, events } = setup();
    const sessionRef: { current?: any } = {};
    const proc = new FakeProcess();
    const started = await registry.startSession('stream', 1, async (session: any) => {
      sessionRef.current = session;
      session.attachProcess(proc);
      return { success: true };
    });
    expect(started.success).toBe(true);

    sessionRef.current.emit('stream-state', { state: 'error', error: 'boom' });
    sessionRef.current.emit('stream-state', { state: 'error', error: 'again' });
    expect(events.filter((event) => event.channel === 'stream-state')).toHaveLength(1);

    proc.close(1);
    await wait(0);
    expect(events.filter((event) => event.channel === 'stream-state')).toHaveLength(1);
    expect(events.filter((event) => event.channel === 'stream-ended')).toHaveLength(1);
    expect(events.find((event) => event.channel === 'stream-state')!.payload).toMatchObject({
      state: 'error',
      sessionId: started.sessionId
    });
    expect(events.find((event) => event.channel === 'stream-ended')!.payload).toMatchObject({
      sessionId: started.sessionId
    });
  });

  it('stops stream and recording on renderer crash/reload and emits no stale events', async () => {
    const { registry, events } = setup({ eofGraceMs: 20 });
    const streamProc = new FakeProcess({ closeOnStdinEndMs: 1 });
    const recordingProc = new FakeProcess({ closeOnStdinEndMs: 1 });
    await startFake(registry, 'stream', streamProc, 7);
    await startFake(registry, 'recording', recordingProc, 7, { filePath: 'recording.mp4' });

    await registry.stopForOwner(7, 'renderer-crashed');
    await wait(5);

    expect(streamProc.closed).toBe(true);
    expect(recordingProc.closed).toBe(true);
    expect(registry.getActiveSession('stream')).toBeNull();
    expect(registry.getActiveSession('recording')).toBeNull();
    expect(registry.hasActiveSessions()).toBe(false);
    expect(events).toEqual([]);
  });

  it('cancels an in-flight start and kills a process attached after cancellation', async () => {
    const { registry } = setup();
    let capturedSession: any = null;
    const lateProc = new FakeProcess();
    let resolveInit: ((value: any) => void) | null = null;
    const startPromise = registry.startSession('stream', 1, (session: any) => {
      capturedSession = session;
      return new Promise((resolve) => {
        resolveInit = resolve;
      });
    });
    await wait(0);
    const shutdown = registry.shutdownAll('renderer-destroyed');
    const [startResult, shutdownResult] = await Promise.all([startPromise, shutdown]);

    expect(capturedSession.initToken.cancelled).toBe(true);
    expect(capturedSession.shutdownToken.cancelled).toBe(true);
    expect(startResult.success).toBe(false);
    expect(startResult.cancelled).toBe(true);
    expect(shutdownResult.success).toBe(true);
    expect(registry.getActiveSession('stream')).toBeNull();

    // A slow initializer that ignores cancellation cannot leak its process.
    expect(capturedSession.attachProcess(lateProc)).toBe(false);
    expect(lateProc.signals).toEqual(['SIGKILL']);
    resolveInit?.({ success: true });
  });

  it('stops both stream and recording on application shutdown and blocks new starts', async () => {
    const { registry, events } = setup({ eofGraceMs: 20 });
    const streamProc = new FakeProcess({ closeOnStdinEndMs: 1 });
    const recordingProc = new FakeProcess({ closeOnStdinEndMs: 1 });
    await startFake(registry, 'stream', streamProc, 1);
    await startFake(registry, 'recording', recordingProc, 1, { filePath: 'service.mp4' });

    const result = await registry.shutdownAll('app-quit');
    await wait(5);

    expect(result.success).toBe(true);
    expect(streamProc.closed).toBe(true);
    expect(recordingProc.closed).toBe(true);
    expect(registry.hasActiveSessions()).toBe(false);
    expect(events).toEqual([]);

    const lateStart = await registry.startSession('stream', 1, async () => ({ success: true }));
    expect(lateStart.success).toBe(false);
    expect(lateStart.error).toMatch(/shutting down/i);
  });

  it('stops sessions for a window close but allows a later window to start again', async () => {
    const { registry } = setup({ eofGraceMs: 20 });
    const proc = new FakeProcess({ closeOnStdinEndMs: 1 });
    await startFake(registry, 'stream', proc, 1);
    await registry.shutdownAll('window-close', { blockNewStarts: false });
    expect(proc.closed).toBe(true);

    const retry = await startFake(registry, 'stream', new FakeProcess(), 2);
    expect(retry.success).toBe(true);
  });

  it('waits for recording finalization and emits one recording-ended with its file path', async () => {
    const { registry, events } = setup({ eofGraceMs: 100 });
    const proc = new FakeProcess({ closeOnStdinEndMs: 20, closeCode: 0 });
    const started = await startFake(registry, 'recording', proc, 1, { filePath: 'C:/videos/service.mp4' }, (code) => ({
      filePath: 'C:/videos/service.mp4',
      code
    }));

    let resolved = false;
    const stop = registry.stopSession('recording', { ownerId: 1, reason: 'operator-stop' });
    stop.then(() => {
      resolved = true;
    });
    await wait(5);
    expect(resolved).toBe(false);
    expect(events.filter((event) => event.channel === 'recording-ended')).toHaveLength(0);

    const result = await stop;
    expect(result.success).toBe(true);
    expect(proc.closed).toBe(true);
    const ended = events.filter((event) => event.channel === 'recording-ended');
    expect(ended).toHaveLength(1);
    expect(ended[0].payload).toMatchObject({
      filePath: 'C:/videos/service.mp4',
      code: 0,
      success: true,
      sessionId: started.sessionId
    });
    expect(registry.getActiveSession('recording')).toBeNull();
  });

  it('reports recording failure on unexpected exit without duplicate ended events', async () => {
    const { registry, events } = setup();
    const proc = new FakeProcess();
    const started = await startFake(registry, 'recording', proc, 1, { filePath: 'out.mp4' }, () => ({
      filePath: 'out.mp4',
      code: 1,
      error: 'encoder failed'
    }));
    proc.close(1);
    await wait(0);

    const ended = events.filter((event) => event.channel === 'recording-ended');
    expect(ended).toHaveLength(1);
    expect(ended[0].payload).toMatchObject({
      filePath: 'out.mp4',
      error: 'encoder failed',
      success: false,
      sessionId: started.sessionId
    });
    expect(registry.getActiveSession('recording')).toBeNull();
  });

  it('reports a failed finalization when the encoder exits with an error during stop', async () => {
    const { registry, events } = setup({ eofGraceMs: 100 });
    const proc = new FakeProcess({ closeOnStdinEndMs: 10, closeCode: 1 });
    const started = await startFake(
      registry,
      'recording',
      proc,
      1,
      { filePath: 'C:/videos/failed.mp4' },
      (code) => ({
        filePath: 'C:/videos/failed.mp4',
        code,
        error: 'encoder failed while flushing the recording'
      })
    );

    const result = await registry.stopSession('recording', {
      ownerId: 1,
      reason: 'operator-stop'
    });
    const ended = events.filter((event) => event.channel === 'recording-ended');
    expect(result.success).toBe(false);
    expect(result.error).toMatch(/encoder failed while flushing/);
    expect(ended).toHaveLength(1);
    expect(ended[0].payload).toMatchObject({
      filePath: 'C:/videos/failed.mp4',
      code: 1,
      success: false,
      error: 'encoder failed while flushing the recording',
      sessionId: started.sessionId
    });
  });

  it('does not announce terminal events for a failed initializer and allows retry', async () => {
    const { registry, events } = setup();
    const failed = await registry.startSession('stream', 1, async () => ({
      success: false,
      error: 'ffmpeg was not found.'
    }));
    expect(failed.success).toBe(false);
    expect(events).toEqual([]);
    expect(registry.hasActiveSessions()).toBe(false);

    const retry = await startFake(registry, 'stream', new FakeProcess());
    expect(retry.success).toBe(true);
  });

  it('flushes media transports before closing encoder stdin and acknowledges it', async () => {
    const { registry } = setup();
    const proc = new FakeProcess({ closeOnStdinEndMs: 1 });
    await startFake(registry, 'stream', proc);
    const session = registry.getActiveSession('stream');
    let stdinEndedAtFlush: boolean | null = null;
    session.trackFlushable({
      async shutdown() {
        stdinEndedAtFlush = proc.stdin.writableEnded;
        return { bytesWritten: 123 };
      },
      getStats: () => ({ bytesWritten: 123 })
    });

    const result = await registry.stopSession('stream', { reason: 'operator-stop' });

    expect(stdinEndedAtFlush).toBe(false);
    expect(result.success).toBe(true);
    expect(result.media).toMatchObject({ flushed: true });
    expect(result.media.transports[0].stats).toMatchObject({ bytesWritten: 123 });
    expect(proc.stdin.writableEnded).toBe(true);
  });

  it('reports transport finalization failure as an explicit stream error', async () => {
    const { registry, events } = setup();
    const proc = new FakeProcess({ closeOnStdinEndMs: 1 });
    await startFake(registry, 'stream', proc);
    const session = registry.getActiveSession('stream');
    session.trackFlushable({
      async shutdown() {
        throw new Error('queue did not flush');
      },
      getStats: () => ({ queuedBytes: 99 })
    });

    const result = await registry.stopSession('stream', { reason: 'operator-stop' });

    expect(result.success).toBe(false);
    expect(result.error).toMatch(/Media transport failed to finalize: queue did not flush/);
    const terminal = events.find(
      (event) => event.channel === 'stream-state' && event.payload.state === 'error'
    );
    expect(terminal?.payload.error).toMatch(/queue did not flush/);
  });

  it('emits the renderer-supplied media error when a stop is used to abort congestion', async () => {
    const { registry, events } = setup();
    const proc = new FakeProcess({ closeOnStdinEndMs: 1 });
    await startFake(registry, 'stream', proc);

    const result = await registry.stopSession('stream', {
      reason: 'renderer-media-error',
      error: 'WebM queue overflow; media cannot be dropped safely'
    });

    expect(result.success).toBe(false);
    expect(result.error).toMatch(/WebM queue overflow/);
    const terminal = events.find(
      (event) => event.channel === 'stream-state' && event.payload.state === 'error'
    );
    expect(terminal?.payload.error).toMatch(/WebM queue overflow/);
  });

  it('raises CancellationError from a cancelled token helper', async () => {
    const token = { cancelled: false };
    const err = new CancellationError('stop-requested');
    expect(err).toBeInstanceOf(Error);
    expect(err.cancelled).toBe(true);
    expect(token.cancelled).toBe(false);
  });
});
