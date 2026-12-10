/**
 * Pure scene-editing geometry: element-to-element snapping and alignment.
 * Keeping it out of the component makes the behaviour testable and reusable
 * by the future multi-select tooling.
 */

import type { SceneFrame } from './types';

export interface SnapGuide {
  x?: number;
  y?: number;
}

export interface SnapMoveResult {
  x: number;
  y: number;
  guides: SnapGuide;
}

export type AlignEdge = 'left' | 'center' | 'right' | 'top' | 'middle' | 'bottom';

/** Candidate snap lines on each axis: canvas edges/centre plus sibling edges. */
export function snapLines(
  siblings: Pick<SceneFrame, 'x' | 'y' | 'width' | 'height'>[],
  canvas: { width: number; height: number }
): { x: number[]; y: number[] } {
  const x = [0, canvas.width / 2, canvas.width];
  const y = [0, canvas.height / 2, canvas.height];
  for (const sibling of siblings) {
    x.push(sibling.x, sibling.x + sibling.width / 2, sibling.x + sibling.width);
    y.push(sibling.y, sibling.y + sibling.height / 2, sibling.y + sibling.height);
  }
  return { x, y };
}

/** Snaps one coordinate to the nearest candidate line within `threshold`. */
export function snapToLines(
  value: number,
  lines: number[],
  threshold = 6
): { value: number; guide?: number } {
  let best: { delta: number; guide: number } | null = null;
  for (const line of lines) {
    const delta = line - value;
    if (Math.abs(delta) > threshold) continue;
    if (!best || Math.abs(delta) < Math.abs(best.delta)) {
      best = { delta, guide: line };
    }
  }
  return best ? { value: value + best.delta, guide: best.guide } : { value };
}

/**
 * Snaps a moving frame to canvas and sibling edges/centres.
 *
 * The nearest of the frame's left/centre/right (and top/middle/bottom) lines
 * within `threshold` wins; the returned guide is the line that was matched.
 */
export function snapMove(
  frame: Pick<SceneFrame, 'x' | 'y' | 'width' | 'height'>,
  siblings: Pick<SceneFrame, 'x' | 'y' | 'width' | 'height'>[],
  canvas: { width: number; height: number },
  threshold = 6
): SnapMoveResult {
  const xCandidates = [0, canvas.width / 2, canvas.width];
  const yCandidates = [0, canvas.height / 2, canvas.height];
  for (const sibling of siblings) {
    xCandidates.push(sibling.x, sibling.x + sibling.width / 2, sibling.x + sibling.width);
    yCandidates.push(sibling.y, sibling.y + sibling.height / 2, sibling.y + sibling.height);
  }

  const snapAxis = (
    position: number,
    size: number,
    candidates: number[]
  ): { position: number; guide?: number } => {
    const lines = [position, position + size / 2, position + size];
    let best: { delta: number; guide: number } | null = null;
    for (const line of lines) {
      for (const candidate of candidates) {
        const delta = candidate - line;
        if (Math.abs(delta) > threshold) continue;
        if (!best || Math.abs(delta) < Math.abs(best.delta)) {
          best = { delta, guide: candidate };
        }
      }
    }
    return best ? { position: position + best.delta, guide: best.guide } : { position };
  };

  const horizontal = snapAxis(frame.x, frame.width, xCandidates);
  const vertical = snapAxis(frame.y, frame.height, yCandidates);
  return {
    x: horizontal.position,
    y: vertical.position,
    guides: {
      ...(horizontal.guide !== undefined ? { x: horizontal.guide } : {}),
      ...(vertical.guide !== undefined ? { y: vertical.guide } : {})
    }
  };
}

export function alignFrame(
  frame: SceneFrame,
  canvas: { width: number; height: number },
  edge: AlignEdge
): SceneFrame {
  const next: SceneFrame = { ...frame };
  if (edge === 'left') next.x = 0;
  if (edge === 'center') next.x = Math.round((canvas.width - frame.width) / 2);
  if (edge === 'right') next.x = Math.round(canvas.width - frame.width);
  if (edge === 'top') next.y = 0;
  if (edge === 'middle') next.y = Math.round((canvas.height - frame.height) / 2);
  if (edge === 'bottom') next.y = Math.round(canvas.height - frame.height);
  return next;
}
