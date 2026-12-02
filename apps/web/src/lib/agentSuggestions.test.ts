import { describe, expect, it } from "vitest";
import type { StoredOperationState } from "./api";
import { deriveStageSuggestions } from "./agentSuggestions";

function operation(opCode: string, isCritical: boolean, signed = false): StoredOperationState {
  return {
    slice: {
      op_code: opCode,
      sheet_name: opCode,
      is_critical_star: isCritical,
      channel: "cad_3d",
      jig_codes: [],
      active_parts: [],
      historical_occurrences: [],
      authorized_constraints: [],
      allowed_warnings: [],
      ambiguity_flag: false,
      quality_flags: [],
      slice_sha256: "test",
    },
    candidate: {
      instructions_text: "",
      callouts: [],
      active_bboxes_px: [],
      has_section_cut: false,
      vlm_clarity_passed: true,
    },
    scorecard: {
      allPassed: true,
      gates: {
        G1: { passed: true, reasons: [] },
        G2: { passed: true, reasons: [] },
        G3: { passed: true, reasons: [] },
        G4: { passed: true, reasons: [] },
      },
    },
    author: "agent",
    signoff: signed ? { process_engineer: "PE", quality_engineer: "QE", signed_at: "now" } : undefined,
    chat: [],
  };
}

describe("deriveStageSuggestions", () => {
  it("returns import and confirmation actions", () => {
    expect(deriveStageSuggestions({
      stage: "import",
      defaultJobId: "",
      operations: [],
      selectedOpCode: null,
    })).toEqual([{ text: "开始导入", action: "submit" }]);

    expect(deriveStageSuggestions({
      stage: "human_confirm",
      defaultJobId: "ZX-1149-V1.01",
      operations: [],
      selectedOpCode: null,
    })).toEqual([
      { text: "全部采纳", action: "submit" },
      { text: "确认 ZX-1149-V1.01", action: "submit" },
    ]);
  });

  it("prioritizes the next unsigned critical operation and suggests revision for the selection", () => {
    expect(deriveStageSuggestions({
      stage: "human_review",
      defaultJobId: "",
      operations: [
        operation("A10", false),
        operation("A20", true),
        operation("A30", true, true),
      ],
      selectedOpCode: "A10",
    })).toEqual([
      { text: "签署 A20", action: "submit" },
      { text: "修订 A10", action: "fill" },
    ]);
  });

  it("does not suggest signing a failed operation but keeps its revision action", () => {
    expect(deriveStageSuggestions({
      stage: "human_review",
      defaultJobId: "",
      operations: [
        { ...operation("A10", true), generation: { state: "failed" } },
        { ...operation("A20", false), generation: { state: "done" } },
      ],
      selectedOpCode: "A10",
    })).toEqual([
      { text: "签署 A20", action: "submit" },
      { text: "修订 A10", action: "fill" },
    ]);
  });

  it("falls back to the next unsigned non-critical operation and offers release actions", () => {
    expect(deriveStageSuggestions({
      stage: "human_review",
      defaultJobId: "",
      operations: [operation("A10", true, true), operation("A20", false)],
      selectedOpCode: null,
    })).toEqual([{ text: "签署 A20", action: "submit" }]);

    expect(deriveStageSuggestions({
      stage: "release",
      defaultJobId: "",
      operations: [],
      selectedOpCode: null,
    })).toEqual([
      { text: "放行", action: "submit" },
      { text: "下载 XLSX", action: "submit" },
    ]);
  });
});
