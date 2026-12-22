'use strict';

/**
 * Audience and LED both switch to the whole shared program feed when the
 * "Show livestream to audience" setting is enabled. It is never an overlay.
 */
function programMirrorEnabledForOutput(outputType, mirrorProgram) {
  return (outputType === 'audience' || outputType === 'led') && Boolean(mirrorProgram);
}

function programMirrorFeedQuery(outputType, mirrorProgram) {
  return programMirrorEnabledForOutput(outputType, mirrorProgram) ? { feed: '1' } : null;
}

module.exports = { programMirrorEnabledForOutput, programMirrorFeedQuery };
