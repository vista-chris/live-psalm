import { EventEmitter } from 'node:events';
import { createRequire } from 'node:module';
import { describe, expect, it } from 'vitest';

const require = createRequire(import.meta.url);
const { BroadcastSessionRegistry } = require('../electron/broadcast-session.cjs');
const { BroadcastDiagnostics } = require('../electron/broadcast-diagnostics.cjs');

const wait = (ms: number) => new Promise((resolve) => setTimeout(resolve, ms));

class FakeProcess extends EventEmitter {
  static nextPid = 8000;
  pid = ++FakeProcess.nextPid;
  stdin: { destroyed: boolean; writableEnded: boolean; end: () => void };
  closed = false;

  constructor({ closeOnStdinEndMs = 0, closeCode = 0 } = {}) {
    super();
    this.stdin = {
      destroyed: false,
      writableEnded: false,
      end: () => {
        if (this.stdin.writableEnded) return;
        this.stdin.writableEnded = true;
        if (closeOnStdinEndMs > 0) {
          setTimeout(() => this.close(closeCode), closeOnStdinEndMs);
        }
      }
    };
  }

  kill() {
    return true;
  }

  close(code = 0) {
    if (this.closed) return;
    this.closed = true;
    this.stdin.destroyed = true;
    this.emit('close', code, null);
  }
}

function setup() {
  const diagnostics = new BroadcastDiagnostics();
  const events: any[] = [];
  const registry = new BroadcastSessionRegistry({
    emit: (session: any, channel: string, payload: any) => {
      const enriched = diagnostics.observeEvent(session, channel, payload);
      events.push({ sessionId: session.id, channel, payload: enriched });
    },
    onSessionCreated: (session: any) =>
      diagnostics.registerSession(session, { rendererPid: 9001 }),
    onSessionFinalized: (session: any, info: any) =>
      diagnostics.observeFinalized(session, info),
    flushDelayMs: 0,
    eofGraceMs: 10,
    termGraceMs: 10,
    killGraceMs: 10,
    logger: { warn: () => {} }
  });
  return { registry, diagnostics, events };
}

describe('BroadcastDiagnostics (active session registry path)', () => {
  it('exposes unique session ids, process/renderer ids and startup timings', async () => {
    const { registry, diagnostics, events } = setup();
    const firstProc = new FakeProcess();
    const first = await registry.startSession('stream', 2, async (session: any) => {
      session.attachProcess(firstProc);
      return { success: true, engine: 'ffmpeg' };
    });
    expect(first.success).toBe(true);
    const session = registry.getActiveSession('stream');
    session.emit('stream-state', { state: 'live' });
    session.emit('stream-stats', { frames: 120, fps: 30, dropped: 2 });

    const statsEvent = events.find((event) => event.channel === 'stream-stats');
    expect(statsEvent.payload.sessionId).toBe(first.sessionId);
    expect(statsEvent.payload.diagnostics.sessionId).toBe(first.sessionId);
    const snapshot = diagnostics.snapshot(first.sessionId);
    expect(snapshot).toMatchObject({
      sessionId: first.sessionId,
      kind: 'stream',
      ownerId: 2,
      rendererPid: 9001,
      primaryPid: firstProc.pid,
      state: 'live',
      frames: 120,
      fps: 30,
      droppedFrames: 2
    });
    expect(snapshot.processIds).toContain(firstProc.pid);
    expect(snapshot.startupMs).toBeGreaterThanOrEqual(0);
    expect(snapshot.readinessMs).toBeGreaterThanOrEqual(snapshot.startupMs);
    expect(session.id).toBe(first.sessionId);

    session.emit('stream-log', 'Error opening output files: Permission denied');
    expect(diagnostics.snapshot(first.sessionId).ffmpegErrors.at(-1).message).toMatch(
      /Permission denied/
    );

    await registry.stopSession('stream', { ownerId: 2, reason: 'operator-stop' });
    const second = await registry.startSession('stream', 2, async () => ({
      success: true
    }));
    expect(second.sessionId).not.toBe(first.sessionId);
  });

  it('aggregates WebCodecsStats, sender/transport drops, latency, drift and A/V offset', async () => {
    const { registry, diagnostics, events } = setup();
    const proc = new FakeProcess();
    const started = await registry.startSession('stream', 1, async (session: any) => {
      session.attachProcess(proc);
      session.media = {
        webcodecs: {
          getStats: () => ({
            queuedPackets: 2,
            queuedBytes: 4096,
            inFlightBytes: 1024,
            droppedPackets: 1,
            droppedBytes: 700,
            outstandingBytes: 5120
          })
        }
      };
      return { success: true, engine: 'webcodecs' };
    });
    const session = registry.getActiveSession('stream');

    diagnostics.observeRendererReport(session, {
      engine: 'webcodecs',
      mimeType: null,
      webcodecs: {
        fps: 30,
        framesEncoded: 300,
        framesDropped: 3,
        queueSize: 2,
        audioQueueSize: 1,
        audioDropped: 4,
        audioDriftMs: 12.5,
        audioPeakDriftMs: 18,
        audioRate: 1.001,
        audioDiscontinuities: 1,
        avSyncOffsetMs: -7.5,
        avSyncPeakOffsetMs: 9,
        videoRecoveries: 2,
        audioRecoveries: 1,
        videoCodec: 'avc1.640028',
        audioCodec: 'mp4a.40.2'
      },
      transports: {
        video: {
          packetsDropped: 2,
          bytesDropped: 300,
          queuedPackets: 1,
          queuedBytes: 100,
          averageLatencyMs: 20,
          maxLatencyMs: 30,
          lastLatencyMs: 18,
          latencySamples: 2
        }
      }
    });
    session.emit('stream-stats', { frames: 300, fps: 30, dropped: 1 });

    const snapshot = diagnostics.snapshot(started.sessionId);
    expect(snapshot).toMatchObject({
      engine: 'webcodecs',
      codec: 'avc1.640028',
      audioCodec: 'mp4a.40.2',
      encoderQueueSize: 2,
      audioEncoderQueueSize: 1,
      droppedFrames: 4,
      droppedAudioFrames: 4,
      droppedPackets: 3,
      droppedBytes: 1000,
      transportLatencySamples: 2,
      transportLatencyAverageMs: 20,
      transportLatencyMaxMs: 30,
      audioDriftMs: 12.5,
      audioPeakDriftMs: 18,
      audioRate: 1.001,
      audioDiscontinuities: 1,
      avSyncOffsetMs: -7.5,
      avSyncPeakOffsetMs: 9,
      videoRecoveries: 2,
      audioRecoveries: 1,
      transportQueuedPackets: 3,
      transportQueuedBytes: 4196,
      transportOutstandingBytes: 5220
    });
    const latest = events.filter((event) => event.channel === 'stream-stats').at(-1);
    expect(latest.payload.diagnostics).toMatchObject({
      codec: 'avc1.640028',
      encoderQueueSize: 2,
      droppedPackets: 3
    });
  });

  it('records failed recording finalization with success:false and preserves the process id', async () => {
    const { registry, diagnostics, events } = setup();
    const proc = new FakeProcess({ closeOnStdinEndMs: 15, closeCode: 1 });
    const started = await registry.startSession(
      'recording',
      3,
      async (session: any) => {
        session.attachProcess(proc, {
          onClose: (code: number) => ({
            filePath: 'C:/videos/stalled.mp4',
            code,
            error: 'encoder failed while flushing'
          })
        });
        return { success: true, engine: 'live_psalms_engine.c' };
      },
      { filePath: 'C:/videos/stalled.mp4' }
    );

    const result = await registry.stopSession('recording', {
      ownerId: 3,
      reason: 'operator-stop'
    });
    await wait(0);
    const ended = events.filter((event) => event.channel === 'recording-ended');
    expect(result.success).toBe(false);
    expect(ended).toHaveLength(1);
    expect(ended[0].payload).toMatchObject({
      sessionId: started.sessionId,
      success: false,
      error: 'encoder failed while flushing',
      filePath: 'C:/videos/stalled.mp4'
    });
    const snapshot = diagnostics.snapshot(started.sessionId);
    expect(snapshot.recordingFinalization).toMatchObject({
      status: 'failed',
      success: false,
      error: 'encoder failed while flushing',
      filePath: 'C:/videos/stalled.mp4'
    });
    expect(snapshot.ffmpegErrors.at(-1).message).toMatch(/flushing/);
    expect(snapshot.processIds).toContain(proc.pid);
    expect(snapshot.state).toBe('failed');
    expect(snapshot.finalizedAt).toBeTypeOf('number');
    expect(snapshot.finalizationMs).toBeGreaterThanOrEqual(0);
  });

  it('keeps a completed successful recording in the recent diagnostics list', async () => {
    const { registry, diagnostics } = setup();
    const proc = new FakeProcess({ closeOnStdinEndMs: 5, closeCode: 0 });
    const started = await registry.startSession(
      'recording',
      4,
      async (session: any) => {
        session.attachProcess(proc, {
          onClose: (code: number) => ({ filePath: 'C:/videos/ok.mp4', code })
        });
        return { success: true, engine: 'ffmpeg' };
      },
      { filePath: 'C:/videos/ok.mp4' }
    );
    await registry.stopSession('recording', { ownerId: 4, reason: 'operator-stop' });
    await wait(0);
    const snapshot = diagnostics.snapshot(started.sessionId);
    expect(snapshot.recordingFinalization).toMatchObject({
      status: 'finalized',
      success: true,
      filePath: 'C:/videos/ok.mp4'
    });
    expect(snapshot.processIds).toContain(proc.pid);
    expect(diagnostics.list().some((entry: any) => entry.sessionId === started.sessionId)).toBe(true);
  });

  it('records a failed encoder startup even though no terminal renderer event is emitted', async () => {
    const { registry, diagnostics, events } = setup();
    const started = await registry.startSession('stream', 6, async () => ({
      success: false,
      error: 'spawn ffmpeg ENOENT'
    }));
    expect(started.success).toBe(false);
    expect(events).toEqual([]);
    const records = diagnostics.list();
    expect(records).toHaveLength(1);
    expect(records[0]).toMatchObject({ kind: 'stream', state: 'failed' });
    expect(records[0].ffmpegErrors.at(-1).message).toMatch(/ENOENT/);
    expect(records[0].finalizedAt).toBeTypeOf('number');
  });

  it('keeps the actual encoder and the negotiated MediaRecorder MIME type separately', async () => {
    const { registry, diagnostics } = setup();
    const started = await registry.startSession('stream', 8, async () => ({
      success: true,
      engine: 'ffmpeg'
    }));
    const session = registry.getActiveSession('stream');
    diagnostics.observeConfig(session, {
      codec: 'h264_nvenc',
      audioCodec: 'aac',
      engine: 'ffmpeg'
    });
    diagnostics.observeRendererReport(session, {
      mimeType: 'video/webm;codecs=vp8,opus'
    });
    expect(diagnostics.snapshot(started.sessionId)).toMatchObject({
      codec: 'h264_nvenc',
      audioCodec: 'aac',
      engine: 'ffmpeg',
      mimeType: 'video/webm;codecs=vp8,opus'
    });
  });
});
