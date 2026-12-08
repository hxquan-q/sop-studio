import { cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import { TooltipProvider } from "@/components/ui/tooltip";
import type { FolderState } from "@/model/FolderState";
import type { FolderView } from "@/shell/useFolder";
import { SourceWorkbench } from "./SourceWorkbench";

const date = "2026-01-01T00:00:00Z";
const reference = "样张/参考版式.xlsx";
const ambiguous = "待区分用途.xlsx";
const output = "输出/本项目SOP.xlsx";
const folderState: FolderState = {
  projectId: "fixture", folder: "D:/合成/甲", outputDir: "输出", missing: false, truncated: false,
  import: { kind: "running", jobId: "job-1", stage: "读取 STEP 装配" },
  files: [
    { path: reference, recognized: ["finishedSop"], modified: date, size: 10 },
    { path: ambiguous, recognized: ["bom", "finishedSop"], modified: date, size: 10 },
    { path: output, recognized: ["revision"], modified: date, size: 12 },
  ],
};

function view(state: FolderState = folderState): FolderView {
  return { state, error: "", actionError: "", busy: false, scanning: false, reload: vi.fn(), importNow: vi.fn(),
    assign: vi.fn(), omitReference: vi.fn(),
    intake: { files: [], pending: false, error: "", placed: 0, add: vi.fn(), remove: vi.fn(), submit: vi.fn() } };
}

afterEach(cleanup);

it("shows optional reference independently of the running import and filters only recognized references without writing", () => {
  const folder = view();
  render(<TooltipProvider><SourceWorkbench folder={folder} archived={false} disabled={false} onRelocate={vi.fn()} /></TooltipProvider>);
  const source = within(screen.getByRole("region", { name: "受控原件" }));
  const sample = within(source.getByRole("region", { name: "参考版式原件" }));
  expect(sample.getByText("可选")).toBeVisible();
  expect(sample.getByText("已识别 1 份")).toBeVisible();
  expect(sample.getByText(/不是本项目生成的 SOP/)).toBeVisible();
  expect(source.getByText("读取 STEP 装配")).toBeVisible();
  const browse = sample.getByRole("button", { name: "查看参考版式文件" });
  fireEvent.click(browse);
  expect(source.getByRole("textbox", { name: "按文件名或路径查找" })).toHaveFocus();
  expect(browse).toHaveAttribute("aria-expanded", "true");
  const files = within(source.getByRole("table", { name: "项目文件" }));
  expect(files.getByText(reference)).toBeVisible();
  expect(files.getByRole("button", { name: "指定 " + reference + " 的用途" })).toHaveTextContent("参考版式");
  expect(files.queryByText(ambiguous)).not.toBeInTheDocument();
  expect(files.queryByText(output)).not.toBeInTheDocument();
  expect(folder.assign).not.toHaveBeenCalled();
  expect(folder.importNow).not.toHaveBeenCalled();
});

it("keeps historical disposition separate when the live optional reference is no longer listed", () => {
  const folder = view({ ...folderState, import: { kind: "imported", changed: [] }, files: [] });
  render(<TooltipProvider><SourceWorkbench folder={folder} archived referenceDecision="omittedByEngineer"
    disabled={false} onRelocate={vi.fn()} /></TooltipProvider>);
  const sample = within(screen.getByRole("region", { name: "参考版式原件" }));
  expect(sample.getByText("未识别到参考版式文件")).toBeVisible();
  expect(sample.getByText("上次导入 · 工程师已排除参考")).toBeVisible();
  expect(sample.queryByRole("button", { name: "查看参考版式文件" })).not.toBeInTheDocument();
});
