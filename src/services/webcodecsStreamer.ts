import { frameIntervalUs, frameTimestampUs, keyframeDue, shouldDropForBackpressure } from './framePacing';
import { AudioClockDrift } from './audioClockDrift';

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
  audioDropped: number;
  /** Smoothed audio-clock drift in milliseconds (negative = audio behind). */
  audioDriftMs: number;
  /** Largest absolute drift seen since the stream started. */
  audioPeakDriftMs: number;
}

export interface WebCodecsOptions {
  canvas: HTMLCanvasElement;
  targetWidth: number;
  targetHeight: number;
  fps: number;
  bitrateKbps: number;
  audioTrack: MediaStreamTrack | null;
  sendVideo: (bytes: Uint8Array, key: boolean) => void;
  sendAudio: (bytes: Uint8Array) => void;
  onError: (message: string) => void;
  onInfo: (message: string) => void;
  /** Optional live counters for the broadcast dock / diagnostics. */
  onStats?: (stats: WebCodecsStats) => void;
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

export class WebCodecsStreamer {
  private state: StreamerState = 'idle';
  private session = 0;
  private options: WebCodecsOptions | null = null;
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
  private audioDrift = new AudioClockDrift();
  private lastDriftWarningAt = 0;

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
    return {
      fps: this.fps,
      framesEncoded: this.framesEncoded,
      framesDropped: this.framesDropped,
      queueSize: this.videoEncoder?.encodeQueueSize ?? 0,
      audioDropped: this.audioDropped,
      audioDriftMs: this.audioDrift.stats.driftMs,
      audioPeakDriftMs: this.audioDrift.stats.peakDriftMs
    };
  }

  async start(options: WebCodecsOptions): Promise<void> {
    await this.stop();

    const session = ++this.session;
    this.state = 'starting';
    this.options = options;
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
    this.audioDrift.reset();
    this.lastDriftWarningAt = 0;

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

    this.videoEncoder = new VideoEncoder({
      output: (chunk) => {
        if (session !== this.session) return;
        const bytes = new Uint8Array(chunk.byteLength);
        chunk.copyTo(bytes);
        this.options?.sendVideo(bytes, chunk.type === 'key');
      },
      error: (error) => {
        if (session !== this.session) return;
        this.options?.onError(`Video encoder stopped: ${error.message}`);
        void this.stop();
      }
    });
    this.videoEncoder.configure(config);
    this.options.onInfo(
      `Encoding H.264 ${config.width}x${config.height} at ${this.fps} fps, ${this.bitrateKbps} kbps`
    );

    this.state = 'running';
    this.startTimeUs = Math.round(performance.now() * 1000);
    // Timestamps are anchored just ahead of "now" so the first frame is not
    // stamped in the past, which some encoders reject.
    this.startTimeUs += this.frameIntervalUs;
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

  private scheduleNextFrame(session: number) {
    if (this.state !== 'running' || session !== this.session) return;
    const nowUs = Math.round(performance.now() * 1000);
    const nextDueUs = this.startTimeUs + this.frameIndex * this.frameIntervalUs;
    const delayMs = Math.max(0, Math.min(1000, (nextDueUs - nowUs) / 1000));
    this.timer = window.setTimeout(() => {
      this.timer = null;
      if (session !== this.session) return;
      this.encodeFrame(session);
      this.scheduleNextFrame(session);
      this.reportStats();
    }, delayMs);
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
      if (this.keyframeRequested) {
        this.options?.onError(
          `Could not capture a frame from the scene canvas: ${error instanceof Error ? error.message : 'unknown error'}`
        );
      }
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

      this.audioEncoder = new AudioEncoder({
        output: (chunk) => {
          if (session !== this.session) return;
          const bytes = new Uint8Array(chunk.byteLength);
          chunk.copyTo(bytes);
          this.options?.sendAudio(bytes);
        },
        error: (error) => {
          if (session !== this.session) return;
          this.options?.onError(`Audio encoder stopped: ${error.message}`);
        }
      });
      this.audioEncoder.configure(config);
      this.audioEncoder.encode(sample);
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
      this.audioDrift.sample(value.timestamp, performance.now() * 1000);
      if (this.audioDrift.isDrifting && performance.now() - this.lastDriftWarningAt > 30_000) {
        this.lastDriftWarningAt = performance.now();
        const drift = this.audioDrift.stats.driftMs;
        this.options?.onInfo(
          `Audio clock drift ${drift > 0 ? '+' : ''}${drift} ms; A/V sync will drift over a long service. ` +
            'Check the input device or use the audio delay setting.'
        );
      }
      try {
        if (this.audioEncoder && this.audioEncoder.encodeQueueSize > MAX_AUDIO_QUEUE) {
          this.audioDropped += 1;
        } else if (this.audioEncoder) {
          this.audioEncoder.encode(value);
        }
      } catch {
        this.audioDropped += 1;
      } finally {
        value.close();
      }
    }
  }

  setBitrate(kbps: number) {
    this.bitrateKbps = Math.max(400, Math.min(80_000, Math.round(kbps)));
    if (!this.videoEncoder || this.state !== 'running') return;
    try {
      this.videoEncoder.configure({
        codec: CODEC_CANDIDATES[CODEC_CANDIDATES.length - 1],
        width: this.targetWidth,
        height: this.targetHeight,
        bitrate: this.bitrateKbps * 1000,
        framerate: this.fps,
        latencyMode: 'realtime',
        hardwareAcceleration: 'prefer-hardware',
        ...({ avc: { format: 'annexb' }, bitrateMode: 'constant' } as Record<string, unknown>)
      } as VideoEncoderConfig);
      this.keyframeRequested = true;
      this.options?.onInfo(`Bitrate now ${this.bitrateKbps} kbps`);
    } catch (error) {
      this.options?.onInfo(
        `Could not apply the new bitrate: ${error instanceof Error ? error.message : 'unknown error'}`
      );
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
      window.clearTimeout(this.timer);
      this.timer = null;
    }
    if (this.convergenceTimer !== null) {
      window.clearTimeout(this.convergenceTimer);
      this.convergenceTimer = null;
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
      }
      this.stopping = null;
    };

    this.stopping = finish();
    return this.stopping;
  }
}
