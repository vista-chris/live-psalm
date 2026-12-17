'use strict';

/**
 * Electron-side input for the WebCodecs encoder path.
 *
 * The renderer sends encoded H.264/AAC chunks together with the presentation
 * timestamp and duration produced by WebCodecs.  Each chunk is wrapped in an
 * MPEG-TS PES with that PTS and written to the single FFmpeg stdin sink.  This
 * replaces the old two raw TCP sockets (raw H.264 + raw ADTS), which carried
 * no timestamps and forced FFmpeg to use wall-clock arrival time.
 *
 * The input is deliberately small: it owns the muxer and serialises access to
 * the shared, back-pressured output transport.
 */

const { MpegTsMuxer } = require('./webcodecs-muxer.cjs');

const ADTS_SAMPLE_RATES = Object.freeze([
  96000, 88200, 64000, 48000, 44100, 32000, 24000, 22050,
  16000, 12000, 11025, 8000, 7350
]);

function adtsFrameTiming(buffer) {
  if (buffer.length >= 7 && buffer[0] === 0xff && (buffer[1] & 0xf6) === 0xf0) {
    const sampleRate = ADTS_SAMPLE_RATES[(buffer[2] >> 2) & 0x0f] || 48000;
    const rawBlocks = (buffer[6] & 0x03) + 1;
    return {
      durationUs: Math.round((1024 * rawBlocks * 1_000_000) / sampleRate),
      sampleRate
    };
  }
  return { durationUs: 21333, sampleRate: 48000 };
}

class WebCodecsInput {
  constructor({ hasAudio = true, fps = 30, transport, onInfo = null } = {}) {
    if (!transport || typeof transport.write !== 'function') {
      throw new TypeError('WebCodecsInput requires a back-pressured output transport.');
    }
    this.transport = transport;
    this.hasAudio = Boolean(hasAudio);
    this.fps = Math.max(1, Math.min(120, Math.round(Number(fps)) || 30));
    this.muxer = new MpegTsMuxer({ hasAudio: this.hasAudio });
    this.onInfo = typeof onInfo === 'function' ? onInfo : null;
    this._legacyVideoIndex = 0;
    this._legacyAudioTimestampUs = 0;
    this.closed = false;
    this.stats = {
      videoChunks: 0,
      audioChunks: 0,
      tsBytes: 0,
      legacyVideoChunks: 0,
      legacyAudioChunks: 0
    };
  }

  _assertOpen() {
    if (this.closed) throw new Error('WebCodecs input is closed.');
  }

  _timing(lane, payload, timing) {
    const supplied = timing && typeof timing === 'object' ? timing : null;
    let timestampUs = supplied && Number.isFinite(Number(supplied.timestampUs))
      ? Number(supplied.timestampUs)
      : null;
    let durationUs = supplied && Number.isFinite(Number(supplied.durationUs))
      ? Math.max(0, Number(supplied.durationUs))
      : 0;
    let legacy = false;
    if (lane === 'video') {
      if (timestampUs === null) {
        legacy = true;
        timestampUs = Math.round((this._legacyVideoIndex * 1_000_000) / this.fps);
        durationUs = durationUs || Math.round(1_000_000 / this.fps);
        this._legacyVideoIndex += 1;
      }
    } else if (timestampUs === null) {
      legacy = true;
      const parsed = adtsFrameTiming(payload);
      timestampUs = this._legacyAudioTimestampUs;
      durationUs = durationUs || parsed.durationUs;
      this._legacyAudioTimestampUs += durationUs;
    }
    if (durationUs <= 0) {
      durationUs = lane === 'video' ? Math.round(1_000_000 / this.fps) : 21333;
    }
    return { timestampUs, durationUs, legacy };
  }

  _finish(ts) {
    if (!ts || ts.length === 0) return Promise.resolve({ accepted: true, bytes: 0 });
    this.stats.tsBytes += ts.length;
    return this.transport.write(ts).then((ack) => ({
      ...(ack || {}),
      accepted: ack && ack.accepted === false ? false : true,
      bytes: ts.length
    }));
  }

  async writeVideo(payload, { key = false, timing } = {}) {
    this._assertOpen();
    const { timestampUs, durationUs, legacy } = this._timing('video', payload, timing);
    const ts = this.muxer.pushVideo(payload, { timestampUs, durationUs, key: Boolean(key) });
    this.stats.videoChunks += 1;
    if (legacy) this.stats.legacyVideoChunks += 1;
    return this._finish(ts);
  }

  async writeAudio(payload, { timing } = {}) {
    this._assertOpen();
    if (!this.hasAudio) throw new Error('This WebCodecs stream was started without audio.');
    const { timestampUs, durationUs, legacy } = this._timing('audio', payload, timing);
    const ts = this.muxer.pushAudio(payload, { timestampUs, durationUs });
    this.stats.audioChunks += 1;
    if (legacy) this.stats.legacyAudioChunks += 1;
    return this._finish(ts);
  }

  flush() {
    if (typeof this.transport.flush === 'function') return this.transport.flush();
    return Promise.resolve();
  }

  getStats() {
    const transportStats =
      typeof this.transport.getStats === 'function' ? this.transport.getStats() : null;
    return {
      ...this.stats,
      muxer: { ...this.muxer.stats },
      output: transportStats
    };
  }

  close() {
    this.closed = true;
  }
}

module.exports = {
  WebCodecsInput,
  adtsFrameTiming,
  ADTS_SAMPLE_RATES
};
