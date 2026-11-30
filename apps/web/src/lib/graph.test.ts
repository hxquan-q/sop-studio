import { describe, expect, it } from "vitest";
import type { OperationSlice } from "./api";
import { buildProductFlow } from "./graph";

function operation(opCode: string, bomQty: number, stationQty: number): OperationSlice {
  return {
    op_code: opCode,
    sheet_name: `${opCode} 装配`,
    is_critical_star: false,
    channel: "cad_3d",
    jig_codes: [],
    active_parts: [
      {
        part_code: "110202050358",
        bom_name: "螺钉 M2.5×8",
        step_product_name: null,
        material_tier: "gb_fastener",
        bom_qty: bomQty,
        station_qty: stationQty,
        unit: "PCS",
        occurrences: ["step:1", "step:2"],
        synthesized_anchors_mm: [],
      },
    ],
    historical_occurrences: [],
    authorized_constraints: [],
    allowed_warnings: [],
    ambiguity_flag: false,
    quality_flags: [],
    slice_sha256: opCode,
  };
}

describe("buildProductFlow", () => {
  it("shows conserved BOM quantity rather than a station quantity", () => {
    const flow = buildProductFlow([operation("A10-1", 9.5, 2), operation("A17", 9.5, 19)]);
    const part = flow.nodes.find((node) => node.type === "part");

    expect(part?.data).toMatchObject({ bom_qty: 19 });
  });
});
