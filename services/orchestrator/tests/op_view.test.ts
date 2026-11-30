import { describe, expect, it } from "vitest";
import { countSegmentCrossings, type PartNodeDto } from "../src/guardrails";
import { planOperationView } from "../src/op_view";

describe("planOperationView", () => {
  it("uses the station quantity in active-part callout labels", () => {
    const part: PartNodeDto = {
      part_code: "P1",
      bom_name: "螺钉",
      step_product_name: null,
      material_tier: "exact",
      bom_qty: 9.5,
      station_qty: 2,
      unit: "PCS",
      occurrences: ["Screw_1"],
      synthesized_anchors_mm: [],
    };
    const view = planOperationView(
      [{ name: "Screw_1", bbox: { min: [0, 0, 0], max: [10, 10, 10] } }],
      { active_parts: [part], historical_occurrences: [] },
      [800, 600],
    );

    expect(view.callouts[0]?.label).toBe("螺钉×2");
  });

  it("highlights installed parts at process-only stations without a quantity label", () => {
    const bodies = [
      { name: "Screw_1", bbox: { min: [0, 0, 0] as [number, number, number], max: [10, 10, 10] as [number, number, number] } },
      { name: "Housing", bbox: { min: [20, 0, 0] as [number, number, number], max: [30, 10, 10] as [number, number, number] } },
    ];
    const view = planOperationView(
      bodies,
      { active_parts: [], historical_occurrences: ["Screw_1", "Housing"] },
      [800, 600],
      [{ part_code: "P1", bom_name: "调谐螺杆", occurrences: ["Screw_1"] }],
    );

    expect(view.highlight).toEqual(["Screw_1"]);
    expect(view.context).toEqual(["Housing"]);
    expect(view.callouts).toHaveLength(1);
    expect(view.callouts[0]?.label).toBe("调谐螺杆");
    expect(countSegmentCrossings(view.callouts)).toBe(0);
  });

  it("fits long labels to the callout box and keeps the quantity suffix", () => {
    const part: PartNodeDto = {
      part_code: "P1",
      bom_name: "调谐螺杆SGR8.926.000017",
      step_product_name: null,
      material_tier: "exact",
      bom_qty: 9.5,
      station_qty: 2,
      unit: "PCS",
      occurrences: ["Screw_1"],
      synthesized_anchors_mm: [],
    };
    const view = planOperationView(
      [{ name: "Screw_1", bbox: { min: [0, 0, 0], max: [10, 10, 10] } }],
      { active_parts: [part], historical_occurrences: [] },
      [800, 600],
    );

    expect(view.callouts[0]?.label).toBe("调谐螺杆S…×2");
    expect(Array.from(view.callouts[0]!.label)).toHaveLength(8);
  });

  it("marks truncated process-only labels with an ellipsis", () => {
    const view = planOperationView(
      [{ name: "Housing", bbox: { min: [0, 0, 0], max: [10, 10, 10] } }],
      { active_parts: [], historical_occurrences: ["Housing"] },
      [800, 600],
      [{ part_code: "P1", bom_name: "外壳零件名称非常长", occurrences: ["Housing"] }],
    );

    expect(view.callouts[0]?.label).toBe("外壳零件名称非…");
    expect(Array.from(view.callouts[0]!.label)).toHaveLength(8);
  });
});
