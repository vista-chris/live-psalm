import React, { useEffect, useLayoutEffect, useMemo, useRef, useState } from 'react';
import { Image as ImageIcon, Play } from 'lucide-react';
import { cn } from '../lib/utils';
import type { MediaAsset } from '../types/presentation';
import { resolveMediaUrl, usePresentationAssets } from './assets';
import { withAlpha } from './color';
import {
  PresentationBackground,
  PresentationObject,
  PresentationSlidePayload,
  TextObject
} from './types';

export interface PresentationSlideSurface {
  width: number;
  height: number;
  background: PresentationBackground;
  objects: PresentationObject[];
}

export type VideoRenderMode = 'live' | 'editor' | 'poster';

interface PresentationSlideContentProps {
  slide: PresentationSlideSurface;
  assets?: Record<string, string>;
  mediaList?: MediaAsset[];
  interactive?: boolean;
  videoMode?: VideoRenderMode;
  /** Object whose live text is replaced by the editor's textarea. */
  hiddenObjectIds?: string[];
  onObjectPointerDown?: (event: React.PointerEvent<HTMLDivElement>, object: PresentationObject) => void;
  onObjectDoubleClick?: (event: React.MouseEvent<HTMLDivElement>, object: PresentationObject) => void;
  onObjectContextMenu?: (event: React.MouseEvent<HTMLDivElement>, object: PresentationObject) => void;
  className?: string;
  style?: React.CSSProperties;
}

/* ────────────────────────────── text ────────────────────────────── */

function textShadow(object: TextObject): string | undefined {
  if (!object.shadow) return undefined;
  return `${object.shadowOffsetX}px ${object.shadowOffsetY}px ${object.shadowBlur}px ${object.shadowColor}`;
}

const VERTICAL_ALIGN: Record<TextObject['verticalAlign'], string> = {
  top: 'flex-start',
  middle: 'center',
  bottom: 'flex-end'
};

const TextObjectView: React.FC<{ object: TextObject }> = ({ object }) => {
  const boxRef = useRef<HTMLDivElement>(null);
  const contentRef = useRef<HTMLDivElement>(null);
  const [fitScale, setFitScale] = useState(1);

  useLayoutEffect(() => {
    const content = contentRef.current;
    if (!content) return;
    if (!object.autoFit || !object.wrap || !object.content.trim()) {
      // Measurement temporarily writes inline font sizes; restore the value the
      // React style prop expects before React next compares its own cache.
      content.style.fontSize = `${object.fontSize}px`;
      setFitScale(previous => (previous === 1 ? previous : 1));
      return;
    }
    const available = Math.max(
      8,
      object.height - object.padding * 2 - (object.outlineWidth > 0 ? object.outlineWidth * 2 : 0)
    );
    let low = 0.18;
    let high = 1;
    let best = low;
    for (let iteration = 0; iteration < 12; iteration += 1) {
      const middle = (low + high) / 2;
      content.style.fontSize = `${object.fontSize * middle}px`;
      if (content.scrollHeight <= available) {
        best = middle;
        low = middle;
      } else {
        high = middle;
      }
    }
    // Leave the node at the chosen size. React only re-applies a style value
    // when the prop changes, so clearing it here would strand the text at the
    // inherited body size until some unrelated style change happened.
    content.style.fontSize = `${object.fontSize * best}px`;
    setFitScale(previous => (Math.abs(previous - best) > 0.004 ? best : previous));
  }, [
    object.content,
    object.fontSize,
    object.padding,
    object.height,
    object.width,
    object.lineHeight,
    object.letterSpacing,
    object.fontWeight,
    object.fontFamily,
    object.wrap,
    object.autoFit,
    object.outlineWidth
  ]);

  const decoration = [object.underline ? 'underline' : '', object.strikethrough ? 'line-through' : '']
    .filter(Boolean)
    .join(' ');

  return (
    <div
      ref={boxRef}
      style={{
        width: '100%',
        height: '100%',
        boxSizing: 'border-box',
        padding: object.padding,
        borderRadius: object.radius,
        background:
          object.backgroundOpacity > 0
            ? withAlpha(object.backgroundColor, object.backgroundOpacity)
            : 'transparent',
        overflow: object.overflow === 'clip' ? 'hidden' : 'visible',
        display: 'flex',
        flexDirection: 'column',
        justifyContent: VERTICAL_ALIGN[object.verticalAlign]
      }}
    >
      <div
        ref={contentRef}
        style={{
          width: '100%',
          fontFamily: `"${object.fontFamily}", Inter, system-ui, sans-serif`,
          fontSize: object.fontSize * fitScale,
          fontWeight: object.fontWeight,
          fontStyle: object.italic ? 'italic' : 'normal',
          color: object.color,
          textAlign: object.align,
          lineHeight: object.lineHeight,
          letterSpacing: `${object.letterSpacing}px`,
          textTransform: object.textTransform,
          textDecorationLine: decoration || undefined,
          textShadow: textShadow(object),
          WebkitTextStroke: object.outlineWidth > 0 ? `${object.outlineWidth}px ${object.outlineColor}` : undefined,
          paintOrder: 'stroke fill',
          whiteSpace: object.wrap ? 'pre-wrap' : 'pre',
          overflowWrap: object.wrap ? 'break-word' : 'normal',
          wordBreak: object.wrap ? 'break-word' : 'normal',
          flex: '0 0 auto'
        }}
      >
        {object.content}
      </div>
    </div>
  );
};

/* ────────────────────────────── image ────────────────────────────── */

const ImageObjectView: React.FC<{ object: Extract<PresentationObject, { type: 'image' }>; url: string }> = ({
  object,
  url
}) => {
  const left = Math.min(45, Math.max(0, object.crop.left)) / 100;
  const right = Math.min(45, Math.max(0, object.crop.right)) / 100;
  const top = Math.min(45, Math.max(0, object.crop.top)) / 100;
  const bottom = Math.min(45, Math.max(0, object.crop.bottom)) / 100;
  const width = 1 - left - right;
  const height = 1 - top - bottom;
  const hasCrop = left + right + top + bottom > 0.001;

  return (
    <div
      style={{
        width: '100%',
        height: '100%',
        borderRadius: object.radius,
        overflow: 'hidden',
        border: object.borderWidth > 0 ? `${object.borderWidth}px ${object.borderStyle} ${object.borderColor}` : undefined,
        boxShadow: object.shadow.enabled
          ? `${object.shadow.offsetX}px ${object.shadow.offsetY}px ${object.shadow.blur}px ${object.shadow.color}`
          : undefined,
        background: '#0b0b0d',
        position: 'relative'
      }}
    >
      {url ? (
        <img
          src={url}
          alt=""
          draggable={false}
          style={
            hasCrop
              ? {
                  position: 'absolute',
                  left: `${(-left / width) * 100}%`,
                  top: `${(-top / height) * 100}%`,
                  width: `${(1 / width) * 100}%`,
                  height: `${(1 / height) * 100}%`,
                  objectFit: object.fit,
                  maxWidth: 'none',
                  pointerEvents: 'none'
                }
              : {
                  width: '100%',
                  height: '100%',
                  objectFit: object.fit,
                  display: 'block',
                  pointerEvents: 'none'
                }
          }
        />
      ) : (
        <div className="flex h-full w-full items-center justify-center gap-2 text-white/35">
          <ImageIcon style={{ width: '18%', height: '18%', maxWidth: 48, maxHeight: 48 }} />
          <span style={{ fontSize: Math.max(14, Math.min(48, object.height * 0.08)), minWidth: 0, whiteSpace: 'nowrap' }}>
            Image
          </span>
        </div>
      )}
    </div>
  );
};

/* ────────────────────────────── shape ────────────────────────────── */

const STAR_CLIP =
  'polygon(50% 0%, 61% 35%, 98% 35%, 68% 57%, 79% 91%, 50% 70%, 21% 91%, 32% 57%, 2% 35%, 39% 35%)';
const TRIANGLE_CLIP = 'polygon(50% 0%, 100% 100%, 0% 100%)';
const ARROW_CLIP = 'polygon(0% 35%, 65% 35%, 65% 0%, 100% 50%, 65% 100%, 65% 65%, 0% 65%)';

const ShapeObjectView: React.FC<{ object: Extract<PresentationObject, { type: 'shape' }> }> = ({ object }) => {
  const background = object.gradient.enabled
    ? `linear-gradient(${object.gradient.angle}deg, ${object.gradient.from}, ${object.gradient.to})`
    : object.fill;
  const shadow = object.shadow.enabled
    ? `${object.shadow.offsetX}px ${object.shadow.offsetY}px ${object.shadow.blur}px ${object.shadow.color}`
    : undefined;

  if (object.shape === 'line') {
    const thickness = Math.max(2, object.borderWidth || 6);
    return (
      <div style={{ width: '100%', height: '100%', position: 'relative', filter: shadow ? `drop-shadow(${shadow})` : undefined }}>
        <div
          style={{
            position: 'absolute',
            left: 0,
            right: 0,
            top: '50%',
            height: thickness,
            transform: 'translateY(-50%)',
            background,
            borderRadius: object.radius
          }}
        />
      </div>
    );
  }

  const clipPath =
    object.shape === 'star'
      ? STAR_CLIP
      : object.shape === 'triangle'
      ? TRIANGLE_CLIP
      : object.shape === 'arrow'
      ? ARROW_CLIP
      : undefined;

  return (
    <div
      style={{
        width: '100%',
        height: '100%',
        background,
        borderRadius: object.shape === 'ellipse' ? '50%' : object.radius,
        border:
          object.borderWidth > 0 && !clipPath
            ? `${object.borderWidth}px ${object.borderStyle} ${object.borderColor}`
            : undefined,
        boxSizing: 'border-box',
        clipPath,
        boxShadow: shadow && !clipPath ? shadow : undefined,
        filter: shadow && clipPath ? `drop-shadow(${shadow})` : undefined
      }}
    />
  );
};

/* ────────────────────────────── video ────────────────────────────── */

const VideoObjectView: React.FC<{
  object: Extract<PresentationObject, { type: 'video' }>;
  url: string;
  posterUrl: string;
  mode: VideoRenderMode;
}> = ({ object, url, posterUrl, mode }) => {
  const videoRef = useRef<HTMLVideoElement>(null);

  useEffect(() => {
    const video = videoRef.current;
    if (!video) return;
    video.volume = object.volume;
    // Only the interactive editor preview may play object audio. Live output
    // windows and monitors are silent surfaces; the operator's confidence
    // monitor is the sole path that may play to speakers.
    video.muted = mode !== 'editor';
  }, [object.volume, object.muted, mode, url]);

  const frameStyle: React.CSSProperties = {
    width: '100%',
    height: '100%',
    borderRadius: object.radius,
    overflow: 'hidden',
    border:
      object.borderWidth > 0 ? `${object.borderWidth}px solid ${object.borderColor}` : undefined,
    boxShadow: object.shadow.enabled
      ? `${object.shadow.offsetX}px ${object.shadow.offsetY}px ${object.shadow.blur}px ${object.shadow.color}`
      : undefined,
    background: '#000000',
    position: 'relative'
  };

  if (mode === 'poster' || !url) {
    return (
      <div style={frameStyle}>
        {posterUrl ? (
          <img
            src={posterUrl}
            alt=""
            draggable={false}
            style={{ width: '100%', height: '100%', objectFit: object.fit }}
          />
        ) : (
          <div className="flex h-full w-full items-center justify-center bg-neutral-950 text-white/35">
            <Play style={{ width: '16%', height: '16%', maxWidth: 48, maxHeight: 48 }} />
          </div>
        )}
      </div>
    );
  }

  return (
    <div style={frameStyle}>
      <video
        ref={videoRef}
        src={url}
        poster={posterUrl || undefined}
        autoPlay={mode === 'live' ? object.autoplay : false}
        loop={object.loop}
        muted={mode !== 'editor'}
        controls={mode === 'editor'}
        playsInline
        preload="metadata"
        style={{ width: '100%', height: '100%', objectFit: object.fit, display: 'block' }}
      />
    </div>
  );
};

/* ────────────────────────────── background ────────────────────────────── */

const BackgroundLayer: React.FC<{
  background: PresentationBackground;
  assets: Record<string, string>;
  mediaList?: MediaAsset[];
  mode: VideoRenderMode;
}> = ({ background, assets, mediaList, mode }) => {
  const url = resolveMediaUrl(background.src, background.assetId, assets, mediaList);
  const gradient =
    background.type === 'gradient'
      ? `linear-gradient(${background.gradientAngle}deg, ${background.gradientFrom}, ${background.gradientTo})`
      : undefined;
  const mediaIsVideo = background.type === 'video';
  return (
    <>
      <div
        style={{
          position: 'absolute',
          inset: 0,
          background: gradient || background.color
        }}
      />
      {url && !mediaIsVideo && background.type === 'image' && (
        <img
          src={url}
          alt=""
          draggable={false}
          style={{
            position: 'absolute',
            inset: 0,
            width: '100%',
            height: '100%',
            objectFit: background.fit,
            opacity: background.opacity,
            filter: background.blur > 0 ? `blur(${background.blur}px)` : undefined,
            transform: background.blur > 0 ? 'scale(1.05)' : undefined,
            pointerEvents: 'none'
          }}
        />
      )}
      {url && mediaIsVideo && background.type === 'video' && mode !== 'poster' && (
        <video
          src={url}
          autoPlay
          loop
          muted
          playsInline
          style={{
            position: 'absolute',
            inset: 0,
            width: '100%',
            height: '100%',
            objectFit: background.fit,
            opacity: background.opacity,
            pointerEvents: 'none'
          }}
        />
      )}
      {background.type === 'image' && !url && (
        <div
          style={{
            position: 'absolute',
            inset: 0,
            background:
              'repeating-linear-gradient(45deg, rgba(255,255,255,0.025) 0 12px, transparent 12px 24px)'
          }}
        />
      )}
    </>
  );
};

/* ────────────────────────────── surface ────────────────────────────── */

export const PresentationSlideContent: React.FC<PresentationSlideContentProps> = ({
  slide,
  assets,
  mediaList,
  interactive = false,
  videoMode = 'live',
  hiddenObjectIds = [],
  onObjectPointerDown,
  onObjectDoubleClick,
  onObjectContextMenu,
  className,
  style
}) => {
  const resolvedAssets = usePresentationAssets(mediaList);
  const assetMap = assets || resolvedAssets;
  const ordered = useMemo(
    () => [...slide.objects].sort((a, b) => a.zIndex - b.zIndex),
    [slide.objects]
  );

  return (
    <div
      className={cn('relative overflow-hidden', className)}
      style={{
        width: '100%',
        height: '100%',
        background: slide.background.color,
        isolation: 'isolate',
        ...style
      }}
    >
      <BackgroundLayer background={slide.background} assets={assetMap} mediaList={mediaList} mode={videoMode} />
      {ordered.map(object => {
        if (!object.visible) return null;
        const hidden = hiddenObjectIds.includes(object.id);
        return (
          <div
            key={object.id}
            data-presentation-object={object.id}
            data-object-type={object.type}
            onPointerDown={
              interactive && onObjectPointerDown
                ? event => onObjectPointerDown(event, object)
                : undefined
            }
            onDoubleClick={
              interactive && onObjectDoubleClick
                ? event => onObjectDoubleClick(event, object)
                : undefined
            }
            onContextMenu={
              interactive && onObjectContextMenu
                ? event => onObjectContextMenu(event, object)
                : undefined
            }
            style={{
              position: 'absolute',
              left: object.x,
              top: object.y,
              width: object.width,
              height: object.height,
              opacity: object.opacity,
              transform: object.rotation ? `rotate(${object.rotation}deg)` : undefined,
              transformOrigin: 'center center',
              zIndex: object.zIndex + 1,
              cursor: interactive ? (object.locked ? 'default' : 'move') : undefined,
              pointerEvents: interactive ? 'auto' : 'none',
              userSelect: interactive ? 'none' : undefined,
              touchAction: interactive ? 'none' : undefined
            }}
          >
            {object.type === 'text' &&
              (hidden ? null : <TextObjectView object={object} />)}
            {object.type === 'image' && (
              <ImageObjectView
                object={object}
                url={resolveMediaUrl(object.src, object.assetId, assetMap, mediaList)}
              />
            )}
            {object.type === 'shape' && <ShapeObjectView object={object} />}
            {object.type === 'video' && (
              <VideoObjectView
                object={object}
                url={resolveMediaUrl(object.src, object.assetId, assetMap, mediaList)}
                posterUrl={resolveMediaUrl(object.poster, undefined, assetMap, mediaList)}
                mode={videoMode}
              />
            )}
          </div>
        );
      })}
    </div>
  );
};

/**
 * A slide rendered into any available rectangle. The logical canvas is scaled
 * down/up as one unit, so object positions, type sizes and media all keep their
 * designed relationship at every surface size.
 */
export const PresentationSlideView: React.FC<{
  slide: PresentationSlideSurface;
  assets?: Record<string, string>;
  mediaList?: MediaAsset[];
  videoMode?: VideoRenderMode;
  className?: string;
}> = ({ slide, assets, mediaList, videoMode = 'live', className }) => {
  const hostRef = useRef<HTMLDivElement>(null);
  const [size, setSize] = useState({ width: 0, height: 0 });

  useLayoutEffect(() => {
    const element = hostRef.current;
    if (!element) return;
    const measure = () => {
      const rect = element.getBoundingClientRect();
      setSize(previous =>
        Math.abs(previous.width - rect.width) < 0.5 && Math.abs(previous.height - rect.height) < 0.5
          ? previous
          : { width: rect.width, height: rect.height }
      );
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

  const scale =
    size.width > 0 && size.height > 0
      ? Math.min(size.width / slide.width, size.height / slide.height)
      : 0;

  return (
    <div ref={hostRef} className={cn('relative h-full w-full overflow-hidden bg-black', className)}>
      <div
        style={{
          position: 'absolute',
          left: '50%',
          top: '50%',
          width: slide.width,
          height: slide.height,
          transform: `translate(-50%, -50%) scale(${scale || 0.0001})`,
          transformOrigin: 'center center',
          visibility: scale ? 'visible' : 'hidden'
        }}
      >
        <PresentationSlideContent
          slide={slide}
          assets={assets}
          mediaList={mediaList}
          videoMode={videoMode}
        />
      </div>
    </div>
  );
};

/** Convenience wrapper for the snapshot carried by a live `Slide`. */
export const PresentationLiveView: React.FC<{
  payload: PresentationSlidePayload;
  assets?: Record<string, string>;
  mediaList?: MediaAsset[];
  videoMode?: VideoRenderMode;
  className?: string;
}> = ({ payload, assets, mediaList, videoMode = 'live', className }) => (
  <PresentationSlideView
    slide={{
      width: payload.width,
      height: payload.height,
      background: payload.background,
      objects: payload.objects
    }}
    assets={assets}
    mediaList={mediaList}
    videoMode={videoMode}
    className={className}
  />
);
