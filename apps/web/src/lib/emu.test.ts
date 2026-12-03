import { describe, expect, it } from "vitest";
import type { Callout } from "../model/Callout";
import type { Panel } from "../model/Panel";
import { figureBounds, leaderStart, toPercent } from "./emu";

const panel: Panel = { id: "p", viewId: "v", image: "p.png", rect: { x: 1000, y: 2000, cx: 4000, cy: 2000 } };
const callout: Callout = {
  id: "c",
  panelId: "p",
  text: "标注",
  rect: { x: 4000, y: 2500, cx: 500, cy: 500 },
  tip: { x: 6000, y: 1000 },
};

describe("图区坐标", () => {
  it("外接框包含图、标注框和框外的指针尖端", () => {
    expect(figureBounds([panel], [callout])).toEqual({ x: 1000, y: 1000, cx: 5000, cy: 3000 });
    expect(figureBounds([], [])).toBeNull();
  });

  it("EMU 矩形按外接框换算成百分比", () => {
    const bounds = figureBounds([panel], [callout])!;
    const box = toPercent(panel.rect, bounds);
    expect(box.left).toBe(0);
    expect(box.top).toBeCloseTo(100 / 3);
    expect(box.width).toBe(80);
    expect(box.height).toBeCloseTo(200 / 3);
  });

  it("引线从标注框上离尖端最近的点出发", () => {
    expect(leaderStart(callout.rect, callout.tip)).toEqual({ x: 4500, y: 2500 });
    expect(leaderStart(callout.rect, { x: 4200, y: 2700 })).toEqual({ x: 4200, y: 2700 });
  });
});