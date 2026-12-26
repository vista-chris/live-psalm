'use strict';

/**
 * encoder-config.cjs — validated stream/recording parameters and the FFmpeg
 * encoder argument tables.
 *
 * Kept separate from main.cjs so it can be unit-tested without starting
 * Electron, and so the same numbers are used everywhere a stream is described
 * (native engine arguments, FFmpeg fallback, UI diagnostics).
 */

/** The resolutions the UI offers, with friendly names. */
const RESOLUTION_PRESETS = Object.freeze({
  '480p': { width: 854, height: 480 },
  '720p': { width: 1280, height: 720 },
  '1080p': { width: 1920, height: 1080 },
  '1440p': { width: 2560, height: 1440 },
  '4k': { width: 3840, height: 2160 }
});

const SUPPORTED_FPS = Object.freeze([24, 25, 30, 50, 60]);

const MIN_BITRATE_KBPS = 400;
const MAX_BITRATE_KBPS = 80000;
const MIN_FPS = 1;
const MAX_FPS = 120;

/** Parses "1920x1080" into even, in-range dimensions. Returns null if invalid. */
function parseResolution(value) {
  if (typeof value !== 'string') return null;
  const match = /^\s*(\d{3,5})\s*[x×]\s*(\d{3,5})\s*$/i.exec(value);
  if (!match) return null;
  const width = Number(match[1]) & ~1;
  const height = Number(match[2]) & ~1;
  if (width < 320 || height < 180 || width > 7680 || height > 4320) return null;
  return { width, height };
}

/**
 * Normalises user/UI settings into the values we actually pass to an encoder.
 * Returns { ok: true, settings } or { ok: false, error } with a message that
 * can be shown to the operator — never silently substitutes a different
 * resolution or frame rate.
 */
function normalizeStreamSettings({ resolution, fps, bitrate } = {}) {
  const parsed = parseResolution(resolution);
  if (!parsed) {
    return {
      ok: false,
      error: `Invalid output resolution "${resolution}". Use WxH between 320x180 and 7680x4320.`
    };
  }

  const fpsNumber = Math.round(Number(fps));
  if (!Number.isFinite(fpsNumber) || fpsNumber < MIN_FPS || fpsNumber > MAX_FPS) {
    return { ok: false, error: `Invalid frame rate "${fps}". Use ${MIN_FPS}-${MAX_FPS} fps.` };
  }

  const bitrateNumber = Math.round(Number(bitrate));
  if (!Number.isFinite(bitrateNumber) || bitrateNumber < MIN_BITRATE_KBPS || bitrateNumber > MAX_BITRATE_KBPS) {
    return {
      ok: false,
      error: `Invalid bitrate "${bitrate}". Use ${MIN_BITRATE_KBPS}-${MAX_BITRATE_KBPS} kbps.`
    };
  }

  return {
    ok: true,
    settings: {
      width: parsed.width,
      height: parsed.height,
      resolution: `${parsed.width}x${parsed.height}`,
      fps: fpsNumber,
      bitrateKbps: bitrateNumber,
      // Reported by the UI; not an error, but worth surfacing.
      nonStandardFps: !SUPPORTED_FPS.includes(fpsNumber)
    }
  };
}

/** FFmpeg filter that guarantees the requested geometry and frame rate. */
function scaleFilter(width, height, fps) {
  return (
    `scale=${width}:${height}:force_original_aspect_ratio=decrease,` +
    `pad=${width}:${height}:(ow-iw)/2:(oh-ih)/2,setsar=1,fps=${fps}`
  );
}

/**
 * OBS's VA-API rate-control preference (first supported mode wins).  OBS
 * queries the driver for supported modes and picks CBR, then VBR, then CQP.
 */
const VAAPI_RATE_CONTROL_PREFERENCE = Object.freeze(['CBR', 'VBR', 'CQP']);
const VAAPI_CQP = 20;

function normalizeVaapiRateControl(mode) {
  const normalized = String(mode || 'CBR').toUpperCase();
  return VAAPI_RATE_CONTROL_PREFERENCE.includes(normalized) ? normalized : 'CBR';
}

/**
 * VA-API rate-control flags, shared by the runtime capability probe and the
 * actual encode.  Profiles/B-frames/presets mirror OBS's h264_vaapi defaults:
 * high profile, 0 B-frames, CQP quality 20, maxrate pinned to bitrate for CBR,
 * and the HRD buffer pre-filled to its configured size.
 */
function vaapiRateControlArgs(mode, bitrate) {
  const rate = `${bitrate}k`;
  switch (normalizeVaapiRateControl(mode)) {
    case 'VBR':
      return ['-rc_mode', 'VBR', '-b:v', rate, '-bufsize', rate,
        '-rc_init_occupancy', rate, '-bf', '0'];
    case 'CQP':
      return ['-rc_mode', 'CQP', '-qp', String(VAAPI_CQP), '-bf', '0'];
    default:
      return ['-rc_mode', 'CBR', '-b:v', rate, '-maxrate', rate, '-bufsize', rate,
        '-rc_init_occupancy', rate, '-bf', '0'];
  }
}

/**
 * Encoder-specific FFmpeg arguments.  The tables are the same ones the native
 * engine builds in C; keeping them in sync matters because the UI reports the
 * encoder that was actually used.
 *
 * NVENC, QSV and AMF follow OBS's defaults: NVENC p5/hq/qres with spatial AQ
 * (temporal AQ and lookahead are capability-gated in OBS and omitted here
 * because FFmpeg fails hard with ENOSYS when unsupported), QSV TU4/medium with
 * 3 B-frames and the default async depth 4, AMF quality/quality with 2
 * B-frames.  VA-API takes the detected rate-control mode via `options`.
 */
function videoCodecArgs(encoder, bitrate, fps, options = {}) {
  const rate = `${bitrate}k`;
  const gop = String(fps * 2);
  switch (String(encoder || '').toLowerCase()) {
    case 'h264_nvenc':
      return ['-c:v', 'h264_nvenc', '-preset', 'p5', '-tune', 'hq', '-multipass', 'qres',
        '-rc', 'cbr', '-profile:v', 'high', '-bf', '2', '-spatial-aq', '1', '-aq-strength', '8',
        '-b:v', rate, '-maxrate', rate, '-bufsize', rate, '-pix_fmt', 'yuv420p',
        '-g', gop, '-r', String(fps)];
    case 'h264_qsv':
      return ['-c:v', 'h264_qsv', '-preset', 'medium', '-profile:v', 'high', '-bf', '3',
        '-async_depth', '4', '-b:v', rate, '-maxrate', rate, '-bufsize', rate,
        '-pix_fmt', 'nv12', '-g', gop, '-r', String(fps)];
    case 'h264_amf':
      return ['-c:v', 'h264_amf', '-quality', 'quality', '-rc', 'cbr', '-profile:v', 'high',
        '-bf', '2', '-b:v', rate, '-maxrate', rate, '-bufsize', rate, '-pix_fmt', 'yuv420p',
        '-g', gop, '-r', String(fps)];
    case 'h264_vaapi':
      return ['-c:v', 'h264_vaapi', '-profile:v', 'high',
        ...vaapiRateControlArgs(options && options.vaapiRateControl, bitrate),
        '-g', gop, '-r', String(fps)];
    case 'libx264':
    default:
      return ['-c:v', 'libx264', '-preset', 'veryfast', '-threads', '0', '-profile:v', 'high',
        '-b:v', rate, '-minrate', rate, '-maxrate', rate, '-bufsize', rate,
        '-x264-params', 'nal-hrd=cbr:force-cfr=1:filler=1:sliced-threads=0',
        '-pix_fmt', 'yuv420p', '-g', gop, '-r', String(fps)];
  }
}

/**
 * Audio re-timing.
 *
 * When the microphone or USB interface drops, the renderer keeps the encoder
 * alive (AudioInputGraph swaps the source node under a stable destination), so
 * the recovered capture can arrive on a clock that is *behind* the timeline
 * already written to the muxer.  FFmpeg then refuses to move time backwards
 * ("Non-monotonic DTS; previous: …, current: …; changing to …") and pins every
 * AAC frame to the old DTS, collapsing about a second of audio onto a single
 * timestamp and printing one warning per frame.
 *
 * aresample in async mode absorbs the discontinuity (drops samples for an
 * overlap, inserts silence for a gap) so the output timeline stays monotonic
 * and the muxer never sees the regression.
 */
const AUDIO_RETIME_FILTER = 'aresample=async=1';

/**
 * How long the muxer may buffer one stream's packets while waiting for
 * another stream to supply a packet at a comparable timestamp.
 * FFmpeg's forced-flush branch is guarded by `max_interleave_delta > 0`, so 0
 * would *disable* the safety valve and let a stalled audio stream hold video
 * indefinitely.
 *
 * The bound must also stay comfortably above the configured A/V offset: if it
 * fires while the audio is legitimately delayed (audioDelayMs), the muxer
 * forces video out ahead of the audio, then rejects the resulting negative
 * video DTS ("Packets poorly interleaved" / "not in the proper order").
 */
const INTERLEAVE_HEADROOM_US = 2000000;

/** Audio filter chain: always re-time, optionally delayed for A/V alignment. */
function audioFilter(delayMs = 0) {
  const delay = Math.max(0, Math.min(5000, Math.round(Number(delayMs) || 0)));
  const filters = [AUDIO_RETIME_FILTER];
  if (delay > 0) filters.push(`adelay=${delay}|${delay}`);
  return filters.join(',');
}

/** `-af` argument pair for the encoder. */
function audioFilterArgs(delayMs = 0) {
  return ['-af', audioFilter(delayMs)];
}

/** Muxer arguments that bound interleaving without fighting the A/V delay. */
function muxerArgs(delayMs = 0) {
  const delay = Math.max(0, Math.min(5000, Math.round(Number(delayMs) || 0)));
  return ['-max_interleave_delta', String(INTERLEAVE_HEADROOM_US + delay * 1000)];
}

/**
 * FFmpeg arguments for the WebCodecs path.
 *
 * The renderer sends timestamped H.264 and AAC inside one MPEG-TS stream on
 * stdin.  Video is copied exactly as produced by the WebCodecs encoder that the
 * bitrate setting configured (FFmpeg must not silently re-encode it with
 * libx264 and undo adaptive bitrate validation).  Audio is decoded and
 * re-encoded through the same `aresample=async=1` filter used by the other
 * engines so clock drift or timestamp discontinuities are resampled to match
 * the timestamped input; `adelay` applies the one configured A/V offset.
 */
function webcodecsFfmpegArgs({ hasAudio = true, audioDelayMs = 0, rtmpUrl } = {}) {
  if (typeof rtmpUrl !== 'string' || !rtmpUrl) {
    throw new TypeError('WebCodecs FFmpeg arguments require an output URL or path.');
  }
  const delay = Math.max(0, Math.min(5000, Math.round(Number(audioDelayMs) || 0)));
  return [
    '-f', 'mpegts', '-i', 'pipe:0',
    ...(!hasAudio
      ? ['-f', 'lavfi', '-i', 'anullsrc=channel_layout=stereo:sample_rate=48000']
      : []),
    '-map', '0:v:0',
    ...(hasAudio ? ['-map', '0:a:0'] : ['-map', '1:a:0']),
    '-c:v', 'copy',
    ...(hasAudio
      ? ['-c:a', 'aac', '-b:a', '160k', ...audioFilterArgs(delay)]
      : ['-c:a', 'aac', '-b:a', '160k', '-ar', '48000', '-ac', '2']),
    ...muxerArgs(delay),
    '-rtmp_buffer', '3000',
    '-rtmp_live', 'live',
    '-f', 'flv',
    rtmpUrl
  ];
}

module.exports = {
  RESOLUTION_PRESETS,
  SUPPORTED_FPS,
  MIN_BITRATE_KBPS,
  MAX_BITRATE_KBPS,
  AUDIO_RETIME_FILTER,
  INTERLEAVE_HEADROOM_US,
  VAAPI_RATE_CONTROL_PREFERENCE,
  VAAPI_CQP,
  parseResolution,
  normalizeStreamSettings,
  scaleFilter,
  audioFilter,
  audioFilterArgs,
  muxerArgs,
  webcodecsFfmpegArgs,
  vaapiRateControlArgs,
  videoCodecArgs
};
