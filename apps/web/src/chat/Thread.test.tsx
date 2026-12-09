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
    state, turns: [], run: async () => true, resend: () => {}, editPlan: () => {}, stop: () => {}, stopping: false, onNavigate: () => {},
  };
  const { container } = render(<MessageScrollerProvider><Thread ctx={ctx} /></MessageScrollerProvider>);

  expect(container.querySelector("[data-state-kind]")).toHaveAttribute("data-state-kind", "interrupted");
  expect(screen.getByText("未完成")).toBeInTheDocument();
});
