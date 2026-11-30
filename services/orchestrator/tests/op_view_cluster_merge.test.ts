import { describe, expect, it } from "vitest";
import { countSegmentCrossings } from "../src/guardrails";
import {
  mergeProcessCalloutClusters,
  planOperationView,
  solveFourQuadrantCallouts,
} from "../src/op_view";

describe("process callout cluster merging", () => {
  it("merges cluster centres that drift to the same pixel", () => {
    const anchors_mm: [number, number, number][] = [
      [0, 0, 0],
      [40, 0, 0],
      [20, 0, 0],
      ...Array.from({ length: 100 }, () => [40, 0, 0] as [number, number, number]),
    ];
    const view = planOperationView(
      [{ name: "Housing", bbox: { min: [-500, -500, -500], max: [500, 500, 500] } }],
      { active_parts: [], historical_occurrences: ["Housing"] },
      [800, 600],
      [{ part_code: "SCREW", bom_name: "Screw", occurrences: [], anchors_mm }],
      "positive-z",
    );

    expect(view.callouts).toHaveLength(1);
    expect(view.callouts[0]?.member_anchors_px).toHaveLength(anchors_mm.length);
    expect(countSegmentCrossings(view.callouts)).toBe(0);
  });

  it("merges cluster centres that round to the same pixel", () => {
    const clusters = mergeProcessCalloutClusters([
      {
        label: "1 A",
        anchor: [10.05, 10.05] as [number, number],
        count: 2,
        radius: 0.5,
        partCounts: new Map([[0, 2]]),
        member_anchors_px: [[10, 10], [10.1, 10.1]],
      },
      {
        label: "2 B",
        anchor: [10.49, 10.49] as [number, number],
        count: 1,
        radius: 0.5,
        partCounts: new Map([[1, 1]]),
        member_anchors_px: [[10.49, 10.49]],
      },
    ]);
    const callouts = solveFourQuadrantCallouts([800, 600], clusters);

    expect(callouts).toHaveLength(1);
    expect(clusters[0]).toMatchObject({ count: 3, radius: 0.5 });
    expect(clusters[0]?.anchor[0]).toBeCloseTo((10.05 * 2 + 10.49) / 3);
    expect(clusters[0]?.anchor[1]).toBeCloseTo((10.05 * 2 + 10.49) / 3);
    expect([...clusters[0]!.partCounts]).toEqual([[0, 2], [1, 1]]);
    expect(clusters[0]?.member_anchors_px).toHaveLength(3);
  });

  it("moves collinear top-rail leaders to an adjacent rail", () => {
    const callouts = solveFourQuadrantCallouts([800, 600], [
      { label: "Part A", anchor: [400, 100] },
      { label: "Part B", anchor: [400, 140] },
    ]);

    expect(callouts).toHaveLength(2);
    expect(countSegmentCrossings(callouts)).toBe(0);
  });
});
