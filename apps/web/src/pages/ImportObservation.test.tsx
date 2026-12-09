import { cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import { TooltipProvider } from "@/components/ui/tooltip";
import type { FolderState } from "@/model/FolderState";
import type { FolderView } from "@/shell/useFolder";
import { ImportObservation, importDuration } from "./ImportObservation";
import { SourceWorkbench } from "./SourceWorkbench";

const sample: FolderState = {
  projectId: "fixture", folder: "D:/合成资料", outputDir: "输出", missing: false, truncated: false, files: [],
  import: { kind: "running", jobId: "synthetic", stage: "旧阶段文字",
    progress: { phase: "readStepAssembly", elapsedSeconds: 3661, phaseElapsedSeconds: 121 } },
};

function folder(error = "", state = sample): FolderView {
  return { state, error, actionError: "", busy: false, scanning: false, reload: vi.fn(), importNow: vi.fn(), assign: vi.fn(), omitReference: vi.fn(async () => {}),
    intake: { files: [], pending: false, error: "", placed: 0, add: vi.fn(), remove: vi.fn(), submit: vi.fn() } };
}

afterEach(cleanup);

it("shows only application-observed phase and sampled integer times, without estimating completion", () => {
  if (sample.import.kind !== "running") throw new Error("synthetic setup");
  render(<ImportObservation status={sample.import} stale={false} />);
  const panel = within(screen.getByRole("region", { name: "应用观察到的导入状态" }));
  expect(panel.getByRole("status")).toHaveTextContent("读取 STEP 装配");
  expect(panel.getByText("1 小时 1 分 1 秒")).toBeVisible();
  expect(panel.getByText("2 分 1 秒")).toBeVisible();
  expect(panel.getByText(/不代表 CAD 响应或完成进度/)).toBeVisible();
  expect(panel.queryByRole("progressbar")).not.toBeInTheDocument();
  expect(panel.queryByText("旧阶段文字")).not.toBeInTheDocument();
  expect(importDuration(-1)).toBeUndefined();
  expect(importDuration(Number.NaN)).toBeUndefined();
  expect(importDuration(0)).toBe("0 秒");
});

it("keeps the old stage and omits times where running detail is absent", () => {
  render(<ImportObservation status={{ kind: "running", jobId: "legacy", stage: "旧服务阶段" }} stale={false} />);
  expect(screen.getByRole("status")).toHaveTextContent("旧服务阶段");
  expect(screen.queryByText("作业耗时")).not.toBeInTheDocument();
});

it("labels a cached observation as stale, preserves long detail, and returns keyboard focus after a read", () => {
  const long = "合成错误详情。".repeat(60);
  const first = folder(long);
  const workbench = (value: FolderView) => <TooltipProvider><SourceWorkbench folder={value}
    archived={false} disabled={false} onRelocate={vi.fn()} /></TooltipProvider>;
  const { rerender } = render(workbench(first));
  expect(screen.getByText("导入状态待核验")).toBeVisible();
  expect(screen.getByText("上次读取的阶段")).toBeVisible();
  expect(screen.getByRole("alert")).toHaveTextContent("暂时读不到导入状态");
  const detail = screen.getByRole("button", { name: "查看错误详情" });
  expect(detail).toHaveAttribute("aria-expanded", "false");
  fireEvent.click(detail);
  expect(screen.getByText(long)).toBeVisible();
  const retry = screen.getByRole("button", { name: "继续查询" });
  retry.focus();
  fireEvent.click(retry);
  expect(first.reload).toHaveBeenCalledTimes(1);
  expect(first.importNow).not.toHaveBeenCalled();
  rerender(workbench(folder("", { ...sample, import: {
    kind: "running", jobId: "synthetic", stage: "旧阶段", progress: { phase: "prepareRouteAndBom", elapsedSeconds: 3700, phaseElapsedSeconds: 18 },
  } })));
  const panel = within(screen.getByRole("region", { name: "应用观察到的导入状态" }));
  expect(panel.getByRole("status")).toHaveTextContent("整理工艺路线与 BOM");
  expect(screen.getByText("正在导入").closest("[tabindex]")).toHaveFocus();
  expect(screen.queryByRole("alert")).not.toBeInTheDocument();
});
