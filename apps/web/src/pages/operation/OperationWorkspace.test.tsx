import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { TooltipProvider } from "@/components/ui/tooltip";
import type { IngestRecord } from "../../model/IngestRecord";
import type { Page } from "../../model/Page";
import type { Project } from "../../model/Project";
import { routeHref } from "../../lib/route";
import { OperationPage } from "./OperationPage";
import { RenderForm } from "./RenderForm";
import { SheetPreview } from "./SheetPreview";
import { PreviewProvider } from "./preview";
import type { DraftCell } from "./drafts";

const project: Project = {
  id: "sample", name: "样件", model: "", revision: "", book: [], views: [], datums: [], substitutions: [],
  route: [
    { id: "prepare", code: "10", name: "准备", kind: "assembly", keyStation: false, noNewMaterial: false, state: { kind: "draft" } },
    { id: "fit/finish", code: "30", name: "压装盖板", kind: "assembly", keyStation: true, noNewMaterial: false, state: { kind: "draft" } },
  ],
};
const source = { kind: "bom", reference: "BOM!A8" } as const;
const page: Page = {
  id: "sheet-2", operationId: "fit/finish", sheetName: "装配续页", layoutId: "layout",
  header: { product: "样件", operationCode: "30", operationName: "压装盖板", hsf: false, esd: false, keyStation: true },
  materials: [{ seq: 1, partNo: "P-7", name: "盖板", role: { kind: "direct" }, qtyPage: { kind: "count", value: 1 },
    sources: [source], occurrences: [] }],
  steps: ["对正盖板"], mutualCheck: [], selfCheck: [], notes: [], technicalRequirements: [], parameters: [], tools: [],
  panels: [{ id: "Panel_sheet-2_0", rect: { x: 0, y: 0, cx: 20, cy: 30 }, viewId: "view", image: "new.png" }],
  callouts: [], overrides: [], signoff: {}, history: [], document: { number: "DOC-1", templateNo: "", page: 2, pages: 2 },
};
const ingest: IngestRecord = {
  sources: [], allocations: [], findings: [],
  bom: [{ row: 8, sequence: "1.1", parentSequence: "1", partNo: "P-7", drawingNo: null, name: "盖板", specification: null,
    unit: "件", quantity: null, position: null, keyMaterial: false, qtyProduct: null, source }],
  matches: { unmatchedOccurrences: [], lines: [{ row: 8, candidates: [
    { occurrenceId: "instance:03:cover", path: ["总成", "盖板"], bodyCount: 1, rank: 1, basis: { kind: "name", name: "盖板" } },
  ] }] },
};
const url = (path: string) => `/files/${path}`;
const scrollIntoView = HTMLElement.prototype.scrollIntoView;
beforeEach(() => { HTMLElement.prototype.scrollIntoView = vi.fn(); });
afterEach(() => {
  cleanup();
  HTMLElement.prototype.scrollIntoView = scrollIntoView;
  window.history.replaceState(null, "", "/");
  vi.restoreAllMocks();
});

function workspace() {
  return render(<TooltipProvider><OperationPage project={project} library={null} pages={[page]} review={null}
    operationId={page.operationId} pageId={page.id} assetUrl={url} hideList /></TooltipProvider>);
}

it("从任意宽度的工序栏搜索跳转，重选当前工序不丢失精确续页", async () => {
  window.history.replaceState(null, "", "/#/operation/fit%2Ffinish/sheet-2");
  workspace();
  const finder = screen.getByRole("button", { name: "查找工序" });
  fireEvent.click(finder);
  fireEvent.change(screen.getByRole("combobox", { name: "搜索工序" }), { target: { value: "压装" } });
  fireEvent.click(screen.getByRole("option", { name: /压装盖板/ }));
  expect(window.location.hash).toBe("#/operation/fit%2Ffinish/sheet-2");
  fireEvent.click(finder);
  fireEvent.change(screen.getByRole("combobox", { name: "搜索工序" }), { target: { value: "10" } });
  fireEvent.keyDown(screen.getByRole("combobox", { name: "搜索工序" }), { key: "Enter" });
  await waitFor(() => expect(window.location.hash).toBe("#/operation/prepare"));
});

it("键盘选中纸面字段才打开检查器，返回后焦点回到该格", async () => {
  workspace();
  expect(screen.queryByRole("complementary", { name: "工序检查器" })).not.toBeInTheDocument();
  const cell = screen.getByRole("button", { name: /对正盖板/ });
  cell.focus();
  fireEvent.keyDown(cell, { key: "Enter" });
  const dock = screen.getByRole("complementary", { name: "工序检查器" });
  expect(dock).toHaveFocus();
  expect(within(dock).getByText("对正盖板")).toBeVisible();
  fireEvent.keyDown(dock, { key: "Escape" });
  await waitFor(() => expect(cell).toHaveFocus());
  const inspector = screen.getByRole("button", { name: "检查器" });
  fireEvent.click(inspector);
  expect(screen.getByRole("tab", { name: "页面" })).toHaveAttribute("aria-selected", "true");
  fireEvent.click(screen.getByRole("button", { name: "返回纸面" }));
  await waitFor(() => expect(inspector).toHaveFocus());
});

it("从已校验的 Agent 配图进入时，返回纸面定位同一工作表和图位", async () => {
  const image = "media/0123456789abcdef.png";
  const panel = { ...page.panels[0]!, id: "Panel_sheet-2_1", image };
  const panelFocus = { projectId: project.id, id: panel.id, image };
  const destination = { page: "operation" as const, operationId: page.operationId, pageId: page.id };
  window.history.replaceState(null, "", routeHref({ ...destination, panelFocus }));
  render(<TooltipProvider><OperationPage project={project} library={null} review={null}
    pages={[{ ...page, panels: [...page.panels, panel] }]} operationId={page.operationId} pageId={page.id}
    panelFocus={panelFocus} assetUrl={url} hideList /></TooltipProvider>);

  const inspector = screen.getByRole("complementary", { name: "工序检查器" });
  expect(within(inspector).getByRole("img", { name: "当前工序配图" })).toHaveAttribute("src", url(image));
  fireEvent.click(within(inspector).getByRole("button", { name: "返回纸面" }));
  expect(window.location.hash).toBe(routeHref(destination));
  expect(screen.queryByRole("complementary", { name: "工序检查器" })).not.toBeInTheDocument();
  const target = within(screen.getByRole("region", { name: "作业指导书纸面" })).getByRole("button", { name: panel.id });
  await waitFor(() => expect(target).toHaveFocus());
});

it("纸面目录定位到真实段落，不改变工序路由", async () => {
  window.history.replaceState(null, "", "/#/operation/fit%2Ffinish/sheet-2");
  workspace();
  fireEvent.keyDown(screen.getByRole("button", { name: "定位纸面内容" }), { key: "ArrowDown" });
  fireEvent.click(await screen.findByRole("menuitem", { name: "作业步骤" }));
  await waitFor(() => expect(screen.getByRole("region", { name: "作业步骤" })).toHaveFocus());
  expect(window.location.hash).toBe("#/operation/fit%2Ffinish/sheet-2");
});

it("对比模式把真实原图和草稿图列在工序图下，不改变当前标注位置", () => {
  const cells: DraftCell[] = [{ target: { kind: "panel", id: "Panel_sheet-2_0" }, before: "original.png", after: "new.png",
    rationale: "核对盖板", sources: [], round: 1 }];
  const preview = (compare: boolean) => <PreviewProvider value={{ selected: null, select: () => {}, compare, flagged: [], drafts: cells }}>
    <SheetPreview page={page} assetUrl={url} />
  </PreviewProvider>;
  const view = render(preview(false));
  expect(screen.queryByRole("img", { name: "原图" })).not.toBeInTheDocument();
  view.rerender(preview(true));
  const figures = within(screen.getByRole("region", { name: "工序图" }));
  expect(figures.getByRole("img", { name: "原图" })).toHaveAttribute("src", "/files/original.png");
  expect(figures.getByRole("img", { name: "草稿图" })).toHaveAttribute("src", "/files/new.png");
  expect(figures.getByRole("button", { name: "草稿图 · Panel_sheet-2_0" })).toHaveStyle({ width: "100%", height: "100%" });
});

it("提交局部双面图保留受控实例的完整标识和精确图位，渲染失败可在原表单重试", async () => {
  const start = vi.fn().mockRejectedValueOnce(new Error("内核不可用")).mockResolvedValueOnce(undefined);
  const close = vi.fn();
  render(<TooltipProvider><RenderForm page={page} ingest={ingest} slots={["A4", "F4", "L4"]} start={start} close={close} /></TooltipProvider>);
  fireEvent.change(screen.getByLabelText("装配实例"), { target: { value: "8:instance:03:cover" } });
  fireEvent.change(screen.getByLabelText("观察方向"), { target: { value: "both" } });
  expect(screen.getByLabelText("工作表图位")).toHaveValue("1");
  fireEvent.submit(screen.getByRole("form", { name: "生成工序图" }));
  expect(await screen.findByRole("alert")).toHaveTextContent("内核不可用");
  expect(close).not.toHaveBeenCalled();
  fireEvent.submit(screen.getByRole("form", { name: "生成工序图" }));
  await waitFor(() => expect(close).toHaveBeenCalledOnce());
  expect(start).toHaveBeenLastCalledWith({ purpose: "localAssembly", side: "both", slot: 1, intent: "压装盖板",
    focus: [{ occurrence: "instance:03:cover", label: "盖板" }] });
});

it("已记住姓名也不自动撤回草稿；显式提交只作用于当前页，失败可重试", async () => {
  const { DraftActions } = await import("./DraftActions");
  const { rememberEngineer } = await import("../../lib/chat");
  const done = vi.fn();
  const api = vi.spyOn(globalThis, "fetch").mockResolvedValueOnce(Response.json({ error: "页面已更新" }, { status: 409 }))
    .mockResolvedValueOnce(Response.json([]));
  rememberEngineer("试验工程师");
  render(<DraftActions projectId={project.id} pageId={page.id} operationCode={page.header.operationCode} sheetName={page.sheetName} count={1}
    compare={false} setCompare={() => {}} done={done} />);
  const revert = screen.getByRole("button", { name: "撤回本页" });
  fireEvent.click(revert);
  const first = screen.getByRole("alertdialog", { name: "撤回本页草稿？" });
  expect(within(first).getByLabelText("撤回人姓名")).toHaveValue("试验工程师");
  expect(first).toHaveTextContent(page.header.operationCode);
  expect(within(first).getByText("装配续页", { selector: "dd" })).toBeVisible();
  expect(within(first).getByText("本页待确认草稿", { selector: "dd" })).toBeVisible();
  fireEvent.click(within(first).getByRole("button", { name: "取消" }));
  expect(api).not.toHaveBeenCalled();
  fireEvent.click(revert);
  const dialog = within(screen.getByRole("alertdialog"));
  fireEvent.click(dialog.getByRole("button", { name: "撤回本页草稿" }));
  expect(await dialog.findByRole("alert")).toHaveTextContent("页面已更新");
  expect(done).not.toHaveBeenCalled();
  fireEvent.click(dialog.getByRole("button", { name: "撤回本页草稿" }));
  await waitFor(() => expect(done).toHaveBeenCalledOnce());
  expect(api).toHaveBeenLastCalledWith("/api/projects/sample/pages/sheet-2/drafts/revert",
    expect.objectContaining({ method: "POST", body: JSON.stringify({ by: "试验工程师" }) }));
  localStorage.clear();
});

it("本页配图与另页作业分别显示，生成途径和查询失败不会串页", async () => {
  const { RenderStatus } = await import("./RenderStatus");
  const otherPage = { ...page, id: "some/other", sheetName: "另一工作表", operationId: "prepare" };
  const otherJob = { id: "new", projectId: project.id, pageId: otherPage.id, state: { kind: "running", stage: "准备几何" } } as const;
  const self = { id: "done", projectId: project.id, pageId: page.id, state: { kind: "done", findings: [] } } as const;
  const resume = vi.fn();
  const jobs = { job: otherJob, jobForPage: (id: string) => id === page.id ? { ...self, state: { kind: "done" as const, findings: [] } } : otherJob,
    busy: true, pollError: "", resume, start: vi.fn() };
  const view = render(<RenderStatus pageId={page.id} pages={[page, otherPage]} render={jobs} />);
  expect(screen.getByText("本页出图完成")).toBeVisible();
  expect(screen.getByRole("link", { name: otherPage.sheetName })).toHaveAttribute("href", "#/operation/prepare/some%2Fother");
  view.rerender(<RenderStatus pageId={page.id} pages={[page, otherPage]} render={{ ...jobs, pollError: "服务暂不可用" }} />);
  expect(screen.getByRole("alert")).toHaveTextContent("无法查询出图进度：服务暂不可用");
  expect(screen.queryByText("本页出图完成")).not.toBeInTheDocument();
  fireEvent.click(screen.getByRole("button", { name: "继续查询" }));
  expect(resume).toHaveBeenCalledOnce();
});
