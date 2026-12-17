import { spawnSync } from 'node:child_process';
import { existsSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { afterAll, beforeAll, describe, expect, it } from 'vitest';
import { MpegTsMuxer } from '../electron/webcodecs-muxer.cjs';
import { webcodecsFfmpegArgs } from '../electron/encoder-config.cjs';
import { MediaClock } from '../src/services/mediaClock';

/**
 * Real FFmpeg integration tests for the timestamped WebCodecs input path.
 *
 * FFmpeg generates H.264/AAC marker media containing a white video frame flash
 * and an audio beep at the same instant (5.0 s).  We mux the encoded access
 * units with MpegTsMuxer and timestamps from MediaClock, process the stream
 * with the same FFmpeg arguments used by Electron (video copy + aresample),
 * decode both streams and measure where the flash/beep actually occur.  This
 * tests the complete timestamp → MPEG-TS → FFmpeg → decoded A/V path instead
 * of only asserting arithmetic on timestamp helpers.
 */

function toolWorks(name: string): boolean {
  const probe = spawnSync(name, ['-version'], { encoding: 'utf8', timeout: 15_000 });
  return probe.status === 0;
}

const hasFfmpeg = toolWorks('ffmpeg') && toolWorks('ffprobe');

function runTool(
  name: string,
  args: string[],
  timeout = 60_000,
  binary = false
): { status: number | null; stdout: Buffer | string; stderr: string } {
  const result = spawnSync(name, args, {
    encoding: binary ? undefined : 'utf8',
    timeout,
    maxBuffer: 64 * 1024 * 1024
  });
  return {
    status: result.status,
    stdout: result.stdout as Buffer | string,
    stderr: String(result.stderr ?? '')
  };
}

function mustRun(name: string, args: string[], timeout = 60_000) {
  const result = runTool(name, args, timeout);
  if (result.status !== 0) {
    throw new Error(`${name} failed (${result.status}): ${String(result.stderr).slice(0, 2000)}`);
  }
  return result;
}

function startCodes(buffer: Buffer): Array<{ offset: number; length: number }> {
  const found: Array<{ offset: number; length: number }> = [];
  for (let i = 0; i + 3 < buffer.length; i += 1) {
    if (buffer[i] !== 0 || buffer[i + 1] !== 0) continue;
    if (buffer[i + 2] === 1) {
      found.push({ offset: i, length: 3 });
      i += 2;
    } else if (buffer[i + 2] === 0 && buffer[i + 3] === 1) {
      found.push({ offset: i, length: 4 });
      i += 3;
    }
  }
  return found;
}

function splitAnnexBAccessUnits(buffer: Buffer): Buffer[] {
  const starts = startCodes(buffer);
  const audOffsets: number[] = [];
  for (const start of starts) {
    const nalHeader = buffer[start.offset + start.length];
    if ((nalHeader & 0x1f) === 9) audOffsets.push(start.offset);
  }
  if (audOffsets.length === 0) throw new Error('H.264 marker stream has no AUD access units.');
  return audOffsets.map((offset, index) =>
    buffer.subarray(offset, index + 1 < audOffsets.length ? audOffsets[index + 1] : buffer.length)
  );
}

function splitAdtsFrames(buffer: Buffer): Buffer[] {
  const frames: Buffer[] = [];
  let offset = 0;
  while (offset + 7 <= buffer.length) {
    if (buffer[offset] !== 0xff || (buffer[offset + 1] & 0xf6) !== 0xf0) {
      throw new Error(`Invalid ADTS sync word at offset ${offset}.`);
    }
    const length =
      ((buffer[offset + 3] & 0x03) << 11) |
      (buffer[offset + 4] << 3) |
      ((buffer[offset + 5] & 0xe0) >> 5);
    if (length < 7 || offset + length > buffer.length) {
      throw new Error(`Invalid ADTS frame length ${length} at offset ${offset}.`);
    }
    frames.push(buffer.subarray(offset, offset + length));
    offset += length;
  }
  return frames;
}

function probe(file: string) {
  const result = mustRun('ffprobe', [
    '-v', 'error',
    '-show_entries', 'stream=codec_type,start_time,duration',
    '-of', 'json',
    file
  ]);
  return JSON.parse(String(result.stdout)) as {
    streams: Array<{ codec_type: string; start_time: string; duration?: string }>;
  };
}

function measureMarkerPair(file: string, frameSize = 160 * 90) {
  const streams = probe(file).streams;
  const videoStream = streams.find(stream => stream.codec_type === 'video');
  const audioStream = streams.find(stream => stream.codec_type === 'audio');
  if (!videoStream || !audioStream) throw new Error('Processed stream is missing audio or video.');

  const videoRaw = runTool(
    'ffmpeg',
    [
      '-hide_banner', '-loglevel', 'error',
      '-i', file, '-map', '0:v:0',
      '-fps_mode', 'passthrough', '-vf', 'format=gray',
      '-f', 'rawvideo', '-'
    ],
    60_000,
    true
  );
  if (videoRaw.status !== 0) throw new Error(`video decode failed: ${videoRaw.stderr}`);
  const video = videoRaw.stdout as Buffer;
  let flashFrame = -1;
  for (let frame = 0; frame * frameSize + frameSize <= video.length; frame += 1) {
    let sum = 0;
    for (let i = 0; i < frameSize; i += 1) sum += video[frame * frameSize + i];
    if (sum / frameSize > 128) {
      flashFrame = frame;
      break;
    }
  }

  const audioRaw = runTool(
    'ffmpeg',
    [
      '-hide_banner', '-loglevel', 'error',
      '-i', file, '-map', '0:a:0',
      '-ar', '48000', '-ac', '1', '-f', 'f32le', '-'
    ],
    60_000,
    true
  );
  if (audioRaw.status !== 0) throw new Error(`audio decode failed: ${audioRaw.stderr}`);
  const audio = audioRaw.stdout as Buffer;
  let beepSample = -1;
  for (let i = 0; i + 4 <= audio.length; i += 4) {
    if (Math.abs(audio.readFloatLE(i)) > 0.1) {
      beepSample = i / 4;
      break;
    }
  }
  if (flashFrame < 0) throw new Error('No white flash was found in the decoded video.');
  if (beepSample < 0) throw new Error('No beep was found in the decoded audio.');

  const videoTime = Number(videoStream.start_time) + flashFrame / 30;
  const audioTime = Number(audioStream.start_time) + beepSample / 48000;
  return {
    videoTime,
    audioTime,
    offsetMs: (audioTime - videoTime) * 1000,
    videoStart: Number(videoStream.start_time),
    audioStart: Number(audioStream.start_time)
  };
}

describe.skipIf(!hasFfmpeg)('real FFmpeg A/V sync through the timestamped WebCodecs input', () => {
  const dir = mkdtempSync(join(tmpdir(), 'live-psalms-webcodecs-sync-'));
  let videoAccessUnits: Buffer[] = [];
  let audioFrames: Buffer[] = [];
  let markerVideo: string;
  let markerAudio: string;

  function writeTimeline(
    name: string,
    audioMode: 'normal' | 'clock-drift' | 'clock-discontinuity'
  ): string {
    const muxer = new MpegTsMuxer({ hasAudio: true });
    const clock = new MediaClock(0);
    const packets: Array<{ kind: 'v' | 'a'; timestampUs: number; data: Buffer; key?: boolean }> = [];

    videoAccessUnits.forEach((data, index) => {
      packets.push({
        kind: 'v',
        timestampUs: Math.round((index * 1_000_000) / 30),
        data,
        key: index % 30 === 0
      });
    });

    const audioDurationUs = (1024 * 1_000_000) / 48_000;
    audioFrames.forEach((data, index) => {
      const wallUs = index * audioDurationUs;
      let audioTimestampUs = wallUs;
      if (audioMode === 'clock-drift') {
        // Device clock runs 1 % fast: samples/timestamps advance faster than
        // the wall clock. MediaClock must map this back to session time.
        audioTimestampUs = wallUs * 1.01;
      } else if (audioMode === 'clock-discontinuity' && index >= 150) {
        // A USB recovery delivers audio ~0.5 s behind the timeline already
        // written. MediaClock must re-anchor rather than regress PTS.
        audioTimestampUs = wallUs - 500_000;
      }
      const mapped = clock.mapAudioTimestampUs(audioTimestampUs, wallUs, audioDurationUs);
      packets.push({ kind: 'a', timestampUs: mapped.timestampUs, data });
    });

    packets.sort((a, b) => a.timestampUs - b.timestampUs || (a.kind === 'v' ? -1 : 1));
    const chunks: Buffer[] = [];
    for (const packet of packets) {
      chunks.push(
        packet.kind === 'v'
          ? muxer.pushVideo(packet.data, {
              timestampUs: packet.timestampUs,
              durationUs: 1_000_000 / 30,
              key: Boolean(packet.key)
            })
          : muxer.pushAudio(packet.data, {
              timestampUs: packet.timestampUs,
              durationUs: audioDurationUs
            })
      );
    }
    const file = join(dir, name);
    writeFileSync(file, Buffer.concat(chunks));
    return file;
  }

  function processWithProductionArgs(input: string, name: string, delayMs = 0): string {
    const output = join(dir, name);
    // webcodecsFfmpegArgs is the exact argument builder Electron uses; the
    // FLV output file path simply replaces the RTMP URL. The RTMP options are
    // accepted by FFmpeg's FLV muxer in file mode as well.
    const args = [
      '-y', '-hide_banner', '-loglevel', 'error',
      ...webcodecsFfmpegArgs({ hasAudio: true, audioDelayMs: delayMs, rtmpUrl: output })
    ];
    // The production input is stdin (pipe:0), so feed the timestamped TS
    // through the same interface Electron uses instead of substituting a
    // different file input argument.
    const result = spawnSync('ffmpeg', args, {
      encoding: 'utf8',
      input: readFileSync(input),
      timeout: 120_000,
      maxBuffer: 64 * 1024 * 1024
    });
    if (result.status !== 0) {
      throw new Error(`ffmpeg failed (${result.status}): ${String(result.stderr).slice(0, 2000)}`);
    }
    if (!existsSync(output)) throw new Error(`FFmpeg did not create ${output}`);
    return output;
  }

  beforeAll(() => {
    markerVideo = join(dir, 'marker.h264');
    markerAudio = join(dir, 'marker.aac');
    mustRun('ffmpeg', [
      '-y', '-hide_banner', '-loglevel', 'error',
      '-f', 'lavfi', '-i',
      "color=c=black:s=160x90:r=30:d=6,drawbox=x=0:y=0:w=160:h=90:color=white:t=fill:enable='between(t,5,5.1)'",
      '-c:v', 'libx264', '-pix_fmt', 'yuv420p', '-preset', 'ultrafast',
      '-bf', '0', '-g', '30', '-x264-params', 'aud=1',
      '-f', 'h264', markerVideo
    ], 120_000);
    mustRun('ffmpeg', [
      '-y', '-hide_banner', '-loglevel', 'error',
      '-f', 'lavfi', '-i',
      'aevalsrc=if(between(t\\,5\\,5.1)\\,0.8*sin(2*PI*1000*t)\\,0):s=48000:d=6',
      '-c:a', 'aac', '-b:a', '128k', '-f', 'adts', markerAudio
    ], 120_000);
    videoAccessUnits = splitAnnexBAccessUnits(readFileSync(markerVideo));
    audioFrames = splitAdtsFrames(readFileSync(markerAudio));
    expect(videoAccessUnits.length).toBeGreaterThanOrEqual(150);
    expect(audioFrames.length).toBeGreaterThan(150);
  }, 180_000);

  afterAll(() => {
    rmSync(dir, { recursive: true, force: true });
  });

  it('keeps the encoded video flash and audio beep aligned within 80 ms', () => {
    const input = writeTimeline('normal.ts', 'normal');
    const output = processWithProductionArgs(input, 'normal.flv');
    const measured = measureMarkerPair(output);
    expect(Math.abs(measured.offsetMs)).toBeLessThan(80);
  }, 60_000);

  it('applies a configured 500 ms audio delay exactly once in FFmpeg', () => {
    const input = writeTimeline('delayed.ts', 'normal');
    const output = processWithProductionArgs(input, 'delayed.flv', 500);
    const measured = measureMarkerPair(output);
    // Beep must now occur about half a second after the video flash.
    expect(measured.offsetMs).toBeGreaterThan(420);
    expect(measured.offsetMs).toBeLessThan(580);
  }, 60_000);

  it('keeps A/V sync when the audio clock runs 1 % fast', () => {
    const input = writeTimeline('clock-drift.ts', 'clock-drift');
    const output = processWithProductionArgs(input, 'clock-drift.flv');
    const measured = measureMarkerPair(output);
    expect(Math.abs(measured.offsetMs)).toBeLessThan(100);
  }, 60_000);

  it('re-anchors after an audio timestamp discontinuity instead of shifting the beep', () => {
    const input = writeTimeline('clock-discontinuity.ts', 'clock-discontinuity');
    const output = processWithProductionArgs(input, 'clock-discontinuity.flv');
    const measured = measureMarkerPair(output);
    expect(Math.abs(measured.offsetMs)).toBeLessThan(100);
  }, 60_000);
});
