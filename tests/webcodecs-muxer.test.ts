import { describe, expect, it, vi } from 'vitest';
import { MpegTsMuxer, toPts33 } from '../electron/webcodecs-muxer.cjs';
import { WebCodecsInput } from '../electron/webcodecs-input.cjs';
import { webcodecsFfmpegArgs } from '../electron/encoder-config.cjs';

function packets(buffer: Buffer): Buffer[] {
  const result: Buffer[] = [];
  for (let offset = 0; offset + 188 <= buffer.length; offset += 188) {
    result.push(buffer.subarray(offset, offset + 188));
  }
  return result;
}

function pidOf(packet: Buffer): number {
  return ((packet[1] & 0x1f) << 8) | packet[2];
}

function ptsOfPesStart(packet: Buffer): number {
  const adaptationControl = (packet[3] >> 4) & 0x03;
  const payload = adaptationControl === 3 ? 5 + packet[4] : 4;
  expect(packet.subarray(payload, payload + 3)).toEqual(Buffer.from([0, 0, 1]));
  const flags = packet[payload + 7];
  expect(flags & 0x80).toBe(0x80);
  const b0 = packet[payload + 9];
  const b1 = packet[payload + 10];
  const b2 = packet[payload + 11];
  const b3 = packet[payload + 12];
  const b4 = packet[payload + 13];
  return (
    Math.floor((b0 & 0x0e) / 2) * 2 ** 30 +
    b1 * 2 ** 22 +
    Math.floor(b2 / 2) * 2 ** 15 +
    b3 * 2 ** 7 +
    Math.floor(b4 / 2)
  );
}

function findFirstPesPacket(packetList: Buffer[], pid: number): Buffer {
  const packet = packetList.find(
    p => pidOf(p) === pid && (p[1] & 0x40) !== 0 && p.subarray(4 + ((p[3] >> 4) & 3 ? 1 + p[4] : 0)).subarray(0, 3).equals(Buffer.from([0,0,1]))
  );
  if (!packet) throw new Error(`No PES start found for PID ${pid}`);
  return packet;
}

describe('MpegTsMuxer', () => {
  it('emits PAT/PMT and timestamped video/audio PES packets', () => {
    const muxer = new MpegTsMuxer({ hasAudio: true });
    const first = muxer.pushVideo(Buffer.from('video-access-unit'), {
      timestampUs: 33_333,
      durationUs: 33_333,
      key: true
    });
    const all = packets(first);
    expect(first.length % 188).toBe(0);
    expect(all.every(p => p[0] === 0x47)).toBe(true);

    const pids = new Set(all.map(pidOf));
    expect(pids.has(0x0000)).toBe(true); // PAT
    expect(pids.has(0x1000)).toBe(true); // PMT
    expect(pids.has(0x0100)).toBe(true); // H.264
    expect(muxer.stats.videoPackets).toBe(1);

    const videoPacket = findFirstPesPacket(all, 0x0100);
    expect(ptsOfPesStart(videoPacket)).toBe(toPts33(33_333));

    const audio = muxer.pushAudio(Buffer.from('aac-frame'), {
      timestampUs: 120_000,
      durationUs: 21_333
    });
    const audioPacket = findFirstPesPacket(packets(audio), 0x0101);
    expect(ptsOfPesStart(audioPacket)).toBe(toPts33(120_000));
    expect(muxer.stats.audioPackets).toBe(1);
  });

  it('keeps a monotonic timeline after a slightly regressed timestamp', () => {
    const muxer = new MpegTsMuxer({ hasAudio: false });
    muxer.pushVideo(Buffer.from('frame-one'), { timestampUs: 100_000, key: true });
    const second = muxer.pushVideo(Buffer.from('frame-two'), { timestampUs: 50_000 });
    const packet = findFirstPesPacket(packets(second), 0x0100);
    const previous = toPts33(100_000);
    expect(ptsOfPesStart(packet)).toBe(previous + 1);
    expect(muxer.stats.videoDiscontinuities).toBe(1);
  });

  it('wraps PTS at 33 bits', () => {
    expect(toPts33(0)).toBe(0);
    expect(toPts33(1_000_000)).toBe(90_000);
    expect(toPts33(-500_000)).toBe(0);
    const wrapPeriodUs = ((2 ** 33) * 1_000_000) / 90_000;
    expect(toPts33(wrapPeriodUs)).toBe(0);
    expect(toPts33(wrapPeriodUs + 1_000_000)).toBe(90_000);
  });
});

describe('WebCodecsInput', () => {
  function makeInput(hasAudio = true) {
    const written: Buffer[] = [];
    const transport = {
      write: vi.fn(async (bytes: Buffer) => {
        written.push(Buffer.from(bytes));
        return { accepted: true };
      }),
      flush: vi.fn(async () => undefined),
      getStats: vi.fn(() => ({ bytesWritten: written.reduce((n, b) => n + b.length, 0) }))
    };
    const input = new WebCodecsInput({ hasAudio, fps: 30, transport });
    return { input, transport, written };
  }

  it('forwards timestamped video/audio through the MPEG-TS transport', async () => {
    const { input, transport, written } = makeInput();
    await input.writeVideo(Buffer.from('fake-video'), {
      key: true,
      timing: { timestampUs: 33_333, durationUs: 33_333 }
    });
    await input.writeAudio(Buffer.from('fake-audio'), {
      timing: { timestampUs: 40_000, durationUs: 21_333 }
    });
    expect(transport.write).toHaveBeenCalledTimes(2);
    expect(written.every(b => b.length % 188 === 0)).toBe(true);
    expect(input.getStats()).toMatchObject({
      videoChunks: 1,
      audioChunks: 1,
      legacyVideoChunks: 0,
      legacyAudioChunks: 0
    });
    expect(input.getStats().muxer.videoPackets).toBe(1);
    expect(input.getStats().muxer.audioPackets).toBe(1);
  });

  it('supports the legacy send path by synthesising frame/sample timestamps', async () => {
    const { input, written } = makeInput();
    await input.writeVideo(Buffer.from('legacy-video'), { key: false });
    await input.writeVideo(Buffer.from('legacy-video-2'), { key: false });
    await input.writeAudio(Buffer.from('legacy-audio'));
    expect(input.getStats().legacyVideoChunks).toBe(2);
    expect(input.getStats().legacyAudioChunks).toBe(1);
    expect(written.length).toBe(3);
  });
});

describe('webcodecsFfmpegArgs', () => {
  it('uses timestamped MPEG-TS input, copies video and resamples audio', () => {
    const args: string[] = webcodecsFfmpegArgs({
      hasAudio: true,
      audioDelayMs: 750,
      rtmpUrl: 'rtmp://example.invalid/live/key'
    });
    expect(args.slice(0, 4)).toEqual(['-f', 'mpegts', '-i', 'pipe:0']);
    expect(args).not.toContain('-use_wallclock_as_timestamps');
    expect(args).not.toContain('libx264');
    expect(args[args.indexOf('-c:v') + 1]).toBe('copy');
    expect(args[args.indexOf('-c:a') + 1]).toBe('aac');
    const filter = args[args.indexOf('-af') + 1];
    expect(filter).toContain('aresample=async=1');
    expect(filter).toContain('adelay=750|750');
    expect(args[args.indexOf('-max_interleave_delta') + 1]).toBe('2750000');
    expect(args).toContain('rtmp://example.invalid/live/key');
  });

  it('adds a silent audio source when the WebCodecs session has no audio track', () => {
    const args: string[] = webcodecsFfmpegArgs({
      hasAudio: false,
      rtmpUrl: 'rtmp://example.invalid/live/key'
    });
    expect(args.join(' ')).toContain('anullsrc=channel_layout=stereo:sample_rate=48000');
    const maps: string[] = [];
    for (let i = 0; i < args.length; i += 1) {
      if (args[i] === '-map') maps.push(args[i + 1]);
    }
    expect(maps).toEqual(['0:v:0', '1:a:0']);
    expect(args).not.toContain('-af');
  });

  it('throws if no output URL or path is supplied', () => {
    expect(() => webcodecsFfmpegArgs({ hasAudio: true })).toThrow(/output URL or path/i);
  });
});
