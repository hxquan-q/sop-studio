import { fireEvent, render, screen, within } from "@testing-library/react";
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

it("只在同项目、同轮有真实生成回执及归档时显示可定位的工作簿", () => {
  const id = "0123456789abcdef";
  const second = "abcdef0123456789";
  const unrelated = "1234567890abcdef";
  const foreign = "9876543210abcdef";
  const wrongSeat = "aaaaaaaaaaaaaaaa";
  const csv = "fedcba9876543210";
  const unbound = "bbbbbbbbbbbbbbbb";
  const truncated = "cccccccccccccccc";
  function call(callId: string, title = "生成修订", tool = "generate"): ChatEvent["body"] {
    return { kind: "toolCall", callId, tool, title, input: "{}" };
  }
  function result(callId: string, revision: number, outcome: import("../model/ToolOutcome").ToolOutcome = { kind: "ok" }): ChatEvent["body"] {
    return { kind: "toolResult", callId, outcome, output: JSON.stringify({ revision, blocking: 0, review: 0, verified: [] }), pages: [] };
  }
  const bodies: ChatEvent["body"][] = [
    { kind: "turnStarted", message: { text: "生成两份回执", mentions: [], attachments: [] }, mode: "dispatch", model: agent.model },
    call(id), result(id, 2), call(second), result(second, 3),
    call(unrelated, "generate"), result(unrelated, 4),
    call(foreign), result(foreign, 5),
    call(wrongSeat), result(wrongSeat, 6),
    call(csv), result(csv, 7, { kind: "blocked", reason: "合成拒绝" }),
    call(unbound), result(unbound, 8),
    call(truncated), { kind: "toolResult", callId: truncated, outcome: { kind: "ok" }, output: "{\"revision\":9", pages: [] },
    { kind: "reply", text: "仅在回复里说修订 R10" },
    { kind: "turnFinished", outcome: { kind: "completed" }, pages: [], cells: 0 },
  ];
  const state = replay(bodies.map((body, index) => {
    const source = event(index + 1, body);
    if (body.kind === "toolResult" && body.callId === foreign) return { ...source, turnId: "not-this-turn" };
    if (body.kind === "toolResult" && body.callId === wrongSeat) return { ...source, actor: { kind: "subAgent", agentId: "other-seat" } };
    return source;
  }));
  const revision = (number: number, origin: import("../model/RevisionOrigin").RevisionOrigin = { kind: "generated" }) => ({
    number, origin, createdAt: at, file: { path: "revision.xlsx", sha256: "a".repeat(64), size: 100 },
  });
  const ws: import("./labels").Workspace = { projectId: "p", pages: [],
    project: { id: "p", name: "合成工程", model: "", revision: "", views: [], datums: [], substitutions: [], book: [], route: [] } };
  const current: ThreadContext = {
    ws, cid: "c1", conversationProject: "p", state, turns: [{ id: "c1-t1", conversationId: "c1", seq: 1, startedAt: at,
      finishedAt: at, mode: "dispatch", model: agent.model }],
    revisions: [2, 3, 4, 5, 6, 7, 9, 10].map((number) => revision(number)),
    run: async () => true, resend: () => {}, editPlan: () => {}, stop: () => {}, stopping: false,
  };
  const view = (ctx: ThreadContext) => <MessageScrollerProvider><Thread ctx={ctx} /></MessageScrollerProvider>;
  const { rerender } = render(view(current));
  expect(screen.getByRole("link", { name: "查看修订 R2 · 合成工程" })).toHaveAttribute("href", "/?project=p#/review/2");
  expect(screen.getByRole("link", { name: "查看修订 R3 · 合成工程" })).toHaveAttribute("href", "/?project=p#/review/3");
  expect(screen.getAllByRole("link", { name: /^查看修订/ })).toHaveLength(2);
  expect(screen.getAllByText("历史归档", { exact: true })).toHaveLength(2);
  rerender(view({ ...current, revisions: [revision(2), revision(3)] }));
  expect(screen.getByText("最新归档", { exact: true })).toBeVisible();
  rerender(view({ ...current, revisions: [revision(2), revision(3, { kind: "excelReturn", fileName: "回收.xlsx" })] }));
  expect(screen.queryByRole("link", { name: "查看修订 R3 · 合成工程" })).not.toBeInTheDocument();
  rerender(view({ ...current, conversationProject: "other" }));
  expect(screen.queryByRole("region", { name: "本轮工作簿" })).not.toBeInTheDocument();
  rerender(view({ ...current, turns: [] }));
  expect(screen.queryByRole("region", { name: "本轮工作簿" })).not.toBeInTheDocument();
});

it("单次工具调用的文字状态从真实回执变化，调用成功不把出图作业当成完成", () => {
  const initial = [
    event(1, { kind: "turnStarted", message: { text: "安排配图", mentions: [], attachments: [] }, mode: "dispatch", model: agent.model }),
    event(2, { kind: "toolCall", callId: "c", tool: "render", title: "安排合成配图", input: "{}" }),
  ];
  const ctx = (tail: ChatEvent[] = []): ThreadContext => ({
    state: replay([...initial, ...tail]), turns: [], run: async () => true, resend: () => {}, editPlan: () => {}, stop: () => {}, stopping: false,
  });
  const view = (context: ThreadContext) => <MessageScrollerProvider><Thread ctx={context} /></MessageScrollerProvider>;
  const { rerender } = render(view(ctx()));
  expect(screen.getByRole("button", { name: /安排合成配图.*调用中/ })).toBeVisible();
  rerender(view(ctx([
    event(3, { kind: "toolResult", callId: "c", outcome: { kind: "ok" }, output: "", pages: [] }),
    event(4, { kind: "job", jobId: "render-synthetic", title: "合成配图作业", done: 0, total: 1, state: { kind: "running" } }),
  ])));
  expect(screen.getByRole("button", { name: /安排合成配图.*调用成功/ })).toBeVisible();
  expect(screen.getByRole("progressbar", { name: "合成配图作业" })).toHaveAttribute("aria-valuenow", "0");
  expect(screen.getByRole("button", { name: "取消合成配图作业" })).toBeVisible();

  rerender(view(ctx([
    event(3, { kind: "toolResult", callId: "c", outcome: { kind: "blocked", reason: "仍待人工确认" }, output: "", pages: [] }),
  ])));
  const blocked = screen.getByRole("button", { name: /安排合成配图.*已阻止/ });
  expect(within(blocked).getByText("已阻止")).toBeVisible();
  expect(screen.getByText("仍待人工确认")).toBeVisible();
});

it("同名工具的按钮各自描述真实原因，展开折叠不会改变归属", () => {
  const state = replay([
    event(1, { kind: "turnStarted", message: { text: "核对工艺清单", mentions: [], attachments: [] }, mode: "dispatch", model: agent.model }),
    event(2, { kind: "toolCall", callId: "left", title: "读取工艺清单", tool: "bom", input: "{}" }),
    event(3, { kind: "toolResult", callId: "left", outcome: { kind: "blocked", reason: "缺少工位范围" }, output: "", pages: [] }),
    event(4, { kind: "toolCall", callId: "right", title: "读取工艺清单", tool: "bom", input: "{}" }),
    event(5, { kind: "toolResult", callId: "right", outcome: { kind: "blocked", reason: "尚未确认资料" }, output: "", pages: [] }),
  ]);
  const ctx: ThreadContext = { state, turns: [], run: async () => true, resend: () => {}, editPlan: () => {}, stop: () => {}, stopping: false };
  render(<MessageScrollerProvider><Thread ctx={ctx} /></MessageScrollerProvider>);
  const [first, second] = screen.getAllByRole("button", { name: /读取工艺清单.*已阻止/ });
  expect(first).toHaveAccessibleDescription("缺少工位范围");
  expect(second).toHaveAccessibleDescription("尚未确认资料");
  expect(first?.getAttribute("aria-describedby")).not.toBe(second?.getAttribute("aria-describedby"));
  fireEvent.click(first!);
  expect(first).toHaveAttribute("aria-expanded", "true");
  expect(second).toHaveAttribute("aria-expanded", "false");
  fireEvent.click(first!);
  expect(first).toHaveAccessibleDescription("缺少工位范围");
  expect(second).toHaveAccessibleDescription("尚未确认资料");
});
