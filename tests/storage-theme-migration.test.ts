import { afterEach, describe, expect, it } from 'vitest';
import { DEFAULT_THEMES, StorageService } from '../src/services/storage';
import type { Theme } from '../src/types/presentation';

const originalLocalStorage = globalThis.localStorage;

afterEach(() => {
  if (originalLocalStorage) {
    Object.defineProperty(globalThis, 'localStorage', {
      value: originalLocalStorage,
      configurable: true
    });
  } else {
    delete (globalThis as { localStorage?: unknown }).localStorage;
  }
});

describe('per-theme slide-settings migration', () => {
  it('moves old global Bible/song overrides onto the applied theme only', () => {
    const store = new Map<string, string>();
    const first: Theme = { ...DEFAULT_THEMES[0], id: 'theme-one' };
    const second: Theme = { ...DEFAULT_THEMES[1], id: 'theme-two' };
    store.set(
      'live_psalms_data_v1',
      JSON.stringify({
        playlist: [],
        songs: [],
        themes: [first, second],
        media: [],
        activeThemeId: 'theme-one',
        bibleOverrides: { textColor: '#ff0000', scrimOpacity: 0.1 },
        songOverrides: { italic: true, fontFamily: 'Cinzel' }
      })
    );
    Object.defineProperty(globalThis, 'localStorage', {
      value: {
        getItem: (key: string) => store.get(key) ?? null,
        setItem: (key: string, value: string) => void store.set(key, String(value)),
        removeItem: (key: string) => void store.delete(key)
      },
      configurable: true
    });

    const saved = StorageService.getSavedData();
    expect(saved.themeSlideOverrides?.['theme-one']?.bible).toEqual({
      textColor: '#ff0000',
      scrimOpacity: 0.1
    });
    expect(saved.themeSlideOverrides?.['theme-one']?.songs).toEqual({
      italic: true,
      fontFamily: 'Cinzel'
    });
    expect(saved.themeSlideOverrides?.['theme-two']).toBeUndefined();
    expect('bibleOverrides' in saved).toBe(false);
    expect('songOverrides' in saved).toBe(false);
  });

  it('keeps already-separated per-theme settings intact', () => {
    const store = new Map<string, string>();
    const first: Theme = { ...DEFAULT_THEMES[0], id: 'theme-one' };
    const second: Theme = { ...DEFAULT_THEMES[1], id: 'theme-two' };
    const overrides = {
      'theme-one': { bible: { scrimOpacity: 0.2 } },
      'theme-two': { songs: { textColor: '#00ff00' } }
    };
    store.set(
      'live_psalms_data_v1',
      JSON.stringify({
        playlist: [],
        songs: [],
        themes: [first, second],
        media: [],
        activeThemeId: 'theme-one',
        themeSlideOverrides: overrides
      })
    );
    Object.defineProperty(globalThis, 'localStorage', {
      value: {
        getItem: (key: string) => store.get(key) ?? null,
        setItem: (key: string, value: string) => void store.set(key, String(value)),
        removeItem: (key: string) => void store.delete(key)
      },
      configurable: true
    });

    expect(StorageService.getSavedData().themeSlideOverrides).toEqual(overrides);
  });

  it('retires the old shared Bible background and restores themes overwritten by every-slide images', () => {
    const store = new Map<string, string>();
    const [modern, classic] = DEFAULT_THEMES;
    const legacyBibleBackground =
      'https://images.unsplash.com/photo-1518837695005-2083093ee35b?auto=format&fit=crop&w=1920&q=80';
    const stampedSlide = {
      id: 'scripture',
      content: 'In the beginning',
      sectionLabel: 'Scripture',
      backgroundUrl: legacyBibleBackground,
      backgroundType: 'image'
    };
    const ownSlideBackground = {
      id: 'song',
      content: 'Amazing grace',
      sectionLabel: 'Verse 1',
      backgroundUrl: legacyBibleBackground,
      backgroundType: 'image'
    };
    store.set(
      'live_psalms_data_v1',
      JSON.stringify({
        playlist: [{ id: 'item', title: 'Test', type: 'bible', slides: [stampedSlide, ownSlideBackground] }],
        songs: [],
        themes: [
          { ...modern, backgroundUrl: 'blob:shared-image', backgroundAssetId: 'shared-image' },
          { ...classic, backgroundUrl: 'blob:shared-image', backgroundAssetId: 'shared-image' }
        ],
        media: [],
        activeThemeId: modern.id
      })
    );
    Object.defineProperty(globalThis, 'localStorage', {
      value: {
        getItem: (key: string) => store.get(key) ?? null,
        setItem: (key: string, value: string) => void store.set(key, String(value)),
        removeItem: (key: string) => void store.delete(key)
      },
      configurable: true
    });

    const saved = StorageService.getSavedData();
    expect(saved.playlist[0].slides[0].backgroundUrl).toBeUndefined();
    // Only the old Scripture stamping is retired. A normal slide with the
    // same URL remains valid service background data.
    expect(saved.playlist[0].slides[1].backgroundUrl).toBe(legacyBibleBackground);
    expect(saved.themes.find(theme => theme.id === modern.id)?.backgroundUrl).toBe(modern.backgroundUrl);
    expect(saved.themes.find(theme => theme.id === classic.id)?.backgroundUrl).toBe(classic.backgroundUrl);
    expect(store.get('live_psalms_visual_scope_v5')).toBe('1');
  });
});
