import { cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, expect, it } from "vitest";
import { ToolBatch } from "./ToolBatch";

afterEach(cleanup);

it("失败默认可见，关闭后标题仍给出失败和成功数量", () => {
  render(<ToolBatch title="合成工具" states={["done", "failed"]}><p>合成失败原因</p></ToolBatch>);
  const button = screen.getByRole("button", { name: /合成工具/ });
  expect(button).toHaveAttribute("aria-expanded", "true");
  expect(within(button).getByText("1 失败")).toBeVisible();
  expect(within(button).getByText("1 成功")).toBeVisible();
  expect(screen.getByText("合成失败原因")).toBeVisible();
  fireEvent.click(button);
  expect(button).toHaveAttribute("aria-expanded", "false");
  expect(within(button).getByText("1 失败")).toBeVisible();
});

it("成功组保持折叠；执行回执和中断不覆盖工程师设置的展开状态", () => {
  const { rerender } = render(<ToolBatch title="合成工具" states={["done", "done"]}><p>合成输出</p></ToolBatch>);
  const button = screen.getByRole("button", { name: /合成工具/ });
  expect(button).toHaveAttribute("aria-expanded", "false");
  expect(within(button).getByText("2 成功")).toBeVisible();
  rerender(<ToolBatch title="合成工具" states={["done", "running"]}><p>合成输出</p></ToolBatch>);
  expect(within(button).getByText("1 运行中")).toBeVisible();
  fireEvent.click(button);
  expect(button).toHaveAttribute("aria-expanded", "true");
  fireEvent.click(button);
  rerender(<ToolBatch title="合成工具" states={["done", "interrupted"]}><p>合成输出</p></ToolBatch>);
  expect(button).toHaveAttribute("aria-expanded", "false");
  expect(within(button).getByText("1 未完成")).toBeVisible();
});
