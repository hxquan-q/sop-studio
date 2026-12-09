import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import { TooltipProvider } from "@/components/ui/tooltip";
import { SourceWorkbench } from "./SourceWorkbench";
import { useSourceIntake } from "../shell/useSourceIntake";
import type { FolderState } from "../model/FolderState";

const ready: FolderState = {
  projectId: "fixture", folder: "D:/资料/质量", missing: false, truncated: false, outputDir: "输出",
  files: [], import: { kind: "waiting", missing: ["route", "bom", "step"], duplicated: [], ambiguous: [] },
};
const unreadableDrawing: FolderState = {
  ...ready, files: [{
    path: "新装配图.igs", modified: "2026-01-01T00:00:00Z", size: 12, recognized: [],
  }],
};

function Fixture({ state, error = "", reload = () => {} }: { state: FolderState; error?: string; reload?: () => void }) {
  const intake = useSourceIntake(async () => {});
  return <TooltipProvider><SourceWorkbench archived={false} onRelocate={() => {}} disabled={false}
    folder={{ state, error, actionError: "", busy: false, scanning: false, intake, reload, assign: () => {}, importNow: () => {}, omitReference: async () => {} }} />
  </TooltipProvider>;
}

afterEach(cleanup);

it("核验后的空目录在折叠列表前解释怎样开始", () => {
  render(<Fixture state={ready} />);
  expect(screen.getByText("还没有导入原件")).toBeVisible();
  expect(screen.getByText(/添加 STEP 图纸或实例清单/)).toBeVisible();
  expect(screen.getByRole("button", { name: "添加原件" })).toBeEnabled();
  expect(screen.queryByText("还没识别到装配图纸")).not.toBeInTheDocument();
});

it("有文件但缺可识别的图纸时，能打开现有文件核对", () => {
  render(<Fixture state={unreadableDrawing} />);
  expect(screen.getByText("还没识别到装配图纸")).toBeVisible();
  expect(screen.queryByText("还没有导入原件")).not.toBeInTheDocument();
  fireEvent.click(screen.getByRole("button", { name: "查看现有文件" }));
  expect(screen.getByText("新装配图.igs")).toBeVisible();
  expect(screen.getByRole("textbox", { name: "按文件名或路径查找" })).toHaveFocus();
});

it("读取失败不把上次的空目录说成本次核验结果", () => {
  const reload = vi.fn();
  render(<Fixture state={ready} error="目录暂时不可读" reload={reload} />);
  expect(screen.getByText("状态未核验")).toBeVisible();
  expect(screen.getByText("目录暂时不可读")).toBeVisible();
  expect(screen.queryByText("还没有导入原件")).not.toBeInTheDocument();
  fireEvent.click(screen.getByRole("button", { name: "重新读取" }));
  expect(reload).toHaveBeenCalledOnce();
});
