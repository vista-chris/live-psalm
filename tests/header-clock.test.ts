import React from 'react';
import { renderToStaticMarkup } from 'react-dom/server';
import { describe, expect, it } from 'vitest';
import {
  HeaderClock,
  formatClockDate,
  formatClockTime
} from '../src/components/HeaderClock';

describe('header clock', () => {
  it('formats 24-hour local time with padded seconds', () => {
    expect(formatClockTime(new Date(2026, 0, 2, 3, 4, 5))).toBe('03:04:05');
    expect(formatClockTime(new Date(2026, 0, 2, 23, 59, 59))).toBe('23:59:59');
  });

  it('formats a readable local date for the tooltip', () => {
    const date = new Date(2026, 11, 27, 9, 30, 0);
    const formatted = formatClockDate(date);
    expect(typeof formatted).toBe('string');
    expect(formatted.length).toBeGreaterThan(4);
    expect(formatted).toContain('2026');
  });

  it('renders an accessible time element', () => {
    const html = renderToStaticMarkup(React.createElement(HeaderClock));
    expect(html).toContain('data-testid="header-clock"');
    expect(html).toMatch(/<time[^>]*datetime="[^"]+"/i);
    expect(html).toMatch(/\d{2}:\d{2}:\d{2}/);
    expect(html).toContain('Local time');
    // Text-only clock: no decorative icon.
    expect(html).not.toContain('<svg');
  });
});
