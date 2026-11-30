import { describe, expect, it } from "vitest";
import type { PartNodeDto } from "../src/guardrails";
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
});
