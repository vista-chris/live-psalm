import type { Slide, Theme, ThemeScopeOverrides } from '../types/presentation';

export type BackgroundKind = 'image' | 'video';
export type BackgroundSource = 'slide' | 'item' | 'global' | 'theme';

export interface BackgroundLayer {
  url?: string | null;
  type?: Slide['backgroundType'] | null;
}

export interface EffectiveBackground {
  url: string;
  isVideo: boolean;
  source: BackgroundSource;
  isPureMedia: boolean;
}

/**
 * Still uploads arrive as blob URLs with no extension. Callers must therefore
 * pass their known media kind; only URLs that clearly identify a video are
 * inferred as video. An untyped blob is treated as an image rather than
 * creating a <video> that can never decode it.
 */
export function isVideoBackground(
  url?: string | null,
  type?: Slide['backgroundType'] | Theme['backgroundType'] | null
): boolean {
  if (!url) return false;
  if (type === 'video') return true;
  if (type === 'image' || type === 'color') return false;
  const lower = url.toLowerCase();
  return (
    /\.(mp4|webm|mov|mkv|m4v)(?:[?#]|$)/.test(lower) ||
    lower.startsWith('data:video')
  );
}

/**
 * Resolve the picture behind slide text.
 *
 * A background deliberately applied to the selected slide wins over an
 * item-level layer, then the service-wide layer, then the theme/slide-settings
 * background. Unlike the old renderer, an image at a more specific scope is
 * not hidden by a broader video layer.
 */
export function resolveEffectiveBackground(args: {
  slide?: Pick<Slide, 'backgroundUrl' | 'backgroundType' | 'content'> | null;
  theme?: Pick<Theme, 'backgroundUrl' | 'backgroundType'> | null;
  item?: BackgroundLayer | null;
  global?: BackgroundLayer | null;
}): EffectiveBackground | null {
  const { slide, theme, item, global } = args;
  const candidates: Array<{ url?: string | null; type?: Slide['backgroundType'] | null; source: BackgroundSource }> = [
    { url: slide?.backgroundUrl, type: slide?.backgroundType, source: 'slide' },
    { url: item?.url, type: item?.type, source: 'item' },
    { url: global?.url, type: global?.type, source: 'global' },
    { url: theme?.backgroundUrl, type: theme?.backgroundType, source: 'theme' }
  ];
  for (const candidate of candidates) {
    if (!candidate.url) continue;
    return {
      url: candidate.url,
      isVideo: isVideoBackground(candidate.url, candidate.type),
      source: candidate.source,
      isPureMedia: candidate.source === 'slide' && Boolean(slide && !slide.content?.trim())
    };
  }
  return null;
}

/**
 * Theme Background blur softens decorative backgrounds behind text. A pure
 * media slide's background is the foreground content itself (image/video the
 * operator is presenting), so it must never inherit the theme blur.
 */
export function themeBackgroundBlur(
  theme?: Pick<Theme, 'blurAmount'> | null,
  background?: Pick<EffectiveBackground, 'isPureMedia'> | null
): number {
  if (background?.isPureMedia) return 0;
  return Math.min(40, Math.max(0, Number(theme?.blurAmount) || 0));
}

export interface BackgroundBinding {
  url?: string;
  type?: 'image' | 'video';
}

/**
 * Rebind background URLs inside per-theme slide settings after a restart.
 * Vault media is stored as a Blob and receives a new object URL each launch;
 * an unresolvable stale Blob removes only the background override so the
 * theme default returns while other typography/opacity overrides survive.
 */
export function rebindThemeSlideOverrides(
  overrides: Record<string, ThemeScopeOverrides>,
  getBinding: (
    url?: string | null,
    assetId?: string | null,
    fallbackType?: 'image' | 'video'
  ) => BackgroundBinding
): Record<string, ThemeScopeOverrides> {
  let anyChanged = false;
  const next = { ...overrides };
  for (const [themeId, entry] of Object.entries(overrides)) {
    const nextEntry: ThemeScopeOverrides = { ...entry };
    for (const scope of ['bible', 'songs'] as const) {
      const override = entry[scope];
      if (!override) continue;
      const originalUrl = override.backgroundUrl;
      const binding = getBinding(
        originalUrl,
        override.backgroundAssetId,
        override.backgroundType === 'image' || override.backgroundType === 'video'
          ? override.backgroundType
          : undefined
      );
      if (binding.url === originalUrl && binding.type === override.backgroundType) continue;
      anyChanged = true;
      if (!binding.url && originalUrl?.startsWith('blob:')) {
        const rest = { ...override };
        delete rest.backgroundUrl;
        delete rest.backgroundType;
        delete rest.backgroundAssetId;
        if (Object.keys(rest).length > 0) nextEntry[scope] = rest;
        else delete nextEntry[scope];
      } else {
        nextEntry[scope] = {
          ...override,
          backgroundUrl: binding.url,
          backgroundType: binding.type,
          backgroundAssetId: binding.url ? override.backgroundAssetId : undefined
        };
      }
    }
    if (Object.keys(nextEntry).length > 0) next[themeId] = nextEntry;
    else delete next[themeId];
  }
  return anyChanged ? next : overrides;
}
