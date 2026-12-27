import React, { useLayoutEffect, useMemo, useRef, useState } from 'react';
import { Slide, Theme } from '../types/presentation';
import { useAutoFitFontSize } from '../utils/useAutoFitFontSize';
import { getOutputFontSize } from '../utils/fontSize';
import { StorageService } from '../services/storage';
import { isLyricMotionEnabled, lyricMotionTimingKey } from '../services/lyricMotion';
import { normaliseSafeMargins, safeAreaDesignPadding } from '../services/safeArea';
import { AnimatedLyricText } from './AnimatedLyricText';

/**
 * The slide text itself, laid out in a fixed 1920×1080 design space and scaled
 * to whatever frame it is placed in.
 *
 * Every surface that shows a slide text (Program/Preview monitors, the slide
 * settings canvas and the audience output) renders this one component, so the
 * bands, font fitting and padding are identical by construction rather than by
 * keeping two implementations in sync.
 *
 * Layout: a top band, a main band that takes all remaining height and a bottom
 * band, all inset by the theme's safe-area margins (5% by default, editable in
 * Slide settings).
 */
export const SlideTextBands: React.FC<{
  slide: Slide | null;
  theme: Theme;
  /** Audience "far" mode: heavier weight, stronger shadow, a little tracking. */
  farMode?: boolean;
  emptyLabel?: string;
  /** Scopes View Transitions to the text content rather than the background. */
  viewTransitionName?: string;
  /** Change to replay the lyric entrance on the current slide (preview button). */
  motionReplayKey?: string | number;
}> = ({
  slide,
  theme,
  farMode = false,
  emptyLabel = 'No slide selected',
  viewTransitionName,
  motionReplayKey
}) => {
  const rootRef = useRef<HTMLDivElement>(null);
  const mainContainerRef = useRef<HTMLDivElement>(null);
  const mainTextRef = useRef<HTMLDivElement>(null);
  const [frame, setFrame] = useState({ width: 0, height: 0 });

  // Measure with a layout effect and keep a ResizeObserver attached. The root
  // element is always rendered (even for media slides) so the observer is never
  // lost; otherwise the next text slide would render unscaled at 1920x1080.
  useLayoutEffect(() => {
    const element = rootRef.current;
    if (!element) return;
    const measure = () => {
      const rect = element.getBoundingClientRect();
      if (rect.width > 0 && rect.height > 0) {
        setFrame(prev =>
          Math.abs(prev.width - rect.width) < 0.5 && Math.abs(prev.height - rect.height) < 0.5
            ? prev
            : { width: rect.width, height: rect.height }
        );
      }
    };
    measure();
    const observer = typeof ResizeObserver !== 'undefined' ? new ResizeObserver(measure) : null;
    observer?.observe(element);
    window.addEventListener('resize', measure);
    return () => {
      observer?.disconnect();
      window.removeEventListener('resize', measure);
    };
  }, []);

  // Fit the 16:9 design space inside the frame without stretching or cropping.
  const scale = frame.width && frame.height ? Math.min(frame.width / 1920, frame.height / 1080) : 0;

  const mainZonePx = Math.min(200, Math.max(24, Math.round(theme.fontSize || 120)));
  const topZonePx = Math.min(70, Math.max(8, Math.round(theme.topFontSize ?? 50)));
  const bottomZonePx = Math.min(70, Math.max(8, Math.round(theme.bottomFontSize ?? 35)));
  const showTopZone = theme.showTopZone !== false;
  const showBottomZone = theme.showBottomZone !== false;
  const mainVerticalAlign = theme.mainVerticalAlign || 'middle';
  const safeMargins = normaliseSafeMargins(theme.safeMargins);
  const safePadding = safeAreaDesignPadding(safeMargins);
  const groupedBands = theme.bandPlacement === 'grouped';
  const groupedJustify =
    mainVerticalAlign === 'top' ? 'flex-start' : mainVerticalAlign === 'bottom' ? 'flex-end' : 'center';
  const isPureMediaSlide = !!(slide && slide.backgroundUrl && !slide.content?.trim());

  const sizing = useMemo(
    () =>
      getOutputFontSize(
        slide?.content || '',
        ((theme.fontSize || 120) / 1920) * 100,
        1920,
        farMode ? 'far' : 'near'
      ),
    [slide?.content, theme.fontSize, farMode]
  );

  const fittedPx = useAutoFitFontSize(
    mainContainerRef,
    mainTextRef,
    [
      slide?.content,
      slide?.title,
      theme.fontFamily,
      theme.fontSize,
      theme.lineHeight,
      theme.italic,
      theme.bandPlacement,
      farMode,
      frame.width,
      safeMargins.top,
      safeMargins.right,
      safeMargins.bottom,
      safeMargins.left
    ],
    {
      minPx: 16,
      maxPx: mainZonePx,
      startPx: mainZonePx,
      getAvailableHeight: groupedBands
        ? container => {
            const parent = container.parentElement;
            if (!parent) return container.clientHeight;
            const style = getComputedStyle(parent);
            const innerHeight =
              parent.clientHeight -
              (parseFloat(style.paddingTop) || 0) -
              (parseFloat(style.paddingBottom) || 0);
            return Math.max(0, innerHeight * 0.68);
          }
        : undefined
    }
  );

  const accent = theme.accentColor || '#ffffff';
  const lyricMotionEnabled = isLyricMotionEnabled(theme.lyricMotion);
  const motionTimingKey = lyricMotionEnabled
    ? lyricMotionTimingKey(theme.lyricMotion, slide?.content || '')
    : 'off';

  // Scripture slides carry the reference in the top band, so the bottom band
  // shows only the translation (e.g. "New King James Version (NKJV)") instead
  // of repeating "Numbers 15:1 (…)". A subtitle the operator typed by hand is
  // left alone.
  const translationLabel = useMemo(() => {
    const id = slide?.bibleMeta?.translationId;
    if (!id) return '';
    const preloaded = StorageService.getPreloadedManifestList().find(entry => entry.id === id);
    if (preloaded) return `${preloaded.name} (${preloaded.abbreviation})`;
    const custom = StorageService.getAvailableTranslations().find(entry => entry.id === id);
    if (custom) return custom.name;
    return StorageService.getTranslationAbbreviation(id);
  }, [slide?.bibleMeta?.translationId]);

  const rawBottom = slide?.subtitle || '';
  const referenceBook = slide?.bibleMeta ? slide.bibleMeta.displayBook || slide.bibleMeta.book : '';
  const referencePrefix = slide?.bibleMeta
    ? `${referenceBook} ${slide.bibleMeta.chapter}:${slide.bibleMeta.verse}`
    : '';
  const bottomRepeatsReference =
    !!referencePrefix && rawBottom.trim().toUpperCase().startsWith(referencePrefix.toUpperCase());
  const bottomText =
    slide?.bibleMeta && (!rawBottom.trim() || bottomRepeatsReference)
      ? translationLabel
      : rawBottom;

  if (isPureMediaSlide) {
    // Keep the measured root in the tree so the observer stays attached; the
    // media itself is drawn by the caller.
    return (
      <div ref={rootRef} className="pointer-events-none absolute inset-0 z-10 overflow-hidden" aria-hidden />
    );
  }

  return (
    <div
      ref={rootRef}
      className="pointer-events-none absolute inset-0 z-10 overflow-hidden"
      style={{ viewTransitionName }}
    >
      <div
        data-slide-frame="1920x1080"
        className="absolute left-1/2 top-1/2 origin-center"
        style={{
          width: 1920,
          height: 1080,
          transform: `translate(-50%, -50%) scale(${scale || 0.0001})`,
          visibility: scale ? 'visible' : 'hidden'
        }}
      >
        {slide ? (
          <div
            className="flex h-full w-full flex-col items-center"
            style={{
              paddingTop: safePadding.top,
              paddingBottom: safePadding.bottom,
              paddingLeft: safePadding.left,
              paddingRight: safePadding.right,
              justifyContent: groupedBands ? groupedJustify : undefined,
              rowGap: groupedBands ? '18px' : undefined
            }}
          >
            {showTopZone && (slide.title || slide.sectionLabel) && (
              <div className="flex w-full shrink-0 items-start justify-center" style={{ maxHeight: '14%' }}>
                <div
                  className="whitespace-nowrap font-black uppercase tracking-[0.22em]"
                  style={{
                    fontSize: `${topZonePx}px`,
                    fontFamily: theme.fontFamily,
                    color: accent,
                    textShadow: farMode
                      ? '0 4px 18px rgba(0,0,0,0.95), 0 2px 4px rgba(0,0,0,1)'
                      : '0 3px 14px rgba(0,0,0,0.9)'
                  }}
                >
                  {slide.title || slide.sectionLabel}
                </div>
              </div>
            )}

            <div
              ref={mainContainerRef}
              className="flex w-full flex-col items-center overflow-hidden"
              style={{
                minHeight: 0,
                flex: groupedBands ? '0 1 auto' : '1 1 0%',
                maxHeight: groupedBands ? '68%' : undefined,
                justifyContent: groupedBands
                  ? 'flex-start'
                  : mainVerticalAlign === 'top'
                  ? 'flex-start'
                  : mainVerticalAlign === 'bottom'
                  ? 'flex-end'
                  : 'center'
              }}
            >
              <div
                ref={mainTextRef}
                className="w-full whitespace-pre-line text-center"
                style={{
                  fontFamily: theme.fontFamily,
                  fontSize: `${fittedPx ?? mainZonePx}px`,
                  lineHeight: theme.lineHeight ?? sizing.lineHeight,
                  textAlign: theme.align,
                  fontWeight: theme.fontWeight || (farMode ? 900 : 800),
                  fontStyle: theme.italic ? 'italic' : 'normal',
                  color: theme.textColor,
                  letterSpacing: farMode
                    ? theme.letterSpacing && theme.letterSpacing !== 'normal'
                      ? theme.letterSpacing
                      : '0.02em'
                    : theme.letterSpacing || 'normal',
                  textTransform: theme.textTransform || 'none',
                  textShadow: farMode
                    ? '0 6px 24px rgba(0,0,0,1), 0 0 12px rgba(0,0,0,0.98), 0 2px 4px rgba(0,0,0,1)'
                    : '0 4px 16px rgba(0,0,0,0.95)',
                  WebkitTextStroke: farMode ? '0.018em rgba(0,0,0,0.75)' : undefined
                }}
              >
                {lyricMotionEnabled && slide.content ? (
                  <AnimatedLyricText
                    key={`${slide.id}|${slide.content}|${motionTimingKey}|${motionReplayKey ?? ''}`}
                    content={slide.content}
                    settings={theme.lyricMotion}
                    fontSize={fittedPx ?? mainZonePx}
                    replayKey={motionReplayKey}
                  />
                ) : (
                  slide.content
                )}
              </div>
            </div>

            {showBottomZone && bottomText && (
              <div className="flex w-full shrink-0 items-end justify-center" style={{ maxHeight: '14%' }}>
                <div
                  className="whitespace-nowrap uppercase tracking-[0.18em]"
                  style={{
                    fontSize: `${bottomZonePx}px`,
                    fontFamily: theme.fontFamily,
                    fontWeight: farMode ? 900 : 700,
                    color: farMode ? '#ffffff' : 'rgba(255,255,255,0.72)',
                    textShadow: farMode ? '0 4px 14px rgba(0,0,0,1)' : undefined
                  }}
                >
                  {bottomText}
                </div>
              </div>
            )}
          </div>
        ) : (
          <div className="flex h-full w-full items-center justify-center">
            <span className="text-[40px] text-white/25">{emptyLabel}</span>
          </div>
        )}
      </div>
    </div>
  );
};
