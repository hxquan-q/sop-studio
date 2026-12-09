import { cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import { TooltipProvider } from "@/components/ui/tooltip";
import type { FolderState } from "@/model/FolderState";
import type { Project } from "@/model/Project";
import type { ReviewState } from "@/model/ReviewState";
import type { FolderView } from "@/shell/useFolder";
import { ProjectPage } from "./ProjectPage";
import { ReviewPage } from "./ReviewPage";
import { SourceWorkbench } from "./SourceWorkbench";

afterEach(cleanup);
const date = "2025-01-01T00:00:00Z";

it("从资料类别定位冲突文件，支持路径与待核对筛选，不把输出目录当原件", () => {
  const state: FolderState = {
    projectId: "p", folder: "/p", outputDir: "输出", truncated: false, missing: false,
    import: { kind: "waiting", missing: [], duplicated: ["bom"], ambiguous: [] },
    files: ([
      { path: "几何.step", recognized: ["step"] }, { path: "路线.xlsx", recognized: ["route"] },
      { path: "甲/bom.xlsx", recognized: ["bom"] }, { path: "乙/bom.xlsx", recognized: ["bom"] },
      { path: "输出/副本.xlsx", recognized: ["bom"] },
    ] satisfies Pick<FolderState["files"][number], "path" | "recognized">[]).map((file) => ({ ...file, size: 4, modified: date })),
  };
  const folder: FolderView = { state, busy: false, scanning: false, error: "", actionError: "",
    assign: vi.fn(), reload: vi.fn(), importNow: vi.fn(), omitReference: vi.fn(),
    intake: { files: [], pending: false, error: "", placed: 0, add: vi.fn(), remove: vi.fn(), submit: vi.fn() },
  };
  render(<TooltipProvider><SourceWorkbench folder={folder} archived={false} disabled={false} onRelocate={vi.fn()} /></TooltipProvider>);
  fireEvent.click(screen.getByRole("button", { name: "查看原件：生产 BOM" }));
  const table = screen.getByRole("table", { name: "项目文件" });
  expect(screen.getByRole("textbox", { name: "按文件名或路径查找" })).toHaveFocus();
  expect(within(table).getAllByText("用途重复")).toHaveLength(2);
  expect(within(table).queryByText("路线.xlsx")).toBeNull();
  expect(within(table).queryByText("输出/副本.xlsx")).toBeNull();
  fireEvent.change(screen.getByRole("textbox", { name: "按文件名或路径查找" }), { target: { value: "乙/" } });
  expect(within(table).getByRole("button", { name: "指定 乙/bom.xlsx 的用途" })).toBeEnabled();
  expect(within(table).queryByText("甲/bom.xlsx")).toBeNull();
  fireEvent.click(screen.getByRole("button", { name: "清除类别筛选：生产 BOM" }));
  fireEvent.change(screen.getByRole("textbox", { name: "按文件名或路径查找" }), { target: { value: "" } });
  expect(within(table).getByText("路线.xlsx")).toBeInTheDocument();
  fireEvent.click(screen.getByRole("button", { name: "只看待核对" }));
  expect(within(table).queryByText("路线.xlsx")).toBeNull();
  expect(within(table).getByText("甲/bom.xlsx")).toBeInTheDocument();
});

it("按原始工序号查找，保留关键/不投料标识，并可清除无结果筛选", () => {
  const project: Project = { id: "p", name: "样例", model: "", revision: "", views: [], datums: [], substitutions: [], book: [],
    route: [
      { id: "r1", name: "装配", code: "A01", kind: "assembly", keyStation: false, noNewMaterial: false, state: { kind: "draft" } },
      { id: "r2", name: "复检", code: "Q02", kind: "inspection", keyStation: true, noNewMaterial: true, state: { kind: "readyForReview" } },
    ] };
  render(<ProjectPage project={project} pages={[]} />);
  const table = screen.getByRole("table", { name: "工艺路线" });
  const search = screen.getByRole("textbox", { name: "查找工序号或名称" });
  fireEvent.change(search, { target: { value: "q02" } });
  expect(within(table).queryByText("装配")).toBeNull();
  expect(within(table).getByText("关键工位")).toBeVisible();
  expect(within(table).getByText("不投料")).toBeVisible();
  fireEvent.change(search, { target: { value: "找不到" } });
  fireEvent.click(screen.getByRole("button", { name: "清除筛选" }));
  expect(within(table).getByRole("link", { name: "打开工序 A01 装配" })).toBeVisible();
});

const review: ReviewState = {
  history: { subject: "样例", revisions: [1, 2].map((number) => ({
    number, createdAt: date, origin: { kind: "generated" }, file: { path: `rev/${number}.xlsx`, size: 40, sha256: String(number).repeat(64) },
  })), audits: [{ revision: 2, verdict: "blocked", findings: [
    { id: "warning", message: "缺少来源依据", severity: "blocking", target: { kind: "document", field: "number" }, sources: [] },
  ] }], confirmations: [], signatures: [], diffs: [] },
  gates: [{ revision: 1, gate: "ready", unchecked: [] }, { revision: 2, gate: "blocked", unchecked: [] }],
};

it("历史修订只下载所选 XLSX，不沿用新修订的复审结论或签署入口", async () => {
  const onSign = vi.fn();
  render(<ReviewPage review={review} pages={[]} revision={1} onSign={onSign} fileUrl={(item) => `/workbook/${item.number}`} />);
  const artifact = screen.getByRole("region", { name: "当前修订 R1" });
  expect(within(artifact).getByRole("link", { name: "下载 XLSX" })).toHaveAttribute("href", "/workbook/1");
  expect(within(artifact).getByText("1".repeat(64))).toBeVisible();
  expect(screen.queryByRole("button", { name: /签署 ·/ })).toBeNull();
  expect(screen.queryByText("缺少来源依据")).toBeNull();
  fireEvent.keyDown(within(artifact).getByRole("button", { name: "修订历史" }), { key: "Enter" });
  const other = await screen.findByRole("menuitem", { name: "查看修订 R2" });
  expect(other).toHaveAttribute("href", "#/review/2");
});

it("签署门禁暂缺也展示本次独立复审，不允许签署", () => {
  render(<ReviewPage review={{ ...review, gates: [] }} pages={[]} onSign={vi.fn()} />);
  expect(screen.getByText("缺少来源依据")).toBeVisible();
  expect(screen.getByRole("button", { name: /签署 ·/ })).toBeDisabled();
});

it("没有定位页的 Agent 草稿仍不能署名", () => {
  const state: ReviewState = {
    ...review,
    history: { ...review.history, audits: [{ revision: 2, verdict: "draft", findings: [
      { id: "agent-draft:unmapped", message: "草稿尚未定位", severity: "review", target: { kind: "document", field: "number" }, sources: [] },
    ] }] },
    gates: [{ revision: 2, gate: "ready", unchecked: [] }],
  };
  render(<ReviewPage review={state} pages={[]} onSign={vi.fn()} />);
  expect(screen.getByRole("button", { name: /签署 ·/ })).toBeDisabled();
  expect(screen.getByText("有草稿，确认后才能署名")).toBeVisible();
});


it("只按所选修订展示快照；历史修订不会显示其他版本的就绪状态或可写动作", () => {
  const actions = <button type="button">回传 XLSX</button>;
  const evidence: ReviewState["workbookFreshness"] = [{ revision: 2, state: "stale" }, { revision: 1, state: "current" }];
  const ready: ReviewState = {
    ...review,
    history: { ...review.history, audits: [{ revision: 2, verdict: "pass", findings: [] }] },
    workbookFreshness: evidence,
    gates: [{ revision: 2, gate: "ready", unchecked: [] }],
  };
  const { rerender } = render(<ReviewPage review={ready} pages={[]} actions={actions} onSign={vi.fn()} />);
  const newest = screen.getByRole("region", { name: "当前修订 R2" });
  expect(within(newest).getByText("工序输入已更新")).toBeVisible();
  expect(within(newest).getByText("可签署")).toBeVisible();
  expect(within(newest).queryByText("快照匹配当前工序")).not.toBeInTheDocument();

  rerender(<ReviewPage review={ready} pages={[]} revision={1} actions={actions} onSign={vi.fn()} />);
  const historical = screen.getByRole("region", { name: "当前修订 R1" });
  expect(within(historical).getByText("快照匹配当前工序")).toBeVisible();
  expect(within(historical).getByText("历史修订 · 只读")).toBeVisible();
  expect(within(historical).queryByText("可签署")).not.toBeInTheDocument();
  expect(screen.queryByRole("button", { name: "回传 XLSX" })).not.toBeInTheDocument();
  expect(screen.queryByRole("button", { name: /签署 ·/ })).not.toBeInTheDocument();

  rerender(<ReviewPage review={{ ...review, workbookFreshness: [{ revision: 1, state: "current" }], gates: [] }} pages={[]} />);
  const missingEvidence = screen.getByRole("region", { name: "当前修订 R2" });
  expect(within(missingEvidence).getByText("无法核验快照")).toBeVisible();
  expect(within(missingEvidence).getByText("状态未知")).toBeVisible();
  expect(within(missingEvidence).queryByText("可签署")).not.toBeInTheDocument();
});

it("缺少对应差异记录不同于已核验无差异，签名账本按归档摘要显示", () => {
  const mismatched = {
    ...review,
    history: { ...review.history,
      revisions: [review.history.revisions[0]!, { ...review.history.revisions[1]!, parent: 1 }],
      diffs: [{ from: 99, to: 2, changes: [] }],
      signatures: [{ revision: 2, role: "drafter" as const, name: "工艺员", signedAt: date, sha256: "different" }],
    },
  };
  const { rerender } = render(<ReviewPage review={mismatched} pages={[]} />);
  expect(within(screen.getByRole("region", { name: "文件差异" })).getByText("无对比记录")).toBeVisible();
  const ledger = screen.getByRole("region", { name: "人工签审" });
  expect(within(ledger).getByText("摘要不符")).toBeVisible();
  expect(within(ledger).getByText("已核验 0 / 4 个角色")).toBeVisible();

  rerender(<ReviewPage review={{ ...mismatched, history: { ...mismatched.history, diffs: [{ from: 1, to: 2, changes: [] }] } }} pages={[]} />);
  expect(within(screen.getByRole("region", { name: "文件差异" })).getByText("与上一修订无差异")).toBeVisible();
});

it("用途冲突从状态直接进入待处理文件，扫描不全时不伪造可重试归档", () => {
  const assign = vi.fn();
  const reload = vi.fn();
  const importNow = vi.fn();
  const state: FolderState = {
    projectId: "p", folder: "/p", outputDir: "输出", truncated: false, missing: false,
    import: { kind: "waiting", missing: [], duplicated: ["bom"], ambiguous: ["待指认.xlsx"] },
    files: ([
      { path: "只看正确的.step", recognized: ["step"] },
      { path: "BOM-A.xlsx", recognized: ["bom"] },
      { path: "BOM-B.xlsx", recognized: ["bom"] },
      { path: "待指认.xlsx", recognized: ["bom", "route"] },
      { path: "输出/归档.xlsx", recognized: ["bom"] },
    ] satisfies Pick<FolderState["files"][number], "path" | "recognized">[]).map((item) => ({ ...item, size: 4, modified: date })),
  };
  const folder: FolderView = { state, busy: false, scanning: false, error: "", actionError: "",
    assign, reload, importNow, omitReference: vi.fn(async () => {}),
    intake: { files: [], pending: false, error: "", placed: 0, add: vi.fn(), remove: vi.fn(), submit: vi.fn() },
  };
  const workbench = (view: FolderView) => (
    <TooltipProvider><SourceWorkbench folder={view} archived={false} disabled={false} onRelocate={vi.fn()} /></TooltipProvider>
  );
  const { rerender } = render(workbench(folder));
  const review = screen.getByRole("button", { name: "核对待处理文件" });
  fireEvent.click(review);
  expect(screen.getByRole("textbox", { name: "按文件名或路径查找" })).toHaveFocus();
  expect(screen.getByRole("button", { name: "只看待核对" })).toHaveAttribute("aria-pressed", "true");
  const files = within(screen.getByRole("table", { name: "项目文件" }));
  expect(files.getByText("待指认.xlsx")).toBeVisible();
  expect(files.getByText("BOM-B.xlsx")).toBeVisible();
  expect(files.queryByText("只看正确的.step")).not.toBeInTheDocument();
  expect(files.queryByText("输出/归档.xlsx")).not.toBeInTheDocument();
  expect(assign).not.toHaveBeenCalled();
  expect(reload).not.toHaveBeenCalled();
  expect(importNow).not.toHaveBeenCalled();

  rerender(workbench({ ...folder, state: { ...state, truncated: true, import: { kind: "failed", reason: "旧失败" } } }));
  expect(screen.getByText("项目文件未列全，暂停导入")).toBeVisible();
  expect(screen.queryByRole("button", { name: "重新导入" })).not.toBeInTheDocument();
  expect(screen.queryByText("旧失败")).not.toBeInTheDocument();
  fireEvent.click(screen.getByRole("button", { name: "重新扫描项目文件" }));
  expect(reload).toHaveBeenCalledOnce();
  expect(importNow).not.toHaveBeenCalled();
});
