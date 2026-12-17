'use strict';

/**
 * Main-process broadcast diagnostics.
 *
 * One record exists per broadcast session (stream or recording).  It is fed by
 * the active BroadcastSessionRegistry event path plus renderer reports for
 * WebCodecsStats and MediaTransportSender stats, so the values shown to the
 * monitoring layer are the values produced by the running pipeline.
 *
 * The record is deliberately plain JSON: the renderer receives a snapshot with
 * every stream-stats event and can also fetch recent records through
 * `get-broadcast-diagnostics`.
 */

const FFMPEG_ERROR_PATTERN =
  /error|failed|refused|denied|handshake|unreachable|timed out|end of file|invalid|not found|no such|could not|cannot|unable/i;

const NUMERIC_STATS = ['frames', 'fps', 'bitrateKbps', 'dropped', 'speed', 'timeSeconds', 'sizeKb'];

function numberOr(value, fallback = 0) {
  const number = Number(value);
  return Number.isFinite(number) ? number : fallback;
}

function clone(value) {
  return value === undefined ? undefined : JSON.parse(JSON.stringify(value));
}

class BroadcastDiagnostics {
  constructor({ now = () => Date.now(), maxRecords = 24, maxErrors = 20 } = {}) {
    this.now = now;
    this.maxRecords = Math.max(1, maxRecords);
    this.maxErrors = Math.max(1, maxErrors);
    this.records = new Map();
    this.order = [];
  }

  _create(session) {
    const record = {
      sessionId: String(session.id),
      kind: session.kind,
      ownerId: session.ownerId ?? null,
      rendererPid: null,
      createdAt: numberOr(session.createdAt, this.now()),
      startedAt: null,
      firstLiveAt: null,
      stoppingAt: null,
      finalizedAt: null,
      startupMs: null,
      readinessMs: null,
      finalizationMs: null,
      state: session.state || 'starting',
      engine: null,
      codec: null,
      audioCodec: null,
      mimeType: null,
      framesDropped: 0,
      audioDropped: 0,
      processIds: [],
      primaryPid: null,
      encoderQueueSize: 0,
      audioEncoderQueueSize: 0,
      droppedFrames: 0,
      droppedAudioFrames: 0,
      ffmpegDroppedFrames: 0,
      droppedPackets: 0,
      droppedBytes: 0,
      transportQueuedPackets: 0,
      transportQueuedBytes: 0,
      transportOutstandingBytes: 0,
      transportLatencyMs: null,
      transportLatencyAverageMs: null,
      transportLatencyMaxMs: null,
      transportLatencySamples: 0,
      audioDriftMs: 0,
      audioPeakDriftMs: 0,
      audioRate: 1,
      audioDiscontinuities: 0,
      avSyncOffsetMs: 0,
      avSyncPeakOffsetMs: 0,
      framesEncoded: 0,
      frames: 0,
      fps: 0,
      bitrateKbps: 0,
      videoRecoveries: 0,
      audioRecoveries: 0,
      ffmpegErrors: [],
      recordingFinalization: null,
      transports: {},
      rendererTransports: {},
      encoderStats: {},
      updatedAt: this.now()
    };
    // Keep the live session object out of the serialized snapshot so a later
    // get-broadcast-diagnostics call can refresh process/queue state.
    Object.defineProperty(record, '_session', {
      value: session,
      writable: true,
      enumerable: false,
      configurable: true
    });
    this.records.set(record.sessionId, record);
    this.order.push(record.sessionId);
    while (this.order.length > this.maxRecords) {
      const oldest = this.order.shift();
      const candidate = this.records.get(oldest);
      if (!candidate) continue;
      if (candidate._session && !candidate._session.finalized) {
        this.order.push(oldest);
        break;
      }
      this.records.delete(oldest);
    }
    return record;
  }

  _ensure(session) {
    return this.records.get(String(session.id)) || this._create(session);
  }

  _aggregateTransports(record) {
    let droppedPackets = 0;
    let droppedBytes = 0;
    let queuedPackets = 0;
    let queuedBytes = 0;
    let outstandingBytes = 0;
    let latencySamples = 0;
    let latencyTotal = 0;
    let latencyMax = 0;
    let latencyLast = null;

    const all = [...Object.values(record.transports), ...Object.values(record.rendererTransports)];
    for (const stats of all) {
      if (!stats || typeof stats !== 'object') continue;
      droppedPackets +=
        numberOr(stats.droppedPackets) + numberOr(stats.packetsDropped);
      droppedBytes += numberOr(stats.droppedBytes) + numberOr(stats.bytesDropped);
      queuedPackets += numberOr(stats.queuedPackets);
      queuedBytes += numberOr(stats.queuedBytes);
      outstandingBytes += numberOr(
        stats.outstandingBytes,
        numberOr(stats.queuedBytes) + numberOr(stats.inFlightBytes)
      );
      const samples = numberOr(stats.latencySamples);
      if (samples > 0) {
        latencySamples += samples;
        latencyTotal += numberOr(stats.averageLatencyMs) * samples;
        latencyMax = Math.max(latencyMax, numberOr(stats.maxLatencyMs));
        if (Number.isFinite(stats.lastLatencyMs)) latencyLast = stats.lastLatencyMs;
      }
    }
    record.droppedPackets = droppedPackets;
    record.droppedBytes = droppedBytes;
    record.transportQueuedPackets = queuedPackets;
    record.transportQueuedBytes = queuedBytes;
    record.transportOutstandingBytes = outstandingBytes;
    record.transportLatencySamples = latencySamples;
    record.transportLatencyAverageMs = latencySamples > 0 ? latencyTotal / latencySamples : null;
    record.transportLatencyMaxMs = latencySamples > 0 ? latencyMax : null;
    record.transportLatencyMs = latencyLast;
  }

  _refresh(session) {
    const record = this._ensure(session);
    record.ownerId = session.ownerId ?? record.ownerId;
    if (session.createdAt !== undefined) record.createdAt = numberOr(session.createdAt, record.createdAt);
    if (session.startedAt !== null && session.startedAt !== undefined) {
      record.startedAt = session.startedAt;
      record.startupMs = Math.max(0, record.startedAt - record.createdAt);
      if (record.readinessMs === null && session.kind === 'recording') {
        record.readinessMs = record.startupMs;
      }
    }
    if (session.stoppingAt !== null && session.stoppingAt !== undefined) {
      record.stoppingAt = session.stoppingAt;
      record.finalizationMs = Math.max(0, this.now() - record.stoppingAt);
    }
    // `closed` is the registry's internal terminal marker; the diagnostic
    // state is the more useful finalized/failed/ended description set by the
    // terminal event.  Do not overwrite that description with `closed`.
    if (session.state === 'running') {
      record.state = session.kind === 'recording' ? 'recording' : 'live';
    } else if (session.state && session.state !== 'closed') {
      record.state = session.state;
    }
    const pids = new Set();
    for (const id of session.knownProcessIds || []) {
      if (Number.isInteger(id) && id > 0) pids.add(id);
    }
    if (session.process && Number.isInteger(session.process.pid) && session.process.pid > 0) {
      pids.add(session.process.pid);
    }
    for (const id of session.childGroups || []) {
      if (Number.isInteger(id) && id > 0) pids.add(id);
    }
    record.processIds = [...pids].sort((a, b) => a - b);
    record.primaryPid =
      session.process && Number.isInteger(session.process.pid) ? session.process.pid : record.primaryPid;

    const transports = {};
    for (const [name, transport] of Object.entries(session.media || {})) {
      if (!transport || typeof transport.getStats !== 'function') continue;
      try {
        transports[name] = clone(transport.getStats());
      } catch {
        /* a transport in the middle of teardown is not a diagnostics failure */
      }
    }
    record.transports = transports;
    this._aggregateTransports(record);
    record.updatedAt = this.now();
    return record;
  }

  registerSession(session, { rendererPid = null } = {}) {
    const record = this._refresh(session);
    if (Number.isInteger(rendererPid) && rendererPid > 0) record.rendererPid = rendererPid;
    return this.snapshot(record.sessionId);
  }

  _addError(record, message, at = this.now()) {
    const text = String(message || '').trim();
    if (!text) return;
    const last = record.ffmpegErrors[record.ffmpegErrors.length - 1];
    if (last && last.message === text) return;
    record.ffmpegErrors.push({ at, message: text.slice(0, 2000) });
    if (record.ffmpegErrors.length > this.maxErrors) record.ffmpegErrors.shift();
  }

  /** Observe an event on the active registry path before it reaches IPC. */
  observeEvent(session, channel, payload) {
    const record = this._refresh(session);
    const now = this.now();
    if (channel === 'stream-state' && payload && typeof payload === 'object') {
      record.state = payload.state || record.state;
      if (payload.engine && !record.engine) record.engine = String(payload.engine);
      if (payload.state === 'live' && record.firstLiveAt === null) {
        record.firstLiveAt = now;
        record.readinessMs = Math.max(0, now - record.createdAt);
      }
      if (payload.error) this._addError(record, payload.error, now);
    } else if (channel === 'stream-stats' && payload && typeof payload === 'object') {
      const numeric = {};
      for (const key of NUMERIC_STATS) {
        if (typeof payload[key] === 'number' && Number.isFinite(payload[key])) numeric[key] = payload[key];
      }
      record.encoderStats = { ...record.encoderStats, ...numeric };
      if (numeric.frames !== undefined) record.frames = numeric.frames;
      if (numeric.fps !== undefined) record.fps = numeric.fps;
      if (numeric.bitrateKbps !== undefined) record.bitrateKbps = numeric.bitrateKbps;
      if (numeric.dropped !== undefined) record.ffmpegDroppedFrames = numeric.dropped;
      if (record.firstLiveAt === null) {
        record.firstLiveAt = now;
        record.readinessMs = Math.max(0, now - record.createdAt);
      }
    } else if (channel === 'stream-log' && typeof payload === 'string') {
      if (FFMPEG_ERROR_PATTERN.test(payload)) this._addError(record, payload, now);
    } else if (channel === 'recording-ended' && payload && typeof payload === 'object') {
      const success = payload.success !== false && !payload.error;
      record.recordingFinalization = {
        status: success ? 'finalized' : 'failed',
        success,
        filePath: payload.filePath || null,
        error: payload.error || null,
        code: payload.code === undefined ? null : payload.code,
        finalizedAt: now,
        durationMs: record.startedAt === null ? null : Math.max(0, now - record.startedAt),
        finalizationMs:
          record.stoppingAt === null ? null : Math.max(0, now - record.stoppingAt)
      };
      record.finalizedAt = now;
      record.state = success ? 'finalized' : 'failed';
      if (payload.error) this._addError(record, payload.error, now);
    } else if (channel === 'stream-ended' || channel === 'stream-state') {
      if (payload && typeof payload === 'object' && (payload.state === 'ended' || payload.state === 'error')) {
        record.finalizedAt = now;
      }
    }
    record.updatedAt = now;
    this._aggregateTransports(record);
    if (channel === 'stream-stats' && payload && typeof payload === 'object') {
      return { ...payload, diagnostics: this.snapshot(record.sessionId) };
    }
    return payload;
  }

  /** Record renderer-side WebCodecsStats and MediaTransportSender telemetry. */
  observeRendererReport(session, report) {
    if (!report || typeof report !== 'object') return this.snapshot(session.id);
    const record = this._refresh(session);
    if (report.engine) record.engine = String(report.engine);
    if (typeof report.codec === 'string' && report.codec) record.codec = report.codec;
    if (typeof report.audioCodec === 'string' && report.audioCodec) record.audioCodec = report.audioCodec;
    if (typeof report.mimeType === 'string' && report.mimeType) record.mimeType = report.mimeType;

    const stats = report.webcodecs;
    if (stats && typeof stats === 'object') {
      record.encoderQueueSize = numberOr(stats.queueSize);
      record.audioEncoderQueueSize = numberOr(stats.audioQueueSize);
      record.framesEncoded = numberOr(stats.framesEncoded);
      record.fps = numberOr(stats.fps, record.fps);
      record.framesDropped = numberOr(stats.framesDropped);
      record.audioDropped = numberOr(stats.audioDropped);
      record.audioDriftMs = numberOr(stats.audioDriftMs);
      record.audioPeakDriftMs = numberOr(stats.audioPeakDriftMs);
      record.audioRate = numberOr(stats.audioRate, 1);
      record.audioDiscontinuities = numberOr(stats.audioDiscontinuities);
      record.avSyncOffsetMs = numberOr(stats.avSyncOffsetMs);
      record.avSyncPeakOffsetMs = numberOr(stats.avSyncPeakOffsetMs);
      record.videoRecoveries = numberOr(stats.videoRecoveries);
      record.audioRecoveries = numberOr(stats.audioRecoveries);
      if (typeof stats.videoCodec === 'string' && stats.videoCodec) record.codec = stats.videoCodec;
      if (typeof stats.audioCodec === 'string' && stats.audioCodec) record.audioCodec = stats.audioCodec;
      if (typeof stats.mimeType === 'string' && stats.mimeType) record.mimeType = stats.mimeType;
    }

    if (report.transports && typeof report.transports === 'object') {
      const next = {};
      for (const [name, transport] of Object.entries(report.transports)) {
        if (!transport || typeof transport !== 'object') continue;
        next[name] = clone(transport);
      }
      record.rendererTransports = next;
    }
    record.updatedAt = this.now();
    this._aggregateTransports(record);
    return this.snapshot(record.sessionId);
  }

  /** Record the encoder actually selected by the main process or native engine. */
  observeConfig(session, config) {
    if (!config || typeof config !== 'object') return this.snapshot(session.id);
    const record = this._refresh(session);
    if (typeof config.engine === 'string' && config.engine) record.engine = config.engine;
    if (typeof config.codec === 'string' && config.codec) record.codec = config.codec;
    if (typeof config.audioCodec === 'string' && config.audioCodec) record.audioCodec = config.audioCodec;
    if (typeof config.mimeType === 'string' && config.mimeType) record.mimeType = config.mimeType;
    record.updatedAt = this.now();
    return this.snapshot(record.sessionId);
  }

  /** Called by the registry after finalization; also catches failed startups. */
  observeFinalized(session, info = {}) {
    const record = this._refresh(session);
    const now = this.now();
    const error = (session.error || info.error || '').toString().trim();
    record.finalizedAt = now;
    if (record.stoppingAt !== null) record.finalizationMs = Math.max(0, now - record.stoppingAt);
    if (error) this._addError(record, error, now);
    if (session.kind === 'recording') {
      const success = !error && !session.forceKillTimedOut;
      record.recordingFinalization = {
        ...(record.recordingFinalization || {}),
        status: success ? 'finalized' : 'failed',
        success,
        filePath:
          (record.recordingFinalization && record.recordingFinalization.filePath) ||
          session.meta.filePath ||
          null,
        error: error || null,
        finalizedAt: now,
        durationMs:
          record.startedAt === null ? null : Math.max(0, now - record.startedAt),
        finalizationMs:
          record.stoppingAt === null ? null : Math.max(0, now - record.stoppingAt)
      };
    }
    record.state = error ? 'failed' : session.kind === 'recording' ? 'finalized' : 'ended';
    record.updatedAt = now;
    return this.snapshot(record.sessionId);
  }

  snapshot(sessionId) {
    const record = this.records.get(String(sessionId));
    if (!record) return null;
    if (record._session) this._refresh(record._session);
    return clone({
      ...record,
      transports: record.transports,
      rendererTransports: record.rendererTransports,
      ffmpegErrors: record.ffmpegErrors,
      encoderStats: record.encoderStats,
      recordingFinalization: record.recordingFinalization,
      processIds: record.processIds,
      droppedFrames: numberOr(record.framesDropped) + numberOr(record.ffmpegDroppedFrames),
      droppedAudioFrames: numberOr(record.audioDropped)
    });
  }

  list() {
    return this.order
      .map((id) => this.snapshot(id))
      .filter(Boolean)
      .sort((a, b) => (b.createdAt || 0) - (a.createdAt || 0));
  }

  clear() {
    this.records.clear();
    this.order = [];
  }
}

module.exports = { BroadcastDiagnostics };
