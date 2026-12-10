import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import { App } from "../../App";
import type { Comment } from "../../model/Comment";
import type { Page } from "../../model/Page";
import type { Project } from "../../model/Project";

const project: Project = {
  id: "project", name: "装配项目", model: "", revision: "", book: [], views: [], datums: [], substitutions: [],
  route: [{ id: "op", code: "01", name: "装配", kind: "assembly", keyStation: false,
    noNewMaterial: false, state: { kind: "draft" } }],
};

function sheet(id: string, name: string, step: string, n: number): Page {
  return {
    id, operationId: "op", sheetName: name, layoutId: "layout",
    header: { product: "", operationCode: "01", operationName: "装配", hsf: false, esd: false, keyStation: false },
    materials: [], steps: [step], mutualCheck: [], selfCheck: [], notes: [], technicalRequirements: [],
    parameters: [], tools: [], panels: [], callouts: [], overrides: [], signoff: {}, history: [],
    document: { number: "", templateNo: "", page: n, pages: 2 },
  };
}

const pages = [sheet("first", "首页", "准备部件", 1), sheet("second", "续页", "复核外观", 2)];
const comment: Comment = {
  id: "comment", pageId: "second", projectId: project.id, pageVersion: 1, state: "open",
  target: { kind: "page" }, createdAt: "2026-01-01T00:00:00Z",
  thread: [{ actor: { kind: "engineer" }, at: "2026-01-01T00:00:00Z", body: { kind: "note", text: "请复核此页", pages: [] } }],
};

function worksheet(page: Page) {
  return { sheet: page.sheetName, area: "A1:A1", orientation: "landscape", merges: [], shapes: [],
    grid: { columnsEmu: [900000], rowsEmu: [300000], maxDigitWidthPx: 7 }, cells: [{ cell: "A1", text: page.steps[0] }] };
}

function serveProject() {
  const responses: Record<string, unknown> = {
    "/api/projects": [project],
    "/api/library": { layouts: [{ id: "layout", map: { panelSlots: [] } }] },
    "/api/projects/project": project,
    "/api/projects/project/pages": pages,
    "/api/projects/project/review": {
      history: {
        subject: project.id,
        revisions: [{ number: 1, origin: { kind: "generated" }, file: { path: "r/1.xlsx", sha256: "aa", size: 1 },
          createdAt: "2026-01-01T00:00:00Z" }],
        diffs: [], audits: [], confirmations: [], signatures: [],
      },
      gates: [{ revision: 1, gate: "openComments", unchecked: [] }],
    },
    "/api/projects/project/comments": [comment],
    "/api/projects/project/proposals": [],
    "/api/projects/project/pages/first/drafts": [],
    "/api/projects/project/pages/second/drafts": [],
    "/api/projects/project/pages/first/worksheet": worksheet(pages[0]!),
    "/api/projects/project/pages/second/worksheet": worksheet(pages[1]!),
    "/api/render?projectId=project": { available: false },
  };
  vi.stubGlobal("fetch", vi.fn(async (url: string) => url in responses
    ? Response.json(responses[url])
    : new Response(null, { status: 404 })));
}

afterEach(() => {
  cleanup();
  localStorage.clear();
  window.history.replaceState(null, "", "/");
  vi.unstubAllGlobals();
});

it("从签审评论打开同一工序的续页，切换工作表后可用后退返回", async () => {
  serveProject();
  localStorage.setItem("sop-studio.canvas-open", "1");
  window.history.replaceState(null, "", "/?project=project#/review");
  render(<App />);

  fireEvent.click(await screen.findByRole("link", { name: "续页" }));
  await waitFor(() => expect(screen.getByLabelText("编辑栏")).toHaveTextContent("复核外观"));
  const sheets = screen.getByRole("navigation", { name: "工作表" });
  expect(within(sheets).getByRole("link", { name: /续页/ })).toHaveAttribute("aria-current", "page");
  fireEvent.click(within(sheets).getByRole("link", { name: "首页" }));
  await waitFor(() => expect(screen.getByLabelText("编辑栏")).toHaveTextContent("准备部件"));
  window.history.back();
  await waitFor(() => expect(screen.getByLabelText("编辑栏")).toHaveTextContent("复核外观"));
});

it("直接打开续页地址会展开画布，不依赖之前的展开状态", async () => {
  serveProject();
  window.history.replaceState(null, "", "/?project=project#/operation/op/second");
  render(<App />);
  await waitFor(() => expect(screen.getByLabelText("编辑栏")).toHaveTextContent("复核外观"));
});

it("失效的页地址不静默显示另一张页；仍可主动打开工序首页", async () => {
  serveProject();
  window.history.replaceState(null, "", "/?project=project#/operation/op/deleted");
  render(<App />);
  fireEvent.click(await screen.findByRole("link", { name: "查看工序" }));
  await waitFor(() => expect(screen.getByLabelText("编辑栏")).toHaveTextContent("准备部件"));
  expect(window.location.hash).toBe("#/operation/op");
});
