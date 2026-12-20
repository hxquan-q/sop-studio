import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import type { LedgerTask } from "../model/LedgerTask";
import { TodoStatusBar } from "./TodoStatusBar";

afterEach(cleanup);

const task = (id: string, title: string, state: LedgerTask["state"], operationIds: string[] = []): LedgerTask => ({
  id, conversationId: "c1", title, doneWhen: "", step: "draft", dependsOn: [], state, operationIds,
});

it("单行显示进度和当前任务，点开显示进度条和完整任务列表", async () => {
  const onNavigate = vi.fn();
  const run = vi.fn(async () => true);
  const tasks = [
    task("t1", "整理 BOM", { kind: "done" }),
    task("t2", "写 A05 的草稿", { kind: "inProgress" }, ["op-a05"]),
    task("t3", "检查配图", { kind: "todo" }),
  ];
  render(<TodoStatusBar tasks={tasks} cid="c1" run={run} onNavigate={onNavigate} />);

  const trigger = screen.getByRole("button", { name: "任务进度 1/3 · 写 A05 的草稿" });
  expect(trigger).toHaveTextContent("1/3");
  expect(trigger).toHaveTextContent("写 A05 的草稿");
  expect(trigger.querySelector(".tool-call-shimmer-text")).not.toBeNull();
  expect(screen.queryByRole("progressbar")).not.toBeInTheDocument();

  fireEvent.click(trigger);
  expect(await screen.findByRole("progressbar", { name: "任务进度" })).toHaveAttribute("aria-valuenow", "33");
  expect(screen.getByText("检查配图")).toBeVisible();
  expect(screen.getByText("整理 BOM")).toBeVisible();

  fireEvent.click(screen.getByRole("button", { name: "定位 写 A05 的草稿" }));
  expect(onNavigate).toHaveBeenCalledExactlyOnceWith({ page: "operation", operationId: "op-a05" });
});

it("全部完成时显示完成状态，不再闪烁", () => {
  render(<TodoStatusBar tasks={[task("t1", "整理 BOM", { kind: "done" }), task("t2", "生成修订", { kind: "done" })]}
    run={async () => true} onNavigate={() => {}} />);
  const trigger = screen.getByRole("button", { name: "任务进度 2/2 · 全部完成" });
  expect(trigger).toHaveTextContent("2/2");
  expect(trigger).toHaveTextContent("全部完成");
  expect(trigger.querySelector(".tool-call-shimmer-text")).toBeNull();
});

it("被等待或受阻的任务显示为当前任务", () => {
  render(<TodoStatusBar tasks={[task("t1", "读取资料", { kind: "done" }), task("t2", "确认工序", { kind: "blocked", reason: "缺 BOM" })]}
    run={async () => true} onNavigate={() => {}} />);
  expect(screen.getByRole("button", { name: "任务进度 1/2 · 确认工序" })).toBeVisible();
});

it("没有任务时不渲染", () => {
  const { container } = render(<TodoStatusBar tasks={[]} run={async () => true} onNavigate={() => {}} />);
  expect(container).toBeEmptyDOMElement();
});
