import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { App } from "../App";
import type { ChatEvent } from "../model/ChatEvent";
import type { ChatSettings } from "../model/ChatSettings";
import type { FolderState } from "../model/FolderState";
import type { LedgerTask } from "../model/LedgerTask";
import type { Project } from "../model/Project";
import type { Revision } from "../model/Revision";

const viewport = window.innerWidth;
const scrollMethod = Object.getOwnPropertyDescriptor(HTMLElement.prototype, "scrollIntoView");
const project: Project = {
  id: "work", name: "装配项目", model: "", revision: "", views: [], datums: [], substitutions: [], book: [],
  route: [
    { id: "prepare", code: "010", name: "准备原件", kind: "assembly", keyStation: false, noNewMaterial: false, state: { kind: "draft" } },
    { id: "measure", code: "020", name: "检查尺寸", kind: "inspection", keyStation: false, noNewMaterial: true, state: { kind: "readyForReview" } },
  ],
};
const settings: ChatSettings = {
  providers: [{ id: "provider", name: "本地服务", baseUrl: "http://127.0.0.1:9000/v1", keySet: true,
    models: [{ id: "model", contextWindow: 8192, maxOutputTokens: 1024, vision: false }] }],
  subAgents: 2, limits: { subAgentsMin: 1, subAgentsMax: 4, subAgentsDefault: 2 },
};
const revision = (number: number): Revision => ({ number, origin: { kind: "generated" }, createdAt: "2026-01-01T00:00:00Z",
  file: { path: `r/${number}.xlsx`, size: 65536, sha256: String(number).repeat(64) } });

function serve(model: boolean, projects: readonly Project[] = [project], revisions: Revision[] = [], folder?: FolderState) {
  vi.stubGlobal("fetch", vi.fn(async (url: string) => {
    if (url === "/api/projects") return Response.json(projects);
    if (url === "/api/projects/work") return Response.json(projects.find((item) => item.id === "work") ?? project);
    if (url === "/api/projects/work/folder" && folder) return Response.json(folder);
    if (url === "/api/projects/work/review") return Response.json({
      history: { subject: "", revisions, diffs: [], audits: [], confirmations: [], signatures: [] }, gates: [],
    });
    if (url === "/api/projects/work/pages" || url === "/api/projects/work/comments" || url === "/api/chat/conversations") {
      return Response.json([]);
    }
    if (url === "/api/conversations") return Response.json([]);
    if (url === "/api/render?projectId=work") return Response.json({ available: false });
    if (url === "/api/chat/settings") return model ? Response.json(settings) : Response.json({ error: "未启用" }, { status: 503 });
    return Response.json({}, { status: 404 });
  }));
}

function chooseTab(container: HTMLElement, name: string) {
  const tab = within(container).getByRole("tab", { name });
  fireEvent.keyDown(tab, { key: "Enter" });
}

function width(value: number) {
  Object.defineProperty(window, "innerWidth", { configurable: true, value });
}

beforeEach(() => Object.defineProperty(HTMLElement.prototype, "scrollIntoView", { configurable: true, value: vi.fn() }));

afterEach(() => {
  cleanup();
  width(viewport);
  if (scrollMethod) Object.defineProperty(HTMLElement.prototype, "scrollIntoView", scrollMethod);
  else Reflect.deleteProperty(HTMLElement.prototype, "scrollIntoView");
  vi.unstubAllGlobals();
  localStorage.clear();
  window.history.replaceState(null, "", "/");
});

it("未启用 Agent 时仍可直接用工作簿和右侧面板", async () => {
  width(1440);
  serve(false);
  render(<App />);
  expect(await screen.findByRole("heading", { name: "准备原件" }, { timeout: 4000 })).toBeVisible();
  expect(screen.getByRole("region", { name: "对话" })).toBeVisible();
  const canvas = screen.getByRole("region", { name: "产物画布" });
  expect(canvas).toBeVisible();
  expect(within(canvas).getByRole("tab", { name: "工作簿", selected: true })).toBeInTheDocument();
  expect(screen.getByRole("separator", { name: "调整对话和右侧面板宽度" })).toBeInTheDocument();
  expect(screen.queryByRole("radio")).not.toBeInTheDocument();
  expect(screen.queryByRole("complementary", { name: "项目工作区" })).not.toBeInTheDocument();
  const panel = screen.getByRole("complementary", { name: "右侧面板" });
  expect(within(panel).getByRole("tab", { name: "画布", selected: true })).toBeInTheDocument();
  expect(within(panel).getByRole("tab", { name: "文件" })).toBeInTheDocument();
  expect(within(panel).getByRole("tab", { name: "浏览器" })).toBeInTheDocument();
  expect(within(panel).getByRole("tab", { name: "进度" })).toBeInTheDocument();
  expect(window.location.hash).toBe("");
});

it("窄屏切换右侧面板不卸载输入框或丢失草稿，收起后焦点回到开关", async () => {
  width(390);
  serve(true);
  render(<App />);
  const input = await screen.findByLabelText("消息", {}, { timeout: 4000 });
  expect(screen.getByRole("button", { name: "展开右侧面板" })).toHaveAttribute("aria-expanded", "false");
  expect(screen.queryByRole("complementary", { name: "右侧面板" })).not.toBeInTheDocument();
  fireEvent.change(input, { target: { value: "核对待签工序" } });
  fireEvent.click(screen.getByRole("button", { name: "展开右侧面板" }));
  const panel = await screen.findByRole("complementary", { name: "右侧面板" });
  expect(panel).toBeVisible();
  expect(screen.queryByRole("region", { name: "对话" })).not.toBeInTheDocument();
  chooseTab(panel, "进度");
  within(panel).getByRole("tab", { name: "进度" }).focus();
  fireEvent.click(screen.getByRole("button", { name: "收起右侧面板" }));
  await waitFor(() => expect(screen.getByRole("button", { name: "展开右侧面板" })).toHaveFocus());
  expect(await screen.findByRole("region", { name: "对话" })).toBeVisible();
  expect(screen.getByLabelText("消息")).toBe(input);
  expect(input).toHaveValue("核对待签工序");
});

it("空地址的整本对话不带默认工序，浏览器后退还原对话和草稿", async () => {
  width(1440);
  serve(true);
  render(<App />);
  const input = await screen.findByLabelText("消息", {}, { timeout: 4000 });
  expect(screen.queryByRole("region", { name: "产物画布" })).not.toBeInTheDocument();
  expect(screen.queryByRole("button", { name: "去掉焦点" })).toBeNull();
  fireEvent.change(input, { target: { value: "编制整本" } });
  fireEvent.click(screen.getByRole("button", { name: "展开右侧面板" }));
  const panel = await screen.findByRole("complementary", { name: "右侧面板" });
  fireEvent.click(within(panel).getByRole("link", { name: "工作簿" }));
  await waitFor(() => expect(window.location.hash).toBe("#/operation"));
  expect(await screen.findByRole("heading", { name: "准备原件" })).toBeVisible();
  expect(screen.getByRole("region", { name: "产物画布" })).toBeVisible();
  window.history.back();
  await waitFor(() => expect(window.location.hash).toBe(""));
  await waitFor(() => expect(screen.queryByRole("region", { name: "产物画布" })).toBeNull());
  expect(screen.queryByRole("complementary", { name: "右侧面板" })).not.toBeInTheDocument();
  expect(screen.queryByRole("button", { name: "去掉焦点" })).toBeNull();
  expect(input).toHaveValue("编制整本");
});

it("桌面从对话按需展开工序和精确修订；收起不丢输入，重开保留工作表", async () => {
  width(1440);
  const archived = revision(1);
  archived.file.path = `revisions/${archived.file.sha256}.xlsx`;
  serve(true, [project], [archived, revision(2)]);
  render(<App />);
  const input = await screen.findByLabelText("消息", {}, { timeout: 4000 });
  expect(screen.queryByRole("region", { name: "产物画布" })).not.toBeInTheDocument();
  fireEvent.change(input, { target: { value: "核对装配顺序" } });
  fireEvent.click(screen.getByRole("button", { name: "展开右侧面板" }));
  const panel = await screen.findByRole("complementary", { name: "右侧面板" });
  expect(within(panel).getByRole("tab", { name: "文件", selected: true })).toBeInTheDocument();
  fireEvent.click(within(panel).getByRole("link", { name: "020 检查尺寸" }));
  expect(await screen.findByRole("heading", { name: "检查尺寸" })).toBeVisible();
  expect(screen.getByText("当前：工序编审 · 020")).toBeVisible();
  expect(within(panel).getByRole("tab", { name: "画布", selected: true })).toBeInTheDocument();
  chooseTab(panel, "文件");
  fireEvent.click(within(panel).getByRole("link", { name: /^R1/ }));
  const archive = await screen.findByRole("region", { name: "当前修订 R1" });
  expect(within(archive).getByRole("heading", { name: "SOP 工作簿 · R1" })).toBeVisible();
  expect(within(archive).getByText(archived.file.sha256)).toBeVisible();
  expect(within(archive).getByRole("link", { name: "下载 XLSX" })).toHaveAttribute("href", "/api/projects/work/revisions/1/file");
  chooseTab(panel, "文件");
  fireEvent.click(within(panel).getByRole("link", { name: "020 检查尺寸" }));
  expect(await screen.findByRole("heading", { name: "检查尺寸" })).toBeVisible();
  fireEvent.click(screen.getByRole("button", { name: "收起画布" }));
  expect(screen.queryByRole("region", { name: "产物画布" })).not.toBeInTheDocument();
  expect(screen.getByLabelText("消息")).toBe(input);
  expect(input).toHaveValue("核对装配顺序");
  fireEvent.click(screen.getByRole("button", { name: "展开右侧面板" }));
  expect(await screen.findByRole("heading", { name: "检查尺寸" })).toBeVisible();
});

it("键盘搜索打开真实工序；全局模型设置在设置区打开，回到工作簿时保留该工序", async () => {
  width(1440);
  serve(true);
  render(<App />);
  await screen.findByLabelText("消息", {}, { timeout: 4000 });
  fireEvent.keyDown(window, { key: "k", ctrlKey: true });
  const search = await screen.findByRole("dialog", { name: "查找工序或修订" });
  const query = within(search).getByRole("combobox");
  fireEvent.change(query, { target: { value: "尺寸" } });
  await within(search).findByRole("option", { name: /020.*检查尺寸/ });
  expect(within(search).queryByRole("option", { name: /准备原件/ })).not.toBeInTheDocument();
  fireEvent.keyDown(query, { key: "Enter" });
  await waitFor(() => expect(window.location.hash).toBe("#/operation/measure"));
  expect(await screen.findByRole("heading", { name: "检查尺寸" })).toBeVisible();

  fireEvent.click(screen.getByRole("button", { name: "模型与设置" }));
  await waitFor(() => expect(window.location.hash).toBe("#/settings"));
  const canvas = within(screen.getByRole("region", { name: "产物画布" }));
  expect(await canvas.findByRole("tab", { name: "项目设置", selected: true })).toBeInTheDocument();
  const global = within(canvas.getByRole("region", { name: "全局" }));
  expect(global.getByRole("link", { name: "模型与设置" })).toHaveAttribute("aria-current", "page");
  expect(within(canvas.getByRole("region", { name: "项目" })).queryByRole("link", { name: "模型与设置" })).not.toBeInTheDocument();

  fireEvent.keyDown(canvas.getByRole("tab", { name: "工作簿" }), { key: "Enter" });
  expect(await screen.findByRole("heading", { name: "检查尺寸" })).toBeVisible();
  expect(window.location.hash).toBe("#/operation/measure");
});

it("资料和已签修订的旧链接在项目设置中打开，修订历史可直接跳转", async () => {
  width(1440);
  serve(true, [project], [revision(1), revision(2)]);
  window.history.replaceState(null, "", "/?project=work#/review/1");
  render(<App />);
  expect(await screen.findByRole("tab", { name: "项目设置", selected: true }, { timeout: 4000 })).toBeInTheDocument();
  const canvas = within(screen.getByRole("region", { name: "产物画布" }));
  const sections = within(canvas.getByRole("navigation", { name: "设置分区" }));
  const history = within(await sections.findByRole("list", { name: "修订" }));
  expect(history.getByRole("link", { name: /^R1/ })).toHaveAttribute("aria-current", "page");
  expect(history.getByRole("link", { name: /^R2.*最新/ })).toHaveAttribute("href", "#/review/2");
  expect(await canvas.findByRole("region", { name: "当前修订 R1" })).toBeInTheDocument();

  fireEvent.click(sections.getByRole("link", { name: /^资料/ }));
  await waitFor(() => expect(window.location.hash).toBe("#/project"));
  expect(await canvas.findByRole("heading", { name: "装配项目" })).toBeVisible();
  expect(window.location.search).toBe("?project=work");
});

it("没有项目时工作簿给出打开文件夹入口，设置区只保留全局分区", async () => {
  width(1440);
  serve(true, []);
  render(<App />);
  await screen.findByLabelText("消息", {}, { timeout: 4000 });
  expect(screen.queryByRole("region", { name: "产物画布" })).not.toBeInTheDocument();
  expect(screen.getByRole("button", { name: "打开项目文件夹" })).toBeVisible();
  fireEvent.click(screen.getByRole("button", { name: "展开右侧面板" }));
  const panel = await screen.findByRole("complementary", { name: "右侧面板" });
  chooseTab(panel, "画布");
  const canvas = within(screen.getByRole("region", { name: "产物画布" }));
  expect(await canvas.findByText("还没有项目", {}, { timeout: 4000 })).toBeVisible();
  expect(canvas.getByRole("button", { name: "打开文件夹" })).toBeVisible();
  expect(screen.queryByRole("button", { name: "切换项目" })).not.toBeInTheDocument();
  fireEvent.keyDown(canvas.getByRole("tab", { name: "设置" }), { key: "Enter" });
  const sections = within(await canvas.findByRole("navigation", { name: "设置分区" }));
  expect(sections.queryByRole("region", { name: "项目" })).not.toBeInTheDocument();
  expect(sections.getByRole("link", { name: "模型与设置" })).toBeInTheDocument();
});

it("项目切换器将完整项目列表和两个原有操作放在独立分组中", async () => {
  width(390);
  const projects = [project, ...Array.from({ length: 41 }, (_, index) => ({
    ...project, id: `project-${index + 2}`, name: `合成项目 ${index + 2}`,
  }))];
  serve(false, projects);
  render(<App />);
  const trigger = await screen.findByRole("button", { name: "切换项目" });
  trigger.focus();
  fireEvent.keyDown(trigger, { key: "Enter" });
  const menu = await screen.findByRole("menu");
  const items = within(menu).getByRole("group", { name: "项目列表" });
  const actions = within(menu).getByRole("group", { name: "项目操作" });
  expect(within(items).getAllByRole("menuitem")).toHaveLength(42);
  expect(within(items).getByRole("menuitem", { name: "合成项目 42" })).toBeInTheDocument();
  expect(within(actions).getByRole("menuitem", { name: "项目信息" })).toBeInTheDocument();
  expect(within(actions).getByRole("menuitem", { name: "打开文件夹" })).toBeInTheDocument();
  fireEvent.keyDown(menu, { key: "Escape" });
  await waitFor(() => expect(trigger).toHaveFocus());
  expect(screen.queryByRole("menu")).not.toBeInTheDocument();
});

it("文件页签显示项目实际文件、资料工序和修订入口，浏览器页签输入受限地址", async () => {
  width(1440);
  const withFolder: Project = { ...project, folder: "D:/项目/装配" };
  const snapshot: FolderState = {
    projectId: "work", folder: "D:/项目/装配", missing: false, truncated: false, outputDir: "输出",
    files: [
      { path: "几何/总装.step", size: 10, modified: "2026-01-01T00:00:00Z", recognized: ["step"], source: "current" },
      { path: "bom.xlsx", size: 10, modified: "2026-01-01T00:00:00Z", recognized: ["bom"], assigned: "bom", source: "changed" },
      { path: "输出/R1.xlsx", size: 10, modified: "2026-01-01T00:00:00Z", recognized: ["finishedSop"] },
    ],
    import: { kind: "waiting", missing: ["route"], duplicated: [], ambiguous: [] },
  };
  serve(true, [withFolder], [revision(1)], snapshot);
  render(<App />);
  await screen.findByLabelText("消息", {}, { timeout: 4000 });
  fireEvent.click(screen.getByRole("button", { name: "展开右侧面板" }));
  const panel = await screen.findByRole("complementary", { name: "右侧面板" });
  const files = within(panel).getByRole("region", { name: "项目文件" });
  expect(await within(files).findByText("几何/总装.step")).toBeVisible();
  expect(within(files).getByText("bom.xlsx")).toBeVisible();
  expect(within(files).getByText("输出/R1.xlsx")).toBeVisible();
  expect(within(files).getByText("已改动")).toBeVisible();
  expect(within(files).getByText("缺少原件 · 1 项")).toBeVisible();
  expect(within(panel).getByRole("link", { name: "项目资料" })).toBeInTheDocument();
  expect(within(panel).getByRole("link", { name: "工作簿" })).toBeInTheDocument();
  expect(within(panel).getByRole("link", { name: "生成与复审" })).toBeInTheDocument();
  expect(within(panel).getByRole("link", { name: "010 准备原件" })).toBeInTheDocument();
  expect(within(panel).getByRole("link", { name: "R1 生成" })).toBeInTheDocument();

  chooseTab(panel, "浏览器");
  const address = within(panel).getByRole("textbox", { name: "网页地址" });
  fireEvent.change(address, { target: { value: "javascript:alert(1)" } });
  fireEvent.click(within(panel).getByRole("button", { name: "打开" }));
  expect(within(panel).getByRole("alert")).toBeVisible();
  expect(within(panel).queryByTitle("网页预览")).not.toBeInTheDocument();
  fireEvent.change(address, { target: { value: "https://example.com" } });
  fireEvent.click(within(panel).getByRole("button", { name: "打开" }));
  const frame = within(panel).getByTitle("网页预览");
  expect(frame).toHaveAttribute("src", "https://example.com/");
  expect(frame.getAttribute("sandbox")).toBe("");
});

const model = { providerId: "provider", model: "model" };
const task = (id: string, title: string, state: LedgerTask["state"], operationIds: string[] = []): LedgerTask => ({
  id, conversationId: "con", title, doneWhen: "", step: "draft", dependsOn: [], state, operationIds,
});

it("进度页签实时显示 ChatPanel 任务，支持取消和定位，未打开时只在顶栏提醒", async () => {
  width(1440);
  localStorage.setItem("sop-studio.conversation", "con");
  const conversation = { id: "con", projectId: "work", title: "检查任务", mode: "dispatch", model,
    createdAt: "2026-01-01T00:00:00Z", updatedAt: "2026-01-01T00:00:00Z" };
  let emit: (event: ChatEvent) => void = () => {};
  vi.stubGlobal("EventSource", class {
    static CLOSED = 2;
    readyState = 1;
    onmessage: ((message: { data: string }) => void) | null = null;
    onerror: (() => void) | null = null;
    onopen: (() => void) | null = null;
    constructor() { emit = (event) => this.onmessage?.({ data: JSON.stringify(event) }); }
    close() {}
  });
  const fetch = vi.fn(async (url: string, init?: RequestInit) => {
    if (url === "/api/projects") return Response.json([project]);
    if (url === "/api/projects/work") return Response.json(project);
    if (url === "/api/projects/work/review") return Response.json({
      history: { subject: "", revisions: [], diffs: [], audits: [], confirmations: [], signatures: [] }, gates: [],
    });
    if (url === "/api/projects/work/pages" || url === "/api/projects/work/comments") return Response.json([]);
    if (url === "/api/render?projectId=work") return Response.json({ available: false });
    if (url === "/api/chat/settings") return Response.json(settings);
    if (url === "/api/conversations") return Response.json([conversation]);
    if (url === "/api/conversations/con") return Response.json({ conversation, turns: [], tasks: [] });
    if (url === "/api/conversations/con/tasks/t2/cancel" && init?.method === "POST") {
      return Response.json(task("t2", "整理工作簿", { kind: "cancelled" }));
    }
    return Response.json({}, { status: 404 });
  });
  vi.stubGlobal("fetch", fetch);
  render(<App />);
  await screen.findByLabelText("消息", {}, { timeout: 4000 });
  const event = (seq: number, body: ChatEvent["body"]): ChatEvent => ({
    conversationId: "con", seq, turnId: "turn", actor: { kind: "agent", model }, at: "2026-01-01T00:00:00Z", body,
  });
  act(() => { emit(event(1, { kind: "task", task: task("t1", "检查尺寸", { kind: "inProgress" }, ["measure"]) })); });
  act(() => { emit(event(2, { kind: "task", task: task("t2", "整理工作簿", { kind: "todo" }) })); });
  const reminder = await screen.findByRole("button", { name: /查看进度：任务 0\/2/ });
  expect(screen.queryByRole("complementary", { name: "右侧面板" })).not.toBeInTheDocument();
  expect(within(screen.getByRole("region", { name: "对话" })).queryByText("整理工作簿")).toBeNull();
  fireEvent.click(reminder);
  const panel = await screen.findByRole("complementary", { name: "右侧面板" });
  expect(within(panel).getByRole("tab", { name: "进度", selected: true })).toBeInTheDocument();
  expect(await within(panel).findByText("整理工作簿")).toBeVisible();
  expect(within(panel).getByText("任务 0/2")).toBeVisible();
  expect(screen.queryByRole("button", { name: /查看进度/ })).not.toBeInTheDocument();

  act(() => { emit(event(3, { kind: "task", task: task("t1", "检查尺寸", { kind: "done" }, ["measure"]) })); });
  await waitFor(() => expect(within(panel).getByText("任务 1/2")).toBeVisible());
  fireEvent.click(within(panel).getByRole("button", { name: "取消 整理工作簿" }));
  await waitFor(() => expect(fetch.mock.calls.some(([url, init]) =>
    url === "/api/conversations/con/tasks/t2/cancel" && init?.method === "POST")).toBe(true));
  act(() => { emit(event(4, { kind: "task", task: task("t2", "整理工作簿", { kind: "cancelled" }) })); });
  await waitFor(() => expect(within(panel).getByText("任务 1/1")).toBeVisible());
  fireEvent.click(within(panel).getByRole("button", { name: "定位 检查尺寸" }));
  expect(await screen.findByRole("heading", { name: "检查尺寸" })).toBeVisible();
  expect(window.location.hash).toBe("#/operation/measure");
});
