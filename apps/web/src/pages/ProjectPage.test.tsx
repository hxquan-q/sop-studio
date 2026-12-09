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
  expect(screen.queryByRole("group", { name: "按工序状态筛选" })).not.toBeInTheDocument();

  for (const [tab, status] of [["工艺路线 0", "暂无工序"], ["工作簿 0", "暂无工作表"], ["视图 0", "无视图"]] as const) {
    fireEvent.keyDown(screen.getByRole("tab", { name: tab }), { key: "Enter" });
    const panel = screen.getByRole("tabpanel");
    expect(within(panel).getByText(status, { exact: true })).toBeVisible();
    expect(within(panel).queryByRole("table")).not.toBeInTheDocument();
    expect(within(panel).queryByRole("button")).not.toBeInTheDocument();
  }
});

it("保留工序链接并在清除无结果的筛选后恢复现有控件的焦点", () => {
  render(<ProjectPage project={{ ...project, route: [operation, inspect] }} pages={[]} />);
  const panel = screen.getByRole("tabpanel");
  const original = within(panel).getByRole("link", { name: /打开工序 010/ });
  expect(original).toHaveAttribute("href", "#/operation/assembly");

  const search = within(panel).getByRole("textbox", { name: "查找工序号或名称" });
  fireEvent.change(search, { target: { value: "不匹配的合成词" } });
  expect(within(panel).getByText("没有匹配的工序", { exact: true })).toBeVisible();
  const reset = within(panel).getByRole("button", { name: "清除筛选" });
  reset.focus();
  fireEvent.click(reset);
  expect(within(panel).getByRole("radio", { name: /^全部/ })).toHaveFocus();
  expect(search).toHaveValue("");
  expect(within(panel).getByRole("link", { name: /打开工序 020/ })).toHaveAttribute("href", "#/operation/inspect");
  expect(within(panel).queryByText("没有匹配的工序")).not.toBeInTheDocument();
});
