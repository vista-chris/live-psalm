import { describe, expect, it } from 'vitest';
import {
  MAX_BITRATE_KBPS,
  RESOLUTION_PRESETS,
  parseResolution,
  normalizeStreamSettings,
  scaleFilter,
  videoCodecArgs
} from '../electron/encoder-config.cjs';

describe('parseResolution', () => {
  it('accepts the presets the UI offers', () => {
    expect(parseResolution('854x480')).toEqual({ width: 854, height: 480 });
    expect(parseResolution('1280x720')).toEqual({ width: 1280, height: 720 });
    expect(parseResolution('1920x1080')).toEqual({ width: 1920, height: 1080 });
    expect(parseResolution('2560x1440')).toEqual({ width: 2560, height: 1440 });
    expect(parseResolution('3840x2160')).toEqual({ width: 3840, height: 2160 });
  });

  it('rejects malformed and out-of-range sizes', () => {
    expect(parseResolution('1920')).toBeNull();
    expect(parseResolution('abc x def')).toBeNull();
    expect(parseResolution('100x100')).toBeNull();
    expect(parseResolution('8000x5000')).toBeNull();
    expect(parseResolution(undefined)).toBeNull();
  });

  it('rounds odd dimensions down to even values (H.264 requires them)', () => {
    expect(parseResolution('1281x721')).toEqual({ width: 1280, height: 720 });
  });
});

describe('normalizeStreamSettings', () => {
  it('returns exactly the requested settings', () => {
    const result = normalizeStreamSettings({ resolution: '1920x1080', fps: 60, bitrate: 6000 });
    expect(result.ok).toBe(true);
    expect(result.settings).toMatchObject({
      width: 1920,
      height: 1080,
      resolution: '1920x1080',
      fps: 60,
      bitrateKbps: 6000,
      nonStandardFps: false
    });
  });

  it('flags non-standard frame rates without silently changing them', () => {
    const result = normalizeStreamSettings({ resolution: '1280x720', fps: 48, bitrate: 4000 });
    expect(result.ok).toBe(true);
    expect(result.settings.fps).toBe(48);
    expect(result.settings.nonStandardFps).toBe(true);
  });

  it('reports invalid input with a message the UI can show', () => {
    expect(normalizeStreamSettings({ resolution: 'nope', fps: 30, bitrate: 4000 })).toMatchObject({
      ok: false
    });
    expect(normalizeStreamSettings({ resolution: '1280x720', fps: 0, bitrate: 4000 }).ok).toBe(false);
    expect(normalizeStreamSettings({ resolution: '1280x720', fps: 30, bitrate: 1 }).ok).toBe(false);
    expect(
      normalizeStreamSettings({ resolution: '1280x720', fps: 30, bitrate: MAX_BITRATE_KBPS + 1 }).ok
    ).toBe(false);
  });

  it('never silently substitutes a different resolution', () => {
    const result = normalizeStreamSettings({ resolution: '1440x811', fps: 25, bitrate: 4500 });
    expect(result.ok).toBe(true);
    expect(result.settings.resolution).toBe('1440x810');
    expect(result.settings.resolution).not.toBe('1280x720');
  });
});

describe('scaleFilter', () => {
  it('pads instead of stretching and forces the requested frame rate', () => {
    const filter = scaleFilter(1920, 1080, 30);
    expect(filter).toContain('scale=1920:1080:force_original_aspect_ratio=decrease');
    expect(filter).toContain('pad=1920:1080:(ow-iw)/2:(oh-ih)/2');
    expect(filter).toContain('fps=30');
    expect(filter).toContain('setsar=1');
  });
});

describe('videoCodecArgs', () => {
  it('uses CBR flags for every encoder it knows', () => {
    for (const encoder of ['libx264', 'h264_nvenc', 'h264_qsv', 'h264_amf', 'h264_vaapi']) {
      const args = videoCodecArgs(encoder, 6000, 30);
      expect(args).toContain('-c:v');
      expect(args).toContain(encoder);
      expect(args).toContain('6000k');
      expect(args).toContain('-g');
      expect(args[args.indexOf('-g') + 1]).toBe('60');
      expect(args[args.indexOf('-r') + 1]).toBe('30');
    }
  });

  it('falls back to libx264 for an unknown encoder name', () => {
    const args = videoCodecArgs('something_else', 3000, 25);
    expect(args[args.indexOf('-c:v') + 1]).toBe('libx264');
  });

  it('keeps the x264 CBR parameters the native engine also uses', () => {
    const args = videoCodecArgs('libx264', 4500, 30);
    expect(args).toContain('nal-hrd=cbr:force-cfr=1:filler=1:sliced-threads=0');
    expect(args).toContain('-minrate');
    expect(args).toContain('-maxrate');
  });
});

describe('resolution presets', () => {
  it('are all valid and match their names', () => {
    expect(RESOLUTION_PRESETS['1080p']).toEqual({ width: 1920, height: 1080 });
    for (const preset of Object.values(RESOLUTION_PRESETS)) {
      expect(parseResolution(`${preset.width}x${preset.height}`)).toEqual(preset);
    }
  });
});
