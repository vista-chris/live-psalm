/**
 * Common session clock for the WebCodecs video and audio encoders.
 *
 * Video timestamps are on a rational CFR grid anchored at the renderer's
 * performance.now() clock. AudioData timestamps come from the audio track's
 * own clock and may start at an arbitrary epoch, run at a slightly different
 * rate, or jump after a device recovery. MediaClock maps both into one
 * session-relative microsecond timeline:
 *
 *   - video: encoder timestamp minus the session origin (the encoder timestamp
 *     itself is never replaced by packet-arrival time);
 *   - audio: its own timestamps are preserved, mapped through an anchor and
 *     the smoothed AudioClockDrift offset. A discontinuity starts a new audio
 *     segment anchored to the current session time, which keeps the rest of
 *     the audio aligned with video after a gap or backwards jump.
 *
 * The result is a non-negative, monotonically increasing presentation time
 * for each stream. FFmpeg receives these values in the MPEG-TS input and uses
 * them for muxing; `aresample=async=1` performs the sample-count adjustment
 * when the audio clock and its timestamps disagree.
 */

import { AudioClockDrift } from './audioClockDrift';

export interface MappedAudioTimestamp {
  /** Presentation timestamp on the shared session timeline, in microseconds. */
  timestampUs: number;
  /** Duration of this input audio chunk, in microseconds. */
  durationUs: number;
  /** True when a gap or backwards jump started a new audio segment. */
  discontinuity: boolean;
  /** Smoothed audio-minus-wall drift in milliseconds (diagnostic). */
  driftMs: number;
  /** Measured audio clock rate relative to the session clock (1 = locked). */
  rate: number;
}

export class MediaClock {
  readonly originUs: number;
  private readonly drift = new AudioClockDrift(0.05);
  private audioAnchorTimestampUs: number | null = null;
  private audioAnchorSessionUs: number | null = null;
  private lastAudioTimestampUs: number | null = null;
  private lastAudioDurationUs = 0;
  private lastMappedAudioUs: number | null = null;
  private lastVideoTimestampUs: number | null = null;
  private avSyncPeakOffsetUs = 0;
  private audioDiscontinuities = 0;
  private audioChunks = 0;

  constructor(originUs: number = Math.round(performance.now() * 1000)) {
    this.originUs = Math.round(originUs);
  }

  reset(): void {
    this.drift.reset();
    this.audioAnchorTimestampUs = null;
    this.audioAnchorSessionUs = null;
    this.lastAudioTimestampUs = null;
    this.lastAudioDurationUs = 0;
    this.lastMappedAudioUs = null;
    this.lastVideoTimestampUs = null;
    this.avSyncPeakOffsetUs = 0;
    this.audioDiscontinuities = 0;
    this.audioChunks = 0;
  }

  /** Convert an absolute performance.now() microsecond reading into session time. */
  wallToSessionUs(wallUs: number): number {
    return Math.round(wallUs - this.originUs);
  }

  /**
   * VideoEncoder passes through the timestamp that was supplied on its input
   * VideoFrame. Subtract only the shared origin; do not re-derive it from
   * arrival or from the frame rate a second time.
   */
  mapVideoTimestampUs(encoderTimestampUs: number): number {
    if (!Number.isFinite(encoderTimestampUs)) return 0;
    const mapped = Math.max(0, Math.round(encoderTimestampUs - this.originUs));
    this.lastVideoTimestampUs = mapped;
    this.updateAvSync();
    return mapped;
  }

  /**
   * Record an AudioData chunk before encoding and return its session PTS.
   *
   * `audioTimestampUs` is the original AudioData.timestamp and `wallUs` is
   * performance.now()*1000 when the chunk was observed. `durationUs` is the
   * chunk duration (normally numberOfFrames / sampleRate). Only finite values
   * participate.
   */
  mapAudioTimestampUs(
    audioTimestampUs: number,
    wallUs: number,
    durationUs = 0
  ): MappedAudioTimestamp {
    const safeDuration = Number.isFinite(durationUs) ? Math.max(0, durationUs) : 0;
    const wall = Number.isFinite(wallUs) ? wallUs : Math.round(performance.now() * 1000);
    if (!Number.isFinite(audioTimestampUs) || !Number.isFinite(wallUs)) {
      return {
        timestampUs: this.lastMappedAudioUs ?? 0,
        durationUs: safeDuration,
        discontinuity: false,
        driftMs: this.drift.stats.driftMs,
        rate: this.drift.rate
      };
    }

    let discontinuity = false;
    if (this.lastAudioTimestampUs !== null) {
      const expected = this.lastAudioTimestampUs + this.lastAudioDurationUs;
      const tolerance = Math.max(50_000, safeDuration * 3);
      discontinuity =
        audioTimestampUs < expected - tolerance ||
        (audioTimestampUs > expected + tolerance);
    }

    if (discontinuity || this.audioAnchorTimestampUs === null) {
      if (discontinuity) this.audioDiscontinuities += 1;
      this.drift.reset();
      this.audioAnchorTimestampUs = audioTimestampUs;
      this.audioAnchorSessionUs = this.wallToSessionUs(wall);
    }

    this.drift.sample(audioTimestampUs, wall);
    const audioElapsed = Math.max(0, audioTimestampUs - (this.audioAnchorTimestampUs ?? audioTimestampUs));
    let mapped =
      (this.audioAnchorSessionUs ?? this.wallToSessionUs(wall)) +
      audioElapsed -
      this.drift.smoothedDriftUs;

    if (this.lastMappedAudioUs !== null) {
      // Encoder input timestamps must be strictly increasing. Smoothing can
      // momentarily pull a timestamp back by a microsecond; hold the timeline
      // instead of asking AudioEncoder to encode a backwards timestamp.
      mapped = Math.max(mapped, this.lastMappedAudioUs + 1);
    }
    mapped = Math.max(0, Math.round(mapped));

    this.lastMappedAudioUs = mapped;
    this.lastAudioTimestampUs = audioTimestampUs;
    this.lastAudioDurationUs = safeDuration;
    this.audioChunks += 1;
    this.updateAvSync();

    return {
      timestampUs: mapped,
      durationUs: safeDuration,
      discontinuity,
      driftMs: this.drift.stats.driftMs,
      rate: this.drift.rate
    };
  }

  private updateAvSync(): void {
    if (this.lastVideoTimestampUs === null || this.lastMappedAudioUs === null) return;
    const offset = this.lastMappedAudioUs - this.lastVideoTimestampUs;
    this.avSyncPeakOffsetUs = Math.max(this.avSyncPeakOffsetUs, Math.abs(offset));
  }

  /** Diagnostics for the WebCodecs stats object and logs. */
  getStats(): {
    audioDriftMs: number;
    audioPeakDriftMs: number;
    audioRate: number;
    audioDiscontinuities: number;
    audioChunks: number;
    avSyncOffsetMs: number;
    avSyncPeakOffsetMs: number;
  } {
    const avSyncOffsetUs =
      this.lastVideoTimestampUs === null || this.lastMappedAudioUs === null
        ? 0
        : this.lastMappedAudioUs - this.lastVideoTimestampUs;
    return {
      audioDriftMs: this.drift.stats.driftMs,
      audioPeakDriftMs: this.drift.stats.peakDriftMs,
      audioRate: this.drift.rate,
      audioDiscontinuities: this.audioDiscontinuities,
      audioChunks: this.audioChunks,
      avSyncOffsetMs: avSyncOffsetUs / 1000,
      avSyncPeakOffsetMs: this.avSyncPeakOffsetUs / 1000
    };
  }
}
