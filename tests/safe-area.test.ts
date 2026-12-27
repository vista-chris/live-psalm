import React from 'react';
import { renderToStaticMarkup } from 'react-dom/server';
import { describe, expect, it } from 'vitest';
import type { Slide, Theme } from '../src/types/presentation';
import {
  DEFAULT_SAFE_MARGINS,
  SAFE_AREA_DEFAULT_PERCENT,
  SAFE_AREA_MAX_PERCENT,
  SAFE_AREA_MIN_PERCENT,
  formatSafeMargin,
  isDefaultSafeArea,
  normaliseSafeMargins,
  safeAreaDesignPadding,
  safeMarginsEqual
} from '../src/services/safeArea';
import { SafeAreaGuide } from '../src/components/SafeAreaGuide';
import { SlideTextBands } from '../src/components/SlideTextBands';
import {
  resolveThemeForScope,
  updateThemeScopeOverrides,
  themeOverrides
} from '../src/services/themeScope';

const baseTheme: Theme = {
  id: 'theme-test',
  name: 'Test theme',
  fontFamily: 'Inter',
  fontSize: 120,
  fontWeight: '800',
  textColor: '#ffffff',
  align: 'center',
  scrimOpacity: 0.45,
  blurAmount: 0,
  shadowColor: 'rgba(0,0,0,0.8)',
  lowerThirdStyle: false,
  accentColor: '#f59e0b'
};

const slide: Slide = {
  id: 'slide-safe',
  title: 'PSALM 23:1',
  content: 'The Lord is my shepherd.',
  sectionLabel: 'Scripture'
};

describe('safe-area margins', () => {
  it('defaults missing or invalid values to the standard 5% margin', () => {
    expect(DEFAULT_SAFE_MARGINS).toEqual({ top: 5, right: 5, bottom: 5, left: 5 });
    expect(SAFE_AREA_DEFAULT_PERCENT).toBe(5);
    expect(normaliseSafeMargins(undefined)).toEqual(DEFAULT_SAFE_MARGINS);
    expect(normaliseSafeMargins(null)).toEqual(DEFAULT_SAFE_MARGINS);
    expect(
      normaliseSafeMargins({ top: Number.NaN, right: Number.POSITIVE_INFINITY, bottom: 8 })
    ).toEqual({ top: 5, right: 5, bottom: 8, left: 5 });
  });

  it('clamps out-of-range values to the 0–45% myPresenter limits', () => {
    expect(SAFE_AREA_MIN_PERCENT).toBe(0);
    expect(SAFE_AREA_MAX_PERCENT).toBe(45);
    expect(normaliseSafeMargins({ top: -12, right: 80, bottom: 0, left: 45 })).toEqual({
      top: 0,
      right: 45,
      bottom: 0,
      left: 45
    });
  });

  it('converts percentages to 1920×1080 design-space padding', () => {
    expect(safeAreaDesignPadding(DEFAULT_SAFE_MARGINS)).toEqual({
      top: 54,
      right: 96,
      bottom: 54,
      left: 96
    });
    expect(safeAreaDesignPadding({ top: 10, right: 2.5, bottom: 0, left: 12.5 })).toEqual({
      top: 108,
      right: 48,
      bottom: 0,
      left: 240
    });
  });

  it('compares and formats margins', () => {
    expect(safeMarginsEqual({ left: 5 }, DEFAULT_SAFE_MARGINS)).toBe(true);
    expect(safeMarginsEqual({ left: 6 }, DEFAULT_SAFE_MARGINS)).toBe(false);
    expect(isDefaultSafeArea(undefined)).toBe(true);
    expect(isDefaultSafeArea({ top: 6 })).toBe(false);
    expect(formatSafeMargin(5)).toBe('5');
    expect(formatSafeMargin(7.5)).toBe('7.5');
    expect(formatSafeMargin(7.56)).toBe('7.6');
  });
});

describe('safe-area preview guide', () => {
  it('is positioned from the normalized margins', () => {
    const html = renderToStaticMarkup(
      React.createElement(SafeAreaGuide, {
        margins: { top: 8, right: 9, bottom: 10, left: 11 }
      })
    );
    expect(html).toContain('data-testid="safe-area-guide"');
    expect(html).toContain('data-safe-top="8"');
    expect(html).toContain('data-safe-right="9"');
    expect(html).toContain('data-safe-bottom="10"');
    expect(html).toContain('data-safe-left="11"');
    expect(html).toContain('top:8%');
    expect(html).toContain('left:11%');
    expect(html).toContain('pointer-events-none');
  });

  it('clamps invalid values in the guide', () => {
    const html = renderToStaticMarkup(
      React.createElement(SafeAreaGuide, {
        margins: { top: -5, right: 100, bottom: Number.NaN, left: 5 }
      })
    );
    expect(html).toContain('data-safe-top="0"');
    expect(html).toContain('data-safe-right="45"');
    expect(html).toContain('data-safe-bottom="5"');
  });
});

describe('safe-area slide rendering', () => {
  const markup = (theme: Theme) =>
    renderToStaticMarkup(React.createElement(SlideTextBands, { slide, theme }));

  it('uses the standard safe area when a theme has no custom margins', () => {
    const html = markup(baseTheme);
    expect(html).toContain('padding-top:54px');
    expect(html).toContain('padding-right:96px');
    expect(html).toContain('padding-bottom:54px');
    expect(html).toContain('padding-left:96px');
  });

  it('applies custom margins independently per edge', () => {
    const html = markup({
      ...baseTheme,
      safeMargins: { top: 10, right: 2.5, bottom: 0, left: 12.5 }
    });
    expect(html).toContain('padding-top:108px');
    expect(html).toContain('padding-right:48px');
    expect(html).toContain('padding-bottom:0;');
    expect(html).toContain('padding-left:240px');
  });
});

describe('safe-area theme scopes', () => {
  it('inherits the applied theme margins and layers section overrides', () => {
    const themes: Theme[] = [
      { ...baseTheme, safeMargins: { top: 6, right: 6, bottom: 6, left: 6 } }
    ];
    const selection = {
      activeThemeId: baseTheme.id,
      themeSlideOverrides: {
        [baseTheme.id]: {
          bible: { safeMargins: { top: 10, right: 10, bottom: 10, left: 10 } }
        }
      }
    };
    expect(resolveThemeForScope(themes, selection, 'global').safeMargins).toEqual({
      top: 6,
      right: 6,
      bottom: 6,
      left: 6
    });
    expect(resolveThemeForScope(themes, selection, 'bible').safeMargins).toEqual({
      top: 10,
      right: 10,
      bottom: 10,
      left: 10
    });
    expect(resolveThemeForScope(themes, selection, 'songs').safeMargins).toEqual({
      top: 6,
      right: 6,
      bottom: 6,
      left: 6
    });
  });

  it('removes a section margin override when reset to undefined', () => {
    let overrides = updateThemeScopeOverrides({}, baseTheme.id, 'songs', {
      safeMargins: { top: 9, right: 9, bottom: 9, left: 9 }
    });
    expect(overrides[baseTheme.id].songs?.safeMargins?.top).toBe(9);
    overrides = updateThemeScopeOverrides(overrides, baseTheme.id, 'songs', {
      safeMargins: undefined
    });
    expect(overrides[baseTheme.id]).toBeUndefined();
  });

  it('keeps per-theme margins isolated and compares safe-margin copies by value', () => {
    const themes: Theme[] = [
      { ...baseTheme, safeMargins: { top: 7, right: 7, bottom: 7, left: 7 } },
      { ...baseTheme, id: 'other-theme', name: 'Other', safeMargins: { top: 8, right: 8, bottom: 8, left: 8 } }
    ];
    const selection = {
      activeThemeId: baseTheme.id,
      themeSlideOverrides: {
        [baseTheme.id]: {
          bible: { safeMargins: { top: 10, right: 10, bottom: 10, left: 10 } }
        }
      }
    };
    expect(resolveThemeForScope(themes, selection, 'bible').safeMargins?.top).toBe(10);
    expect(
      resolveThemeForScope(themes, { ...selection, activeThemeId: 'other-theme' }, 'bible')
        .safeMargins?.top
    ).toBe(8);
    expect(
      themeOverrides(
        { ...baseTheme, safeMargins: { top: 5, right: 5, bottom: 5, left: 5 } },
        { ...baseTheme, safeMargins: { top: 5, right: 5, bottom: 5, left: 5 } }
      ).safeMargins
    ).toBeUndefined();
  });
});
