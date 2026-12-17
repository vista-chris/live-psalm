import type { Slide, Theme } from '../types/presentation';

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
