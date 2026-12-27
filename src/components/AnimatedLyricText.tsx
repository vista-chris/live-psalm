import React, { useEffect, useMemo, useState } from 'react';
import type { LyricMotionSettings } from '../types/presentation';
import {
  buildLyricMotionPlan,
  evaluateLyricMotion,
  isLyricMotionEnabled,
  lyricMotionTimingKey,
  type LyricMotionUnitState
} from '../services/lyricMotion';
import { usePrefersReducedMotion } from '../utils/usePrefersReducedMotion';

const DESIGN_HEIGHT = 1080;

function unitTransformStyle(
  unit: LyricMotionUnitState,
  effect: string,
  fontSize: number,
  stageHeight: number,
  active: boolean,
  progress: number
): React.CSSProperties {
  // The first frame is fully transparent. Omit off-slide offsets and tracking
  // there so auto-fit measures the settled text geometry rather than the
  // transformed entrance start.
  const showMotion = progress > 0;
  const dx = unit.dxEm * fontSize;
  const dy = unit.dyEm * fontSize + unit.dyHeight * stageHeight;
  const transforms: string[] = [];
  if (showMotion) {
    if (Math.abs(dx) > 0.001 || Math.abs(dy) > 0.001) {
      transforms.push(`translate3d(${dx.toFixed(2)}px, ${dy.toFixed(2)}px, 0)`);
    }
    if (Math.abs(unit.rotate) > 0.0001) {
      transforms.push(`rotate(${unit.rotate.toFixed(4)}rad)`);
    }
    if (Math.abs(unit.scaleX - 1) > 0.0001 || Math.abs(unit.scaleY - 1) > 0.0001) {
      transforms.push(`scale(${unit.scaleX.toFixed(4)}, ${unit.scaleY.toFixed(4)})`);
    }
  }

  const style: React.CSSProperties = {
    display: 'inline-block',
    opacity: Math.min(1, Math.max(0, unit.opacity)),
    transform: transforms.length > 0 ? transforms.join(' ') : undefined,
    // Fold pivots on its baseline/bottom edge; every other effect pivots on
    // the group centre, as in the reference glyph quads.
    transformOrigin: effect === 'fold-words' ? 'center bottom' : 'center center',
    whiteSpace: 'pre-line',
    position: 'relative'
  };
  if (active) style.willChange = 'transform, opacity';
  if (showMotion && unit.blurEm > 0.001) {
    style.filter = `blur(${(unit.blurEm * fontSize).toFixed(2)}px)`;
  }
  if (showMotion && unit.letterSpacingEm > 0.0005) {
    style.letterSpacing = `${unit.letterSpacingEm.toFixed(4)}em`;
  }
  return style;
}

/**
 * Clipping lives on its own outer span so transforms inside it move through a
 * fixed reveal window (Curtain) or the window opens around a steady centre
 * (Unveil), matching the reference's screen-space crop.
 */
function unitClipStyle(unit: LyricMotionUnitState): React.CSSProperties | undefined {
  if (typeof unit.clipX === 'number' && unit.clipX < 0.999) {
    const inset = Math.max(0, (1 - Math.max(0, unit.clipX)) * 50);
    return {
      display: 'inline-block',
      clipPath: `inset(0 ${inset.toFixed(3)}% 0 ${inset.toFixed(3)}%)`
    };
  }
  if (typeof unit.clipY === 'number' && unit.clipY < 0.999) {
    const bottom = Math.max(0, (1 - Math.max(0, unit.clipY)) * 100);
    return {
      display: 'inline-block',
      clipPath: `inset(0 0 ${bottom.toFixed(3)}% 0)`
    };
  }
  return undefined;
}

const IDENTITY_UNIT: LyricMotionUnitState = {
  delay: 0,
  opacity: 1,
  dxEm: 0,
  dyEm: 0,
  dyHeight: 0,
  scaleX: 1,
  scaleY: 1,
  rotate: 0,
  blurEm: 0,
  letterSpacingEm: 0
};

/**
 * Animates the main lyric/scripture band with the shared lyric-motion plan.
 *
 * At rest the token spans collapse to the plain-text layout. Words remain
 * unbreakable (characters are grouped per word) so line wrapping matches the
 * static slide, and the transparent first frame omits transforms/tracking so
 * auto-fit measures the settled geometry. When motion is off or the user
 * prefers reduced motion, the exact original text node is rendered.
 */
export const AnimatedLyricText: React.FC<{
  content: string;
  settings?: LyricMotionSettings | null;
  fontSize: number;
  replayKey?: string | number;
  /** Design-space height used for Rise/Lines distances and drift stops. */
  stageHeight?: number;
}> = ({ content, settings, fontSize, replayKey, stageHeight = DESIGN_HEIGHT }) => {
  const reducedMotion = usePrefersReducedMotion();
  const timingKey = lyricMotionTimingKey(settings, content);
  const enabled = isLyricMotionEnabled(settings);
  const plan = useMemo(
    () => buildLyricMotionPlan(content, settings),
    // timingKey captures every timing-relevant setting.
    // eslint-disable-next-line react-hooks/exhaustive-deps
    [content, timingKey]
  );
  const animate = enabled && !reducedMotion && plan.unitCount > 0 && plan.durationMs > 0;
  const [elapsed, setElapsed] = useState(0);

  useEffect(() => {
    if (!animate) return;
    if (typeof requestAnimationFrame !== 'function') {
      setElapsed(plan.totalDurationMs);
      return;
    }
    setElapsed(0);
    let frame = 0;
    const started = performance.now();
    const tick = (now: number) => {
      const next = Math.max(0, now - started);
      setElapsed(next);
      if (next < plan.totalDurationMs) frame = requestAnimationFrame(tick);
    };
    frame = requestAnimationFrame(tick);
    return () => cancelAnimationFrame(frame);
  }, [animate, plan, replayKey]);

  const frame = useMemo(
    () =>
      evaluateLyricMotion(
        plan,
        animate ? elapsed : plan.totalDurationMs > 0 ? plan.totalDurationMs : 0
      ),
    [plan, elapsed, animate]
  );

  if (!animate) return <>{content}</>;

  const active = !frame.done;
  const drift = frame.drift;
  const driftTransform =
    Math.abs(drift.scale - 1) > 0.0001 || Math.abs(drift.dyHeight) > 0.00001
      ? `translate3d(0, ${(drift.dyHeight * stageHeight).toFixed(2)}px, 0) scale(${drift.scale.toFixed(4)})`
      : undefined;

  // The single-slide Carousel equivalent: the whole column rolls up as one
  // piece with the reference's critically damped spring, no stagger, no drift.
  if (plan.effect === 'carousel') {
    const offset = frame.carousel?.offsetFraction ?? 0;
    const transform =
      offset > 0.0001
        ? `translate3d(0, calc(${(offset * 100).toFixed(3)}% + ${(offset * fontSize).toFixed(2)}px), 0)`
        : undefined;
    return (
      <span
        data-lyric-motion="carousel"
        data-lyric-motion-active={active ? 'true' : 'false'}
        style={{
          display: 'block',
          transform,
          willChange: active ? 'transform' : undefined
        }}
      >
        {plan.lines.map((line, lineIndex) => (
          <span key={lineIndex} style={{ display: 'block', whiteSpace: 'pre-line' }}>
            {line.text || '\u00a0'}
          </span>
        ))}
      </span>
    );
  }

  const renderUnit = (text: string, unitIndex: number, key: string | number) => {
    const unit = frame.units[unitIndex] || IDENTITY_UNIT;
    const transformStyle = unitTransformStyle(
      unit,
      plan.effect,
      fontSize,
      stageHeight,
      active,
      frame.progress
    );
    const clipStyle = unitClipStyle(unit);
    if (!clipStyle) {
      return (
        <span key={key} style={transformStyle}>
          {text}
        </span>
      );
    }
    return (
      <span key={key} style={clipStyle}>
        <span style={transformStyle}>{text}</span>
      </span>
    );
  };

  return (
    <span
      data-lyric-motion={plan.effect}
      data-lyric-motion-active={active ? 'true' : 'false'}
      style={{
        display: 'block',
        transform: driftTransform,
        transformOrigin: 'center center',
        willChange: active ? 'transform' : undefined
      }}
    >
      {plan.lines.map((line, lineIndex) => {
        if (plan.group === 'line') {
          const unitIndex = line.unitIndices[0];
          if (unitIndex === undefined) {
            return (
              <span
                key={lineIndex}
                style={{ display: 'block', whiteSpace: 'pre-line' }}
              >
                {line.text || '\u00a0'}
              </span>
            );
          }
          return (
            <span
              key={lineIndex}
              style={{ display: 'block', whiteSpace: 'pre-line' }}
            >
              {renderUnit(line.text, unitIndex, 0)}
            </span>
          );
        }

        if (plan.group === 'character') {
          // Keep each word in one inline-block so per-character animation
          // preserves the plain text's word-wrapping rules.
          const nodes: React.ReactNode[] = [];
          let word: Array<{ text: string; unitIndex: number; tokenIndex: number }> = [];
          const flushWord = () => {
            if (!word.length) return;
            const firstKey = word[0].tokenIndex;
            nodes.push(
              <span
                key={`word-${firstKey}`}
                style={{ display: 'inline-block', whiteSpace: 'nowrap' }}
              >
                {word.map(entry =>
                  renderUnit(entry.text, entry.unitIndex, entry.tokenIndex)
                )}
              </span>
            );
            word = [];
          };
          line.tokens.forEach((token, tokenIndex) => {
            if (token.unitIndex === undefined) {
              flushWord();
              nodes.push(<React.Fragment key={`space-${tokenIndex}`}>{token.text}</React.Fragment>);
            } else {
              word.push({ text: token.text, unitIndex: token.unitIndex, tokenIndex });
            }
          });
          flushWord();
          return (
            <span
              key={lineIndex}
              style={{ display: 'block', whiteSpace: 'pre-line' }}
            >
              {nodes.length === 0 ? '\u00a0' : nodes}
            </span>
          );
        }

        return (
          <span
            key={lineIndex}
            style={{ display: 'block', whiteSpace: 'pre-line' }}
          >
            {line.tokens.length === 0 ? (
              '\u00a0'
            ) : (
              line.tokens.map((token, tokenIndex) => {
                if (token.unitIndex === undefined) {
                  return (
                    <React.Fragment key={tokenIndex}>
                      {token.text}
                    </React.Fragment>
                  );
                }
                return renderUnit(token.text, token.unitIndex, tokenIndex);
              })
            )}
          </span>
        );
      })}
    </span>
  );
};
