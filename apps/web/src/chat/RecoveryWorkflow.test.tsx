import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import { App } from "../App";
import type { Actor } from "../model/Actor";
import type { ChatEvent } from "../model/ChatEvent";
import type { EventBody } from "../model/EventBody";
import type { UserMessage } from "../model/UserMessage";

const now = "2026-12-08T03:20:00Z";
const model = { providerId: "demo", model: "demo-model" };
const project = { id: "p", name: "工序验证", model: "", revision: "", route: [], book: [], views: [], datums: [], substitutions: [] };
const request: UserMessage = {
  text: "原请求：检查工序图和归档",
  mentions: [{ kind: "operation", operationId: "archived" }],
  attachments: [{ id: "first", name: "旧附件.xlsx", bytes: 100, mediaType: "application/octet-stream" }],
};
const start: EventBody = { kind: "turnStarted", message: request, model, mode: "dispatch" };
const failed: EventBody = { kind: "turnFinished", outcome: { kind: "failed", message: "private-runtime-marker" }, pages: [], cells: 0 };
const stopped: EventBody = { kind: "turnFinished", outcome: { kind: "stopped" }, pages: [], cells: 0 };
const runningJob: EventBody = { kind: "job", title: "工序出图", jobId: "render-123", done: 0, total: 1, state: { kind: "running" } };
const validReceipt = { projectId: "p", revision: 2, sha256: "b".repeat(64) };
const call: EventBody = { kind: "toolCall", callId: "gen", tool: "generate", title: "生成修订", input: "{}" };
const result: EventBody = { kind: "toolResult", callId: "gen", outcome: { kind: "ok" }, pages: [], output: "", workbook: validReceipt };
const otherTurn = (turnId: string, body: EventBody) => ({ turnId, body });

type FixtureEvent = EventBody | { turnId: string; body: EventBody; actor?: Actor };

function fixture(initial: FixtureEvent[], owner = "p") {
  localStorage.setItem("sop-studio.conversation", "c1");
  localStorage.setItem("sop-studio.workbench-mode", "agent");
  const convo = { id: "c1", projectId: owner, title: "停止与恢复", mode: "dispatch", model, createdAt: now, updatedAt: now };
  let send!: (body: FixtureEvent) => void;
  let sequence = 0;
  let disconnect: () => void = () => {};
  let finishStop: (response: Response) => void = () => {};
  let finishCancel: (response: Response) => void = () => {};
  let finishAnswer: (response: Response) => void = () => {};
  const mock = vi.fn(async (url: string, init?: RequestInit) => {
    if (url === "/api/conversations/c1/questions/q2/answer" && init?.method === "POST") {
      return new Promise<Response>((resolve) => { finishAnswer = resolve; });
    }
    if (url === "/api/conversations/c1/stop" && init?.method === "POST") return new Promise<Response>((resolve) => { finishStop = resolve; });
    if (url === "/api/renders/render-123" && init?.method === "DELETE") return new Promise<Response>((resolve) => { finishCancel = resolve; });
    if (url === "/api/conversations/c1/messages" && init?.method === "POST") return Response.json({ id: "new" });
    if (url === "/api/projects") return Response.json([project]);
    if (url === "/api/projects/p") return Response.json(project);
    if (url === "/api/projects/p/review") return Response.json({ history: {
      subject: "", revisions: [{ number: 2, createdAt: now, origin: { kind:"generated" }, file: { path:"r/2.xlsx", sha256: validReceipt.sha256, size:12 } }],
      audits: [], diffs: [], confirmations: [], signatures: [],
    }, gates: [] });
    if (["pages", "comments", "proposals"].some((part) => url === `/api/projects/p/${part}`)) return Response.json([]);
    if (url === "/api/render?projectId=p") return Response.json({ available: false });
    if (url === "/api/conversations") return Response.json([convo]);
    if (url === "/api/conversations/c1") return Response.json({ conversation: convo, turns: [], tasks: [] });
    if (url === "/api/chat/settings") return Response.json({
      providers: [{ id: "demo", name: "合成服务", baseUrl: "", keySet: true, models: [{ id: model.model, vision: false, contextWindow: 8000, maxOutputTokens: 1000 }] }],
      subAgents: 1, limits: {},
    });
    return new Response(null, { status: 404 });
  });
  vi.stubGlobal("fetch", mock);
  vi.stubGlobal("EventSource", class {
    static CLOSED = 2;
    readyState = 1;
    onerror?: () => void;
    onopen?: () => void;
    onmessage?: (event: { data: string }) => void;
    constructor() {
      disconnect = () => { this.readyState = 0; this.onerror?.(); };
      send = (part) => {
        const event: ChatEvent = { seq: ++sequence, conversationId: "c1", at: now, actor: ("actor" in part ? part.actor : undefined) ?? {kind:"agent",model},
          turnId: "turnId" in part ? part.turnId : "t1", body: "body" in part ? part.body : part };
        this.onmessage?.({ data: JSON.stringify(event) });
      };
      queueMicrotask(() => initial.forEach(send));
    }
    close() {}
  });
  render(<App />);
  return {
    writes(path?: string) {
      return mock.mock.calls.filter(([url, init]) => (!path || url === path) && ["POST", "DELETE"].includes(init?.method ?? ""));
    },
    emit(part: FixtureEvent) { act(() => send(part)); },
    disconnect() { act(disconnect); },
    stop(response = Response.json(null)) { finishStop(response); },
    cancel(response = Response.json(null)) { finishCancel(response); },
    answer(response = Response.json({ id: "next-turn", seq: 2 })) { finishAnswer(response); },
  };
}

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
  localStorage.clear();
  sessionStorage.clear();
  window.history.replaceState(null, "", "/");
});

const message = () => screen.getByLabelText("消息");

it("失败轮无原始错误也有恢复入口，只编辑文本，不覆盖草稿或自动发送", async () => {
  const f = fixture([start, { kind: "error", provider: "private-provider", message: "private-event-marker" }, failed]);
  const card = await screen.findByRole("region", { name: "本轮结果与恢复" });
  expect(card).toHaveTextContent("本轮失败");
  expect(screen.queryByText(/private-.+marker|private-provider/)).not.toBeInTheDocument();
  const edit = within(card).getByRole("button", { name: "编辑原请求" });
  fireEvent.change(message(), { target: { value: "正在编辑的新草稿" } });
  fireEvent.click(edit);
  expect(await screen.findByText(/保留现有内容/)).toBeVisible();
  expect(message()).toHaveValue("正在编辑的新草稿");
  expect(f.writes()).toHaveLength(0);

  fireEvent.change(message(), { target: { value: "" } });
  fireEvent.click(edit);
  expect(message()).toHaveValue(request.text);
  expect(message()).toHaveFocus();
  expect(f.writes()).toHaveLength(0);
  fireEvent.keyDown(message(), { key: "Enter" });
  const sendPath = "/api/conversations/c1/messages";
  await waitFor(() => expect(f.writes(sendPath)).toHaveLength(1));
  const sent = JSON.parse(f.writes(sendPath)[0]?.[1]?.body as string);
  expect(sent.message).toEqual({ text: request.text, attachments: [], mentions: [] });
});

it("同一停止请求只发送一次，受理不是终态，停止以后草稿仍在且焦点回输入框", async () => {
  const f = fixture([start]);
  const stopButton = await screen.findByRole("button", { name: "停止本轮" });
  fireEvent.change(message(), { target: { value: "不要清掉我的草稿" } });
  stopButton.focus();
  fireEvent.click(stopButton);
  fireEvent.click(stopButton);
  const path = "/api/conversations/c1/stop";
  expect(f.writes(path)).toHaveLength(1);
  expect(await screen.findByText("正在请求停止本轮")).toBeVisible();
  expect(screen.getByRole("button", { name: "排队发送" })).toHaveAttribute("aria-disabled", "true");
  await act(async () => f.stop());
  expect(await screen.findByText("停止请求已受理，等待本轮结束")).toBeVisible();
  expect(screen.queryByText("本轮已停止")).not.toBeInTheDocument();
  fireEvent.click(stopButton);
  expect(f.writes(path)).toHaveLength(1);
  f.emit(stopped);
  expect(await screen.findByText("本轮已停止")).toBeVisible();
  expect(screen.queryByText(/停止请求已受理/)).not.toBeInTheDocument();
  expect(message()).toHaveValue("不要清掉我的草稿");
  expect(message()).toHaveFocus();
});

it("取消状态只根据该作业事件进入终态，不显示服务器原始错误", async () => {
  const f = fixture([start, runningJob]);
  const job = await screen.findByRole("group", { name: "工序出图" });
  const cancel = within(job).getByRole("button", { name: "取消工序出图" });
  cancel.focus();
  fireEvent.click(cancel);
  fireEvent.click(cancel);
  expect(f.writes("/api/renders/render-123")).toHaveLength(1);
  expect(within(job).getByText("正在请求取消")).toBeVisible();
  await act(async () => f.cancel(Response.json({ error: "private-path-marker" }, { status: 503 })));
  expect(await within(job).findByText(/未收到取消请求确认/)).toBeVisible();
  expect(screen.queryByText("private-path-marker")).not.toBeInTheDocument();
  fireEvent.click(cancel);
  await act(async () => f.cancel());
  expect(await within(job).findByText("等待取消")).toBeVisible();
  expect(within(job).queryByText("已取消")).not.toBeInTheDocument();
  f.emit({ ...runningJob, state: { kind: "cancelled" } });
  expect(await within(job).findByText("已取消")).toBeVisible();
  expect(job).toHaveFocus();
  expect(f.writes("/api/renders/render-123")).toHaveLength(2);
});

it("恢复只引用当前轮次已核验的工作簿；不借用同项目上一轮产物", async () => {
  fixture([start, call, result, stopped, otherTurn("next", start), otherTurn("next", failed)]);
  const [first, second] = await screen.findAllByRole("region", { name: "本轮结果与恢复" });
  expect(within(first!).getByRole("link", { name: /查看本轮产物：SOP 工作簿 · R2/ })).toHaveAttribute("href", "/?project=p#/review/2");
  expect(within(second!).queryByRole("link", { name: /查看本轮产物/ })).not.toBeInTheDocument();
});

it("跨项目回放不提供取回请求或查看产物", async () => {
  fixture([start, call, result, failed], "other-project");
  const card = await screen.findByRole("region", { name: "本轮结果与恢复" });
  expect(within(card).queryByRole("button", { name: /编辑原请求/ })).not.toBeInTheDocument();
  expect(within(card).queryByRole("link", { name: /查看本轮产物/ })).not.toBeInTheDocument();
});

it("停止请求失败只出现通用提示，必须由工程师再次选择停止", async () => {
  const f = fixture([start]);
  fireEvent.click(await screen.findByRole("button", { name: "停止本轮" }));
  const path = "/api/conversations/c1/stop";
  await act(async () => f.stop(Response.json({ error: "private-stop-error" }, { status: 503 })));
  expect(await screen.findByText("未收到停止请求确认。请核对本轮状态。")).toBeVisible();
  expect(screen.queryByText("private-stop-error")).not.toBeInTheDocument();
  expect(f.writes(path)).toHaveLength(1);
  fireEvent.click(screen.getByRole("button", { name: "再尝试停止" }));
  expect(f.writes(path)).toHaveLength(2);
  await act(async () => f.stop());
  expect(await screen.findByText("停止请求已受理，等待本轮结束")).toBeVisible();
});

const renderCall: EventBody = { kind: "toolCall", callId: "request-image", tool: "render", title: "生成局部图", input: "private-cad-input" };
const renderReceipt: EventBody & { renderJobId: string } = {
  kind: "toolResult", callId: "request-image", outcome: { kind: "ok" }, pages: [], output: "private-tool-output", renderJobId: "render-123",
};
const completedTurn: EventBody = { kind: "turnFinished", outcome: { kind: "completed" }, pages: [], cells: 0 };

it("出图入队不是完成，失败后只从同一轮把请求取回为草稿", async () => {
  const f = fixture([start, renderCall, renderReceipt]);
  const trace = await screen.findByRole("group", { name: "工具调用" });
  expect(within(trace).getByText("提交出图请求")).toBeVisible();
  expect(within(trace).getByText("出图结果未返回")).toBeVisible();
  expect(within(trace).queryByText("出图完成")).toBeNull();
  f.emit({ ...runningJob, done: 1, total: 3 });
  expect(await within(trace).findByText("出图中")).toBeVisible();
  expect(within(trace).getByText("已报告 1/3")).toBeVisible();
  f.emit({ ...runningJob, done: 2, total: 3, state: { kind: "failed", message: "private-job-path" } });
  f.emit(completedTurn);
  expect(await within(trace).findByText("出图失败")).toBeVisible();
  const row = within(trace).getByRole("button", { name: /生成局部图/ });
  expect(row).toHaveAttribute("aria-expanded", "false");
  expect(within(trace).queryByText("调用耗时")).not.toBeInTheDocument();
  fireEvent.click(row);
  expect(row).toHaveAttribute("aria-expanded", "true");
  expect(within(trace).getByText("调用耗时")).toBeVisible();
  const retry = await screen.findByRole("button", { name: "编辑此轮请求" });
  fireEvent.click(retry);
  expect(message()).toHaveValue(request.text);
  expect(message()).toHaveFocus();
  expect(f.writes()).toHaveLength(0);
  expect(screen.queryByText(/private-cad-input|private-tool-output|private-job-path/)).toBeNull();
  f.emit(runningJob);
  expect(within(trace).getByText("出图失败")).toBeVisible();
});

it("出图摘要与各工具行使用同一公开状态，零进度不声称开始", async () => {
  const preflight: EventBody = { kind: "toolCall", tool: "render_targets", callId: "targets", title: "核对出图依据", input: "" };
  const f = fixture([start, preflight, { kind: "toolResult", callId: "targets", outcome: { kind: "ok" }, pages: [], output: "" },
    renderCall, runningJob, renderReceipt]);
  const trace = await screen.findByRole("group", { name: "工具调用" });
  const summary = within(trace).getByRole("status");
  expect(summary).toHaveTextContent("调用完成 1");
  expect(summary).toHaveTextContent("已入队，等待结果 1");
  expect(within(trace).getByRole("button", { name: /生成局部图.*已入队，等待结果/ })).toBeVisible();
  expect(within(screen.getByRole("group", { name: "工序出图" })).getByRole("status")).toHaveTextContent("已入队，等待结果");
  expect(screen.queryByRole("group", { name: /工序配图/ })).not.toBeInTheDocument();

  f.emit({ ...runningJob, state: { kind: "failed", message: "private-job-path" } });
  await waitFor(() => expect(summary).toHaveTextContent("出图失败 1"));
  expect(summary).toHaveTextContent("调用完成 1");
  expect(summary).not.toHaveTextContent("调用完成 2");
  expect(summary).not.toHaveTextContent("已入队");
  expect(within(trace).getByRole("button", { name: /生成局部图.*出图失败/ })).toBeVisible();
  expect(screen.queryByText("private-job-path")).not.toBeInTheDocument();
});

const candidateQuestion: EventBody = { kind: "ask", questionId: "q2", prompt: "选择本次出图位置", findings: [],
  options: [{ label: "左侧合成支架", sources: [] }, { label: "右侧合成支架", sources: [] }] };

it("正常结束后仍可回答确切候选；HTTP 受理到公开回执之间禁止重复提交", async () => {
  const f = fixture([start, candidateQuestion, completedTurn]);
  const card = await screen.findByRole("group", { name: "选择本次出图位置" });
  const jump = screen.getByRole("button", { name: "定位提问" });
  expect(jump.closest("header")).not.toBeNull();
  fireEvent.click(jump);
  expect(card).toHaveFocus();
  expect(f.writes()).toHaveLength(0);
  const submit = within(card).getByRole("button", { name: "回答" });
  expect(within(card).getByRole("status")).toHaveTextContent("等你回答");
  fireEvent.click(within(card).getByRole("button", { name: "右侧合成支架" }));
  expect(f.writes()).toHaveLength(0);
  fireEvent.click(submit);
  fireEvent.click(submit);
  const path = "/api/conversations/c1/questions/q2/answer";
  expect(f.writes(path)).toHaveLength(1);
  expect(JSON.parse(f.writes(path)[0]![1]!.body as string)).toEqual({ answer: { kind: "choice", index: 1 } });
  await act(async () => f.answer());
  expect(within(card).getByRole("status")).toHaveTextContent("答复已受理，等待记录");
  expect(submit).toHaveAttribute("aria-disabled", "true");
  fireEvent.click(submit);
  fireEvent.click(within(card).getByRole("button", { name: "先跳过" }));
  expect(f.writes(path)).toHaveLength(1);
  f.emit({ kind: "answer", questionId: "q2", answer: { kind: "choice", index: 1 } });
  expect(await within(card).findByText("已记录答复")).toBeVisible();
  expect(screen.queryByRole("button", { name: "定位提问" })).toBeNull();
  expect(within(card).queryByRole("button", { name: "回答" })).not.toBeInTheDocument();
});

const cadQuestion = (questionId: string, bomRow: number, projectId = "p"): FixtureEvent => ({
  turnId: "t1", actor: { kind: "studio" },
  body: { kind: "ask", questionId, prompt: `合成选件 · BOM 第 ${bomRow} 行`, findings: [],
    options: [{ label: "STEP 实例 /a/1", sources: [] }, { label: "STEP 实例 /a/2", sources: [] }],
    cadSelection: { projectId, operationId: "assembly", pageId: "page", materialSeq: 3, bomRow,
      bomEvidenceSha256: "a".repeat(64), stepSha256: "b".repeat(64), occurrences: ["/a/1", "/a/2"] },
  },
});

it("同一页同一物料的新选件代替旧卡；409 后不重复提交、不冒称已选", async () => {
  const f = fixture([start, cadQuestion("q1", 13), cadQuestion("q2", 14), completedTurn]);
  const previous = await screen.findByRole("group", { name: "合成选件 · BOM 第 13 行" });
  const current = screen.getByRole("group", { name: "合成选件 · BOM 第 14 行" });
  expect(within(previous).getByRole("status")).toHaveTextContent("选件问题已替代");
  expect(within(previous).queryByRole("button", { name: "回答" })).toBeNull();
  expect(within(current).getByRole("status")).toHaveTextContent("等你回答");
  const choice = within(current).getByRole("button", { name: "STEP 实例 /a/2" });
  const answer = within(current).getByRole("button", { name: "回答" });
  expect(choice).toHaveAttribute("aria-pressed", "false");
  fireEvent.click(choice);
  expect(f.writes()).toHaveLength(0);
  answer.focus();
  fireEvent.click(answer);
  expect(f.writes()).toHaveLength(1);
  await act(async () => f.answer(Response.json({ error: "synthetic-private-marker" }, { status: 409 })));
  expect(within(current).getByRole("status")).toHaveTextContent("选件未确认");
  expect(within(current).getByRole("alert")).toHaveTextContent("请核对当前工序");
  expect(within(current).queryByText(/synthetic-private-marker/)).toBeNull();
  expect(within(current).queryByRole("button", { name: "回答" })).toBeNull();
  expect(screen.queryByRole("button", { name: "定位提问" })).toBeNull();
  expect(choice).toBeDisabled();
  expect(choice).toHaveAttribute("aria-pressed", "false");
  expect(current).toHaveFocus();
  expect(f.writes()).toHaveLength(1);
});

it("另一工程的选件元数据不能使当前工程出现定位或回答操作", async () => {
  const f = fixture([start, cadQuestion("q2", 14, "other"), completedTurn]);
  const current = await screen.findByRole("group", { name: "合成选件 · BOM 第 14 行" });
  expect(within(current).queryByRole("link", { name: /查看工序页/ })).toBeNull();
  expect(within(current).queryByRole("button", { name: "回答" })).toBeNull();
  expect(screen.queryByRole("button", { name: "定位提问" })).toBeNull();
  expect(f.writes()).toHaveLength(0);
});

it.each([
  { name: "失败", after: [failed] },
  { name: "停止", after: [stopped] },
  { name: "替代", after: [completedTurn, otherTurn("newer", start)] },
  { name: "答复", after: [completedTurn, { kind: "answer", questionId: "q2", answer: { kind: "choice", index: 0 } } satisfies EventBody] },
])("$name 后的旧候选不再请求提交", ({ after }) => {
  const f = fixture([start, candidateQuestion, ...after]);
  return screen.findByRole("group", { name: "选择本次出图位置" }).then((card) => {
    expect(within(card).queryByRole("button", { name: "回答" })).not.toBeInTheDocument();
    expect(f.writes()).toHaveLength(0);
  });
});

it("旧回执不从正文猜作业，不借用另一轮同 ID，也不显示无法证明的进度", async () => {
  const oldResult: EventBody = { kind: "toolResult", callId: "request-image", outcome: { kind: "ok" }, pages: [], output: '{"jobId":"render-123"}' };
  const f = fixture([start, renderCall, oldResult, completedTurn, otherTurn("t2", start),
    otherTurn("t2", { ...runningJob, done: 8, total: 2 }), otherTurn("t2", renderCall),
    otherTurn("t2", { kind: "toolCall", callId: "reader", tool: "bom", title: "读取用料", input: "" }), otherTurn("t2", renderReceipt)]);
  const [oldTrace, newTrace] = await screen.findAllByRole("group", { name: "工具调用" });
  const settled = oldTrace!.closest("details")!;
  expect(settled).not.toHaveAttribute("open");
  expect(newTrace!.closest("details")).toHaveAttribute("open");
  fireEvent.click(within(settled).getByText("执行记录"));
  expect(within(oldTrace!).getByText("调用完成")).toBeVisible();
  expect(within(oldTrace!).queryByText("出图完成")).toBeNull();
  expect(within(oldTrace!).queryByText("提交出图请求")).toBeNull();
  expect(within(newTrace!).getByText("已入队，等待结果")).toBeVisible();
  expect(within(newTrace!).getByText("工具调用 2 次")).toBeVisible();
  expect(within(newTrace!).queryByText(/8\/2/)).toBeNull();

  f.emit(otherTurn("wrong-turn", { ...runningJob, done: 2, total: 2, state: { kind: "completed" } }));
  expect(within(newTrace!).getByText("已入队，等待结果")).toBeVisible();
  f.emit(otherTurn("t2", { ...runningJob, done: 1, total: 2 }));
  expect(await within(newTrace!).findByText("已报告 1/2")).toBeVisible();
  f.disconnect();
  expect(await within(newTrace!).findByText("出图状态未同步")).toBeVisible();
  expect(within(newTrace!).getByText("上次 1/2")).toBeVisible();
  expect(within(newTrace!).getByText("调用未同步")).toBeVisible();
  expect(screen.queryByRole("button", { name: "编辑此轮请求" })).toBeNull();
});

it("仅附件的已发消息保留文件名，不显示空对话气泡或模拟可恢复文字", async () => {
  const f = fixture([{ ...start, message: { text: "", mentions: [], attachments: request.attachments } }, failed]);
  const attached = await screen.findByText("旧附件.xlsx");
  const message = attached.closest("[data-slot='message']");
  expect(message).not.toBeNull();
  expect(message?.querySelector("[data-slot='bubble-content']")).toBeNull();
  expect(screen.queryByRole("button", { name: "编辑原请求" })).not.toBeInTheDocument();
  expect(f.writes()).toHaveLength(0);
});

it("工具被阻断时无需展开也能看到安全提示，原始字段不显示", async () => {
  const f = fixture([start, { ...renderCall, tool: "bom", title: "核对物料分配" }]);
  const tool = await screen.findByRole("group", { name: "工具调用" });
  f.emit({ kind: "toolResult", callId: "request-image", outcome: { kind: "blocked", reason: "private-reason" }, pages: [], output: "private-output" });
  const row = within(tool).getByRole("button", { name: /核对物料分配/ });
  expect(row).toHaveAttribute("aria-expanded", "false");
  expect(await within(tool).findByText("未获准")).toBeVisible();
  expect(within(tool).getByText("核对前置条件或工程师审批。")).toBeVisible();
  expect(within(tool).queryByText(/private-/)).not.toBeInTheDocument();
});

it("顶部等待和正文一致；工具请求和实际执行分开，插话不重显示首次等待", async () => {
  const f = fixture([start]);
  expect(await screen.findByText("已接收", { exact: true })).toBeVisible();
  expect(screen.getByText("已接收，等待执行")).toBeVisible();
  expect(screen.queryByText("执行中", { exact: true })).not.toBeInTheDocument();
  f.emit(call);
  expect(await screen.findByText("工具已请求")).toBeVisible();
  f.emit(result);
  expect(await screen.findByText("执行中", { exact: true })).toBeVisible();
  f.emit({ kind: "steer", message: { text: "合成补充事项", mentions: [], attachments: [] } });
  expect(await screen.findByText("合成补充事项")).toBeVisible();
  expect(screen.queryByText("已接收，等待执行")).not.toBeInTheDocument();
  expect(screen.getByRole("button", { name: "排队发送" })).toBeVisible();
  expect(f.writes()).toHaveLength(0);
});

it("回放中旧作业号复用时，本轮出图与历史终态各自还原", async () => {
  const prior = { ...runningJob, title: "旧轮出图" };
  const current = { ...runningJob, title: "本轮出图" };
  const f = fixture([start, renderCall, renderReceipt, prior, { ...prior, done: 1, state: { kind: "completed" } }, completedTurn,
    otherTurn("t2", start), otherTurn("t2", renderCall), otherTurn("t2", renderReceipt), otherTurn("t2", current)]);
  const previousCard = await screen.findByRole("group", { name: "旧轮出图" });
  const currentCard = await screen.findByRole("group", { name: "本轮出图" });
  expect(within(previousCard).getByRole("status")).toHaveTextContent("已完成");
  expect(within(previousCard).queryByRole("button", { name: "取消旧轮出图" })).not.toBeInTheDocument();
  expect(within(currentCard).getByRole("status")).toHaveTextContent("已入队，等待结果");
  expect(within(currentCard).getByRole("button", { name: "取消本轮出图" })).toBeVisible();
  const [previousTrace, currentTrace] = screen.getAllByRole("group", { name: "工具调用" });
  expect(within(previousTrace!).getByText("出图完成")).toBeVisible();
  expect(within(currentTrace!).getByText("已入队，等待结果")).toBeVisible();

  f.emit({ ...prior, state: { kind: "failed", message: "迟到旧回执" } });
  f.emit(otherTurn("t2", { ...current, state: { kind: "failed", message: "安全错误" } }));
  expect(await within(currentTrace!).findByText("出图失败")).toBeVisible();
  expect(within(previousTrace!).getByText("出图完成")).toBeVisible();
  expect(f.writes()).toHaveLength(0);
});
