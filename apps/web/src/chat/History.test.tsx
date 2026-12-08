import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import { TooltipProvider } from "@/components/ui/tooltip";
import type { Conversation } from "../model/Conversation";
import { History, type HistoryGroup } from "./History";

const at = "2026-01-01T00:00:00.000Z";
const current: Conversation = { id: "c", title: "当前的合成对话", mode: "dispatch", model: { providerId: "synthetic", model: "local" }, createdAt: at, updatedAt: at };
const other: Conversation = { ...current, id: "other", title: "另一个空对话" };
const groups: HistoryGroup[] = [{ id: "p", name: "合成项目", items: [current, other] }];

function fixture() {
  const onOpen = vi.fn();
  const onDelete = vi.fn();
  render(<TooltipProvider><History groups={groups} current={current.id} onOpen={onOpen} onDelete={onDelete} error="" /></TooltipProvider>);
  const open = () => fireEvent.click(screen.getByRole("button", { name: "对话历史" }));
  open();
  return { open, onOpen, onDelete };
}
afterEach(cleanup);

it("再次选择当前对话只关闭列表，不重建会话或清理本地草稿", () => {
  const { onOpen, onDelete } = fixture();
  const row = screen.getByRole("button", { name: /^当前的合成对话/ });
  expect(row).toHaveAttribute("aria-current", "true");
  expect(row).toHaveTextContent("当前对话");
  fireEvent.click(row);
  expect(screen.queryByRole("navigation", { name: "对话列表" })).not.toBeInTheDocument();
  expect(onOpen).not.toHaveBeenCalled();
  expect(onDelete).not.toHaveBeenCalled();
});

it("真正的会话切换和独立删除操作仍保留原回调", () => {
  const { open, onOpen, onDelete } = fixture();
  fireEvent.click(screen.getByRole("button", { name: /^另一个空对话/ }));
  expect(onOpen).toHaveBeenCalledExactlyOnceWith(other.id);
  open();
  fireEvent.click(screen.getByRole("button", { name: /删除对话 当前的合成对话/ }));
  expect(onDelete).toHaveBeenCalledExactlyOnceWith(current.id);
  expect(onOpen).toHaveBeenCalledTimes(1);
});
