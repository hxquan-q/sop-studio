import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, expect, it } from "vitest";
import { ToolTrace } from "./ToolTrace";
import type { ToolCall } from "./replay";

afterEach(cleanup);

it("工具调用折叠行显示紧凑耗时，展开后显示公开元信息", () => {
  const call: ToolCall = {
    callId: "c1", conversationId: "con", turnId: "t1", tool: "bom", title: "读取物料",
    startedAt: "2026-01-01T00:00:00.000Z", finishedAt: "2026-01-01T00:00:01.250Z",
    outcome: { kind: "ok" }, pages: ["A05"],
  };
  render(<ToolTrace calls={[call]} phase="settled" connected />);
  const row = screen.getByRole("button", { name: /读取物料/ });
  expect(row).toHaveTextContent("1.3s");
  fireEvent.click(row);
  expect(screen.getByText("bom")).toBeVisible();
  expect(screen.getByText("A05")).toBeVisible();
});

it("失败调用只显示通用提示，不暴露服务端原始错误", () => {
  const failed: ToolCall = {
    callId: "failed", conversationId: "con", turnId: "t1", tool: "bom", title: "读取物料",
    startedAt: "2026-01-01T00:00:00.000Z", finishedAt: "2026-01-01T00:00:00.200Z",
    outcome: { kind: "failed", message: "private-server-error" },
  };
  render(<ToolTrace calls={[failed]} phase="settled" connected />);
  const row = screen.getByRole("button", { name: /读取物料/ });
  expect(row).toHaveTextContent("200ms");
  fireEvent.click(row);
  expect(screen.getByText("工具调用未完成，不会自动重试。")).toBeVisible();
  expect(screen.queryByText(/private-/)).toBeNull();
});
