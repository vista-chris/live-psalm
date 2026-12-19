import { describe, expect, it } from 'vitest';
import type { Slide, Theme } from '../src/types/presentation';
import {
  isVideoBackground,
  rebindThemeSlideOverrides,
  resolveEffectiveBackground,
  themeBackgroundBlur
} from '../src/services/slideBackground';

const theme: Pick<Theme, 'backgroundUrl' | 'backgroundType'> = {
  backgroundUrl: 'blob:theme-image',
  backgroundType: 'image'
};

const slide = (overrides: Partial<Slide> = {}): Slide => ({
  id: 'slide-1',
  content: 'Amazing grace',
  sectionLabel: 'Verse 1',
  ...overrides
});

describe('slide background resolution', () => {
  it('does not mistake a blob image upload for a video', () => {
    expect(isVideoBackground('blob:uploaded-photo', 'image')).toBe(false);
    expect(isVideoBackground('blob:uploaded-photo')).toBe(false);
    expect(isVideoBackground('blob:uploaded-loop', 'video')).toBe(true);
    expect(isVideoBackground('https://cdn.example/loop.mp4?token=1')).toBe(true);
    expect(isVideoBackground('https://cdn.example/still.jpg')).toBe(false);
  });

  it('applies a selected-slide image even when broad video layers are active', () => {
    const resolved = resolveEffectiveBackground({
      slide: slide({ backgroundUrl: 'blob:slide-image', backgroundType: 'image' }),
      item: { url: 'https://cdn.example/item-loop.mp4', type: 'video' },
      global: { url: 'https://cdn.example/global-loop.mp4', type: 'video' },
      theme
    });
    expect(resolved).toMatchObject({
      url: 'blob:slide-image',
      isVideo: false,
      source: 'slide',
      isPureMedia: false
    });
  });

  it('honours an item image over the global layer and the theme default', () => {
    const resolved = resolveEffectiveBackground({
      slide: slide(),
      item: { url: 'blob:item-image', type: 'image' },
      global: { url: 'blob:global-image', type: 'image' },
      theme
    });
    expect(resolved).toMatchObject({ url: 'blob:item-image', isVideo: false, source: 'item' });
  });

  it('honours the every-slide layer over the theme background', () => {
    const resolved = resolveEffectiveBackground({
      slide: slide(),
      global: { url: 'blob:global-photo', type: 'image' },
      theme
    });
    expect(resolved).toMatchObject({ url: 'blob:global-photo', isVideo: false, source: 'global' });
  });

  it('uses the theme default background and kind when there is no service layer', () => {
    expect(resolveEffectiveBackground({ slide: slide(), theme })).toMatchObject({
      url: 'blob:theme-image',
      isVideo: false,
      source: 'theme',
      isPureMedia: false
    });
    expect(
      resolveEffectiveBackground({
        slide: slide(),
        theme: { backgroundUrl: 'blob:theme-loop', backgroundType: 'video' }
      })
    ).toMatchObject({ url: 'blob:theme-loop', isVideo: true, source: 'theme' });
  });

  it('keeps a textless media slide as pure foreground ahead of every other layer', () => {
    const resolved = resolveEffectiveBackground({
      slide: slide({ content: '', backgroundUrl: 'blob:foreground-photo', backgroundType: 'image' }),
      item: { url: 'blob:item-image', type: 'image' },
      global: { url: 'blob:global-image', type: 'image' },
      theme
    });
    expect(resolved).toMatchObject({ source: 'slide', isVideo: false, isPureMedia: true });
  });

  it('returns no background when neither the slide nor any layer has one', () => {
    expect(resolveEffectiveBackground({ slide: slide(), theme: {} })).toBeNull();
    expect(resolveEffectiveBackground({})).toBeNull();
  });

  it('does not apply theme background blur to a pure image/media foreground', () => {
    const pureImage = resolveEffectiveBackground({
      slide: slide({ content: '', backgroundUrl: 'blob:presented-image', backgroundType: 'image' }),
      theme
    });
    const pureVideo = resolveEffectiveBackground({
      slide: slide({ content: '', backgroundUrl: 'blob:presented-video', backgroundType: 'video' }),
      theme
    });
    expect(pureImage?.isPureMedia).toBe(true);
    expect(pureVideo?.isPureMedia).toBe(true);
    expect(themeBackgroundBlur({ blurAmount: 12 }, pureImage)).toBe(0);
    expect(themeBackgroundBlur({ blurAmount: 12 }, pureVideo)).toBe(0);

    // Decorative backgrounds behind text keep the theme blur, clamped to 0–40.
    const decorative = resolveEffectiveBackground({
      slide: slide({ content: 'Amazing grace', backgroundUrl: undefined }),
      theme
    });
    expect(decorative?.isPureMedia).toBe(false);
    expect(themeBackgroundBlur({ blurAmount: 12 }, decorative)).toBe(12);
    expect(themeBackgroundBlur({ blurAmount: 99 }, decorative)).toBe(40);
    expect(themeBackgroundBlur({ blurAmount: -4 }, decorative)).toBe(0);
  });
});

describe('per-theme override background rehydration', () => {
  const restored = {
    'theme-modern-worship': {
      bible: {
        backgroundUrl: 'blob:fresh-bible-image',
        backgroundType: 'image' as const,
        backgroundAssetId: 'vault-image',
        textColor: '#f0c040'
      },
      songs: { fontFamily: 'Cinzel' }
    },
    'theme-classic-church': {
      bible: { backgroundUrl: 'https://cdn.example/classic.jpg' }
    }
  };

  it('rebinds a saved vault background to the fresh object URL without dropping other settings', () => {
    const result = rebindThemeSlideOverrides(restored, (url, assetId) =>
      assetId === 'vault-image' ? { url: 'blob:fresh-bible-image', type: 'image' } : { url: url || undefined }
    );
    expect(result['theme-modern-worship'].bible).toEqual({
      backgroundUrl: 'blob:fresh-bible-image',
      backgroundType: 'image',
      backgroundAssetId: 'vault-image',
      textColor: '#f0c040'
    });
    expect(result['theme-modern-worship'].songs).toEqual({ fontFamily: 'Cinzel' });
    expect(result['theme-classic-church'].bible?.backgroundUrl).toBe('https://cdn.example/classic.jpg');
  });

  it('drops only background fields from a stale blob override so the theme default returns', () => {
    const stale = {
      'theme-modern-worship': {
        bible: {
          backgroundUrl: 'blob:stale-after-restart',
          backgroundType: 'image' as const,
          backgroundAssetId: 'missing-vault-image',
          scrimOpacity: 0.2,
          italic: true
        }
      }
    };
    const result = rebindThemeSlideOverrides(stale, () => ({ url: undefined, type: undefined }));
    expect(result['theme-modern-worship'].bible).toEqual({ scrimOpacity: 0.2, italic: true });
  });

  it('leaves the override object untouched when every binding is already current', () => {
    const current = {
      'theme-modern-worship': {
        bible: {
          backgroundUrl: 'https://cdn.example/current.jpg',
          backgroundType: 'image' as const
        }
      }
    };
    const result = rebindThemeSlideOverrides(current, url => ({
      url: url || undefined,
      type: 'image'
    }));
    expect(result).toBe(current);
  });
});
