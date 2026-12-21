import { cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import { MessageQueue, type QueuedMessage } from "./MessageQueue";

afterEach(cleanup);

const item = (id: string, text: string): QueuedMessage => ({
  id, text, message: { text, mentions: [], attachments: [] }, mode: "dispatch", model: { providerId: "p", model: "m" },
});

function props(items: QueuedMessage[], pausedReason?: string) {
  return {
    items, pausedReason,
    onMove: vi.fn(), onSendNow: vi.fn(), onEdit: vi.fn(), onRemove: vi.fn(), onResume: vi.fn(), onClear: vi.fn(),
  };
}

it("列出待发消息，支持移动、立即插话、编辑和删除", () => {
  const handlers = props([item("q1", "先改 A05"), item("q2", "再生成修订")]);
  render(<MessageQueue {...handlers} />);
  expect(screen.getByRole("region", { name: "待发队列" })).toHaveTextContent("待发队列 · 2");
  const rows = within(screen.getByRole("region", { name: "待发队列" })).getAllByRole("listitem");
  expect(rows).toHaveLength(2);
  expect(rows[0]).toHaveTextContent("先改 A05");

  expect(within(rows[0]!).getByRole("button", { name: "上移" })).toBeDisabled();
  expect(within(rows[1]!).getByRole("button", { name: "下移" })).toBeDisabled();
  fireEvent.click(within(rows[0]!).getByRole("button", { name: "下移" }));
  expect(handlers.onMove).toHaveBeenCalledExactlyOnceWith("q1", 1);
  fireEvent.click(within(rows[1]!).getByRole("button", { name: "上移" }));
  expect(handlers.onMove).toHaveBeenLastCalledWith("q2", -1);

  fireEvent.click(within(rows[0]!).getByRole("button", { name: "立即插话" }));
  expect(handlers.onSendNow).toHaveBeenCalledExactlyOnceWith("q1");
  fireEvent.click(within(rows[1]!).getByRole("button", { name: "编辑" }));
  expect(handlers.onEdit).toHaveBeenCalledExactlyOnceWith("q2");
  fireEvent.click(within(rows[0]!).getByRole("button", { name: "删除" }));
  expect(handlers.onRemove).toHaveBeenCalledExactlyOnceWith("q1");
});

it("暂停时显示暂停条，可继续发送或清空", () => {
  const handlers = props([item("q1", "先改 A05")], "本轮已停止");
  render(<MessageQueue {...handlers} />);
  expect(screen.getByRole("status")).toHaveTextContent("队列已暂停");
  expect(screen.getByRole("status")).toHaveAttribute("title", "本轮已停止");
  fireEvent.click(screen.getByRole("button", { name: "继续发送" }));
  expect(handlers.onResume).toHaveBeenCalledOnce();
  fireEvent.click(screen.getByRole("button", { name: "清空" }));
  expect(handlers.onClear).toHaveBeenCalledOnce();
});

it("没有待发消息时不渲染", () => {
  const { container } = render(<MessageQueue {...props([])} />);
  expect(container).toBeEmptyDOMElement();
});
