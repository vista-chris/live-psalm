import type { LyricMotionSettings } from '../types/presentation';
import {
  buildLyricMotionPlanFromLines,
  evaluateLyricMotion,
  isLyricMotionEnabled,
  type LyricMotionFrame,
  type LyricMotionPlan,
  type LyricMotionUnitState
} from './lyricMotion';

export interface CanvasLyricMotionOptions {
  lines: string[];
  settings?: LyricMotionSettings | null;
  elapsedMs: number;
  /** Alignment anchor X. */
  x: number;
  /** Vertical centre of the first line. */
  startY: number;
  lineHeight: number;
  fontSize: number;
  /** Full CSS font string, e.g. `800 52px Inter, sans-serif`. */
  font: string;
  color: string;
  align: CanvasTextAlign;
  /** Box height used for drift translation, matching the settled geometry. */
  stageHeight: number;
  driftCenterX: number;
  driftCenterY: number;
  shadowColor?: string;
  shadowBlur?: number;
  shadowOffsetY?: number;
  reducedMotion?: boolean;
}

function resetLetterSpacing(ctx: CanvasRenderingContext2D) {
  if ('letterSpacing' in ctx) {
    try {
      (ctx as CanvasRenderingContext2D & { letterSpacing: string }).letterSpacing = '0px';
    } catch {
      /* older canvas implementations */
    }
  }
}

function setLetterSpacing(ctx: CanvasRenderingContext2D, px: number) {
  if ('letterSpacing' in ctx) {
    try {
      (ctx as CanvasRenderingContext2D & { letterSpacing: string }).letterSpacing = `${px}px`;
    } catch {
      /* optional canvas feature */
    }
  }
}

function applyUnitPaint(
  ctx: CanvasRenderingContext2D,
  unit: LyricMotionUnitState,
  fontSize: number,
  stageHeight: number,
  opts: CanvasLyricMotionOptions
) {
  const dx = unit.dxEm * fontSize;
  const dy = unit.dyEm * fontSize + unit.dyHeight * stageHeight;
  ctx.globalAlpha *= Math.min(1, Math.max(0, unit.opacity));
  ctx.translate(dx, dy);
  if (Math.abs(unit.scaleX - 1) > 0.0001 || Math.abs(unit.scaleY - 1) > 0.0001) {
    ctx.scale(unit.scaleX, unit.scaleY);
  }
  if (Math.abs(unit.rotate) > 0.0001) ctx.rotate(unit.rotate);
  if (unit.blurEm > 0.001) ctx.filter = `blur(${(unit.blurEm * fontSize).toFixed(2)}px)`;
  if (opts.shadowColor && (opts.shadowBlur || opts.shadowOffsetY)) {
    ctx.shadowColor = opts.shadowColor;
    ctx.shadowBlur = opts.shadowBlur || 0;
    ctx.shadowOffsetY = opts.shadowOffsetY || 0;
  }
}

function clipUnit(
  ctx: CanvasRenderingContext2D,
  unit: LyricMotionUnitState,
  centerX: number,
  top: number,
  width: number,
  height: number,
  fontSize: number
) {
  const hasClipX = typeof unit.clipX === 'number' && unit.clipX < 0.999;
  const hasClipY = typeof unit.clipY === 'number' && unit.clipY < 0.999;
  if (!hasClipX && !hasClipY) return;
  const pad = fontSize * 0.35;
  const fullWidth = width + pad * 2;
  const fullHeight = height + pad * 2;
  ctx.beginPath();
  if (hasClipX) {
    // Unveil opens from the group centre and extends one em past the text on
    // both sides, as in the reference crop window.
    const half = Math.max(0, width / 2 + fontSize) * Math.max(0, unit.clipX || 0);
    ctx.rect(centerX - half, top - pad, half * 2, fullHeight);
  } else {
    const h = fullHeight * Math.max(0, Math.min(1, unit.clipY || 0));
    ctx.rect(centerX - width / 2 - pad, top - pad, fullWidth, h);
  }
  ctx.clip();
}

function drawSingleUnit(
  ctx: CanvasRenderingContext2D,
  text: string,
  width: number,
  centerX: number,
  centerY: number,
  unit: LyricMotionUnitState,
  opts: CanvasLyricMotionOptions
) {
  if (unit.opacity <= 0.002) return;
  ctx.save();
  const top = centerY - opts.fontSize * 0.72;
  const clipHeight = opts.lineHeight || opts.fontSize * 1.25;
  // Clipping is screen/box-anchored, so set it up before the local transform
  // moves the glyphs.
  clipUnit(
    ctx,
    unit,
    centerX,
    top,
    Math.max(width, opts.fontSize * 0.5),
    clipHeight,
    opts.fontSize
  );
  ctx.translate(centerX, centerY);
  applyUnitPaint(ctx, unit, opts.fontSize, opts.stageHeight, opts);
  if (unit.letterSpacingEm > 0.0005) {
    setLetterSpacing(ctx, unit.letterSpacingEm * opts.fontSize);
  }
  ctx.font = opts.font;
  ctx.fillStyle = opts.color;
  ctx.textAlign = 'center';
  ctx.textBaseline = 'middle';
  ctx.fillText(text, 0, 0);
  resetLetterSpacing(ctx);
  ctx.restore();
}

/**
 * Draws wrapped lyric lines using the shared motion plan. Returns false when
 * motion is off/reduced so the caller can keep its existing static painter.
 */
export function drawCanvasLyricMotion(
  ctx: CanvasRenderingContext2D,
  opts: CanvasLyricMotionOptions
): boolean {
  if (opts.reducedMotion) return false;
  if (!isLyricMotionEnabled(opts.settings)) return false;
  if (!opts.lines.length) return false;
  const plan = buildLyricMotionPlanFromLines(opts.lines, opts.settings);
  if (!plan.unitCount || plan.durationMs <= 0) return false;
  return drawCanvasLyricMotionPlan(ctx, plan, opts);
}

export function drawCanvasLyricMotionPlan(
  ctx: CanvasRenderingContext2D,
  plan: LyricMotionPlan,
  opts: CanvasLyricMotionOptions
): boolean {
  if (!plan.unitCount || plan.durationMs <= 0) return false;
  const frame: LyricMotionFrame = evaluateLyricMotion(plan, opts.elapsedMs);
  const drift = frame.drift;
  ctx.save();
  ctx.font = opts.font;
  ctx.textBaseline = 'middle';
  ctx.fillStyle = opts.color;

  if (Math.abs(drift.scale - 1) > 0.0001 || Math.abs(drift.dyHeight) > 0.00001) {
    ctx.translate(
      opts.driftCenterX,
      opts.driftCenterY + drift.dyHeight * opts.stageHeight
    );
    ctx.scale(drift.scale, drift.scale);
    ctx.translate(-opts.driftCenterX, -opts.driftCenterY);
  }
  if (frame.carousel && frame.carousel.offsetFraction > 0.0001) {
    // The whole column is one piece: move the finished block up from below
    // with the reference spring slot (column height plus a line gap).
    const blockHeight = Math.max(1, plan.lines.length) * opts.lineHeight;
    ctx.translate(0, frame.carousel.offsetFraction * (blockHeight + opts.fontSize));
  }

  for (let lineIndex = 0; lineIndex < plan.lines.length; lineIndex += 1) {
    const line = plan.lines[lineIndex];
    const centerY = opts.startY + lineIndex * opts.lineHeight;
    if (!line.text) continue;

    ctx.font = opts.font;
    resetLetterSpacing(ctx);
    const widths = line.tokens.map(token => ctx.measureText(token.text).width);
    const lineWidth = widths.reduce((sum, width) => sum + width, 0);
    if (lineWidth <= 0 && line.unitIndices.length === 0) continue;
    const lineLeft =
      opts.align === 'center'
        ? opts.x - lineWidth / 2
        : opts.align === 'right'
        ? opts.x - lineWidth
        : opts.x;

    if (plan.group === 'line') {
      const unitIndex = line.unitIndices[0];
      if (unitIndex === undefined) continue;
      const unit = frame.units[unitIndex];
      if (!unit) continue;
      // LetterSpacing changes the rendered line width; keep its centre stable.
      let drawWidth = lineWidth;
      if (unit.letterSpacingEm > 0.0005) {
        setLetterSpacing(ctx, unit.letterSpacingEm * opts.fontSize);
        drawWidth = ctx.measureText(line.text).width;
        resetLetterSpacing(ctx);
      }
      const centerX =
        opts.align === 'center'
          ? opts.x
          : opts.align === 'right'
          ? opts.x - drawWidth / 2
          : opts.x + drawWidth / 2;
      drawSingleUnit(ctx, line.text, drawWidth, centerX, centerY, unit, opts);
      continue;
    }

    let cursor = lineLeft;
    for (let tokenIndex = 0; tokenIndex < line.tokens.length; tokenIndex += 1) {
      const token = line.tokens[tokenIndex];
      const width = widths[tokenIndex];
      if (token.unitIndex !== undefined) {
        const unit = frame.units[token.unitIndex];
        if (unit) {
          drawSingleUnit(
            ctx,
            token.text,
            width,
            cursor + width / 2,
            centerY,
            unit,
            opts
          );
        }
      }
      cursor += width;
    }
  }

  resetLetterSpacing(ctx);
  ctx.restore();
  return true;
}
