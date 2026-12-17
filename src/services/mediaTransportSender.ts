/**
 * Renderer-side bounded packet sender for the broadcast media path.
 *
 * Only one IPC invoke is in flight per lane, so main-process acknowledgements
 * provide real backpressure: the next packet is not sent until the previous
 * one has been written to the encoder/socket (or the stream has drained).
 *
 * Video lanes allow controlled loss under congestion: queued non-keyframes are
 * discarded until a keyframe (IDR) is available, then normal frames resume.
 * WebM/audio lanes never silently drop bytes; overflow stops the lane and
 * reports an explicit error.
 */

export type MediaTransportMode = 'bytes' | 'video' | 'audio';

export interface MediaTransportAck {
  accepted?: boolean;
  dropped?: boolean;
  needKeyframe?: boolean;
  sequence?: number;
  key?: boolean;
}

export interface MediaTransportSenderStats {
  packetsEnqueued: number;
  packetsSent: number;
  bytesSent: number;
  packetsDropped: number;
  bytesDropped: number;
  keyframes: number;
  recoveries: number;
  queuedPackets: number;
  queuedBytes: number;
  maxQueuedBytes: number;
  maxQueuedPackets: number;
  awaitingKeyframe: boolean;
  failed: string | null;
  lastLatencyMs: number;
  averageLatencyMs: number;
  maxLatencyMs: number;
  latencySamples: number;
}

/** Presentation timing carried alongside a timestamped WebCodecs packet. */
export interface MediaPacketTiming {
  timestampUs: number;
  durationUs: number;
}

export interface MediaTransportSenderOptions {
  label: string;
  channel: string;
  mode: MediaTransportMode;
  invoke: (channel: string, ...args: any[]) => Promise<any>;
  maxQueuedBytes: number;
  maxQueuedPackets?: number;
  onError: (message: string) => void;
  onInfo?: (message: string) => void;
  onKeyframeNeeded?: () => void;
}

interface QueuedPacket {
  bytes: Uint8Array;
  size: number;
  key: boolean;
  timing?: MediaPacketTiming;
  queuedAt: number;
}

interface FlushWaiter {
  resolve: () => void;
  reject: (error: Error) => void;
  timer: ReturnType<typeof setTimeout> | null;
}

export class MediaTransportSender {
  private readonly options: MediaTransportSenderOptions & { maxQueuedPackets: number };
  private queue: QueuedPacket[] = [];
  private queuedBytes = 0;
  private inFlight: QueuedPacket | null = null;
  private sending = false;
  private closed = false;
  private failed: string | null = null;
  private awaitingKeyframe = false;
  private flushWaiters = new Set<FlushWaiter>();
  private stats = {
    packetsEnqueued: 0,
    packetsSent: 0,
    bytesSent: 0,
    packetsDropped: 0,
    bytesDropped: 0,
    keyframes: 0,
    recoveries: 0,
    maxQueuedBytes: 0,
    maxQueuedPackets: 0,
    lastLatencyMs: 0,
    maxLatencyMs: 0,
    latencySamples: 0,
    latencyTotalMs: 0
  };

  constructor(options: MediaTransportSenderOptions) {
    this.options = {
      ...options,
      maxQueuedBytes: Math.max(1, Math.floor(options.maxQueuedBytes) || 1),
      maxQueuedPackets: Math.max(1, Math.floor(options.maxQueuedPackets || 2048))
    };
  }

  enqueue(bytes: Uint8Array, key = false, timing?: MediaPacketTiming) {
    if (this.closed || this.failed || bytes.byteLength === 0) return;
    const size = bytes.byteLength;
    const video = this.options.mode === 'video';
    const isKey = video && key === true;
    const normalizedTiming =
      timing && Number.isFinite(timing.timestampUs)
        ? {
            timestampUs: Math.max(0, Math.round(timing.timestampUs)),
            durationUs: Math.max(0, Math.round(timing.durationUs || 0))
          }
        : undefined;
    this.stats.packetsEnqueued += 1;

    if (video && this.awaitingKeyframe && !isKey) {
      this.recordDrop(size);
      return;
    }

    if (this.wouldOverflow(size)) {
      if (!video) {
        this.fail(
          `${this.options.label} queue overflow (${this.queuedBytes + size} bytes queued, ` +
            `limit ${this.options.maxQueuedBytes}). Media cannot be dropped safely.`
        );
        return;
      }
      if (size > this.options.maxQueuedBytes) {
        this.fail(
          `${this.options.label} keyframe is ${size} bytes, above the ` +
            `${this.options.maxQueuedBytes} byte queue limit.`
        );
        return;
      }
      this.enterVideoRecovery(
        `${this.options.label} queue exceeded ${Math.round(this.options.maxQueuedBytes / 1024)} KiB; ` +
          'dropping until the next keyframe.'
      );
      if (!isKey) {
        this.recordDrop(size);
        return;
      }
    }

    this.queue.push({
      bytes,
      size,
      key: isKey,
      timing: normalizedTiming,
      queuedAt: Date.now()
    });
    this.queuedBytes += size;
    this.stats.maxQueuedBytes = Math.max(this.stats.maxQueuedBytes, this.queuedBytes);
    this.stats.maxQueuedPackets = Math.max(this.stats.maxQueuedPackets, this.queue.length);
    if (video && isKey) this.awaitingKeyframe = false;
    this.pump();
  }

  private wouldOverflow(size: number) {
    return (
      size > this.options.maxQueuedBytes ||
      this.queuedBytes + size > this.options.maxQueuedBytes ||
      this.queue.length >= this.options.maxQueuedPackets
    );
  }

  private enterVideoRecovery(message: string) {
    if (this.awaitingKeyframe) return;
    this.awaitingKeyframe = true;
    this.stats.recoveries += 1;
    const queued = this.queue;
    this.queue = [];
    this.queuedBytes = 0;
    for (const packet of queued) this.recordDrop(packet.size);
    this.options.onInfo?.(message);
    this.options.onKeyframeNeeded?.();
  }

  private recordDrop(size: number) {
    this.stats.packetsDropped += 1;
    this.stats.bytesDropped += size;
  }

  private pump() {
    if (this.closed || this.failed || this.sending || this.queue.length === 0) return;
    const packet = this.queue.shift()!;
    this.queuedBytes -= packet.size;
    this.inFlight = packet;
    this.sending = true;

    let result: Promise<any>;
    try {
      if (this.options.mode === 'video') {
        result = packet.timing
          ? this.options.invoke(this.options.channel, packet.bytes, packet.key, packet.timing)
          : this.options.invoke(this.options.channel, packet.bytes, packet.key);
      } else {
        result = packet.timing
          ? this.options.invoke(this.options.channel, packet.bytes, packet.timing)
          : this.options.invoke(this.options.channel, packet.bytes);
      }
    } catch (error) {
      this.handleInvokeFailure(error);
      return;
    }

    Promise.resolve(result).then(
      (ack: MediaTransportAck | undefined) => this.handleAck(packet, ack || {}),
      (error) => this.handleInvokeFailure(error)
    );
  }

  private handleAck(packet: QueuedPacket, ack: MediaTransportAck) {
    this.sending = false;
    this.inFlight = null;
    if (this.failed || this.closed) {
      this.maybeResolveIdle();
      return;
    }

    if (ack.dropped || ack.needKeyframe) {
      if (this.options.mode !== 'video') {
        this.fail(`${this.options.label} receiver rejected a packet that cannot be dropped.`);
        return;
      }
      this.recordDrop(packet.size);
      this.enterVideoRecovery(
        `${this.options.label} receiver is congested; dropping until the next keyframe.`
      );
      this.maybeResolveIdle();
      return;
    }
    if (ack.accepted === false) {
      this.fail(`${this.options.label} packet was not accepted by the receiver.`);
      return;
    }

    this.stats.packetsSent += 1;
    this.stats.bytesSent += packet.size;
    if (packet.key) this.stats.keyframes += 1;
    const latency = Math.max(0, Date.now() - packet.queuedAt);
    this.stats.lastLatencyMs = latency;
    this.stats.maxLatencyMs = Math.max(this.stats.maxLatencyMs, latency);
    this.stats.latencySamples += 1;
    this.stats.latencyTotalMs += latency;
    this.pump();
    this.maybeResolveIdle();
  }

  private handleInvokeFailure(error: unknown) {
    this.sending = false;
    this.inFlight = null;
    const message = error instanceof Error ? error.message : String(error);
    this.fail(`${this.options.label}: ${message}`);
  }

  private fail(message: string) {
    if (this.failed) return;
    this.failed = message;
    this.queue = [];
    this.queuedBytes = 0;
    for (const waiter of [...this.flushWaiters]) {
      if (waiter.timer) clearTimeout(waiter.timer);
      this.flushWaiters.delete(waiter);
      waiter.reject(new Error(message));
    }
    try {
      this.options.onError(message);
    } catch {
      /* the owner handles stopping the stream */
    }
  }

  flush(timeoutMs = 5000): Promise<void> {
    if (this.failed) return Promise.reject(new Error(this.failed));
    if (this.queue.length === 0 && !this.sending) return Promise.resolve();
    return new Promise((resolve, reject) => {
      const waiter: FlushWaiter = { resolve, reject, timer: null };
      waiter.timer = setTimeout(() => {
        this.flushWaiters.delete(waiter);
        reject(
          new Error(
            `${this.options.label} did not flush within ${Math.max(0, Number(timeoutMs) || 0)} ms.`
          )
        );
      }, Math.max(0, Number(timeoutMs) || 0));
      this.flushWaiters.add(waiter);
    });
  }

  private maybeResolveIdle() {
    if (this.failed || this.queue.length > 0 || this.sending) return;
    for (const waiter of [...this.flushWaiters]) {
      if (waiter.timer) clearTimeout(waiter.timer);
      this.flushWaiters.delete(waiter);
      waiter.resolve();
    }
  }

  close({ discard = false } = {}) {
    if (this.closed) return;
    this.closed = true;
    if (discard) {
      for (const packet of this.queue) this.recordDrop(packet.size);
      this.queue = [];
      this.queuedBytes = 0;
      for (const waiter of [...this.flushWaiters]) {
        if (waiter.timer) clearTimeout(waiter.timer);
        this.flushWaiters.delete(waiter);
        waiter.reject(new Error(`${this.options.label} transport was closed.`));
      }
    }
  }

  getStats(): MediaTransportSenderStats {
    const { latencyTotalMs, ...stats } = this.stats;
    return {
      ...stats,
      queuedPackets: this.queue.length,
      queuedBytes: this.queuedBytes,
      awaitingKeyframe: this.awaitingKeyframe,
      failed: this.failed,
      averageLatencyMs:
        stats.latencySamples > 0 ? latencyTotalMs / stats.latencySamples : 0
    };
  }
}

/** Serializes MediaRecorder blob conversion so final chunks keep their order. */
export class RecorderPacketPump {
  private chain: Promise<void> = Promise.resolve();
  private failure: Error | null = null;

  constructor(private readonly sender: MediaTransportSender) {}

  handle(data: Blob | null | undefined) {
    if (!data || data.size === 0) return;
    this.chain = this.chain
      .then(async () => {
        const bytes = new Uint8Array(await data.arrayBuffer());
        this.sender.enqueue(bytes);
      })
      .catch((error) => {
        this.failure = error instanceof Error ? error : new Error(String(error));
      });
  }

  async flush(): Promise<void> {
    await this.chain;
    if (this.failure) throw this.failure;
  }
}

/** Resolves after MediaRecorder emits its final `stop` event (or times out). */
export function stopMediaRecorder(recorder: MediaRecorder, timeoutMs = 2000): Promise<void> {
  if (recorder.state === 'inactive') return Promise.resolve();
  return new Promise((resolve) => {
    let settled = false;
    const finish = () => {
      if (settled) return;
      settled = true;
      clearTimeout(timer);
      resolve();
    };
    const timer = setTimeout(finish, Math.max(0, Number(timeoutMs) || 0));
    try {
      recorder.addEventListener('stop', finish, { once: true });
    } catch {
      /* fall back to the timeout */
    }
    try {
      recorder.stop();
    } catch {
      finish();
    }
  });
}
