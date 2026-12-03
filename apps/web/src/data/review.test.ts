import { describe, expect, it } from "vitest";
import type { FileChange } from "../model/FileChange";
import type { ReviewHistory } from "../model/ReviewHistory";
import type { Verdict } from "../model/Verdict";
import { reviewState } from "./review";

function history(verdict: Verdict | null, changes: FileChange[] = [], confirmedSha?: string): ReviewHistory {
  return {
    subject: "s",
    revisions: [
      { number: 1, origin: { kind: "generated" }, file: { path: "r/1.xlsx", sha256: "aa", size: 1 }, createdAt: "t" },
      { number: 2, origin: { kind: "regenerated" }, file: { path: "r/2.xlsx", sha256: "bb", size: 1 }, createdAt: "t", parent: 1 },
    ],
    diffs: [{ from: 1, to: 2, changes }],
    audits: verdict ? [{ revision: 2, verdict, findings: [] }] : [],
    confirmations: confirmedSha ? [{ revision: 2, sha256: confirmedSha, name: "确认人", confirmedAt: "t" }] : [],
    signatures: [],
  };
}

const gate = (value: ReviewHistory) => reviewState(value).gates[1]?.gate;
const covered: FileChange = { kind: "field", pageId: "p", field: { kind: "parameter", name: "扭矩" }, before: "1", after: "2", covered: true };
const fileOnly: FileChange = { kind: "fileOnly", description: "样式" };

describe("签署条件", () => {
  it("按审计结论分出未审计、草稿与阻断", () => {
    expect(gate(history(null))).toBe("unaudited");
    expect(gate(history("draft"))).toBe("draft");
    expect(gate(history("blocked", [fileOnly], "bb"))).toBe("blocked");
    expect(gate(history("pass", [covered]))).toBe("ready");
  });

  it("审计未覆盖的改动须按当前文件摘要确认", () => {
    const state = reviewState(history("pass", [covered, fileOnly]));
    expect(state.gates[1]).toMatchObject({ gate: "needsConfirmation", unchecked: [fileOnly] });
    expect(gate(history("pass", [fileOnly], "aa"))).toBe("needsConfirmation");
    expect(gate(history("pass", [fileOnly], "bb"))).toBe("ready");
    expect(gate(history("needsReview", [], "bb"))).toBe("ready");
  });
});