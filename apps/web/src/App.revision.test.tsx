import { act, cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import { App } from "./App";
import { announceWrites } from "./lib/chat";
import type { Page } from "./model/Page";
import type { ReviewState } from "./model/ReviewState";
import type { Revision } from "./model/Revision";

const p = { id: "demo", name: "合成工程", model: "", revision: "", route: [], book: [], views: [], datums: [], substitutions: [] };
const workInstruction: Page = {
  id: "sheet-a", operationId: "op", sheetName: "合成装配", layoutId: "layout",
  header: { product: p.name, operationCode: "010", operationName: "合成装配", hsf: false, esd: false, keyStation: false },
  materials: [], steps: [], mutualCheck: [], selfCheck: [], notes: [], technicalRequirements: [],
  parameters: [], tools: [], panels: [], callouts: [], overrides: [], history: [],
  document: { number: "", templateNo: "", page: 1, pages: 1 }, signoff: {},
};
const revision = (number: number, parent?: number): Revision => ({
  number, parent, origin: { kind: "generated" }, createdAt: "2026-01-01T00:00:00Z",
  file: { path: `r${number}.xlsx`, sha256: String(number).repeat(64), size: 25 },
});

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
  localStorage.clear();
  window.history.replaceState(null, "", "/");
});

function fixture(start: number | null = 2, batch = false) {
  window.history.replaceState(null, "", `/?project=demo#/review${start === null ? "" : `/${start}`}`);
  localStorage.setItem("sop-studio.canvas-open", "1");
  let complete!: () => void;
  let fail!: (message: string, code?: string) => void;
  let archived = false;
  const result = new Promise<Response>((resolve) => {
    complete = () => { archived = true; resolve(Response.json(revision(3, 2))); };
    fail = (error, code) => resolve(Response.json({ error, code }, { status: code ? 400 : 503 }));
  });
  const fetch = vi.fn(async (url: string, init?: RequestInit) => {
    const { pathname } = new URL(url, window.location.origin);
    if (pathname === "/api/projects") return Response.json([p]);
    if (pathname === "/api/projects/demo") return Response.json(p);
    if (pathname === "/api/projects/demo/pages") return Response.json(batch
      ? [workInstruction, { ...workInstruction, id: "sheet-b", sheetName: "合成续页" }] : [workInstruction]);
    if (batch && url === `/api/projects/demo/revisions/2/drafts?sha256=${revision(2).file.sha256}`) {
      const writes = [
        { pageId: "sheet-a", target: { kind: "header", field: "esd" }, before: "", after: "是" },
        { pageId: "sheet-b", target: { kind: "operation", operationId: "op" }, before: "其他", after: "装配" },
      ].map((write) => ({ ...write, projectId: "demo", state: { kind: "draft" }, turnId: "c-t1", sources: [], rationale: "合成依据" }));
      const rows: Page["materials"] = [{
        seq: 1, partNo: "MAT-42", name: "合成胶带", role: { kind: "consumable" }, occurrences: [], sources: [],
        qtyPage: { kind: "measured", value: 2.5, unit: "m" }, qtyProduct: { kind: "measured", value: 7.5, unit: "m" },
      }];
      return Response.json({ writes, materials: [{ pageId: "sheet-b", rows: [] }, { pageId: "sheet-a", rows }] });
    }
    if (batch && init?.method === "POST" && pathname === "/api/projects/demo/revisions/2/drafts/confirm") return result;
    if (pathname === "/api/projects/demo/review") {
      const state: ReviewState = {
        history: {
          subject: "DOC", revisions: archived ? [revision(1), revision(2, 1), revision(3, 2)] : [revision(1), revision(2, 1)],
          audits: [], diffs: [], confirmations: [], signatures: [],
        },
        gates: archived
          ? [{ revision: 1, gate: "ready", unchecked: [] }, { revision: 2, gate: "ready", unchecked: [] }, { revision: 3, gate: "draft", unchecked: [] }]
          : [{ revision: 1, gate: "ready", unchecked: [] }, { revision: 2, gate: "ready", unchecked: [] }],
      };
      if (batch) {
        state.workbookFreshness = [{ revision: 2, state: "current" }];
        state.gates = [{ revision: 2, gate: "draft", unchecked: [] }];
        state.history.audits = [{ revision: 2, verdict: "draft", findings: ["sheet-a", "sheet-b"].map((pageId) => ({
          id: `agent-draft:${pageId}`, pageId, severity: "blocking", target: { kind: "text", section: "steps" },
          message: "有草稿未确认", sources: [],
        })) }];
        if (archived) state.gates.push({ revision: 3, gate: "needsConfirmation", unchecked: [] });
      }
      return Response.json(state);
    }
    if (pathname.endsWith("/comments") || pathname.endsWith("/conversations")) return Response.json([]);
    if (pathname === "/api/render") return Response.json({ available: false });
    if (pathname === "/api/chat/settings") return Response.json({
      providers: [], subAgents: 1, limits: { subAgentsMin: 1, subAgentsMax: 2, subAgentsDefault: 1 },
    });
    if (init?.method === "POST" && ["/api/projects/demo/generate", "/api/projects/demo/revisions"].includes(pathname)) return result;
    return new Response("", { status: 404 });
  });
  vi.stubGlobal("fetch", fetch);
  render(<App />);
  return { complete, fail, archiveThird: () => { archived = true; announceWrites([]); }, writes: () => fetch.mock.calls.filter(([, options]) => options?.method === "POST") };
}

it("整本确认先核对本版草稿，只提交一次版本与摘要，跳转新修订但不代签或确认改动", async () => {
  const { writes, complete } = fixture(2, true);
  const workbook = await screen.findByRole("region", { name: "当前修订 R2" });
  fireEvent.click(within(workbook).getByRole("button", { name: "核对 R2 草稿" }));
  const dialog = screen.getByRole("dialog");
  expect(await within(dialog).findByText("表头 · ESD")).toBeVisible();
  expect(dialog).toHaveTextContent("合成装配");
  expect(dialog).toHaveTextContent("合成续页");
  expect(dialog).toHaveTextContent(p.name);
  expect(within(dialog).getByText("是")).toBeVisible();
  expect(within(dialog).getByText("装配")).toBeVisible();
  // 这两页只有表头和类别写入，不能从逐格记录推断完整用料，空表也需明确。
  const materials = within(dialog).getByRole("table", { name: "合成装配 · 确认后物料表" });
  expect(materials).toHaveTextContent("MAT-42");
  expect(materials).toHaveTextContent("合成胶带");
  expect(materials).toHaveTextContent("耗材");
  expect(within(materials).getByRole("cell", { name: "2.5 m" })).toBeVisible();
  expect(within(materials).getByRole("cell", { name: "7.5 m" })).toBeVisible();
  expect(within(dialog).getByText("确认后物料表 · 0 行")).toBeVisible();
  expect(dialog).toHaveTextContent(revision(2).file.sha256);
  const submit = within(dialog).getByRole("button", { name: "确认并生成 SOP" });
  expect(submit).toBeDisabled();
  fireEvent.change(within(dialog).getByLabelText("确认人姓名"), { target: { value: " 合成工程师 " } });
  expect(writes()).toHaveLength(0);
  fireEvent.click(submit);
  fireEvent.click(submit);
  expect(writes()).toHaveLength(1);
  expect(writes()[0]?.[0]).toBe("/api/projects/demo/revisions/2/drafts/confirm");
  expect(JSON.parse(String(writes()[0]?.[1]?.body))).toEqual({ by: "合成工程师", sha256: revision(2).file.sha256 });
  await act(async () => { complete(); });
  await screen.findByRole("region", { name: "当前修订 R3" });
  expect(window.location.hash).toBe("#/review/3");
  expect(screen.getByRole("button", { name: "确认改动" })).toBeEnabled();
  expect(screen.getByRole("button", { name: /^签署/ })).toBeDisabled();
  await showRevision(2, false);
  expect(screen.queryByRole("button", { name: "核对 R2 草稿" })).not.toBeInTheDocument();
  expect(screen.getByRole("link", { name: "下载 XLSX" })).toHaveAttribute("href", "/api/projects/demo/revisions/2/file");
  expect(writes()).toHaveLength(1);
});

async function showRevision(number: number, current: boolean) {
  await act(async () => { window.location.hash = `#/review/${number}`; });
  const workbook = await screen.findByRole("region", { name: `当前修订 R${number}` });
  expect(within(workbook).getByText(current ? "最新修订" : "历史修订 · 只读")).toBeInTheDocument();
}

it.each(["generate", "return"] as const)("在旧修订检查时，迟到的 %s 回包只更新清单，不劫持归档下载", async (action) => {
  const { complete, writes } = fixture();
  await screen.findByRole("region", { name: "当前修订 R2" });
  if (action === "generate") fireEvent.click(screen.getByRole("button", { name: "重新生成 SOP" }));
  else {
    fireEvent.change(screen.getByLabelText("回传工作簿"), {
      target: { files: [new File(["synthetic fixture"], "synthetic.xlsx", { type: "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet" })] },
    });
  }
  await showRevision(1, false);
  await act(async () => { complete(); });
  expect(window.location.hash).toBe("#/review/1");
  const workbook = screen.getByRole("region", { name: "当前修订 R1" });
  expect(within(workbook).getByRole("link", { name: "下载 XLSX" })).toHaveAttribute("href", "/api/projects/demo/revisions/1/file");
  expect(screen.queryByRole("button", { name: /^签署/ })).not.toBeInTheDocument();
  fireEvent.keyDown(within(workbook).getByRole("button", { name: "修订历史" }), { key: "Enter" });
  expect(await screen.findByRole("menuitem", { name: "查看修订 R3" })).toHaveAttribute("href", "#/review/3");
  expect(writes()).toHaveLength(1);
});

it.each(["generate", "return"] as const)("%s 期间没有切换时仍打开新修订、并保留其草稿签审门禁", async (action) => {
  const { complete, writes } = fixture();
  await screen.findByRole("region", { name: "当前修订 R2" });
  if (action === "generate") fireEvent.click(screen.getByRole("button", { name: "重新生成 SOP" }));
  else fireEvent.change(screen.getByLabelText("回传工作簿"), {
    target: { files: [new File(["synthetic fixture"], "synthetic.xlsx", { type: "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet" })] },
  });
  await act(async () => { complete(); });
  expect(await screen.findByRole("region", { name: "当前修订 R3" })).toBeInTheDocument();
  expect(window.location.hash).toBe("#/review/3");
  expect(screen.getByRole("button", { name: /^签署/ })).toBeDisabled();
  expect(writes()).toHaveLength(1);
});

it("当前修订的未提交签署弹框随导航离开，返回时不复活", async () => {
  const { writes } = fixture(1);
  await screen.findByText("历史修订 · 只读");
  await showRevision(2, true);
  fireEvent.click(screen.getByRole("button", { name: /^签署/ }));
  expect(await screen.findByRole("dialog", { name: /修订 2/ })).toBeInTheDocument();

  await showRevision(1, false);
  expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
  const canvas = screen.getByRole("region", { name: "产物画布" });
  expect(within(canvas).queryByRole("button", { name: /^签署/ })).not.toBeInTheDocument();
  await showRevision(2, true);
  expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
  expect(writes()).toHaveLength(0);
});

it.each(["generate", "return"] as const)(
  "迟到的 %s 反馈只显示在原项目修订，显式和隐式最新入口一致", async (action) => {
    const { fail, writes } = fixture(action === "generate" ? null : 2);
    await screen.findByRole("region", { name: "当前修订 R2" });
    if (action === "generate") fireEvent.click(screen.getByRole("button", { name: "重新生成 SOP" }));
    else {
      fireEvent.change(screen.getByLabelText("回传工作簿"), {
        target: { files: [new File(["synthetic fixture"], "合成回传.xlsx", { type: "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet" })] },
      });
      expect(await screen.findByText("合成回传.xlsx")).toBeInTheDocument();
    }
    await showRevision(1, false);
    const download = within(screen.getByRole("region", { name: "当前修订 R1" })).getByRole("link", { name: "下载 XLSX" });
    download.focus();
    expect(screen.queryByText("合成回传.xlsx")).not.toBeInTheDocument();
    await act(async () => { fail("合成工作簿失败", action === "return" ? "excelReturnNoMatchingSheets" : undefined); });
    expect(download).toHaveFocus();
    expect(download).toHaveAttribute("href", "/api/projects/demo/revisions/1/file");
    const problem = action === "generate" ? "生成 SOP 失败：合成工作簿失败" : "回传工作表与当前项目不匹配";
    expect(screen.queryByText(problem)).not.toBeInTheDocument();

    if (action === "generate") await showRevision(2, true);
    else await act(async () => { window.location.hash = "#/review"; });
    expect(await screen.findByText(problem)).toBeInTheDocument();
    if (action === "return") {
      expect(screen.getByRole("link", { name: "下载本项目工作簿 R2" })).toHaveAttribute("href", "/api/projects/demo/revisions/2/file");
    }
    expect(writes()).toHaveLength(1);
  },
);

it("隐式最新修订前进时，失败反馈仍留在真正发起操作的 R2", async () => {
  const { fail, archiveThird, writes } = fixture(null);
  await screen.findByRole("region", { name: "当前修订 R2" });
  fireEvent.click(screen.getByRole("button", { name: "重新生成 SOP" }));
  await act(async () => { archiveThird(); });
  await screen.findByRole("region", { name: "当前修订 R3" });
  await act(async () => { fail("旧请求失败"); });
  expect(screen.queryByText("生成 SOP 失败：旧请求失败")).not.toBeInTheDocument();
  expect(window.location.hash).toBe("#/review");

  await showRevision(2, false);
  expect(await screen.findByText("生成 SOP 失败：旧请求失败")).toBeInTheDocument();
  expect(screen.queryByRole("button", { name: "重新生成 SOP" })).not.toBeInTheDocument();
  expect(writes()).toHaveLength(1);
});
