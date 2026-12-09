import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import { SidebarProvider } from "@/components/ui/sidebar";
import { TooltipProvider } from "@/components/ui/tooltip";
import type { ChatEvent } from "../model/ChatEvent";
import { ChatPanel } from "./ChatPanel";

const model = { providerId: "p", model: "m" };
const chatSettings = {
  providers: [{
    id: "p", name: "本地", baseUrl: "http://127.0.0.1:1", keySet: true,
    models: [{ id: "m", contextWindow: 8192, maxOutputTokens: 1024, vision: false }],
  }],
  subAgents: 3,
  limits: { maxRework: 3, subAgentsMin: 1, subAgentsMax: 8, subAgentsDefault: 3 },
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
function emit(body: ChatEvent["body"]) {
  seq += 1;
  const event: ChatEvent = { conversationId: "c1", seq, turnId: "c1-t1", actor: { kind: "agent", model }, at: "2026-01-01T00:00:00Z", body };
  act(() => FakeSource.current?.onmessage?.({ data: JSON.stringify(event) }));
}

afterEach(() => {
  cleanup();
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
        <ChatPanel settings={{ status: "ready", settings: chatSettings }} projectNames={new Map()} canvasOpen={false}
          onToggleCanvas={() => {}} />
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

it("重试出错的那一轮不会清掉输入框里还没发的内容", async () => {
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
        <ChatPanel settings={{ status: "ready", settings: chatSettings }} projectNames={new Map()} canvasOpen={false}
          onToggleCanvas={() => {}} />
      </SidebarProvider>
    </TooltipProvider>
  );

  const first = render(panel());
  emit({ kind: "turnStarted", message: { text: "改 A05", mentions: [], attachments: [] }, mode: "dispatch", model });
  emit({ kind: "error", message: "连不上" });
  emit({ kind: "turnFinished", outcome: { kind: "failed", message: "连不上" }, pages: [], cells: 0 });
  fireEvent.change(await screen.findByRole("combobox", { name: "消息" }), { target: { value: "先别发" } });
  fireEvent.click(await screen.findByRole("button", { name: "重试" }));
  await vi.waitFor(() => expect(fetch.mock.calls.some(([url]) => url === "/api/conversations/c1/messages")).toBe(true));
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
        <ChatPanel settings={{ status: "ready", settings: chatSettings }} projectNames={new Map()} canvasOpen={false}
          onToggleCanvas={() => {}} />
      </SidebarProvider>
    </TooltipProvider>,
  );
  emit({ kind: "turnStarted", message: { text: "改 A05", mentions: [], attachments: [] }, mode: "dispatch", model });

  fireEvent.click(await screen.findByRole("button", { name: "停止" }));
  expect(screen.getByRole("button", { name: "正在停止" })).toHaveAttribute("aria-disabled", "true");
  expect(await screen.findByText("停不下来")).toBeInTheDocument();

  fireEvent.click(await screen.findByRole("button", { name: "停止" }));
  const stopping = await screen.findByRole("button", { name: "正在停止" });
  fireEvent.click(stopping);
  fireEvent.keyDown(screen.getByRole("combobox", { name: "消息" }), { key: "Escape" });
  expect(stopCalls()).toBe(2);
  expect(screen.queryByRole("button", { name: "停止" })).toBeNull();

  emit({ kind: "turnFinished", outcome: { kind: "stopped" }, pages: [], cells: 0 });
  expect(await screen.findByRole("button", { name: "发送" })).toBeInTheDocument();
  expect(screen.queryByRole("button", { name: "正在停止" })).toBeNull();
});

it("旧轮重试不会清未发送的文字或附件；实际发送该草稿后才清", async () => {
  localStorage.setItem("sop-studio.conversation", "c1");
  vi.stubGlobal("EventSource", FakeSource);
  const oldMessage = { text: "上一轮的请求", mentions: [], attachments: [] };
  const attachment = { id: "synthetic-receipt", name: "合成待发送.csv", mediaType: "text/csv", bytes: 5 };
  const unsent = "没发送的本轮输入";
  const key = "sop-studio.draft:c1";
  sessionStorage.setItem(key, JSON.stringify({ text: unsent, mentions: [], attachments: [attachment] }));
  const fetch = vi.fn(async (url: string, _options?: RequestInit) => {
    if (url === "/api/conversations") return Response.json([]);
    if (url === "/api/conversations/c1") return Response.json({ conversation, turns: [], tasks: [] });
    if (url === "/api/conversations/c1/messages") return Response.json({ id: "message" });
    return new Response("", { status: 404 });
  });
  vi.stubGlobal("fetch", fetch);
  const panel = () => (
    <TooltipProvider>
      <SidebarProvider>
        <ChatPanel settings={{ status: "ready", settings: chatSettings }} projectNames={new Map()} canvasOpen={false}
          onToggleCanvas={() => {}} />
      </SidebarProvider>
    </TooltipProvider>
  );
  const posted = () => fetch.mock.calls.filter(([url]) => url === "/api/conversations/c1/messages")
    .map(([, options]) => JSON.parse(options?.body as string).message);
  const first = render(panel());
  emit({ kind: "turnStarted", message: oldMessage, mode: "dispatch", model });
  emit({ kind: "error", message: "合成轮次失败" });
  emit({ kind: "turnFinished", outcome: { kind: "failed", message: "合成轮次失败" }, pages: [], cells: 0 });
  const retry = await screen.findByRole("button", { name: "重试" });
  await act(async () => { fireEvent.click(retry); });
  expect(posted()).toEqual([oldMessage]);

  first.unmount();
  const second = render(panel());
  const input = await screen.findByRole("combobox", { name: "消息" });
  expect(input).toHaveValue(unsent);
  expect(screen.getByRole("button", { name: `移除 ${attachment.name}` })).toBeVisible();
  await act(async () => { fireEvent.keyDown(input, { key: "Enter" }); });
  expect(posted()).toEqual([oldMessage, { text: unsent, mentions: [], attachments: [attachment] }]);
  expect(input).toHaveValue("");
  expect(sessionStorage.getItem(key)).toBeNull();

  second.unmount();
  render(panel());
  expect(await screen.findByRole("combobox", { name: "消息" })).toHaveValue("");
  expect(screen.queryByRole("button", { name: `移除 ${attachment.name}` })).not.toBeInTheDocument();
});
