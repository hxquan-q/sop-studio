import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import type { Page } from "../../model/Page";
import type { SheetMap } from "../../model/SheetMap";
import { Worksheet } from "./Worksheet";

const page: Page = {
  id: "sheet-1", operationId: "op", sheetName: "装配首页", layoutId: "layout",
  header: { product: "样件", operationCode: "30", operationName: "压装盖板", hsf: false, esd: false, keyStation: true },
  standard: "压装盖板",
  materials: [], steps: [], mutualCheck: [], selfCheck: [], notes: [], technicalRequirements: [],
  parameters: [], tools: [], panels: [], callouts: [], overrides: [], signoff: {},
  history: [], document: { number: "DOC-1", templateNo: "", page: 1, pages: 1 },
};
const table = { firstRow: 1, rows: 1, bottomUp: false, groups: [] };
const map: SheetMap = {
  grid: { columnsEmu: [400000, 600000, 300000], rowsEmu: [300000, 300000], maxDigitWidthPx: 7 },
  printArea: "A1:C2",
  fields: [
    { cell: "A1", field: "product" },
    { cell: "B1", field: "operationName" },
    { cell: "A2", field: "operationCode" },
    { cell: "B2", field: "standard" },
  ],
  materials: table, tools: table, history: table, checkboxes: [], panelSlots: [],
  formats: {
    item: "{n}、{text}", parameter: "{name}：\n{value}{unit}", standard: "{standard}", templateNo: "{templateNo}",
    pageOf: "{page}/{pages}", restatedPartNo: "【{fromOperation}】", asNeeded: "适量",
  },
  calloutStyle: { fill: "", line: "", lineWidth: 0, textColor: "", fontSize: 900, bold: false, eastAsianFont: "", latinFont: "" },
};
const area = { c1: 0, r1: 1, c2: 2, r2: 2 };
const originalClipboard = Object.getOwnPropertyDescriptor(navigator, "clipboard");

function stubClipboard() {
  const writeText = vi.fn(async (_text: string) => {});
  Object.defineProperty(navigator, "clipboard", { configurable: true, value: { writeText } });
  return writeText;
}

afterEach(() => {
  cleanup();
  if (originalClipboard) Object.defineProperty(navigator, "clipboard", originalClipboard);
  else Reflect.deleteProperty(navigator, "clipboard");
  vi.restoreAllMocks();
});

it("缩放按钮改变百分比与行列尺寸，重置回 100%", () => {
  const view = render(<Worksheet page={page} map={map} area={area} />);
  const grid = view.container.querySelector<HTMLElement>('[style*="grid-template-columns"]')!;
  const columns = () => grid.style.gridTemplateColumns.split(" ").slice(1).map(parseFloat);
  const rows = () => grid.style.gridTemplateRows.split(" ").slice(1).map(parseFloat);
  const initialColumns = columns();
  const initialRows = rows();
  const reset = screen.getByRole("button", { name: "重置缩放" });
  expect(reset).toHaveTextContent("100%");

  fireEvent.click(screen.getByRole("button", { name: "放大工作表" }));
  expect(reset).toHaveTextContent("125%");
  expect(columns()[0]).toBeGreaterThan(initialColumns[0]!);
  expect(rows()[0]).toBeGreaterThan(initialRows[0]!);

  fireEvent.click(screen.getByRole("button", { name: "缩小工作表" }));
  expect(reset).toHaveTextContent("100%");
  fireEvent.click(screen.getByRole("button", { name: "缩小工作表" }));
  expect(reset).toHaveTextContent("90%");
  expect(columns()[0]).toBeLessThan(initialColumns[0]!);

  fireEvent.click(reset);
  expect(reset).toHaveTextContent("100%");
  expect(columns()).toEqual(initialColumns);
  expect(rows()).toEqual(initialRows);
});

it("工作表内查找定位匹配格，显示计数并在上下一处之间循环", () => {
  render(<Worksheet page={page} map={map} area={area} />);
  fireEvent.click(screen.getByRole("button", { name: "查找单元格" }));
  const input = screen.getByRole("textbox", { name: "查找单元格" });
  fireEvent.change(input, { target: { value: "盖板" } });
  expect(screen.getByText("1/2")).toBeInTheDocument();
  expect(screen.getByLabelText("名称框")).toHaveTextContent("B1");

  fireEvent.click(screen.getByRole("button", { name: "下一处" }));
  expect(screen.getByText("2/2")).toBeInTheDocument();
  expect(screen.getByLabelText("名称框")).toHaveTextContent("B2");

  fireEvent.click(screen.getByRole("button", { name: "上一处" }));
  expect(screen.getByText("1/2")).toBeInTheDocument();
  expect(screen.getByLabelText("名称框")).toHaveTextContent("B1");

  fireEvent.click(screen.getByRole("button", { name: "关闭查找" }));
  expect(screen.queryByRole("textbox", { name: "查找单元格" })).not.toBeInTheDocument();
  fireEvent.keyDown(screen.getByRole("article", { name: `作业指导书 · ${page.sheetName}` }), { key: "f", ctrlKey: true });
  expect(screen.getByRole("textbox", { name: "查找单元格" })).toBeInTheDocument();
});

it("复制单格、Shift 选区与 Ctrl+C 选中文本，多格输出制表符分隔", async () => {
  const writeText = stubClipboard();
  render(<Worksheet page={page} map={map} area={area} />);
  const copy = screen.getByRole("button", { name: "复制选区内容" });
  expect(copy).toBeEnabled();
  await act(async () => { fireEvent.click(copy); });
  expect(writeText).toHaveBeenLastCalledWith("样件");

  fireEvent.click(screen.getByRole("button", { name: "A1" }));
  fireEvent.keyDown(screen.getByRole("button", { name: "A1" }), { key: "ArrowRight", shiftKey: true });
  expect(screen.getByLabelText("名称框")).toHaveTextContent("A1:B1");
  await act(async () => { fireEvent.click(copy); });
  expect(writeText).toHaveBeenLastCalledWith("样件\t压装盖板");

  fireEvent.click(screen.getByRole("button", { name: "C2" }));
  expect(copy).toBeDisabled();

  const b2 = screen.getByRole("button", { name: "B2" });
  fireEvent.click(b2);
  await act(async () => { fireEvent.keyDown(b2, { key: "c", ctrlKey: true }); });
  expect(writeText).toHaveBeenLastCalledWith("压装盖板");
});

it("多张物理工作表支持直接点击页码切换并标识主表与续页", async () => {
  const { LiveWorksheet } = await import("./Worksheet");
  const previewFor = (sheet: string, text: string) => ({
    sheet, area: "A1:B1", orientation: "landscape", merges: [], shapes: [],
    grid: { columnsEmu: [400000, 400000], rowsEmu: [250000], maxDigitWidthPx: 7 },
    cells: [{ cell: "A1", text }],
  });
  vi.spyOn(globalThis, "fetch").mockImplementation(async (input) => {
    const url = String(input);
    const body = url.includes("part=3") ? previewFor("装配续页-3", "第三张")
      : url.includes("part=2") ? previewFor("装配续页-2", "第二张")
      : previewFor("装配首页", "第一张");
    return Response.json(body, { headers: { "x-sop-worksheet-parts": "3" } });
  });
  render(<LiveWorksheet projectId="p1" page={page} />);
  expect(await screen.findByRole("article", { name: "作业指导书 · 装配首页" })).toHaveTextContent("第一张");
  expect(screen.getByText("主表")).toBeVisible();

  fireEvent.click(screen.getByRole("button", { name: "第 3 张工作表" }));
  expect(await screen.findByRole("article", { name: "作业指导书 · 装配续页-3" })).toHaveTextContent("第三张");
  expect(screen.getByText("续页 2")).toBeVisible();
  expect(screen.getByRole("button", { name: "第 3 张工作表" })).toHaveAttribute("aria-current", "page");
});

