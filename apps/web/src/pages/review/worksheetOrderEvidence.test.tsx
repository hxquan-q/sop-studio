import { cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import { TooltipProvider } from "@/components/ui/tooltip";
import type { Confirmation } from "@/model/Confirmation";
import type { FileChange } from "@/model/FileChange";
import type { ReviewState } from "@/model/ReviewState";
import { ReviewPage } from "../ReviewPage";
import { worksheetOrderEvidence } from "./worksheetOrderEvidence";

const at = "2026-01-01T00:00:00Z";
const sha = "a".repeat(64);
const evidence: FileChange = { kind: "fileOnly", description: "调整工作表装订顺序：保留表第 2 位由「长目录ABCDEFGHIJKLMNOP」变为「装配BOM记录」" };
const unknownEvidence: FileChange = { kind: "fileOnly", description: "调整工作表装订顺序（旧版未附具体页签）" };
const source = (changes: FileChange[] = [evidence], options: { known?: boolean; record?: Confirmation } = {}): ReviewState => ({
  history: {
    subject: "合成项目",
    revisions: [
      { number: 2, origin: { kind: "generated" }, file: { path: "before.xlsx", sha256: "b".repeat(64), size: 120 }, createdAt: at },
      { number: 3, parent: 2, origin: { kind: "excelReturn", fileName: "合成回传.xlsx" },
        file: { path: "returned.xlsx", sha256: sha, size: 130 }, createdAt: at },
    ],
    diffs: [{ from: 2, to: 3, changes }],
    audits: [{ revision: 3, verdict: "pass", findings: [] }],
    confirmations: options.record ? [options.record] : [],
    signatures: [],
  },
  gates: options.known === false ? [] : [{ revision: 3, gate: options.record?.sha256 === sha ? "ready" : "needsConfirmation", unchecked: changes }],
});

afterEach(cleanup);

it("decodes only unique workbook-level #106 wording, not sheet-specific or ambiguous evidence", () => {
  expect(worksheetOrderEvidence(evidence)).toEqual({
    kind: "firstDifference", position: "2", before: "长目录ABCDEFGHIJKLMNOP", after: "装配BOM记录",
  });
  expect(worksheetOrderEvidence(unknownEvidence)).toEqual({ kind: "unstructured" });
  expect(worksheetOrderEvidence({ kind: "fileOnly", description: "调整工作表装订顺序：保留表第 2 位由「页」变为「假」变为「后」" }))
    .toEqual({ kind: "unstructured" });
  expect(worksheetOrderEvidence({ ...evidence, pageId: "page" })).toBeUndefined();
  expect(worksheetOrderEvidence({ kind: "fileOnly", description: "新增工作表 人工目录" })).toBeUndefined();
});

it("separates the first file-only evidence and human state from an audit with no findings", () => {
  const confirm = vi.fn();
  render(<TooltipProvider><ReviewPage review={source()} pages={[]} onConfirm={confirm} /></TooltipProvider>);
  const changes = within(screen.getByRole("region", { name: "文件差异" }));
  expect(changes.getByText("待人工核对")).toBeVisible();
  expect(changes.getByText("工作簿级")).toBeVisible();
  const comparison = within(changes.getByRole("group", { name: "工作表顺序对照" }));
  expect(comparison.getByText("上一修订 · 共同表第 2 位")).toBeVisible();
  expect(comparison.getByText("长目录ABCDEFGHIJKLMNOP")).toBeVisible();
  expect(comparison.getByText("本次回传 · 共同表第 2 位")).toBeVisible();
  expect(comparison.getByText("装配BOM记录")).toBeVisible();
  expect(changes.getByText(/只显示共同工作表的第一处/)).toBeVisible();
  fireEvent.click(changes.getByText("查看审计原文"));
  expect(changes.getByText(evidence.description)).toBeVisible();
  const audit = within(screen.getByRole("region", { name: "独立复审" }));
  expect(audit.getByText("无发现")).toBeVisible();
  expect(audit.getByText(/不代表文件级次序变动已被人工确认/)).toBeVisible();
  expect(confirm).not.toHaveBeenCalled();
});

it("preserves old wording and reports unknown instead of attributing a different SHA's confirmation", () => {
  const old = { revision: 3, sha256: "c".repeat(64), name: "旧确认人", confirmedAt: at };
  const { rerender } = render(<TooltipProvider><ReviewPage review={source([unknownEvidence], { known: false, record: old })}
    pages={[]} /></TooltipProvider>);
  const details = () => within(screen.getByRole("region", { name: "文件差异" }));
  expect(details().getByText("暂无核对状态")).toBeVisible();
  expect(details().getByText("暂无可分列的前后顺序记录。")).toBeVisible();
  expect(details().getByText(unknownEvidence.description)).toBeVisible();
  expect(details().queryByRole("group", { name: "工作表顺序对照" })).not.toBeInTheDocument();
  rerender(<TooltipProvider><ReviewPage review={source([evidence], { record: { ...old, sha256: sha } })} pages={[]} /></TooltipProvider>);
  expect(details().getByText("此修订已有人工确认")).toBeVisible();
  expect(details().queryByText("待人工核对")).not.toBeInTheDocument();
});

it("keeps workbook and sheet evidence legible without sending a confirmation from the summary jump", () => {
  const mixed: FileChange[] = [
    { kind: "fileOnly", description: "新增工作表 人工装订目录" }, evidence,
    { kind: "fileOnly", pageId: "fixture", description: "图片 装配白模幅面.png 已更换" },
    { kind: "field", pageId: "fixture", field: { kind: "document", field: "number" }, before: "BOM A", after: "BOM B", covered: false },
  ];
  const confirm = vi.fn();
  render(<TooltipProvider><ReviewPage review={source(mixed)} pages={[]} onConfirm={confirm} /></TooltipProvider>);
  const global = within(screen.getByRole("list", { name: "工作簿级证据" }));
  const located = within(screen.getByRole("list", { name: "工作表与字段证据" }));
  expect(global.getByText("新增工作表 人工装订目录")).toBeVisible();
  expect(global.getByRole("group", { name: "工作表顺序对照" })).toBeVisible();
  expect(global.queryByText("图片 装配白模幅面.png 已更换")).not.toBeInTheDocument();
  expect(located.getByText("图片 装配白模幅面.png 已更换")).toBeVisible();
  expect(located.getByText("BOM A")).toBeVisible();
  expect(located.getByText("BOM B")).toBeVisible();
  const differences = screen.getByRole("group", { name: "当前修订的文件证据" });
  const audit = screen.getByRole("region", { name: "独立复审" });
  expect(differences.compareDocumentPosition(audit) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
  fireEvent.click(screen.getByRole("button", { name: "查看证据 · 4 项" }));
  expect(differences).toHaveFocus();
  expect(confirm).not.toHaveBeenCalled();
  expect(screen.getByRole("button", { name: "确认改动" })).toBeEnabled();
});

it("keeps actual blocking findings before files, without enabling a confirmation", () => {
  const review = source();
  review.history.audits = [{ revision: 3, verdict: "blocked", findings: [] }];
  review.gates = [{ revision: 3, gate: "blocked", unchecked: [evidence] }];
  const confirm = vi.fn();
  render(<TooltipProvider><ReviewPage review={review} pages={[]} onConfirm={confirm} /></TooltipProvider>);
  const differences = screen.getByRole("group", { name: "当前修订的文件证据" });
  const audit = screen.getByRole("region", { name: "独立复审" });
  expect(audit.compareDocumentPosition(differences) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
  const roles = within(screen.getByRole("region", { name: "人工签审" }));
  expect(roles.getByRole("button", { name: /签署/ })).toBeDisabled();
  expect(roles.queryByRole("button", { name: "确认改动" })).not.toBeInTheDocument();
});
