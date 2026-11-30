export const BACKDROP_SIZE_PX = [720, 560] as const;

/**
 * Callout geometry, kept bit-for-bit identical to the Python compiler so that a callout dragged
 * in the browser reads back the same numbers the sheet is compiled with.
 * Source of truth: services/sop-compiler/src/ooxml_compiler/callout_solver.py.
 */

/** 1 px at 96 DPI is 9,525 EMU (ooxml_injector.py `EMU_PER_PX`). */
export const EMU_PER_PX = 9525;

/** Minimum box side in px before the OOXML injector clamps to 24×16 px. */
export const MIN_BOX_W_PX = 24;
export const MIN_BOX_H_PX = 16;

export type RectPx = [number, number, number, number]; // [xMin, yMin, xMax, yMax]
export type PointPx = [number, number];

export interface CalloutPlacement {
  id: string;
  label: string;
  anchor_px: PointPx;
  box_rect_px: RectPx;
  visible: boolean;
}

export interface CalloutWedge {
  adj1: number;
  adj2: number;
  boxPx: RectPx;
  emu: { x: number; y: number; w: number; h: number };
  /** Attachment point of the leader line on the box edge (Python `_box_attach_point`). */
  attach: PointPx;
}

/**
 * Python `round()` on a float uses banker's rounding; `Math.round` rounds .5 away from zero.
 * The values here are pixel deltas scaled by 100000, so landing exactly on .5 needs a tip that
 * sits precisely on a 1/200000-px grid — but the two must still agree when it happens.
 */
export function pyRound(value: number): number {
  const floor = Math.floor(value);
  const diff = value - floor;
  if (diff > 0.5) return floor + 1;
  if (diff < 0.5) return floor;
  return floor % 2 === 0 ? floor : floor + 1;
}

export function boxWidth(rect: RectPx): number {
  return Math.max(rect[2] - rect[0], 1e-6);
}

export function boxHeight(rect: RectPx): number {
  return Math.max(rect[3] - rect[1], 1e-6);
}

/**
 * Exact OOXML wedgeRoundRectCallout tip formula:
 * `adj1 = round(((tip_x - box_center_x) / box_w) * 100000)`, likewise for `adj2`.
 */
export function calloutAdj(tip: PointPx, rect: RectPx): [number, number] {
  const w = boxWidth(rect);
  const h = boxHeight(rect);
  const cx = (rect[0] + rect[2]) * 0.5;
  const cy = (rect[1] + rect[3]) * 0.5;
  return [
    pyRound(((tip[0] - cx) / w) * 100000),
    pyRound(((tip[1] - cy) / h) * 100000),
  ];
}

export function emuFromPx(px: number): number {
  return pyRound(px * EMU_PER_PX);
}

export function boxAttachPoint(tip: PointPx, rect: RectPx): PointPx {
  return [
    Math.min(Math.max(tip[0], rect[0]), rect[2]),
    Math.min(Math.max(tip[1], rect[1]), rect[3]),
  ];
}

export function clampRect(rect: RectPx): RectPx {
  const w = Math.max(rect[2] - rect[0], MIN_BOX_W_PX);
  const h = Math.max(rect[3] - rect[1], MIN_BOX_H_PX);
  return [rect[0], rect[1], rect[0] + w, rect[1] + h];
}

export function describeCallout(c: CalloutPlacement): CalloutWedge {
  const boxPx = clampRect(c.box_rect_px);
  const [adj1, adj2] = calloutAdj(c.anchor_px, boxPx);
  return {
    adj1,
    adj2,
    boxPx,
    emu: {
      x: emuFromPx(boxPx[0]),
      y: emuFromPx(boxPx[1]),
      w: emuFromPx(boxPx[2] - boxPx[0]),
      h: emuFromPx(boxPx[3] - boxPx[1]),
    },
    attach: boxAttachPoint(c.anchor_px, boxPx),
  };
}

function ccw(a: PointPx, b: PointPx, c: PointPx): number {
  return (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0]);
}

function onSegment(a: PointPx, b: PointPx, p: PointPx): boolean {
  return (
    Math.min(a[0], b[0]) - 1e-6 <= p[0] &&
    p[0] <= Math.max(a[0], b[0]) + 1e-6 &&
    Math.min(a[1], b[1]) - 1e-6 <= p[1] &&
    p[1] <= Math.max(a[1], b[1]) + 1e-6
  );
}

/** Same test and the same 1e-6 tolerance as Python `segments_intersect`, collinear cases included. */
function segmentsIntersect(p1: PointPx, p2: PointPx, q1: PointPx, q2: PointPx): boolean {
  const d1 = ccw(p1, p2, q1);
  const d2 = ccw(p1, p2, q2);
  const d3 = ccw(q1, q2, p1);
  const d4 = ccw(q1, q2, p2);
  if (
    ((d1 > 1e-6 && d2 < -1e-6) || (d1 < -1e-6 && d2 > 1e-6)) &&
    ((d3 > 1e-6 && d4 < -1e-6) || (d3 < -1e-6 && d4 > 1e-6))
  ) {
    return true;
  }
  if (Math.abs(d1) <= 1e-6 && onSegment(p1, p2, q1)) return true;
  if (Math.abs(d2) <= 1e-6 && onSegment(p1, p2, q2)) return true;
  if (Math.abs(d3) <= 1e-6 && onSegment(q1, q2, p1)) return true;
  if (Math.abs(d4) <= 1e-6 && onSegment(q1, q2, p2)) return true;
  return false;
}

/**
 * Zero-crossing ratchet (R7) checked while dragging, so the operator sees a crossing before the
 * compiler rejects the sheet. Mirrors `countSegmentCrossings` in services/orchestrator.
 */
export function countLeaderCrossings(callouts: CalloutPlacement[]): number {
  // Hidden callouts draw no leader line, so they cannot cross one — the server's
  // countSegmentCrossings counts the same way (G4 gate).
  const leaders = callouts
    .filter((c) => c.visible)
    .map((c) => ({ a: c.anchor_px, b: boxAttachPoint(c.anchor_px, clampRect(c.box_rect_px)) }));
  let crossings = 0;
  for (let i = 0; i < leaders.length; i += 1) {
    for (let j = i + 1; j < leaders.length; j += 1) {
      const li = leaders[i]!;
      const lj = leaders[j]!;
      if (
        Math.abs(li.a[0] - lj.a[0]) <= 1e-6 &&
        Math.abs(li.a[1] - lj.a[1]) <= 1e-6
      ) {
        continue;
      }
      if (segmentsIntersect(li.a, li.b, lj.a, lj.b)) crossings += 1;
    }
  }
  return crossings;
}
