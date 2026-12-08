import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { beforeEach, expect, it, vi } from "vitest";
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

beforeEach(() => {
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
