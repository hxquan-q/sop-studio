import { cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import { TooltipProvider } from "@/components/ui/tooltip";
import type { FolderState } from "../model/FolderState";
import type { FolderView } from "../shell/useFolder";
import { SourceWorkbench } from "./SourceWorkbench";

afterEach(cleanup);

const waiting: Extract<FolderState["import"], { kind: "waiting" }> = {
  kind: "waiting", missing: [], duplicated: [], ambiguous: [],
};
const state: FolderState = {
  projectId: "fixture", folder: "/fixture", outputDir: "输出", missing: false, truncated: false,
  files: [
    { path: "合成图.step", recognized: ["step"], size: 1, modified: "2026-01-01T00:00:00Z" },
    { path: "BOM.xlsx", recognized: ["bom"], size: 1, modified: "2026-01-01T00:00:00Z" },
    { path: "工艺路线.xlsx", recognized: ["route"], size: 1, modified: "2026-01-01T00:00:00Z" },
  ],
  import: waiting,
};

function folder(overrides: Partial<FolderView> = {}): FolderView {
  return {
    state, scanning: false, busy: false, error: "", actionError: "",
    reload: vi.fn(), importNow: vi.fn(), assign: vi.fn(), omitReference: vi.fn(async () => {}),
    intake: { files: [], pending: false, placed: 0, error: "", add: vi.fn(), remove: vi.fn(), submit: vi.fn() },
    ...overrides,
  };
}

function workbench(view: FolderView) {
  return <TooltipProvider><SourceWorkbench
    folder={view} archived={false} onRelocate={vi.fn()} disabled={false}
  /></TooltipProvider>;
}

it("分开提示待核对、缺件、扫描未列全、尚未导入，并在读错时不冒充已核验", () => {
  const view = folder();
  const { rerender } = render(workbench({ ...view, state: { ...state, import: { ...waiting, ambiguous: ["待指认.xlsx"], missing: ["route"] } } }));
  const region = within(screen.getByRole("region", { name: "受控原件" }));
  expect(region.getByText("先核对原件")).toBeVisible();
  expect(region.queryByText("原件已识别 · 尚未导入")).not.toBeInTheDocument();
  rerender(workbench({ ...view, state: { ...state, import: { ...waiting, missing: ["route"] } } }));
  expect(region.getByText("缺少原件 · 1 项")).toBeVisible();
  rerender(workbench({ ...view, state: { ...state, truncated: true } }));
  expect(region.getByText("扫描未列全")).toBeVisible();
  rerender(workbench(view));
  expect(region.getByText("原件已识别 · 尚未导入")).toBeVisible();
  expect(region.queryByText("已导入")).not.toBeInTheDocument();
  expect(region.queryByRole("button", { name: /开始导入|重新导入/ })).not.toBeInTheDocument();
  rerender(workbench({ ...view, error: "暂时读不到文件" }));
  expect(region.getByText("状态未核验")).toBeVisible();
  expect(region.queryByText("原件已识别 · 尚未导入")).not.toBeInTheDocument();
});

it("键盘扫描期间保留同一触发点，但只触发一次读取，不调用导入", () => {
  const view = folder();
  const { rerender } = render(workbench(view));
  const button = screen.getByRole("button", { name: "重新扫描项目文件" });
  button.focus();
  fireEvent.click(button);
  rerender(workbench({ ...view, scanning: true }));
  expect(button).toHaveFocus();
  expect(button).toHaveAttribute("aria-disabled", "true");
  expect(button).not.toHaveAttribute("disabled");
  fireEvent.click(button);
  rerender(workbench({ ...view, state: { ...state, import: { kind: "running", jobId: "job", stage: "读取合成图" } } }));
  expect(button).toHaveFocus();
  fireEvent.click(button);
  rerender(workbench({ ...view, state: { ...state, import: { kind: "imported", changed: [] } } }));
  expect(button).toHaveFocus();
  expect(button).not.toHaveAttribute("aria-disabled");
  expect(view.reload).toHaveBeenCalledOnce();
  expect(view.importNow).not.toHaveBeenCalled();
});

it("展开项目文件后可按原件类别胶囊筛选并再次点击清除", () => {
  render(workbench(folder()));
  fireEvent.click(screen.getByRole("button", { name: /^项目文件/ }));
  const filterGroup = screen.getByRole("group", { name: "按原件类别筛选" });
  const bomPill = within(filterGroup).getByRole("button", { name: "生产 BOM" });
  const table = within(screen.getByRole("table", { name: "项目文件" }));
  fireEvent.click(bomPill);
  expect(bomPill).toHaveAttribute("aria-pressed", "true");
  expect(table.getByText("BOM.xlsx")).toBeVisible();
  expect(table.queryByText("合成图.step")).not.toBeInTheDocument();

  fireEvent.click(bomPill);
  expect(bomPill).toHaveAttribute("aria-pressed", "false");
  expect(table.getByText("合成图.step")).toBeVisible();
});

