import type {
  ItemType,
  SectionTag,
  Slide,
  Theme,
  ThemeScopeOverrides
} from '../types/presentation';
import { safeMarginsEqual } from './safeArea';

/**
 * Slide settings are independent per content kind.
 *
 * `global` is a theme's own settings. Each theme may also carry independent
 * partial `bible` and `songs` overrides. Switching themes therefore selects
 * that theme's defaults for any scope that was not customised, while each
 * theme's customisations remain separate.
 */
export type ContentScope = 'global' | 'bible' | 'songs';

/** Main-band size used until the section's own size is edited. */
export const SECTION_DEFAULT_MAIN_SIZE: Record<'bible' | 'songs', number> = {
  bible: 120,
  songs: 100
};

export interface ThemeSelection {
  activeThemeId: string;
  /** Per-theme partial slide-setting overrides, keyed by the theme id. */
  themeSlideOverrides?: Record<string, ThemeScopeOverrides>;
  /** @deprecated Pre-1.2.1 global overrides; migrated by storage. */
  bibleOverrides?: Partial<Theme> | null;
  /** @deprecated Pre-1.2.1 global overrides; migrated by storage. */
  songOverrides?: Partial<Theme> | null;
}

export const CONTENT_SCOPE_OPTIONS: {
  id: ContentScope;
  label: string;
  shortLabel: string;
}[] = [
  { id: 'global', label: 'All content', shortLabel: 'All' },
  { id: 'bible', label: 'Bible slides', shortLabel: 'Bible' },
  { id: 'songs', label: 'Song slides', shortLabel: 'Songs' }
];

/** Section tags produced by the song importer — used when no item type is known. */
const SONG_SECTION_TAGS = new Set<SectionTag>([
  'Verse 1',
  'Verse 2',
  'Verse 3',
  'Verse 4',
  'Pre-Chorus',
  'Chorus',
  'Chorus 2',
  'Bridge',
  'Intro',
  'Outro',
  'Tag',
  'Ending'
]);

/** Used only if a caller somehow hands us an empty theme list. */
export const FALLBACK_THEME: Theme = {
  id: 'theme-fallback',
  name: 'Default',
  fontFamily: 'Inter',
  fontSize: 120,
  fontWeight: '700',
  textColor: '#ffffff',
  align: 'center',
  scrimOpacity: 0.45,
  blurAmount: 0,
  shadowColor: 'rgba(0,0,0,0.8)',
  lowerThirdStyle: false,
  accentColor: '#6366f1',
  mainVerticalAlign: 'middle'
};

/**
 * Which settings a slide belongs to.
 *
 * Scripture is recognised from the slide itself (the slide survives a move
 * between service items), songs from the item type or their section tag.
 * Announcements, countdowns, media and designed presentation slides keep using
 * the global theme.
 */
export function scopeForSlide(
  slide?: Slide | null,
  itemType?: ItemType | null
): ContentScope {
  // The slide's own metadata wins: a scripture or previewed slide can belong to an
  // item other than the selected one.
  if (slide?.bibleMeta || slide?.sectionLabel === 'Scripture') return 'bible';
  if (itemType === 'song' || (slide?.sectionLabel && SONG_SECTION_TAGS.has(slide.sectionLabel))) {
    return 'songs';
  }
  if (itemType === 'bible') return 'bible';
  return 'global';
}

export function getThemeById(themes: Theme[], id?: string | null): Theme | null {
  if (!id) return null;
  return themes.find(theme => theme.id === id) || null;
}

/**
 * The theme that drives a scope: the applied theme, with that theme's own
 * section settings layered on top. The main-band size belongs to the section,
 * so its default (Bible 120 / songs 100) applies unless it has been edited.
 */
export function resolveThemeForScope(
  themes: Theme[],
  selection: ThemeSelection,
  scope: ContentScope
): Theme {
  const base = getThemeById(themes, selection.activeThemeId) || themes[0] || FALLBACK_THEME;
  if (scope === 'global') return base;
  const scoped = selection.themeSlideOverrides
    ? selection.themeSlideOverrides[base.id]?.[scope] ?? null
    : scope === 'bible'
    ? selection.bibleOverrides ?? null
    : selection.songOverrides ?? null;
  return {
    ...base,
    ...scoped,
    id: base.id,
    name: base.name,
    fontSize: scoped?.fontSize ?? SECTION_DEFAULT_MAIN_SIZE[scope]
  };
}

/** The theme that should render one slide. */
export function resolveThemeForSlide(
  themes: Theme[],
  selection: ThemeSelection,
  slide?: Slide | null,
  itemType?: ItemType | null
): Theme {
  return resolveThemeForScope(themes, selection, scopeForSlide(slide, itemType));
}

export function hasThemeOverrides(overrides?: Partial<Theme> | null): boolean {
  return Boolean(overrides && Object.keys(overrides).length > 0);
}

export type ThemeSlideOverrides = Record<string, ThemeScopeOverrides>;

/**
 * Apply a scoped slide-settings change to one theme only. An undefined value
 * removes that override so the theme's own default becomes visible again.
 */
export function updateThemeScopeOverrides(
  overrides: ThemeSlideOverrides,
  themeId: string,
  scope: 'bible' | 'songs',
  updated: Partial<Theme>
): ThemeSlideOverrides {
  const themeEntry = overrides[themeId] || {};
  const scoped: Partial<Theme> = { ...(themeEntry[scope] || {}) };
  for (const key of Object.keys(updated) as (keyof Theme)[]) {
    if (updated[key] === undefined) delete scoped[key];
    else (scoped as Record<string, unknown>)[key] = updated[key];
  }
  const next = { ...overrides };
  const nextTheme: ThemeScopeOverrides = { ...themeEntry };
  if (hasThemeOverrides(scoped)) nextTheme[scope] = scoped;
  else delete nextTheme[scope];
  if (Object.keys(nextTheme).length > 0) next[themeId] = nextTheme;
  else delete next[themeId];
  return next;
}

/** Reset one theme's Bible or song settings without touching any other theme. */
export function resetThemeScopeOverrides(
  overrides: ThemeSlideOverrides,
  themeId: string,
  scope: 'bible' | 'songs'
): ThemeSlideOverrides {
  const themeEntry = overrides[themeId];
  if (!themeEntry || !themeEntry[scope]) return overrides;
  const nextTheme: ThemeScopeOverrides = { ...themeEntry };
  delete nextTheme[scope];
  const next = { ...overrides };
  if (Object.keys(nextTheme).length > 0) next[themeId] = nextTheme;
  else delete next[themeId];
  return next;
}

/**
 * Extract the differences that make up a section override. Used to migrate
 * earlier full theme copies into the current partial-override format.
 */
export function themeOverrides(copy: Theme, base: Theme): Partial<Theme> {
  const overrides: Record<string, unknown> = {};
  (Object.keys(copy) as (keyof Theme)[]).forEach(key => {
    if (key === 'id' || key === 'name') return;
    if (key === 'safeMargins') {
      if (!safeMarginsEqual(copy.safeMargins, base.safeMargins)) {
        overrides[key] = copy[key];
      }
      return;
    }
    if (copy[key] !== base[key]) overrides[key] = copy[key];
  });
  return overrides as Partial<Theme>;
}
