import { cleanup, render, screen, within } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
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
  actions: <><button type="button">确认全部草稿</button><button type="button">回传 XLSX</button></>,
};
afterEach(cleanup);

it("历史修订只读，不把当前项目的草稿动作露在 R1 中，下载仍精确属于 R1", () => {
  render(<ReviewPage {...props} revision={1} />);
  expect(screen.getByText("历史修订 R1 · 只读")).toBeInTheDocument();
  expect(screen.queryByRole("button", { name: "确认全部草稿" })).not.toBeInTheDocument();
  expect(screen.queryByRole("button", { name: "回传 XLSX" })).not.toBeInTheDocument();
  expect(screen.queryByRole("button", { name: /^签署/ })).not.toBeInTheDocument();
  expect(screen.getByRole("link", { name: "下载修订 R1 XLSX" })).toHaveAttribute("href", "/api/projects/demo/revisions/1/file");
  const row = screen.getAllByRole("row").find((r) => within(r).queryAllByRole("cell")[0]?.textContent === "1");
  expect(row).toBeDefined();
  expect(within(row!).getByRole("link", { name: "下载 XLSX" })).toHaveAttribute("href", "/api/projects/demo/revisions/1/file");
});

it("失效的显式修订不冒充最新版本，不露写入动作，能主动打开当前修订", () => {
  render(<ReviewPage {...props} revision={999} />);
  expect(screen.getByText("未找到修订 R999")).toBeInTheDocument();
  expect(screen.queryByText("差异 修订 1 → 2")).not.toBeInTheDocument();
  expect(screen.queryByRole("button", { name: "确认全部草稿" })).not.toBeInTheDocument();
  expect(screen.getByRole("link", { name: "打开当前修订 R2" })).toHaveAttribute("href", "#/review/2");
});

it("默认签审保留当前草稿操作、回传和真实签审门禁", () => {
  render(<ReviewPage {...props} />);
  expect(screen.getByText("当前修订 R2")).toBeInTheDocument();
  expect(screen.getByRole("button", { name: "确认全部草稿" })).toBeInTheDocument();
  expect(screen.getByRole("button", { name: "回传 XLSX" })).toBeInTheDocument();
  expect(screen.getByRole("button", { name: /^签署/ })).toBeDisabled();
});
