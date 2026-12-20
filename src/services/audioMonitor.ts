/**
 * Audio monitor for the broadcast output.
 *
 * Builds a small Web Audio graph around either the media player's programme
 * audio or a microphone / line input, and exposes RMS levels to any component
 * that wants to draw a meter. Device capture is never routed back to the
 * speakers (no feedback); programme audio is, because creating a media element
 * source takes over the element's own playback path.
 */

import { rawAudioConstraints } from './audioConstraints';

export type AudioSource = 'device' | 'program' | 'silent';

export interface AudioSettings {
  source: AudioSource;
  deviceId: string;
  /** Linear gain applied before metering, 0 - 2. */
  gain: number;
  muted: boolean;
}

export interface AudioLevels {
  left: number;
  right: number;
  /** Decaying peak across both channels, 0 - 1. */
  peak: number;
  /** Peak expressed in dBFS for a numeric readout. */
  peakDb: number;
  connected: boolean;
  error?: string;
}

const STORAGE_KEY = 'live_psalms_stream_audio_v1';

const DEFAULT_SETTINGS: AudioSettings = {
  source: 'device',
  deviceId: '',
  gain: 1,
  muted: false
};

const SILENT_LEVELS: AudioLevels = {
  left: 0,
  right: 0,
  peak: 0,
  peakDb: -60,
  connected: true
};

const FLOOR_LINEAR = 0.001; // -60 dBFS

const toDb = (linear: number): number => {
  if (linear <= FLOOR_LINEAR) return -60;
  const db = 20 * Math.log10(Math.min(1, linear));
  return Math.max(-60, Math.min(0, Math.round(db * 10) / 10));
};

class AudioMonitor {
  private settings: AudioSettings = this.loadSettings();
  private settingsListeners = new Set<(settings: AudioSettings) => void>();
  private levelListeners = new Set<(levels: AudioLevels) => void>();

  private context: AudioContext | null = null;
  private analyserLeft: AnalyserNode | null = null;
  private analyserRight: AnalyserNode | null = null;
  private gainNode: GainNode | null = null;
  private splitter: ChannelSplitterNode | null = null;
  private sourceNode: AudioNode | null = null;
  private elementSources = new WeakMap<HTMLMediaElement, MediaElementAudioSourceNode>();
  private programElement: HTMLMediaElement | null = null;
  private micStream: MediaStream | null = null;
  private sceneStream: MediaStream | null = null;

  private retainCount = 0;
  private frame = 0;
  private lastEmit = 0;
  private peak = 0;
  private levels: AudioLevels = { ...SILENT_LEVELS, connected: false };
  private rebuildToken = 0;
  private unlockBound = false;
  private deviceChangeBound = false;

  /**
   * A USB interface that is unplugged ends its track silently. Rebuild the
   * meter graph when that happens (or when the device set changes and the
   * selected input is gone) instead of showing a permanently flat meter.
   */
  private handleTrackEnded = () => {
    if (this.retainCount > 0 && this.settings.source === 'device') {
      void this.rebuild();
    }
  };

  private handleDeviceChange = () => {
    if (this.retainCount === 0 || this.settings.source !== 'device') return;
    const live = this.micStream?.getAudioTracks().some(track => track.readyState === 'live');
    if (!live) void this.rebuild();
  };

  private bindDeviceChange() {
    if (this.deviceChangeBound || typeof navigator === 'undefined') return;
    const media = navigator.mediaDevices;
    if (!media || typeof media.addEventListener !== 'function') return;
    media.addEventListener('devicechange', this.handleDeviceChange);
    this.deviceChangeBound = true;
  }

  private unbindDeviceChange() {
    if (!this.deviceChangeBound || typeof navigator === 'undefined') return;
    navigator.mediaDevices?.removeEventListener?.('devicechange', this.handleDeviceChange);
    this.deviceChangeBound = false;
  }

  // ---------------------------------------------------------------- settings

  private loadSettings(): AudioSettings {
    try {
      const raw = localStorage.getItem(STORAGE_KEY);
      if (!raw) return { ...DEFAULT_SETTINGS };
      const parsed = JSON.parse(raw) as Partial<AudioSettings>;
      return {
        source: parsed.source === 'program' || parsed.source === 'silent' ? parsed.source : 'device',
        deviceId: parsed.deviceId || '',
        gain: typeof parsed.gain === 'number' ? Math.min(2, Math.max(0, parsed.gain)) : 1,
        muted: Boolean(parsed.muted)
      };
    } catch {
      return { ...DEFAULT_SETTINGS };
    }
  }

  getSettings(): AudioSettings {
    return { ...this.settings };
  }

  updateSettings(patch: Partial<AudioSettings>) {
    const prev = this.settings;
    const nextGain =
      typeof patch.gain === 'number' && Number.isFinite(patch.gain)
        ? Math.min(2, Math.max(0, patch.gain))
        : prev.gain;
    this.settings = { ...prev, ...patch, gain: nextGain };
    try {
      localStorage.setItem(STORAGE_KEY, JSON.stringify(this.settings));
    } catch {
      /* storage may be unavailable */
    }
    this.settingsListeners.forEach(listener => listener(this.getSettings()));

    const sourceChanged =
      prev.source !== this.settings.source || prev.deviceId !== this.settings.deviceId;
    if (!sourceChanged && this.gainNode && this.context) {
      const targetGain = this.settings.muted ? 0 : this.settings.gain;
      this.gainNode.gain.setTargetAtTime(targetGain, this.context.currentTime, 0.015);
      return;
    }
    if (this.levelListeners.size > 0 || this.retainCount > 0) void this.rebuild();
  }

  subscribeSettings(listener: (settings: AudioSettings) => void): () => void {
    this.settingsListeners.add(listener);
    return () => this.settingsListeners.delete(listener);
  }

  // ------------------------------------------------------------------ source

  registerProgramElement(element: HTMLMediaElement | null) {
    if (this.programElement === element) return;
    this.programElement = element;
    if (this.levelListeners.size > 0 && this.settings.source === 'program') void this.rebuild();
  }

  /** Allows the active Broadcast Scene's audio input stream to feed the meter directly. */
  setSceneStream(stream: MediaStream | null) {
    if (this.sceneStream === stream) return;
    this.sceneStream = stream;
    // Scene audio replaces the meter source only in Programme-audio mode.
    // An explicitly selected Microphone / line input must never be overridden
    // just because the broadcast scene happens to carry media/NDI audio.
    if (this.retainCount > 0 && this.settings.source === 'program') void this.rebuild();
  }

  // ------------------------------------------------------------------ levels

  getLevels(): AudioLevels {
    return this.levels;
  }

  subscribeLevels(listener: (levels: AudioLevels) => void): () => void {
    this.levelListeners.add(listener);
    listener(this.levels);
    return () => {
      this.levelListeners.delete(listener);
    };
  }

  /**
   * Ask for capture. Callers retain while they need levels (dialog open, stream
   * live) so the microphone is never opened unprompted at start-up.
   */
  retain() {
    this.retainCount += 1;
    if (this.retainCount > 1) return;
    this.bindUnlock();
    this.bindDeviceChange();
    void this.rebuild();
    this.startLoop();
  }

  release() {
    this.retainCount = Math.max(0, this.retainCount - 1);
    if (this.retainCount > 0) return;
    this.stopLoop();
    this.unbindDeviceChange();
    this.teardown();
    this.broadcast({ ...SILENT_LEVELS, connected: false });
  }

  private broadcast(levels: AudioLevels) {
    this.levels = levels;
    this.levelListeners.forEach(listener => listener(levels));
  }

  private startLoop() {
    if (this.frame) return;
    const tick = (time: number) => {
      this.frame = requestAnimationFrame(tick);
      if (time - this.lastEmit < 33) return;
      this.lastEmit = time;
      this.sample();
    };
    this.frame = requestAnimationFrame(tick);
  }

  private stopLoop() {
    if (this.frame) cancelAnimationFrame(this.frame);
    this.frame = 0;
  }

  private sample() {
    if (this.retainCount === 0) return;
    if (this.context && this.context.state === 'suspended') {
      void this.context.resume().catch(() => {});
    }
    if (!this.analyserLeft || !this.analyserRight) {
      this.peak *= 0.94;
      this.broadcast({
        left: 0,
        right: 0,
        peak: this.peak,
        peakDb: toDb(this.peak),
        connected: this.settings.source === 'silent',
        error: this.levels.error
      });
      return;
    }

    const leftData = new Float32Array(this.analyserLeft.fftSize);
    const rightData = new Float32Array(this.analyserRight.fftSize);
    this.analyserLeft.getFloatTimeDomainData(leftData);
    this.analyserRight.getFloatTimeDomainData(rightData);

    const measure = (data: Float32Array) => {
      let sum = 0;
      let maxAbs = 0;
      for (let i = 0; i < data.length; i += 1) {
        const s = data[i];
        const abs = s < 0 ? -s : s;
        if (abs > maxAbs) maxAbs = abs;
        sum += s * s;
      }
      return { rms: Math.sqrt(sum / data.length), peak: maxAbs };
    };

    const leftMeas = measure(leftData);
    const rightMeas = measure(rightData);
    const left = Math.min(1, leftMeas.rms);
    // Most microphones are mono (1 channel), so channel 1 of a 2-channel splitter is 0;
    // mirror channel 0 when channel 1 is empty so both stereo meter bars animate.
    const isMono = rightMeas.peak <= 0.0001 && leftMeas.peak > 0.0001;
    const right = isMono ? left : Math.min(1, rightMeas.rms);
    const instantPeak = Math.min(1, isMono ? leftMeas.peak : Math.max(leftMeas.peak, rightMeas.peak));
    this.peak = Math.max(instantPeak, this.peak * 0.92);
    if (this.peak < FLOOR_LINEAR) this.peak = 0;

    this.broadcast({
      left,
      right,
      peak: this.peak,
      peakDb: toDb(this.peak),
      connected: true
    });
  }

  // ------------------------------------------------------------------- graph

  private bindUnlock() {
    if (this.unlockBound || typeof document === 'undefined') return;
    this.unlockBound = true;
    const unlock = () => {
      void this.context?.resume().catch(() => {});
    };
    document.addEventListener('pointerdown', unlock, { capture: true });
  }

  private async ensureContext(): Promise<AudioContext | null> {
    if (this.context) return this.context;
    const Ctor = typeof window !== 'undefined' ? window.AudioContext || (window as any).webkitAudioContext : null;
    if (!Ctor) return null;
    this.context = new Ctor({ latencyHint: 'interactive' });
    if (this.context.state === 'suspended') {
      await this.context.resume().catch(() => {});
    }
    return this.context;
  }

  private teardown() {
    this.sourceNode?.disconnect();
    this.sourceNode = null;
    this.gainNode?.disconnect();
    this.gainNode = null;
    this.splitter?.disconnect();
    this.splitter = null;
    this.analyserLeft = null;
    this.analyserRight = null;
    if (this.micStream) {
      this.micStream.getAudioTracks().forEach(track => {
        try {
          track.removeEventListener('ended', this.handleTrackEnded);
        } catch {
          /* not supported */
        }
        track.stop();
      });
      this.micStream = null;
    }
  }

  private async rebuild() {
    const token = ++this.rebuildToken;
    this.teardown();

    if (this.retainCount === 0 || this.settings.source === 'silent') {
      this.broadcast({ ...SILENT_LEVELS, connected: this.settings.source === 'silent' });
      return;
    }

    const context = await this.ensureContext();
    if (!context || token !== this.rebuildToken) return;
    context.resume().catch(() => {});

    try {
      if (
        this.settings.source === 'program' &&
        this.sceneStream &&
        this.sceneStream.getAudioTracks().some(t => t.readyState === 'live')
      ) {
        this.sourceNode = context.createMediaStreamSource(this.sceneStream);
      } else if (this.settings.source === 'device') {
        let stream: MediaStream;
        try {
          stream = await navigator.mediaDevices.getUserMedia({
            audio: rawAudioConstraints(this.settings.deviceId || undefined),
            video: false
          });
        } catch (err) {
          if (this.settings.deviceId) {
            stream = await navigator.mediaDevices.getUserMedia({
              audio: rawAudioConstraints(),
              video: false
            });
          } else {
            throw err;
          }
        }
        if (token !== this.rebuildToken) {
          stream.getTracks().forEach(track => track.stop());
          return;
        }
        this.micStream = stream;
        stream.getAudioTracks().forEach(track => {
          try {
            track.addEventListener('ended', this.handleTrackEnded);
          } catch {
            /* not supported */
          }
        });
        this.sourceNode = context.createMediaStreamSource(stream);
      } else {
        const element = this.programElement;
        if (!element) {
          this.broadcast({
            left: 0,
            right: 0,
            peak: 0,
            peakDb: -60,
            connected: false,
            error: 'No programme audio is playing.'
          });
          return;
        }
        let source = this.elementSources.get(element);
        if (!source) {
          source = context.createMediaElementSource(element);
          this.elementSources.set(element, source);
        }
        this.sourceNode = source;
      }

      const gain = context.createGain();
      gain.gain.value = this.settings.muted ? 0 : this.settings.gain;
      this.gainNode = gain;

      const splitter = context.createChannelSplitter(2);
      this.splitter = splitter;

      const analyserLeft = context.createAnalyser();
      analyserLeft.fftSize = 2048;
      analyserLeft.smoothingTimeConstant = 0.5;
      const analyserRight = context.createAnalyser();
      analyserRight.fftSize = 2048;
      analyserRight.smoothingTimeConstant = 0.5;

      this.sourceNode.connect(gain);
      gain.connect(splitter);
      splitter.connect(analyserLeft, 0);
      splitter.connect(analyserRight, 1);

      // Programme audio must stay audible once it moves into the graph.
      if (this.settings.source === 'program') gain.connect(context.destination);

      this.analyserLeft = analyserLeft;
      this.analyserRight = analyserRight;
      this.broadcast({ ...this.levels, connected: true, error: undefined });
    } catch (error) {
      const message = error instanceof Error ? error.message : 'Could not open the audio input.';
      this.broadcast({ left: 0, right: 0, peak: 0, peakDb: -60, connected: false, error: message });
    }
  }
}

export const audioMonitor = new AudioMonitor();
