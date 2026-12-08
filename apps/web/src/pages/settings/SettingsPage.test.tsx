import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { beforeEach, expect, it, vi } from "vitest";
import {
  extractLibraryTemplate,
  getLibrary,
  inspectTemplateShapes,
  inspectWorkbookSheets,
} from "../../lib/api";
import type { CompanyLibrary } from "../../model/CompanyLibrary";
import { TemplateExtractForm } from "./TemplateExtractForm";

vi.mock("../../lib/api", async (importOriginal) => {
  const actual = await importOriginal<typeof import("../../lib/api")>();
  return {
    ...actual,
    extractLibraryTemplate: vi.fn(),
    getLibrary: vi.fn(),
    inspectTemplateShapes: vi.fn(),
    inspectWorkbookSheets: vi.fn(),
  };
});

const library = {
  layouts: [{ id: "layout-a", name: "单栏" }],
  standards: [],
  tools: [],
  stepPhrases: [],
  standardParts: [],
  consumables: [],
} as unknown as CompanyLibrary;

beforeEach(() => {
  vi.clearAllMocks();
  vi.mocked(getLibrary).mockResolvedValue(library);
  vi.mocked(inspectWorkbookSheets).mockResolvedValue({ sheets: ["P01-1"] });
  vi.mocked(inspectTemplateShapes).mockResolvedValue({
    required: ["Chk_hsf_yes"],
    missing: ["Chk_hsf_yes"],
    candidates: [{ id: 4, name: "AutoShape 2", cell: "K6", solidFill: true }],
  });
  vi.mocked(extractLibraryTemplate).mockResolvedValue(library);
});

it("把选中的候选形状映射传给模板抽取", async () => {
  render(<TemplateExtractForm />);
  const file = new File(["xlsx"], "source.xlsx", {
    type: "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
  });

  fireEvent.change(await screen.findByLabelText(/参考 SOP 工作簿/), { target: { files: [file] } });
  await waitFor(() => expect(inspectTemplateShapes).toHaveBeenCalledWith(file, "P01-1", "layout-a"));

  fireEvent.change(await screen.findByLabelText("Chk_hsf_yes"), { target: { value: "4" } });
  const submit = screen.getByRole("button", { name: /抽取并更新母版/ });
  await waitFor(() => expect(submit).toBeEnabled());
  fireEvent.click(submit);

  await waitFor(() => expect(extractLibraryTemplate).toHaveBeenCalledWith(
    file,
    "P01-1",
    "layout-a",
    [{ id: 4, target: "Chk_hsf_yes" }],
  ));
});
