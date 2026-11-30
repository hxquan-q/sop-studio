import { describe, expect, it } from "vitest";
import type { OperationSlice } from "./api";
import { buildStepSheet } from "./sheet";

describe("buildStepSheet", () => {
  it("uses station quantity in the material list when available", () => {
    const slice: OperationSlice = {
      op_code: "A10-1",
      sheet_name: "A10-1 装配",
      is_critical_star: false,
      channel: "cad_3d",
      jig_codes: [],
      active_parts: [
        {
          part_code: "110202050358",
          bom_name: "螺钉 M2.5×8",
          step_product_name: null,
          material_tier: "gb_fastener",
          bom_qty: 9.5,
          station_qty: 2,
          unit: "PCS",
          occurrences: [],
          synthesized_anchors_mm: [],
        },
      ],
      historical_occurrences: [],
      authorized_constraints: [],
      allowed_warnings: [],
      ambiguity_flag: false,
      quality_flags: [],
      slice_sha256: "slice-hash",
    };

    const sheet = buildStepSheet(slice, "");
    const values = Object.values(sheet.cellData).flatMap((row) => Object.values(row).map((cell) => cell.v));

    expect(values).toContain("螺钉 M2.5×8 (110202050358) × 2 PCS");
  });
});
