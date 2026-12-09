import { render, screen } from "@testing-library/react";
import { expect, it } from "vitest";
import { MessageScrollerProvider } from "@/components/ui/message-scroller";
import type { ChatEvent } from "../model/ChatEvent";
import { replay } from "./replay";
import { Thread, type ThreadContext } from "./Thread";

const agent = { kind: "agent", model: { providerId: "p", model: "m" } } as const;
const at = "2026-01-01T00:00:00Z";

function event(seq: number, body: ChatEvent["body"]): ChatEvent {
  return { conversationId: "c1", seq, turnId: "c1-t1", actor: agent, at, body };
}

it("结束的一轮里没有结果的工具调用标为未完成，不算完成", () => {
  const state = replay([
    event(1, { kind: "turnStarted", message: { text: "改 A05", mentions: [], attachments: [] }, mode: "dispatch", model: agent.model }),
    event(2, { kind: "toolCall", callId: "a", tool: "write_page", title: "写 A05 的草稿", input: "{}" }),
    event(3, { kind: "turnFinished", outcome: { kind: "stopped" }, pages: [], cells: 0 }),
  ]);
  const ctx: ThreadContext = {
    state, turns: [], run: async () => true, resend: () => {}, editPlan: () => {}, stop: () => {}, stopping: false,
  };
  const { container } = render(<MessageScrollerProvider><Thread ctx={ctx} /></MessageScrollerProvider>);

  expect(container.querySelector("[data-state-kind]")).toHaveAttribute("data-state-kind", "interrupted");
  expect(screen.getByText("未完成")).toBeInTheDocument();
});

it("模型处理只显示公开状态和时间，不提供可展开的内部内容", () => {
  const input = [
    event(1, { kind: "turnStarted", message: { text: "合成请求", mentions: [], attachments: [] }, mode: "ask", model: agent.model }),
    event(2, { kind: "thought", text: "synthetic-nonpublic-marker" }),
  ];
  const context = (more: ChatEvent[] = []): ThreadContext => ({
    state: replay([...input, ...more]), turns: [], run: async () => true, resend: () => {}, editPlan: () => {}, stop: () => {}, stopping: false,
  });
  const { rerender, container } = render(<MessageScrollerProvider><Thread ctx={context()} /></MessageScrollerProvider>);
  expect(screen.getByRole("status")).toHaveTextContent("模型处理中");
  expect(screen.queryByRole("button", { name: /模型处理|思考/ })).not.toBeInTheDocument();
  expect(container).not.toHaveTextContent("synthetic-nonpublic-marker");

  const reply = { ...event(3, { kind: "reply", text: "合成公开答复" }), at: "2026-01-01T00:00:02Z" };
  rerender(<MessageScrollerProvider><Thread ctx={context([reply])} /></MessageScrollerProvider>);
  expect(screen.getByText("模型处理", { exact: true })).toBeVisible();
  expect(screen.getByText("2 秒", { exact: true })).toBeVisible();
  expect(screen.getByText("合成公开答复")).toBeVisible();
  expect(container).not.toHaveTextContent("synthetic-nonpublic-marker");
});
