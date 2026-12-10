import { afterAll, describe, expect, it } from 'vitest';
import { spawnSync } from 'node:child_process';
import { existsSync, mkdtempSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { audioFilter, muxerArgs } from '../electron/encoder-config.cjs';

/**
 * Behavioural regression test for the "Non-monotonic DTS" flood.
 *
 * A microphone/USB interface that drops and comes back can deliver audio on a
 * timeline behind the one already written to the muxer.  FFmpeg then pins
 * every AAC frame to the previous DTS and prints one warning per frame, while
 * about a second of audio is collapsed onto a single timestamp.
 *
 * These tests run the real encoder only when ffmpeg is installed; otherwise
 * they are skipped so the pure unit suite still runs anywhere.
 */

function ffmpegWorks(): boolean {
  const probe = spawnSync('ffmpeg', ['-version'], { encoding: 'utf8' });
  return probe.status === 0;
}

const hasFfmpeg = ffmpegWorks();

/** A 1.089 s backwards jump at t=3 s, i.e. the device-recovery signature. */
const REGRESSION_FILTER = 'asetpts=PTS-1.089/TB*gte(T\\,3)';

describe.skipIf(!hasFfmpeg)('audio re-timing absorbs a device-recovery DTS regression', () => {
  const dir = mkdtempSync(join(tmpdir(), 'audio-retime-'));
  afterAll(() => rmSync(dir, { recursive: true, force: true }));

  function encode(fileName: string, af: string, delayMs = 0): string {
    const result = spawnSync(
      'ffmpeg',
      [
        '-hide_banner', '-loglevel', 'warning', '-y',
        '-f', 'lavfi', '-i', 'testsrc2=size=320x180:rate=30',
        '-f', 'lavfi', '-i', 'sine=frequency=440:sample_rate=48000',
        '-t', '6',
        '-c:v', 'libx264', '-preset', 'ultrafast',
        '-c:a', 'aac',
        '-af', af,
        // Mirrors the broadcast muxer bound.
        ...muxerArgs(delayMs),
        '-f', 'flv', join(dir, fileName)
      ],
      { encoding: 'utf8', timeout: 60_000 }
    );
    expect(result.status, `ffmpeg failed: ${result.stderr}`).toBe(0);
    expect(existsSync(join(dir, fileName))).toBe(true);
    return `${result.stdout ?? ''}${result.stderr ?? ''}`;
  }

  it('reproduces the clamp without re-timing', () => {
    const output = encode('regression.flv', REGRESSION_FILTER);
    expect(output).toContain('Non-monotonic DTS');
  }, 60_000);

  it('emits a monotonic timeline with the production filter', () => {
    const output = encode('retimed.flv', `${REGRESSION_FILTER},${audioFilter(0)}`);
    expect(output).not.toContain('Non-monotonic DTS');
  }, 60_000);

  it('keeps the A/V delay working alongside the re-timing', () => {
    const output = encode('delayed.flv', `${REGRESSION_FILTER},${audioFilter(750)}`, 750);
    expect(output).not.toContain('Non-monotonic DTS');
    expect(output).not.toContain('poorly interleaved');
  }, 60_000);
});
