import React from 'react';
import { renderToStaticMarkup } from 'react-dom/server';
import { describe, expect, it } from 'vitest';
import type { Slide, Theme } from '../src/types/presentation';
import { SlideTextBands } from '../src/components/SlideTextBands';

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
  id: 'slide-test',
  title: 'MARK 4:1',
  content: 'And again He began to teach by the sea.',
  subtitle: 'New King James Version (NKJV)',
  sectionLabel: 'Scripture'
};

const markup = (theme: Theme) =>
  renderToStaticMarkup(React.createElement(SlideTextBands, { slide, theme }));

describe('slide band placement', () => {
  it('defaults to the current edge layout', () => {
    const html = markup(baseTheme);
    expect(html).toContain('flex:1 1 0%');
    expect(html).not.toContain('max-height:68%');
    expect(html).not.toContain('row-gap:18px');
  });

  it('groups the top, main and bottom bands when close-to-main is selected', () => {
    const html = markup({ ...baseTheme, bandPlacement: 'grouped' });
    expect(html).toContain('flex:0 1 auto');
    expect(html).toContain('max-height:68%');
    expect(html).toContain('justify-content:center');
    expect(html).toContain('row-gap:18px');
  });

  it('anchors the grouped stack using the main vertical alignment', () => {
    expect(markup({ ...baseTheme, bandPlacement: 'grouped', mainVerticalAlign: 'top' })).toContain(
      'justify-content:flex-start'
    );
    expect(markup({ ...baseTheme, bandPlacement: 'grouped', mainVerticalAlign: 'bottom' })).toContain(
      'justify-content:flex-end'
    );
  });
});
