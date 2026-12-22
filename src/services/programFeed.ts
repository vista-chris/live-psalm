/**
 * Program feed publisher.
 *
 * The control window owns the only program compositor.  When an output is
 * actually watching the feed, this service encodes that canvas to JPEG frames
 * and hands them to the main process, which fans them out.  With no consumer it
 * does nothing at all, so the feature costs nothing when unused.
 *
 * Frames follow the program canvas up to MAX_FRAME_WIDTH (1920): an output that
 * is itself 1080p gets the composite 1:1, and a 4K program is scaled down.  The
 * publisher skips a frame rather than queueing when encoding falls behind, so it
 * self-throttles instead of adding latency.
 */

import { getElectronIpc } from './electronBridge';

// 1600 keeps broadcast text crisp on the mirror while cutting JPEG work and
// IPC traffic substantially versus a 1080p encode every frame.
const MAX_FRAME_WIDTH = 1600;
const MAX_RAW_WIDTH = 1600;
const MAX_FEED_FPS = 30;
const MAX_JPEG_FPS = 30;
const JPEG_QUALITY = 0.72;

interface FeedDemand {
  raw: boolean;
  jpeg: boolean;
}

function normalizeDemand(value: unknown): FeedDemand {
  if (typeof value === 'boolean' || value === null || value === undefined) {
    return { raw: false, jpeg: Boolean(value) };
  }
  const demand = value as { raw?: unknown; jpeg?: unknown; demand?: unknown };
  return {
    raw: Boolean(demand.raw),
    jpeg: Boolean(demand.jpeg ?? demand.demand)
  };
}

export interface ProgramFeedOptions {
  /** Returns the canvas holding the composited program picture. */
  getCanvas: () => HTMLCanvasElement | null;
  /** Requested project frame rate; the feed is capped at MAX_FEED_FPS. */
  fps: number;
  /** Lets the host keep the compositor running while the feed is watched. */
  onDemandChange?: (active: boolean) => void;
}

export class ProgramFeedPublisher {
  private ipc = getElectronIpc();
  private timer: number | null = null;
  private scratch: HTMLCanvasElement | null = null;
  private scratchContext: CanvasRenderingContext2D | null = null;
  private rawScratch: HTMLCanvasElement | null = null;
  private rawContext: CanvasRenderingContext2D | null = null;
  private jpegBusy = false;
  private lastJpegAt = 0;
  private seq = 0;
  private options: ProgramFeedOptions | null = null;
  private demandListener: ((demand: unknown) => void) | null = null;
  private demand: FeedDemand = { raw: false, jpeg: false };
  private active = false;
  private lastPaintRevision = '';

  start(options: ProgramFeedOptions) {
    this.stop();
    if (!this.ipc) return;
    this.options = options;
    this.demandListener = (demand: unknown) => this.setDemand(demand);
    this.ipc.on('program-feed-demand', this.demandListener);
    // A consumer may already be waiting (it subscribed before this window was
    // ready), so ask for the current state instead of waiting for a change.
    void this.ipc
      .invoke('program-feed-status')
      .then((status: Record<string, unknown> | null) => this.setDemand(status))
      .catch(() => {});
  }

  stop() {
    this.setDemand({ raw: false, jpeg: false });
    if (this.ipc && this.demandListener) {
      this.ipc.removeListener('program-feed-demand', this.demandListener);
    }
    this.demandListener = null;
    this.options = null;
  }

  private setDemand(value: unknown) {
    this.demand = normalizeDemand(value);
    const active = this.demand.raw || this.demand.jpeg;
    if (active === this.active) return;
    this.active = active;
    this.lastPaintRevision = '';
    this.options?.onDemandChange?.(active);
    if (active) {
      this.lastJpegAt = 0;
      this.beginPublishing();
    } else {
      this.stopPublishing();
    }
  }

  private beginPublishing() {
    if (this.timer !== null || !this.options) return;
    const fps = Math.max(1, Math.min(MAX_FEED_FPS, Math.round(this.options.fps) || MAX_FEED_FPS));
    this.timer = window.setInterval(() => this.publishFrame(), Math.round(1000 / fps));
  }

  private stopPublishing() {
    if (this.timer !== null) {
      window.clearInterval(this.timer);
      this.timer = null;
    }
  }

  private publishFrame() {
    const ipc = this.ipc;
    const canvas = this.options?.getCanvas();
    if (!ipc || !canvas || canvas.width <= 0 || canvas.height <= 0) return;
    const paintRevision = canvas.dataset.paintRevision || '';
    if (paintRevision && paintRevision === this.lastPaintRevision) return;
    this.lastPaintRevision = paintRevision;
    if (this.demand.raw) this.publishRaw(canvas, ipc);
    if (!this.demand.jpeg || this.jpegBusy) return;
    const now = performance.now();
    if (now - this.lastJpegAt < 1000 / MAX_JPEG_FPS) return;
    this.lastJpegAt = now;
    this.publishJpeg(canvas, ipc);
  }

  /** Primary Electron output path: raw RGBA over IPC, no JPEG round trip. */
  private publishRaw(canvas: HTMLCanvasElement, ipc: NonNullable<typeof this.ipc>) {
    const context = this.ensureRawScratch(canvas);
    if (!context || !this.rawScratch) return;
    try {
      context.drawImage(canvas, 0, 0, this.rawScratch.width, this.rawScratch.height);
      const pixels = context.getImageData(0, 0, this.rawScratch.width, this.rawScratch.height).data;
      const bytes = new Uint8Array(pixels.buffer, pixels.byteOffset, pixels.byteLength);
      this.seq += 1;
      ipc.send('program-frame-raw', bytes, this.seq, this.rawScratch.width, this.rawScratch.height);
    } catch {
      /* a tainted/changing canvas can fail one frame; the next one retries */
    }
  }

  private publishJpeg(canvas: HTMLCanvasElement, ipc: NonNullable<typeof this.ipc>) {
    const context = this.ensureScratch(canvas);
    if (!context) return;
    this.jpegBusy = true;
    try {
      context.drawImage(canvas, 0, 0, this.scratch!.width, this.scratch!.height);
      this.scratch!.toBlob(
        blob => {
          if (!blob) {
            this.jpegBusy = false;
            return;
          }
          void blob
            .arrayBuffer()
            .then(buffer => {
              if (!this.active) return;
              this.seq += 1;
              ipc.send('program-frame', new Uint8Array(buffer), this.seq, this.scratch!.width, this.scratch!.height);
            })
            .catch(() => {})
            .finally(() => {
              this.jpegBusy = false;
            });
        },
        'image/jpeg',
        JPEG_QUALITY
      );
    } catch {
      this.jpegBusy = false;
    }
  }

  private ensureRawScratch(source: HTMLCanvasElement): CanvasRenderingContext2D | null {
    const scale = Math.min(1, MAX_RAW_WIDTH / source.width);
    const width = Math.max(2, Math.round(source.width * scale) & ~1);
    const height = Math.max(2, Math.round(source.height * scale) & ~1);
    if (!this.rawScratch) {
      this.rawScratch = document.createElement('canvas');
      // Readback-heavy: keep the scratch canvas CPU-backed so getImageData
      // does not repeatedly stall the GPU pipeline in the control window.
      this.rawContext = this.rawScratch.getContext('2d', {
        alpha: false,
        willReadFrequently: true
      });
    }
    if (!this.rawContext) return null;
    if (this.rawScratch.width !== width || this.rawScratch.height !== height) {
      this.rawScratch.width = width;
      this.rawScratch.height = height;
    }
    return this.rawContext;
  }

  private ensureScratch(source: HTMLCanvasElement): CanvasRenderingContext2D | null {
    const scale = Math.min(1, MAX_FRAME_WIDTH / source.width);
    const width = Math.max(2, Math.round(source.width * scale) & ~1);
    const height = Math.max(2, Math.round(source.height * scale) & ~1);
    if (!this.scratch) {
      this.scratch = document.createElement('canvas');
      this.scratchContext = this.scratch.getContext('2d', { alpha: false });
    }
    if (!this.scratchContext) return null;
    if (this.scratch.width !== width || this.scratch.height !== height) {
      this.scratch.width = width;
      this.scratch.height = height;
    }
    return this.scratchContext;
  }
}
