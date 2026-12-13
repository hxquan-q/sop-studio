import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { App } from "../App";
import type { ChatSettings } from "../model/ChatSettings";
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

function serve(model: boolean, projects: readonly Project[] = [project], revisions: Revision[] = []) {
  vi.stubGlobal("fetch", vi.fn(async (url: string) => {
    if (url === "/api/projects") return Response.json(projects);
    if (url === "/api/projects/work") return Response.json(project);
    if (url === "/api/projects/work/review") return Response.json({
      history: { subject: "", revisions, diffs: [], audits: [], confirmations: [], signatures: [] }, gates: [],
    });
    if (url === "/api/projects/work/pages" || url === "/api/projects/work/comments" || url === "/api/chat/conversations") {
      return Response.json([]);
    }
    if (url === "/api/render?projectId=work") return Response.json({ available: false });
    if (url === "/api/chat/settings") return model ? Response.json(settings) : Response.json({ error: "未启用" }, { status: 503 });
    return Response.json({}, { status: 404 });
  }));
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

it("未启用 Agent 时仍可直接用工作簿和项目栏", async () => {
  width(1440);
  serve(false);
  render(<App />);
  expect(await screen.findByRole("heading", { name: "准备原件" }, { timeout: 4000 })).toBeVisible();
  expect(screen.getByRole("region", { name: "对话" })).toBeVisible();
  const canvas = screen.getByRole("region", { name: "产物画布" });
  expect(canvas).toBeVisible();
  expect(within(canvas).getByRole("tab", { name: "工作簿", selected: true })).toBeInTheDocument();
  expect(screen.getByRole("separator", { name: "调整 Agent 和画布宽度" })).toBeInTheDocument();
  expect(screen.queryByRole("radio")).not.toBeInTheDocument();
  expect(screen.queryByRole("complementary", { name: "导航" })).not.toBeInTheDocument();
  expect(window.location.hash).toBe("");
});

it("窄屏切换 Agent 和画布不卸载输入框或丢失草稿", async () => {
  width(390);
  serve(true);
  render(<App />);
  await screen.findByLabelText("消息", {}, { timeout: 4000 });
  expect(screen.queryByRole("radio", { name: "并排显示" })).not.toBeInTheDocument();
  expect(screen.getByRole("radio", { name: "只看 Agent" })).toBeChecked();
  expect(screen.queryByRole("complementary", { name: "项目工作区" })).not.toBeInTheDocument();
  const agent = await screen.findByRole("region", { name: "对话" });
  const input = await within(agent).findByLabelText("消息");
  fireEvent.change(input, { target: { value: "核对待签工序" } });
  fireEvent.click(screen.getByRole("radio", { name: "只看画布" }));
  expect(screen.queryByRole("region", { name: "对话" })).not.toBeInTheDocument();
  fireEvent.click(screen.getByRole("radio", { name: "只看 Agent" }));
  expect(within(await screen.findByRole("region", { name: "对话" })).getByLabelText("消息")).toBe(input);
  expect(input).toHaveValue("核对待签工序");
});

it("空地址的整本对话不带默认工序，浏览器后退还原对话和草稿", async () => {
  width(1440);
  serve(true);
  render(<App />);
  const input = await screen.findByLabelText("消息", {}, { timeout: 4000 });
  const rail = within(screen.getByRole("complementary", { name: "项目工作区" }));
  await rail.findByRole("button", { name: /020.*检查尺寸/ });
  expect(screen.queryByRole("button", { name: "去掉焦点" })).toBeNull();
  fireEvent.change(input, { target: { value: "编制整本" } });
  fireEvent.click(rail.getByRole("button", { name: "工作簿" }));
  await waitFor(() => expect(window.location.hash).toBe("#/operation"));
  expect(await screen.findByRole("heading", { name: "准备原件" })).toBeVisible();
  window.history.back();
  await waitFor(() => expect(window.location.hash).toBe(""));
  await waitFor(() => expect(screen.queryByRole("region", { name: "产物画布" })).toBeNull());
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
  const rail = within(screen.getByRole("complementary", { name: "项目工作区" }));
  expect(rail.getByRole("button", { name: "Agent 对话" })).toHaveAttribute("aria-pressed", "true");
  expect(screen.queryByRole("region", { name: "产物画布" })).not.toBeInTheDocument();
  fireEvent.change(input, { target: { value: "核对装配顺序" } });
  fireEvent.click(rail.getByRole("button", { name: /020.*检查尺寸/ }));
  expect(await screen.findByRole("heading", { name: "检查尺寸" })).toBeVisible();
  expect(screen.getByText("当前：工序编审 · 020")).toBeVisible();
  fireEvent.click(rail.getByRole("button", { name: /^R1/ }));
  const archive = await screen.findByRole("region", { name: "当前修订 R1" });
  expect(within(archive).getByRole("heading", { name: "SOP 工作簿 · R1" })).toBeVisible();
  expect(within(archive).getByText(archived.file.sha256)).toBeVisible();
  expect(within(archive).getByRole("link", { name: "下载 XLSX" })).toHaveAttribute("href", "/api/projects/work/revisions/1/file");
  fireEvent.click(screen.getByRole("button", { name: "收起画布" }));
  expect(screen.queryByRole("region", { name: "产物画布" })).not.toBeInTheDocument();
  expect(screen.getByLabelText("消息")).toBe(input);
  expect(input).toHaveValue("核对装配顺序");
  fireEvent.click(rail.getByRole("button", { name: "工作簿" }));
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
  fireEvent.click(screen.getByRole("button", { name: "工作簿" }));
  expect(await screen.findByText("还没有项目", {}, { timeout: 4000 })).toBeVisible();
  expect(screen.getByRole("button", { name: "打开文件夹" })).toBeVisible();
  expect(screen.queryByRole("button", { name: "切换项目" })).not.toBeInTheDocument();
  const canvas = within(screen.getByRole("region", { name: "产物画布" }));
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
