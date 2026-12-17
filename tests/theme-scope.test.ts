import { describe, expect, it } from 'vitest';
import type { Slide, Theme } from '../src/types/presentation';
import {
  FALLBACK_THEME,
  SECTION_DEFAULT_MAIN_SIZE,
  hasThemeOverrides,
  resetThemeScopeOverrides,
  resolveThemeForScope,
  resolveThemeForSlide,
  scopeForSlide,
  themeOverrides,
  updateThemeScopeOverrides
} from '../src/services/themeScope';
import {
  DEFAULT_TICKER_TARGETS,
  normaliseTickerTargets,
  tickerTargetsFromSettings,
  tickerVisibleOn
} from '../src/services/tickerTargets';

function theme(id: string, name = id): Theme {
  return {
    id,
    name,
    fontFamily: 'Inter',
    fontSize: 140,
    fontWeight: '700',
    textColor: '#ffffff',
    align: 'center',
    scrimOpacity: 0.45,
    blurAmount: 0,
    shadowColor: 'rgba(0,0,0,0.8)',
    lowerThirdStyle: false,
    accentColor: '#6366f1'
  };
}

const globalTheme = theme('global-theme', 'Global');
const classicTheme: Theme = {
  ...theme('classic-theme', 'Classic'),
  fontWeight: '800',
  accentColor: '#d97706'
};
const themes = [globalTheme, classicTheme];

const scriptureSlide = (): Slide => ({
  id: 'slide-scripture',
  content: 'In the beginning',
  sectionLabel: 'Scripture',
  bibleMeta: {
    book: 'Genesis',
    chapter: 1,
    verse: 1,
    translationId: 'bible-eng-kjv'
  }
});

const songSlide = (): Slide => ({
  id: 'slide-verse',
  content: 'Amazing grace',
  sectionLabel: 'Verse 1'
});

const announcementSlide = (): Slide => ({
  id: 'slide-announcement',
  content: 'Welcome',
  sectionLabel: 'Title'
});

describe('slide-settings scopes', () => {
  it('recognises scripture from the slide itself, whatever the item type', () => {
    expect(scopeForSlide(scriptureSlide(), 'song')).toBe('bible');
    expect(scopeForSlide(scriptureSlide(), null)).toBe('bible');
    expect(scopeForSlide(scriptureSlide(), 'bible')).toBe('bible');
  });

  it('recognises songs from the item type or a song section tag', () => {
    expect(scopeForSlide(songSlide(), 'song')).toBe('songs');
    expect(scopeForSlide(songSlide(), null)).toBe('songs');
    expect(scopeForSlide({ id: 'slide-title', content: 'Intro' }, 'song')).toBe('songs');
  });

  it('keeps announcements, media and designed slides on the global settings', () => {
    expect(scopeForSlide(announcementSlide(), 'announcement')).toBe('global');
    expect(scopeForSlide({ id: 'media', content: '' }, 'media')).toBe('global');
    expect(scopeForSlide({ id: 'presentation', content: '' }, 'presentation')).toBe('global');
  });

  it('treats the title slide of a Bible item as scripture', () => {
    expect(scopeForSlide({ id: 'chapter-title', content: 'Genesis 1' }, 'bible')).toBe('bible');
  });
});

describe('theme selection', () => {
  const selection = {
    activeThemeId: 'global-theme',
    themeSlideOverrides: {
      'global-theme': {
        bible: { fontFamily: 'Cinzel' },
        songs: { fontFamily: 'Montserrat' }
      }
    }
  };

  it('layers each section custom settings over the applied theme', () => {
    expect(resolveThemeForScope(themes, selection, 'global').fontFamily).toBe('Inter');
    expect(resolveThemeForScope(themes, selection, 'bible').fontFamily).toBe('Cinzel');
    expect(resolveThemeForScope(themes, selection, 'songs').fontFamily).toBe('Montserrat');
  });

  it('defaults the main size per section (Bible 120, songs 100)', () => {
    expect(resolveThemeForScope(themes, { activeThemeId: 'global-theme' }, 'bible').fontSize).toBe(
      SECTION_DEFAULT_MAIN_SIZE.bible
    );
    expect(resolveThemeForScope(themes, { activeThemeId: 'global-theme' }, 'songs').fontSize).toBe(
      SECTION_DEFAULT_MAIN_SIZE.songs
    );
  });

  it('uses an edited main size instead of the section default', () => {
    expect(
      resolveThemeForScope(
        themes,
        {
          activeThemeId: 'global-theme',
          themeSlideOverrides: { 'global-theme': { bible: { fontSize: 96 } } }
        },
        'bible'
      ).fontSize
    ).toBe(96);
    expect(
      resolveThemeForScope(
        themes,
        {
          activeThemeId: 'global-theme',
          themeSlideOverrides: { 'global-theme': { songs: { fontSize: 90 } } }
        },
        'songs'
      ).fontSize
    ).toBe(90);
  });

  it('does not leak one theme\'s slide settings into another theme', () => {
    const customSettings = {
      activeThemeId: 'global-theme',
      themeSlideOverrides: {
        'global-theme': {
          songs: { fontFamily: 'Montserrat', textColor: '#ff0000', scrimOpacity: 0.1 }
        }
      }
    };
    const after = resolveThemeForScope(themes, { ...customSettings, activeThemeId: 'classic-theme' }, 'songs');
    // The newly selected theme supplies its own defaults, not the previous
    // theme's custom font, colour or opacity.
    expect(after.fontFamily).toBe(classicTheme.fontFamily);
    expect(after.textColor).toBe(classicTheme.textColor);
    expect(after.scrimOpacity).toBe(classicTheme.scrimOpacity);
    // Its base fields still come from the selected theme.
    expect(after.fontWeight).toBe(classicTheme.fontWeight);
    expect(after.accentColor).toBe(classicTheme.accentColor);
  });

  it('gives every theme its own independent Bible and song settings', () => {
    const both = {
      activeThemeId: 'global-theme',
      themeSlideOverrides: {
        'global-theme': {
          bible: { fontFamily: 'Cinzel', italic: true },
          songs: { fontFamily: 'Montserrat' }
        },
        'classic-theme': {
          bible: { textColor: '#00ff00', scrimOpacity: 0.15 }
        }
      }
    };
    expect(resolveThemeForScope(themes, both, 'bible')).toMatchObject({
      id: 'global-theme',
      fontFamily: 'Cinzel',
      italic: true
    });
    expect(resolveThemeForScope(themes, { ...both, activeThemeId: 'classic-theme' }, 'bible')).toMatchObject({
      id: 'classic-theme',
      fontFamily: 'Inter',
      textColor: '#00ff00',
      scrimOpacity: 0.15
    });
    expect(resolveThemeForScope(themes, { ...both, activeThemeId: 'classic-theme' }, 'bible').italic).toBeUndefined();
    // Classic has no song override, so it uses its own defaults instead of the
    // global theme's songs customisation.
    expect(resolveThemeForScope(themes, { ...both, activeThemeId: 'classic-theme' }, 'songs')).toMatchObject({
      id: 'classic-theme',
      fontFamily: 'Inter',
      fontSize: SECTION_DEFAULT_MAIN_SIZE.songs
    });
  });

  it('applies theme background, opacity, colour and italics only when set for that theme/scope', () => {
    const withVisuals = {
      activeThemeId: 'global-theme',
      themeSlideOverrides: {
        'global-theme': {
          bible: {
            backgroundUrl: 'blob:bible-image',
            backgroundType: 'image' as const,
            scrimOpacity: 0.12,
            textColor: '#f0c040',
            italic: true
          }
        }
      }
    };
    expect(resolveThemeForScope(themes, withVisuals, 'bible')).toMatchObject({
      backgroundUrl: 'blob:bible-image',
      backgroundType: 'image',
      scrimOpacity: 0.12,
      textColor: '#f0c040',
      italic: true
    });
    // Songs still get the selected theme's untouched defaults.
    expect(resolveThemeForScope(themes, withVisuals, 'songs')).toMatchObject({
      scrimOpacity: 0.45,
      textColor: '#ffffff'
    });
    const songTheme = resolveThemeForScope(themes, withVisuals, 'songs');
    expect(songTheme.backgroundUrl).toBeUndefined();
    expect(songTheme.italic).toBeUndefined();
  });

  it('renders scripture and songs with their custom settings', () => {
    expect(resolveThemeForSlide(themes, selection, scriptureSlide(), 'song').fontFamily).toBe(
      'Cinzel'
    );
    expect(resolveThemeForSlide(themes, selection, songSlide(), 'song').fontFamily).toBe(
      'Montserrat'
    );
    expect(
      resolveThemeForSlide(themes, selection, announcementSlide(), 'announcement').fontFamily
    ).toBe('Inter');
  });

  it('has a usable fallback when no themes are loaded', () => {
    const resolved = resolveThemeForSlide([], { activeThemeId: '' }, songSlide(), 'song');
    expect(resolved.id).toBe(FALLBACK_THEME.id);
  });

  it('keeps every section on the applied theme until it is customised', () => {
    const shared = { activeThemeId: 'global-theme' };
    expect(resolveThemeForScope(themes, shared, 'bible').fontFamily).toBe('Inter');
    expect(resolveThemeForScope(themes, shared, 'songs').fontFamily).toBe('Inter');
  });

  it('supports the single-theme maps saved by the pre-1.2.1 migration', () => {
    const legacy = {
      activeThemeId: 'global-theme',
      bibleOverrides: { textColor: '#123456' }
    };
    expect(resolveThemeForScope(themes, legacy, 'bible').textColor).toBe('#123456');
    expect(resolveThemeForScope(themes, { activeThemeId: 'classic-theme' }, 'bible').textColor).toBe(
      '#ffffff'
    );
  });

  it('updates only the selected theme and lets undefined remove an override', () => {
    let overrides = updateThemeScopeOverrides({}, 'global-theme', 'bible', {
      textColor: '#f0c040',
      italic: true
    });
    overrides = updateThemeScopeOverrides(overrides, 'classic-theme', 'bible', {
      scrimOpacity: 0.2
    });
    expect(overrides['global-theme'].bible).toEqual({ textColor: '#f0c040', italic: true });
    expect(overrides['classic-theme'].bible).toEqual({ scrimOpacity: 0.2 });
    // Removing the colour returns that property to the theme default without
    // dropping the other override or the other theme's settings.
    overrides = updateThemeScopeOverrides(overrides, 'global-theme', 'bible', {
      textColor: undefined
    });
    expect(overrides['global-theme'].bible).toEqual({ italic: true });
    expect(overrides['classic-theme'].bible).toEqual({ scrimOpacity: 0.2 });
  });

  it('resets only the applied theme scope and leaves other themes untouched', () => {
    const overrides = {
      'global-theme': {
        bible: { textColor: '#ff0000' },
        songs: { fontFamily: 'Montserrat' }
      },
      'classic-theme': {
        bible: { scrimOpacity: 0.2 }
      }
    };
    const afterBibleReset = resetThemeScopeOverrides(overrides, 'global-theme', 'bible');
    expect(afterBibleReset['global-theme'].bible).toBeUndefined();
    expect(afterBibleReset['global-theme'].songs).toEqual({ fontFamily: 'Montserrat' });
    expect(afterBibleReset['classic-theme']).toEqual({ bible: { scrimOpacity: 0.2 } });

    const afterSongReset = resetThemeScopeOverrides(afterBibleReset, 'global-theme', 'songs');
    expect(afterSongReset['global-theme']).toBeUndefined();
    expect(afterSongReset['classic-theme']).toEqual({ bible: { scrimOpacity: 0.2 } });
  });

  it('extracts only the changed settings for a section override', () => {
    const copy: Theme = {
      ...globalTheme,
      id: 'section-copy',
      name: 'Copy',
      fontSize: 96,
      align: 'left'
    };
    const overrides = themeOverrides(copy, globalTheme);
    expect(overrides).toEqual({ fontSize: 96, align: 'left' });
    expect(hasThemeOverrides(overrides)).toBe(true);
    expect(hasThemeOverrides({})).toBe(false);
  });
});

describe('ticker targets', () => {
  it('defaults to the projector and the OBS overlay', () => {
    expect(normaliseTickerTargets(undefined)).toEqual(DEFAULT_TICKER_TARGETS);
    expect(tickerTargetsFromSettings(null)).toEqual(DEFAULT_TICKER_TARGETS);
  });

  it('keeps an explicit empty list so the ticker can be hidden everywhere', () => {
    expect(normaliseTickerTargets([])).toEqual([]);
    expect(tickerTargetsFromSettings({ tickerTargets: [] } as any)).toEqual([]);
  });

  it('drops unknown targets and returns a stable order', () => {
    expect(normaliseTickerTargets(['led', 'nope', 'audience', 'led'])).toEqual(['audience', 'led']);
  });

  it('answers visibility per screen', () => {
    const targets = normaliseTickerTargets(['audience', 'stage']);
    expect(tickerVisibleOn(targets, 'audience')).toBe(true);
    expect(tickerVisibleOn(targets, 'stage')).toBe(true);
    expect(tickerVisibleOn(targets, 'led')).toBe(false);
    expect(tickerVisibleOn(targets, 'stream')).toBe(false);
  });
});
