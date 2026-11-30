import { describe, expect, it } from "vitest";
import type { OperationSliceDto } from "../src/guardrails";
import { buildAuthorPrompt } from "../src/step_agent";

describe("buildAuthorPrompt", () => {
  it("uses station quantities in the material context and falls back to BOM shares", () => {
    const slice: OperationSliceDto = {
      op_code: "A10-1",
      sheet_name: "A10-1 装配",
      is_critical_star: false,
      channel: "cad_3d",
      jig_codes: [],
      active_parts: [
        {
          part_code: "P1",
          bom_name: "螺钉",
          step_product_name: null,
          material_tier: "exact",
          bom_qty: 9.5,
          station_qty: 2,
          unit: "PCS",
          occurrences: [],
          synthesized_anchors_mm: [],
        },
        {
          part_code: "P2",
          bom_name: "垫片",
          step_product_name: null,
          material_tier: "exact",
          bom_qty: 9.5,
          station_qty: null,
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
    const prompt = buildAuthorPrompt({ slice, instructions_text: "" }, []);
    const dataLine = prompt.split("\n").find((line) => line.startsWith("工序数据："));
    const payload = JSON.parse(dataLine!.slice("工序数据：".length)) as {
      materials: Array<{ qty: string }>;
    };

    expect(payload.materials.map((part) => part.qty)).toEqual(["2", "9.5"]);
  });
});
