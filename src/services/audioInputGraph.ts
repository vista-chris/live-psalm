/**
 * AudioInputGraph — one stable audio track for the live encoder.
 *
 * Before this module the WebCodecs path captured the microphone with a
 * throw-away Web Audio graph:
 *
 *  - `audioDelayMs` was ignored, so A/V alignment was only possible in the
 *    native engine path;
 *  - if the USB interface was unplugged, the track ended and the stream went
 *    silent until the operator restarted it;
 *  - the encoder held the raw microphone track, so recovering from a device
 *    loss would have required restarting the encoder and the stream.
 *
 * This graph keeps a single `MediaStreamAudioDestinationNode` alive for the
 * whole stream. The microphone (or scene audio) is a replaceable source node
 * feeding gain → delay → destination. A device loss swaps the source while the
 * destination track stays live, so the encoder never notices. Gain, mute and
 * the A/V delay are applied live without rebuilding.
 */

import { rawAudioConstraints } from './audioConstraints';

export type AudioGraphSource = 'device' | 'scene' | 'mix';

export interface AudioInputOptions {
  source: AudioGraphSource;
  deviceId?: string;
  sceneStream?: MediaStream | null;
  /** Linear gain, 0 – 2. */
  gain?: number;
  muted?: boolean;
  /** Programme/scene channel when source is 'mix'. */
  sceneGain?: number;
  sceneMuted?: boolean;
  /** Delays audio relative to video, 0 – 5000 ms (same limit as the engine). */
  delayMs?: number;
}

export interface AudioInputStatus {
  active: boolean;
  source: AudioGraphSource;
  deviceId: string;
  delayMs: number;
  /** Number of successful recoveries after a device loss. */
  restarts: number;
  error?: string;
}

export interface AudioInputGraphDeps {
  createContext?: () => AudioContext;
  getUserMedia?: (constraints: MediaStreamConstraints) => Promise<MediaStream>;
  subscribeDeviceChange?: (listener: () => void) => () => void;
  /** Retry delays for a lost or unavailable input; the last value repeats. */
  retryDelaysMs?: number[];
}

export const MAX_AUDIO_DELAY_MS = 5000;
const DEFAULT_RETRY_DELAYS_MS = [500, 1000, 2000, 5000];

export function clampAudioDelayMs(value: number | undefined): number {
  if (typeof value !== 'number' || !Number.isFinite(value)) return 0;
  return Math.max(0, Math.min(MAX_AUDIO_DELAY_MS, Math.round(value)));
}

export function retryDelayForAttempt(attempt: number, delays: number[]): number {
  if (delays.length === 0) return 1000;
  const index = Math.max(0, Math.min(delays.length - 1, Math.floor(attempt)));
  return Math.max(0, delays[index]);
}

export function normalizeAudioInputOptions(options: AudioInputOptions): Required<AudioInputOptions> {
  return {
    source:
      options.source === 'scene' || options.source === 'mix' ? options.source : 'device',
    deviceId: options.deviceId || '',
    sceneStream: options.sceneStream || null,
    gain: typeof options.gain === 'number' && Number.isFinite(options.gain)
      ? Math.min(2, Math.max(0, options.gain))
      : 1,
    muted: Boolean(options.muted),
    sceneGain:
      typeof options.sceneGain === 'number' && Number.isFinite(options.sceneGain)
        ? Math.min(2, Math.max(0, options.sceneGain))
        : 1,
    sceneMuted: Boolean(options.sceneMuted),
    delayMs: clampAudioDelayMs(options.delayMs)
  };
}

function hasLiveAudio(stream: MediaStream | null | undefined): boolean {
  return Boolean(stream && stream.getAudioTracks().some((track) => track.readyState === 'live'));
}

export class AudioInputGraph {
  private readonly deps: Required<AudioInputGraphDeps>;
  private options: Required<AudioInputOptions>;
  private context: AudioContext | null = null;
  private destination: MediaStreamAudioDestinationNode | null = null;
  private gainNode: GainNode | null = null;
  private sceneGainNode: GainNode | null = null;
  private delayNode: DelayNode | null = null;
  private sourceNode: MediaStreamAudioSourceNode | null = null;
  private sceneSourceNode: MediaStreamAudioSourceNode | null = null;
  private silenceNode: ConstantSourceNode | null = null;
  private sourceStream: MediaStream | null = null;
  /** Only tracks obtained from getUserMedia are ours to stop. */
  private sourceStreamOwned = false;
  private sourceTrack: MediaStreamTrack | null = null;
  private sourceEndedHandler: (() => void) | null = null;
  private sceneSourceStream: MediaStream | null = null;
  private sceneTrack: MediaStreamTrack | null = null;
  private sceneEndedHandler: (() => void) | null = null;
  private unsubscribeDeviceChange: (() => void) | null = null;
  private retryTimer: ReturnType<typeof setTimeout> | null = null;
  private retryAttempt = 0;
  private recovering = false;
  private acquireToken = 0;
  private acquireChain: Promise<void> = Promise.resolve();
  private disposed = false;
  private statusSnapshot: AudioInputStatus;
  private statusListeners = new Set<(status: AudioInputStatus) => void>();

  constructor(options: AudioInputOptions, deps: AudioInputGraphDeps = {}) {
    this.options = normalizeAudioInputOptions(options);
    this.deps = {
      createContext:
        deps.createContext ||
        (() => {
          try {
            return new AudioContext({ sampleRate: 48000, latencyHint: 'interactive' });
          } catch {
            return new AudioContext();
          }
        }),
      getUserMedia:
        deps.getUserMedia ||
        ((constraints) => navigator.mediaDevices.getUserMedia(constraints)),
      subscribeDeviceChange:
        deps.subscribeDeviceChange ||
        ((listener) => {
          const media = navigator.mediaDevices;
          if (!media || typeof media.addEventListener !== 'function') return () => {};
          media.addEventListener('devicechange', listener);
          return () => media.removeEventListener('devicechange', listener);
        }),
      retryDelaysMs: deps.retryDelaysMs && deps.retryDelaysMs.length > 0
        ? deps.retryDelaysMs
        : DEFAULT_RETRY_DELAYS_MS
    };
    this.statusSnapshot = {
      active: false,
      source: this.options.source,
      deviceId: this.options.deviceId,
      delayMs: this.options.delayMs,
      restarts: 0
    };
  }

  /** The stable destination track for the encoder; null before start(). */
  get track(): MediaStreamTrack | null {
    return this.destination?.stream.getAudioTracks()[0] || null;
  }

  get status(): AudioInputStatus {
    return { ...this.statusSnapshot };
  }

  onStatus(listener: (status: AudioInputStatus) => void): () => void {
    this.statusListeners.add(listener);
    listener(this.status);
    return () => this.statusListeners.delete(listener);
  }

  private emitStatus() {
    const snapshot = this.status;
    this.statusListeners.forEach((listener) => listener(snapshot));
  }

  private setStatus(patch: Partial<AudioInputStatus>) {
    this.statusSnapshot = { ...this.statusSnapshot, ...patch };
    this.emitStatus();
  }

  async start(): Promise<void> {
    if (this.disposed) return;
    if (!this.context) {
      const context = this.deps.createContext();
      this.context = context;
      this.destination = context.createMediaStreamDestination();
      try {
        this.destination.channelCount = 2;
      } catch {
        /* the destination keeps its default channel count */
      }
      this.gainNode = context.createGain();
      this.delayNode = context.createDelay(MAX_AUDIO_DELAY_MS / 1000);
      this.gainNode.connect(this.delayNode);
      // Second channel for OBS-style microphone + programme mixing. Both
      // channels are summed into the same stable encoder destination.
      this.sceneGainNode = context.createGain();
      this.sceneGainNode.connect(this.delayNode);
      this.delayNode.connect(this.destination);
      // A MediaStreamAudioDestinationNode with no connected source produces no
      // AudioData at all (verified in Chromium), which left ffmpeg waiting for
      // its AAC input and delayed the stream. A constant zero source keeps the
      // destination producing silent frames, so the audio stream exists from
      // the first moment and a recovered microphone simply mixes in.
      this.silenceNode = context.createConstantSource();
      this.silenceNode.offset.value = 0;
      this.silenceNode.connect(this.gainNode);
      try {
        this.silenceNode.start();
      } catch {
        /* already started */
      }
      this.applyLiveParameters();
      this.unsubscribeDeviceChange = this.deps.subscribeDeviceChange(() => this.handleDeviceChange());
      if (context.state === 'suspended') void context.resume().catch(() => {});
    }
    await this.queueAcquire();
  }

  /**
   * Applies settings. Gain/mute/delay are live; a source or device change
   * reacquires the input but keeps the destination track the encoder holds.
   */
  setOptions(patch: Partial<AudioInputOptions>): void {
    if (this.disposed) return;
    const previous = this.options;
    this.options = normalizeAudioInputOptions({ ...this.options, ...patch });
    this.applyLiveParameters();
    const sourceChanged = previous.source !== this.options.source;
    const deviceChanged = previous.deviceId !== this.options.deviceId;
    const sceneChanged = previous.sceneStream !== this.options.sceneStream;
    const wantsDevice = this.options.source === 'device' || this.options.source === 'mix';
    const wantsScene = this.options.source === 'scene' || this.options.source === 'mix';
    if (
      this.context &&
      (sourceChanged || (wantsDevice && deviceChanged) || (wantsScene && sceneChanged))
    ) {
      if (this.retryTimer) {
        clearTimeout(this.retryTimer);
        this.retryTimer = null;
      }
      this.setStatus({ source: this.options.source, deviceId: this.options.deviceId, delayMs: this.options.delayMs });
      void this.queueAcquire();
    }
  }

  private applyLiveParameters() {
    if (!this.context) return;
    const targetGain = this.options.muted ? 0 : this.options.gain;
    const now = this.context.currentTime;
    if (this.gainNode) {
      try {
        this.gainNode.gain.setTargetAtTime(targetGain, now, 0.015);
      } catch {
        this.gainNode.gain.value = targetGain;
      }
    }
    if (this.sceneGainNode) {
      const targetSceneGain = this.options.sceneMuted ? 0 : this.options.sceneGain;
      try {
        this.sceneGainNode.gain.setTargetAtTime(targetSceneGain, now, 0.015);
      } catch {
        this.sceneGainNode.gain.value = targetSceneGain;
      }
    }
    if (this.delayNode) {
      const seconds = this.options.delayMs / 1000;
      try {
        this.delayNode.delayTime.setTargetAtTime(seconds, now, 0.05);
      } catch {
        this.delayNode.delayTime.value = seconds;
      }
    }
    this.setStatus({
      source: this.options.source,
      deviceId: this.options.deviceId,
      delayMs: this.options.delayMs
    });
  }

  private queueAcquire(): Promise<void> {
    const token = ++this.acquireToken;
    this.acquireChain = this.acquireChain.then(() => this.acquire(token));
    return this.acquireChain;
  }

  private async acquire(token: number): Promise<void> {
    if (this.disposed || !this.context) return;
    if (this.options.source === 'mix') {
      await this.acquireMix(token);
      return;
    }
    try {
      this.clearSceneSource();
      let stream: MediaStream;
      let ownsStream = false;
      if (this.options.source === 'scene') {
        if (!hasLiveAudio(this.options.sceneStream)) {
          throw new Error('Scene audio is not available.');
        }
        stream = this.options.sceneStream as MediaStream;
      } else {
        stream = await this.acquireDeviceStream();
        ownsStream = true;
      }
      if (token !== this.acquireToken || this.disposed || !this.context) {
        if (ownsStream) {
          stream.getTracks().forEach((track) => track.stop());
        }
        return;
      }
      try {
        this.replaceSource(stream, ownsStream);
      } catch (error) {
        if (ownsStream) {
          stream.getTracks().forEach((track) => track.stop());
        }
        throw error;
      }
      if (this.recovering) {
        this.recovering = false;
        this.setStatus({ restarts: this.statusSnapshot.restarts + 1 });
      }
      this.retryAttempt = 0;
      this.setStatus({ active: true, error: undefined, source: this.options.source });
    } catch (error) {
      if (token !== this.acquireToken || this.disposed) return;
      const message = error instanceof Error ? error.message : 'The audio input is unavailable.';
      this.setStatus({ active: false, error: message });
      this.recovering = true;
      this.scheduleRecovery();
    }
  }

  private async acquireDeviceStream(): Promise<MediaStream> {
    const requestedDevice = this.options.deviceId;
    try {
      return await this.deps.getUserMedia({
        audio: rawAudioConstraints(requestedDevice || undefined),
        video: false
      });
    } catch (error) {
      if (!requestedDevice) throw error;
      // The saved device may be gone; fall back to the system default once.
      return this.deps.getUserMedia({ audio: rawAudioConstraints(), video: false });
    }
  }

  /** Both the selected microphone and the programme/scene mix feed the encoder. */
  private async acquireMix(token: number): Promise<void> {
    if (this.disposed || !this.context) return;
    let deviceError: string | null = null;
    let deviceConnected = false;
    let sceneConnected = false;

    try {
      const stream = await this.acquireDeviceStream();
      if (token !== this.acquireToken || this.disposed || !this.context) {
        stream.getTracks().forEach((track) => track.stop());
        return;
      }
      try {
        this.replaceSource(stream, true);
        deviceConnected = true;
      } catch (error) {
        stream.getTracks().forEach((track) => track.stop());
        deviceError = error instanceof Error ? error.message : 'The microphone input is unavailable.';
      }
    } catch (error) {
      deviceError = error instanceof Error ? error.message : 'The microphone input is unavailable.';
    }
    if (token !== this.acquireToken || this.disposed || !this.context) return;

    if (hasLiveAudio(this.options.sceneStream)) {
      try {
        this.replaceSceneSource(this.options.sceneStream as MediaStream);
        sceneConnected = true;
      } catch {
        this.clearSceneSource();
      }
    } else {
      this.clearSceneSource();
    }

    if (!deviceConnected && !sceneConnected) {
      this.setStatus({
        active: false,
        error: deviceError || 'The audio inputs are unavailable.',
        source: 'mix'
      });
      this.recovering = true;
      this.scheduleRecovery();
      return;
    }

    if (deviceConnected && this.recovering) {
      this.recovering = false;
      this.setStatus({ restarts: this.statusSnapshot.restarts + 1 });
    }
    if (deviceConnected) this.retryAttempt = 0;
    this.setStatus({
      active: true,
      error: deviceConnected ? undefined : deviceError || 'The microphone input is unavailable.',
      source: 'mix'
    });
    if (!deviceConnected) {
      // Scene audio keeps playing while the microphone is retried in the
      // background; the stable destination track is never torn down.
      this.recovering = true;
      this.scheduleRecovery();
    }
  }

  private replaceSceneSource(stream: MediaStream) {
    const context = this.context;
    if (!context || !this.sceneGainNode) return;
    this.clearSceneSource();
    const track = stream.getAudioTracks().find((candidate) => candidate.readyState === 'live');
    if (!track) throw new Error('The scene produced no live audio track.');
    const node = context.createMediaStreamSource(stream);
    node.connect(this.sceneGainNode);
    const handler = () => {
      if (this.disposed) return;
      this.clearSceneSource();
      void this.queueAcquire();
    };
    try {
      track.addEventListener('ended', handler);
    } catch {
      /* older browsers may not support addEventListener on tracks */
    }
    this.sceneSourceNode = node;
    this.sceneSourceStream = stream;
    this.sceneTrack = track;
    this.sceneEndedHandler = handler;
  }

  private clearSceneSource() {
    if (this.sceneSourceNode) {
      try {
        this.sceneSourceNode.disconnect();
      } catch {
        /* already disconnected */
      }
    }
    if (this.sceneTrack && this.sceneEndedHandler) {
      try {
        this.sceneTrack.removeEventListener('ended', this.sceneEndedHandler);
      } catch {
        /* not supported */
      }
    }
    this.sceneSourceNode = null;
    this.sceneSourceStream = null;
    this.sceneTrack = null;
    this.sceneEndedHandler = null;
  }

  private replaceSource(stream: MediaStream, ownsStream: boolean) {
    const context = this.context;
    if (!context) return;

    const previousStream = this.sourceStream;
    const previousOwned = this.sourceStreamOwned;
    if (this.sourceNode) {
      try {
        this.sourceNode.disconnect();
      } catch {
        /* already disconnected */
      }
      this.sourceNode = null;
    }
    if (this.sourceTrack && this.sourceEndedHandler) {
      try {
        this.sourceTrack.removeEventListener('ended', this.sourceEndedHandler);
      } catch {
        /* not supported on the fake track */
      }
      this.sourceEndedHandler = null;
    }

    const track = stream.getAudioTracks()[0];
    if (!track || track.readyState !== 'live') {
      throw new Error('The audio input produced no live track.');
    }

    const source = context.createMediaStreamSource(stream);
    source.connect(this.gainNode as GainNode);
    // A caller may wrap the same scene destination track in a fresh
    // MediaStream (for example after a volume update). Stopping every track on
    // the previous scene stream would end that shared destination track and
    // silence the broadcast until restart. Only stop streams we captured.
    if (previousOwned && previousStream && previousStream !== stream) {
      previousStream.getTracks().forEach((previousTrack) => previousTrack.stop());
    }
    this.sourceNode = source;
    this.sourceStream = stream;
    this.sourceStreamOwned = ownsStream;
    this.sourceTrack = track;
    this.sourceEndedHandler = () => this.handleInputLost('The audio device disconnected.');
    try {
      track.addEventListener('ended', this.sourceEndedHandler);
    } catch {
      /* older browsers may not support addEventListener on tracks */
    }
  }

  private handleInputLost(message: string) {
    if (this.disposed) return;
    if (this.options.source === 'mix') {
      // Keep the destination track alive and the programme channel audible
      // while the microphone is recovered.
      this.setStatus({ active: Boolean(this.sceneSourceNode), error: message });
      this.recovering = true;
      this.scheduleRecovery();
      return;
    }
    this.setStatus({ active: false, error: message });
    this.recovering = true;
    this.scheduleRecovery();
  }

  private handleDeviceChange() {
    if (this.disposed || !this.context || (this.options.source !== 'device' && this.options.source !== 'mix')) return;
    const live = this.sourceTrack && this.sourceTrack.readyState === 'live';
    if (!live) {
      void this.queueAcquire();
    }
  }

  private scheduleRecovery() {
    if (this.disposed || this.retryTimer) return;
    const delay = retryDelayForAttempt(this.retryAttempt, this.deps.retryDelaysMs);
    this.retryAttempt += 1;
    this.retryTimer = setTimeout(() => {
      this.retryTimer = null;
      if (!this.disposed) void this.queueAcquire();
    }, delay);
  }

  async dispose(): Promise<void> {
    if (this.disposed) return;
    this.disposed = true;
    this.acquireToken += 1;
    if (this.retryTimer) {
      clearTimeout(this.retryTimer);
      this.retryTimer = null;
    }
    this.unsubscribeDeviceChange?.();
    this.unsubscribeDeviceChange = null;
    if (this.sourceTrack && this.sourceEndedHandler) {
      try {
        this.sourceTrack.removeEventListener('ended', this.sourceEndedHandler);
      } catch {
        /* nothing to remove */
      }
    }
    this.sourceEndedHandler = null;
    this.sourceTrack = null;
    if (this.sceneTrack && this.sceneEndedHandler) {
      try {
        this.sceneTrack.removeEventListener('ended', this.sceneEndedHandler);
      } catch {
        /* nothing to remove */
      }
    }
    this.sceneEndedHandler = null;
    this.sceneTrack = null;
    this.sceneSourceStream = null;
    try {
      this.sourceNode?.disconnect();
    } catch {
      /* already disconnected */
    }
    this.sourceNode = null;
    try {
      this.sceneSourceNode?.disconnect();
    } catch {
      /* already disconnected */
    }
    this.sceneSourceNode = null;
    if (this.sourceStream && this.sourceStreamOwned) {
      this.sourceStream.getTracks().forEach((track) => track.stop());
    }
    this.sourceStream = null;
    this.sourceStreamOwned = false;
    try {
      this.silenceNode?.stop?.();
      this.silenceNode?.disconnect();
      this.gainNode?.disconnect();
      this.sceneGainNode?.disconnect();
      this.delayNode?.disconnect();
    } catch {
      /* already disconnected */
    }
    this.silenceNode = null;
    this.gainNode = null;
    this.sceneGainNode = null;
    this.delayNode = null;
    this.destination = null;
    const context = this.context;
    this.context = null;
    if (context) {
      await context.close().catch(() => {});
    }
    this.setStatus({ active: false });
    this.statusListeners.clear();
  }
}
