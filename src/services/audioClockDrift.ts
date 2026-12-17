/**
 * AudioClockDrift — measures whether the audio capture clock runs at the same
 * rate as the system clock the video timestamps use.
 *
 * The WebCodecs path sends timestamp-less AAC to ffmpeg, which builds the audio
 * timeline from the sample count. If the microphone/interface clock is fast or
 * slow (common with USB interfaces and virtual devices), audio and video drift
 * apart over a long service. This tracker compares audio sample time with the
 * wall clock at the moment each packet is encoded, smooths the jitter and
 * exposes the drift so the operator can be warned before it is audible.
 *
 * The streamer uses this measurement to keep audio on the common session
 * clock: timestamps are mapped through the smoothed drift and FFmpeg's
 * `aresample=async=1` filter changes the sample count where necessary.  The
 * original measurement remains available through onStats for diagnostics.
 */

export interface AudioClockDriftStats {
  /** Smoothed drift in milliseconds; negative means audio is behind. */
  driftMs: number;
  /** Largest absolute unsmoothed drift seen since the last reset. */
  peakDriftMs: number;
  samples: number;
}

export class AudioClockDrift {
  private firstAudioUs: number | null = null;
  private firstWallUs = 0;
  private smoothedUs = 0;
  private peakUs = 0;
  private sampleCount = 0;
  private lastAudioUs = 0;
  private lastWallUs = 0;

  constructor(private readonly smoothing = 0.05) {}

  reset() {
    this.firstAudioUs = null;
    this.firstWallUs = 0;
    this.smoothedUs = 0;
    this.peakUs = 0;
    this.sampleCount = 0;
    this.lastAudioUs = 0;
    this.lastWallUs = 0;
  }

  /**
   * Records one AudioData packet. `audioUs` is the packet timestamp in the
   * audio clock; `wallUs` is performance.now() * 1000 when it was encoded.
   * The first sample only establishes the origin.
   */
  sample(audioUs: number, wallUs: number): void {
    if (!Number.isFinite(audioUs) || !Number.isFinite(wallUs)) return;
    this.lastAudioUs = audioUs;
    this.lastWallUs = wallUs;
    if (this.firstAudioUs === null) {
      this.firstAudioUs = audioUs;
      this.firstWallUs = wallUs;
      return;
    }
    const audioElapsed = audioUs - this.firstAudioUs;
    const wallElapsed = wallUs - this.firstWallUs;
    const drift = audioElapsed - wallElapsed;
    const alpha = Math.max(0.001, Math.min(1, this.smoothing));
    if (this.sampleCount === 0) {
      this.smoothedUs = drift;
    } else {
      this.smoothedUs = this.smoothedUs * (1 - alpha) + drift * alpha;
      this.peakUs = Math.max(this.peakUs, Math.abs(drift));
    }
    this.sampleCount += 1;
  }

  get stats(): AudioClockDriftStats {
    return {
      driftMs: Math.round((this.smoothedUs / 1000) * 10) / 10,
      peakDriftMs: Math.round((this.peakUs / 1000) * 10) / 10,
      samples: this.sampleCount
    };
  }

  get isDrifting(): boolean {
    return Math.abs(this.smoothedUs) > 150_000;
  }

  /**
   * Current smoothed audio-minus-wall offset. The session timeline subtracts
   * this from an audio timestamp that has elapsed since its first sample.
   */
  get smoothedDriftUs(): number {
    return this.smoothedUs;
  }

  /**
   * Measured audio clock rate relative to the wall clock (audio elapsed /
   * wall elapsed).  1 means the clocks run together.  Clamped to ±5 % so a
   * stalled reader or a wild discontinuity sample cannot corrupt timestamps.
   */
  get rate(): number {
    if (this.firstAudioUs === null || this.sampleCount === 0) return 1;
    const wallElapsed = this.lastWallUs - this.firstWallUs;
    if (wallElapsed <= 0) return 1;
    const audioElapsed = this.lastAudioUs - this.firstAudioUs;
    return Math.max(0.95, Math.min(1.05, audioElapsed / wallElapsed));
  }
}
