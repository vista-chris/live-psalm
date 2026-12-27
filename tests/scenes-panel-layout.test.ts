import { describe, expect, it } from 'vitest';
import {
  SCENES_PANEL_DEFAULT_HEIGHT,
  SCENES_PANEL_HEIGHT_KEY,
  SCENES_PANEL_MAX_HEIGHT,
  SCENES_PANEL_MIN_HEIGHT,
  clampScenesPanelHeight,
  readScenesPanelHeight,
  saveScenesPanelHeight
} from '../src/scene/scenesPanelLayout';

describe('scenes panel sizing', () => {
  it('clamps heights to the usable range and handles viewport limits', () => {
    expect(SCENES_PANEL_DEFAULT_HEIGHT).toBeGreaterThanOrEqual(SCENES_PANEL_MIN_HEIGHT);
    expect(SCENES_PANEL_DEFAULT_HEIGHT).toBeLessThanOrEqual(SCENES_PANEL_MAX_HEIGHT);
    expect(clampScenesPanelHeight(250)).toBe(250);
    expect(clampScenesPanelHeight(-10)).toBe(SCENES_PANEL_MIN_HEIGHT);
    expect(clampScenesPanelHeight(9999)).toBe(SCENES_PANEL_MAX_HEIGHT);
    expect(clampScenesPanelHeight(500, 320)).toBe(320);
    expect(clampScenesPanelHeight(500, 10)).toBe(SCENES_PANEL_MIN_HEIGHT);
    expect(clampScenesPanelHeight(Number.NaN)).toBe(SCENES_PANEL_DEFAULT_HEIGHT);
    expect(clampScenesPanelHeight(210.6)).toBe(211);
  });

  it('persists and restores the chosen height', () => {
    const store = new Map<string, string>();
    const storage = {
      getItem: (key: string) => store.get(key) ?? null,
      setItem: (key: string, value: string) => void store.set(key, value)
    };
    saveScenesPanelHeight(418, storage);
    expect(store.get(SCENES_PANEL_HEIGHT_KEY)).toBe('418');
    expect(readScenesPanelHeight(storage)).toBe(418);
  });

  it('falls back to the default for missing, invalid or unavailable storage', () => {
    expect(readScenesPanelHeight({ getItem: () => null })).toBe(SCENES_PANEL_DEFAULT_HEIGHT);
    expect(readScenesPanelHeight({ getItem: () => 'not-a-number' })).toBe(
      SCENES_PANEL_DEFAULT_HEIGHT
    );
    expect(readScenesPanelHeight({ getItem: () => '9999' })).toBe(SCENES_PANEL_MAX_HEIGHT);
    expect(
      readScenesPanelHeight({
        getItem: () => {
          throw new Error('storage blocked');
        }
      })
    ).toBe(SCENES_PANEL_DEFAULT_HEIGHT);
    expect(() =>
      saveScenesPanelHeight(300, {
        setItem: () => {
          throw new Error('storage blocked');
        }
      })
    ).not.toThrow();
  });
});
