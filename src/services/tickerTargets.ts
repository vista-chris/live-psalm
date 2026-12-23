import type { AppSettings, TickerTarget } from '../types/presentation';

/** Every screen that can carry the live announcement crawl. */
export const TICKER_TARGET_OPTIONS: {
  id: TickerTarget;
  label: string;
  hint: string;
}[] = [
  { id: 'audience', label: 'Audience screen', hint: 'Projector output' },
  { id: 'stage', label: 'Stage display', hint: 'Confidence monitor' },
  { id: 'led', label: 'LED wall', hint: 'Overflow / IMAG wall' },
  { id: 'stream', label: 'Broadcast', hint: 'Broadcast monitor stream overlay' }
];

/**
 * What the ticker did before it had a setting: the projector and the stream
 * overlay. Stage and LED walls were silent, so they stay off by default.
 */
export const DEFAULT_TICKER_TARGETS: TickerTarget[] = ['audience', 'stream'];

const VALID_TARGETS = new Set<string>(TICKER_TARGET_OPTIONS.map(option => option.id));

export function isTickerTarget(value: unknown): value is TickerTarget {
  return typeof value === 'string' && VALID_TARGETS.has(value);
}

/**
 * Canonical, order-stable target list.
 *
 * A missing value means "never configured" and yields the default. An explicit
 * empty array is a real choice — the operator turned the ticker off everywhere —
 * so it is preserved instead of silently falling back.
 */
export function normaliseTickerTargets(value: unknown): TickerTarget[] {
  if (!Array.isArray(value)) return [...DEFAULT_TICKER_TARGETS];
  const selected = new Set(value.filter(isTickerTarget));
  return TICKER_TARGET_OPTIONS.map(option => option.id).filter(id => selected.has(id));
}

export function tickerTargetsFromSettings(settings?: AppSettings | null): TickerTarget[] {
  return normaliseTickerTargets(settings?.tickerTargets);
}

export function tickerVisibleOn(targets: TickerTarget[], target: TickerTarget): boolean {
  return targets.includes(target);
}
