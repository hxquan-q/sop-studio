import type { Callout } from "../model/Callout";
import type { Panel } from "../model/Panel";
import type { Point } from "../model/Point";
import type { Rect } from "../model/Rect";

export const EMU_PER_MM = 36000;

export function emuToMm(value: number): number {
  return Math.round((value / EMU_PER_MM) * 10) / 10;
}

export type PercentBox = { left: number; top: number; width: number; height: number };

/** 本页所有图、标注框与指针尖端的外接框，图区以它为坐标系。 */
export function figureBounds(panels: Panel[], callouts: Callout[]): Rect | null {
  const xs: number[] = [];
  const ys: number[] = [];
  const add = (rect: Rect) => {
    xs.push(rect.x, rect.x + rect.cx);
    ys.push(rect.y, rect.y + rect.cy);
  };
  panels.forEach((panel) => add(panel.rect));
  callouts.forEach((callout) => {
    add(callout.rect);
    xs.push(callout.tip.x);
    ys.push(callout.tip.y);
  });
  if (xs.length === 0) return null;
  const x = Math.min(...xs);
  const y = Math.min(...ys);
  const cx = Math.max(...xs) - x;
  const cy = Math.max(...ys) - y;
  return cx > 0 && cy > 0 ? { x, y, cx, cy } : null;
}

export function toPercent(rect: Rect, bounds: Rect): PercentBox {
  return {
    left: ((rect.x - bounds.x) / bounds.cx) * 100,
    top: ((rect.y - bounds.y) / bounds.cy) * 100,
    width: (rect.cx / bounds.cx) * 100,
    height: (rect.cy / bounds.cy) * 100,
  };
}

/** 引线起点：标注框上离指针尖端最近的点（尖端落在框内时即尖端本身）。 */
export function leaderStart(rect: Rect, tip: Point): Point {
  return {
    x: Math.min(Math.max(tip.x, rect.x), rect.x + rect.cx),
    y: Math.min(Math.max(tip.y, rect.y), rect.y + rect.cy),
  };
}
