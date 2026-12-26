import { describe, expect, it } from 'vitest';
import { readFileSync } from 'node:fs';
import {
  AUDIO_RETIME_FILTER,
  INTERLEAVE_HEADROOM_US,
  MAX_BITRATE_KBPS,
  RESOLUTION_PRESETS,
  VAAPI_RATE_CONTROL_PREFERENCE,
  audioFilter,
  audioFilterArgs,
  muxerArgs,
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

  const valueAfter = (args: string[], flag: string) => args[args.indexOf(flag) + 1];

  it('matches OBS NVENC defaults', () => {
    const args = videoCodecArgs('h264_nvenc', 6000, 30);
    expect(valueAfter(args, '-preset')).toBe('p5');
    expect(valueAfter(args, '-tune')).toBe('hq');
    expect(valueAfter(args, '-multipass')).toBe('qres');
    expect(valueAfter(args, '-rc')).toBe('cbr');
    expect(valueAfter(args, '-profile:v')).toBe('high');
    expect(valueAfter(args, '-bf')).toBe('2');
    expect(valueAfter(args, '-spatial-aq')).toBe('1');
    expect(valueAfter(args, '-aq-strength')).toBe('8');
    // Capability-gated OBS options would return ENOSYS in FFmpeg when absent.
    expect(args).not.toContain('-temporal-aq');
    expect(args).not.toContain('-rc-lookahead');
    expect(args).not.toContain('p4');
    expect(args).not.toContain('ll');
  });

  it('matches OBS QSV defaults', () => {
    const args = videoCodecArgs('h264_qsv', 6000, 30);
    expect(valueAfter(args, '-preset')).toBe('medium');
    expect(valueAfter(args, '-profile:v')).toBe('high');
    expect(valueAfter(args, '-bf')).toBe('3');
    expect(valueAfter(args, '-async_depth')).toBe('4');
    expect(valueAfter(args, '-b:v')).toBe('6000k');
    expect(valueAfter(args, '-maxrate')).toBe('6000k');
    expect(valueAfter(args, '-bufsize')).toBe('6000k');
    expect(valueAfter(args, '-pix_fmt')).toBe('nv12');
    expect(args).not.toContain('veryfast');
  });

  it('matches OBS AMF defaults', () => {
    const args = videoCodecArgs('h264_amf', 6000, 30);
    expect(valueAfter(args, '-quality')).toBe('quality');
    expect(valueAfter(args, '-rc')).toBe('cbr');
    expect(valueAfter(args, '-profile:v')).toBe('high');
    expect(valueAfter(args, '-bf')).toBe('2');
    expect(valueAfter(args, '-b:v')).toBe('6000k');
    expect(args).not.toContain('speed');
  });

  it('prefers OBS VA-API rate-control order and mirrors its CBR/VBR/CQP settings', () => {
    expect(VAAPI_RATE_CONTROL_PREFERENCE).toEqual(['CBR', 'VBR', 'CQP']);

    const cbr = videoCodecArgs('h264_vaapi', 6000, 30);
    expect(valueAfter(cbr, '-profile:v')).toBe('high');
    expect(valueAfter(cbr, '-rc_mode')).toBe('CBR');
    expect(valueAfter(cbr, '-b:v')).toBe('6000k');
    expect(valueAfter(cbr, '-maxrate')).toBe('6000k');
    expect(valueAfter(cbr, '-bufsize')).toBe('6000k');
    expect(valueAfter(cbr, '-rc_init_occupancy')).toBe('6000k');
    expect(valueAfter(cbr, '-bf')).toBe('0');

    const vbr = videoCodecArgs('h264_vaapi', 6000, 30, { vaapiRateControl: 'VBR' });
    expect(valueAfter(vbr, '-rc_mode')).toBe('VBR');
    expect(valueAfter(vbr, '-b:v')).toBe('6000k');
    expect(valueAfter(vbr, '-bufsize')).toBe('6000k');
    expect(valueAfter(vbr, '-rc_init_occupancy')).toBe('6000k');
    expect(valueAfter(vbr, '-bf')).toBe('0');
    expect(vbr).not.toContain('-maxrate');

    const cqp = videoCodecArgs('h264_vaapi', 6000, 30, { vaapiRateControl: 'cqp' });
    expect(valueAfter(cqp, '-rc_mode')).toBe('CQP');
    expect(valueAfter(cqp, '-qp')).toBe('20');
    expect(valueAfter(cqp, '-bf')).toBe('0');
    expect(cqp).not.toContain('-b:v');
    expect(cqp).not.toContain('-maxrate');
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

describe('audioFilter', () => {
  it('always re-times the audio timeline', () => {
    expect(AUDIO_RETIME_FILTER).toBe('aresample=async=1');
    expect(audioFilter(0)).toBe('aresample=async=1');
    expect(audioFilter()).toBe('aresample=async=1');
  });

  it('appends the A/V delay to the same chain', () => {
    expect(audioFilter(1200)).toBe('aresample=async=1,adelay=1200|1200');
  });

  it('clamps delays to the engine range instead of emitting nonsense', () => {
    expect(audioFilter(-250)).toBe('aresample=async=1');
    expect(audioFilter(9000)).toBe('aresample=async=1,adelay=5000|5000');
    expect(audioFilter(Number.NaN)).toBe('aresample=async=1');
  });

  it('produces the -af argument pair', () => {
    expect(audioFilterArgs(0)).toEqual(['-af', 'aresample=async=1']);
    expect(audioFilterArgs(500)).toEqual(['-af', 'aresample=async=1,adelay=500|500']);
  });
});

describe('muxerArgs', () => {
  it('bounds interleaving with a positive delta', () => {
    const args = muxerArgs(0);
    expect(args[0]).toBe('-max_interleave_delta');
    expect(Number(args[1])).toBe(INTERLEAVE_HEADROOM_US);
    // 0 disables ffmpeg's forced flush (ff_interleave_packet_per_dts), which
    // would let a dry audio stream hold video for the whole outage.
    expect(Number(args[1])).toBeGreaterThan(0);
  });

  it('keeps the bound above the configured A/V offset', () => {
    for (const delay of [0, 250, 1200, 5000]) {
      const bound = Number(muxerArgs(delay)[1]);
      // The forced flush must never fire while audio is legitimately delayed,
      // or the muxer rejects the resulting negative video DTS.
      expect(bound).toBeGreaterThan(delay * 1000);
    }
    expect(Number(muxerArgs(5000)[1])).toBeGreaterThan(Number(muxerArgs(0)[1]));
  });

  it('clamps nonsense delays like the filter does', () => {
    expect(muxerArgs(9000)).toEqual(muxerArgs(5000));
    expect(muxerArgs(-10)).toEqual(muxerArgs(0));
  });
});

describe('encoder parity across engines', () => {
  it('keeps the shared audio re-timing filter in the native engine', () => {
    const source = readFileSync(new URL('../native/live_psalms_engine.c', import.meta.url), 'utf8');
    expect(source).toContain(AUDIO_RETIME_FILTER);
    expect(source).toContain('-max_interleave_delta');
  });

  it('keeps the hardware encoder defaults aligned with the native engine', () => {
    const source = readFileSync(new URL('../native/live_psalms_engine.c', import.meta.url), 'utf8')
      .replace(/\s+/g, ' ');
    for (const snippet of [
      'args[a++] = "-preset"; args[a++] = "p5";',
      'args[a++] = "-tune"; args[a++] = "hq";',
      'args[a++] = "-multipass"; args[a++] = "qres";',
      'args[a++] = "-spatial-aq"; args[a++] = "1";',
      'args[a++] = "-aq-strength"; args[a++] = "8";',
      'args[a++] = "-preset"; args[a++] = "medium";',
      'args[a++] = "-async_depth"; args[a++] = "4";',
      'args[a++] = "-bf"; args[a++] = "3";',
      'args[a++] = "-quality"; args[a++] = "quality";',
      'args[a++] = "-bf"; args[a++] = "2";',
      'args[a++] = "-rc_mode"; args[a++] = "CBR";',
      'args[a++] = "-rc_init_occupancy"; args[a++] = br_arg;'
    ]) {
      expect(source).toContain(snippet);
    }
  });

  it('routes the Electron scene encoder through the shared helpers', () => {
    const source = readFileSync(new URL('../electron/main.cjs', import.meta.url), 'utf8');
    expect(source).toContain('audioFilterArgs(delayMs)');
    expect(source).toContain('...muxerArgs(delayMs)');
    expect(source).toContain('detectVaapiRateControl(ffmpegPath)');
    expect(source).toContain('videoCodecArgs(encoderName, bitrate, fps, { vaapiRateControl })');
  });
});
