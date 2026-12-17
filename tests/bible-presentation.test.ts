import { describe, expect, it } from 'vitest';
import { createPresentation } from '../src/presentation/defaults';
import {
  bibleSlideToPresentationSlide,
  createPresentationFromBibleSlides
} from '../src/presentation/biblePresentation';
import { normalisePresentation } from '../src/presentation/defaults';
import { presentationToPlaylistItem } from '../src/presentation/bridge';
import type { Slide } from '../src/types/presentation';
import { ALL_BIBLE_BOOKS } from '../src/components/BibleBrowser';

function passageSlides(count = 3): Slide[] {
  return Array.from({ length: count }, (_, index) => ({
    id: `slide-bv-Acts-2-${index + 1}`,
    title: `Acts 2:${index + 1}`,
    content: `Verse ${index + 1} text`,
    subtitle: `Acts 2:${index + 1} (NKJV)`,
    sectionLabel: 'Scripture',
    bibleMeta: {
      book: 'Acts',
      displayBook: 'Acts',
      chapter: 2,
      verse: index + 1,
      translationId: 'bible-eng-nkjv'
    }
  }));
}

describe('Bible passage to presentation', () => {
  it('offers all 66 books in the Bible browser list', () => {
    expect(ALL_BIBLE_BOOKS).toHaveLength(66);
    expect(new Set(ALL_BIBLE_BOOKS).size).toBe(66);
    expect(ALL_BIBLE_BOOKS[0]).toBe('Genesis');
    expect(ALL_BIBLE_BOOKS[38]).toBe('Malachi');
    expect(ALL_BIBLE_BOOKS[39]).toBe('Matthew');
    expect(ALL_BIBLE_BOOKS[65]).toBe('Revelation');
  });

  it('creates one editable slide per verse for a whole chapter', () => {
    const base = createPresentation('Acts 2');
    const document = createPresentationFromBibleSlides(base, passageSlides(4), 1234);

    expect(document.id).toBe(base.id);
    expect(document.title).toBe('Acts 2');
    expect(document.slides).toHaveLength(4);
    expect(document.slides.map(slide => slide.name)).toEqual([
      'Acts 2:1',
      'Acts 2:2',
      'Acts 2:3',
      'Acts 2:4'
    ]);
    expect(document.metadata.tags).toContain('Bible');
    expect(document.updatedAt).toBe(1234);

    const first = document.slides[0];
    expect(first.objects).toHaveLength(2);
    const reference = first.objects.find(object => object.type === 'text' && object.name === 'Scripture reference');
    const body = first.objects.find(object => object.type === 'text' && object.name === 'Scripture text');
    expect(reference?.type === 'text' && reference.content).toBe('Acts 2:1');
    expect(body?.type === 'text' && body.content).toBe('Verse 1 text');
    expect(first.notes).toContain('(NKJV)');

    // The document round-trips through the normal editor normaliser and keeps
    // every slide/object editable.
    const normalised = normalisePresentation(document);
    expect(normalised.slides).toHaveLength(4);
    expect(normalised.slides[3].objects.every(object => Boolean(object.id))).toBe(true);
  });

  it('supports a single selected verse and gives the editor a normal presentation snapshot', () => {
    const base = createPresentation('Acts 2:3');
    const document = createPresentationFromBibleSlides(base, passageSlides(3).slice(2, 3));
    expect(document.slides).toHaveLength(1);

    const playlistItem = presentationToPlaylistItem(document);
    expect(playlistItem.presentationId).toBe(document.id);
    expect(playlistItem.slides).toHaveLength(1);
    expect(playlistItem.slides[0].presentation?.presentationTitle).toBe('Acts 2:3');
    expect(playlistItem.slides[0].content).toContain('Verse 3 text');
  });

  it('leaves an empty presentation unchanged when no verses were loaded', () => {
    const base = createPresentation('Empty passage');
    expect(createPresentationFromBibleSlides(base, [])).toBe(base);
  });

  it('does not mutate the source Bible slides', () => {
    const source = passageSlides(1);
    const before = JSON.stringify(source);
    const slide = bibleSlideToPresentationSlide(source[0], 0, createPresentation().theme);
    expect(slide.objects.some(object => object.type === 'text')).toBe(true);
    expect(JSON.stringify(source)).toBe(before);
  });
});
