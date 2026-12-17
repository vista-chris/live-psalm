import { describe, expect, it, vi } from 'vitest';
import { BroadcastManager } from '../src/services/broadcastManager';

describe('BroadcastManager encoder error routing', () => {
  it('forwards recoverable encoder errors without ending the session', () => {
    const onInfo = vi.fn();
    const onRecoverableError = vi.fn();
    const onFatalError = vi.fn();
    const manager = new BroadcastManager({ onInfo, onRecoverableError, onFatalError });
    const error = {
      message: 'Video encoder stopped: hardware reset',
      stage: 'video' as const,
      recoverable: true,
      fatal: false
    };

    manager.reportEncoderError(error);

    expect(onInfo).toHaveBeenCalledWith(expect.stringContaining('hardware reset'));
    expect(onRecoverableError).toHaveBeenCalledWith(error);
    expect(onFatalError).not.toHaveBeenCalled();
    expect(manager.recentErrors).toEqual([error]);
  });

  it('fatal encoder errors stop the entire session only once per session', () => {
    const onFatalError = vi.fn();
    const manager = new BroadcastManager({ onFatalError });
    const fatal = {
      message: 'Video encoder recovery attempts were exhausted.',
      stage: 'video' as const,
      recoverable: false,
      fatal: true
    };

    manager.reportEncoderError(fatal);
    manager.reportEncoderError(fatal);
    expect(onFatalError).toHaveBeenCalledTimes(1);
    expect(manager.fatalErrorHandled).toBe(true);

    manager.beginSession();
    expect(manager.fatalErrorHandled).toBe(false);
    manager.reportEncoderError(fatal);
    expect(onFatalError).toHaveBeenCalledTimes(2);
  });

  it('treats an unrecoverable media-transport failure as a fatal pipeline error', () => {
    const onFatalError = vi.fn();
    const manager = new BroadcastManager({ onFatalError });

    manager.reportTransportError('WebCodecs MPEG-TS queue overflow');

    expect(onFatalError).toHaveBeenCalledWith(
      expect.objectContaining({
        stage: 'pipeline',
        recoverable: false,
        fatal: true,
        message: 'WebCodecs MPEG-TS queue overflow'
      })
    );
  });
});
