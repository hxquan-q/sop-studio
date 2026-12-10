import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import { App } from "./App";
import type { Page } from "./model/Page";
import type { Project } from "./model/Project";
import type { Revision } from "./model/Revision";

const projects: Project[] = ["alpha", "beta"].map((id) => ({
  id, name: "工程 " + id, model: "", revision: "", book: [], views: [], datums: [], substitutions: [],
  route: [{ id: "op", code: "01", name: "装配", kind: "assembly", keyStation: false, noNewMaterial: false, state: { kind: "draft" } }],
}));
const page: Page = {
  id: "first", operationId: "op", sheetName: "首页", layoutId: "layout",
  header: { product: "", operationCode: "01", operationName: "装配", hsf: false, esd: false, keyStation: false },
  materials: [], steps: [], mutualCheck: [], selfCheck: [], notes: [], technicalRequirements: [],
  parameters: [], tools: [], panels: [], callouts: [], overrides: [], signoff: {}, history: [],
  document: { number: "", templateNo: "", page: 1, pages: 1 },
};
function revision(project: string, number: number): Revision {
  return { number, origin: { kind: "generated" }, file: { path: project + ".xlsx", sha256: "aa", size: 1 }, createdAt: "2026-01-01T00:00:00Z" };
}

function serve() {
  let finish!: (res: Response) => void;
  const pending = new Promise<Response>((resolve) => { finish = resolve; });
  const fetch = vi.fn(async (url: string, init?: RequestInit) => {
    if (url === "/api/projects") return Response.json(projects);
    for (const project of projects) {
      const root = "/api/projects/" + project.id;
      if (url === root) return Response.json(project);
      if (url === root + "/pages") return Response.json([page]);
      if (url === root + "/review") return Response.json({
        history: { subject: project.id, revisions: (project.id === "alpha" ? [1] : [1, 2]).map((number) => revision(project.id, number)), diffs: [], audits: [], confirmations: [], signatures: [] },
        gates: [{ revision: 1, gate: "ready", unchecked: [] }],
      });
      if (url === root + "/comments" || url === root + "/proposals") return Response.json([]);
      if (url === "/api/render?projectId=" + project.id) return Response.json({ available: false });
    }
    if (init?.method === "POST" && (url === "/api/projects/alpha/generate" || url.startsWith("/api/projects/alpha/revisions?"))) return pending;
    return new Response(null, { status: 404 });
  });
  vi.stubGlobal("fetch", fetch);
  return { fetch, complete: async () => { finish(Response.json(revision("alpha", 2))); await pending; } };
}

async function switchToBeta() {
  fireEvent.keyDown(await screen.findByRole("button", { name: "切换项目" }), { key: "Enter" });
  fireEvent.click(await screen.findByRole("menuitem", { name: "工程 beta" }));
  await waitFor(() => expect(screen.getByRole("button", { name: "切换项目" })).toHaveTextContent("工程 beta"));
  await screen.findByRole("tab", { name: "工作簿", selected: true });
}

afterEach(() => {
  cleanup();
  localStorage.clear();
  window.history.replaceState(null, "", "/");
  vi.unstubAllGlobals();
});

it.each(["generate", "return"])("切换项目后，旧项目的 %s 完成不能打开新项目同号修订", async (action) => {
  const { fetch, complete } = serve();
  window.history.replaceState(null, "", "/?project=alpha#/review/1");
  render(<App />);
  if (action === "generate") fireEvent.click(await screen.findByRole("button", { name: "重新生成 SOP" }));
  else fireEvent.change(await screen.findByLabelText("回传工作簿"), { target: { files: [new File(["workbook"], "返修.xlsx")] } });
  expect(fetch.mock.calls.filter(([url, init]) => url.startsWith("/api/projects/alpha/") && init?.method === "POST")).toHaveLength(1);
  await switchToBeta();
  await act(complete);
  expect(window.location.search + window.location.hash).toBe("?project=beta#/operation");
  expect(screen.getByRole("tab", { name: "工作簿", selected: true })).toBeVisible();
});

it("不存在的项目链接不会静默打开列表首项的同号修订", async () => {
  const { fetch } = serve();
  window.history.replaceState(null, "", "/?project=deleted#/review/1");
  render(<App />);
  expect(await screen.findByText("找不到指定项目")).toBeVisible();
  expect(fetch.mock.calls.map(([url]) => url)).not.toContain("/api/projects/alpha");
  expect(screen.queryByRole("link", { name: "下载 XLSX" })).not.toBeInTheDocument();
  fireEvent.click(screen.getByRole("button", { name: "打开工程 alpha" }));
  expect(await screen.findByRole("tab", { name: "工作簿", selected: true })).toBeVisible();
  expect(window.location.search + window.location.hash).toBe("?project=alpha#/operation");
});

it("后退和前进同时还原项目与工作区位置", async () => {
  serve();
  window.history.replaceState(null, "", "/?project=alpha#/review/1");
  render(<App />);
  expect(await screen.findByRole("link", { name: "下载 XLSX" })).toHaveAttribute("href", "/api/projects/alpha/revisions/1/file");
  await switchToBeta();
  window.history.back();
  await waitFor(() => expect(screen.getByRole("link", { name: "下载 XLSX" })).toHaveAttribute("href", "/api/projects/alpha/revisions/1/file"));
  expect(window.location.search + window.location.hash).toBe("?project=alpha#/review/1");
  window.history.forward();
  await waitFor(() => expect(screen.getByRole("button", { name: "切换项目" })).toHaveTextContent("工程 beta"));
  expect(await screen.findByRole("tab", { name: "工作簿", selected: true })).toBeVisible();
});
