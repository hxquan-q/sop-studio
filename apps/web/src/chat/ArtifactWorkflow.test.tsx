import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import { App } from "../App";
import type { ChatEvent } from "../model/ChatEvent";
import type { EventBody } from "../model/EventBody";
import type { Page } from "../model/Page";
import type { Project } from "../model/Project";
import type { Revision } from "../model/Revision";
import type { WorkbookArtifact } from "../model/WorkbookArtifact";
import { routeHref } from "../lib/route";
import { replay } from "./replay";
import { readDirectory } from "./turnNavigation";

const model = { providerId: "p", model: "local" };
const pid = "project", pageId = "second", panelId = "Panel_second_1", at = "2026-01-01T00:00:00Z";
const image = "media/0123456789abcdef.png", digest = "a".repeat(64);
const project: Project = { id: pid, name: "装配项目", model: "", revision: "", book: [], views: [], datums: [], substitutions: [],
  route: [{ id: "op", code: "20", name: "定位盖板", kind: "assembly", keyStation: false, noNewMaterial: false, state: { kind: "draft" } }] };
const sheet: Page = {
  id: pageId, operationId: "op", sheetName: "装配续页", layoutId: "", header: { product: "", operationCode: "20",
    operationName: "定位盖板", hsf: false, esd: false, keyStation: false }, steps: [], materials: [], tools: [], callouts: [],
  mutualCheck: [], selfCheck: [], notes: [], technicalRequirements: [], parameters: [], overrides: [], signoff: {}, history: [],
  panels: [{ id: panelId, viewId: panelId, image, rect: { x: 0, y: 0, cx: 2000, cy: 1000 } }],
  document: { number: "", templateNo: "", page: 2, pages: 2 },
};
const record = (n: number): Revision => ({ number: n, origin: { kind: "generated" }, createdAt: at,
  file: { path: `r/${n}.xlsx`, size: 65536, sha256: n === 1 ? digest : "b".repeat(64) } });
const wb = { projectId: pid, revision: 1, sha256: digest };
const write: Extract<EventBody, {kind: "write"}> = { kind: "write", write: {
  id: "W1", projectId: pid, pageId, turnId: "turn", actor: { kind: "agent", model },
  target: { kind: "panel", id: panelId }, before: "", after: image, rationale: "按路线配图", sources: [],
  baseVersion: 1, at, state: { kind: "draft" },
} };
function evt(body: EventBody, seq: number, turnId = "turn"): ChatEvent {
  return { body, seq, turnId, at, conversationId: "con", actor: { kind: "agent", model } };
}
const start: EventBody = { kind: "turnStarted", mode: "dispatch", message: { text: "生成配图和工作簿", mentions: [], attachments: [] }, model };
const tool = (tool = "generate"): Extract<EventBody, { kind: "toolCall" }> => ({ kind: "toolCall", callId: "call", tool, title: "整理工作簿", input: "{}" });
const result = (workbook?: WorkbookArtifact): Extract<EventBody, {kind: "toolResult"}> => ({ kind: "toolResult", callId: "call", outcome: { kind: "ok" }, pages: [], output: JSON.stringify(wb), workbook });
const finish: EventBody = { kind: "turnFinished", outcome: { kind: "completed" }, pages: [pageId], cells: 1 };
const events = (book = wb) => [start, write, tool(), result(book), finish].map((body, i) => evt(body, i + 1));

function serve({ owner = pid, version = image, book = wb, stream = events(book) }: {
  owner?: string; version?: string; book?: WorkbookArtifact; stream?: ChatEvent[];
} = {}) {
  localStorage.setItem("sop-studio.conversation", "con");
  localStorage.setItem("sop-studio.workbench-mode", "agent");
  const convo = { id: "con", title: "盖板装配", projectId: owner, mode: "dispatch", model, createdAt: at, updatedAt: at };
  const fetcher = vi.fn(async (url: string, _init?: RequestInit) => {
    if (url === "/api/render?projectId=project") return Response.json({ available: false });
    if (url === "/api/projects") return Response.json([project]);
    if (url === "/api/projects/project") return Response.json(project);
    if (url === "/api/projects/project/pages") return Response.json([
      { ...sheet, id: "first", sheetName: "首页", panels: [] },
      { ...sheet, panels: sheet.panels.map((p) => ({ ...p, image: version })) },
    ]);
    if (url === "/api/projects/project/review") return Response.json({ history: {
      subject: pid, revisions: [record(1), record(2)], audits: [], diffs: [], confirmations: [], signatures: [] }, gates: [] });
    if (url === "/api/conversations/con/messages" && _init?.method === "POST") return Response.json({ id: "next" });
    if (url === "/api/conversations/con") return Response.json({ conversation: convo, turns: [], tasks: [] });
    if (url === "/api/conversations") return Response.json([convo]);
    if (url === "/api/chat/settings") return Response.json({ providers: [{ id: "p", name: "本地", baseUrl: "", keySet: true,
      models: [{ id: "local", vision: false, contextWindow: 8192, maxOutputTokens: 1024 }] }], subAgents: 1,
      limits: { subAgentsDefault: 1, subAgentsMax: 2, subAgentsMin: 1 } });
    if (url.endsWith("/drafts") || url.endsWith("/comments") || url.endsWith("/proposals")) return Response.json([]);
    return new Response(null, { status: 404 });
  });
  vi.stubGlobal("fetch", fetcher);
  vi.stubGlobal("EventSource", class {
    onmessage?: (msg: { data: string }) => void;
    closed = false;
    constructor() { queueMicrotask(() => { if (!this.closed) stream.forEach((e) => this.onmessage?.({ data: JSON.stringify(e) })); }); }
    close() { this.closed = true; }
  });
  return fetcher;
}
const width = window.innerWidth;
const hydrated = { timeout: 6000 };
afterEach(() => { cleanup(); localStorage.clear(); window.history.replaceState(null, "", "/");
  Object.defineProperty(window, "innerWidth", { configurable: true, value: width }); vi.unstubAllGlobals(); });

it("工程师从对话定位续页第二图位并查看历史 XLSX，全程不写项目", async () => {
  Object.defineProperty(window, "innerWidth", { configurable: true, value: 390 });
  const fetcher = serve();
  render(<App />);
  const output = await screen.findByRole("group", { name: "SOP 工作簿 · R1" }, hydrated);
  expect(within(output).getByRole("link", { name: "下载 XLSX · R1 · 装配项目" })).toHaveAttribute("href", "/api/projects/project/revisions/1/file");
  expect(screen.queryByRole("button", { name: /继续修改/ })).toBeNull();
  const panel = await screen.findByRole("link", { name: /定位图位 · 20 定位盖板 · 装配续页 · 图位 2/ }, hydrated);
  const panelHref = panel.getAttribute("href")!;
  expect(panel).toHaveTextContent("定位图位");
  expect(panelHref).toMatch(/^\/\?project=project#\/operation\/op\/second\?/);
  fireEvent.click(panel);
  expect(location.pathname + location.search + location.hash).toBe(panelHref);
  const dock = await screen.findByRole("complementary", { name: "工序检查器" });
  await waitFor(() => expect(dock).toHaveFocus());
  expect(within(dock).getByRole("img", { name: "当前工序配图" })).toHaveAttribute("src", `/api/projects/project/files/${image}`);
  expect(screen.getByRole("article", { name: "作业指导书 · 装配续页" })).toBeInTheDocument();
  fireEvent.click(within(dock).getByRole("button", { name: "返回纸面" }));
  await waitFor(() => expect(window.location.hash).toBe("#/operation/op/second"));
  fireEvent.click(screen.getByRole("radio", { name: "只看 Agent" }));
  const workbook = await screen.findByRole("link", { name: "查看修订 R1 · 装配项目" });
  expect(workbook).toHaveAttribute("href", "/?project=project#/review/1");
  expect(workbook).toHaveTextContent("查看修订 R1");
  fireEvent.click(workbook);
  expect(location.pathname + location.search + location.hash).toBe(workbook.getAttribute("href"));
  const detail = await screen.findByRole("region", { name: /修订 R1/ });
  const landing = await screen.findByRole("region", { name: "当前修订 R1" });
  await waitFor(() => expect(landing).toHaveFocus());
  expect(within(detail).getByRole("link", { name: "下载 XLSX" })).toHaveAttribute("href", "/api/projects/project/revisions/1/file");
  expect(window.location.hash).toBe("#/review/1");
  expect(fetcher.mock.calls.every(([, init]) => !init?.method || init.method === "GET")).toBe(true);
});

it.each([false, true])("完成后只把本轮最后核验的 XLSX 放在回复和改动之后，首个操作直接下载原修订（上下文整理：%s）", async (compact) => {
  const current = { ...wb, revision: 2, sha256: record(2).file.sha256 };
  const stream: EventBody[] = [
    start, write, tool(), result(wb),
    { ...tool(), callId: "second" }, { ...result(current), callId: "second" },
    ...(compact ? [{ kind: "compacted" } as const] : []),
    { ...tool("review"), callId: "review" }, { ...result(), callId: "review" },
    { kind: "reply", text: "已生成可编辑草稿。" }, finish,
  ];
  const timeline = stream.map((body, i) => evt(body, i + 1));
  const fetcher = serve({ stream: timeline });
  render(<App />);
  const latest = await screen.findByRole("group", { name: "SOP 工作簿 · R2" }, hydrated);
  const prior = screen.getByRole("group", { name: "SOP 工作簿 · R1" });
  const reply = screen.getByText("已生成可编辑草稿。");
  const changes = screen.getByRole("button", { name: "撤回本轮" });
  const precedes = (a: HTMLElement, b: HTMLElement) => Boolean(a.compareDocumentPosition(b) & Node.DOCUMENT_POSITION_FOLLOWING);
  expect(precedes(prior, reply)).toBe(true);
  expect(precedes(reply, latest)).toBe(true);
  expect(precedes(changes, latest)).toBe(true);
  expect(latest.parentElement).toHaveAttribute("id", "transcript:turn:6");
  const entry = readDirectory({ state: replay(timeline), feedAvailable: true, stopping: false, cid: "con", conversationProject: pid,
    ws: { projectId: pid, project, pages: [sheet], revisions: [record(1), record(2)] } }).find((row) => row.title === "SOP 工作簿 · R2");
  expect(entry?.focusId).toBe(latest.parentElement!.id);
  expect(latest.closest("[data-message-id]")).toHaveAttribute("data-message-id", entry?.messageId);
  const [download, review] = within(latest).getAllByRole("link");
  expect(download).toHaveAccessibleName("下载 XLSX · R2 · 装配项目");
  expect(download).toHaveAttribute("href", "/api/projects/project/revisions/2/file");
  expect(download).toHaveAttribute("data-variant", "default");
  expect(review).toHaveAttribute("href", "/?project=project#/review/2");
  expect(within(prior).getByRole("link", { name: /下载 XLSX/ })).toHaveAttribute("href", "/api/projects/project/revisions/1/file");
  expect(fetcher.mock.calls.some(([url, init]) => url.endsWith("/file") || (init?.method && init.method !== "GET"))).toBe(false);
});

it("从本轮交付对照 R2 续改，摘要只用公开标题，编辑后仍发到原对话", async () => {
  const current = { ...wb, revision: 2, sha256: record(2).file.sha256 };
  const bodies: EventBody[] = [
    start, tool(), result(current),
    { ...tool("review"), callId: "check", title: "复审工作簿", input: "synthetic-private-input" },
    { ...result(), callId: "check", output: "synthetic-private-result" }, finish,
  ];
  const fetcher = serve({ stream: bodies.map((body, index) => evt(body, index + 1)) });
  render(<App />);
  const revise = await screen.findByRole("button", { name: "对照 R2 继续修改" }, hydrated);
  const trace = screen.getByRole("group", { name: "执行记录" });
  expect(trace).not.toHaveAttribute("open");
  expect(trace.querySelector("summary")).toHaveTextContent("复审工作簿");
  expect(trace).not.toHaveTextContent("synthetic-private");
  const input = screen.getByLabelText("消息") as HTMLTextAreaElement;
  const file = new File(["sample"], "补充.txt", { type: "text/plain" });
  fireEvent.change(document.querySelector('input[type="file"][multiple]')!, { target: { files: [file] } });
  fireEvent.click(revise);
  expect(input).toHaveValue("");
  const remove = screen.getByRole("button", { name: "移除 补充.txt" });
  expect(screen.getByText(/保留现有内容，请先处理后再续改/)).toBeVisible();
  fireEvent.click(remove);
  fireEvent.click(revise);
  expect(input).toHaveFocus();
  expect(input.value).toMatch(/对照.*R2.*草稿/);
  const text = input.value + "把盖板装配拆成两步。";
  fireEvent.change(input, { target: { value: text } });
  expect(screen.queryByRole("button", { name: /继续修改/ })).toBeNull();
  const writes = () => fetcher.mock.calls.filter(([, init]) => init?.method && init.method !== "GET");
  expect(writes()).toHaveLength(0);
  fireEvent.click(screen.getByRole("button", { name: "发送" }));
  await waitFor(() => expect(writes()).toHaveLength(1));
  const [url, init] = writes()[0]!;
  expect(url).toBe("/api/conversations/con/messages");
  expect(JSON.parse(init!.body as string)).toEqual({
    mode: "dispatch", model, interrupt: false, message: { text, mentions: [], attachments: [] },
  });
});

it("历史图片或文件摘要不一致时不提供入口，旧图位链接也不打开替代图", async () => {
  serve({ version: "media/ffffffffffffffff.png", book: { ...wb, sha256: "c".repeat(64) } });
  render(<App />);
  expect(await screen.findByText("当前项目中未匹配到此版本的配图", {}, hydrated)).toBeInTheDocument();
  expect(screen.getByText("当前项目中未匹配到此修订的文件摘要")).toBeInTheDocument();
  expect(screen.queryByRole("link", { name: /定位图位|查看修订|下载 XLSX/ })).not.toBeInTheDocument();
  expect(screen.queryByRole("button", { name: /预览 工序配图/ })).not.toBeInTheDocument();
  window.location.hash = routeHref({ page: "operation", operationId: "op", pageId, panelFocus: { id: panelId, projectId: pid, image } });
  expect(await screen.findByText("找不到此版本的工序配图")).toBeVisible();
  expect(screen.queryByRole("complementary", { name: "工序检查器" })).not.toBeInTheDocument();
});

it("已打开其他项目的对话时不显示产物操作，也不读取那段对话的图", async () => {
  serve({ owner: "another-project" });
  render(<App />);
  await screen.findByText(/这段对话属于项目/, {}, hydrated);
  await screen.findByText("生成配图和工作簿", {}, hydrated);
  expect(screen.queryByRole("group", { name: /工序配图|SOP 工作簿/ })).not.toBeInTheDocument();
  expect(screen.queryByRole("link", { name: /定位图位|查看修订|下载 XLSX/ })).not.toBeInTheDocument();
  expect(screen.queryByRole("button", { name: /预览 工序配图/ })).not.toBeInTheDocument();
});

it("不从显示文本、失败结果、跨轮编号或其他工具推断修订", () => {
  const books = (rows: ChatEvent[]) => replay(rows).items.flatMap((x) => x.kind === "turn" ? x.turn.parts : [x.block]).filter((p) => p.kind === "artifact");
  for (const [call, reply, id] of [
    [tool(), result(), "turn"], [tool("render"), result(wb), "turn"], [tool(), result(wb), "another"],
    [tool(), { ...result(wb), outcome: { kind: "failed", message: "未生成" } }, "turn"],
  ] as const) expect(books([evt(start, 1), evt(call, 2), evt(reply, 3, id)])).toEqual([]);
  expect(books([evt(start, 1), { ...evt(tool(), 2), actor: { kind: "subAgent", agentId: "other" } }, evt(result(wb), 3)])).toEqual([]);
});


it("人工撤回事件更新原卡片，不为失效图重复新增入口", () => {
  const state = replay([evt(start, 1), evt(write, 2), { ...evt({ kind: "write", write: {
    ...write.write, state: { kind: "reverted", by: "审核员", at },
  } }, 3), turnId: undefined, actor: { kind: "engineer" } }]);
  const turn = state.items[0];
  expect(turn?.kind === "turn" && turn.turn.parts).toMatchObject([{ kind: "artifact", artifact: { kind: "panel", write: { state: { kind: "reverted" } } } }]);
});

it("同一产物区只预览确切 PNG；工作簿保留修订入口、原始下载及摘要", async () => {
  const fetcher = serve();
  render(<App />);
  const cad = await screen.findByRole("group", { name: "工序配图 · 图位 2" }, hydrated);
  expect(within(cad).getByText("图位草稿")).toBeVisible();
  const preview = within(cad).getByRole("button", { name: /预览 工序配图/ });
  fireEvent.click(preview);
  const dialog = await screen.findByRole("dialog", { name: "工序配图 · 图位 2" });
  const before = within(dialog).getByAltText(/工序配图 · 图位 2/);
  expect(before).toHaveAttribute("src", `/api/projects/project/files/${image}`);
  fireEvent.error(before);
  expect(within(dialog).getByText("无法读取配图")).toBeVisible();
  fireEvent.click(within(dialog).getByRole("button", { name: "重新读取预览" }));
  const retried = within(dialog).getByAltText(/工序配图 · 图位 2/);
  expect(retried).toHaveAttribute("src", `/api/projects/project/files/${image}?preview-attempt=1`);
  fireEvent.load(retried);
  expect(retried).toBeVisible();
  expect(within(dialog).getByRole("link", { name: /^在工序定位图位 · 工序配图 · 图位 2/ }).getAttribute("href")).toMatch(/project=project#\/operation\/op\/second/);
  fireEvent.click(within(dialog).getByRole("button", { name: "关闭配图预览" }));
  await waitFor(() => expect(dialog).not.toBeInTheDocument());

  const workbook = screen.getByRole("group", { name: "SOP 工作簿 · R1" });
  expect(within(workbook).getByText("已归档")).toBeVisible();
  expect(within(workbook).queryByRole("button", { name: /预览/ })).not.toBeInTheDocument();
  expect(within(workbook).getByRole("link", { name: "下载 XLSX · R1 · 装配项目" })).toHaveAttribute("href", "/api/projects/project/revisions/1/file");
  const evidence = within(workbook).getByRole("button", { name: "归档凭证" });
  expect(evidence).toHaveAttribute("aria-expanded", "false");
  fireEvent.click(evidence);
  expect(within(workbook).getByText(digest)).toBeVisible();
  expect(fetcher.mock.calls.every(([, options]) => !options?.method || options.method === "GET")).toBe(true);
});

it("同一图位 PNG 可独立预览和重读；关闭还原焦点，定位仍到确切续页", async () => {
  const fetcher = serve();
  render(<App />);
  const preview = await screen.findByRole("button", { name: "预览 工序配图 · 图位 2：20 定位盖板 · 装配续页 · 装配项目" }, hydrated);
  const previous = window.location.hash;
  preview.focus();
  fireEvent.click(preview);
  const dialog = await screen.findByRole("dialog", { name: "工序配图 · 图位 2" });
  expect(within(dialog).getByText("20 定位盖板 · 装配续页 · 装配项目 · 草稿图位 PNG")).toBeVisible();
  expect(within(dialog).getByRole("status")).toHaveTextContent("正在读取配图");
  expect(dialog.querySelector("img")).toHaveAttribute("src", `/api/projects/project/files/${image}`);
  fireEvent.error(dialog.querySelector("img")!);
  expect(within(dialog).getByRole("alert")).toHaveTextContent("无法读取配图");
  expect(within(dialog).queryByRole("img")).toBeNull();
  fireEvent.click(within(dialog).getByRole("button", { name: "重新读取预览" }));
  expect(dialog.querySelector("img")).toHaveAttribute("src", `/api/projects/project/files/${image}?preview-attempt=1`);
  fireEvent.load(dialog.querySelector("img")!);
  expect(within(dialog).getByRole("img")).toBeVisible();
  expect(window.location.hash).toBe(previous);
  fireEvent.keyDown(dialog, { key: "Escape" });
  await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
  await waitFor(() => expect(preview).toHaveFocus());
  fireEvent.click(preview);
  fireEvent.click(within(await screen.findByRole("dialog")).getByRole("link", { name: /^在工序定位图位 · 工序配图 · 图位 2/ }));
  const dock = await screen.findByRole("complementary", { name: "工序检查器" });
  await waitFor(() => expect(dock).toHaveFocus());
  expect(within(dock).getByRole("img", { name: "当前工序配图" })).toHaveAttribute("src", `/api/projects/project/files/${image}`);
  expect(fetcher.mock.calls.every(([, init]) => !init?.method || init.method === "GET")).toBe(true);
});

it("归档 XLSX 不用其他版本替代预览，凭证和下载仍对应同一份修订", async () => {
  const fetcher = serve();
  render(<App />);
  const archive = within(await screen.findByRole("group", { name: "SOP 工作簿 · R1" }, hydrated));
  expect(archive.getByText("对话内不可预览 · 可下载或查看修订")).toBeVisible();
  expect(archive.queryByRole("button", { name: /预览/ })).toBeNull();
  fireEvent.click(archive.getByRole("button", { name: "归档凭证" }));
  expect(archive.getByText(digest)).toBeVisible();
  expect(archive.getByText("Studio 生成")).toBeVisible();
  expect(archive.getByRole("link", { name: "下载 XLSX · R1 · 装配项目" })).toHaveAttribute("href", "/api/projects/project/revisions/1/file");
  expect(fetcher.mock.calls.some(([url]) => url.endsWith("/revisions/1/file"))).toBe(false);
});
