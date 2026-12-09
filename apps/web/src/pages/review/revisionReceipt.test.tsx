import { act, cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import { ReviewPage } from "../ReviewPage";
import { readRevisionReceipt, type ReceiptScope } from "../../lib/revisionReceipt";
import type { ReviewState } from "../../model/ReviewState";
import type { RevisionReceipt } from "../../model/RevisionReceipt";

const date = "2026-01-01T00:00:00Z";
const scope: ReceiptScope = { projectId: "工程 甲", revision: 1, sha256: "a".repeat(64), size: 8 };
const receipt: RevisionReceipt = {
  schemaVersion: 1, projectId: scope.projectId, revision: scope.revision, xlsxSha256: scope.sha256,
  size: scope.size, createdAt: date, workbook: { kind: "notInspected" }, sourceBinding: "notRecorded",
};
const review: ReviewState = {
  history: {
    subject: "合成工艺", revisions: [1, 2].map((number) => ({
      number, origin: { kind: "generated" }, createdAt: date, file: { path: `archive/${number}.xlsx`, sha256: scope.sha256, size: scope.size },
    })),
    diffs: [], audits: [], confirmations: [], signatures: [],
  },
  gates: [],
};
const xlsx = (revision: number) => `/api/projects/${encodeURIComponent(scope.projectId)}/revisions/${revision}/file`;
const renderReview = (projectId: string | undefined, selected: number, live = true) => <ReviewPage
  pages={[]} review={review} revision={selected} projectId={projectId} fileUrl={live ? (item) => xlsx(item.number) : undefined}
/>;

function fileText(file: Blob) {
  return new Promise<string>((resolve, reject) => {
    const reader = new FileReader();
    reader.onload = () => resolve(String(reader.result));
    reader.onerror = () => reject(reader.error);
    reader.readAsText(file);
  });
}

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

it("reads one exact project/revision URL and preserves the JSON bytes when workbook structure was not inspected", async () => {
  const contents = JSON.stringify(receipt, null, 2) + "\n";
  const fetch = vi.fn(async () => new Response(contents, { headers: { "content-type": "application/json; charset=utf-8" } }));
  vi.stubGlobal("fetch", fetch);
  const { signal } = new AbortController();
  const result = await readRevisionReceipt(scope, signal);
  expect(fetch).toHaveBeenCalledExactlyOnceWith(
    "/api/projects/" + encodeURIComponent(scope.projectId) + "/revisions/1/receipt",
    { method: "GET", cache: "no-store", signal },
  );
  expect(result).toMatchObject({ kind: "ready", observed: false });
  if (result.kind === "ready") expect(await fileText(result.file)).toBe(contents);
});

it.each([
  [404, "没有这个接口", "unsupported"],
  [404, "找不到修订 1", "missingRevision"],
  [500, "修订 1 的归档工作簿读不到，请从备份恢复该修订的原件", "archiveUnavailable"],
  [500, "修订 1 的归档工作簿校验失败，请从备份恢复该修订的原件", "archiveMismatch"],
  [500, "修订 2 的归档工作簿校验失败，请从备份恢复该修订的原件", "unavailable"],
  [404, "未知路径", "unavailable"],
  [403, "合成权限错误", "forbidden"],
])("treats HTTP %s (%s) according to the real route contract", async (status, error, kind) => {
  vi.stubGlobal("fetch", vi.fn(async () => Response.json({ error }, { status })));
  expect(await readRevisionReceipt(scope, new AbortController().signal)).toEqual({ kind });
});

it.each([
  { projectId: "另一个工程" },
  { revision: 2 },
  { xlsxSha256: "b".repeat(64) },
  { size: 9 },
])("does not download an OK response for a different revision identity: %o", async (different) => {
  vi.stubGlobal("fetch", vi.fn(async () => Response.json({ ...receipt, ...different })));
  expect(await readRevisionReceipt(scope, new AbortController().signal)).toEqual({ kind: "unexpectedReceipt" });
});

it("never treats an old route HTML response as a valid JSON receipt", async () => {
  vi.stubGlobal("fetch", vi.fn(async () => new Response("<html>工作台</html>", { headers: { "content-type": "text/html" } })));
  expect(await readRevisionReceipt(scope, new AbortController().signal)).toEqual({ kind: "unsupportedFormat" });
});

it("reports an older server without changing the existing historical XLSX link or moving keyboard focus", async () => {
  const fetch = vi.fn(async () => Response.json({ error: "没有这个接口" }, { status: 404 }));
  vi.stubGlobal("fetch", fetch);
  render(renderReview(scope.projectId, 1));
  const revision = within(screen.getByRole("region", { name: "当前修订 R1" }));
  expect(fetch).not.toHaveBeenCalled();
  const download = revision.getByRole("button", { name: "下载归档凭证" });
  download.focus();
  fireEvent.click(download);
  expect(await revision.findByText(/当前服务版本不提供归档凭证/)).toHaveAttribute("role", "status");
  expect(download).toHaveFocus();
  expect(revision.getByRole("link", { name: "下载 XLSX" })).toHaveAttribute("href", xlsx(1));
  expect(screen.queryByRole("button", { name: /签署 ·/ })).not.toBeInTheDocument();
});

it("aborts a pending receipt when the selected revision changes and does not leak older readiness", async () => {
  let complete!: (response: Response) => void;
  let signal: AbortSignal | null | undefined;
  const fetch = vi.fn((_url: string, init?: RequestInit) => {
    signal = init?.signal;
    return new Promise<Response>((resolve) => { complete = resolve; });
  });
  vi.stubGlobal("fetch", fetch);
  const { rerender } = render(renderReview(scope.projectId, 1));
  const receiptButton = screen.getByRole("button", { name: "下载归档凭证" });
  receiptButton.focus();
  fireEvent.click(receiptButton);
  expect(receiptButton).toHaveAttribute("aria-disabled", "true");
  expect(receiptButton).toHaveFocus();
  fireEvent.click(receiptButton);
  expect(fetch).toHaveBeenCalledTimes(1);
  rerender(renderReview(scope.projectId, 2));
  expect(signal?.aborted).toBe(true);
  await act(async () => complete(Response.json(receipt)));
  const revision = within(screen.getByRole("region", { name: "当前修订 R2" }));
  expect(revision.queryByText(/已请求下载|未能启动/)).toBeNull();
  expect(revision.getByRole("link", { name: "下载 XLSX" })).toHaveAttribute("href", xlsx(2));
});

it("does not offer a server-only receipt for demo fixtures or unknown revisions", () => {
  const { rerender } = render(renderReview(scope.projectId, 1, false));
  expect(screen.queryByRole("button", { name: "下载归档凭证" })).toBeNull();
  rerender(renderReview(scope.projectId, 999));
  expect(screen.getByText("找不到修订 R999")).toBeVisible();
  expect(screen.queryByRole("button", { name: "下载归档凭证" })).toBeNull();
});
