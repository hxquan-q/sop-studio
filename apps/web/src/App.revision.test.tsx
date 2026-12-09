import { act, cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import { App } from "./App";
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

function fixture(start: number | null = 2) {
  window.history.replaceState(null, "", start === null ? "/?project=demo#/review" : `/?project=demo#/review/${start}`);
  localStorage.setItem("sop-studio.canvas-open", "1");
  let complete!: () => void;
  let fail!: (message: string) => void;
  let archived = false;
  const result = new Promise<Response>((resolve) => {
    complete = () => { archived = true; resolve(Response.json(revision(3, 2))); };
    fail = (message) => resolve(Response.json({ error: message }, { status: 503 }));
  });
  const fetch = vi.fn(async (url: string, init?: RequestInit) => {
    const { pathname } = new URL(url, window.location.origin);
    if (pathname === "/api/projects") return Response.json([p]);
    if (pathname === "/api/projects/demo") return Response.json(p);
    if (pathname === "/api/projects/demo/pages") return Response.json([workInstruction]);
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
      return Response.json(state);
    }
    if (pathname.endsWith("/comments") || pathname.endsWith("/conversations")) return Response.json([]);
    if (pathname === "/api/render") return Response.json({ available: false });
    if (pathname === "/api/chat/settings") return Response.json({
      providers: [], subAgents: 1, limits: { maxRework: 1, subAgentsMin: 1, subAgentsMax: 2, subAgentsDefault: 1 },
    });
    if (init?.method === "POST" && ["/api/projects/demo/generate", "/api/projects/demo/revisions"].includes(pathname)) return result;
    return new Response("", { status: 404 });
  });
  vi.stubGlobal("fetch", fetch);
  render(<App />);
  return { complete, fail, writes: () => fetch.mock.calls.filter(([, options]) => options?.method === "POST") };
}

async function showRevision(number: number, current: boolean) {
  await act(async () => { window.location.hash = `#/review/${number}`; });
  await screen.findByText(current ? `当前修订 R${number}` : `历史修订 R${number} · 只读`);
}

it.each(["generate", "return"] as const)("在旧修订检查时，迟到的 %s 回包只更新清单，不劫持归档下载", async (action) => {
  const { complete, writes } = fixture();
  await screen.findByText("当前修订 R2");
  if (action === "generate") fireEvent.click(screen.getByRole("button", { name: "生成 SOP" }));
  else {
    fireEvent.change(screen.getByLabelText("回传工作簿"), {
      target: { files: [new File(["synthetic fixture"], "synthetic.xlsx", { type: "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet" })] },
    });
  }
  await showRevision(1, false);
  await act(async () => { complete(); });
  expect(await screen.findByRole("link", { name: "修订 R3" })).toHaveAttribute("href", "#/review/3");
  expect(window.location.hash).toBe("#/review/1");
  expect(screen.getByRole("link", { name: "下载修订 R1 XLSX" })).toHaveAttribute("href", "/api/projects/demo/revisions/1/file");
  expect(screen.queryByRole("button", { name: /^签署/ })).not.toBeInTheDocument();
  expect(writes()).toHaveLength(1);
});

it("生成期间没有切换时仍打开新修订、并保留其草稿签审门禁", async () => {
  const { complete, writes } = fixture();
  await screen.findByText("当前修订 R2");
  fireEvent.click(screen.getByRole("button", { name: "生成 SOP" }));
  await act(async () => { complete(); });
  expect(await screen.findByText("当前修订 R3")).toBeInTheDocument();
  expect(window.location.hash).toBe("#/review/3");
  expect(screen.getByRole("button", { name: /^签署/ })).toBeDisabled();
  expect(writes()).toHaveLength(1);
});

it("当前修订的未提交签署弹框随导航离开，返回时不复活", async () => {
  const { writes } = fixture(1);
  await screen.findByText("历史修订 R1 · 只读");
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


it.each(["generate", "return"] as const)("迟到的 %s 失败不污染只读归档，回原页后仍可读并重试", async (action) => {
  const { fail, writes } = fixture();
  const problem = "合成工作簿暂不可用";
  await screen.findByText("当前修订 R2");
  if (action === "generate") fireEvent.click(screen.getByRole("button", { name: "生成 SOP" }));
  else {
    fireEvent.change(screen.getByLabelText("回传工作簿"), {
      target: { files: [new File(["synthetic fixture"], "synthetic.xlsx", { type: "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet" })] },
    });
  }
  await showRevision(1, false);
  await act(async () => { fail(problem); });
  expect(screen.queryByText(problem)).not.toBeInTheDocument();
  expect(screen.getByRole("link", { name: "下载修订 R1 XLSX" })).toHaveAttribute("href", "/api/projects/demo/revisions/1/file");
  expect(screen.queryByRole("button", { name: /^签署/ })).not.toBeInTheDocument();

  await showRevision(2, true);
  expect(await screen.findByRole("alert")).toHaveTextContent(problem);
  expect(screen.getByRole("button", { name: "生成 SOP" })).toBeEnabled();
  await showRevision(1, false);
  expect(screen.queryByText(problem)).not.toBeInTheDocument();
  expect(writes()).toHaveLength(1);
});


it("默认签审和显式当前修订是同一查看范围，失败回执随该修订返回", async () => {
  const { fail, writes } = fixture(null);
  await screen.findByText("当前修订 R2");
  fireEvent.click(screen.getByRole("button", { name: "生成 SOP" }));
  await showRevision(1, false);
  await act(async () => { fail("合成工作簿错误"); });
  expect(screen.queryByText("合成工作簿错误")).not.toBeInTheDocument();
  await showRevision(2, true);
  expect(await screen.findByRole("alert")).toHaveTextContent("合成工作簿错误");
  expect(writes()).toHaveLength(1);
});
