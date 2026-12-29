import { cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import { MessageScrollerProvider } from "@/components/ui/message-scroller";
import { TooltipProvider } from "@/components/ui/tooltip";
import type { JobState } from "../model/JobState";
import type { ChatEvent } from "../model/ChatEvent";
import { replay } from "./replay";
import { Thread, type ThreadContext } from "./Thread";

afterEach(cleanup);

const agent = { kind: "agent", model: { providerId: "p", model: "m" } } as const;
const at = "2026-01-01T00:00:00Z";

function event(seq: number, body: ChatEvent["body"]): ChatEvent {
  return { conversationId: "c1", seq, turnId: "c1-t1", actor: agent, at, body };
}

function context(state: ThreadContext["state"], overrides: Partial<ThreadContext> = {}): ThreadContext {
  return {
    state, feedAvailable: true, turns: [], run: async () => true, canRecover: false,
    editPlan: () => {}, onStop: () => {}, restoreRequest: () => {}, stopping: false, onNavigate: () => {}, ...overrides,
  };
}

it("结束的一轮里没有结果的工具调用标为未完成，不算完成", () => {
  const state = replay([
    event(1, { kind: "turnStarted", message: { text: "改 A05", mentions: [], attachments: [] }, mode: "dispatch", model: agent.model }),
    event(2, { kind: "toolCall", callId: "a", tool: "write_page", title: "写 A05 的草稿", input: "{}" }),
    event(3, { kind: "turnFinished", outcome: { kind: "stopped" }, pages: [], cells: 0 }),
  ]);
  const ctx = context(state);
  const { container } = render(<MessageScrollerProvider><Thread ctx={ctx} /></MessageScrollerProvider>);

  expect(container.querySelector("[data-state-kind]")).toHaveAttribute("data-state-kind", "unknown");
  expect(screen.getByText("调用无回执")).toBeInTheDocument();
});

it("模型处理只显示公开状态和时间，不提供可展开的内部内容", () => {
  const input = [
    event(1, { kind: "turnStarted", message: { text: "合成请求", mentions: [], attachments: [] }, mode: "ask", model: agent.model }),
    event(2, { kind: "thought", text: "synthetic-nonpublic-marker" }),
  ];
  const view = (more: ChatEvent[] = []) => context(replay([...input, ...more]));
  const { rerender, container } = render(<MessageScrollerProvider><Thread ctx={view()} /></MessageScrollerProvider>);
  expect(screen.getByRole("status")).toHaveTextContent("模型处理中");
  expect(screen.queryByRole("button", { name: /模型处理|思考/ })).not.toBeInTheDocument();
  expect(container).not.toHaveTextContent("synthetic-nonpublic-marker");

  const reply = { ...event(3, { kind: "reply", text: "合成公开答复" }), at: "2026-01-01T00:00:02Z" };
  rerender(<MessageScrollerProvider><Thread ctx={view([reply])} /></MessageScrollerProvider>);
  const thought = screen.getByText("模型处理", { exact: true }).closest("[data-slot=trace-line]");
  expect(thought).toBeVisible();
  expect(thought).toHaveTextContent("2 秒");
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
  const ctx = context(state, {
    onOpenChangePage,
    ws: { projectId: "p", project, pages: [page, { ...page, id: "sheet-b", sheetName: "合成续页" }] },
    cid: "c1", conversationProject: "p", currentPage: "sheet-b",
    turns: [{ id: "c1-t1", conversationId: "c1", seq: 1, startedAt: at, finishedAt: at, mode: "dispatch", model: agent.model }],
  });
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
    return { kind: "toolResult", callId, outcome, output: JSON.stringify({ revision }), pages: [],
      workbook: callId === unbound ? undefined : { projectId: "p", revision, sha256: "a".repeat(64) } };
  }
  const bodies: ChatEvent["body"][] = [
    { kind: "turnStarted", message: { text: "生成两份回执", mentions: [], attachments: [] }, mode: "dispatch", model: agent.model },
    call(id), result(id, 2), call(second), result(second, 3),
    call(unrelated, "读取复审", "review"), result(unrelated, 4),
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
  ws.revisions = [2, 3, 4, 5, 6, 7, 9, 10].map((number) => revision(number));
  const current = context(state, { ws, cid: "c1", conversationProject: "p" });
  const view = (ctx: ThreadContext) => <TooltipProvider><MessageScrollerProvider><Thread ctx={ctx} /></MessageScrollerProvider></TooltipProvider>;
  const { rerender } = render(view(current));
  expect(screen.getByRole("link", { name: "查看修订 R2 · 合成工程" })).toHaveAttribute("href", "/?project=p#/review/2");
  expect(screen.getByRole("link", { name: "查看修订 R3 · 合成工程" })).toHaveAttribute("href", "/?project=p#/review/3");
  expect(screen.getAllByRole("link", { name: /^查看修订/ })).toHaveLength(2);
  expect(screen.getByRole("link", { name: "下载 XLSX · R2 · 合成工程" })).toHaveAttribute("href", "/api/projects/p/revisions/2/file");
  expect(screen.getByRole("link", { name: "下载 XLSX · R3 · 合成工程" })).toHaveAttribute("href", "/api/projects/p/revisions/3/file");
  expect(screen.getAllByText("已归档", { exact: true })).toHaveLength(2);
  const mismatched = revision(3, { kind: "excelReturn", fileName: "回收.xlsx" });
  mismatched.file.sha256 = "b".repeat(64);
  rerender(view({ ...current, ws: { ...ws, revisions: [revision(2), mismatched] } }));
  expect(screen.queryByRole("link", { name: "查看修订 R3 · 合成工程" })).not.toBeInTheDocument();
  expect(screen.queryByRole("link", { name: "下载 XLSX · R3 · 合成工程" })).not.toBeInTheDocument();
  expect(screen.getByText("当前项目中未匹配到此修订的文件摘要")).toBeVisible();
  rerender(view({ ...current, conversationProject: "other" }));
  expect(screen.queryByRole("region", { name: "本轮产物" })).not.toBeInTheDocument();
  rerender(view({ ...current, cid: "other-conversation" }));
  expect(screen.queryByRole("link", { name: /^查看修订/ })).not.toBeInTheDocument();
});

it.each(["render", "cad_bom_export"])("%s 的文字状态从真实回执变化，调用成功不把出图作业当成完成", (tool) => {
  const initial = [
    event(1, { kind: "turnStarted", message: { text: "安排配图", mentions: [], attachments: [] }, mode: "dispatch", model: agent.model }),
    event(2, { kind: "toolCall", callId: "c", tool, title: "安排合成配图", input: "{}" }),
  ];
  const ctx = (tail: ChatEvent[] = []) => context(replay([...initial, ...tail]), { cid: "c1" });
  const view = (context: ThreadContext) => <MessageScrollerProvider><Thread ctx={context} /></MessageScrollerProvider>;
  const { rerender } = render(view(ctx()));
  expect(screen.getByRole("button", { name: /安排合成配图.*调用中/ })).toBeVisible();
  rerender(view(ctx([
    event(3, { kind: "toolResult", callId: "c", outcome: { kind: "ok" }, output: "", pages: [], renderJobId: "render-synthetic" }),
    event(4, { kind: "job", jobId: "render-synthetic", title: "合成配图作业", done: 0, total: 1, state: { kind: "running" } }),
  ])));
  expect(screen.getByRole("button", { name: /安排合成配图.*已入队，等待结果/ })).toBeVisible();
  expect(screen.getByRole("progressbar", { name: "合成配图作业" })).toHaveAttribute("aria-valuenow", "0");
  expect(screen.getByRole("button", { name: "取消合成配图作业" })).toBeVisible();

  rerender(view(ctx([
    event(3, { kind: "toolResult", callId: "c", outcome: { kind: "blocked", reason: "仍待人工确认" }, output: "", pages: [] }),
  ])));
  const returned = screen.getByRole("button", { name: /安排合成配图.*已退回/ });
  expect(within(returned).getByText("已退回")).not.toHaveClass("text-warning");
  expect(returned).not.toHaveAccessibleDescription();
  fireEvent.click(returned);
  expect(screen.getByText("Studio 未执行，原因已交给 Agent。")).toBeVisible();
  expect(screen.queryByText("仍待人工确认")).not.toBeInTheDocument();
});

it("只有 Studio 的结构化出图拒绝显示选件原因，未关联问题不能定位或提交", () => {
  const reason = "出图前需要确认 CAD 实例。请在 Agent 的选件提问中选择。";
  const call = (callId: string, tool = "render"): ChatEvent["body"] =>
    ({ kind: "toolCall", callId, tool, title: tool === "render" ? "提交工序出图" : "读取物料", input: "synthetic-private-marker" });
  const receipt = (callId: string, typed: boolean): ChatEvent["body"] => ({ kind: "toolResult", callId,
    outcome: { kind: "blocked", reason, ...(typed ? { code: "cadSelectionRequired" as const } : {}) },
    output: "synthetic-private-marker", pages: [],
  });
  const state = replay([
    event(1, { kind: "turnStarted", mode: "dispatch", model: agent.model, message: { text: "合成出图请求", mentions: [], attachments: [] } }),
    event(2, call("typed")), event(3, receipt("typed", true)),
    event(4, call("legacy")), event(5, receipt("legacy", false)),
    event(6, call("unrelated", "bom")), event(7, receipt("unrelated", true)),
    event(8, { kind: "turnFinished", outcome: { kind: "completed" }, cells: 0, pages: [] }),
  ]);
  const { container } = render(<MessageScrollerProvider><Thread ctx={context(state, { cid: "c1" })} /></MessageScrollerProvider>);
  const trace = within(within(container).getByRole("group", { name: "工具调用" }));
  const row = trace.getByRole("button", { name: /提交工序出图.*需先选件/ });
  expect(row).toHaveAttribute("aria-expanded", "false");
  expect(row).toHaveAccessibleDescription("出图焦点尚无有效确认；先核对工程师指认的 STEP 实例。");
  expect(trace.getByText("需先选件 1")).toBeVisible();
  expect(trace.getByText("已退回 2")).toBeVisible();
  expect(trace.getByRole("button", { name: /提交工序出图.*已退回/ })).not.toHaveAccessibleDescription();
  expect(trace.getByRole("button", { name: /读取物料.*已退回/ })).toBeVisible();
  expect(trace.queryByRole("link")).toBeNull();
  expect(trace.queryByRole("button", { name: /定位|重试/ })).toBeNull();
  expect(trace.queryByText(reason)).toBeNull();
  expect(trace.queryByText("synthetic-private-marker")).toBeNull();
});

it("同名的退回调用各自展开，不暴露输入、输出或原始原因", () => {
  const state = replay([
    event(1, { kind: "turnStarted", message: { text: "核对工艺清单", mentions: [], attachments: [] }, mode: "dispatch", model: agent.model }),
    event(2, { kind: "toolCall", callId: "left", title: "读取工艺清单", tool: "bom", input: "{}" }),
    event(3, { kind: "toolResult", callId: "left", outcome: { kind: "blocked", reason: "缺少工位范围" }, output: "", pages: [] }),
    event(4, { kind: "toolCall", callId: "right", title: "读取工艺清单", tool: "bom", input: "{}" }),
    event(5, { kind: "toolResult", callId: "right", outcome: { kind: "blocked", reason: "尚未确认资料" }, output: "", pages: [] }),
  ]);
  const ctx = context(state);
  render(<MessageScrollerProvider><Thread ctx={ctx} /></MessageScrollerProvider>);
  const [first, second] = screen.getAllByRole("button", { name: /读取工艺清单.*已退回/ });
  expect(screen.queryByText(/缺少工位范围|尚未确认资料/)).not.toBeInTheDocument();
  fireEvent.click(first!);
  expect(first).toHaveAttribute("aria-expanded", "true");
  expect(second).toHaveAttribute("aria-expanded", "false");
  expect(screen.getAllByText("Studio 未执行，原因已交给 Agent。")).toHaveLength(1);
  expect(screen.queryByText(/缺少工位范围|尚未确认资料/)).not.toBeInTheDocument();
});

it("选件只链接同工程中的精确续页，从公开实例路径取选项名称", () => {
  const state = replay([
    event(1, { kind: "turnStarted", mode: "dispatch", model: agent.model,
      message: { text: "核对合成配图", mentions: [], attachments: [] } }),
    { ...event(2, { kind: "ask", questionId: "q1", prompt: "合成工程师选件", findings: [],
      options: [{ label: "泛化选项一", sources: [] }, { label: "泛化选项二", sources: [] }],
      cadSelection: { projectId: "p", operationId: "op", pageId: "extra", materialSeq: 3, bomRow: 15,
        bomEvidenceSha256: "a".repeat(64), stepSha256: "b".repeat(64), occurrences: ["12/3/4", "12/3/5"] },
    }), actor: { kind: "studio" } },
    event(3, { kind: "turnFinished", outcome: { kind: "completed" }, cells: 0, pages: [] }),
  ]);
  const project: import("../model/Project").Project = { id: "p", name: "合成工程", model: "", revision: "", views: [], datums: [],
    substitutions: [], book: [], route: [{ id: "op", code: "010", name: "合成装配", kind: "assembly", keyStation: false,
      noNewMaterial: false, state: { kind: "draft" } }] };
  const page: import("../model/Page").Page = { id: "extra", operationId: "op", layoutId: "layout", sheetName: "配料续页",
    header: { product: "", operationCode: "010", operationName: "合成装配", hsf: false, esd: false, keyStation: false },
    document: { number: "", templateNo: "", page: 2, pages: 2 }, materials: [], steps: [], notes: [], mutualCheck: [], selfCheck: [],
    technicalRequirements: [], parameters: [], tools: [], overrides: [], panels: [], signoff: {}, callouts: [], history: [] };
  const onNavigateReference = vi.fn();
  const ctx = context(state, { cid: "c1", conversationProject: "p", activeProjectId: "p", conversationLoaded: true, onNavigateReference,
    ws: { projectId: "p", project, pages: [{ ...page, id: "main", sheetName: "主表" }, page] } });
  const { rerender } = render(<MessageScrollerProvider><Thread ctx={ctx} /></MessageScrollerProvider>);
  const link = screen.getByRole("link", { name: "查看工序页 010 · 合成装配 · 配料续页" });
  expect(link).toHaveAttribute("href", "/?project=p#/operation/op/extra");
  expect(screen.getByRole("button", { name: "查看候选位置" })).toBeVisible();
  expect(screen.getByRole("button", { name: "STEP 实例 12/3/5" })).toHaveAttribute("aria-pressed", "false");
  expect(screen.queryByText("泛化选项二")).toBeNull();
  fireEvent.click(link);
  expect(onNavigateReference).toHaveBeenCalledExactlyOnceWith({
    origin: link, projectId: "p", destination: { page: "operation", operationId: "op", pageId: "extra" },
  });
  for (const lost of [{ feedAvailable: false }, { stopping: true }, { hasCadConflict: () => true },
    { conversationLoaded: false }, { activeProjectId: "other" }]) {
    rerender(<MessageScrollerProvider><Thread ctx={{ ...ctx, ...lost }} /></MessageScrollerProvider>);
    expect(screen.queryByRole("button", { name: "查看候选位置" })).toBeNull();
  }
  const moved = { projectId: "p", project, pages: [{ ...page, operationId: "different" }] };
  rerender(<MessageScrollerProvider><Thread ctx={{ ...ctx, ws: moved }} /></MessageScrollerProvider>);
  expect(screen.queryByRole("link", { name: /查看工序页/ })).toBeNull();
  expect(screen.queryByRole("button", { name: "查看候选位置" })).toBeNull();
});

it("仅结构化 view_image 授权阻断显示待人工核图，而不泄露路径或添加重试", () => {
  const secret = "/synthetic/private/blocked.png";
  const call = (callId: string, tool: string, title: string): ChatEvent["body"] =>
    ({ kind: "toolCall", callId, tool, title, input: secret });
  const result = (callId: string, typed: boolean): ChatEvent["body"] => ({ kind: "toolResult", callId,
    outcome: { kind: "blocked", reason: `待人工核图 ${secret}`, ...(typed ? { code: "manualImageReviewRequired" as const } : {}) },
    output: secret, pages: [],
  });
  const state = replay([
    event(1, { kind: "turnStarted", message: { text: "核对配图", mentions: [], attachments: [] }, mode: "dispatch", model: agent.model }),
    event(2, call("vision", "view_image", "查看工序图片")), event(3, result("vision", true)),
    event(4, call("raw", "view_image", "另一次看图")), event(5, result("raw", false)),
    event(6, call("other", "bom", "读取物料")), event(7, result("other", true)),
  ]);
  const { container } = render(<MessageScrollerProvider><Thread ctx={context(state)} /></MessageScrollerProvider>);
  const trace = within(within(container).getByRole("group", { name: "工具调用" }));
  const row = trace.getByRole("button", { name: /查看工序图片.*待人工核图/ });
  expect(row).toHaveAccessibleDescription("本次调用未向 Agent 提供图片，请由工程师核图。");
  expect(row).toHaveAttribute("aria-expanded", "false");
  expect(trace.getByText("待人工核图 1")).toBeVisible();
  expect(trace.getByText("已退回 2")).toBeVisible();
  expect(trace.getByRole("button", { name: /另一次看图.*已退回/ })).toBeVisible();
  expect(trace.getByRole("button", { name: /读取物料.*已退回/ })).toBeVisible();
  expect(trace.queryByRole("button", { name: /重试|核图操作/ })).toBeNull();
  expect(trace.queryByRole("link")).toBeNull();
  expect(container).not.toHaveTextContent(secret);
});

it("图单只出了一部分时报实际张数，全部没出时不让人去核对工序页", () => {
  const shown = (state: JobState, done: number) => {
    const view = render(<MessageScrollerProvider><Thread ctx={context(replay([
      event(1, { kind: "turnStarted", message: { text: "出整套图", mentions: [], attachments: [] }, mode: "dispatch", model: agent.model }),
      event(2, { kind: "toolCall", callId: "p", tool: "cad_bom_export", title: "按图单出装配图", input: "{}" }),
      event(3, { kind: "toolResult", callId: "p", outcome: { kind: "ok" }, output: "", pages: [], renderJobId: "render-plan-1" }),
      event(4, { kind: "job", jobId: "render-plan-1", title: "合成图单", done, total: 4, state }),
    ]))} /></MessageScrollerProvider>);
    const card = screen.getByRole("group", { name: "合成图单" });
    const text = card.textContent;
    view.unmount();
    return text;
  };
  expect(shown({ kind: "completed" }, 3)).toContain("已出 3/4 张");
  expect(shown({ kind: "completed" }, 4)).toContain("已完成");
  const failed = shown({ kind: "failed", message: "合成错误" }, 0);
  expect(failed).toContain("未确认出图结果");
  expect(failed).not.toContain("工序页");
});

it("执行记录摘要按出图作业结论计失败，按回执计退回，正常返回的调用不上色", () => {
  const state = replay([
    event(1, { kind: "turnStarted", message: { text: "合成出图", mentions: [], attachments: [] }, mode: "dispatch", model: agent.model }),
    event(2, { kind: "toolCall", callId: "r", tool: "render", title: "合成出图", input: "{}" }),
    event(3, { kind: "toolResult", callId: "r", outcome: { kind: "ok" }, output: "", pages: [], renderJobId: "render-1" }),
    event(4, { kind: "job", jobId: "render-1", title: "合成出图", done: 0, total: 1, state: { kind: "failed", message: "合成错误" } }),
    event(5, { kind: "toolCall", callId: "g", tool: "render_targets", title: "合成核对", input: "{}" }),
    event(6, { kind: "toolResult", callId: "g", outcome: { kind: "blocked", reason: "合成门禁" }, output: "", pages: [] }),
    event(7, { kind: "toolCall", callId: "b", tool: "bom", title: "合成读取", input: "{}" }),
    event(8, { kind: "toolResult", callId: "b", outcome: { kind: "ok" }, output: "", pages: [] }),
    event(9, { kind: "turnFinished", outcome: { kind: "completed" }, pages: [], cells: 0 }),
  ]);
  const view = within(render(<TooltipProvider><MessageScrollerProvider><Thread ctx={context(state)} /></MessageScrollerProvider></TooltipProvider>).container);
  const summary = view.getByRole("group", { name: "执行记录" }).querySelector("summary")!;
  expect(summary).toHaveTextContent("工具 3 次");
  expect(summary).toHaveTextContent("失败 1");
  expect(summary).toHaveTextContent("已退回 1");
  expect(summary).not.toHaveTextContent("待处理");
  const done = within(view.getByRole("button", { name: /合成读取/ })).getByText("调用完成");
  expect(done).not.toHaveClass("text-success");
});

it("退回 Agent 的调用不算待处理：完成的一轮收起执行记录，也不提示编辑请求；要工程师选件时保持展开", () => {
  const head = [
    event(1, { kind: "turnStarted", message: { text: "合成核查", mentions: [], attachments: [] }, mode: "dispatch", model: agent.model }),
    event(2, { kind: "toolCall", callId: "a", tool: "cad_tree", title: "合成浏览", input: "" }),
    event(3, { kind: "toolResult", callId: "a", outcome: { kind: "blocked", reason: "合成忙" }, output: "", pages: [] }),
    event(4, { kind: "toolCall", callId: "b", tool: "cad_tree", title: "合成浏览", input: "" }),
    event(5, { kind: "toolResult", callId: "b", outcome: { kind: "ok" }, output: "", pages: [] }),
  ];
  const tail = [
    event(8, { kind: "reply", text: "合成结论" }),
    event(9, { kind: "turnFinished", outcome: { kind: "completed" }, pages: [], cells: 0 }),
  ];
  const view = (events: ChatEvent[]) => <TooltipProvider><MessageScrollerProvider>
    <Thread ctx={context(replay(events), { canRecover: true })} />
  </MessageScrollerProvider></TooltipProvider>;
  const { rerender } = render(view([...head, ...tail]));
  const record = screen.getByRole("group", { name: "执行记录" });
  expect(record).not.toHaveAttribute("open");
  expect(record.querySelector("summary")).toHaveTextContent("已退回 1");
  expect(screen.queryByRole("button", { name: "编辑此轮请求" })).toBeNull();

  rerender(view([...head,
    event(6, { kind: "toolCall", callId: "r", tool: "render", title: "合成出图", input: "" }),
    event(7, { kind: "toolResult", callId: "r", outcome: { kind: "blocked", reason: "合成", code: "cadSelectionRequired" }, output: "", pages: [] }),
    ...tail]));
  expect(screen.getByRole("group", { name: "执行记录" })).toHaveAttribute("open");
  expect(screen.getByRole("group", { name: "执行记录" }).querySelector("summary")).toHaveTextContent("待处理 1");
  expect(screen.getByRole("button", { name: "编辑此轮请求" })).toBeVisible();
});

function copyReplyFixture() {
  const state = replay([
    event(1, { kind: "turnStarted", message: { text: "合成请求", mentions: [], attachments: [] }, mode: "ask", model: agent.model }),
    event(2, { kind: "reply", text: "合成第一段" }),
    event(3, { kind: "toolCall", callId: "b", tool: "bom", title: "合成读取", input: "{}" }),
    event(4, { kind: "toolResult", callId: "b", outcome: { kind: "ok" }, output: "synthetic-tool-output", pages: [] }),
    event(5, { kind: "reply", text: "合成第二段" }),
    event(6, { kind: "turnFinished", outcome: { kind: "completed" }, pages: [], cells: 0 }),
  ]);
  return within(render(<TooltipProvider><MessageScrollerProvider><Thread ctx={context(state)} /></MessageScrollerProvider></TooltipProvider>).container);
}

function stubClipboard(clipboard?: Pick<Clipboard, "writeText">) {
  const previous = Object.getOwnPropertyDescriptor(navigator, "clipboard");
  Object.defineProperty(navigator, "clipboard", { value: clipboard, configurable: true });
  return () => {
    if (previous) Object.defineProperty(navigator, "clipboard", previous);
    else Reflect.deleteProperty(navigator, "clipboard");
  };
}

const copyFailure = "无法自动复制，请选中回复文字手动复制。";

it("复制回复只复制本轮公开回复，异步拒绝后仍允许重试", async () => {
  const writeText = vi.fn().mockResolvedValueOnce(undefined).mockRejectedValueOnce(new Error("synthetic denial detail")).mockResolvedValueOnce(undefined);
  const restore = stubClipboard({ writeText });
  try {
    const view = copyReplyFixture();
    fireEvent.click(view.getByRole("button", { name: "复制回复" }));
    expect(writeText).toHaveBeenCalledWith("合成第一段\n\n合成第二段");
    const copied = await view.findByRole("button", { name: "已复制回复" });
    expect(view.getByText("已复制回复", { selector: "[aria-live]" })).toBeInTheDocument();
    fireEvent.click(copied);
    expect(await view.findByText(copyFailure, { selector: "[aria-live]" })).toBeVisible();
    expect(view.queryByText("synthetic denial detail")).not.toBeInTheDocument();
    fireEvent.click(view.getByRole("button", { name: "复制失败" }));
    expect(await view.findByRole("button", { name: "已复制回复" })).toBeVisible();
    expect(view.queryByText(copyFailure)).not.toBeInTheDocument();
  } finally {
    restore();
  }
});

it.each([
  ["剪贴板接口缺失", undefined],
  ["剪贴板同步抛错", { writeText: () => { throw new Error("synthetic clipboard detail"); } }],
] as const)("%s时，点击复制说明如何手动复制且保留焦点", async (_name, clipboard) => {
  const restore = stubClipboard(clipboard);
  const reportBrowserError = vi.fn((e: ErrorEvent) => e.preventDefault());
  window.addEventListener("error", reportBrowserError);
  try {
    const view = copyReplyFixture();
    const button = view.getByRole("button", { name: "复制回复" });
    button.focus();
    fireEvent.click(button);
    expect(reportBrowserError).not.toHaveBeenCalled();
    expect(await view.findByText(copyFailure, { selector: "[aria-live]" })).toBeVisible();
    expect(button).toHaveFocus();
    expect(view.queryByText("synthetic clipboard detail")).not.toBeInTheDocument();
  } finally {
    window.removeEventListener("error", reportBrowserError);
    restore();
  }
});
