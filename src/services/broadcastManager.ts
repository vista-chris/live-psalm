/**
 * BroadcastManager — the production-side owner of encoder health for the
 * WebCodecs path.
 *
 * WebCodecsStreamer handles transient encoder restarts itself, but every
 * failure is reported here with a stage and severity.  A recoverable error is
 * logged and the streamer is allowed to recreate its encoder.  A fatal error
 * (retries exhausted, or the media transport failing) must end the whole
 * broadcast session: StreamingModal's handler stops the main session with the
 * error text and the existing broadcast reconnect loop takes over.  Stopping
 * only the broken encoder would leave video, audio or FFmpeg in inconsistent
 * states.
 */

import type { WebCodecsEncoderError } from './webcodecsStreamer';

export interface BroadcastManagerOptions {
  onInfo?: (message: string) => void;
  onRecoverableError?: (error: WebCodecsEncoderError) => void;
  /** Stop (and let the renderer reconnect) the entire broadcast session. */
  onFatalError: (error: WebCodecsEncoderError) => void;
}

export class BroadcastManager {
  private errors: WebCodecsEncoderError[] = [];
  private fatalHandled = false;

  constructor(private readonly options: BroadcastManagerOptions) {}

  /** Call when a new broadcast session begins; clears the fatal latch. */
  beginSession(): void {
    this.errors = [];
    this.fatalHandled = false;
  }

  reportEncoderError(error: WebCodecsEncoderError): void {
    this.errors.push(error);
    if (this.errors.length > 50) this.errors.shift();
    this.options.onInfo?.(`WebCodecs ${error.stage}: ${error.message}`);
    if (error.fatal) {
      if (this.fatalHandled) return;
      this.fatalHandled = true;
      this.options.onFatalError(error);
      return;
    }
    this.options.onRecoverableError?.(error);
  }

  /** Fatal media-transport errors take the same whole-session path. */
  reportTransportError(message: string): void {
    this.reportEncoderError({
      message,
      stage: 'pipeline',
      recoverable: false,
      fatal: true
    });
  }

  get recentErrors(): WebCodecsEncoderError[] {
    return [...this.errors];
  }

  get fatalErrorHandled(): boolean {
    return this.fatalHandled;
  }
}
