import { beforeEach, describe, expect, it } from 'vitest';
import { streamStatus } from '../src/services/streamStatus';

const webcodecs = {
  fps: 30,
  framesEncoded: 12,
  framesDropped: 1,
  queueSize: 2,
  audioQueueSize: 3,
  audioDropped: 0,
  audioDriftMs: 4.5,
  audioPeakDriftMs: 7,
  audioRate: 1.001,
  audioDiscontinuities: 0,
  avSyncOffsetMs: -2.5,
  avSyncPeakOffsetMs: 3,
  videoRecoveries: 1,
  audioRecoveries: 0,
  videoCodec: 'avc1.640028',
  audioCodec: 'mp4a.40.2',
  mimeType: null
};

const diagnostics = {
  sessionId: 'stream-1-test',
  kind: 'stream' as const,
  ownerId: 1,
  rendererPid: 42,
  state: 'live',
  createdAt: 1000,
  startedAt: 1050,
  firstLiveAt: 1100,
  stoppingAt: null,
  finalizedAt: null,
  startupMs: 50,
  readinessMs: 100,
  finalizationMs: null,
  processIds: [777],
  primaryPid: 777,
  engine: 'webcodecs',
  codec: 'avc1.640028',
  audioCodec: 'mp4a.40.2',
  mimeType: null,
  encoderQueueSize: 2,
  audioEncoderQueueSize: 3,
  droppedFrames: 1,
  droppedAudioFrames: 0,
  droppedPackets: 0,
  droppedBytes: 0,
  transportQueuedPackets: 0,
  transportQueuedBytes: 0,
  transportOutstandingBytes: 0,
  transportLatencyMs: 12,
  transportLatencyAverageMs: 12,
  transportLatencyMaxMs: 20,
  transportLatencySamples: 2,
  audioDriftMs: 4.5,
  audioPeakDriftMs: 7,
  audioRate: 1.001,
  audioDiscontinuities: 0,
  avSyncOffsetMs: -2.5,
  avSyncPeakOffsetMs: 3,
  framesEncoded: 12,
  frames: 12,
  fps: 30,
  bitrateKbps: 4000,
  videoRecoveries: 1,
  audioRecoveries: 0,
  ffmpegErrors: [],
  recordingFinalization: null,
  transports: {},
  rendererTransports: {},
  updatedAt: 1200
};

describe('streamStatus monitoring store', () => {
  beforeEach(() => streamStatus.reset());

  it('merges WebCodecsStats and the main-process diagnostics snapshot into live status', () => {
    streamStatus.begin('YouTube');
    streamStatus.applyStats({
      bitrateKbps: 4100,
      fps: 30,
      dropped: 1,
      webcodecs,
      diagnostics
    });
    const status = streamStatus.get();
    expect(status).toMatchObject({
      live: true,
      state: 'live',
      platform: 'YouTube',
      stats: {
        bitrateKbps: 4100,
        fps: 30,
        dropped: 1,
        webcodecs: {
          queueSize: 2,
          audioQueueSize: 3,
          audioDriftMs: 4.5,
          avSyncOffsetMs: -2.5,
          videoCodec: 'avc1.640028'
        },
        diagnostics: {
          sessionId: 'stream-1-test',
          processIds: [777],
          encoderQueueSize: 2,
          transportLatencyMs: 12,
          droppedFrames: 1,
          audioDriftMs: 4.5,
          avSyncOffsetMs: -2.5
        }
      },
      diagnostics: {
        sessionId: 'stream-1-test',
        codec: 'avc1.640028',
        startupMs: 50,
        readinessMs: 100
      }
    });
  });

  it('clears the previous diagnostics when a new broadcast begins', () => {
    streamStatus.applyStats({ diagnostics, webcodecs });
    expect(streamStatus.get().diagnostics?.sessionId).toBe('stream-1-test');
    streamStatus.begin('Facebook');
    expect(streamStatus.get().diagnostics).toBeUndefined();
    expect(streamStatus.get().stats).toEqual({});
  });
});
