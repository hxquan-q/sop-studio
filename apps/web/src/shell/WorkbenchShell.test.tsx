import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { App } from "../App";
import type { ChatSettings } from "../model/ChatSettings";
import type { Project } from "../model/Project";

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
  subAgents: 2, limits: { maxRework: 2, subAgentsMin: 1, subAgentsMax: 4, subAgentsDefault: 2 },
};

function serve(model: boolean, projects: readonly Project[] = [project]) {
  vi.stubGlobal("fetch", vi.fn(async (url: string) => {
    if (url === "/api/projects") return Response.json(projects);
    if (url === "/api/projects/work") return Response.json(project);
    if (url === "/api/projects/work/review") return Response.json({
      history: { subject: "", revisions: [], diffs: [], audits: [], confirmations: [], signatures: [] }, gates: [],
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

it("桌面默认不给未启用的 Agent 留空栏，且可以手动并排", async () => {
  width(1440);
  serve(false);
  render(<App />);
  expect(await screen.findByRole("heading", { name: "装配项目" }, { timeout: 4000 })).toBeVisible();
  expect(screen.getByRole("radio", { name: "只看画布" })).toBeChecked();
  expect(screen.queryByRole("region", { name: "对话" })).not.toBeInTheDocument();
  fireEvent.click(screen.getByRole("radio", { name: "并排显示" }));
  expect(await screen.findByRole("region", { name: "对话" })).toBeVisible();
  expect(screen.getByRole("region", { name: "产物画布" })).toBeVisible();
  expect(screen.getByRole("separator", { name: "调整 Agent 和画布宽度" })).toBeInTheDocument();
  expect(localStorage.getItem("sop-studio.workbench-mode")).toBe("split");
});

it("窄屏切换 Agent 和画布不卸载输入框或丢失草稿", async () => {
  width(390);
  serve(true);
  render(<App />);
  await screen.findByRole("heading", { name: "装配项目" }, { timeout: 4000 });
  expect(screen.queryByRole("radio", { name: "并排显示" })).not.toBeInTheDocument();
  fireEvent.click(screen.getByRole("radio", { name: "只看 Agent" }));
  const agent = await screen.findByRole("region", { name: "对话" });
  const input = await within(agent).findByLabelText("消息");
  fireEvent.change(input, { target: { value: "核对待签工序" } });
  fireEvent.click(screen.getByRole("radio", { name: "只看画布" }));
  expect(screen.queryByRole("region", { name: "对话" })).not.toBeInTheDocument();
  fireEvent.click(screen.getByRole("radio", { name: "只看 Agent" }));
  expect(within(await screen.findByRole("region", { name: "对话" })).getByLabelText("消息")).toBe(input);
  expect(input).toHaveValue("核对待签工序");
});

it("从 Agent 用键盘搜索可打开真实工序，设置返回时保留该路由", async () => {
  width(1440);
  serve(true);
  render(<App />);
  await screen.findByRole("heading", { name: "装配项目" }, { timeout: 4000 });
  fireEvent.click(screen.getByRole("radio", { name: "只看 Agent" }));
  expect(screen.queryByRole("region", { name: "产物画布" })).not.toBeInTheDocument();
  fireEvent.keyDown(window, { key: "k", ctrlKey: true });
  const search = await screen.findByRole("dialog", { name: "查找工序或修订" });
  const query = within(search).getByRole("combobox");
  fireEvent.change(query, { target: { value: "尺寸" } });
  await within(search).findByRole("option", { name: /020.*检查尺寸/ });
  expect(within(search).queryByRole("option", { name: /准备原件/ })).not.toBeInTheDocument();
  fireEvent.keyDown(query, { key: "Enter" });
  await waitFor(() => expect(window.location.hash).toBe("#/operation/measure"));
  expect(await screen.findByRole("heading", { name: "检查尺寸" })).toBeVisible();
  const sidebar = screen.getByRole("complementary", { name: "导航" });
  fireEvent.click(within(sidebar).getByRole("button", { name: "模型与设置" }));
  fireEvent.click(await screen.findByRole("button", { name: "返回工作区" }));
  expect(await screen.findByRole("heading", { name: "检查尺寸" })).toBeVisible();
  expect(window.location.hash).toBe("#/operation/measure");
});

it("移动导航退出时恢复实际打开者，不丢草稿，也不重设画布", async () => {
  width(390);
  serve(true);
  render(<App />);
  await screen.findByRole("heading", { name: "装配项目" }, { timeout: 4000 });
  fireEvent.click(screen.getByRole("radio", { name: "只看 Agent" }));
  const input = within(await screen.findByRole("region", { name: "对话" })).getByLabelText("消息");
  fireEvent.change(input, { target: { value: "继续核对该轮" } });
  const toggle = screen.getByRole("button", { name: "切换项目导航" });
  toggle.focus();
  fireEvent.click(toggle);
  const dialog = await screen.findByRole("dialog");
  await waitFor(() => expect(dialog.contains(document.activeElement)).toBe(true));
  fireEvent.keyDown(document.activeElement ?? dialog, { key: "Escape" });
  await waitFor(() => expect(toggle).toHaveFocus());
  expect(input).toHaveValue("继续核对该轮");

  input.focus();
  fireEvent.keyDown(input, { key: "b", ctrlKey: true });
  const viaShortcut = await screen.findByRole("dialog");
  await waitFor(() => expect(viaShortcut.contains(document.activeElement)).toBe(true));
  fireEvent.keyDown(document.activeElement ?? viaShortcut, { key: "Escape" });
  await waitFor(() => expect(input).toHaveFocus());
  expect(window.location.hash).toBe("");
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
