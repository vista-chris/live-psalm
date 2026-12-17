/**
 * Small observable for the live stream state and its encoder telemetry, so the
 * footer, the broadcast monitor and the setup dialog all read from one source.
 */

import type { WebCodecsStats } from './webcodecsStreamer';

export type StreamState = 'offline' | 'connecting' | 'live' | 'ended' | 'error';

export interface RecordingFinalization {
  status: 'finalized' | 'failed';
  success: boolean;
  filePath: string | null;
  error: string | null;
  code: number | null;
  finalizedAt: number;
  durationMs: number | null;
  finalizationMs: number | null;
}

export interface BroadcastDiagnosticsSnapshot {
  sessionId: string;
  kind: 'stream' | 'recording';
  ownerId: number | null;
  rendererPid: number | null;
  state: string;
  createdAt: number;
  startedAt: number | null;
  firstLiveAt: number | null;
  stoppingAt: number | null;
  finalizedAt: number | null;
  startupMs: number | null;
  readinessMs: number | null;
  finalizationMs: number | null;
  processIds: number[];
  primaryPid: number | null;
  engine: string | null;
  codec: string | null;
  audioCodec: string | null;
  mimeType: string | null;
  encoderQueueSize: number;
  audioEncoderQueueSize: number;
  droppedFrames: number;
  droppedAudioFrames: number;
  droppedPackets: number;
  droppedBytes: number;
  transportQueuedPackets: number;
  transportQueuedBytes: number;
  transportOutstandingBytes: number;
  transportLatencyMs: number | null;
  transportLatencyAverageMs: number | null;
  transportLatencyMaxMs: number | null;
  transportLatencySamples: number;
  audioDriftMs: number;
  audioPeakDriftMs: number;
  audioRate: number;
  audioDiscontinuities: number;
  avSyncOffsetMs: number;
  avSyncPeakOffsetMs: number;
  framesEncoded: number;
  frames: number;
  fps: number;
  bitrateKbps: number;
  videoRecoveries: number;
  audioRecoveries: number;
  ffmpegErrors: Array<{ at: number; message: string }>;
  recordingFinalization: RecordingFinalization | null;
  transports: Record<string, Record<string, unknown>>;
  rendererTransports: Record<string, Record<string, unknown>>;
  updatedAt: number;
}

export interface StreamStats {
  bitrateKbps?: number;
  fps?: number;
  frames?: number;
  dropped?: number;
  speed?: number;
  sizeKb?: number;
  timeSeconds?: number;
  /** Renderer-side WebCodecs encoder counters, wired from onStats. */
  webcodecs?: WebCodecsStats;
  diagnostics?: BroadcastDiagnosticsSnapshot;
}

export interface StreamStatus {
  live: boolean;
  state: StreamState;
  platform?: string;
  startedAt?: number;
  stats: StreamStats;
  diagnostics?: BroadcastDiagnosticsSnapshot;
  error?: string;
}

type Listener = (status: StreamStatus) => void;

const EMPTY: StreamStatus = { live: false, state: 'offline', stats: {} };

class StreamStatusStore {
  private status: StreamStatus = { ...EMPTY };
  private listeners = new Set<Listener>();

  get(): StreamStatus {
    return this.status;
  }

  subscribe(listener: Listener): () => void {
    this.listeners.add(listener);
    listener(this.status);
    return () => this.listeners.delete(listener);
  }

  private emit() {
    const snapshot = this.status;
    this.listeners.forEach(listener => listener(snapshot));
  }

  begin(platform?: string) {
    this.status = {
      live: false,
      state: 'connecting',
      platform,
      startedAt: Date.now(),
      stats: {},
      diagnostics: undefined
    };
    this.emit();
  }

  markLive() {
    if (this.status.state === 'live') return;
    this.status = { ...this.status, live: true, state: 'live', error: undefined };
    this.emit();
  }

  applyStats(stats: StreamStats) {
    const { diagnostics, ...baseStats } = stats;
    this.status = {
      ...this.status,
      live: true,
      state: 'live',
      stats: { ...this.status.stats, ...baseStats, ...(diagnostics ? { diagnostics } : {}) },
      ...(diagnostics ? { diagnostics } : {})
    };
    this.emit();
  }

  finish(error?: string) {
    this.status = {
      ...this.status,
      live: false,
      state: error ? 'error' : 'ended',
      error
    };
    this.emit();
  }

  reset() {
    this.status = { ...EMPTY, stats: {} };
    this.emit();
  }
}

export const streamStatus = new StreamStatusStore();
