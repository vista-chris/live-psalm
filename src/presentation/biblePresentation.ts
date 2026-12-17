import type { Slide } from '../types/presentation';
import { createSlide, createTextObject } from './defaults';
import type { PresentationDocument, PresentationSlide, PresentationTheme } from './types';

/**
 * Converts a passage produced by the Bible browser into a normal, editable
 * Presentation Document. Every source verse becomes one slide with an editable
 * reference heading and Scripture text object. The original `Slide` values are
 * never mutated.
 */
export function bibleSlideToPresentationSlide(
  source: Slide,
  index: number,
  theme: PresentationTheme
): PresentationSlide {
  const base = createSlide(index, theme);
  const reference =
    source.title?.trim() ||
    (source.bibleMeta
      ? `${source.bibleMeta.displayBook || source.bibleMeta.book} ${source.bibleMeta.chapter}:${source.bibleMeta.verse}`
      : '') ||
    `Verse ${index + 1}`;

  const referenceObject = createTextObject(
    {
      name: 'Scripture reference',
      content: reference,
      x: 160,
      y: 86,
      width: 1600,
      height: 76,
      fontFamily: theme.headingFont,
      fontSize: 44,
      fontWeight: 700,
      color: theme.accentAltColor,
      align: 'left',
      verticalAlign: 'middle',
      lineHeight: 1.1,
      zIndex: 2
    },
    theme
  );
  const textObject = createTextObject(
    {
      name: 'Scripture text',
      content: source.content || '',
      x: 160,
      y: 188,
      width: 1600,
      height: 780,
      fontFamily: theme.bodyFont,
      fontSize: theme.bodySize,
      fontWeight: 500,
      color: theme.textColor,
      align: 'center',
      verticalAlign: 'middle',
      lineHeight: 1.35,
      zIndex: 1
    },
    theme
  );

  return {
    ...base,
    name: reference,
    objects: [textObject, referenceObject],
    notes: [source.subtitle, source.speakerNotes].filter(Boolean).join('\n')
  };
}

/**
 * Replaces a freshly-created presentation's placeholder slide with one slide
 * per supplied verse, preserving the store-provided id, title and theme.
 */
export function createPresentationFromBibleSlides(
  document: PresentationDocument,
  sourceSlides: Slide[],
  now: number = Date.now()
): PresentationDocument {
  if (sourceSlides.length === 0) return document;
  return {
    ...document,
    updatedAt: now,
    slides: sourceSlides.map((slide, index) =>
      bibleSlideToPresentationSlide(slide, index, document.theme)
    ),
    metadata: {
      ...document.metadata,
      description: document.metadata?.description || sourceSlides[0]?.subtitle || undefined,
      tags: Array.from(new Set([...(document.metadata?.tags || []), 'Bible']))
    }
  };
}
