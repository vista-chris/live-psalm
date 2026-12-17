import { afterAll, beforeEach, describe, expect, it, vi } from 'vitest';
import { WebCodecsStreamer } from '../src/services/webcodecsStreamer';
import { MediaClock } from '../src/services/mediaClock';

const originalVideoEncoder = Object.getOwnPropertyDescriptor(globalThis, 'VideoEncoder');

class FakeVideoEncoder {
  static isConfigSupported = vi.fn(async (config: any) => ({ supported: true, config }));
  static instances: FakeVideoEncoder[] = [];
  configure = vi.fn();
  close = vi.fn();
  encodeQueueSize = 0;

  constructor(public readonly init: any) {
    FakeVideoEncoder.instances.push(this);
  }
}

const videoConfig = {
  codec: 'avc1.640028',
  width: 1280,
  height: 720,
  bitrate: 4_000_000,
  framerate: 30,
  latencyMode: 'realtime',
  hardwareAcceleration: 'prefer-hardware',
  avc: { format: 'annexb' },
  bitrateMode: 'constant'
} as any;

function runningStreamer() {
  const streamer = new WebCodecsStreamer() as any;
  streamer.state = 'running';
  streamer.session = 7;
  streamer.fps = 30;
  streamer.frameIntervalUs = 33_333;
  streamer.targetWidth = 1280;
  streamer.targetHeight = 720;
  streamer.videoConfig = { ...videoConfig, avc: { ...videoConfig.avc } };
  streamer.bitrateKbps = 4000;
  streamer.keyframeRequested = false;
  streamer.videoEncoder = { configure: vi.fn(), close: vi.fn(), encodeQueueSize: 0 };
  streamer.options = {
    onInfo: vi.fn(),
    onError: vi.fn(),
    onStats: vi.fn(),
    sendVideo: vi.fn(),
    sendAudio: vi.fn()
  };
  streamer.mediaClock = new MediaClock(0);
  return streamer;
}

beforeEach(() => {
  Object.defineProperty(globalThis, 'VideoEncoder', {
    configurable: true,
    writable: true,
    value: FakeVideoEncoder
  });
  FakeVideoEncoder.instances = [];
  FakeVideoEncoder.isConfigSupported.mockReset();
  FakeVideoEncoder.isConfigSupported.mockImplementation(async (config: any) => ({
    supported: true,
    config
  }));
});

afterAll(() => {
  if (originalVideoEncoder) Object.defineProperty(globalThis, 'VideoEncoder', originalVideoEncoder);
  else delete (globalThis as any).VideoEncoder;
});

describe('WebCodecsStreamer bitrate changes', () => {
  it('validates a new bitrate against the encoder config actually selected', async () => {
    const streamer = runningStreamer();
    const info = streamer.options.onInfo;

    const applied = await streamer.setBitrate(2500);

    expect(applied).toBe(true);
    const candidate = FakeVideoEncoder.isConfigSupported.mock.calls[0][0];
    expect(candidate).toMatchObject({
      codec: 'avc1.640028',
      hardwareAcceleration: 'prefer-hardware',
      latencyMode: 'realtime',
      width: 1280,
      height: 720,
      framerate: 30,
      bitrate: 2_500_000
    });
    expect(candidate.avc).toEqual({ format: 'annexb' });
    expect(streamer.videoEncoder.configure).toHaveBeenCalledWith(candidate);
    expect(streamer.bitrateKbps).toBe(2500);
    expect(streamer.videoConfig.bitrate).toBe(2_500_000);
    expect(streamer.keyframeRequested).toBe(true);
    expect(info).toHaveBeenCalledWith(expect.stringMatching(/2500 kbps.*avc1\.640028/));
  });

  it('does not reconfigure the encoder when the selected config rejects the bitrate', async () => {
    const streamer = runningStreamer();
    FakeVideoEncoder.isConfigSupported.mockResolvedValueOnce({ supported: false } as any);

    const applied = await streamer.setBitrate(9000);

    expect(applied).toBe(false);
    expect(streamer.videoEncoder.configure).not.toHaveBeenCalled();
    expect(streamer.bitrateKbps).toBe(4000);
    expect(streamer.videoConfig.bitrate).toBe(4_000_000);
    expect(streamer.keyframeRequested).toBe(false);
    expect(streamer.options.onError).toHaveBeenCalledWith(
      expect.objectContaining({
        stage: 'video',
        recoverable: true,
        fatal: false,
        message: expect.stringMatching(/9000 kbps is not supported/i)
      })
    );
  });
});

describe('WebCodecsStreamer encoder recovery', () => {
  it('recreates the encoder on the resolved config and requests a keyframe', async () => {
    const streamer = runningStreamer();
    streamer.startTimeUs = Math.round(performance.now() * 1000) - 1_000_000;
    streamer.frameIndex = 0;
    streamer.framesDropped = 0;
    streamer.videoRecoveries = 0;
    streamer.videoRecoveryAttempts = 1;

    await streamer.recoverVideoEncoder(7);

    expect(FakeVideoEncoder.instances).toHaveLength(1);
    expect(streamer.videoEncoder).toBe(FakeVideoEncoder.instances[0]);
    expect(streamer.videoEncoder.configure).toHaveBeenCalledWith(streamer.videoConfig);
    expect(streamer.keyframeRequested).toBe(true);
    expect(streamer.videoRecoveries).toBe(1);
    // Slots missed during recovery are skipped rather than stamped in the past.
    expect(streamer.frameIndex).toBeGreaterThan(20);
    expect(streamer.framesDropped).toBeGreaterThan(20);
    expect(streamer.options.onInfo).toHaveBeenCalledWith(
      expect.stringMatching(/recovered; requesting a keyframe/i)
    );
  });

  it('reports a fatal video error when recovery attempts are exhausted', () => {
    const streamer = runningStreamer();
    const stop = vi.fn(async () => undefined);
    streamer.stop = stop;
    streamer.videoRecoveryAttempts = 3;
    streamer.videoRecoveryWindowAt = performance.now();

    streamer.beginVideoRecovery(7, 'Video encoder stopped: boom');

    expect(streamer.options.onError).toHaveBeenCalledWith(
      expect.objectContaining({
        stage: 'video',
        recoverable: false,
        fatal: true,
        message: expect.stringMatching(/Recovery attempts were exhausted/i)
      })
    );
    expect(stop).toHaveBeenCalledTimes(1);
  });
});
