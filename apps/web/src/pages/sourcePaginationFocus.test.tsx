import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, expect, it } from "vitest";
import type { FolderState } from "../model/FolderState";
import { useSourceIntake } from "../shell/useSourceIntake";
import { SourceInventory } from "./SourceInventory";

const state: FolderState = {
  projectId: "fixture", folder: "D:/合成/原件", missing: false, truncated: false, outputDir: "输出",
  files: Array.from({length: 15}, (_, index) => ({
    path: "原件-" + String(index + 1).padStart(2, "0") + ".txt",
    size: 5, modified: "2026-01-01T00:00:00Z", recognized: [],
  })),
  import: { kind: "waiting", missing: ["step", "bom", "route"], duplicated: [], ambiguous: [] },
};
function Fixture() {
  const intake = useSourceIntake(async () => {});
  return <SourceInventory state={state} locked={false} feedback={() => null} queue={() => null}
    folder={{ state, intake, error: "", actionError: "", busy: false, scanning: false,
      reload: () => {}, assign: () => {}, importNow: () => {}, omitReference: async () => {} }} />;
}
afterEach(cleanup);

it("显示最后一批文件后，键盘焦点落在新显示的第一行而不是页面顶部", () => {
  render(<Fixture />);
  fireEvent.click(screen.getByRole("button", { name: /^项目文件/ }));
  const more = screen.getByRole("button", { name: /显示更多文件/ });
  more.focus();
  fireEvent.click(more);
  expect(screen.queryByRole("button", { name: /显示更多文件/ })).not.toBeInTheDocument();
  expect(screen.getByRole("row", { name: /原件-13.txt/ })).toHaveFocus();
  expect(screen.getByText("原件-15.txt")).toBeVisible();
});
