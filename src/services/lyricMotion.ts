import type {
  LyricAfterMotion,
  LyricMotionAmount,
  LyricMotionEffect,
  LyricMotionSettings,
  LyricRevealDirection
} from '../types/presentation';

/**
 * Shared lyric/scripture entrance motion.
 *
 * The timing and group ordering mirror myPresenter's lyric reveal engine:
 * the outgoing slide leaves quickly, every word/letter starts inside a fixed
 * entrance clock (staggering narrows on longer text instead of extending the
 * song), and the final frame is exactly the static slide. The same plan is
 * evaluated by the DOM text renderer and the Canvas broadcast/scene painters.
 */

export const LYRIC_MOTION_MIN_MS = 100;
export const LYRIC_MOTION_MAX_MS = 10000;
export const LYRIC_MOTION_DRIFT_MS = 8000;

const OUT = 0.18;
const IN = 0.12;
const RISE = 0.012;
const FOCUS_SPREAD = 0.56;
const SPREAD = 0.4;
/** Reference carousel spring rate across the whole roll (carousel.rs). */
const CAROUSEL_RATE = 9.2;

export type LyricMotionGroup = 'line' | 'word' | 'character';

export const LYRIC_MOTION_EFFECTS: { id: LyricMotionEffect; label: string }[] = [
  { id: 'none', label: 'Off (static text)' },
  { id: 'fade', label: 'Fade' },
  { id: 'rise', label: 'Rise' },
  { id: 'lines', label: 'Lines' },
  { id: 'words', label: 'Words' },
  { id: 'characters', label: 'Characters' },
  { id: 'focus-characters', label: 'Focus characters' },
  { id: 'focus-words', label: 'Focus words' },
  { id: 'pop-words', label: 'Pop words' },
  { id: 'wave-characters', label: 'Wave characters' },
  { id: 'slide-lines', label: 'Slide lines' },
  { id: 'zoom-lines', label: 'Zoom lines' },
  { id: 'light-sweep', label: 'Light sweep' },
  { id: 'unveil-lines', label: 'Unveil lines' },
  { id: 'curtain-lines', label: 'Curtain lines' },
  { id: 'gather-lines', label: 'Gather lines' },
  { id: 'cascade-letters', label: 'Cascade letters' },
  { id: 'swing-words', label: 'Swing words' },
  { id: 'bounce-words', label: 'Bounce words' },
  { id: 'fold-words', label: 'Fold words' },
  { id: 'scatter-letters', label: 'Scatter letters' },
  { id: 'elastic-lines', label: 'Elastic lines' },
  { id: 'carousel', label: 'Carousel' }
];

export const LYRIC_MOTION_EFFECT_IDS = new Set<LyricMotionEffect>(
  LYRIC_MOTION_EFFECTS.map(entry => entry.id).concat('off')
);

export const LYRIC_MOTION_DIRECTIONS: { id: LyricRevealDirection; label: string }[] = [
  { id: 'start', label: 'Start' },
  { id: 'center', label: 'Center' },
  { id: 'end', label: 'End' }
];

export const LYRIC_MOTION_AFTER: { id: LyricAfterMotion; label: string }[] = [
  { id: 'none', label: 'Still' },
  { id: 'grow', label: 'Grow' },
  { id: 'shrink', label: 'Shrink' },
  { id: 'up', label: 'Up' },
  { id: 'down', label: 'Down' }
];

export const LYRIC_MOTION_AMOUNTS: { id: LyricMotionAmount; label: string }[] = [
  { id: 'subtle', label: 'Subtle' },
  { id: 'standard', label: 'Standard' },
  { id: 'dramatic', label: 'Dramatic' }
];

/** The myPresenter "by mood" shortcuts. Selecting one writes its timing. */
export interface LyricMotionMood {
  id: string;
  label: string;
  effect: LyricMotionEffect;
  durationMs: number;
  direction: LyricRevealDirection;
}

export const LYRIC_MOTION_MOODS: LyricMotionMood[] = [
  { id: 'reflective', label: 'Reflective', effect: 'focus-characters', durationMs: 1800, direction: 'start' },
  { id: 'peaceful', label: 'Peaceful', effect: 'focus-words', durationMs: 1280, direction: 'start' },
  { id: 'reverent', label: 'Reverent', effect: 'zoom-lines', durationMs: 1100, direction: 'start' },
  { id: 'gentle', label: 'Gentle', effect: 'fade', durationMs: 650, direction: 'start' },
  { id: 'majestic', label: 'Majestic', effect: 'rise', durationMs: 950, direction: 'start' },
  { id: 'prayer', label: 'Prayer', effect: 'words', durationMs: 1440, direction: 'start' },
  { id: 'radiant', label: 'Radiant', effect: 'light-sweep', durationMs: 1640, direction: 'start' },
  { id: 'hopeful', label: 'Hopeful', effect: 'unveil-lines', durationMs: 1220, direction: 'start' },
  { id: 'dawn', label: 'Dawn', effect: 'curtain-lines', durationMs: 1050, direction: 'start' },
  { id: 'spacious', label: 'Spacious', effect: 'gather-lines', durationMs: 1480, direction: 'start' },
  { id: 'rain', label: 'Rain', effect: 'cascade-letters', durationMs: 1350, direction: 'start' },
  { id: 'joyful', label: 'Joyful', effect: 'pop-words', durationMs: 480, direction: 'start' },
  { id: 'celebration', label: 'Celebration', effect: 'wave-characters', durationMs: 620, direction: 'center' },
  { id: 'dynamic', label: 'Dynamic', effect: 'slide-lines', durationMs: 440, direction: 'start' },
  { id: 'bold', label: 'Bold', effect: 'lines', durationMs: 340, direction: 'start' },
  { id: 'bright', label: 'Bright', effect: 'characters', durationMs: 540, direction: 'center' },
  { id: 'playful', label: 'Playful', effect: 'swing-words', durationMs: 660, direction: 'start' },
  { id: 'groove', label: 'Groove', effect: 'bounce-words', durationMs: 580, direction: 'start' },
  { id: 'confident', label: 'Confident', effect: 'fold-words', durationMs: 530, direction: 'center' },
  { id: 'sparkle', label: 'Sparkle', effect: 'scatter-letters', durationMs: 760, direction: 'center' },
  { id: 'triumphant', label: 'Triumphant', effect: 'elastic-lines', durationMs: 520, direction: 'start' }
];

const CHARACTER_EFFECTS = new Set<LyricMotionEffect>([
  'characters',
  'focus-characters',
  'wave-characters',
  'light-sweep',
  'cascade-letters',
  'scatter-letters'
]);

const WORD_EFFECTS = new Set<LyricMotionEffect>([
  'words',
  'focus-words',
  'pop-words',
  'bounce-words',
  'swing-words',
  'fold-words'
]);

/**
 * Reference `_split`/`_duration` defaults (entrance.dart): split reveals use a
 * fixed 1.44 s deadline, Fade/Rise use the 0.25 s entrance, and Carousel rolls
 * at its own 0.9 s spring. Song-direction presets may still store an explicit
 * duration; these are the defaults when no duration was chosen.
 */
const UNSPLIT_EFFECTS = new Set<LyricMotionEffect>(['none', 'off', 'fade', 'rise', 'carousel']);

export function lyricMotionDefaultDuration(effect: LyricMotionEffect): number {
  if (effect === 'none' || effect === 'off') return 0;
  if (effect === 'carousel') return 900;
  if (!UNSPLIT_EFFECTS.has(effect)) return 1440;
  return 250;
}

const AMOUNT_SCALE: Record<LyricMotionAmount, number> = {
  subtle: 0.02,
  standard: 0.04,
  dramatic: 0.07
};

export interface ResolvedLyricMotionSettings {
  effect: LyricMotionEffect;
  durationMs?: number;
  direction: LyricRevealDirection;
  afterMotion: LyricAfterMotion;
  amount: LyricMotionAmount;
  adaptive: boolean;
  aroundOpacity: number;
}

export const DEFAULT_LYRIC_MOTION: ResolvedLyricMotionSettings = {
  effect: 'none',
  direction: 'start',
  afterMotion: 'none',
  amount: 'subtle',
  adaptive: false,
  aroundOpacity: 35
};

function clamp(value: number, min: number, max: number): number {
  return Math.min(max, Math.max(min, value));
}

export function normaliseLyricMotionSettings(
  input?: LyricMotionSettings | null
): ResolvedLyricMotionSettings {
  if (!input || typeof input !== 'object') return { ...DEFAULT_LYRIC_MOTION };
  const rawEffect = input.effect;
  const effect: LyricMotionEffect =
    rawEffect === 'off'
      ? 'none'
      : rawEffect && LYRIC_MOTION_EFFECT_IDS.has(rawEffect)
      ? rawEffect
      : 'none';
  const rawDuration = Number(input.durationMs);
  const durationMs =
    Number.isFinite(rawDuration) && rawDuration > 0
      ? Math.round(clamp(rawDuration, LYRIC_MOTION_MIN_MS, LYRIC_MOTION_MAX_MS))
      : undefined;
  const direction: LyricRevealDirection =
    input.direction === 'center' || input.direction === 'end' || input.direction === 'start'
      ? input.direction
      : 'start';
  const afterMotion: LyricAfterMotion =
    input.afterMotion === 'grow' ||
    input.afterMotion === 'shrink' ||
    input.afterMotion === 'up' ||
    input.afterMotion === 'down' ||
    input.afterMotion === 'none'
      ? input.afterMotion
      : 'none';
  const amount: LyricMotionAmount =
    input.amount === 'standard' || input.amount === 'dramatic' || input.amount === 'subtle'
      ? input.amount
      : 'subtle';
  const rawAround = Number(input.aroundOpacity);
  const aroundOpacity = Number.isFinite(rawAround) ? clamp(rawAround, 0, 100) : 35;
  return {
    effect,
    durationMs,
    direction,
    afterMotion,
    amount,
    adaptive: input.adaptive === true,
    aroundOpacity
  };
}

export function isLyricMotionEnabled(settings?: LyricMotionSettings | null): boolean {
  const effect = normaliseLyricMotionSettings(settings).effect;
  return effect !== 'none' && effect !== 'off';
}

export function lyricMotionGroup(effect: LyricMotionEffect): LyricMotionGroup {
  if (CHARACTER_EFFECTS.has(effect)) return 'character';
  if (WORD_EFFECTS.has(effect)) return 'word';
  return 'line';
}

/** Whether the reveal divides the text into timed groups and uses a direction. */
export function lyricMotionSplits(effect: LyricMotionEffect): boolean {
  return !UNSPLIT_EFFECTS.has(effect);
}

export function lyricMotionSupportsAfterMotion(effect: LyricMotionEffect): boolean {
  return effect !== 'none' && effect !== 'off' && effect !== 'carousel';
}

/** Entrance length, including the dense-text adaptive upper bound. */
export function lyricMotionDurationMs(
  settings: LyricMotionSettings | null | undefined,
  text = ''
): number {
  const resolved = normaliseLyricMotionSettings(settings);
  if (resolved.effect === 'none' || resolved.effect === 'off') return 0;
  const base = resolved.durationMs ?? lyricMotionDefaultDuration(resolved.effect);
  let duration = clamp(base, LYRIC_MOTION_MIN_MS, LYRIC_MOTION_MAX_MS);
  if (resolved.adaptive && resolved.effect !== 'carousel') {
    const letters = Array.from(text).slice(0, 96).length;
    const adaptiveCap = clamp(1800 - 12 * letters, 480, 1440);
    duration = Math.min(duration, adaptiveCap);
  }
  return Math.round(duration);
}

export function lyricMotionTotalMs(
  settings: LyricMotionSettings | null | undefined,
  text = ''
): number {
  const resolved = normaliseLyricMotionSettings(settings);
  const duration = lyricMotionDurationMs(resolved, text);
  if (!duration) return 0;
  const drifts = lyricMotionSupportsAfterMotion(resolved.effect) && resolved.afterMotion !== 'none';
  return duration + (drifts ? LYRIC_MOTION_DRIFT_MS : 0);
}

/** Stable key for replaying only when the motion itself changes. */
export function lyricMotionTimingKey(
  settings?: LyricMotionSettings | null,
  text = ''
): string {
  const s = normaliseLyricMotionSettings(settings);
  if (s.effect === 'none' || s.effect === 'off') return 'off';
  return [
    s.effect,
    lyricMotionDurationMs(s, text),
    s.direction,
    s.afterMotion,
    s.amount,
    s.adaptive ? 1 : 0,
    s.aroundOpacity
  ].join('|');
}

export function lyricMotionMoodMatches(
  settings: LyricMotionSettings | null | undefined,
  mood: LyricMotionMood
): boolean {
  const s = normaliseLyricMotionSettings(settings);
  return (
    s.effect === mood.effect &&
    (s.durationMs ?? lyricMotionDefaultDuration(s.effect)) === mood.durationMs &&
    s.direction === mood.direction &&
    s.afterMotion === 'none'
  );
}

export interface LyricMotionToken {
  text: string;
  /** Index into the plan's unit states when this token animates. */
  unitIndex?: number;
}

export interface LyricMotionLine {
  text: string;
  tokens: LyricMotionToken[];
  unitIndices: number[];
}

export interface LyricMotionDrift {
  afterMotion: Exclude<LyricAfterMotion, 'none'>;
  amount: LyricMotionAmount;
  amountScale: number;
  durationMs: number;
}

export interface LyricMotionPlan {
  settings: ResolvedLyricMotionSettings;
  effect: LyricMotionEffect;
  group: LyricMotionGroup;
  durationMs: number;
  totalDurationMs: number;
  lines: LyricMotionLine[];
  unitCount: number;
  delays: number[];
  drift: LyricMotionDrift | null;
}

export interface LyricMotionUnitState {
  delay: number;
  opacity: number;
  dxEm: number;
  dyEm: number;
  /** Movement as a fraction of the output height (Rise / Lines / Words). */
  dyHeight: number;
  scaleX: number;
  scaleY: number;
  rotate: number;
  blurEm: number;
  letterSpacingEm: number;
  /**
   * Horizontal reveal progress, 0–1. Renderers reveal from the line centre
   * (a little wider than the text itself, as in the reference).
   */
  clipX?: number;
  /** Visible height fraction from the top, 0–1, when a vertical clip applies. */
  clipY?: number;
}

export interface LyricMotionCarouselFrame {
  progress: number;
  /** Critically damped spring position, 0 at start and 1 at the deadline. */
  spring: number;
  /** Remaining distance below the final row as a fraction of the column slot. */
  offsetFraction: number;
  /** Neighbour dimming fraction (0–1) from the Carousel setting. */
  around: number;
}

export interface LyricMotionFrame {
  progress: number;
  elapsedMs: number;
  elapsedAfterMs: number;
  units: LyricMotionUnitState[];
  drift: { scale: number; dyHeight: number; amount: number };
  carousel: LyricMotionCarouselFrame | null;
  done: boolean;
}

function smoothstep(t: number): number {
  const value = clamp(t, 0, 1);
  return value * value * (3 - 2 * value);
}

export function lyricMotionOrderDelay(
  index: number,
  count: number,
  direction: LyricRevealDirection
): number {
  if (count <= 1) return 0;
  const last = count - 1;
  if (direction === 'end') return (last - index) / last;
  if (direction === 'center') {
    if (last < 2) return 0;
    return Math.floor(Math.abs(2 * index - last) / 2) / Math.max(1, Math.floor(last / 2));
  }
  return index / last;
}

interface GraphemeSegmenter {
  segment(input: string): Iterable<{ segment: string }>;
}

type GraphemeSegmenterCtor = new (
  locale?: string,
  options?: { granularity: 'grapheme' }
) => GraphemeSegmenter;

let graphemeSegmenter: GraphemeSegmenter | null | undefined;

function splitGraphemes(text: string): string[] {
  if (graphemeSegmenter === undefined) {
    try {
      const Segmenter =
        typeof Intl !== 'undefined'
          ? (Intl as unknown as { Segmenter?: GraphemeSegmenterCtor }).Segmenter
          : undefined;
      graphemeSegmenter = Segmenter
        ? new Segmenter(undefined, { granularity: 'grapheme' })
        : null;
    } catch {
      graphemeSegmenter = null;
    }
  }
  if (!graphemeSegmenter) return Array.from(text);
  return Array.from(graphemeSegmenter.segment(text), entry => entry.segment);
}

function isSpaceOnly(text: string): boolean {
  return /^[\s\u00a0]+$/u.test(text);
}

function tokenizeLine(
  line: string,
  group: LyricMotionGroup
): { text: string; animated: boolean }[] {
  if (!line) return [{ text: '', animated: false }];
  if (group === 'line') {
    return [{ text: line, animated: line.trim().length > 0 }];
  }
  if (group === 'word') {
    const tokens: { text: string; animated: boolean }[] = [];
    const matches = line.match(/\S+|\s+/gu) || [line];
    for (const part of matches) {
      tokens.push({ text: part, animated: !isSpaceOnly(part) });
    }
    return tokens;
  }
  const tokens: { text: string; animated: boolean }[] = [];
  let pendingSpace = '';
  for (const grapheme of splitGraphemes(line)) {
    if (isSpaceOnly(grapheme)) {
      pendingSpace += grapheme;
      continue;
    }
    if (pendingSpace) {
      tokens.push({ text: pendingSpace, animated: false });
      pendingSpace = '';
    }
    tokens.push({ text: grapheme, animated: true });
  }
  if (pendingSpace) tokens.push({ text: pendingSpace, animated: false });
  return tokens;
}

function buildPlanFromLines(
  inputLines: string[],
  settings?: LyricMotionSettings | null
): LyricMotionPlan {
  const resolved = normaliseLyricMotionSettings(settings);
  const group = lyricMotionGroup(resolved.effect);
  const lines: LyricMotionLine[] = [];
  let unitCount = 0;

  for (const rawLine of inputLines) {
    const line = rawLine ?? '';
    const draft = tokenizeLine(line, group);
    const tokens: LyricMotionToken[] = [];
    const unitIndices: number[] = [];
    for (const token of draft) {
      if (token.animated) {
        const unitIndex = unitCount++;
        unitIndices.push(unitIndex);
        tokens.push({ text: token.text, unitIndex });
      } else {
        tokens.push({ text: token.text });
      }
    }
    lines.push({ text: line, tokens, unitIndices });
  }

  const delays: number[] = new Array(unitCount);
  for (let index = 0; index < unitCount; index += 1) {
    if (resolved.effect === 'carousel') {
      // The whole column rolls together; there is no order or stagger.
      delays[index] = 0;
      continue;
    }
    let delay = lyricMotionOrderDelay(index, unitCount, resolved.direction);
    if (resolved.effect === 'scatter-letters' && unitCount > 1) {
      delay = 0.35 * delay + 0.65 * (((index * 37 + 19) % 97) / 96);
    }
    delays[index] = delay;
  }

  const enabled = resolved.effect !== 'none' && resolved.effect !== 'off';
  const durationMs = enabled
    ? lyricMotionDurationMs(resolved, lines.map(line => line.text).join('\n'))
    : 0;
  const drifts =
    enabled &&
    lyricMotionSupportsAfterMotion(resolved.effect) &&
    resolved.afterMotion !== 'none';
  const drift: LyricMotionDrift | null = drifts
    ? {
        afterMotion: resolved.afterMotion as Exclude<LyricAfterMotion, 'none'>,
        amount: resolved.amount,
        amountScale: AMOUNT_SCALE[resolved.amount],
        durationMs: LYRIC_MOTION_DRIFT_MS
      }
    : null;

  return {
    settings: resolved,
    effect: resolved.effect,
    group,
    durationMs,
    totalDurationMs: durationMs + (drift ? drift.durationMs : 0),
    lines,
    unitCount,
    delays,
    drift
  };
}

export function buildLyricMotionPlan(
  text: string,
  settings?: LyricMotionSettings | null
): LyricMotionPlan {
  const normalized = String(text ?? '').replace(/\r\n?/g, '\n');
  return buildPlanFromLines(normalized.split('\n'), settings);
}

/** Canvas painters wrap lines before drawing, so they can plan the wrapped result. */
export function buildLyricMotionPlanFromLines(
  lines: string[],
  settings?: LyricMotionSettings | null
): LyricMotionPlan {
  return buildPlanFromLines(lines.map(line => String(line ?? '').replace(/\r?\n/g, ' ')), settings);
}

function identityUnit(delay: number): LyricMotionUnitState {
  return {
    delay,
    opacity: 1,
    dxEm: 0,
    dyEm: 0,
    dyHeight: 0,
    scaleX: 1,
    scaleY: 1,
    rotate: 0,
    blurEm: 0,
    letterSpacingEm: 0
  };
}

function evaluateUnit(
  plan: LyricMotionPlan,
  index: number,
  progress: number
): LyricMotionUnitState {
  const effect = plan.effect;
  const delay = plan.delays[index] ?? 0;
  if (effect === 'carousel' || effect === 'none' || effect === 'off') {
    return identityUnit(delay);
  }
  const isFadeRise = effect === 'fade' || effect === 'rise';
  const focus = effect === 'focus-characters' || effect === 'focus-words';
  const spread = focus ? FOCUS_SPREAD : SPREAD;
  const t = clamp(
    isFadeRise
      ? (progress - 0.3) / 0.7
      : (progress - IN - spread * delay) / (0.88 - spread),
    0,
    1
  );

  if (t >= 1 && effect !== 'light-sweep') return identityUnit(delay);

  const u = 1 - t;
  // The reference computes blur from smooth(t) before effects override opacity
  // with their own staggered curves.
  const baseOpacity = smoothstep(t);
  let opacity = baseOpacity;
  const state: LyricMotionUnitState = {
    delay,
    opacity,
    dxEm: 0,
    dyEm: 0,
    dyHeight: 0,
    scaleX: 1,
    scaleY: 1,
    rotate: 0,
    blurEm: 0,
    letterSpacingEm: 0
  };
  const alternate = index % 2 === 1;

  switch (effect) {
    case 'fade':
    case 'rise':
      if (effect === 'rise') state.dyHeight = 0.015 * u * u * u;
      break;
    case 'lines':
      state.dyHeight = RISE * u * u * u;
      break;
    case 'words':
      state.dyHeight = RISE * 0.5 * u * u * u;
      break;
    case 'characters':
      break;
    case 'focus-characters':
    case 'focus-words':
      state.blurEm = 0.16 * (1 - baseOpacity);
      opacity = smoothstep(t / 0.68);
      break;
    case 'pop-words':
      opacity = smoothstep(t / 0.48);
      state.scaleX = state.scaleY = 1 - 0.32 * u * u * Math.pow(1 - 2.4 * t, 2);
      break;
    case 'wave-characters':
      opacity = smoothstep(t / 0.56);
      state.dyEm = u * u * (0.42 - 1.6 * t);
      break;
    case 'slide-lines':
      state.dxEm = (alternate ? 0.9 : -0.9) * u * u;
      break;
    case 'zoom-lines': {
      const scale = 1 - 0.12 * u * u;
      state.scaleX = state.scaleY = scale;
      break;
    }
    case 'light-sweep': {
      if (t >= 1) return identityUnit(delay);
      state.blurEm = 0.18 * baseOpacity * (1 - baseOpacity);
      opacity =
        smoothstep((progress - IN) / 0.12) *
        (0.38 + 0.62 * smoothstep(t / 0.6));
      break;
    }
    case 'unveil-lines':
      state.clipX = baseOpacity;
      opacity = smoothstep(t / 0.22);
      break;
    case 'curtain-lines':
      opacity = smoothstep(t / 0.38);
      state.clipY = clamp(1.35 - 1.6 * u * u * u, 0, 1);
      state.dyEm = 1.6 * u * u * u;
      break;
    case 'gather-lines':
      state.letterSpacingEm = 0.1 * u * u;
      break;
    case 'cascade-letters':
      opacity = smoothstep(t / 0.78);
      state.dyEm = -0.72 * u * u;
      break;
    case 'swing-words':
      opacity = smoothstep(t / 0.5);
      state.rotate = (alternate ? 0.24 : -0.24) * u * u * (1 - 2 * t);
      state.dyEm = 0.28 * u * u;
      break;
    case 'bounce-words':
      opacity = smoothstep(t / 0.28);
      state.dyEm = -0.52 * Math.abs(Math.sin(t * Math.PI * 2)) * u * u;
      break;
    case 'fold-words':
      opacity = smoothstep(t / 0.4);
      state.scaleY = 1 - u * u * (1 - 1.8 * t);
      break;
    case 'scatter-letters':
      opacity = smoothstep(t / 0.72);
      state.dyEm = (alternate ? 0.35 : -0.35) * u * u;
      break;
    case 'elastic-lines':
      opacity = smoothstep(t / 0.45);
      state.scaleX = 1 - 0.45 * u * u * (1 - 3 * t);
      break;
  }

  state.opacity = clamp(opacity, 0, 1);
  return state;
}

export function evaluateLyricMotion(
  plan: LyricMotionPlan,
  elapsedMs: number
): LyricMotionFrame {
  const elapsed = Math.max(0, Number.isFinite(elapsedMs) ? elapsedMs : 0);
  const progress = plan.durationMs <= 0 ? 1 : clamp(elapsed / plan.durationMs, 0, 1);
  const units: LyricMotionUnitState[] = new Array(plan.unitCount);
  for (let index = 0; index < plan.unitCount; index += 1) {
    units[index] = evaluateUnit(plan, index, progress);
  }

  let drift: LyricMotionFrame['drift'] = { scale: 1, dyHeight: 0, amount: 0 };
  if (plan.drift) {
    const t = clamp((elapsed - plan.durationMs) / plan.drift.durationMs, 0, 1);
    const amount = smoothstep(t) * plan.drift.amountScale;
    if (plan.drift.afterMotion === 'grow') drift = { scale: 1 + amount, dyHeight: 0, amount };
    else if (plan.drift.afterMotion === 'shrink') drift = { scale: 1 - amount, dyHeight: 0, amount };
    else if (plan.drift.afterMotion === 'up') drift = { scale: 1, dyHeight: -amount / 2, amount };
    else if (plan.drift.afterMotion === 'down') drift = { scale: 1, dyHeight: amount / 2, amount };
  }

  let carousel: LyricMotionFrame['carousel'] = null;
  if (plan.effect === 'carousel' && plan.durationMs > 0) {
    let spring = 1;
    if (progress < 1) {
      const x = CAROUSEL_RATE * progress;
      spring = 1 - (1 + x) * Math.exp(-x);
    }
    carousel = {
      progress,
      spring,
      offsetFraction: progress >= 1 ? 0 : Math.max(0, 1 - spring),
      around: clamp(plan.settings.aroundOpacity, 0, 100) / 100
    };
  }

  return {
    progress,
    elapsedMs: elapsed,
    elapsedAfterMs: Math.max(0, elapsed - plan.durationMs),
    units,
    drift,
    carousel,
    done: plan.totalDurationMs <= 0 || elapsed >= plan.totalDurationMs
  };
}

export function lyricMotionReducedMotion(): boolean {
  try {
    return (
      typeof window !== 'undefined' &&
      typeof window.matchMedia === 'function' &&
      window.matchMedia('(prefers-reduced-motion: reduce)').matches
    );
  } catch {
    return false;
  }
}

/** Exposed for tests and renderers that share the settled state. */
export function lyricMotionFinalFrame(plan: LyricMotionPlan): LyricMotionFrame {
  return evaluateLyricMotion(plan, plan.totalDurationMs);
}

export { OUT as LYRIC_MOTION_OUT, IN as LYRIC_MOTION_IN };
