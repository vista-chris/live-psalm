import { describe, expect, it } from 'vitest';
import type { Slide, Theme } from '../src/types/presentation';
import { isVideoBackground, resolveEffectiveBackground } from '../src/services/slideBackground';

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
});
