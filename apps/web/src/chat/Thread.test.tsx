import { fireEvent, render, screen } from "@testing-library/react";
import { expect, it, vi } from "vitest";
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

it("改动卡链接区分同一工序的不同工作表，只能定位当前对话自己的项目", () => {
  const page: import("../model/Page").Page = {
    id: "sheet-a", operationId: "op", layoutId: "layout", sheetName: "合成首表",
    header: { product: "", operationCode: "010", operationName: "合成装配", hsf: false, esd: false, keyStation: false },
    document: { number: "", templateNo: "", page: 1, pages: 2 }, materials: [], steps: [], notes: [], mutualCheck: [], selfCheck: [],
    technicalRequirements: [], parameters: [], tools: [], overrides: [], panels: [], signoff: {}, callouts: [], history: [],
  };
  const project: import("../model/Project").Project = { id: "p", name: "合成工程", model: "", revision: "", views: [], datums: [],
    substitutions: [], book: [], route: [{ id: "op", code: "010", name: "合成装配", kind: "assembly", keyStation: false,
      noNewMaterial: false, state: { kind: "draft" } }] };
  const write = (pageId: string): import("../model/PageWrite").PageWrite => ({
    id: pageId, projectId: "p", pageId, turnId: "c1-t1", actor: agent, target: { kind: "panel", id: "slot" },
    before: "", after: "", rationale: "合成变更", sources: [], baseVersion: 1, at, state: { kind: "draft" },
  });
  const state = replay([
    event(1, { kind: "turnStarted", message: { text: "合成工序请求", mentions: [], attachments: [] }, mode: "dispatch", model: agent.model }),
    event(2, { kind: "write", write: write("sheet-a") }),
    event(3, { kind: "write", write: write("sheet-b") }),
    event(4, { kind: "turnFinished", outcome: { kind: "completed" }, pages: ["sheet-a", "sheet-b"], cells: 2 }),
  ]);
  const onOpenChangePage = vi.fn();
  const ctx: ThreadContext = {
    onOpenChangePage,
    ws: { projectId: "p", project, pages: [page, { ...page, id: "sheet-b", sheetName: "合成续页" }] },
    cid: "c1", conversationProject: "p", currentPage: "sheet-b", state,
    turns: [{ id: "c1-t1", conversationId: "c1", seq: 1, startedAt: at, finishedAt: at, mode: "dispatch", model: agent.model }],
    run: async () => true, resend: () => {}, editPlan: () => {}, stop: () => {}, stopping: false,
  };
  const { rerender } = render(<MessageScrollerProvider><Thread ctx={ctx} /></MessageScrollerProvider>);
  expect(screen.getByRole("link", { name: /合成首表/ })).toHaveAttribute("href", "#/operation/op/sheet-a");
  const exact = screen.getByRole("link", { name: /合成续页/ });
  expect(exact).toHaveAttribute("href", "#/operation/op/sheet-b");
  expect(exact).toHaveAttribute("aria-current", "page");
  exact.addEventListener("click", (event) => event.preventDefault());
  fireEvent.click(exact, { ctrlKey: true });
  fireEvent.click(exact, { shiftKey: true });
  expect(onOpenChangePage).not.toHaveBeenCalled();
  fireEvent.click(exact);
  expect(onOpenChangePage).toHaveBeenCalledExactlyOnceWith(exact);
  rerender(<MessageScrollerProvider><Thread ctx={{ ...ctx, conversationProject: "other" }} /></MessageScrollerProvider>);
  expect(screen.queryByRole("link", { name: /010/ })).not.toBeInTheDocument();
});
