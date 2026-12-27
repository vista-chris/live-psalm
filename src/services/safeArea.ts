import type { SafeAreaMargins } from '../types/presentation';

/** Safe margins are percentages of the 16:9 frame, matching myPresenter. */
export const SAFE_AREA_MIN_PERCENT = 0;
export const SAFE_AREA_MAX_PERCENT = 45;
export const SAFE_AREA_DEFAULT_PERCENT = 5;

export const DEFAULT_SAFE_MARGINS: SafeAreaMargins = {
  top: SAFE_AREA_DEFAULT_PERCENT,
  right: SAFE_AREA_DEFAULT_PERCENT,
  bottom: SAFE_AREA_DEFAULT_PERCENT,
  left: SAFE_AREA_DEFAULT_PERCENT
};

function clampMargin(value: unknown, fallback: number): number {
  const numeric = typeof value === 'number' ? value : Number(value);
  if (!Number.isFinite(numeric)) return fallback;
  return Math.min(SAFE_AREA_MAX_PERCENT, Math.max(SAFE_AREA_MIN_PERCENT, numeric));
}

/**
 * Resolve persisted or partial theme margins into four finite percentages.
 * Missing or invalid values fall back to the standard 5% safe area, and
 * out-of-range values are clamped so text can never be pushed off-frame.
 */
export function normaliseSafeMargins(
  margins?: Partial<SafeAreaMargins> | null
): SafeAreaMargins {
  return {
    top: clampMargin(margins?.top, DEFAULT_SAFE_MARGINS.top),
    right: clampMargin(margins?.right, DEFAULT_SAFE_MARGINS.right),
    bottom: clampMargin(margins?.bottom, DEFAULT_SAFE_MARGINS.bottom),
    left: clampMargin(margins?.left, DEFAULT_SAFE_MARGINS.left)
  };
}

export function safeMarginsEqual(
  a: Partial<SafeAreaMargins> | null | undefined,
  b: Partial<SafeAreaMargins> | null | undefined
): boolean {
  const left = normaliseSafeMargins(a);
  const right = normaliseSafeMargins(b);
  return (
    left.top === right.top &&
    left.right === right.right &&
    left.bottom === right.bottom &&
    left.left === right.left
  );
}

export function isDefaultSafeArea(margins?: Partial<SafeAreaMargins> | null): boolean {
  return safeMarginsEqual(margins, DEFAULT_SAFE_MARGINS);
}

/**
 * Design-space padding for the shared 1920×1080 slide renderer. Vertical
 * margins are a percentage of the frame height and horizontal margins of the
 * frame width, as in myPresenter's safeFrame().
 */
export function safeAreaDesignPadding(margins?: Partial<SafeAreaMargins> | null): {
  top: number;
  right: number;
  bottom: number;
  left: number;
} {
  const safe = normaliseSafeMargins(margins);
  const round = (value: number) => Math.round(value * 100) / 100;
  return {
    top: round((safe.top / 100) * 1080),
    right: round((safe.right / 100) * 1920),
    bottom: round((safe.bottom / 100) * 1080),
    left: round((safe.left / 100) * 1920)
  };
}

export function formatSafeMargin(value: number): string {
  const rounded = Math.round(value * 10) / 10;
  return Number.isInteger(rounded) ? String(rounded) : rounded.toFixed(1);
}
