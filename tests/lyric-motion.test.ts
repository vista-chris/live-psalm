import React from 'react';
import { renderToStaticMarkup } from 'react-dom/server';
import { afterEach, describe, expect, it } from 'vitest';
import type { Slide, Theme } from '../src/types/presentation';
import {
  DEFAULT_LYRIC_MOTION,
  LYRIC_MOTION_AFTER,
  LYRIC_MOTION_AMOUNTS,
  LYRIC_MOTION_DIRECTIONS,
  LYRIC_MOTION_EFFECTS,
  LYRIC_MOTION_IN,
  LYRIC_MOTION_OUT,
  buildLyricMotionPlan,
  evaluateLyricMotion,
  isLyricMotionEnabled,
  lyricMotionDefaultDuration,
  lyricMotionDurationMs,
  lyricMotionGroup,
  lyricMotionMoodMatches,
  lyricMotionOrderDelay,
  lyricMotionReducedMotion,
  lyricMotionSplits,
  lyricMotionSupportsAfterMotion,
  lyricMotionTimingKey,
  lyricMotionTotalMs,
  normaliseLyricMotionSettings
} from '../src/services/lyricMotion';
import { drawScene } from '../src/scene/render';
import { createScene, createTextElement } from '../src/scene/types';
import { SlideTextBands } from '../src/components/SlideTextBands';
import { resolveThemeForScope } from '../src/services/themeScope';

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

const baseSlide: Slide = {
  id: 'slide-test',
  content: 'Grace and peace',
  sectionLabel: 'Verse 1'
};

function smooth(t: number) {
  const value = Math.min(1, Math.max(0, t));
  return value * value * (3 - 2 * value);
}

function createCanvasContext() {
  const stack: Array<Record<string, unknown>> = [];
  const calls = {
    fillText: [] as Array<{
      text: string;
      x: number;
      y: number;
      maxWidth?: number;
      globalAlpha: number;
      filter: string;
    }>,
    rect: [] as number[][],
    clip: 0,
    save: 0,
    restore: 0,
    translate: [] as [number, number][],
    scale: [] as [number, number][],
    rotate: [] as number[]
  };
  const snapshot = () => ({
    globalAlpha: ctx.globalAlpha,
    font: ctx.font,
    fillStyle: ctx.fillStyle,
    filter: ctx.filter,
    shadowColor: ctx.shadowColor,
    shadowBlur: ctx.shadowBlur,
    shadowOffsetY: ctx.shadowOffsetY,
    textAlign: ctx.textAlign,
    textBaseline: ctx.textBaseline
  });
  const ctx: any = {
    globalAlpha: 1,
    font: '',
    fillStyle: '',
    filter: 'none',
    shadowColor: '',
    shadowBlur: 0,
    shadowOffsetY: 0,
    textAlign: 'start',
    textBaseline: 'alphabetic',
    save() {
      calls.save += 1;
      stack.push(snapshot());
    },
    restore() {
      calls.restore += 1;
      const previous = stack.pop();
      if (previous) Object.assign(ctx, previous);
    },
    translate(x: number, y: number) {
      calls.translate.push([x, y]);
    },
    scale(x: number, y: number) {
      calls.scale.push([x, y]);
    },
    rotate(angle: number) {
      calls.rotate.push(angle);
    },
    measureText(text: string) {
      const sizeMatch = /(\d+)px/.exec(String(ctx.font));
      const size = sizeMatch ? Number(sizeMatch[1]) : 16;
      return {
        width: Array.from(String(text)).length * size * 0.55,
        actualBoundingBoxAscent: size * 0.7,
        actualBoundingBoxDescent: size * 0.2
      } as TextMetrics;
    },
    fillText(text: string, x: number, y: number, maxWidth?: number) {
      calls.fillText.push({
        text,
        x,
        y,
        maxWidth,
        globalAlpha: ctx.globalAlpha,
        filter: ctx.filter
      });
    },
    beginPath() {},
    rect(x: number, y: number, width: number, height: number) {
      calls.rect.push([x, y, width, height]);
    },
    clip() {
      calls.clip += 1;
    },
    fill() {},
    fillRect() {},
    moveTo() {},
    arcTo() {},
    closePath() {},
    clearRect() {}
  };
  return { ctx: ctx as CanvasRenderingContext2D, calls };
}

afterEach(() => {
  delete (globalThis as { window?: unknown }).window;
});

describe('lyric motion settings', () => {
  it('exposes the reference effects, directions and after-motion options', () => {
    expect(LYRIC_MOTION_EFFECTS.filter(entry => entry.id !== 'none')).toHaveLength(22);
    expect(LYRIC_MOTION_DIRECTIONS.map(entry => entry.id)).toEqual(['start', 'center', 'end']);
    expect(LYRIC_MOTION_AFTER.map(entry => entry.id)).toEqual([
      'none',
      'grow',
      'shrink',
      'up',
      'down'
    ]);
    expect(LYRIC_MOTION_AMOUNTS.map(entry => entry.id)).toEqual([
      'subtle',
      'standard',
      'dramatic'
    ]);
    expect([LYRIC_MOTION_OUT, LYRIC_MOTION_IN]).toEqual([0.18, 0.12]);
  });

  it('normalises missing, legacy and out-of-range values safely', () => {
    expect(normaliseLyricMotionSettings(undefined)).toEqual(DEFAULT_LYRIC_MOTION);
    expect(normaliseLyricMotionSettings(null)).toEqual(DEFAULT_LYRIC_MOTION);
    expect(normaliseLyricMotionSettings({ effect: 'off' })).toMatchObject({ effect: 'none' });
    expect(normaliseLyricMotionSettings({ effect: 'bogus' as never })).toMatchObject({
      effect: 'none'
    });
    expect(
      normaliseLyricMotionSettings({
        effect: 'fade',
        durationMs: 5,
        direction: 'end',
        afterMotion: 'up',
        amount: 'dramatic',
        adaptive: true,
        aroundOpacity: 150
      })
    ).toEqual({
      effect: 'fade',
      durationMs: 100,
      direction: 'end',
      afterMotion: 'up',
      amount: 'dramatic',
      adaptive: true,
      aroundOpacity: 100
    });
    expect(
      normaliseLyricMotionSettings({
        effect: 'rise',
        durationMs: 50000,
        direction: 'sideways' as never,
        afterMotion: 'spin' as never,
        amount: 'huge' as never,
        aroundOpacity: -10
      })
    ).toMatchObject({
      effect: 'rise',
      durationMs: 10000,
      direction: 'start',
      afterMotion: 'none',
      amount: 'subtle',
      aroundOpacity: 0
    });
    expect(isLyricMotionEnabled(undefined)).toBe(false);
    expect(isLyricMotionEnabled({ effect: 'none' })).toBe(false);
    expect(isLyricMotionEnabled({ effect: 'off' })).toBe(false);
    expect(isLyricMotionEnabled({ effect: 'fade' })).toBe(true);
  });

  it('uses the reference default durations and split rules', () => {
    expect(lyricMotionDefaultDuration('none')).toBe(0);
    expect(lyricMotionDefaultDuration('off')).toBe(0);
    expect(lyricMotionDefaultDuration('fade')).toBe(250);
    expect(lyricMotionDefaultDuration('rise')).toBe(250);
    expect(lyricMotionDefaultDuration('carousel')).toBe(900);
    for (const entry of LYRIC_MOTION_EFFECTS) {
      if (['none', 'fade', 'rise', 'carousel'].includes(entry.id)) continue;
      expect(lyricMotionDefaultDuration(entry.id), entry.id).toBe(1440);
      expect(lyricMotionSplits(entry.id), entry.id).toBe(true);
    }
    for (const id of ['none', 'off', 'fade', 'rise', 'carousel'] as const) {
      expect(lyricMotionSplits(id), id).toBe(false);
    }
    expect(lyricMotionSupportsAfterMotion('carousel')).toBe(false);
    expect(lyricMotionSupportsAfterMotion('none')).toBe(false);
    expect(lyricMotionSupportsAfterMotion('lines')).toBe(true);
    expect(lyricMotionGroup('words')).toBe('word');
    expect(lyricMotionGroup('characters')).toBe('character');
    expect(lyricMotionGroup('lines')).toBe('line');
  });

  it('honours saved durations and shortens dense text adaptively', () => {
    expect(lyricMotionDurationMs({ effect: 'lines' }, '')).toBe(1440);
    expect(lyricMotionDurationMs({ effect: 'lines', durationMs: 800 }, '')).toBe(800);
    expect(lyricMotionDurationMs({ effect: 'lines', durationMs: 50000 }, '')).toBe(10000);
    expect(lyricMotionDurationMs({ effect: 'lines', durationMs: 5 }, '')).toBe(100);

    // 40 characters -> 1800 - 480 = 1320; 120 chars cap at 96 -> 648.
    expect(lyricMotionDurationMs({ effect: 'lines', adaptive: true }, 'a'.repeat(40))).toBe(1320);
    expect(lyricMotionDurationMs({ effect: 'lines', adaptive: true }, 'a'.repeat(120))).toBe(648);
    expect(lyricMotionDurationMs({ effect: 'lines', adaptive: true }, 'short')).toBe(1440);
    expect(lyricMotionDurationMs({ effect: 'lines', adaptive: true }, 'short')).toBe(1440);
    expect(lyricMotionDurationMs({ effect: 'lines', durationMs: 100, adaptive: true }, 'a'.repeat(120))).toBe(100);
    expect(lyricMotionDurationMs({ effect: 'carousel', adaptive: true }, 'a'.repeat(120))).toBe(900);
    expect(lyricMotionDurationMs({ effect: 'none', adaptive: true }, 'a'.repeat(120))).toBe(0);
  });

  it('adds eight seconds of drift only for supported after-motion', () => {
    expect(lyricMotionTotalMs({ effect: 'none' }, '')).toBe(0);
    expect(lyricMotionTotalMs({ effect: 'carousel', afterMotion: 'grow' }, '')).toBe(900);
    expect(lyricMotionTotalMs({ effect: 'lines' }, '')).toBe(1440);
    expect(lyricMotionTotalMs({ effect: 'lines', afterMotion: 'grow' }, '')).toBe(9440);
    expect(lyricMotionTotalMs({ effect: 'fade', durationMs: 300, afterMotion: 'up' }, '')).toBe(8300);
  });

  it('keeps timing keys stable and detects mood presets by default or saved duration', () => {
    const base = { effect: 'lines' as const, durationMs: 800, direction: 'center' as const };
    expect(lyricMotionTimingKey(undefined, 'x')).toBe('off');
    expect(lyricMotionTimingKey({ effect: 'none' }, 'x')).toBe('off');
    expect(lyricMotionTimingKey(base, 'x')).toBe(lyricMotionTimingKey({ ...base }, 'x'));
    expect(lyricMotionTimingKey(base, 'x')).not.toBe(
      lyricMotionTimingKey({ ...base, direction: 'end' }, 'x')
    );
    expect(lyricMotionTimingKey(base, 'x')).not.toBe(
      lyricMotionTimingKey({ ...base, afterMotion: 'grow' }, 'x')
    );
    expect(lyricMotionTimingKey(base, 'x')).not.toBe(
      lyricMotionTimingKey({ ...base, amount: 'dramatic' }, 'x')
    );
    expect(lyricMotionTimingKey(base, 'x')).not.toBe(
      lyricMotionTimingKey({ ...base, adaptive: true }, 'x')
    );

    const prayer = { id: 'prayer', label: 'Prayer', effect: 'words' as const, durationMs: 1440, direction: 'start' as const };
    expect(lyricMotionMoodMatches({ effect: 'words' }, prayer)).toBe(true);
    expect(lyricMotionMoodMatches({ effect: 'words', adaptive: true }, prayer)).toBe(true);
    expect(lyricMotionMoodMatches({ effect: 'words', afterMotion: 'grow' }, prayer)).toBe(false);
    expect(lyricMotionMoodMatches({ effect: 'words', direction: 'center' }, prayer)).toBe(false);
    expect(lyricMotionMoodMatches({ effect: 'words', durationMs: 1300 }, prayer)).toBe(false);

    const gentle = { id: 'gentle', label: 'Gentle', effect: 'fade' as const, durationMs: 650, direction: 'start' as const };
    expect(lyricMotionMoodMatches({ effect: 'fade' }, gentle)).toBe(false);
    expect(lyricMotionMoodMatches({ effect: 'fade', durationMs: 650 }, gentle)).toBe(true);
  });

  it('inherits motion through scoped themes and allows a section override', () => {
    const motion = { effect: 'fade' as const, durationMs: 500 };
    const theme: Theme = { ...baseTheme, lyricMotion: motion };
    const selection = {
      activeThemeId: theme.id,
      themeSlideOverrides: {
        [theme.id]: { songs: { lyricMotion: { effect: 'rise' as const, durationMs: 700 } } }
      }
    };
    expect(resolveThemeForScope([theme], selection, 'global').lyricMotion).toEqual(motion);
    expect(resolveThemeForScope([theme], selection, 'bible').lyricMotion).toEqual(motion);
    expect(resolveThemeForScope([theme], selection, 'songs').lyricMotion).toEqual({
      effect: 'rise',
      durationMs: 700
    });
    expect(normaliseLyricMotionSettings(baseTheme.lyricMotion).effect).toBe('none');
  });

  it('reads the system reduced-motion preference defensively', () => {
    expect(lyricMotionReducedMotion()).toBe(false);
    (globalThis as { window?: unknown }).window = {
      matchMedia: () => ({ matches: true })
    };
    expect(lyricMotionReducedMotion()).toBe(true);
    (globalThis as { window?: unknown }).window = {
      matchMedia: () => {
        throw new Error('unsupported');
      }
    };
    expect(lyricMotionReducedMotion()).toBe(false);
  });
});

describe('lyric motion planning', () => {
  it('orders start, centre and end delays symmetrically', () => {
    expect([0, 1, 2, 3, 4].map(index => lyricMotionOrderDelay(index, 5, 'start'))).toEqual([
      0, 0.25, 0.5, 0.75, 1
    ]);
    expect([0, 1, 2, 3, 4].map(index => lyricMotionOrderDelay(index, 5, 'end'))).toEqual([
      1, 0.75, 0.5, 0.25, 0
    ]);
    expect([0, 1, 2, 3, 4].map(index => lyricMotionOrderDelay(index, 5, 'center'))).toEqual([
      1, 0.5, 0, 0.5, 1
    ]);
    expect(lyricMotionOrderDelay(0, 1, 'center')).toBe(0);
    expect(lyricMotionOrderDelay(0, 1, 'end')).toBe(0);
  });

  it('splits lines, words and graphemes without animating whitespace', () => {
    const linePlan = buildLyricMotionPlan('one two\nthree', { effect: 'lines' });
    expect(linePlan.lines).toHaveLength(2);
    expect(linePlan.unitCount).toBe(2);
    expect(linePlan.lines[0].tokens).toEqual([{ text: 'one two', unitIndex: 0 }]);
    expect(linePlan.lines[1].tokens).toEqual([{ text: 'three', unitIndex: 1 }]);

    const wordPlan = buildLyricMotionPlan('one  two', { effect: 'words' });
    expect(wordPlan.unitCount).toBe(2);
    expect(wordPlan.lines[0].tokens).toEqual([
      { text: 'one', unitIndex: 0 },
      { text: '  ' },
      { text: 'two', unitIndex: 1 }
    ]);

    const charPlan = buildLyricMotionPlan('a b', { effect: 'characters' });
    expect(charPlan.unitCount).toBe(2);
    expect(charPlan.lines[0].tokens).toEqual([
      { text: 'a', unitIndex: 0 },
      { text: ' ' },
      { text: 'b', unitIndex: 1 }
    ]);

    const emptyPlan = buildLyricMotionPlan('', { effect: 'words' });
    expect(emptyPlan.unitCount).toBe(0);
    expect(emptyPlan.lines[0].tokens).toEqual([{ text: '' }]);
  });

  it('plans a single-piece carousel without stagger or drift', () => {
    const plan = buildLyricMotionPlan('Line one\nLine two', {
      effect: 'carousel',
      afterMotion: 'grow',
      aroundOpacity: 80
    });
    expect(plan.durationMs).toBe(900);
    expect(plan.totalDurationMs).toBe(900);
    expect(plan.drift).toBeNull();
    expect(plan.unitCount).toBe(2);
    expect(plan.delays).toEqual([0, 0]);

    const mid = evaluateLyricMotion(plan, 450);
    expect(mid.done).toBe(false);
    const spring = 1 - (1 + 4.6) * Math.exp(-4.6);
    expect(mid.carousel?.spring).toBeCloseTo(spring, 6);
    expect(mid.carousel?.offsetFraction).toBeCloseTo(1 - spring, 6);
    expect(mid.carousel?.around).toBeCloseTo(0.8);
    for (const unit of mid.units) {
      expect(unit.opacity).toBe(1);
      expect(unit.dyEm).toBe(0);
    }

    const end = evaluateLyricMotion(plan, 900);
    expect(end.done).toBe(true);
    expect(end.carousel?.spring).toBe(1);
    expect(end.carousel?.offsetFraction).toBe(0);
  });

  it('gives every effect a moving mid frame and settles exactly to static text', () => {
    const text = 'Grace and peace\nfrom God above';
    for (const entry of LYRIC_MOTION_EFFECTS) {
      const effect = entry.id;
      if (effect === 'none') {
        const offPlan = buildLyricMotionPlan(text, { effect });
        expect(offPlan.durationMs).toBe(0);
        expect(evaluateLyricMotion(offPlan, 0).done).toBe(true);
        continue;
      }
      const plan = buildLyricMotionPlan(text, { effect, durationMs: 1000 });
      const mid = evaluateLyricMotion(plan, 400);
      expect(mid.done, effect).toBe(false);
      if (effect === 'carousel') {
        expect(mid.carousel?.offsetFraction, effect).toBeGreaterThan(0);
      } else {
        const changed = mid.units.some(
          unit =>
            unit.opacity < 0.999 ||
            Math.abs(unit.dxEm) > 1e-9 ||
            Math.abs(unit.dyEm) > 1e-9 ||
            Math.abs(unit.dyHeight) > 1e-9 ||
            Math.abs(unit.scaleX - 1) > 1e-9 ||
            Math.abs(unit.scaleY - 1) > 1e-9 ||
            Math.abs(unit.rotate) > 1e-9 ||
            unit.blurEm > 1e-9 ||
            unit.letterSpacingEm > 1e-9 ||
            (typeof unit.clipX === 'number' && unit.clipX < 0.999) ||
            (typeof unit.clipY === 'number' && unit.clipY < 0.999)
        );
        expect(changed, effect).toBe(true);
      }

      const end = evaluateLyricMotion(plan, plan.totalDurationMs);
      expect(end.done, effect).toBe(true);
      for (const unit of end.units) {
        expect(unit.opacity, effect).toBe(1);
        expect(unit.dxEm, effect).toBe(0);
        expect(unit.dyEm, effect).toBe(0);
        expect(unit.dyHeight, effect).toBe(0);
        expect(unit.scaleX, effect).toBe(1);
        expect(unit.scaleY, effect).toBe(1);
        expect(unit.rotate, effect).toBe(0);
        expect(unit.blurEm, effect).toBe(0);
        expect(unit.letterSpacingEm, effect).toBe(0);
        expect(unit.clipX, effect).toBeUndefined();
        expect(unit.clipY, effect).toBeUndefined();
      }
      if (effect === 'carousel') {
        expect(end.carousel?.offsetFraction, effect).toBe(0);
      }
    }
  });

  it('keeps the reference clip, blur and fold curves distinct', () => {
    const rate = { durationMs: 1000 };

    const rise = buildLyricMotionPlan('x', { effect: 'rise', ...rate });
    const riseUnit = evaluateLyricMotion(rise, 400).units[0];
    const riseT = (0.4 - 0.3) / 0.7;
    expect(riseUnit.opacity).toBeCloseTo(smooth(riseT), 6);
    expect(riseUnit.dyHeight).toBeCloseTo(0.015 * Math.pow(1 - riseT, 3), 6);

    const focus = buildLyricMotionPlan('x', { effect: 'focus-characters', ...rate });
    const focusUnit = evaluateLyricMotion(focus, 400).units[0];
    const focusT = (0.4 - 0.12) / (0.88 - 0.56);
    const focusBase = smooth(focusT);
    expect(focusUnit.blurEm).toBeCloseTo(0.16 * (1 - focusBase), 6);
    expect(focusUnit.opacity).toBeCloseTo(smooth(focusT / 0.68), 6);

    const unveil = buildLyricMotionPlan('x', { effect: 'unveil-lines', ...rate });
    const unveilUnit = evaluateLyricMotion(unveil, 400).units[0];
    const unveilT = (0.4 - 0.12) / (0.88 - 0.4);
    expect(unveilUnit.clipX).toBeCloseTo(smooth(unveilT), 6);
    expect(unveilUnit.opacity).toBeCloseTo(smooth(unveilT / 0.22), 6);

    const curtain = buildLyricMotionPlan('x', { effect: 'curtain-lines', ...rate });
    const curtainUnit = evaluateLyricMotion(curtain, 200).units[0];
    const curtainT = (0.2 - 0.12) / (0.88 - 0.4);
    const curtainU = 1 - curtainT;
    expect(curtainUnit.clipY).toBeCloseTo(
      Math.min(1, Math.max(0, 1.35 - 1.6 * Math.pow(curtainU, 3))),
      6
    );
    expect(curtainUnit.dyEm).toBeCloseTo(1.6 * Math.pow(curtainU, 3), 6);
    expect(curtainUnit.opacity).toBeCloseTo(smooth(curtainT / 0.38), 6);

    const fold = buildLyricMotionPlan('x', { effect: 'fold-words', ...rate });
    const foldUnit = evaluateLyricMotion(fold, 400).units[0];
    const foldT = (0.4 - 0.12) / (0.88 - 0.4);
    const foldU = 1 - foldT;
    expect(foldUnit.scaleY).toBeCloseTo(1 - foldU * foldU * (1 - 1.8 * foldT), 6);
  });

  it('drifts after the entrance for eight seconds and clamps at the end', () => {
    const grow = buildLyricMotionPlan('x', {
      effect: 'fade',
      durationMs: 300,
      afterMotion: 'grow',
      amount: 'standard'
    });
    expect(grow.drift).not.toBeNull();
    expect(evaluateLyricMotion(grow, 299).drift).toEqual({ scale: 1, dyHeight: 0, amount: 0 });
    const mid = evaluateLyricMotion(grow, 300 + 4000);
    expect(mid.drift.amount).toBeCloseTo(0.02, 6);
    expect(mid.drift.scale).toBeCloseTo(1.02, 6);
    expect(mid.drift.dyHeight).toBe(0);
    expect(evaluateLyricMotion(grow, 300 + 20000).drift.scale).toBeCloseTo(1.04, 6);

    const shrink = buildLyricMotionPlan('x', {
      effect: 'fade',
      durationMs: 300,
      afterMotion: 'shrink',
      amount: 'subtle'
    });
    expect(evaluateLyricMotion(shrink, 300 + 4000).drift.scale).toBeCloseTo(0.99, 6);
    expect(evaluateLyricMotion(shrink, 300 + 8000).drift.scale).toBeCloseTo(0.98, 6);

    const up = buildLyricMotionPlan('x', {
      effect: 'fade',
      durationMs: 300,
      afterMotion: 'up',
      amount: 'standard'
    });
    expect(evaluateLyricMotion(up, 300 + 4000).drift.dyHeight).toBeCloseTo(-0.01, 6);
    expect(evaluateLyricMotion(up, 300 + 8000).drift.dyHeight).toBeCloseTo(-0.02, 6);

    const down = buildLyricMotionPlan('x', {
      effect: 'fade',
      durationMs: 300,
      afterMotion: 'down',
      amount: 'dramatic'
    });
    expect(evaluateLyricMotion(down, 300 + 4000).drift.dyHeight).toBeCloseTo(0.0175, 6);
    expect(evaluateLyricMotion(down, 300 + 8000).drift.dyHeight).toBeCloseTo(0.035, 6);
  });
});

describe('lyric motion rendering', () => {
  it('renders the animated DOM wrapper when enabled and raw text when off', () => {
    const motionTheme: Theme = {
      ...baseTheme,
      lyricMotion: { effect: 'words', durationMs: 800 }
    };
    const enabled = renderToStaticMarkup(
      React.createElement(SlideTextBands, { slide: baseSlide, theme: motionTheme })
    );
    expect(enabled).toContain('data-lyric-motion="words"');
    expect(enabled).toContain('data-lyric-motion-active="true"');
    expect(enabled).toContain('Grace');
    expect(enabled).toContain('peace');

    const off = renderToStaticMarkup(
      React.createElement(SlideTextBands, {
        slide: baseSlide,
        theme: { ...baseTheme, lyricMotion: { effect: 'none' } }
      })
    );
    expect(off).not.toContain('data-lyric-motion');
    expect(off).toContain('Grace and peace');
  });

  it('groups character animation per word and omits first-frame entrance offsets', () => {
    const charTheme: Theme = {
      ...baseTheme,
      lyricMotion: { effect: 'characters', durationMs: 800 }
    };
    const chars = renderToStaticMarkup(
      React.createElement(SlideTextBands, { slide: baseSlide, theme: charTheme })
    );
    // baseSlide has three words; each word stays unbreakable.
    expect(chars.match(/white-space:nowrap/g) ?? []).toHaveLength(3);
    expect(chars).toContain('G');
    expect(chars).toContain('r');

    const slideTheme: Theme = {
      ...baseTheme,
      lyricMotion: { effect: 'slide-lines', durationMs: 1000 }
    };
    const firstFrame = renderToStaticMarkup(
      React.createElement(SlideTextBands, { slide: baseSlide, theme: slideTheme })
    );
    expect(firstFrame).not.toContain('translate3d');
  });

  it('paints animated slide content on the Canvas path and keeps static fallback exact', () => {
    const sceneTheme: Theme = {
      ...baseTheme,
      lyricMotion: { effect: 'words', durationMs: 1440 }
    };
    const scene = createScene('Lyrics', {
      elements: [
        createTextElement({
          binding: 'slide.content',
          content: '',
          frame: { x: 100, y: 300, width: 1720, height: 480 },
          fontSize: 80,
          padding: 0
        })
      ]
    });

    const staticCanvas = createCanvasContext();
    drawScene(
      staticCanvas.ctx,
      scene,
      {
        slide: baseSlide,
        theme: { ...baseTheme, lyricMotion: { effect: 'none' } },
        timeMs: 0
      },
      1920,
      1080
    );
    expect(staticCanvas.calls.fillText.map(call => call.text)).toEqual(['Grace and peace']);

    const animatedCanvas = createCanvasContext();
    drawScene(
      animatedCanvas.ctx,
      scene,
      {
        slide: baseSlide,
        theme: sceneTheme,
        timeMs: 0,
        lyricMotionElapsedMs: 1000
      },
      1920,
      1080
    );
    expect(animatedCanvas.calls.fillText.map(call => call.text)).toEqual([
      'Grace',
      'and',
      'peace'
    ]);

    const reducedCanvas = createCanvasContext();
    drawScene(
      reducedCanvas.ctx,
      scene,
      {
        slide: baseSlide,
        theme: sceneTheme,
        timeMs: 0,
        lyricMotionElapsedMs: 1000,
        lyricMotionReducedMotion: true
      },
      1920,
      1080
    );
    expect(reducedCanvas.calls.fillText.map(call => call.text)).toEqual(['Grace and peace']);

    // Static text elements are not lyric content and never inherit motion.
    const staticTextScene = createScene('Label', {
      elements: [
        createTextElement({
          content: 'Welcome',
          frame: { x: 100, y: 300, width: 900, height: 200 },
          fontSize: 60,
          padding: 0
        })
      ]
    });
    const labelCanvas = createCanvasContext();
    drawScene(
      labelCanvas.ctx,
      staticTextScene,
      {
        slide: baseSlide,
        theme: sceneTheme,
        timeMs: 0,
        lyricMotionElapsedMs: 1000
      },
      1920,
      1080
    );
    expect(labelCanvas.calls.fillText.map(call => call.text)).toEqual(['Welcome']);
  });

  it('clips unveil and curtain motion in screen space on Canvas', () => {
    const sceneTheme: Theme = {
      ...baseTheme,
      lyricMotion: { effect: 'unveil-lines', durationMs: 1000 }
    };
    const scene = createScene('Unveil', {
      elements: [
        createTextElement({
          binding: 'slide.content',
          content: '',
          frame: { x: 100, y: 300, width: 1720, height: 480 },
          fontSize: 80,
          padding: 0
        })
      ]
    });
    const unveilCanvas = createCanvasContext();
    drawScene(
      unveilCanvas.ctx,
      scene,
      {
        slide: baseSlide,
        theme: sceneTheme,
        timeMs: 0,
        lyricMotionElapsedMs: 400
      },
      1920,
      1080
    );
    expect(unveilCanvas.calls.clip).toBeGreaterThan(0);
    expect(unveilCanvas.calls.rect.length).toBeGreaterThan(0);

    const curtainCanvas = createCanvasContext();
    drawScene(
      curtainCanvas.ctx,
      scene,
      {
        slide: baseSlide,
        theme: { ...baseTheme, lyricMotion: { effect: 'curtain-lines', durationMs: 1000 } },
        timeMs: 0,
        lyricMotionElapsedMs: 200
      },
      1920,
      1080
    );
    expect(curtainCanvas.calls.clip).toBeGreaterThan(0);
    expect(curtainCanvas.calls.rect.length).toBeGreaterThan(0);
  });
});
