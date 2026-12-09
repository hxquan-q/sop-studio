import { cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import { TooltipProvider } from "@/components/ui/tooltip";
import { SourceWorkbench } from "./SourceWorkbench";
import { useSourceIntake } from "../shell/useSourceIntake";
import type { FolderState } from "../model/FolderState";

const state: FolderState = {
  projectId: "fixture", folder: "D:/资料/质量", missing: false, truncated: false, outputDir: "输出",
  files: [], import: { kind: "waiting", missing: ["bom","route","step"], duplicated: [], ambiguous: [] },
};
function Fixture({ error, reload }: { error: string; reload: () => void }) {
  const intake = useSourceIntake(async () => {});
  return <TooltipProvider><SourceWorkbench archived={false} onRelocate={() => {}} disabled={false}
    folder={{ state, error, actionError: "", busy: false, scanning: false, intake, reload,
      assign: () => {}, importNow: () => {}, omitReference: async () => {} }} /></TooltipProvider>;
}
afterEach(cleanup);

it("读失败先提供重读，长原始诊断可按需展开，无截断", () => {
  const reload = vi.fn();
  const reason = "读取目录失败：" + "LongSourceNamePreservingSuffix".repeat(14);
  render(<Fixture error={reason} reload={reload} />);
  const retry = screen.getByRole("button", { name: "重新读取" });
  const details = screen.getByRole("button", { name: "查看错误详情" });
  expect(retry.compareDocumentPosition(details) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
  expect(details).toHaveAttribute("aria-expanded", "false");
  expect(screen.queryByText(reason)).not.toBeInTheDocument();
  fireEvent.click(details);
  expect(details).toHaveAttribute("aria-expanded", "true");
  expect(screen.getByText(reason)).toBeVisible();
  fireEvent.click(retry);
  expect(reload).toHaveBeenCalledOnce();
});

it("简短的读取错误继续直接说明原因，不藏进详情", () => {
  render(<Fixture error="资料目录暂时不可读" reload={() => {}} />);
  expect(within(screen.getByRole("alert")).getByText("资料目录暂时不可读")).toBeVisible();
  expect(screen.queryByRole("button", { name: "查看错误详情" })).not.toBeInTheDocument();
});
