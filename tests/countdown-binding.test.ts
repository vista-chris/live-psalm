import { describe, expect, it } from 'vitest';
import type { Theme } from '../src/types/presentation';
import { resolveText } from '../src/scene/render';
import { createTextElement } from '../src/scene/types';
import { formatCountdownText } from '../src/utils/countdownText';

const theme = { name: 'Test theme' } as Theme;
const element = createTextElement({ binding: 'countdown.text', content: '05:00' });

describe('Countdown scene text binding', () => {
  it('uses the active countdown text instead of the static fallback', () => {
    expect(resolveText(element, { slide: null, theme, countdownText: '04:59' })).toBe('04:59');
    expect(resolveText(element, { slide: null, theme, countdownText: '+00:12' })).toBe('+00:12');
    expect(resolveText(element, { slide: null, theme })).toBe('');
  });

  it('formats the active countdown consistently for scene text', () => {
    expect(formatCountdownText(0)).toBe('00:00');
    expect(formatCountdownText(65)).toBe('01:05');
    expect(formatCountdownText(3661)).toBe('1:01:01');
    expect(formatCountdownText(86400 + 3723)).toBe('1d 01:02:03');
    expect(formatCountdownText(-61)).toBe('+01:01');
  });
});
