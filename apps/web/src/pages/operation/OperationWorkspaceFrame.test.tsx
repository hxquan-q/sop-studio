import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { TooltipProvider } from "@/components/ui/tooltip";
import type { Page } from "../../model/Page";
import type { Project } from "../../model/Project";
import { OperationPage } from "./OperationPage";

const project: Project = {
  id: "fixture", name: "合成项目", model: "", revision: "", views: [], datums: [], substitutions: [],
  book: [],
  route: [{ id: "operation", code: "010", name: "核对装配", kind: "assembly", keyStation: false,
    noNewMaterial: false, state: { kind: "draft" } }],
};
const page: Page = {
  id: "first", operationId: "operation", layoutId: "layout", sheetName: "首表",
  header: { product: "", operationCode: "010", operationName: "核对装配", hsf: false, esd: false, keyStation: false },
  document: { number: "", templateNo: "", page: 1, pages: 2 },
  panels: [], materials: [], steps: ["检查装配方向"], mutualCheck: [], selfCheck: [], notes: [],
  technicalRequirements: [], parameters: [], tools: [], signoff: {}, callouts: [], overrides: [], history: [],
};

const originalScrollIntoView = Object.getOwnPropertyDescriptor(HTMLElement.prototype, "scrollIntoView");

beforeEach(() => {
  Object.defineProperty(HTMLElement.prototype, "scrollIntoView", { configurable: true, value: vi.fn() });
});

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
  if (originalScrollIntoView) {
    Object.defineProperty(HTMLElement.prototype, "scrollIntoView", originalScrollIntoView);
  } else {
    Reflect.deleteProperty(HTMLElement.prototype, "scrollIntoView");
  }
});

it("keeps the operation navigation and continuation tabs outside the focusable paper region", () => {
  render(
    <TooltipProvider>
      <OperationPage project={project} library={null} review={null} operationId="operation" pageId="first"
        pages={[page, { ...page, id: "second", sheetName: "续页", document: { ...page.document, page: 2 } }]} />
    </TooltipProvider>,
  );
  const paper = screen.getByRole("region", { name: "作业指导书纸面" });
  expect(within(paper).getByText("检查装配方向")).toBeInTheDocument();
  expect(paper).not.toContainElement(screen.getByRole("navigation", { name: "工序" }));
  expect(paper).not.toContainElement(screen.getByRole("link", { name: "首表", current: "page" }));
  expect(screen.getByRole("link", { name: "续页", current: false })).toBeInTheDocument();
  paper.focus();
  expect(paper).toHaveFocus();
});

it("does not put a different sheet into the workspace for an explicitly missing page", () => {
  render(
    <TooltipProvider>
      <OperationPage project={project} library={null} review={null} operationId="operation" pageId="missing"
        pages={[page]} />
    </TooltipProvider>,
  );
  expect(screen.queryByRole("region", { name: "作业指导书纸面" })).not.toBeInTheDocument();
  expect(screen.getByText("找不到这张工序页")).toBeInTheDocument();
  expect(screen.getByRole("link", { name: "查看工序" })).toHaveAttribute("href", "#/operation/operation");
});

it("restores the field focus and paper position after closing the compact inspector", async () => {
  const visible = [new DOMRect(0, 0, 390, 200)] as unknown as DOMRectList;
  const hidden = [] as unknown as DOMRectList;
  const rects = vi.spyOn(HTMLElement.prototype, "getClientRects").mockImplementation(function (this: HTMLElement) {
    return this.classList.contains("@max-[54rem]/opmain:hidden") ? hidden : visible;
  });
  try {
    render(
      <TooltipProvider>
        <OperationPage project={project} library={null} review={null} operationId="operation" pageId="first"
          pages={[page]} hideList />
      </TooltipProvider>,
    );
    const paper = screen.getByRole("region", { name: "作业指导书纸面" });
    const field = within(paper).getByRole("button", { name: /检查装配方向/ });
    field.focus();
    paper.scrollTop = 72;
    fireEvent.keyDown(field, { key: "Enter" });
    const detail = screen.getByRole("complementary", { name: "工序检查器" });
    expect(detail).toHaveFocus();
    paper.scrollTop = 0;

    fireEvent.keyDown(detail, { key: "Escape" });
    await waitFor(() => expect(field).toHaveFocus());
    expect(paper.scrollTop).toBe(72);
  } finally {
    rects.mockRestore();
  }
});

it("keeps a model-only entry without image slots, starts one prepare only on activation, and restores its trigger", async () => {
  let completed!: (response: Response) => void;
  const inFlight = new Promise<Response>((resolve) => { completed = resolve; });
  const fetch = vi.fn(async (_url: string, init?: RequestInit) => init?.method === "POST" ? inFlight
    : Response.json({ step: "a".repeat(64), model: null, session: "closed", job: null }));
  vi.stubGlobal("fetch", fetch);
  const start = vi.fn(async () => undefined);
  render(<TooltipProvider>
    <OperationPage project={project} library={null} review={null} operationId="operation" pageId="first" pages={[page]}
      authoring={{ ingest: { sources: [], bom: [], bomFields: [], bomSheets: [], matches: { lines: [], unmatchedOccurrences: [] }, allocations: [], findings: [] },
        save: vi.fn(async () => undefined), locked: false }}
      render={{ busy: false, job: undefined, jobForPage: () => undefined, pollError: "", resume: vi.fn(), start }} />
  </TooltipProvider>);
  const model = screen.getByRole("button", { name: "三维模型" });
  expect(screen.queryByRole("button", { name: "生成工序图" })).not.toBeInTheDocument();
  expect(fetch).not.toHaveBeenCalled();
  fireEvent.click(model);
  const dialog = screen.getByRole("dialog", { name: "工序三维模型" });
  const open = await within(dialog).findByRole("button", { name: "打开三维模型" });
  expect(fetch.mock.calls).toHaveLength(1);
  expect(fetch.mock.calls[0]?.[1]?.method).toBeUndefined();
  open.focus();
  fireEvent.click(open);
  expect(open).toHaveAttribute("aria-disabled", "true");
  fireEvent.click(open);
  expect(fetch.mock.calls.filter(([, init]) => init?.method === "POST")).toHaveLength(1);
  expect(fetch).toHaveBeenLastCalledWith("/api/projects/fixture/viewer", { method: "POST", cache: "no-store" });
  expect(start).not.toHaveBeenCalled();
  completed(Response.json({ id: "viewer", projectId: "fixture", state: { kind: "failed", reason: "构建失败" } }, { status: 200 }));
  expect(await within(dialog).findByText("构建失败")).toBeInTheDocument();
  expect(open).toHaveFocus();
  fireEvent.click(within(dialog).getByRole("button", { name: "返回纸面" }));
  await waitFor(() => expect(model).toHaveFocus());
});
