import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import { SidebarProvider } from "@/components/ui/sidebar";
import { TooltipProvider } from "@/components/ui/tooltip";
import type { ChatEvent } from "../model/ChatEvent";
import { discardAttachmentDraft } from "./attachmentDraft";
import { ChatPanel } from "./ChatPanel";

const model = { providerId: "p", model: "m" };
const chatSettings = {
  providers: [{
    id: "p", name: "本地", baseUrl: "http://127.0.0.1:1", keySet: true,
    models: [{ id: "m", contextWindow: 8192, maxOutputTokens: 1024, vision: false }],
  }],
  subAgents: 3,
  limits: { subAgentsMin: 1, subAgentsMax: 8, subAgentsDefault: 3 },
};
const conversation = {
  id: "c1", title: "对话", mode: "dispatch", model, createdAt: "2026-01-01T00:00:00Z", updatedAt: "2026-01-01T00:00:00Z",
};

/** 对话事件流：测试里手动推事件。 */
class FakeSource {
  static CLOSED = 2;
  static current: FakeSource | undefined;
  readyState = 1;
  onmessage: ((message: { data: string }) => void) | null = null;
  onerror: (() => void) | null = null;
  constructor() {
    FakeSource.current = this;
  }
  close() {}
}

let seq = 0;
function emit(body: ChatEvent["body"], turnId = "c1-t1") {
  seq += 1;
  const event: ChatEvent = { conversationId: "c1", seq, turnId, actor: { kind: "agent", model }, at: "2026-01-01T00:00:00Z", body };
  act(() => FakeSource.current?.onmessage?.({ data: JSON.stringify(event) }));
}

afterEach(() => {
  cleanup();
  discardAttachmentDraft("c1");
  vi.unstubAllGlobals();
  localStorage.clear();
  sessionStorage.clear();
  seq = 0;
});

it("对话面板重建后，这段对话没发出的文字还在；换到别的对话是那段自己的输入", async () => {
  localStorage.setItem("sop-studio.conversation", "c1");
  vi.stubGlobal("EventSource", FakeSource);
  vi.stubGlobal("fetch", vi.fn(async (url: string) => {
    if (url === "/api/conversations") return Response.json([]);
    if (url === "/api/conversations/c1") return Response.json({ conversation, turns: [], tasks: [] });
    return new Response("", { status: 404 });
  }));
  const panel = () => (
    <TooltipProvider>
      <SidebarProvider>
        <ChatPanel settings={{ status: "ready", settings: chatSettings }} projectNames={new Map()} visible
          onNavigate={() => {}} />
      </SidebarProvider>
    </TooltipProvider>
  );

  const first = render(panel());
  fireEvent.change(await screen.findByRole("combobox", { name: "消息" }), { target: { value: "先别发" } });
  first.unmount();
  render(panel());
  expect(await screen.findByRole("combobox", { name: "消息" })).toHaveValue("先别发");

  fireEvent.keyDown(window, { key: "n", ctrlKey: true });
  expect(await screen.findByRole("combobox", { name: "消息" })).toHaveValue("");
});

it("尝试取回旧失败轮次时不会覆盖输入框里还没发的内容", async () => {
  localStorage.setItem("sop-studio.conversation", "c1");
  vi.stubGlobal("EventSource", FakeSource);
  const fetch = vi.fn(async (url: string) => {
    if (url === "/api/conversations") return Response.json([]);
    if (url === "/api/conversations/c1") return Response.json({ conversation, turns: [], tasks: [] });
    if (url === "/api/conversations/c1/messages") return Response.json({ id: "c1-t2" });
    return new Response("", { status: 404 });
  });
  vi.stubGlobal("fetch", fetch);
  const panel = () => (
    <TooltipProvider>
      <SidebarProvider>
        <ChatPanel settings={{ status: "ready", settings: chatSettings }} projectNames={new Map()} visible
          onNavigate={() => {}} />
      </SidebarProvider>
    </TooltipProvider>
  );

  const first = render(panel());
  emit({ kind: "turnStarted", message: { text: "改 A05", mentions: [], attachments: [] }, mode: "dispatch", model });
  emit({ kind: "error", message: "连不上" });
  emit({ kind: "turnFinished", outcome: { kind: "failed", message: "连不上" }, pages: [], cells: 0 });
  fireEvent.change(await screen.findByRole("combobox", { name: "消息" }), { target: { value: "先别发" } });
  fireEvent.click(await screen.findByRole("button", { name: "编辑原请求" }));
  expect(screen.getByText(/保留现有内容/)).toBeVisible();
  expect(fetch.mock.calls.some(([url]) => url === "/api/conversations/c1/messages")).toBe(false);
  await act(() => new Promise((done) => setTimeout(done, 0)));

  first.unmount();
  render(panel());
  expect(await screen.findByRole("combobox", { name: "消息" })).toHaveValue("先别发");
});

it("停止发出后到这一轮结束前显示正在停止，不能再停；停止失败时可以再点", async () => {
  localStorage.setItem("sop-studio.conversation", "c1");
  vi.stubGlobal("EventSource", FakeSource);
  const stops: Response[] = [new Response(JSON.stringify({ error: "停不下来" }), { status: 500 }), Response.json(null)];
  const fetch = vi.fn(async (url: string) => {
    if (url === "/api/conversations") return Response.json([]);
    if (url === "/api/conversations/c1") return Response.json({ conversation, turns: [], tasks: [] });
    if (url === "/api/conversations/c1/stop") return stops.shift() ?? Response.json(null);
    return new Response("", { status: 404 });
  });
  vi.stubGlobal("fetch", fetch);
  const stopCalls = () => fetch.mock.calls.filter(([url]) => url === "/api/conversations/c1/stop").length;

  render(
    <TooltipProvider>
      <SidebarProvider>
        <ChatPanel settings={{ status: "ready", settings: chatSettings }} projectNames={new Map()} visible
          onNavigate={() => {}} />
      </SidebarProvider>
    </TooltipProvider>,
  );
  emit({ kind: "turnStarted", message: { text: "改 A05", mentions: [], attachments: [] }, mode: "dispatch", model });

  fireEvent.click(await screen.findByRole("button", { name: "停止本轮" }));
  expect(screen.getByRole("button", { name: "停止本轮" })).toHaveAttribute("aria-disabled", "true");
  expect(await screen.findByText(/未收到停止请求确认/)).toBeInTheDocument();

  fireEvent.click(await screen.findByRole("button", { name: "停止本轮" }));
  const stopping = await screen.findByRole("button", { name: "停止本轮" });
  fireEvent.click(stopping);
  fireEvent.keyDown(screen.getByRole("combobox", { name: "消息" }), { key: "Escape" });
  expect(stopCalls()).toBe(2);
  expect(stopping).toHaveAttribute("aria-disabled", "true");

  emit({ kind: "turnFinished", outcome: { kind: "stopped" }, pages: [], cells: 0 });
  await vi.waitFor(() => expect(screen.queryByRole("button", { name: "停止本轮" })).toBeNull());
});

it("编辑旧轮请求不会清未发送的文字或附件；实际发送该草稿后才清", async () => {
  localStorage.setItem("sop-studio.conversation", "c1");
  vi.stubGlobal("EventSource", FakeSource);
  const oldMessage = { text: "上一轮的请求", mentions: [], attachments: [] };
  const attachment = { id: "synthetic-receipt", name: "合成待发送.csv", mediaType: "text/csv", bytes: 5 };
  const localFile = new File(["a,b,c"], attachment.name, { type: attachment.mediaType });
  const unsent = "没发送的本轮输入";
  const key = "sop-studio.draft:c1";
  sessionStorage.setItem(key, JSON.stringify({ text: unsent }));
  const fetch = vi.fn(async (url: string, _options?: RequestInit) => {
    if (url === "/api/conversations") return Response.json([]);
    if (url === "/api/conversations/c1") return Response.json({ conversation, turns: [], tasks: [] });
    if (url === "/api/conversations/c1/attachments") return Response.json(attachment);
    if (url === "/api/conversations/c1/messages") return Response.json({ id: "message" });
    return new Response("", { status: 404 });
  });
  vi.stubGlobal("fetch", fetch);
  const panel = () => (
    <TooltipProvider>
      <SidebarProvider>
        <ChatPanel settings={{ status: "ready", settings: chatSettings }} projectNames={new Map()} visible
          onNavigate={() => {}} />
      </SidebarProvider>
    </TooltipProvider>
  );
  const posted = () => fetch.mock.calls.filter(([url]) => url === "/api/conversations/c1/messages")
    .map(([, options]) => JSON.parse(options?.body as string).message);
  const first = render(panel());
  emit({ kind: "turnStarted", message: oldMessage, mode: "dispatch", model });
  emit({ kind: "error", message: "合成轮次失败" });
  emit({ kind: "turnFinished", outcome: { kind: "failed", message: "合成轮次失败" }, pages: [], cells: 0 });
  const restore = await screen.findByRole("button", { name: "编辑原请求" });
  fireEvent.change(first.container.querySelector('input[type="file"]')!, { target: { files: [localFile] } });
  expect(screen.getByRole("button", { name: `移除 ${attachment.name}` })).toBeVisible();
  fireEvent.click(restore);
  expect(screen.getByText(/保留现有内容/)).toBeVisible();
  expect(posted()).toEqual([]);

  first.unmount();
  const second = render(panel());
  const input = await screen.findByRole("combobox", { name: "消息" });
  expect(input).toHaveValue(unsent);
  expect(screen.getByRole("button", { name: `移除 ${attachment.name}` })).toBeVisible();
  await vi.waitFor(() => expect(screen.getByRole("button", { name: "发送" })).toHaveAttribute("aria-disabled", "false"));
  await act(async () => { fireEvent.keyDown(input, { key: "Enter" }); });
  expect(posted()).toEqual([{ text: unsent, mentions: [], attachments: [attachment] }]);
  expect(input).toHaveValue("");
  expect(sessionStorage.getItem(key)).toBeNull();

  second.unmount();
  render(panel());
  expect(await screen.findByRole("combobox", { name: "消息" })).toHaveValue("");
  expect(screen.queryByRole("button", { name: `移除 ${attachment.name}` })).not.toBeInTheDocument();
});

function historyFixture(foreign = false) {
  const first = { ...conversation, title: "待删会话甲", projectId: "p1" };
  const second = { ...conversation, id: "c2", title: "正在写的会话乙", projectId: foreign ? "p2" : "p1" };
  const draft = "不能被旧会话的删除回执打断";
  localStorage.setItem("sop-studio.conversation", first.id);
  sessionStorage.setItem("sop-studio.draft:c2", JSON.stringify({ text: draft }));
  vi.stubGlobal("EventSource", FakeSource);

  let finish!: (status: number) => void;
  let deleted = false;
  const reply = new Promise<Response>((resolve) => {
    finish = (status) => {
      deleted = status === 204;
      resolve(deleted ? new Response(null, { status }) : Response.json({ error: "有未处理的待确认草稿" }, { status }));
    };
  });
  const fetch = vi.fn(async (url: string, options?: RequestInit) => {
    if (url === "/api/conversations") return Response.json(deleted ? [second] : [first, second]);
    if (url === "/api/conversations/c1" && options?.method === "DELETE") return reply;
    if (url === "/api/conversations/c1") return Response.json({ conversation: first, turns: [], tasks: [] });
    if (url === "/api/conversations/c2") return Response.json({ conversation: second, turns: [], tasks: [] });
    return new Response("", { status: 404 });
  });
  vi.stubGlobal("fetch", fetch);
  render(
    <TooltipProvider>
      <SidebarProvider>
        <ChatPanel settings={{ status: "ready", settings: chatSettings }}
          projectNames={new Map([["p1", "工艺甲"], ["p2", "工艺乙"]])}
          visible onNavigate={() => {}} />
      </SidebarProvider>
    </TooltipProvider>,
  );
  return { draft, first, second, fetch, finish };
}

it("删除当前会话接受实际 204 无响应体，移除记录并打开空白对话", async () => {
  const { first, fetch, finish } = historyFixture();
  expect(await screen.findByRole("heading", { name: first.title, level: 2 })).toBeVisible();
  fireEvent.click(screen.getByRole("button", { name: "对话历史" }));
  fireEvent.click(await screen.findByRole("button", { name: `删除对话 ${first.title}` }));
  expect(fetch).toHaveBeenCalledWith("/api/conversations/c1", expect.objectContaining({ method: "DELETE" }));

  await act(async () => { finish(204); });
  expect(screen.queryByRole("alert")).not.toBeInTheDocument();
  expect(screen.getByRole("heading", { name: "Agent", level: 2 })).toBeVisible();
  expect(screen.queryByRole("button", { name: `删除对话 ${first.title}` })).not.toBeInTheDocument();
  expect(localStorage.getItem("sop-studio.conversation")).toBeNull();
});

it.each([false, true])("迟到的 204 不会重置后来打开的对话（跨工程：%s）", async (foreign) => {
  const { draft, first, second, finish } = historyFixture(foreign);
  expect(await screen.findByRole("heading", { name: first.title, level: 2 })).toBeVisible();
  fireEvent.click(screen.getByRole("button", { name: "对话历史" }));
  fireEvent.click(await screen.findByRole("button", { name: `删除对话 ${first.title}` }));
  if (foreign) expect(screen.getByRole("heading", { name: "工艺乙", level: 3 })).toBeVisible();
  fireEvent.click(screen.getByRole("button", { name: new RegExp(`^${second.title}`) }));
  expect(await screen.findByRole("heading", { name: second.title, level: 2 })).toBeVisible();
  expect(screen.getByRole("combobox", { name: "消息" })).toHaveValue(draft);

  await act(async () => { finish(204); });
  expect(screen.queryByRole("alert")).not.toBeInTheDocument();
  expect(screen.getByRole("heading", { name: second.title, level: 2 })).toBeVisible();
  expect(screen.getByRole("combobox", { name: "消息" })).toHaveValue(draft);
  expect(localStorage.getItem("sop-studio.conversation")).toBe(second.id);
  fireEvent.click(screen.getByRole("button", { name: "对话历史" }));
  expect(screen.queryByRole("button", { name: `删除对话 ${first.title}` })).not.toBeInTheDocument();
  expect(screen.getByRole("button", { name: new RegExp(`^${second.title}`) })).toHaveAttribute("aria-current", "true");
});

it("409 保留当前对话和记录，并显示具体的待确认原因", async () => {
  const { first, finish } = historyFixture();
  expect(await screen.findByRole("heading", { name: first.title, level: 2 })).toBeVisible();
  fireEvent.click(screen.getByRole("button", { name: "对话历史" }));
  fireEvent.click(await screen.findByRole("button", { name: `删除对话 ${first.title}` }));

  await act(async () => { finish(409); });
  expect(screen.getByRole("alert")).toHaveTextContent("有未处理的待确认草稿");
  expect(screen.getByRole("heading", { name: first.title, level: 2 })).toBeVisible();
  expect(screen.getByRole("button", { name: `删除对话 ${first.title}` })).toBeInTheDocument();
  expect(localStorage.getItem("sop-studio.conversation")).toBe(first.id);
});

it("已有历史等待事件补发时不假装空对话，断线重试保留草稿", async () => {
  const prior = { ...conversation, title: "已有工序会话" };
  localStorage.setItem("sop-studio.conversation", prior.id);
  vi.stubGlobal("EventSource", FakeSource);
  vi.stubGlobal("fetch", vi.fn(async (url: string) => {
    if (url === "/api/conversations") return Response.json([prior]);
    if (url === "/api/conversations/c1") return Response.json({ conversation: prior,
      turns: [{ id: "c1-t1", conversationId: prior.id, seq: 1, mode: prior.mode, model, startedAt: prior.createdAt }], tasks: [] });
    return new Response("", { status: 404 });
  }));
  render(
    <TooltipProvider><SidebarProvider>
      <ChatPanel settings={{ status: "ready", settings: chatSettings }} projectNames={new Map()} visible
        onNavigate={() => {}} />
    </SidebarProvider></TooltipProvider>,
  );
  expect(await screen.findByRole("heading", { name: prior.title })).toBeVisible();
  expect(screen.queryByRole("heading", { name: "开始新对话" })).not.toBeInTheDocument();
  expect(screen.getByRole("status", { name: "读取对话记录" })).toBeVisible();
  const draft = screen.getByRole("combobox", { name: "消息" });
  fireEvent.change(draft, { target: { value: "继续写工序草稿" } });

  act(() => {
    FakeSource.current!.readyState = FakeSource.CLOSED;
    FakeSource.current!.onerror?.();
  });
  expect(await screen.findByText("和 Studio 的连接断了")).toBeVisible();
  fireEvent.click(screen.getByRole("button", { name: /^重试$/ }));
  expect(await screen.findByRole("status", { name: "读取对话记录" })).toBeVisible();
  emit({ kind: "turnStarted", message: { text: "此前的工序请求", mentions: [], attachments: [] }, mode: "dispatch", model });
  expect(await screen.findByText("此前的工序请求")).toBeVisible();
  expect(screen.queryByRole("status", { name: "读取对话记录" })).not.toBeInTheDocument();
  expect(draft).toHaveValue("继续写工序草稿");

  fireEvent.keyDown(window, { key: "n", ctrlKey: true });
  expect(await screen.findByRole("heading", { name: "开始新对话" })).toBeVisible();
});

it("迟到的旧停止错误不会解锁新一轮，草稿中可重试真正没送达的停止", async () => {
  localStorage.setItem("sop-studio.conversation", "c1");
  vi.stubGlobal("EventSource", FakeSource);
  const stops: Array<(response: Response) => void> = [];
  vi.stubGlobal("fetch", vi.fn(async (url: string) => {
    if (url === "/api/conversations") return Response.json([conversation]);
    if (url === "/api/conversations/c1") return Response.json({ conversation, turns: [], tasks: [] });
    if (url === "/api/conversations/c1/stop") return new Promise<Response>((resolve) => { stops.push(resolve); });
    return new Response("", { status: 404 });
  }));
  render(
    <TooltipProvider><SidebarProvider>
      <ChatPanel settings={{ status: "ready", settings: chatSettings }} projectNames={new Map()} visible
        onNavigate={() => {}} />
    </SidebarProvider></TooltipProvider>,
  );
  emit({ kind: "turnStarted", message: { text: "旧轮次", mentions: [], attachments: [] }, mode: "dispatch", model });
  fireEvent.click(await screen.findByRole("button", { name: "停止本轮" }));
  expect(stops).toHaveLength(1);
  emit({ kind: "reply", text: "旧轮的合法末尾结果" });
  emit({ kind: "turnFinished", outcome: { kind: "completed" }, pages: [], cells: 0 });
  expect(await screen.findByText("旧轮的合法末尾结果")).toBeVisible();
  expect(screen.queryByText(/已停止/)).not.toBeInTheDocument();

  emit({ kind: "turnStarted", message: { text: "新轮次", mentions: [], attachments: [] }, mode: "dispatch", model }, "c1-t2");
  fireEvent.click(await screen.findByRole("button", { name: "停止本轮" }));
  expect(stops).toHaveLength(2);
  await act(async () => { stops[0]!(Response.json({ error: "旧轮已结束" }, { status: 409 })); });
  expect(screen.queryByText("旧轮已结束")).not.toBeInTheDocument();
  expect(screen.getByRole("button", { name: "停止本轮" })).toHaveAttribute("aria-disabled", "true");

  const input = screen.getByRole("combobox", { name: "消息" });
  fireEvent.change(input, { target: { value: "保留正在写的内容" } });
  await act(async () => { stops[1]!(Response.json({ error: "新轮停止未送达" }, { status: 503 })); });
  expect(await screen.findByText(/未收到停止请求确认/)).toBeVisible();
  fireEvent.click(screen.getByRole("button", { name: "再尝试停止" }));
  expect(stops).toHaveLength(3);
  await act(async () => { stops[2]!(Response.json(null)); });
  expect(screen.getByRole("button", { name: "停止本轮" })).toHaveAttribute("aria-disabled", "true");
  expect(screen.queryByText(/已停止/)).not.toBeInTheDocument();

  emit({ kind: "turnFinished", outcome: { kind: "stopped" }, pages: [], cells: 0 }, "c1-t2");
  expect(await screen.findByText(/已停止/)).toBeVisible();
  expect(screen.queryByRole("button", { name: "停止本轮" })).not.toBeInTheDocument();
  expect(input).toHaveValue("保留正在写的内容");
  expect(screen.getByText("旧轮的合法末尾结果")).toBeVisible();
});

it("点击对话标题可原位改名，Enter 提交 PATCH 并刷新标题", async () => {
  localStorage.setItem("sop-studio.conversation", "c1");
  vi.stubGlobal("EventSource", FakeSource);
  let current = { ...conversation };
  const fetch = vi.fn(async (url: string, init?: RequestInit) => {
    if (url === "/api/conversations") return Response.json([current]);
    if (url === "/api/conversations/c1" && init?.method === "PATCH") {
      const body = JSON.parse(init.body as string) as { title: string };
      current = { ...current, title: body.title };
      return Response.json(current);
    }
    if (url === "/api/conversations/c1") return Response.json({ conversation: current, turns: [], tasks: [] });
    return new Response("", { status: 404 });
  });
  vi.stubGlobal("fetch", fetch);
  render(
    <TooltipProvider><SidebarProvider>
      <ChatPanel settings={{ status: "ready", settings: chatSettings }} projectNames={new Map()} visible
        onNavigate={() => {}} />
    </SidebarProvider></TooltipProvider>,
  );
  expect(await screen.findByRole("heading", { name: "对话", level: 2 })).toBeVisible();
  fireEvent.click(screen.getByRole("button", { name: "编辑对话标题" }));
  const input = screen.getByRole("textbox", { name: "编辑对话标题" });
  expect(input).toHaveFocus();
  fireEvent.change(input, { target: { value: "新工序对话" } });
  fireEvent.keyDown(input, { key: "Enter" });
  await vi.waitFor(() => {
    const patch = fetch.mock.calls.find(([url, init]) => url === "/api/conversations/c1" && init?.method === "PATCH");
    expect(patch).toBeDefined();
    expect(JSON.parse(patch![1]?.body as string)).toEqual({ title: "新工序对话" });
  });
  expect(await screen.findByRole("heading", { name: "新工序对话", level: 2 })).toBeVisible();
});
