import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { toast } from "sonner";
import { formatDateTime } from "@/lib/labels";
import type { IngestRecord } from "@/model/IngestRecord";
import type { ViewerBlockBook } from "@/model/ViewerBlockBook";
import type { ViewerBlocksView } from "@/model/ViewerBlocksView";
import { SourceWorkbench } from "./SourceWorkbench";
import { ViewerBlocksPanel } from "./ViewerBlocksPanel";

const ingest: IngestRecord = {
  sources: [], bom: [], bomFields: [], bomSheets: [], matches: { lines: [], unmatchedOccurrences: [] },
  allocations: [], findings: [],
};
const empty: ViewerBlocksView = { imported: false, stepSha256: null, by: null, importedAt: null, blocks: [] };
const book: ViewerBlockBook = {
  version: 1, stepSha256: "a".repeat(64), next: 4,
  blocks: [{ id: "b3", name: "导轨", paths: ["1/7", "1/8"] }, { id: "b1", name: "端盖", paths: ["1/3"] }],
};
const time = "2026-12-25T05:38:00Z";
const saved: ViewerBlocksView = {
  imported: true, by: "工艺甲", importedAt: time, stepSha256: book.stepSha256,
  blocks: book.blocks.map((block, i) => ({ ...block, bomRows: i ? [] : [5, 9, 14] })),
};
const url = "/api/projects/a%2Fb/viewer-blocks";
const panel = (id = "a/b", disabled = false, record = ingest) =>
  <ViewerBlocksPanel projectId={id} ingest={record} disabled={disabled} />;

function select(input: HTMLElement) {
  const file = Object.assign(new File([], "模块.json"), { text: async () => JSON.stringify(book) });
  fireEvent.change(input, { target: { files: [file] } });
}

beforeEach(() => localStorage.setItem("sop-studio.engineer", "工艺乙"));
afterEach(() => { cleanup(); vi.restoreAllMocks(); vi.unstubAllGlobals(); localStorage.clear(); });

it("does not load viewer data before the project has an ingest", () => {
  const fetch = vi.fn();
  vi.stubGlobal("fetch", fetch);
  render(<SourceWorkbench project={{ id: "jig" }} archived={false} disabled={false} onRelocate={vi.fn()} />);
  expect(screen.queryByRole("region", { name: "装配模块" })).not.toBeInTheDocument();
  expect(fetch).not.toHaveBeenCalled();
});

it("announces loading, shows the read error and retries to a distinct empty state", async () => {
  const fetch = vi.fn().mockResolvedValueOnce(Response.json({ error: "STEP 归档已变化" }, { status: 409 }))
    .mockResolvedValueOnce(Response.json(empty));
  vi.stubGlobal("fetch", fetch);
  render(panel());
  expect(screen.getByRole("status")).toHaveTextContent("读取装配模块");
  expect(await screen.findByRole("alert")).toHaveTextContent("STEP 归档已变化");
  expect(screen.queryByText("未导入")).not.toBeInTheDocument();
  fireEvent.click(screen.getByRole("button", { name: "重新读取" }));
  expect(await screen.findByText("未导入")).toBeVisible();
  expect(screen.getByRole("button", { name: "导入模块" })).toBeEnabled();
  expect(fetch).toHaveBeenCalledTimes(2);
  expect(fetch).toHaveBeenCalledWith(url, expect.objectContaining({ signal: expect.any(AbortSignal) }));
});

it("imports by signed POST, renders the server order and preserves it after a rejected replacement", async () => {
  const message = "第 2 个模块的安装位置 1/8 不在归档 STEP 中";
  const notify = vi.spyOn(toast, "success");
  const fetch = vi.fn().mockResolvedValueOnce(Response.json(empty))
    .mockResolvedValueOnce(Response.json(saved))
    .mockResolvedValueOnce(Response.json({ error: message }, { status: 409 }))
    .mockResolvedValueOnce(Response.json({ ...saved, blocks: [...saved.blocks].reverse() }));
  vi.stubGlobal("fetch", fetch);
  render(panel());
  const input = await screen.findByLabelText<HTMLInputElement>("查看器模块顺序");
  expect(input).toHaveAttribute("accept", ".json");
  const by = screen.getByRole("textbox", { name: "导入人" });
  expect(by).toHaveValue("工艺乙");
  fireEvent.change(by, { target: { value: " 工艺甲 " } });
  select(input);
  const table = await screen.findByRole("table", { name: "装配模块顺序" });
  expect(fetch).toHaveBeenNthCalledWith(2, url, expect.objectContaining({
    method: "POST", headers: { "Content-Type": "application/json" },
    body: JSON.stringify({ by: "工艺甲", file: book }),
  }));
  expect(localStorage.getItem("sop-studio.engineer")).toBe("工艺甲");
  expect(notify).toHaveBeenCalledWith("已导入 2 个模块");
  expect(screen.getByText("工艺甲")).toBeVisible();
  expect(screen.getByText(formatDateTime(time))).toHaveAttribute("datetime", time);
  const rows = () => within(table).getAllByRole("row").slice(1).map((tr) => [...tr.children].map((td) => td.textContent));
  expect(rows()).toEqual([["1", "导轨", "2", "5、9、14"], ["2", "端盖", "1", "未关联"]]);
  expect(screen.getByRole("button", { name: "重新导入" })).toBeEnabled();
  select(input);
  expect(await screen.findByRole("alert")).toHaveTextContent(message);
  expect(rows()[0]?.[1]).toBe("导轨");
  expect(notify).toHaveBeenCalledOnce();
  select(input);
  await waitFor(() => expect(rows()[0]?.[1]).toBe("端盖"));
  expect(screen.queryByRole("alert")).not.toBeInTheDocument();
  expect(notify).toHaveBeenCalledTimes(2);
});

it("blocks duplicate uploads, honours the write lock and keeps plain-text API errors intact", async () => {
  let finish!: (response: Response) => void;
  const fetch = vi.fn().mockResolvedValueOnce(Response.json(saved))
    .mockImplementationOnce(() => new Promise<Response>((resolve) => { finish = resolve; }));
  vi.stubGlobal("fetch", fetch);
  const { rerender } = render(panel("a/b", true));
  const action = await screen.findByRole("button", { name: "重新导入" });
  const input = screen.getByLabelText("查看器模块顺序");
  expect(action).toBeDisabled();
  select(input);
  expect(fetch).toHaveBeenCalledTimes(1);
  rerender(panel());
  select(input);
  await waitFor(() => expect(fetch).toHaveBeenCalledTimes(2));
  expect(action).toBeDisabled();
  expect(input).toBeDisabled();
  select(input);
  expect(fetch).toHaveBeenCalledTimes(2);
  finish(new Response("blocks[0].paths 缺少安装路径", { status: 422 }));
  expect(await screen.findByRole("alert")).toHaveTextContent("blocks[0].paths 缺少安装路径");
  expect(action).toBeEnabled();
  expect(screen.getByText("导轨")).toBeVisible();
});

it("cancels the previous project read and refreshes settled rows with the ingest", async () => {
  let signal: AbortSignal | undefined;
  const fetch = vi.fn().mockImplementationOnce((_url: string, init: RequestInit) => {
    signal = init.signal ?? undefined;
    return new Promise<Response>(() => {});
  }).mockResolvedValueOnce(Response.json(empty)).mockResolvedValueOnce(Response.json(saved));
  vi.stubGlobal("fetch", fetch);
  const { rerender } = render(panel());
  rerender(panel("next"));
  expect(signal?.aborted).toBe(true);
  expect(await screen.findByText("未导入")).toBeVisible();
  rerender(panel("next", false, { ...ingest }));
  expect(await screen.findByText("5、9、14")).toBeVisible();
  expect(fetch).toHaveBeenLastCalledWith("/api/projects/next/viewer-blocks", expect.anything());
});

it("lets the engineer replace a book that can no longer be read against the archived STEP", async () => {
  const fetch = vi.fn().mockResolvedValueOnce(Response.json({ error: "模块与当前 STEP 摘要不符" }, { status: 409 }))
    .mockResolvedValueOnce(Response.json(saved));
  vi.stubGlobal("fetch", fetch);
  render(panel());
  expect(await screen.findByRole("alert")).toHaveTextContent("模块与当前 STEP 摘要不符");
  expect(screen.getByRole("button", { name: "重新导入" })).toBeEnabled();
  select(screen.getByLabelText("查看器模块顺序"));
  expect(await screen.findByText("导轨")).toBeVisible();
  expect(screen.queryByRole("alert")).not.toBeInTheDocument();
});

it.each(["read", "write"])("keeps the latest imported order when the concurrent %s finishes first", async (first) => {
  let read!: (value: Response) => void;
  let write!: (value: Response) => void;
  const reordered = { ...saved, blocks: [...saved.blocks].reverse() };
  const fetch = vi.fn().mockResolvedValueOnce(Response.json(saved))
    .mockImplementationOnce(() => new Promise<Response>((resolve) => { write = resolve; }))
    .mockImplementationOnce(() => new Promise<Response>((resolve) => { read = resolve; }))
    .mockResolvedValueOnce(Response.json(reordered))
    .mockResolvedValueOnce(Response.json(empty));
  vi.stubGlobal("fetch", fetch);
  const { rerender } = render(panel());
  select(await screen.findByLabelText("查看器模块顺序"));
  await waitFor(() => expect(fetch).toHaveBeenCalledTimes(2));
  rerender(panel("a/b", false, { ...ingest }));
  const doneRead = () => act(async () => read(Response.json(saved)));
  const doneWrite = () => act(async () => write(Response.json(reordered)));
  if (first === "read") { await doneRead(); await doneWrite(); }
  else { await doneWrite(); await doneRead(); }
  expect(screen.getAllByRole("row")[1]).toHaveTextContent("端盖");
  expect(fetch).toHaveBeenCalledTimes(4);
  rerender(panel("a/b", false, { ...ingest }));
  expect(await screen.findByText("未导入")).toBeVisible();
});

it("reconciles a withdrawn BOM link when the import receipt arrives after the withdrawal", async () => {
  let write!: (response: Response) => void;
  let reconcile!: (response: Response) => void;
  const updated = { ...saved, blocks: saved.blocks.map((block) => ({ ...block, bomRows: [] })) };
  const fetch = vi.fn().mockResolvedValueOnce(Response.json(saved))
    .mockImplementationOnce(() => new Promise<Response>((resolve) => { write = resolve; }))
    .mockResolvedValueOnce(Response.json(updated))
    .mockImplementationOnce(() => new Promise<Response>((resolve) => { reconcile = resolve; }));
  vi.stubGlobal("fetch", fetch);
  const { rerender } = render(panel());
  select(await screen.findByLabelText("查看器模块顺序"));
  await waitFor(() => expect(fetch).toHaveBeenCalledTimes(2));
  rerender(panel("a/b", false, { ...ingest }));
  await waitFor(() => expect(screen.getAllByText("未关联")).toHaveLength(2));
  await act(async () => write(Response.json(saved)));
  expect(fetch).toHaveBeenCalledTimes(4);
  expect(screen.queryByText("5、9、14")).not.toBeInTheDocument();
  expect(screen.getAllByText("未关联")).toHaveLength(2);
  await act(async () => reconcile(Response.json(updated)));
  expect(screen.getAllByText("未关联")).toHaveLength(2);
  expect(screen.queryByText("5、9、14")).not.toBeInTheDocument();
});
