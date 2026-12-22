import { frameIntervalUs, frameTimestampUs, keyframeDue, shouldDropForBackpressure } from './framePacing';
import { MediaClock } from './mediaClock';
import type { MediaPacketTiming } from './mediaTransportSender';

/**
 * WebCodecs streaming engine.
 *
 * Encodes H.264 and AAC in the renderer so the bitrate, keyframe interval and
 * frame pacing are ours to control — the things MediaRecorder hides.
 *
 * Lifecycle rules (these were the source of the old stream's instability):
 *
 *  - One session at a time.  `start()` always tears down a previous session
 *    first, so a stale timer or encoder can never write into a restarted one.
 *  - The encoder queue is bounded.  When the hardware encoder falls behind we
 *    drop the frame instead of queueing unbounded `VideoFrame`s (each 1080p
 *    frame is ~3 MB of GPU/CPU memory, so the old code could grow without
 *    limit and stutter the whole app).
 *  - Every frame is drawn through a fixed-size scratch canvas.  A scene canvas
 *    that resizes mid-stream would otherwise produce frames whose dimensions
 *    differ from the encoder configuration, which makes the encoder error out.
 *  - Timestamps advance on a fixed rational grid (frame index × 1/fps) from a
 *    single monotonic origin, so the output is true CFR with exact durations,
 *    even when a timer tick is late.
 *  - `stop()` settles asynchronously but is idempotent; callers can await it.
 */

export interface WebCodecsStats {
  fps: number;
  framesEncoded: number;
  framesDropped: number;
  queueSize: number;
  audioQueueSize: number;
  audioDropped: number;
  /** Smoothed audio-clock drift in milliseconds (negative = audio behind). */
  audioDriftMs: number;
  /** Largest absolute drift seen since the stream started. */
  audioPeakDriftMs: number;
  /** Measured audio-clock rate relative to the session clock (1 = locked). */
  audioRate: number;
  /** Timestamp discontinuities that started a new audio segment. */
  audioDiscontinuities: number;
  /** Latest audio PTS minus latest video PTS on the common session clock. */
  avSyncOffsetMs: number;
  avSyncPeakOffsetMs: number;
  /** Video/audio encoder recoveries in the current session. */
  videoRecoveries: number;
  audioRecoveries: number;
  /** Encoder settings actually used for the current session. */
  videoCodec: string | null;
  audioCodec: string | null;
  /** MediaRecorder reports its negotiated MIME type; WebCodecs has none. */
  mimeType: string | null;
}

export type WebCodecsEncoderStage = 'video' | 'audio' | 'pipeline';

export interface WebCodecsEncoderError {
  message: string;
  stage: WebCodecsEncoderStage;
  /** True when the encoder can be recreated without ending the broadcast. */
  recoverable: boolean;
  /** True when media production cannot continue and the session must stop/reconnect. */
  fatal: boolean;
}

export interface WebCodecsOptions {
  canvas: HTMLCanvasElement;
  targetWidth: number;
  targetHeight: number;
  fps: number;
  bitrateKbps: number;
  audioTrack: MediaStreamTrack | null;
  sendVideo: (bytes: Uint8Array, key: boolean, timing: MediaPacketTiming) => void;
  sendAudio: (bytes: Uint8Array, timing: MediaPacketTiming) => void;
  /** Structured encoder errors; BroadcastManager owns recovery / reconnection. */
  onError: (error: WebCodecsEncoderError) => void;
  onInfo: (message: string) => void;
  /** Optional live counters for the broadcast dock / diagnostics. */
  onStats?: (stats: WebCodecsStats) => void;
  /** Optional native-program frame source; stop releasing its stream on teardown. */
  nativeFrameFeed?: { stop: () => void };
}

/** Frames allowed to sit in the video encoder before we start dropping. */
/** Audio packets allowed to queue before we drop input. */
const MAX_AUDIO_QUEUE = 50;
const STATS_INTERVAL_MS = 1000;
const FLUSH_TIMEOUT_MS = 750;


const CODEC_CANDIDATES = [
  'avc1.640034', // High 5.2 — 4K
  'avc1.640033', // High 5.1 — 1440p/4K
  'avc1.64002a', // High 4.2
  'avc1.640028' // High 4.0 — 1080p
];

type StreamerState = 'idle' | 'starting' | 'running' | 'stopping';

/**
 * Return an AudioData with the same PCM samples and format but a timestamp on
 * the common WebCodecs session clock.  WebCodecs has no in-place timestamp
 * setter, so the planes are copied; the original AudioData remains owned by
 * the caller and can be closed immediately after this returns.
 */
function copyAudioDataWithTimestamp(value: AudioData, timestampUs: number): AudioData {
  const format = value.format;
  if (!format) throw new Error('AudioData has no sample format.');
  const numberOfChannels = value.numberOfChannels;
  const planar = String(format).endsWith('-planar');
  let data: ArrayBuffer;
  if (planar) {
    const planes: ArrayBuffer[] = [];
    let totalBytes = 0;
    for (let channel = 0; channel < numberOfChannels; channel += 1) {
      const bytes = value.allocationSize({ planeIndex: channel });
      const plane = new ArrayBuffer(bytes);
      value.copyTo(plane, { planeIndex: channel });
      planes.push(plane);
      totalBytes += bytes;
    }
    const merged = new Uint8Array(totalBytes);
    let offset = 0;
    for (const plane of planes) {
      merged.set(new Uint8Array(plane), offset);
      offset += plane.byteLength;
    }
    data = merged.buffer;
  } else {
    const bytes = value.allocationSize({ planeIndex: 0 });
    data = new ArrayBuffer(bytes);
    value.copyTo(data, { planeIndex: 0 });
  }
  return new AudioData({
    format,
    sampleRate: value.sampleRate,
    numberOfFrames: value.numberOfFrames,
    numberOfChannels,
    timestamp: Math.max(0, Math.round(timestampUs)),
    data
  });
}

export class WebCodecsStreamer {
  private state: StreamerState = 'idle';
  private session = 0;
  private options: WebCodecsOptions | null = null;
  private nativeFrameFeed: { stop: () => void } | null = null;
  private canvas: HTMLCanvasElement | null = null;
  private scratch: HTMLCanvasElement | null = null;
  private scratchContext: CanvasRenderingContext2D | null = null;
  private targetWidth = 0;
  private targetHeight = 0;
  private videoEncoder: VideoEncoder | null = null;
  private audioEncoder: AudioEncoder | null = null;
  private timer: number | null = null;
  private reader: ReadableStreamDefaultReader<AudioData> | null = null;
  private bitrateKbps = 4000;
  private fps = 30;
  private frameIntervalUs = 33333;
  private startTimeUs = 0;
  private frameIndex = 0;
  private framesEncoded = 0;
  private framesDropped = 0;
  private audioDropped = 0;
  private keyframeRequested = true;
  private lastStatsAt = 0;
  private convergenceTimer: number | null = null;
  private stopping: Promise<void> | null = null;
  private lastDriftWarningAt = 0;
  private mediaClock = new MediaClock(0);
  private sessionOriginUs = 0;
  private videoConfig: VideoEncoderConfig | null = null;
  private audioConfig: AudioEncoderConfig | null = null;
  private videoRecoveries = 0;
  private audioRecoveries = 0;
  private videoRecoveryAttempts = 0;
  private videoRecoveryWindowAt = 0;
  private videoRecoveryTimer: number | null = null;
  private audioRecoveryAttempts = 0;
  private audioRecoveryWindowAt = 0;
  private audioRecoveryTimer: number | null = null;

  static async isSupported(width = 1280, height = 720): Promise<boolean> {
    if (typeof VideoEncoder === 'undefined') return false;
    for (const codec of CODEC_CANDIDATES) {
      try {
        const support = await VideoEncoder.isConfigSupported({
          codec,
          width,
          height,
          bitrate: 2_000_000,
          framerate: 30
        });
        if (support.supported) return true;
      } catch {
        /* try the next level */
      }
    }
    return false;
  }

  getStats(): WebCodecsStats {
    const clock = this.mediaClock.getStats();
    return {
      fps: this.fps,
      framesEncoded: this.framesEncoded,
      framesDropped: this.framesDropped,
      queueSize: this.videoEncoder?.encodeQueueSize ?? 0,
      audioQueueSize: this.audioEncoder?.encodeQueueSize ?? 0,
      audioDropped: this.audioDropped,
      audioDriftMs: clock.audioDriftMs,
      audioPeakDriftMs: clock.audioPeakDriftMs,
      audioRate: clock.audioRate,
      audioDiscontinuities: clock.audioDiscontinuities,
      avSyncOffsetMs: clock.avSyncOffsetMs,
      avSyncPeakOffsetMs: clock.avSyncPeakOffsetMs,
      videoRecoveries: this.videoRecoveries,
      audioRecoveries: this.audioRecoveries,
      videoCodec: this.videoConfig?.codec ?? null,
      audioCodec: this.audioConfig?.codec ?? null,
      mimeType: null
    };
  }

  async start(options: WebCodecsOptions): Promise<void> {
    await this.stop();

    const session = ++this.session;
    this.state = 'starting';
    this.options = options;
    this.nativeFrameFeed = options.nativeFrameFeed || null;
    this.canvas = options.canvas;
    this.fps = Math.max(1, Math.min(120, Math.round(options.fps) || 30));
    this.frameIntervalUs = frameIntervalUs(this.fps);
    this.bitrateKbps = Math.max(400, Math.round(options.bitrateKbps) || 4000);
    this.frameIndex = 0;
    this.framesEncoded = 0;
    this.framesDropped = 0;
    this.audioDropped = 0;
    this.keyframeRequested = true;
    this.lastStatsAt = performance.now();
    this.lastDriftWarningAt = 0;
    this.videoRecoveries = 0;
    this.audioRecoveries = 0;
    this.videoRecoveryAttempts = 0;
    this.audioRecoveryAttempts = 0;
    this.videoRecoveryWindowAt = 0;
    this.audioRecoveryWindowAt = 0;
    this.videoConfig = null;
    this.audioConfig = null;

    if (!options.targetWidth || !options.targetHeight) {
      throw new Error('Choose an output resolution before starting the stream.');
    }
    this.targetWidth = Math.round(options.targetWidth);
    this.targetHeight = Math.round(options.targetHeight);

    // Always render through a scratch canvas at the configured size.  Besides
    // making mid-stream canvas resizes harmless, it also guarantees the
    // encoder never sees a frame of unexpected dimensions.
    this.scratch = document.createElement('canvas');
    this.scratch.width = this.targetWidth;
    this.scratch.height = this.targetHeight;
    this.scratchContext = this.scratch.getContext('2d', { alpha: false });
    if (!this.scratchContext) {
      this.state = 'idle';
      throw new Error('Could not create the streaming canvas (2D context unavailable).');
    }

    const config = await this.resolveVideoConfig();
    if (session !== this.session) return; // superseded while awaiting

    // The common clock origin is anchored here, before the first video frame
    // or AudioData can be encoded.  Video keeps its encoder timestamps (offset
    // only by this origin); audio is mapped through the same origin in
    // MediaClock, never through packet arrival time.
    this.sessionOriginUs = Math.round(performance.now() * 1000);
    this.mediaClock = new MediaClock(this.sessionOriginUs);
    this.startTimeUs = this.sessionOriginUs + this.frameIntervalUs;
    this.videoConfig = config;
    this.videoEncoder = this.createVideoEncoder(session, config);
    this.options.onInfo(
      `Encoding H.264 ${config.width}x${config.height} at ${this.fps} fps, ${this.bitrateKbps} kbps`
    );

    this.state = 'running';
    this.scheduleNextFrame(session);
    // Audio must never delay video: a silent or missing input used to hold
    // start() open forever while the first AudioData was awaited.
    void this.startAudio(options.audioTrack, session);
  }

  private async resolveVideoConfig(): Promise<VideoEncoderConfig> {
    const base: VideoEncoderConfig = {
      codec: CODEC_CANDIDATES[CODEC_CANDIDATES.length - 1],
      width: this.targetWidth,
      height: this.targetHeight,
      bitrate: this.bitrateKbps * 1000,
      framerate: this.fps,
      latencyMode: 'realtime',
      hardwareAcceleration: 'prefer-hardware',
      ...({ avc: { format: 'annexb' }, bitrateMode: 'constant' } as Record<string, unknown>)
    } as VideoEncoderConfig;

    for (const codec of CODEC_CANDIDATES) {
      for (const acceleration of ['prefer-hardware', 'no-preference'] as const) {
        const candidate = { ...base, codec, hardwareAcceleration: acceleration } as VideoEncoderConfig;
        try {
          const support = await VideoEncoder.isConfigSupported(candidate);
          if (support.supported) return candidate;
        } catch {
          /* configuration rejected; try the next candidate */
        }
      }
    }
    throw new Error(
      `This machine cannot encode H.264 at ${this.targetWidth}x${this.targetHeight}. ` +
        'Lower the output resolution or update the graphics driver.'
    );
  }

  private emitEncoderError(error: WebCodecsEncoderError): void {
    try {
      this.options?.onError(error);
    } catch {
      /* the manager must not break encoder shutdown */
    }
  }

  private failFatal(stage: WebCodecsEncoderStage, message: string): void {
    this.emitEncoderError({ message, stage, recoverable: false, fatal: true });
    void this.stop();
  }

  private createVideoEncoder(session: number, config: VideoEncoderConfig): VideoEncoder {
    let encoder!: VideoEncoder;
    encoder = new VideoEncoder({
      output: (chunk) => {
        if (session !== this.session) return;
        const bytes = new Uint8Array(chunk.byteLength);
        chunk.copyTo(bytes);
        const durationUs = Number.isFinite(chunk.duration)
          ? Math.max(1, Math.round(chunk.duration as number))
          : this.frameIntervalUs;
        this.options?.sendVideo(bytes, chunk.type === 'key', {
          timestampUs: this.mediaClock.mapVideoTimestampUs(chunk.timestamp),
          durationUs
        });
      },
      error: (error) => this.handleVideoEncoderError(session, encoder, error)
    });
    encoder.configure(config);
    return encoder;
  }

  private handleVideoEncoderError(
    session: number,
    encoder: VideoEncoder,
    error: unknown
  ): void {
    if (session !== this.session) return;
    if (this.videoEncoder !== encoder) return;
    this.videoEncoder = null;
    try {
      encoder.close();
    } catch {
      /* the encoder may already be closed after its error callback */
    }
    if (this.state !== 'running') return;
    const message = error instanceof Error ? error.message : String(error);
    this.beginVideoRecovery(session, `Video encoder stopped: ${message}`);
  }

  private beginVideoRecovery(session: number, message: string): void {
    if (session !== this.session || this.state !== 'running') return;
    this.emitEncoderError({ message, stage: 'video', recoverable: true, fatal: false });
    const now = performance.now();
    if (now - this.videoRecoveryWindowAt > 30_000) {
      this.videoRecoveryWindowAt = now;
      this.videoRecoveryAttempts = 0;
    }
    if (this.videoRecoveryAttempts >= 3) {
      this.failFatal('video', `${message} Recovery attempts were exhausted.`);
      return;
    }
    this.videoRecoveryAttempts += 1;
    const delayMs = 200 * this.videoRecoveryAttempts;
    if (this.videoRecoveryTimer !== null) window.clearTimeout(this.videoRecoveryTimer);
    this.videoRecoveryTimer = window.setTimeout(() => {
      this.videoRecoveryTimer = null;
      if (session !== this.session || this.state !== 'running') return;
      void this.recoverVideoEncoder(session);
    }, delayMs);
  }

  private async recoverVideoEncoder(session: number): Promise<void> {
    const config = this.videoConfig;
    if (!config) {
      this.beginVideoRecovery(session, 'Video encoder recovery failed: no resolved configuration.');
      return;
    }
    try {
      const support = await VideoEncoder.isConfigSupported(config);
      if (!support.supported) {
        throw new Error(`The selected video encoder (${config.codec}) is no longer supported.`);
      }
      if (session !== this.session || this.state !== 'running') return;
      this.videoEncoder = this.createVideoEncoder(session, config);
      this.keyframeRequested = true;
      // Skip the slots missed while the encoder was unavailable. Replaying
      // stale frame timestamps would put video behind the audio/session clock.
      const nowUs = Math.round(performance.now() * 1000);
      const nextIndex = Math.max(
        0,
        Math.floor((nowUs - this.startTimeUs) / this.frameIntervalUs) + 1
      );
      if (nextIndex > this.frameIndex) {
        this.framesDropped += nextIndex - this.frameIndex;
        this.frameIndex = nextIndex;
      }
      this.videoRecoveries += 1;
      this.options?.onInfo('Video encoder recovered; requesting a keyframe.');
    } catch (error) {
      const message = error instanceof Error ? error.message : String(error);
      this.beginVideoRecovery(session, `Video encoder recovery failed: ${message}`);
    }
  }

  private scheduleNextFrame(session: number) {
    if (this.state !== 'running' || session !== this.session) return;
    this.timer = window.requestAnimationFrame(() => {
      this.timer = null;
      if (session !== this.session) return;
      if (this.state !== 'running') return;
      const nowUs = Math.round(performance.now() * 1000);
      let nextDueUs = this.startTimeUs + this.frameIndex * this.frameIntervalUs;
      // SceneCanvas paints in a rAF too (registered earlier, so it runs first
      // in the frame). Sampling on rAF keeps the encoder's grid in the same
      // vsync phase as the compositor instead of drifting independently.
      const leadUs = Math.min(4_000, Math.floor(this.frameIntervalUs / 4));
      if (nowUs + leadUs < nextDueUs) {
        this.scheduleNextFrame(session);
        return;
      }
      // If the main thread was blocked for more than one frame, skip the stale
      // slots rather than accumulating latency behind the audio clock.
      if (nowUs >= nextDueUs + this.frameIntervalUs) {
        const skipped = Math.floor((nowUs - nextDueUs) / this.frameIntervalUs);
        this.framesDropped += skipped;
        this.frameIndex += skipped;
        this.keyframeRequested = true;
        nextDueUs = this.startTimeUs + this.frameIndex * this.frameIntervalUs;
      }
      this.encodeFrame(session);
      this.scheduleNextFrame(session);
      this.reportStats();
    });
  }

  private encodeFrame(session: number) {
    const encoder = this.videoEncoder;
    const canvas = this.canvas;
    const context = this.scratchContext;
    if (this.state !== 'running' || !encoder || !canvas || !context) return;

    const nowUs = Math.round(performance.now() * 1000);
    const timestamp = frameTimestampUs(this.startTimeUs, this.frameIndex, this.frameIntervalUs);
    const needKeyframe = keyframeDue(this.frameIndex, this.fps, this.keyframeRequested);

    // Protect latency: if the encoder is behind, drop this frame.  A dropped
    // frame still advances the timestamp grid, so the output stays CFR.
    if (shouldDropForBackpressure(encoder.encodeQueueSize)) {
      this.framesDropped += 1;
      this.frameIndex += 1;
      // The encoder never saw this frame. Mark the discontinuity so the next
      // frame that does reach it is an IDR and the receiver can recover the
      // reference chain; recovery due to a reset also comes through here.
      this.keyframeRequested = true;
      if (!needKeyframe && this.options && nowUs - this.lastStatsAt > STATS_INTERVAL_MS * 5) {
        this.options.onInfo('Encoder is behind; dropping frames to protect latency.');
      }
      return;
    }

    try {
      context.drawImage(canvas, 0, 0, this.targetWidth, this.targetHeight);
      const frame = new VideoFrame(this.scratch!, {
        timestamp,
        duration: this.frameIntervalUs
      });
      try {
        encoder.encode(frame, { keyFrame: needKeyframe });
        this.framesEncoded += 1;
        if (needKeyframe) {
          this.keyframeRequested = false;
        }
      } finally {
        // VideoFrame holds a GPU/system buffer; never leave one open.
        frame.close();
      }
      this.frameIndex += 1;
    } catch (error) {
      this.framesDropped += 1;
      this.frameIndex += 1;
      this.keyframeRequested = true;
      this.emitEncoderError({
        message: `Could not capture a frame from the scene canvas: ${
          error instanceof Error ? error.message : 'unknown error'
        }`,
        stage: 'video',
        recoverable: true,
        fatal: false
      });
    }
  }

  private reportStats() {
    const now = performance.now();
    if (now - this.lastStatsAt < STATS_INTERVAL_MS) return;
    this.lastStatsAt = now;
    this.options?.onStats?.(this.getStats());
  }

  private async startAudio(track: MediaStreamTrack | null, session: number) {
    if (!track || typeof AudioEncoder === 'undefined') return;
    try {
      const Processor = (
        window as unknown as {
          MediaStreamTrackProcessor?: new (init: { track: MediaStreamTrack }) => {
            readable: ReadableStream<AudioData>;
          };
        }
      ).MediaStreamTrackProcessor;
      if (!Processor) return;

      const processor = new Processor({ track });
      const reader = processor.readable.getReader();
      this.reader = reader;
      // A destination track with no live source can stay silent without ever
      // producing a frame. Do not wait forever for the first sample.
      let timeoutId: number | null = null;
      const timedOut = new Promise<null>((resolve) => {
        timeoutId = window.setTimeout(() => resolve(null), 2000);
      });
      // Keep the original read promise: starting a second read on the same
      // reader while one is pending is not allowed.
      const firstRead = reader.read();
      let first = await Promise.race([firstRead, timedOut]);
      if (timeoutId !== null) window.clearTimeout(timeoutId);
      if (session !== this.session) {
        void reader.cancel().catch(() => {});
        return;
      }
      if (!first) {
        // The input may still be reconnecting; keep the reader alive and start
        // the audio encoder as soon as a frame arrives. The video stream is
        // already running, so this wait is invisible to the operator.
        this.options?.onInfo('Audio input has not produced data yet; waiting for it to recover.');
        first = await firstRead.catch(() => null);
      }
      if (!first || first.done || !first.value) {
        this.options?.onInfo('No audio data from the selected input; streaming video only.');
        void reader.cancel().catch(() => {});
        this.reader = null;
        return;
      }
      const sample = first.value;
      const config: AudioEncoderConfig = {
        codec: 'mp4a.40.2',
        sampleRate: sample.sampleRate,
        numberOfChannels: sample.numberOfChannels,
        bitrate: 160_000,
        ...({ aac: { format: 'adts' } } as Record<string, unknown>)
      } as AudioEncoderConfig;

      let supported = false;
      try {
        supported = (await AudioEncoder.isConfigSupported(config)).supported === true;
      } catch {
        supported = false;
      }
      if (!supported) {
        sample.close();
        this.options?.onInfo('No AAC encoder is available on this machine; streaming video only.');
        return;
      }
      if (session !== this.session) {
        sample.close();
        return;
      }

      this.audioConfig = config;
      this.audioEncoder = this.createAudioEncoder(session, config);
      this.encodeAudioSample(sample, session);
      sample.close();
      this.options?.onInfo(`Audio: AAC ${config.numberOfChannels}ch @ ${config.sampleRate} Hz`);
      void this.pumpAudio(reader, session);
    } catch (error) {
      this.options?.onInfo(
        `Audio unavailable: ${error instanceof Error ? error.message : 'unknown error'}`
      );
    }
  }

  private async pumpAudio(reader: ReadableStreamDefaultReader<AudioData>, session: number) {
    while (this.state === 'running' && session === this.session) {
      let value: AudioData | undefined;
      try {
        const result = await reader.read();
        if (result.done) break;
        value = result.value;
      } catch {
        break;
      }
      if (!value) break;
      try {
        this.encodeAudioSample(value, session);
      } finally {
        value.close();
      }
    }
  }

  private createAudioEncoder(session: number, config: AudioEncoderConfig): AudioEncoder {
    let encoder!: AudioEncoder;
    encoder = new AudioEncoder({
      output: (chunk) => {
        if (session !== this.session) return;
        const bytes = new Uint8Array(chunk.byteLength);
        chunk.copyTo(bytes);
        const fallbackDurationUs = Math.max(
          1,
          Math.round((1024 * 1_000_000) / (config.sampleRate || 48000))
        );
        const durationUs =
          Number.isFinite(chunk.duration) && (chunk.duration as number) > 0
            ? Math.round(chunk.duration as number)
            : fallbackDurationUs;
        this.options?.sendAudio(bytes, {
          timestampUs: Math.max(0, Math.round(chunk.timestamp)),
          durationUs
        });
      },
      error: (error) => this.handleAudioEncoderError(session, encoder, error)
    });
    encoder.configure(config);
    return encoder;
  }

  private encodeAudioSample(value: AudioData, session: number): void {
    if (session !== this.session || this.state !== 'running') return;
    const durationUs = Math.max(
      1,
      Math.round((value.numberOfFrames / value.sampleRate) * 1_000_000)
    );
    const mapped = this.mediaClock.mapAudioTimestampUs(
      value.timestamp,
      Math.round(performance.now() * 1000),
      durationUs
    );
    if (mapped.discontinuity) {
      this.options?.onInfo(
        'Audio timestamp discontinuity detected; re-anchored to the common session clock.'
      );
    }
    if (Math.abs(mapped.driftMs) > 150 && performance.now() - this.lastDriftWarningAt > 30_000) {
      this.lastDriftWarningAt = performance.now();
      this.options?.onInfo(
        `Audio clock drift ${mapped.driftMs > 0 ? '+' : ''}${mapped.driftMs} ms ` +
          `(rate ${mapped.rate.toFixed(4)}); resampling to keep A/V sync.`
      );
    }

    let retimed: AudioData | null = null;
    try {
      if (this.audioEncoder && this.audioEncoder.encodeQueueSize > MAX_AUDIO_QUEUE) {
        this.audioDropped += 1;
        return;
      }
      if (!this.audioEncoder) return;
      retimed = copyAudioDataWithTimestamp(value, mapped.timestampUs);
      this.audioEncoder.encode(retimed);
    } catch {
      this.audioDropped += 1;
    } finally {
      try {
        retimed?.close();
      } catch {
        /* already closed */
      }
    }
  }

  private handleAudioEncoderError(
    session: number,
    encoder: AudioEncoder,
    error: unknown
  ): void {
    if (session !== this.session) return;
    if (this.audioEncoder !== encoder) return;
    this.audioEncoder = null;
    try {
      encoder.close();
    } catch {
      /* the encoder may already be closed after its error callback */
    }
    if (this.state !== 'running') return;
    const message = error instanceof Error ? error.message : String(error);
    this.beginAudioRecovery(session, `Audio encoder stopped: ${message}`);
  }

  private beginAudioRecovery(session: number, message: string): void {
    if (session !== this.session || this.state !== 'running') return;
    this.emitEncoderError({ message, stage: 'audio', recoverable: true, fatal: false });
    const now = performance.now();
    if (now - this.audioRecoveryWindowAt > 30_000) {
      this.audioRecoveryWindowAt = now;
      this.audioRecoveryAttempts = 0;
    }
    if (this.audioRecoveryAttempts >= 3) {
      this.failFatal('audio', `${message} Recovery attempts were exhausted.`);
      return;
    }
    this.audioRecoveryAttempts += 1;
    const delayMs = 200 * this.audioRecoveryAttempts;
    if (this.audioRecoveryTimer !== null) window.clearTimeout(this.audioRecoveryTimer);
    this.audioRecoveryTimer = window.setTimeout(() => {
      this.audioRecoveryTimer = null;
      if (session !== this.session || this.state !== 'running') return;
      void this.recoverAudioEncoder(session);
    }, delayMs);
  }

  private async recoverAudioEncoder(session: number): Promise<void> {
    const config = this.audioConfig;
    if (!config) {
      this.beginAudioRecovery(session, 'Audio encoder recovery failed: no resolved configuration.');
      return;
    }
    try {
      const support = await AudioEncoder.isConfigSupported(config);
      if (!support.supported) {
        throw new Error(`The selected audio encoder (${config.codec}) is no longer supported.`);
      }
      if (session !== this.session || this.state !== 'running') return;
      this.audioEncoder = this.createAudioEncoder(session, config);
      this.audioRecoveries += 1;
      this.options?.onInfo('Audio encoder recovered.');
    } catch (error) {
      const message = error instanceof Error ? error.message : String(error);
      this.beginAudioRecovery(session, `Audio encoder recovery failed: ${message}`);
    }
  }

  /** Validate and apply a bitrate change against the encoder config actually selected. */
  async setBitrate(kbps: number): Promise<boolean> {
    const nextKbps = Math.max(400, Math.min(80_000, Math.round(Number(kbps))));
    if (!Number.isFinite(nextKbps)) return false;
    const config = this.videoConfig;
    const encoder = this.videoEncoder;
    if (!config || !encoder || this.state !== 'running') {
      this.bitrateKbps = nextKbps;
      return false;
    }
    const candidate: VideoEncoderConfig = {
      ...config,
      bitrate: nextKbps * 1000,
      framerate: this.fps,
      width: this.targetWidth,
      height: this.targetHeight
    };
    const session = this.session;
    try {
      const support = await VideoEncoder.isConfigSupported(candidate);
      if (!support.supported) {
        throw new Error(
          `${nextKbps} kbps is not supported by the selected ${String(config.codec)} / ` +
            `${String(config.hardwareAcceleration || 'prefer-hardware')} configuration.`
        );
      }
      if (session !== this.session || this.videoEncoder !== encoder || this.state !== 'running') {
        return false;
      }
      encoder.configure(candidate);
      this.videoConfig = candidate;
      this.bitrateKbps = nextKbps;
      this.keyframeRequested = true;
      this.options?.onInfo(
        `Bitrate now ${nextKbps} kbps (${String(config.codec)}, ` +
          `${String(config.hardwareAcceleration || 'prefer-hardware')}).`
      );
      return true;
    } catch (error) {
      const message = error instanceof Error ? error.message : 'unknown error';
      this.emitEncoderError({
        message: `Could not apply the new bitrate: ${message}`,
        stage: 'video',
        recoverable: true,
        fatal: false
      });
      return false;
    }
  }

  requestKeyframe() {
    this.keyframeRequested = true;
  }

  /** Idempotent, awaitable shutdown. */
  stop(): Promise<void> {
    if (this.stopping) return this.stopping;
    const session = ++this.session;
    this.state = 'stopping';

    if (this.timer !== null) {
      window.cancelAnimationFrame(this.timer);
      this.timer = null;
    }
    if (this.convergenceTimer !== null) {
      window.clearTimeout(this.convergenceTimer);
      this.convergenceTimer = null;
    }
    if (this.videoRecoveryTimer !== null) {
      window.clearTimeout(this.videoRecoveryTimer);
      this.videoRecoveryTimer = null;
    }
    if (this.audioRecoveryTimer !== null) {
      window.clearTimeout(this.audioRecoveryTimer);
      this.audioRecoveryTimer = null;
    }

    const reader = this.reader;
    this.reader = null;
    const videoEncoder = this.videoEncoder;
    const audioEncoder = this.audioEncoder;
    this.videoEncoder = null;
    this.audioEncoder = null;

    const finish = async () => {
      try {
        await reader?.cancel();
      } catch {
        /* already closed */
      }
      // Flush so the final GOP and the audio tail reach the muxer, but never
      // wait forever: a wedged encoder must not block the UI or a restart.
      const flushWithTimeout = async (encoder: VideoEncoder | AudioEncoder | null) => {
        if (!encoder) return;
        try {
          await Promise.race([
            encoder.flush(),
            new Promise<void>((resolve) => window.setTimeout(resolve, FLUSH_TIMEOUT_MS))
          ]);
        } catch {
          /* encoder already errored or closed */
        }
        try {
          encoder.close();
        } catch {
          /* already closed */
        }
      };
      await flushWithTimeout(videoEncoder);
      await flushWithTimeout(audioEncoder);

      if (session === this.session) {
        this.state = 'idle';
        this.scratch = null;
        this.scratchContext = null;
        this.canvas = null;
        this.options = null;
        const nativeFrameFeed = this.nativeFrameFeed;
        this.nativeFrameFeed = null;
        try { nativeFrameFeed?.stop(); } catch {}
      }
      this.stopping = null;
    };

    this.stopping = finish();
    return this.stopping;
  }
}
