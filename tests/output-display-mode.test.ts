import { describe, expect, it } from 'vitest';
import {
  programMirrorEnabledForOutput,
  programMirrorFeedQuery
} from '../electron/output-display-mode.cjs';

describe('Audience / LED program mirror routing', () => {
  it('sends both Audience and LED to the whole program feed when mirroring is enabled', () => {
    for (const outputType of ['audience', 'led']) {
      expect(programMirrorEnabledForOutput(outputType, true)).toBe(true);
      expect(programMirrorFeedQuery(outputType, true)).toEqual({ feed: '1' });
    }
  });

  it('leaves independent Audience/LED rendering and Stage unchanged when mirroring is off', () => {
    for (const outputType of ['audience', 'led']) {
      expect(programMirrorEnabledForOutput(outputType, false)).toBe(false);
      expect(programMirrorFeedQuery(outputType, false)).toBeNull();
    }
    expect(programMirrorEnabledForOutput('stage', true)).toBe(false);
    expect(programMirrorFeedQuery('stage', true)).toBeNull();
    expect(programMirrorEnabledForOutput('multiview', true)).toBe(false);
    expect(programMirrorFeedQuery('multiview', true)).toBeNull();
  });
});
