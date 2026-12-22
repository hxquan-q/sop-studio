import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import type { Page } from "../model/Page";
import type { ReviewState } from "../model/ReviewState";
import type { Revision } from "../model/Revision";
import { ReviewPage } from "./ReviewPage";

const archive = (number: number, parent?: number): Revision => ({
  number, parent, origin: { kind: "generated" }, createdAt: "2026-01-01T00:00:00Z",
  file: { path: `synthetic-r${number}.xlsx`, sha256: String(number).repeat(64), size: 25 },
});
const review: ReviewState = {
  history: {
    subject: "DOC-TEST", revisions: [archive(1), archive(2, 1)], diffs: [], confirmations: [], signatures: [],
    audits: [
      { revision: 1, verdict: "pass", findings: [] },
      { revision: 2, verdict: "draft", findings: [{ id: "agent-draft:p1", severity: "blocking", pageId: "p1",
        target: { kind: "text", section: "steps", index: 0 }, message: "当前待确认草稿", sources: [] }] },
    ],
  },
  gates: [{ revision: 1, gate: "ready", unchecked: [] }, { revision: 2, gate: "draft", unchecked: [] }],
};
const props = {
  review, pages: [], onSign: vi.fn(),
  fileUrl: (revision: Revision) => `/api/projects/demo/revisions/${revision.number}/file`,
  actions: <button type="button">回传 XLSX</button>,
  updateActions: <button type="button">确认全部草稿</button>,
};
afterEach(cleanup);

it("历史修订只读，不把当前项目的草稿动作露在 R1 中，下载仍精确属于 R1", () => {
  render(<ReviewPage {...props} revision={1} />);
  const workbook = screen.getByRole("region", { name: "当前修订 R1" });
  expect(within(workbook).getByText("历史修订 · 只读")).toBeInTheDocument();
  expect(screen.queryByRole("button", { name: "确认全部草稿" })).not.toBeInTheDocument();
  expect(screen.queryByRole("button", { name: "回传 XLSX" })).not.toBeInTheDocument();
  expect(screen.queryByRole("button", { name: /^签署/ })).not.toBeInTheDocument();
  expect(within(workbook).getByRole("link", { name: "下载 XLSX" })).toHaveAttribute("href", "/api/projects/demo/revisions/1/file");
  expect(within(workbook).getByRole("link", { name: "查看最新修订 R2" })).toHaveAttribute("href", "#/review/2");
});

it("失效的显式修订不冒充最新版本，不露写入动作，能主动打开当前修订", () => {
  render(<ReviewPage {...props} revision={999} />);
  expect(screen.getByText("找不到修订 R999")).toBeInTheDocument();
  expect(screen.queryByRole("region", { name: /^当前修订/ })).not.toBeInTheDocument();
  expect(screen.queryByRole("button", { name: "确认全部草稿" })).not.toBeInTheDocument();
  expect(screen.getByRole("link", { name: "查看最新修订" })).toHaveAttribute("href", "#/review/2");
});

it("默认签审保留当前草稿操作、回传和真实签审门禁", () => {
  render(<ReviewPage {...props} />);
  expect(screen.getByRole("region", { name: "当前修订 R2" })).toBeInTheDocument();
  expect(screen.getByRole("button", { name: "确认全部草稿" })).toBeInTheDocument();
  expect(screen.getByRole("button", { name: "回传 XLSX" })).toBeInTheDocument();
  expect(screen.getByRole("button", { name: /^签署/ })).toBeDisabled();
});

const worksheet = (id: string, sheetName: string, index: number): Page => ({
  id, sheetName, operationId: "op-a", layoutId: "layout",
  header: { product: "合成项目", operationCode: "A05", operationName: "装配", hsf: false, esd: false, keyStation: false },
  materials: [], steps: [], mutualCheck: [], selfCheck: [], notes: [], technicalRequirements: [],
  parameters: [], tools: [], panels: [], callouts: [], overrides: [], history: [],
  document: { number: "", templateNo: "", page: index, pages: 2 }, signoff: {},
});
const worksheets = [worksheet("page-main", "合成首表", 1), worksheet("page-next", "合成续页", 2)];

const withPageEvidence: ReviewState = {
  history: {
    ...review.history,
    revisions: [...review.history.revisions, archive(3, 2)],
    diffs: [{ from: 1, to: 2, changes: [
      { kind: "fileOnly", pageId: "page-next", description: "合成续页历史记录" },
      { kind: "fileOnly", pageId: "old-sheet", description: "已移除历史页记录" },
    ] }],
    audits: [{ revision: 3, verdict: "draft", findings: ["page-next", "old-sheet"].map((pageId) => ({
      id: `agent-draft:${pageId}`, severity: "blocking", pageId, target: { kind: "text", section: "steps", index: 0 },
      message: "待确认草稿", sources: [],
    })) }],
  },
  gates: [...review.gates, { revision: 3, gate: "draft", unchecked: [] }],
};

it("签审待确认项跳到准确的续页，不会把同工序首表的草稿当成目标", () => {
  render(<ReviewPage {...props} review={withPageEvidence} pages={worksheets} revision={3} />);
  expect(screen.getByRole("link", { name: "看差异 · 合成续页" })).toHaveAttribute("href", "#/operation/op-a/page-next");
  expect(screen.getByRole("button", { name: /^签署/ })).toBeDisabled();
});

it("待确认项的工序页已不存在时保留提示，不提供指错页的链接", () => {
  render(<ReviewPage {...props} review={withPageEvidence} pages={worksheets} revision={3} />);
  expect(screen.getByText("工序页不可用 · old-sheet")).toBeInTheDocument();
  expect(screen.queryByRole("link", { name: /old-sheet/ })).not.toBeInTheDocument();
});

it("历史差异明确链接到准确的当前工序页，已移除历史页只显示原记录", () => {
  render(<ReviewPage {...props} review={withPageEvidence} pages={worksheets} revision={2} />);
  expect(within(screen.getByRole("region", { name: "当前修订 R2" })).getByText("历史修订 · 只读")).toBeInTheDocument();
  expect(screen.getByRole("link", { name: "合成续页" })).toHaveAttribute("href", "#/operation/op-a/page-next");
  expect(screen.getByText("已移除历史页记录")).toBeInTheDocument();
  expect(screen.queryByRole("link", { name: /old-sheet/ })).not.toBeInTheDocument();
});

it("把当前和历史修订的版本号做成可聚焦链接，准确标示所查看的修订", () => {
  const { rerender } = render(<ReviewPage {...props} revision={2} />);
  fireEvent.keyDown(screen.getByRole("button", { name: "修订历史" }), { key: "Enter" });
  const historical = screen.getByRole("menuitem", { name: "查看修订 R1" });
  const current = screen.getByRole("menuitem", { name: "查看修订 R2" });
  expect(historical).toHaveAttribute("href", "#/review/1");
  expect(historical).not.toHaveAttribute("aria-current");
  expect(current).toHaveAttribute("href", "#/review/2");
  expect(current).toHaveAttribute("aria-current", "page");
  historical.focus();
  expect(historical).toHaveFocus();
  rerender(<ReviewPage {...props} revision={1} />);
  expect(historical).toHaveAttribute("aria-current", "page");
  expect(current).not.toHaveAttribute("aria-current");
});


it("历史字段差异保留两个完整连续值和准确工作表，而不是截断成摘要", () => {
  const before = "OLD_" + "PART_CTL_".repeat(20);
  const after = "NEW_" + "PART_CTL_".repeat(20);
  const evidence: ReviewState = {
    ...withPageEvidence,
    history: {
      ...withPageEvidence.history,
      diffs: [{ from: 1, to: 2, changes: [{
        kind: "field", pageId: "page-next", field: { kind: "text", section: "standard" },
        before, after, covered: false,
      }] }],
    },
  };
  render(<ReviewPage {...props} review={evidence} pages={worksheets} revision={2} />);
  expect(within(screen.getByRole("region", { name: "当前修订 R2" })).getByText("历史修订 · 只读")).toBeInTheDocument();
  expect(screen.getByText(before)).toHaveTextContent(before);
  expect(screen.getByText(after)).toHaveTextContent(after);
  expect(screen.getByRole("link", { name: "合成续页" })).toHaveAttribute("href", "#/operation/op-a/page-next");
  expect(screen.queryByRole("button", { name: /^签署/ })).not.toBeInTheDocument();
});

function stubClipboard(writeText: (text: string) => Promise<void>) {
  const previous = Object.getOwnPropertyDescriptor(navigator, "clipboard");
  Object.defineProperty(navigator, "clipboard", { value: { writeText }, configurable: true });
  return () => {
    if (previous) Object.defineProperty(navigator, "clipboard", previous);
    else Reflect.deleteProperty(navigator, "clipboard");
  };
}

it("一键复制当前修订的完整 SHA-256 摘要", async () => {
  const writeText = vi.fn().mockResolvedValue(undefined);
  const restore = stubClipboard(writeText);
  try {
    render(<ReviewPage {...props} revision={2} />);
    const button = screen.getByRole("button", { name: "复制 SHA-256" });
    fireEvent.click(button);
    await waitFor(() => expect(button).toHaveAttribute("data-copied", "true"));
    expect(writeText).toHaveBeenCalledWith("2".repeat(64));
  } finally {
    restore();
  }
});

it("上一修订与下一修订直接跳转到相邻版本，两端禁用", () => {
  const { rerender } = render(<ReviewPage {...props} revision={2} />);
  expect(screen.getByRole("link", { name: "上一修订" })).toHaveAttribute("href", "#/review/1");
  expect(screen.getByRole("button", { name: "下一修订" })).toBeDisabled();
  rerender(<ReviewPage {...props} revision={1} />);
  expect(screen.getByRole("button", { name: "上一修订" })).toBeDisabled();
  expect(screen.getByRole("link", { name: "下一修订" })).toHaveAttribute("href", "#/review/2");
});

const triage: ReviewState = {
  history: {
    ...review.history,
    diffs: [{ from: 1, to: 2, changes: [
      { kind: "field", pageId: "page-main", field: { kind: "document", field: "number" },
        before: "BEFORE_COVERED", after: "AFTER_COVERED", covered: true },
      { kind: "field", pageId: "page-next", field: { kind: "text", section: "standard" },
        before: "BEFORE_UNCOVERED", after: "AFTER_UNCOVERED", covered: false },
      { kind: "fileOnly", pageId: "old-sheet", description: "文件级差异记录" },
    ] }],
    audits: [{ revision: 2, verdict: "needsReview", findings: [
      { id: "blocking-1", severity: "blocking", pageId: "page-main", target: { kind: "text", section: "steps", index: 0 },
        message: "缺少步骤依据", sources: [], expected: "应填写步骤", actual: "文件为空" },
      { id: "review-1", severity: "review", pageId: "page-next", target: { kind: "text", section: "standard" },
        message: "标准措辞待复核", sources: [] },
      { id: "review-2", severity: "review", pageId: "page-main", target: { kind: "text", section: "notes", index: 0 },
        message: "备注措辞待复核", sources: [] },
      { id: "review-3", severity: "review", pageId: "page-next", target: { kind: "text", section: "selfCheck", index: 0 },
        message: "自检表述待复核", sources: [] },
    ] }],
  },
  gates: [{ revision: 1, gate: "ready", unchecked: [] }, { revision: 2, gate: "blocked", unchecked: [] }],
};

it("独立复审可按阻断与待核筛选，并按页或说明查找与清除", () => {
  render(<ReviewPage {...props} review={triage} pages={worksheets} revision={2} />);
  const audit = within(screen.getByRole("region", { name: "独立复审" }));
  const filters = within(audit.getByRole("group", { name: "筛选复审发现" }));
  fireEvent.click(filters.getByRole("button", { name: "阻断 1" }));
  expect(filters.getByRole("button", { name: "阻断 1" })).toHaveAttribute("aria-pressed", "true");
  expect(audit.getByText("缺少步骤依据")).toBeVisible();
  expect(audit.queryByText("标准措辞待复核")).not.toBeInTheDocument();
  fireEvent.click(filters.getByRole("button", { name: "待核 3" }));
  expect(audit.queryByText("缺少步骤依据")).not.toBeInTheDocument();
  expect(audit.getByText("标准措辞待复核")).toBeVisible();
  expect(audit.getByText("自检表述待复核")).toBeVisible();
  fireEvent.click(filters.getByRole("button", { name: "全部 4" }));
  expect(audit.getByText("缺少步骤依据")).toBeVisible();
  fireEvent.change(audit.getByRole("textbox", { name: "筛选发现" }), { target: { value: "续页" } });
  expect(audit.getByText("标准措辞待复核")).toBeVisible();
  expect(audit.queryByText("缺少步骤依据")).not.toBeInTheDocument();
  fireEvent.change(audit.getByRole("textbox", { name: "筛选发现" }), { target: { value: "不存在的说明" } });
  expect(audit.getByText("无匹配发现")).toBeVisible();
  fireEvent.click(audit.getByRole("button", { name: "清除筛选" }));
  expect(audit.getByText("缺少步骤依据")).toBeVisible();
});

it("文件差异可仅看未覆盖项，筛选不改写也不截断完整前后值", () => {
  render(<ReviewPage {...props} review={triage} pages={worksheets} revision={2} />);
  const evidence = within(screen.getByRole("group", { name: "当前修订的文件证据" }));
  expect(evidence.getByText("BEFORE_COVERED")).toBeVisible();
  expect(evidence.getByText("BEFORE_UNCOVERED")).toBeVisible();
  expect(evidence.getByText("AFTER_UNCOVERED")).toBeVisible();
  expect(evidence.getByText("文件级差异记录")).toBeVisible();
  fireEvent.click(evidence.getByRole("button", { name: "仅看未覆盖 2" }));
  expect(evidence.getByRole("button", { name: "仅看未覆盖 2" })).toHaveAttribute("aria-pressed", "true");
  expect(evidence.queryByText("BEFORE_COVERED")).not.toBeInTheDocument();
  expect(evidence.queryByText("AFTER_COVERED")).not.toBeInTheDocument();
  expect(evidence.getByText("BEFORE_UNCOVERED")).toBeVisible();
  expect(evidence.getByText("AFTER_UNCOVERED")).toBeVisible();
  expect(evidence.getByText("文件级差异记录")).toBeVisible();
  fireEvent.click(evidence.getByRole("button", { name: "全部 3" }));
  expect(evidence.getByText("BEFORE_COVERED")).toBeVisible();
});
