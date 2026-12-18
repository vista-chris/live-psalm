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

const MAX_FRAME_WIDTH = 1920;
const MAX_FEED_FPS = 30;
const JPEG_QUALITY = 0.75;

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
  private busy = false;
  private seq = 0;
  private options: ProgramFeedOptions | null = null;
  private demandListener: ((active: boolean) => void) | null = null;
  private active = false;

  start(options: ProgramFeedOptions) {
    this.stop();
    if (!this.ipc) return;
    this.options = options;
    this.demandListener = (active: boolean) => this.setDemand(Boolean(active));
    this.ipc.on('program-feed-demand', this.demandListener);
    // A consumer may already be waiting (it subscribed before this window was
    // ready), so ask for the current state instead of waiting for a change.
    void this.ipc
      .invoke('program-feed-status')
      .then((status: { demand?: boolean } | null) => this.setDemand(Boolean(status?.demand)))
      .catch(() => {});
  }

  stop() {
    this.setDemand(false);
    if (this.ipc && this.demandListener) {
      this.ipc.removeListener('program-feed-demand', this.demandListener);
    }
    this.demandListener = null;
    this.options = null;
  }

  private setDemand(active: boolean) {
    if (active === this.active) return;
    this.active = active;
    this.options?.onDemandChange?.(active);
    if (active) this.beginPublishing();
    else this.stopPublishing();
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
    if (!ipc || this.busy || !canvas || canvas.width <= 0 || canvas.height <= 0) return;
    const context = this.ensureScratch(canvas);
    if (!context) return;
    this.busy = true;
    try {
      context.drawImage(canvas, 0, 0, this.scratch!.width, this.scratch!.height);
      this.scratch!.toBlob(
        blob => {
          if (!blob) {
            this.busy = false;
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
              this.busy = false;
            });
        },
        'image/jpeg',
        JPEG_QUALITY
      );
    } catch {
      this.busy = false;
    }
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
