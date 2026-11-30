import { describe, expect, it } from "vitest";
import { highlightCandidates, resolveHighlightParts } from "../src/highlight_parts";
import type { StoredJobState, StoredOperationState } from "../src/server";

function operation(
  opCode: string,
  activeParts: Array<{ part_code: string; bom_name: string; occurrences: string[] }>,
  historical: string[],
): StoredOperationState {
  return {
    slice: {
      op_code: opCode,
      sheet_name: opCode,
      active_parts: activeParts,
      historical_occurrences: historical,
    },
  } as unknown as StoredOperationState;
}

function fixture() {
  const parts = Array.from({ length: 9 }, (_, index) => ({
    part_code: `P${index + 1}`,
    bom_name: `零件${index + 1}`,
    occurrences: [`body-${index + 1}`],
  }));
  const job = {
    product_graph: { parts },
    operations: new Map([
      ["OP-1", operation("OP-1", [parts[0]!], [])],
      ["T01", operation("T01", [], ["body-1", "body-2", "body-9", "not-in-eval"])],
    ]),
  } as unknown as StoredJobState;
  const bodies = [
    ...parts.slice(0, 8).map((part, index) => ({
      name: `body-${index + 1}`,
      bbox: { min: [index * 20, 0, 0] as [number, number, number], max: [index * 20 + 10, 10, 10] as [number, number, number] },
    })),
  ];
  return { job, parts, bodies };
}

describe("process-only highlight candidates", () => {
  it("keeps only prior installed part occurrences present in SolidCraft eval", () => {
    const { job } = fixture();
    expect(highlightCandidates(job, "T01", [
      { name: "body-1", bbox: { min: [0, 0, 0], max: [10, 10, 10] } },
      { name: "body-2", bbox: { min: [0, 0, 0], max: [10, 10, 10] } },
    ])).toEqual([
      { part_code: "P1", bom_name: "零件1", occurrences: ["body-1"] },
      { part_code: "P2", bom_name: "零件2", occurrences: ["body-2"] },
    ]);
  });

  it("rejects active stations, duplicate or excessive codes, and unknown eval bodies", () => {
    const { job, bodies } = fixture();
    expect(resolveHighlightParts(job, "OP-1", ["P1"], bodies).ok).toBe(false);
    expect(resolveHighlightParts(job, "T01", ["P1", "P1"], bodies).ok).toBe(false);
    expect(resolveHighlightParts(job, "T01", Array.from({ length: 9 }, (_, i) => `P${i + 1}`), bodies).ok).toBe(false);
    expect(resolveHighlightParts(job, "T01", ["P9"], bodies).ok).toBe(false);
    expect(resolveHighlightParts(job, "T01", ["UNKNOWN"], bodies).ok).toBe(false);
  });

  it("resolves valid codes to the exact installed body occurrences", () => {
    const { job, bodies } = fixture();
    expect(resolveHighlightParts(job, "T01", ["P2", "P1"], bodies)).toEqual({
      ok: true,
      parts: [
        { part_code: "P2", bom_name: "零件2", occurrences: ["body-2"] },
        { part_code: "P1", bom_name: "零件1", occurrences: ["body-1"] },
      ],
    });
  });
});
