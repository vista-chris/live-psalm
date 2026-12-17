import { EventEmitter } from 'node:events';
import { createRequire } from 'node:module';
import { describe, expect, it, vi } from 'vitest';

const require = createRequire(import.meta.url);
const { attachRendererLifecycle } = require('../electron/renderer-lifecycle.cjs');

function setup() {
  const app = new EventEmitter();
  const stopForOwner = vi.fn(async () => ({ success: true }));
  const releaseNdiOwner = vi.fn();
  let time = 1_000_000;
  const warnings: string[] = [];
  const helper = attachRendererLifecycle({
    app,
    broadcastSessions: { stopForOwner },
    releaseNdiOwner,
    logger: { warn: (message: string) => warnings.push(message), error: () => {} },
    now: () => time
  });
  const contents = Object.assign(new EventEmitter(), {
    id: 42,
    destroyed: false,
    reload: vi.fn(),
    isDestroyed() {
      return this.destroyed;
    }
  });
  app.emit('web-contents-created', {}, contents);
  return {
    app,
    contents,
    helper,
    stopForOwner,
    releaseNdiOwner,
    warnings,
    advance(ms: number) {
      time += ms;
    }
  };
}

describe('renderer lifecycle guards (actual main-process entry point)', () => {
  it('releases broadcasts and NDI on main-frame reload, but not in-place navigation', async () => {
    const { contents, stopForOwner, releaseNdiOwner } = setup();
    contents.emit('did-start-navigation', {}, 'app://index.html', true, true);
    expect(stopForOwner).not.toHaveBeenCalled();

    contents.emit('did-start-navigation', {}, 'app://index.html', false, true);
    expect(stopForOwner).toHaveBeenCalledWith(42, 'renderer-navigation');
    expect(releaseNdiOwner).toHaveBeenCalledWith(42);
    await Promise.resolve();
  });

  it('stops both media kinds and releases receivers when a renderer process crashes', async () => {
    const { contents, stopForOwner, releaseNdiOwner } = setup();
    contents.emit('render-process-gone', {}, { reason: 'crashed' });
    expect(stopForOwner).toHaveBeenCalledWith(42, 'renderer-gone');
    expect(releaseNdiOwner).toHaveBeenCalledWith(42);
    expect(contents.reload).toHaveBeenCalledTimes(1);
    await Promise.resolve();
  });

  it('reloads at most twice per minute and does not reload clean exits or destroyed contents', () => {
    const { contents, advance } = setup();
    contents.emit('render-process-gone', {}, { reason: 'crashed' });
    advance(1000);
    contents.emit('render-process-gone', {}, { reason: 'crashed' });
    advance(1000);
    contents.emit('render-process-gone', {}, { reason: 'crashed' });
    expect(contents.reload).toHaveBeenCalledTimes(2);
    advance(61_000);
    contents.emit('render-process-gone', {}, { reason: 'crashed' });
    expect(contents.reload).toHaveBeenCalledTimes(3);

    contents.emit('render-process-gone', {}, { reason: 'clean-exit' });
    contents.destroyed = true;
    contents.emit('render-process-gone', {}, { reason: 'crashed' });
    expect(contents.reload).toHaveBeenCalledTimes(3);
  });

  it('stops owned sessions and NDI receivers when the renderer document is destroyed', async () => {
    const { contents, stopForOwner, releaseNdiOwner } = setup();
    contents.emit('destroyed');
    expect(stopForOwner).toHaveBeenCalledWith(42, 'renderer-destroyed');
    expect(releaseNdiOwner).toHaveBeenCalledWith(42);
    await Promise.resolve();
  });
});
