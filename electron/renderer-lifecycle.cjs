'use strict';

/**
 * Main-process renderer ownership guards used by electron/main.cjs.
 *
 * Kept as a pure EventEmitter helper so the actual wiring can be exercised by
 * tests without an Electron GUI: renderer destruction, main-frame reload and a
 * renderer process crash all release the broadcasts and NDI receivers owned by
 * that webContents. Crashes are reloaded at most twice per minute.
 */
function attachRendererLifecycle({
  app,
  broadcastSessions,
  releaseNdiOwner = null,
  logger = console,
  now = () => Date.now()
}) {
  const crashTimes = new Map();

  app.on('web-contents-created', (_event, contents) => {
    const ownerId = contents.id;
    const stopOwnedSessions = (reason) => {
      try {
        if (releaseNdiOwner) releaseNdiOwner(ownerId);
      } catch (error) {
        logger.warn?.(
          `[ndi] failed to release receivers for renderer ${ownerId}: ${
            error && error.message ? error.message : String(error)
          }`
        );
      }
      void broadcastSessions.stopForOwner(ownerId, reason).catch((error) => {
        logger.warn?.(
          `[broadcast] failed to stop sessions for renderer ${ownerId}: ${
            error && error.message ? error.message : String(error)
          }`
        );
      });
    };

    contents.on('destroyed', () => stopOwnedSessions('renderer-destroyed'));
    contents.on('did-start-navigation', (_event, _url, isInPlace, isMainFrame) => {
      // A main-frame reload/navigation is a new renderer document. Do not let
      // the old document's encoder keep running or deliver events into it.
      if (isMainFrame && !isInPlace) stopOwnedSessions('renderer-navigation');
    });
    contents.on('render-process-gone', (_event, details) => {
      stopOwnedSessions('renderer-gone');
      if (details?.reason === 'clean-exit') return;
      const at = now();
      const recent = (crashTimes.get(ownerId) || []).filter((time) => at - time < 60_000);
      recent.push(at);
      crashTimes.set(ownerId, recent);
      logger.error?.(
        `[renderer] crashed (${details?.reason}); recovery attempt ${recent.length}`
      );
      if (recent.length <= 2 && !contents.isDestroyed()) {
        try {
          contents.reload();
        } catch (error) {
          logger.error?.(`[renderer] reload failed: ${error.message}`);
        }
      }
    });
  });

  return {
    crashCount(ownerId) {
      return (crashTimes.get(ownerId) || []).length;
    }
  };
}

module.exports = { attachRendererLifecycle };
