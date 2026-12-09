import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import type { PageWrite } from "../../model/PageWrite";
import { DraftLoadStatus } from "./DraftLoadStatus";
import { usePageDrafts, type DraftSource } from "./usePageDrafts";

const draft = (projectId: string, pageId: string, after: string): PageWrite => ({
  id: `write-${pageId}`, projectId, pageId, turnId: "c-t1",
  actor: { kind: "agent", model: { providerId: "test", model: "test" } },
  target: { kind: "text", section: "steps", index: 0 },
  before: "", after, rationale: "合成步骤", sources: [], baseVersion: 1,
  at: "2026-01-01T00:00:00Z", state: { kind: "draft" },
});
const source: DraftSource = { projectId: "fixture-a", refresh: () => {} };

function MockSheet({ id, owner = source }: { id: string; owner?: DraftSource }) {
  const state = usePageDrafts(owner, id);
  return (
    <>
      <DraftLoadStatus error={state.error} loading={state.loading} hasDrafts={state.cells.length > 0} retry={state.reload} />
      {state.cells.map((cell) => <span key={cell.after}>{cell.after}</span>)}
    </>
  );
}

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
});

it("读取失败后可在原工作表重试，等待时不会重复请求或混淆读取状态", async () => {
  let finish!: () => void;
  const held = new Promise<Response>((resolve) => {
    finish = () => resolve(Response.json([draft(source.projectId, "sheet-b", "续页草稿已恢复")]));
  });
  const fetch = vi.fn()
    .mockResolvedValueOnce(Response.json({ error: "本页草稿暂不可读" }, { status: 503 }))
    .mockReturnValueOnce(held);
  vi.stubGlobal("fetch", fetch);

  render(<MockSheet id="sheet-b" />);
  expect(await screen.findByRole("alert")).toHaveTextContent("本页草稿暂不可读");
  const retry = screen.getByRole("button", { name: "重试读取草稿" });
  fireEvent.click(retry);
  expect(retry).toHaveAttribute("aria-disabled", "true");
  expect(screen.getByRole("status")).toHaveTextContent("正在重试读取草稿");
  expect(screen.queryByRole("alert")).not.toBeInTheDocument();
  fireEvent.click(retry);
  expect(fetch.mock.calls.map(([path]) => path)).toEqual([
    "/api/projects/fixture-a/pages/sheet-b/drafts", "/api/projects/fixture-a/pages/sheet-b/drafts",
  ]);

  await act(async () => { finish(); });
  expect(await screen.findByText("续页草稿已恢复")).toBeInTheDocument();
  expect(screen.queryByRole("button", { name: "重试读取草稿" })).not.toBeInTheDocument();
});

it("切到同名工作表的其他项目后不继承上一项目的读取失败", async () => {
  const fetch = vi.fn()
    .mockResolvedValueOnce(Response.json({ error: "甲项目错误" }, { status: 503 }))
    .mockResolvedValueOnce(Response.json([draft("fixture-b", "same", "乙项目有效草稿")]));
  vi.stubGlobal("fetch", fetch);
  const sheet = render(<MockSheet id="same" />);
  expect(await screen.findByRole("alert")).toHaveTextContent("甲项目错误");

  sheet.rerender(<MockSheet id="same" owner={{ ...source, projectId: "fixture-b" }} />);
  expect(screen.queryByRole("alert")).not.toBeInTheDocument();
  expect(await screen.findByText("乙项目有效草稿")).toBeInTheDocument();
  expect(fetch.mock.calls.map(([path]) => path)).toEqual([
    "/api/projects/fixture-a/pages/same/drafts", "/api/projects/fixture-b/pages/same/drafts",
  ]);
});

it("尚未收到另一页的读结果就返回时，旧错误不会掩盖当前页的新读取", async () => {
  let finish!: () => void;
  const pending = new Promise<Response>((resolve) => {
    finish = () => resolve(Response.json([draft(source.projectId, "sheet-b", "已重新读取续页")]));
  });
  const fetch = vi.fn()
    .mockResolvedValueOnce(Response.json({ error: "旧的续页错误" }, { status: 503 }))
    .mockReturnValueOnce(new Promise<Response>(() => {}))
    .mockReturnValueOnce(pending);
  vi.stubGlobal("fetch", fetch);
  const sheet = render(<MockSheet id="sheet-b" />);
  expect(await screen.findByRole("alert")).toHaveTextContent("旧的续页错误");

  sheet.rerender(<MockSheet id="sheet-a" />);
  sheet.rerender(<MockSheet id="sheet-b" />);
  expect(screen.queryByRole("alert")).not.toBeInTheDocument();
  expect(screen.getByRole("status")).toHaveTextContent("读取本页草稿");
  expect(screen.queryByRole("button", { name: "重试读取草稿" })).not.toBeInTheDocument();
  expect(fetch.mock.calls.map(([path]) => path)).toEqual([
    "/api/projects/fixture-a/pages/sheet-b/drafts",
    "/api/projects/fixture-a/pages/sheet-a/drafts",
    "/api/projects/fixture-a/pages/sheet-b/drafts",
  ]);

  await act(async () => { finish(); });
  expect(await screen.findByText("已重新读取续页")).toBeInTheDocument();
});
