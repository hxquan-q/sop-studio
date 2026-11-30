import { describe, expect, it } from "vitest";
import {
  EMU_PER_PX,
  calloutAdj,
  clampRect,
  countLeaderCrossings,
  describeCallout,
  emuFromPx,
  pyRound,
  type CalloutPlacement,
} from "./callout";

describe("callout geometry parity with the Python compiler (M5)", () => {
  it("matches the wedgeRoundRectCallout tip formula", () => {
    // box 24..176 x 122..158, tip at (360, 140): w=152, h=36, c=(100,140)
    expect(calloutAdj([360, 140], [24, 122, 176, 158])).toEqual([
      Math.round(((360 - 100) / 152) * 100000),
      0,
    ]);
    expect(calloutAdj([100, 140], [24, 122, 176, 158])).toEqual([0, 0]);
    // vertical offset only moves adj2
    expect(calloutAdj([100, 158], [24, 122, 176, 158])).toEqual([0, 50000]);
  });

  it("rounds ties to even like Python's round(), not away from zero like Math.round()", () => {
    expect(pyRound(0.5)).toBe(0);
    expect(pyRound(1.5)).toBe(2);
    expect(pyRound(2.5)).toBe(2);
    expect(pyRound(-0.5)).toBe(0);
    expect(pyRound(-1.5)).toBe(-2);
    expect(Math.round(-1.5)).toBe(-1);
  });

  it("clamps degenerate boxes to the injector minimum and converts px to EMU", () => {
    expect(clampRect([10, 10, 12, 12])).toEqual([10, 10, 34, 26]);
    expect(emuFromPx(1)).toBe(EMU_PER_PX);
    const wedge = describeCallout({
      id: "c1",
      label: "x",
      anchor_px: [360, 140],
      box_rect_px: [24, 122, 176, 158],
      visible: true,
    });
    expect(wedge.emu).toEqual({ x: 24 * 9525, y: 122 * 9525, w: 152 * 9525, h: 36 * 9525 });
    expect(wedge.attach).toEqual([176, 140]);
  });

  it("counts a leader crossing only when two leader segments actually intersect", () => {
    const base: CalloutPlacement = {
      id: "a",
      label: "a",
      anchor_px: [300, 100],
      box_rect_px: [10, 90, 60, 110],
      visible: true,
    };
    // Leader a: (300,100) -> (60,100), i.e. a horizontal line at y=100 spanning x 60..300.
    const crossing: CalloutPlacement = {
      id: "b",
      label: "b",
      anchor_px: [200, 200],
      box_rect_px: [190, 220, 240, 240],
      visible: true,
    };
    // Leader b: (200,200) -> (200,220); it crosses y=100? No — it stops at y=200.
    expect(countLeaderCrossings([base, crossing])).toBe(0);

    const through: CalloutPlacement = {
      id: "c",
      label: "c",
      anchor_px: [200, 140],
      box_rect_px: [190, 10, 240, 40],
      visible: true,
    };
    // Leader c: (200,140) -> (200,40): vertical at x=200 spanning y 40..140, crosses y=100.
    expect(countLeaderCrossings([base, through])).toBe(1);
    expect(countLeaderCrossings([{ ...through, visible: false }, base])).toBe(0);
  });

  it("does not count leaders sharing a target anchor as crossing", () => {
    const first: CalloutPlacement = {
      id: "a",
      label: "a",
      anchor_px: [300, 100],
      box_rect_px: [10, 90, 60, 110],
      visible: true,
    };
    const second: CalloutPlacement = {
      id: "b",
      label: "b",
      anchor_px: [300, 100],
      box_rect_px: [10, 130, 60, 150],
      visible: true,
    };

    expect(countLeaderCrossings([first, second])).toBe(0);
  });
});
