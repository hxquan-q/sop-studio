import { describe, expect, it } from "vitest";
import { highlightCandidates, listHighlightCandidates, resolveHighlightParts } from "../src/highlight_parts";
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
  const parts = Array.from({ length: 20 }, (_, index) => ({
    part_code: `P${index + 1}`,
    bom_name: `零件${index + 1}`,
    occurrences: [`body-${index + 1}`],
  }));
  const job = {
    product_graph: { parts },
    operations: new Map([
      ["OP-1", operation("OP-1", [parts[0]!, parts[1]!], [])],
      ["T01", operation("T01", [], ["body-1", "body-2", "body-9", "not-in-eval"])],
    ]),
  } as unknown as StoredJobState;
  const bodies = [
    ...parts.map((part, index) => ({
      name: `body-${index + 1}`,
      bbox: {
        min: [index * 20, index * 20, index * 20] as [number, number, number],
        max: [index * 20 + 10, index * 20 + 10, index * 20 + 10] as [number, number, number],
      },
    })),
  ];
  return { job, parts, bodies };
}

describe("process-only highlight candidates", () => {
  it("keeps only prior installed part occurrences present in SolidCraft eval", () => {
    const { job, bodies } = fixture();
    expect(highlightCandidates(job, "T01", [
      ...bodies.slice(0, 2),
    ])).toEqual([
      { part_code: "P1", bom_name: "零件1", occurrences: ["body-1"] },
      { part_code: "P2", bom_name: "零件2", occurrences: ["body-2"] },
    ]);
  });

  it("includes an installed synthesized-anchor part without a STEP occurrence", () => {
    const screw = {
      part_code: "SCREW",
      bom_name: "调谐螺杆 SGR8.926",
      occurrences: [],
      synthesized_anchors_mm: [[4, 5, 6]],
    };
    const job = {
      product_graph: { parts: [screw] },
      operations: new Map([
        ["A03", operation("A03", [screw], [])],
        ["T01", operation("T01", [], [])],
      ]),
    } as unknown as StoredJobState;

    const bodies = [
      {
        name: "Housing",
        bbox: {
          min: [0, 0, 0] as [number, number, number],
          max: [10, 10, 10] as [number, number, number],
        },
      },
    ];
    expect(highlightCandidates(job, "T01", bodies)).toEqual([{
      part_code: "SCREW",
      bom_name: "调谐螺杆 SGR8.926",
      occurrences: [],
      anchors_mm: [[4, 5, 6]],
    }]);
    expect(listHighlightCandidates(job, "T01", bodies)).toEqual([{
      part_code: "SCREW",
      bom_name: "调谐螺杆 SGR8.926",
      kind: "anchor",
      count: 1,
      envelope: false,
    }]);
  });

  it("excludes envelope parts while keeping a small operation part", () => {
    const { job } = fixture();
    const operation = job.operations.get("T01")!;
    operation.slice.historical_occurrences = ["housing", "screw"];
    job.operations.get("OP-1")!.slice.active_parts = [
      { part_code: "HOUSING", bom_name: "外壳", occurrences: ["housing"], synthesized_anchors_mm: [] },
      { part_code: "SCREW", bom_name: "调谐螺杆", occurrences: ["screw"], synthesized_anchors_mm: [] },
    ] as unknown as typeof operation.slice.active_parts;
    job.product_graph = {
      parts: [
        { part_code: "HOUSING", bom_name: "外壳", occurrences: ["housing"] },
        { part_code: "SCREW", bom_name: "调谐螺杆", occurrences: ["screw"] },
      ],
    };
    const bodies = [
      { name: "housing", bbox: { min: [0, 0, 0] as [number, number, number], max: [100, 100, 100] as [number, number, number] } },
      { name: "screw", bbox: { min: [10, 10, 10] as [number, number, number], max: [15, 15, 15] as [number, number, number] } },
    ];

    expect(highlightCandidates(job, "T01", bodies)).toEqual([
      { part_code: "SCREW", bom_name: "调谐螺杆", occurrences: ["screw"] },
    ]);
    expect(listHighlightCandidates(job, "T01", bodies)).toEqual([
      { part_code: "SCREW", bom_name: "调谐螺杆", kind: "body", count: 1, envelope: false },
      { part_code: "HOUSING", bom_name: "外壳", kind: "body", count: 1, envelope: true },
    ]);
    expect(resolveHighlightParts(job, "T01", ["HOUSING"], bodies)).toMatchObject({
      ok: false,
      code: "INVALID_HIGHLIGHT_PARTS",
      message: "不能高亮覆盖整机范围的外壳或盖板，请选择工序实际操作的具体零件",
    });
    expect(resolveHighlightParts(job, "T01", ["SCREW"], bodies)).toMatchObject({ ok: true });
  });

  it("bounds candidate rows to eighty", () => {
    const { job } = fixture();
    const parts = Array.from({ length: 100 }, (_, index) => ({
      part_code: `C${index + 1}`,
      bom_name: `零件${index + 1}`,
      occurrences: [`candidate-${index + 1}`],
    }));
    const prior = job.operations.get("OP-1")!;
    prior.slice.active_parts = parts as unknown as typeof prior.slice.active_parts;
    job.product_graph = { parts };
    const bodies = parts.map((part, index) => ({
      name: part.occurrences[0]!,
      bbox: {
        min: [index * 2, index * 2, index * 2] as [number, number, number],
        max: [index * 2 + 1, index * 2 + 1, index * 2 + 1] as [number, number, number],
      },
    }));
    job.operations.get("T01")!.slice.historical_occurrences = bodies.map((body) => body.name);

    expect(listHighlightCandidates(job, "T01", bodies)).toHaveLength(80);
  });

  it("rejects active stations, duplicate or excessive codes, and unknown eval bodies", () => {
    const { job, bodies } = fixture();
    expect(resolveHighlightParts(job, "OP-1", ["P1"], bodies).ok).toBe(false);
    expect(resolveHighlightParts(job, "T01", ["P1", "P1"], bodies).ok).toBe(false);
    expect(resolveHighlightParts(job, "T01", Array.from({ length: 21 }, (_, i) => `P${i + 1}`), bodies).ok).toBe(false);
    expect(resolveHighlightParts(job, "T01", ["P9"], bodies).ok).toBe(false);
    expect(resolveHighlightParts(job, "T01", ["UNKNOWN"], bodies).ok).toBe(false);
  });

  it("accepts twenty installed codes", () => {
    const { job, parts, bodies } = fixture();
    const priorOperation = job.operations.get("OP-1")!;
    priorOperation.slice.active_parts = parts as unknown as typeof priorOperation.slice.active_parts;
    job.operations.get("T01")!.slice.historical_occurrences = bodies.map((body) => body.name);
    const result = resolveHighlightParts(job, "T01", parts.map((part) => part.part_code), bodies);

    expect(result.ok).toBe(true);
    if (result.ok) expect(result.parts).toHaveLength(20);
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
