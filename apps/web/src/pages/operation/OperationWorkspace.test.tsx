import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { TooltipProvider } from "@/components/ui/tooltip";
import type { CompanyLibrary } from "../../model/CompanyLibrary";
import type { IngestRecord } from "../../model/IngestRecord";
import type { Page } from "../../model/Page";
import type { Project } from "../../model/Project";
import type { SheetPreview as WorksheetData } from "../../model/SheetPreview";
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
  sources: [], allocations: [], findings: [], bomFields: [], bomSheets: [],
  bom: [{ row: 8, sequence: "1.1", parentSequence: "1", partNo: "P-7", drawingNo: null, name: "盖板", specification: null,
    unit: "件", quantity: null, position: null, keyMaterial: false, qtyProduct: null, remark: null, source }],
  matches: { unmatchedOccurrences: [], lines: [{ row: 8, candidates: [
    { occurrenceId: "instance:03:cover", path: ["总成", "盖板"], component: "盖板", bodyCount: 1, subtreeBodyCount: 1, rank: 1, basis: { kind: "name", name: "盖板" } },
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

it.each([false, true])("已校验的配图只高亮所属图纸，返回纸面仍聚焦原图位（续图：%s）", async (continuation) => {
  const image = "media/0123456789abcdef.png";
  const panel = { ...page.panels[0]!, id: continuation ? "Panel_sheet-2_0p2" : "Panel_sheet-2_1", image };
  const panelFocus = { projectId: project.id, id: panel.id, image };
  const destination = { page: "operation" as const, operationId: page.operationId, pageId: page.id };
  window.history.replaceState(null, "", routeHref({ ...destination, panelFocus }));
  const fetcher = vi.spyOn(globalThis, "fetch");
  const view = (target?: typeof panelFocus) => <TooltipProvider><OperationPage project={project} library={null} review={null}
    pages={[{ ...page, panels: [...page.panels, panel] }]} operationId={page.operationId} pageId={page.id}
    panelFocus={target} assetUrl={url} hideList liveWorksheet /></TooltipProvider>;
  const ui = render(view(panelFocus));

  const inspector = screen.getByRole("complementary", { name: "工序检查器" });
  const paper = within(screen.getByRole("region", { name: "作业指导书纸面" }));
  const focusGroup = continuation ? within(paper.getByRole("group", { name: "图纸页 2" })) : paper;
  expect(focusGroup.getByRole("button", { name: panel.id })).toHaveAttribute("aria-pressed", "true");
  if (continuation) expect(paper.getByRole("group", { name: "图纸页 1" })).not.toContainElement(focusGroup.getByRole("button", { name: panel.id }));
  expect(within(inspector).getByRole("img", { name: "当前工序配图" })).toHaveAttribute("src", url(image));
  fireEvent.click(within(inspector).getByRole("button", { name: "返回纸面" }));
  ui.rerender(view());
  expect(window.location.hash).toBe(routeHref(destination));
  expect(screen.queryByRole("complementary", { name: "工序检查器" })).not.toBeInTheDocument();
  await waitFor(() => expect(focusGroup.getByRole("button", { name: panel.id })).toHaveFocus());
  expect(fetcher).not.toHaveBeenCalled();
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

it("纸面预览分开显示不同图纸页，同图位不重叠且保留相对坐标", () => {
  const first = page.panels[0]!;
  const right = { ...first, id: "Panel_sheet-2_1", rect: { ...first.rect, x: 20 } };
  const continuation = { ...first, id: "Panel_sheet-2_0p2", image: "second.png" };
  render(<SheetPreview page={{ ...page, panels: [first, right, continuation] }} assetUrl={url} />);
  const primary = within(screen.getByRole("group", { name: "图纸页 1" }));
  const extra = within(screen.getByRole("group", { name: "图纸页 2" }));
  expect(primary.queryByRole("button", { name: continuation.id })).not.toBeInTheDocument();
  expect(extra.queryByRole("button", { name: first.id })).not.toBeInTheDocument();
  expect(primary.getByRole("button", { name: right.id })).toHaveStyle({ left: "50%" });
  expect(extra.getByRole("button", { name: continuation.id })).toHaveStyle({ left: "0%", width: "50%" });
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

it("按版式地址选择单格和区域，读取当前值，并通过工作表标签定位跨工序页和续页", () => {
  const table = { firstRow: 2, rows: 2, bottomUp: true, groups: [] };
  const library: CompanyLibrary = {
    standards: [], tools: [], consumables: [], stepPhrases: [], standardParts: [],
    layouts: [{ id: page.layoutId, name: "试验版式", templateFile: "", templateNo: "", orientation: "landscape", paper: "a3",
      map: { grid: { columnsEmu: [400000, 600000, 300000], rowsEmu: [300000, 300000, 300000], maxDigitWidthPx: 7 },
        printArea: "A1:C3", fields: [{ cell: "B1", field: "steps" }], panelSlots: [], checkboxes: [],
        materials: { ...table, groups: [[{ column: "C", attr: "name" }]] }, tools: table, history: table,
        formats: { item: "{n}、{text}", parameter: "", standard: "", templateNo: "", pageOf: "", restatedPartNo: "", asNeeded: "" },
        calloutStyle: { fill: "", line: "", lineWidth: 0, textColor: "", fontSize: 900, bold: false, eastAsianFont: "", latinFont: "" } } }],
  };
  const first = { ...page, id: "sheet-1", sheetName: "装配首页" };
  const other = { ...page, id: "other", sheetName: "准备页", operationId: "prepare" };
  const show = (current: Page) => <TooltipProvider><OperationPage project={project} library={library} review={null}
    pages={[other, first, current]} operationId={page.operationId} pageId={page.id} assetUrl={url} hideList /></TooltipProvider>;
  const view = render(show(page));
  const address = screen.getByLabelText("名称框");
  const value = screen.getByLabelText("编辑栏");
  expect(address).toHaveTextContent("A1");
  fireEvent.click(screen.getByRole("button", { name: "B1" }));
  expect(value).toHaveTextContent("1、对正盖板");
  view.rerender(show({ ...page, steps: ["核对盖板"] }));
  expect(value).toHaveTextContent("1、核对盖板");
  fireEvent.keyDown(screen.getByRole("button", { name: "B1" }), { key: "ArrowDown", shiftKey: true });
  expect(address).toHaveTextContent("B1:B2");
  fireEvent.click(screen.getByRole("button", { name: "C3" }));
  expect(value).toHaveTextContent("盖板");
  expect(screen.getByRole("button", { name: page.panels[0]!.id }).querySelector("img")).toHaveAttribute("src", url("new.png"));
  const tabs = within(screen.getByRole("navigation", { name: "工作表" }));
  expect(tabs.getByRole("link", { name: "准备页" })).toHaveAttribute("href", "#/operation/prepare/other");
  expect(tabs.getByRole("link", { name: "装配首页" })).toHaveAttribute("href", "#/operation/fit%2Ffinish/sheet-1");
  expect(tabs.getByRole("link", { name: page.sheetName })).toHaveAttribute("data-canvas-focus", "sheet:" + page.id);
  fireEvent.click(screen.getByRole("button", { name: "纸面预览" }));
  fireEvent.click(screen.getByRole("button", { name: /核对盖板/ }));
  expect(screen.getByRole("complementary", { name: "工序检查器" })).toBeVisible();
});
it("从物理续页点击同一聊天地址，回主表定位合并格后仍可手动翻页", async () => {
  const { App } = await import("../../App");
  const at = "2026-01-01T00:00:00Z";
  const model = { providerId: "p", model: "local" };
  const actor = { kind: "agent", model };
  const conversation = { id: "con", projectId: project.id, title: "装配", mode: "dispatch", model, createdAt: at, updatedAt: at };
  const bodies = [
    { kind: "turnStarted", mode: "dispatch", model, message: { text: "编辑步骤", mentions: [], attachments: [] } },
    { kind: "write", write: { id: "w", projectId: project.id, pageId: page.id, turnId: "con-t1", actor,
      target: { kind: "text", section: "steps", index: 0 }, before: "", after: "就位", rationale: "", sources: [], baseVersion: 1, at, state: { kind: "draft" } } },
    { kind: "turnFinished", outcome: { kind: "completed" }, pages: [page.id], cells: 1 },
  ];
  const responses: Record<string, unknown> = {
    "/api/projects": [project], "/api/projects/sample": project, "/api/projects/sample/pages": [page],
    "/api/projects/sample/review": { history: { subject: project.id, revisions: [], audits: [], diffs: [], confirmations: [], signatures: [] }, gates: [] },
    "/api/render?projectId=sample": { available: false },
    "/api/library": { layouts: [{ id: page.layoutId, map: { fields: [{ field: "steps", cell: "C2" }], panelSlots: [] } }] },
    "/api/conversations": [conversation], "/api/conversations/con": { conversation, tasks: [],
      turns: [{ id: "con-t1", conversationId: "con", seq: 1, startedAt: at, finishedAt: at, mode: "dispatch", model }] },
    "/api/chat/settings": { providers: [{ id: "p", name: "本地", baseUrl: "", keySet: true,
      models: [{ id: "local", vision: false, contextWindow: 8192, maxOutputTokens: 1024 }] }], subAgents: 1,
      limits: { subAgentsDefault: 1, subAgentsMax: 2, subAgentsMin: 1 } },
    "/api/projects/sample/pages/sheet-2/worksheet": {
      sheet: page.sheetName, area: "A1:D2", orientation: "landscape", merges: ["B2:C2"], shapes: [],
      grid: { columnsEmu: Array(4).fill(400000), rowsEmu: [250000, 300000], maxDigitWidthPx: 7 },
      cells: [{ cell: "A1", text: "模板固定标签" }, { cell: "B2", text: "【草稿】就位" }],
    },
    "/api/projects/sample/pages/sheet-2/worksheet?part=2": {
      sheet: "实体附表", area: "A1:B1", orientation: "landscape", merges: [], shapes: [],
      grid: { columnsEmu: [400000, 400000], rowsEmu: [250000], maxDigitWidthPx: 7 },
      cells: [{ cell: "A1", text: "附表内容" }],
    },
  };
  const fetcher = vi.spyOn(globalThis, "fetch").mockImplementation(async input => {
    const data = responses[String(input)] ?? (/\/(drafts|proposals|comments)$/.test(String(input)) ? [] : undefined);
    return data ? Response.json(data, String(input).includes("/worksheet") ? { headers: { "x-sop-worksheet-parts": "2" } } : undefined)
      : new Response(null, { status: 404 });
  });
  vi.stubGlobal("EventSource", class {
    onmessage?: (event: { data: string }) => void;
    constructor() { queueMicrotask(() => bodies.forEach((body, i) => this.onmessage?.({ data: JSON.stringify({
      body, at, actor, seq: i + 1, conversationId: "con", turnId: "con-t1",
    }) }))); }
    close() {}
  });
  try {
    localStorage.setItem("sop-studio.conversation", "con");
    localStorage.setItem("sop-studio.workbench-mode", "split");
    window.history.replaceState(null, "", "/?project=sample" + routeHref({ page: "operation", operationId: page.operationId, pageId: page.id }));
    render(<App />);
    const link = await screen.findByRole("link", { name: "装配续页!C2" }, { timeout: 6000 });
    const first = await screen.findByRole("button", { name: "A1" });
    expect(first).toHaveTextContent("模板固定标签");
    for (let i = 0; i < 2; i++) {
      fireEvent.click(screen.getByRole("button", { name: "下一张工作表" }));
      expect(await screen.findByRole("article", { name: "作业指导书 · 实体附表" })).toHaveTextContent("附表内容");
      fireEvent.click(link);
      const merged = await screen.findByRole("button", { name: "B2" });
      await waitFor(() => expect(merged).toHaveFocus());
      expect(screen.getByLabelText("名称框")).toHaveTextContent("B2");
      expect(screen.getByLabelText("编辑栏")).toHaveTextContent("【草稿】就位");
      fireEvent.keyDown(merged, { key: "ArrowRight" });
      expect(screen.getByRole("button", { name: "D2" })).toHaveFocus();
    }
    expect(fetcher.mock.calls.every(([, init]) => !init?.method || init.method === "GET")).toBe(true);
  } finally {
    cleanup();
    vi.unstubAllGlobals();
    localStorage.clear();
  }
});

it("Agent 写入后重读真实工作表时保留旧表和选区，不再抢走焦点", async () => {
  const sheet = (text: string) => ({
    sheet: page.sheetName, area: "A1:B1", orientation: "landscape", merges: [], shapes: [],
    grid: { columnsEmu: [400000, 400000], rowsEmu: [250000], maxDigitWidthPx: 7 },
    cells: [{ cell: "A1", text: "标签" }, { cell: "B1", text }],
  });
  let text = "旧值";
  const fetcher = vi.spyOn(globalThis, "fetch").mockImplementation(async () => Response.json(sheet(text)));
  const show = (current: Page) => <TooltipProvider><OperationPage project={project} library={null} review={null}
    pages={[current]} operationId={page.operationId} pageId={page.id} liveWorksheet cell="B1" assetUrl={url} hideList /></TooltipProvider>;
  try {
    const view = render(<><input aria-label="对话输入" />{show(page)}</>);
    const cell = await screen.findByRole("button", { name: "B1" });
    await waitFor(() => expect(cell).toHaveFocus());
    const input = screen.getByLabelText("对话输入");
    input.focus();
    text = "新值";
    view.rerender(<><input aria-label="对话输入" />{show({ ...page, steps: ["新步骤"] })}</>);
    expect(screen.queryByText("正在读取工作表…")).not.toBeInTheDocument();
    await waitFor(() => expect(screen.getByRole("button", { name: "B1" })).toHaveTextContent("新值"));
    expect(screen.getByRole("button", { name: "B1" })).toBe(cell);
    expect(screen.getByLabelText("名称框")).toHaveTextContent("B1");
    expect(input).toHaveFocus();
    expect(fetcher).toHaveBeenCalledTimes(2);
  } finally {
    fetcher.mockRestore();
  }
});

it("翻过物料续页后，只显示并可选择实际图纸工作表里的配图与标注", async () => {
  const main = { ...page.panels[0]!, image: "media/fedcba9876543210.png" };
  const figure = { ...main, id: "Panel_sheet-2_0p2_1of2", image: "media/0123456789abcdef.png" };
  const firstMark = { id: "main-mark", panelId: main.id, text: "主表标注", rect: main.rect, tip: { x: 5, y: 5 } };
  const mark = { ...firstMark, id: "figure-mark", panelId: figure.id, text: "续页标注", tip: { x: 142875, y: 142875 } };
  const omitted = { ...mark, id: "omitted-mark", text: "未写入标注" };
  const current = { ...page, panels: [main, figure], callouts: [firstMark, mark, omitted] };
  const rect = { x: 95250, y: 95250, cx: 190500, cy: 95250 };
  const picture = (name: string, id = 1): WorksheetData["shapes"][number] => ({ id, kind: "picture", name, rect, text: "" });
  const annotation = ({ id, text }: Page["callouts"][number], x = rect.x): WorksheetData["shapes"][number] =>
    ({ id: 3, kind: "shape", name: id, text, rect: { x, y: rect.y, cx: 47625, cy: 47625 } });
  const sheets: [string, WorksheetData["shapes"]][] = [
    ["实际主工作表", [picture(main.id), { ...picture(figure.id, 2), kind: "shape" }, annotation(firstMark)]],
    ["物料工作表", [annotation(firstMark)]],
    ["实际图纸工作表", [picture(figure.id), annotation(mark, 190500)]],
  ];
  const fetcher = vi.spyOn(globalThis, "fetch").mockImplementation(async input => {
    const part = Number(String(input).split("?part=")[1] ?? 1);
    const [sheet, shapes] = sheets[part - 1]!;
    const data: WorksheetData = {
      sheet, area: "A1:B2", orientation: "landscape", merges: [], shapes, cells: [],
      grid: { columnsEmu: [400000, 400000], rowsEmu: [250000, 250000], maxDigitWidthPx: 7 },
    };
    return Response.json(data, { headers: { "x-sop-worksheet-parts": String(sheets.length) } });
  });
  render(<TooltipProvider><OperationPage project={project} library={null} review={null}
    pages={[current]} operationId={page.operationId} pageId={page.id} liveWorksheet assetUrl={url} hideList /></TooltipProvider>);
  const next = () => screen.getByRole("button", { name: "下一张工作表" });
  const sheet = (name: string) => screen.findByRole("article", { name: `作业指导书 · ${name}` });
  const first = within(await sheet("实际主工作表"));
  expect(screen.getByText("实际主工作表")).toBeVisible();
  expect(first.getByRole("button", { name: main.id })).toBeVisible();
  expect(first.getByRole("button", { name: firstMark.text })).toBeVisible();
  expect(first.queryByRole("button", { name: figure.id })).not.toBeInTheDocument();

  fireEvent.click(next());
  const materials = within(await sheet("物料工作表"));
  expect(materials.queryByRole("button", { name: main.id })).not.toBeInTheDocument();
  expect(materials.queryByText(firstMark.text)).not.toBeInTheDocument();
  expect(materials.queryByRole("button", { name: figure.id })).not.toBeInTheDocument();
  fireEvent.click(next());
  const figures = within(await sheet("实际图纸工作表"));
  expect(screen.getByText("实际图纸工作表")).toBeVisible();
  expect(figures.getByRole("button", { name: figure.id }).querySelector("img")).toHaveAttribute("src", url(figure.image));
  expect(figures.queryByRole("button", { name: main.id })).not.toBeInTheDocument();
  expect(figures.queryByText(firstMark.text)).not.toBeInTheDocument();
  expect(figures.queryByText(omitted.text)).not.toBeInTheDocument();
  const callout = figures.getByRole("button", { name: mark.text });
  expect(callout).toHaveStyle({ left: "50%" });
  fireEvent.keyDown(callout, { key: "Enter" });
  expect(callout).toHaveAttribute("aria-pressed", "true");
  expect(screen.getByRole("complementary", { name: "工序检查器" })).toHaveTextContent(mark.text);
  expect(fetcher.mock.calls.map(([input]) => String(input))).toEqual([
    "/api/projects/sample/pages/sheet-2/worksheet",
    "/api/projects/sample/pages/sheet-2/worksheet?part=2",
    "/api/projects/sample/pages/sheet-2/worksheet?part=3",
  ]);
});

it("在同一道工序里翻阅物料续页，物料缩减后回到主表", async () => {
  let count = 2;
  const fetcher = vi.spyOn(globalThis, "fetch").mockImplementation(async input => {
    const continuation = String(input).endsWith("/worksheet?part=2");
    if (continuation && count === 1) return Response.json({ error: "没有该续页" }, { status: 404 });
    return Response.json({
      sheet: continuation ? "物料续页" : page.sheetName, area: "A1:A1", orientation: "landscape",
      merges: [], shapes: [], grid: { columnsEmu: [400000], rowsEmu: [250000], maxDigitWidthPx: 7 },
      cells: [{ cell: "A1", text: continuation ? "第 25 项材料" : "工序主表" }],
    }, { headers: { "x-sop-worksheet-parts": String(count) } });
  });
  const show = (current: Page) => <TooltipProvider><OperationPage project={project} library={null} review={null}
    pages={[current]} operationId={page.operationId} pageId={page.id} liveWorksheet assetUrl={url} hideList /></TooltipProvider>;
  try {
    const view = render(show(page));
    expect(await screen.findByRole("button", { name: "A1" })).toHaveTextContent("工序主表");
    expect(screen.getByRole("button", { name: "上一张工作表" })).toBeDisabled();
    fireEvent.click(screen.getByRole("button", { name: "下一张工作表" }));
    expect(await screen.findByRole("button", { name: "A1" })).toHaveTextContent("第 25 项材料");
    expect(screen.getByRole("button", { name: "下一张工作表" })).toBeDisabled();
    expect(screen.getByRole("article", { name: "作业指导书 · 物料续页" })).toBeInTheDocument();
    count = 1;
    view.rerender(show({ ...page, materials: [] }));
    await waitFor(() => expect(screen.getByRole("button", { name: "A1" })).toHaveTextContent("工序主表"));
    expect(screen.queryByRole("navigation", { name: "工序工作表分页" })).not.toBeInTheDocument();
  } finally {
    fetcher.mockRestore();
  }
});
