import { describe, expect, it } from 'vitest';
import { alignFrame, snapLines, snapMove, snapToLines } from '../src/scene/editing';

const canvas = { width: 1920, height: 1080 };

describe('snapLines', () => {
  it('includes canvas edges and centres plus sibling edges and centres', () => {
    const lines = snapLines([{ x: 500, y: 300, width: 300, height: 100 }], canvas);
    expect(lines.x).toEqual([0, 960, 1920, 500, 650, 800]);
    expect(lines.y).toEqual([0, 540, 1080, 300, 350, 400]);
  });
});

describe('snapToLines', () => {
  it('snaps a single coordinate to the nearest line and reports it', () => {
    const result = snapToLines(497, [0, 960, 1920, 500], 6);
    expect(result.value).toBe(500);
    expect(result.guide).toBe(500);
  });

  it('leaves the coordinate alone outside the threshold', () => {
    const result = snapToLines(480, [0, 500], 6);
    expect(result.value).toBe(480);
    expect(result.guide).toBeUndefined();
  });

  it('picks the closest of several lines within reach', () => {
    expect(snapToLines(497, [500, 496], 6).value).toBe(496);
  });
});

describe('snapMove', () => {
  it('snaps to the canvas centre', () => {
    const frame = { x: 866, y: 500, width: 200, height: 100 };
    const result = snapMove(frame, [], canvas, 6);
    expect(result.x).toBe(860);
    expect(result.guides.x).toBe(960);
    expect(result.guides.y).toBeUndefined();
  });

  it('snaps to a sibling element edge and reports the guide', () => {
    const frame = { x: 396, y: 100, width: 100, height: 50 };
    const sibling = { x: 500, y: 300, width: 300, height: 100 };
    const result = snapMove(frame, [sibling], canvas, 6);
    expect(result.x).toBe(400);
    expect(result.guides.x).toBe(500);
  });

  it('snaps to a sibling centre', () => {
    const frame = { x: 596, y: 100, width: 100, height: 50 };
    const sibling = { x: 500, y: 300, width: 300, height: 100 };
    const result = snapMove(frame, [sibling], canvas, 6);
    expect(result.x).toBe(600);
    expect(result.guides.x).toBe(650);
  });

  it('does not move when nothing is within the threshold', () => {
    const frame = { x: 100, y: 100, width: 100, height: 50 };
    const result = snapMove(frame, [], canvas, 6);
    expect(result.x).toBe(100);
    expect(result.y).toBe(100);
    expect(result.guides).toEqual({});
  });

  it('snaps vertical edges too', () => {
    const frame = { x: 100, y: 998, width: 100, height: 80 };
    const result = snapMove(frame, [], canvas, 6);
    expect(result.y).toBe(1000);
    expect(result.guides.y).toBe(1080);
  });
});

describe('alignFrame', () => {
  const frame = { x: 300, y: 200, width: 400, height: 300 };

  it('aligns to each horizontal edge', () => {
    expect(alignFrame(frame, canvas, 'left').x).toBe(0);
    expect(alignFrame(frame, canvas, 'center').x).toBe(760);
    expect(alignFrame(frame, canvas, 'right').x).toBe(1520);
  });

  it('aligns to each vertical edge and preserves size', () => {
    expect(alignFrame(frame, canvas, 'top').y).toBe(0);
    expect(alignFrame(frame, canvas, 'middle').y).toBe(390);
    expect(alignFrame(frame, canvas, 'bottom').y).toBe(780);
    expect(alignFrame(frame, canvas, 'center').width).toBe(400);
    expect(alignFrame(frame, canvas, 'middle').height).toBe(300);
  });
});
