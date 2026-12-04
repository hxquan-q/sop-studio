import { describe, expect, it } from "vitest";
import type { FieldRef } from "../../model/FieldRef";
import type { PageWrite } from "../../model/PageWrite";
import { cellFor, draftCells, draftSummary, turnRound } from "./drafts";

let rowid = 0;
const write = (turnId: string, target: FieldRef, before: string, after: string): PageWrite => ({
  id: `w${++rowid}`,
  projectId: "p",
  pageId: "A05",
  turnId,
  actor: { kind: "agent", model: { providerId: "x", model: "m" } },
  target,
  before,
  after,
  rationale: `改为 ${after}`,
  sources: [{ kind: "bom", reference: "BOM 第 3 行" }],
  baseVersion: 1,
  at: "2026-12-04T08:00:00Z",
  state: { kind: "draft" },
});

const qty: FieldRef = { kind: "material", partNo: "100", attr: "qtyPage" };
const step: FieldRef = { kind: "text", section: "steps", index: 2 };

describe("Agent 草稿", () => {
  it("轮次取 turnId 末尾的序号", () => {
    expect(turnRound("c-7f3a-t7")).toBe(7);
    expect(turnRound("conv-t2-t12")).toBe(12);
  });

  it("同一格多次写入取最早原值和最后新值", () => {
    const cells = draftCells([
      write("c-t6", qty, "28", "6"),
      write("c-t6", step, "", "拧紧"),
      write("c-t7", qty, "6", "4"),
    ]);
    expect(cells).toHaveLength(2);
    expect(cells[0]).toMatchObject({ target: qty, before: "28", after: "4", rationale: "改为 4", round: 7 });
    expect(cells[1]).toMatchObject({ before: "", after: "拧紧", round: 6 });
    expect(draftSummary(cells)).toBe("第 6、7 轮 Agent 写入 2 格");
  });

  it("“标准”标题命中第 0 条的草稿，其他节标题不算改动", () => {
    const cells = draftCells([
      write("c-t3", { kind: "text", section: "standard", index: 0 }, "", "GB/T 1"),
      write("c-t3", step, "旧", "新"),
    ]);
    expect(cellFor(cells, { kind: "text", section: "standard" })?.after).toBe("GB/T 1");
    expect(cellFor(cells, { kind: "text", section: "steps" })).toBeUndefined();
    expect(cellFor(cells, step)?.after).toBe("新");
    expect(draftSummary(cells)).toBe("第 3 轮 Agent 写入 2 格");
  });
});
