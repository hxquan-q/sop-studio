import { cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, expect, it } from "vitest";
import type { Operation } from "../model/Operation";
import type { Project } from "../model/Project";
import { ProjectPage } from "./ProjectPage";

const project: Project = {
  id: "fixture", name: "合成资料", model: "", revision: "",
  route: [], book: [], views: [], datums: [], substitutions: [],
};
const operation: Operation = {
  id: "assembly", code: "010", name: "装配", kind: "assembly",
  keyStation: false, noNewMaterial: false, state: { kind: "draft" },
};
const inspect: Operation = {
  ...operation, id: "inspect", code: "020", name: "检查", state: { kind: "readyForReview" },
};

afterEach(cleanup);

it("三段无数据时显示各自真实空态，不渲染空表头、进度或假动作", () => {
  render(<ProjectPage project={project} pages={[]} />);
  expect(screen.queryByRole("region", { name: "工序状态" })).not.toBeInTheDocument();

  for (const [tab, status] of [["工序 0", "还没有工序"], ["工作簿 0", "还没有工作表"], ["视图 0", "还没有视图"]] as const) {
    fireEvent.keyDown(screen.getByRole("tab", { name: tab }), { key: "Enter" });
    const panel = screen.getByRole("tabpanel");
    expect(within(panel).getByRole("status")).toHaveTextContent(status);
    expect(within(panel).queryByRole("table")).not.toBeInTheDocument();
    expect(within(panel).queryByRole("button")).not.toBeInTheDocument();
  }
});

it("真实有数据仍保留深链接，刷新后筛选无结果时可清除筛选", () => {
  const { rerender } = render(<ProjectPage project={{ ...project, route: [operation, inspect] }} pages={[]} />);
  fireEvent.click(screen.getByRole("button", { name: /^草稿/ }));
  const panel = screen.getByRole("tabpanel");
  expect(within(panel).getByRole("link", { name: "010" })).toHaveAttribute("href", "#/operation/assembly");
  expect(within(panel).queryByRole("link", { name: "020" })).not.toBeInTheDocument();

  rerender(<ProjectPage project={{ ...project, route: [inspect] }} pages={[]} />);
  expect(within(panel).getByRole("status")).toHaveTextContent("没有符合筛选的工序");
  const reset = within(panel).getByRole("button", { name: "清除筛选" });
  reset.focus();
  fireEvent.click(reset);
  expect(screen.getByRole("button", { name: /^全部/ })).toHaveFocus();
  expect(within(panel).getByRole("link", { name: "020" })).toHaveAttribute("href", "#/operation/inspect");
  expect(within(panel).queryByRole("status")).not.toBeInTheDocument();
});
