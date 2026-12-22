import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { TooltipProvider } from "@/components/ui/tooltip";
import { getLayoutDraft, getLibrary, layoutDraftPreview, saveLayoutDraft } from "../../lib/api";
import type { LayoutDraft } from "../../model/LayoutDraft";
import type { SheetPreview } from "../../model/SheetPreview";
import type { TableMap } from "../../model/TableMap";
import { LayoutPage } from "./LayoutPage";

vi.mock("../../lib/api", async (importOriginal) => ({
  ...(await importOriginal<typeof import("../../lib/api")>()),
  getLayoutDraft: vi.fn(),
  getLibrary: vi.fn(),
  layoutDraftPreview: vi.fn(),
  saveLayoutDraft: vi.fn(),
}));

const emptyTable: TableMap = { firstRow: 0, rows: 0, bottomUp: false, groups: [] };

const draft: LayoutDraft = {
  id: "d1",
  fileName: "sample.xlsx",
  source: { path: "drafts/sample.xlsx", sha256: "0", size: 1 },
  sheets: ["S1"],
  sheet: "S1",
  layout: {
    id: "",
    name: "",
    templateFile: "",
    templateNo: "",
    paper: "a3",
    orientation: "landscape",
    map: {
      grid: { maxDigitWidthPx: 7, columnsEmu: [], rowsEmu: [] },
      printArea: "A1:D4",
      fields: [],
      materials: emptyTable,
      tools: emptyTable,
      history: emptyTable,
      checkboxes: [],
      panelSlots: [],
      formats: { item: "", parameter: "", standard: "", templateNo: "", pageOf: "", restatedPartNo: "", asNeeded: "" },
      calloutStyle: {
        fill: "FFFFFF", line: "000000", lineWidth: 12700, textColor: "000000", fontSize: 1000,
        bold: false, eastAsianFont: "", latinFont: "",
      },
    },
  },
  checkboxes: [],
  matches: [],
  createdAt: "2026-01-01T00:00:00Z",
  updatedAt: "2026-01-01T00:00:00Z",
};

const preview: SheetPreview = {
  sheet: "S1",
  orientation: "landscape",
  area: "A1:D4",
  grid: {
    maxDigitWidthPx: 7,
    columnsEmu: Array.from({ length: 4 }, () => 9525 * 64),
    rowsEmu: Array.from({ length: 4 }, () => 9525 * 20),
  },
  merges: ["B2:C2"],
  cells: [{ cell: "B2", text: "装配" }],
  shapes: [],
};

const scrollIntoView = Object.getOwnPropertyDescriptor(HTMLElement.prototype, "scrollIntoView");

afterEach(() => {
  cleanup();
  if (scrollIntoView) Object.defineProperty(HTMLElement.prototype, "scrollIntoView", scrollIntoView);
  else Reflect.deleteProperty(HTMLElement.prototype, "scrollIntoView");
});

beforeEach(() => {
  Object.defineProperty(HTMLElement.prototype, "scrollIntoView", { configurable: true, value: vi.fn() });
  vi.clearAllMocks();
  vi.mocked(getLayoutDraft).mockResolvedValue(draft);
  vi.mocked(getLibrary).mockResolvedValue({ layouts: [], standards: [], tools: [], stepPhrases: [], standardParts: [], consumables: [] });
  vi.mocked(layoutDraftPreview).mockResolvedValue(preview);
  vi.mocked(saveLayoutDraft).mockImplementation(async (_id, update) => ({ ...draft, ...update }));
});

it("指认工序名称后点格，保存的版式里记下这个格；点在合并区里记左上格", async () => {
  const { container } = render(<TooltipProvider><LayoutPage draftId="d1" /></TooltipProvider>);
  fireEvent.click(await screen.findByRole("button", { name: "指认 工序名称" }));
  const merged = await waitFor(() => {
    const cell = container.querySelector('[data-cell="B2"]');
    expect(cell).not.toBeNull();
    return cell!;
  });
  expect(container.querySelector('[data-cell="C2"]')).toBeNull();

  fireEvent.click(merged);

  await waitFor(() => expect(saveLayoutDraft).toHaveBeenCalled(), { timeout: 2000 });
  const [id, update] = vi.mocked(saveLayoutDraft).mock.calls.at(-1)!;
  expect(id).toBe("d1");
  expect(update.layout.map.fields).toContainEqual({ field: "operationName", cell: "B2" });
});

it("版式草稿保存失败时保留编辑内容，重试发送同一工作副本", async () => {
  vi.mocked(saveLayoutDraft).mockRejectedValueOnce(new Error("草稿暂不可写"));
  render(<TooltipProvider><LayoutPage draftId="d1" /></TooltipProvider>);
  const id = await screen.findByRole("textbox", { name: "版式编号" });
  fireEvent.change(id, { target: { value: "synthetic-layout" } });
  expect(await screen.findByRole("alert")).toHaveTextContent("草稿暂不可写");
  expect(id).toHaveValue("synthetic-layout");
  const retry = screen.getByRole("button", { name: "重试保存" });
  retry.focus();
  fireEvent.click(retry);
  fireEvent.click(retry);
  await waitFor(() => expect(screen.queryByRole("button", { name: "重试保存" })).not.toBeInTheDocument());
  expect(screen.getByRole("combobox", { name: "工作表" })).toHaveFocus();
  expect(vi.mocked(saveLayoutDraft).mock.calls).toHaveLength(2);
  expect(vi.mocked(saveLayoutDraft).mock.calls[1]).toEqual(vi.mocked(saveLayoutDraft).mock.calls[0]);
});

it("换表保存失败时不显示旧表为新选择，保留工作簿并允许重试原工作表", async () => {
  const first = { ...draft, sheets: ["S1", "S2"] };
  let active = "S1";
  vi.mocked(getLayoutDraft).mockResolvedValue(first);
  vi.mocked(layoutDraftPreview).mockImplementation(async () => ({ ...preview, sheet: active }));
  vi.mocked(saveLayoutDraft).mockRejectedValueOnce(new Error("工作表不能切换"));
  vi.mocked(saveLayoutDraft).mockImplementation(async (_id, update) => {
    active = update.sheet;
    return { ...first, ...update };
  });
  render(<TooltipProvider><LayoutPage draftId="d1" /></TooltipProvider>);
  expect(await screen.findByRole("group", { name: "工作表 S1" })).toBeInTheDocument();
  const picker = screen.getByRole("combobox", { name: "工作表" });
  fireEvent.keyDown(picker, { key: "Enter" });
  fireEvent.click(await screen.findByRole("option", { name: "S2" }));
  expect(await screen.findByRole("alert")).toHaveTextContent("工作表不能切换");
  expect(screen.queryByRole("group", { name: "工作表 S1" })).not.toBeInTheDocument();
  expect(screen.getByText("工作表尚未切换")).toBeInTheDocument();
  expect(screen.getByText("sample.xlsx")).toBeInTheDocument();
  fireEvent.click(screen.getByRole("button", { name: "重试保存" }));
  expect(await screen.findByRole("group", { name: "工作表 S2" })).toBeInTheDocument();
  expect(vi.mocked(saveLayoutDraft).mock.calls.map(([, update]) => update.sheet)).toEqual(["S2", "S2"]);
});

it("指认状态条显示当前目标并支持 Escape 取消，缩放支持一键重置到 100%", async () => {
  render(<TooltipProvider><LayoutPage draftId="d1" /></TooltipProvider>);
  const pick = await screen.findByRole("button", { name: "指认 工序名称" });
  fireEvent.click(pick);
  expect(screen.getByText("点格指认 · 工序名称")).toBeVisible();
  fireEvent.keyDown(window, { key: "Escape" });
  expect(screen.queryByText("点格指认 · 工序名称")).not.toBeInTheDocument();
  expect(pick).toHaveAttribute("aria-pressed", "false");

  const zoomOut = screen.getByRole("button", { name: "缩小" });
  fireEvent.click(zoomOut);
  expect(screen.getByLabelText("缩放")).toHaveTextContent("50%");
  fireEvent.click(screen.getByRole("button", { name: "重置缩放" }));
  expect(screen.getByLabelText("缩放")).toHaveTextContent("100%");
});

