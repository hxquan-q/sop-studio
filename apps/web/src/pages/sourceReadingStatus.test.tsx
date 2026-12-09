import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, expect, it } from "vitest";
import type { FolderState } from "../model/FolderState";
import { useSourceIntake } from "../shell/useSourceIntake";
import { SourceInventory } from "./SourceInventory";

const state: FolderState = {
  projectId: "fixture", folder: "D:/合成/原件", missing: false, truncated: false, outputDir: "输出",
  files: [
    { path: "工序.csv", size: 12, modified: "2026-01-01T00:00:00Z", recognized: ["route"] },
    { path: "装配.step", size: 12, modified: "2026-01-01T00:00:00Z", recognized: ["step"] },
  ],
  import: { kind: "waiting", missing: ["bom"], duplicated: [], ambiguous: [] },
};
function Fixture() {
  const intake = useSourceIntake(async () => {});
  const folder = {
    state, intake, error: "", actionError: "", busy: false, scanning: false,
    reload: () => {}, assign: () => {}, importNow: () => {}, omitReference: async () => {},
  };
  return <SourceInventory state={state} folder={folder} locked feedback={() => null} queue={() => null} />;
}
afterEach(cleanup);

it("搜索和清除筛选时，把匹配数量作为完整的实时消息且不抢走输入焦点", () => {
  render(<Fixture />);
  fireEvent.click(screen.getByRole("button", { name: /项目文件/ }));
  const search = screen.getByRole("textbox", { name: "按文件名或路径查找" });
  const status = screen.getByRole("status");
  expect(status).toHaveAttribute("aria-atomic", "true");
  expect(status).toHaveTextContent("匹配 2 个文件，共 2 个。已显示 2 个。");
  search.focus();
  fireEvent.change(search, { target: { value: "不存在的文件" } });
  expect(screen.getByRole("status")).toBe(status);
  expect(status).toHaveTextContent("匹配 0 个文件，共 2 个。已显示 0 个。");
  expect(search).toHaveFocus();
  fireEvent.click(screen.getByRole("button", { name: "清除文件筛选" }));
  expect(screen.getByRole("status")).toBe(status);
  expect(status).toHaveTextContent("匹配 2 个文件，共 2 个。已显示 2 个。");
  expect(search).toHaveFocus();
});
