import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import { App } from "./App";
import type { Page } from "./model/Page";

const desktopWidth = window.innerWidth;

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
  localStorage.clear();
  sessionStorage.clear();
  window.history.replaceState(null, "", "/");
  Object.defineProperty(window, "innerWidth", { configurable: true, value: desktopWidth });
});

const chatSettings = {
  providers: [{
    id: "p", name: "本地", baseUrl: "http://127.0.0.1:1", keySet: true,
    models: [{ id: "m", contextWindow: 8192, maxOutputTokens: 1024, vision: false }],
  }],
  subAgents: 3,
  limits: { subAgentsMin: 1, subAgentsMax: 8, subAgentsDefault: 3 },
};

type Route = (init?: RequestInit) => Response;

/** 按地址应答的 fetch；对话设置一律给一个能用的模型，没列出的地址 404。 */
function stubApi(routes: Record<string, Route>) {
  const fetch = vi.fn(async (url: string, init?: RequestInit) => {
    const route = routes[url] ?? (url.startsWith("/api/chat/") ? () => Response.json(chatSettings) : undefined);
    return route ? route(init) : new Response("", { status: 404 });
  });
  vi.stubGlobal("fetch", fetch);
  return fetch;
}

/** 只有一个项目 `p1` 的存储。 */
function oneProject(project: Record<string, unknown>, extra: Record<string, Route> = {}) {
  const full = { id: "p1", name: "样品", model: "", revision: "", route: [], book: [], views: [], datums: [], substitutions: [], ...project };
  return stubApi({
    "/api/projects": () => Response.json([full]),
    "/api/projects/p1": () => Response.json(full),
    "/api/projects/p1/pages": () => Response.json([]),
    "/api/projects/p1/review": () => Response.json({ history: { revisions: [], audits: [], diffs: [], signatures: [], confirmations: [] }, gates: [] }),
    "/api/render?projectId=p1": () => Response.json({ available: false }),
    "/api/projects/p1/comments": () => Response.json([]),
    "/api/conversations": () => Response.json([]),
    ...extra,
  });
}

const calls = (fetch: ReturnType<typeof stubApi>, url: string) => fetch.mock.calls.filter(([called]) => called === url).length;

it("演示与在线共用同一工作台；读不到夹具时工作簿显示空状态", async () => {
  window.history.replaceState(null, "", "/?demo=1");
  vi.stubGlobal("fetch", vi.fn(async () => new Response("", { status: 404 })));
  render(<App />);
  expect(await screen.findByText("未读取到项目数据")).toBeInTheDocument();
  expect(screen.getByRole("region", { name: "对话" })).toBeInTheDocument();
  expect(screen.getByRole("tab", { name: "工作簿", selected: true })).toBeInTheDocument();
  expect(screen.getByText("演示")).toBeInTheDocument();
});

it("空存储直接打开文件夹建项目", async () => {
  localStorage.setItem("sop-studio.canvas-open", "1");
  const fetch = vi.fn(async (url: string, init?: RequestInit) => {
    if (url === "/api/projects") return Response.json([]);
    if (url === "/api/folders/open" && init?.method === "POST") return new Response(JSON.stringify({ error: "停在这里" }), { status: 400 });
    return new Response("", { status: 404 });
  });
  vi.stubGlobal("fetch", fetch);
  render(<App />);
  expect(await screen.findByText("还没有项目")).toBeInTheDocument();
  fireEvent.click(within(screen.getByRole("main", { name: "画布内容" })).getByRole("button", { name: "打开文件夹" }));
  expect(await screen.findByRole("heading", { name: "打开项目文件夹" })).toBeInTheDocument();
  fireEvent.change(screen.getByLabelText("文件夹"), { target: { value: "D:/项目/样品" } });
  fireEvent.click(screen.getByRole("button", { name: "打开" }));
  expect(await screen.findByText("停在这里")).toBeInTheDocument();
  expect(fetch).toHaveBeenCalledWith("/api/folders/open", expect.objectContaining({ body: JSON.stringify({ path: "D:/项目/样品" }) }));
});

it("窄屏下切到画布再切回，输入框里的字还在", async () => {
  Object.defineProperty(window, "innerWidth", { configurable: true, value: 500 });
  stubApi({ "/api/projects": () => Response.json([]), "/api/conversations": () => Response.json([]) });
  render(<App />);
  fireEvent.click(await screen.findByRole("radio", { name: "只看 Agent" }));
  fireEvent.change(await screen.findByRole("combobox", { name: "消息" }), { target: { value: "先别发" } });

  fireEvent.click(screen.getByRole("radio", { name: "只看画布" }));
  expect(screen.queryByRole("combobox", { name: "消息" })).toBeNull();
  fireEvent.click(screen.getByRole("radio", { name: "只看 Agent" }));

  expect(screen.getByRole("combobox", { name: "消息" })).toHaveValue("先别发");
});

it("桌面选取新文件夹后，整本派活归到新项目，不沿用旧会话或抄送路径", async () => {
  const folder = "D:/项目/新装配";
  const next = { id: "p2", name: "新装配", folder, model: "", revision: "", route: [], book: [], views: [] };
  const prior = { id: "old", projectId: "p1", title: "旧项目对话", mode: "dispatch", model: { providerId: "p", model: "m" } };
  const fresh = { ...prior, id: "fresh", projectId: "p2", title: "" };
  const pick = vi.fn(async () => folder);
  vi.stubGlobal("isTauri", true);
  vi.stubGlobal("__TAURI_INTERNALS__", { invoke: pick });
  vi.stubGlobal("EventSource", class { close() {} });
  localStorage.setItem("sop-studio.conversation", prior.id);
  let opened = false;
  const fetch = oneProject({}, {
    "/api/projects": () => Response.json([{ id: "p1", name: "样品" }, ...(opened ? [next] : [])]),
    "/api/folders/open": () => { opened = true; return Response.json(next); },
    "/api/projects/p2": () => Response.json(next),
    "/api/projects/p2/pages": () => Response.json([]),
    "/api/projects/p2/comments": () => Response.json([]),
    "/api/projects/p2/review": () => Response.json({ history: { revisions: [], audits: [], diffs: [], signatures: [], confirmations: [] }, gates: [] }),
    "/api/render?projectId=p2": () => Response.json({ available: false }),
    "/api/projects/p2/folder": () => Response.json({ projectId: "p2", folder, files: [], missing: false, truncated: false,
      outputDir: "输出", import: { kind: "running", jobId: "j1", stage: "读取 STEP" } }),
    "/api/conversations": (init) => Response.json(init?.method === "POST" ? fresh : [prior]),
    "/api/conversations/old": () => Response.json({ conversation: prior, tasks: [], turns: [] }),
    "/api/conversations/fresh": () => Response.json({ conversation: fresh, tasks: [], turns: [] }),
    "/api/conversations/fresh/messages": () => Response.json({ id: "turn" }),
  });
  const writes = () => fetch.mock.calls.filter(([, init]) => init?.method && init.method !== "GET");
  render(<App />);
  await screen.findByRole("heading", { name: prior.title });
  fireEvent.change(screen.getByLabelText("消息"), { target: { value: "原对话草稿" } });
  fireEvent.keyDown(screen.getByRole("button", { name: "切换项目" }), { key: "Enter" });
  fireEvent.click(await screen.findByRole("menuitem", { name: "打开文件夹" }));
  fireEvent.click(await screen.findByRole("button", { name: "浏览" }));
  expect(await screen.findByDisplayValue(folder)).toBeVisible();
  fireEvent.click(screen.getByRole("button", { name: "打开" }));
  const status = within(await screen.findByRole("region", { name: "文件夹识别" }));
  expect(status.getByText("读取 STEP")).toBeVisible();
  await waitFor(() => expect(screen.queryByRole("region", { name: "产物画布" })).toBeNull());
  const start = await screen.findByRole("button", { name: "编制整本 SOP 草稿" });
  expect(screen.getByLabelText("消息")).toHaveValue("");
  fireEvent.click(start);
  expect(pick).toHaveBeenCalledOnce();
  expect(writes()).toHaveLength(1);
  fireEvent.click(screen.getByRole("button", { name: "发送" }));
  await waitFor(() => expect(writes()).toHaveLength(3));
  expect(writes().map(([url, init]) => [url, JSON.parse(init!.body as string)])).toMatchObject([
    ["/api/folders/open", { path: folder }],
    ["/api/conversations", { projectId: next.id, mode: "dispatch" }],
    ["/api/conversations/fresh/messages", { message: { text: expect.stringContaining("整本 SOP") }, mode: "dispatch" }],
  ]);
  expect(writes()[2]![1]!.body).not.toContain(folder);
  expect(sessionStorage.getItem("sop-studio.draft:old")).toContain("原对话草稿");
});

it("手机从空工作台打开资料目录，在项目级 Agent 核对文件后再发整本指令", async () => {
  Object.defineProperty(window, "innerWidth", { configurable: true, value: 390 });
  const folder = "/合成/装配";
  const route = [{ id: "first", name: "装配", code: "010", kind: "assembly", state: { kind: "draft" } }];
  const project = { id: "p1", name: "装配", folder, model: "", revision: "", route, book: [], views: [] };
  const conversation = { id: "new", projectId: project.id, mode: "dispatch", model: { providerId: "p", model: "m" } };
  const scan = {
    projectId: project.id, folder, missing: false, truncated: false, outputDir: "输出",
    files: [
      { path: "几何/总装.step", recognized: ["step"], source: "current" },
      { path: "受控清单.xlsx", recognized: ["route", "bom"], assigned: "bom", source: "current" },
      { path: "流程.xlsx", recognized: ["route"], source: "current" },
      { path: "版式.xlsx", recognized: ["finishedSop"] },
      { path: "未确认.xlsx", recognized: ["finishedSop", "bom"] },
      { path: "输出/上一份.xlsx", recognized: ["finishedSop"] },
    ],
    import: { kind: "imported", changed: [] },
  };
  let opened = false;
  vi.stubGlobal("EventSource", class { close() {} });
  const fetch = oneProject(project, {
    "/api/projects": () => Response.json(opened ? [project] : []),
    "/api/folders/open": () => { opened = true; return Response.json(project); },
    "/api/projects/p1/folder": () => Response.json(scan),
    "/api/conversations": (init) => Response.json(init?.method === "POST" ? conversation : []),
    "/api/conversations/new": () => Response.json({ conversation, tasks: [], turns: [] }),
    "/api/conversations/new/messages": () => Response.json({ id: "turn" }),
  });
  const writes = () => fetch.mock.calls.filter(([, init]) => init?.method && init.method !== "GET");
  render(<App />);
  await screen.findByRole("button", { name: "添加项目资料" });
  fireEvent.change(screen.getByLabelText("消息"), { target: { value: "没有项目的未发草稿" } });
  fireEvent.click(screen.getByRole("button", { name: "打开项目文件夹" }));
  fireEvent.change(await screen.findByLabelText("文件夹"), { target: { value: folder } });
  fireEvent.click(screen.getByRole("button", { name: "打开" }));

  const sources = within(await screen.findByRole("region", { name: "文件夹识别" }));
  expect(sources.getByText("几何/总装.step")).toBeVisible();
  expect(sources.getByText("受控清单.xlsx")).toBeVisible();
  expect(sources.getByText("流程.xlsx")).toBeVisible();
  expect(sources.getByText("版式.xlsx")).toBeVisible();
  expect(sources.queryByText(/未确认|上一份|合成/)).toBeNull();
  expect(window.location.search + window.location.hash).toBe("?project=p1");
  expect(screen.getByRole("radio", { name: "只看 Agent" })).toBeChecked();
  expect(screen.queryByRole("button", { name: "去掉焦点" })).toBeNull();
  expect(screen.getByLabelText("消息")).toHaveValue("");
  fireEvent.click(screen.getByRole("button", { name: "编制整本 SOP 草稿" }));
  expect(screen.getByLabelText("消息")).toHaveFocus();
  expect(writes()).toHaveLength(1);
  fireEvent.click(screen.getByRole("button", { name: "发送" }));
  await waitFor(() => expect(writes()).toHaveLength(3));
  expect(JSON.parse(writes()[1]![1]!.body as string)).toMatchObject({ projectId: "p1", mode: "dispatch" });
  const message = JSON.parse(writes()[2]![1]!.body as string).message;
  expect(message).toEqual({ text: expect.stringContaining("整本 SOP"), mentions: [], attachments: [] });
  expect(message.text).not.toContain(folder);
  expect(sessionStorage.getItem("sop-studio.draft:")).toContain("没有项目的未发草稿");
  fireEvent.click(screen.getByRole("button", { name: "新对话" }));
  fireEvent.click(await screen.findByRole("button", { name: "复制未选项目时的输入" }));
  expect(screen.getByLabelText("消息")).toHaveValue("没有项目的未发草稿");
  expect(writes()).toHaveLength(3);
});

it("重新打开当前项目的文件夹后，输入框里的字还在", async () => {
  const fetch = oneProject({}, { "/api/folders/open": () => Response.json({ id: "p1" }) });
  render(<App />);
  const switcher = await screen.findByRole("button", { name: "切换项目" });
  fireEvent.change(await screen.findByRole("combobox", { name: "消息" }), { target: { value: "先别发" } });

  fireEvent.keyDown(switcher, { key: "Enter" });
  fireEvent.click(await screen.findByRole("menuitem", { name: "打开文件夹" }));
  fireEvent.change(await screen.findByLabelText("文件夹"), { target: { value: "D:/项目/样品" } });
  fireEvent.click(screen.getByRole("button", { name: "打开" }));

  await waitFor(() => expect(screen.queryByRole("heading", { name: "打开项目文件夹" })).toBeNull());
  expect(calls(fetch, "/api/folders/open")).toBe(1);
  expect(screen.getByRole("combobox", { name: "消息" })).toHaveValue("先别发");
});

it("文件夹首次导入完成时连同库一起重读", async () => {
  let done = false;
  const fetch = oneProject({ folder: "D:/项目/样品" }, {
    "/api/projects/p1/folder": () => Response.json({
      projectId: "p1", folder: "D:/项目/样品", missing: false, files: [], truncated: false, outputDir: "输出",
      import: done ? { kind: "imported", changed: [] } : { kind: "running", jobId: "j1", stage: "读取 STEP" },
    }),
  });
  render(<App />);
  await waitFor(() => expect(within(screen.getByRole("region", { name: "产物画布" })).getByText("读取 STEP")).toBeVisible());
  const before = calls(fetch, "/api/library");

  done = true;
  fireEvent(window, new Event("focus"));

  await waitFor(() => expect(calls(fetch, "/api/library")).toBeGreaterThan(before));
});

it("从续页返回默认工序页后，切到项目再回来仍显示默认页", async () => {
  const first: Page = {
    id: "sheet-1", operationId: "op", sheetName: "样品首表", layoutId: "layout",
    header: { product: "", operationCode: "010", operationName: "样品工序", hsf: false, esd: false, keyStation: false },
    document: { number: "", templateNo: "", page: 1, pages: 2 }, signoff: {},
    materials: [], steps: [], mutualCheck: [], selfCheck: [], notes: [], technicalRequirements: [],
    parameters: [], tools: [], panels: [], callouts: [], overrides: [], history: [],
  };
  oneProject({
    route: [{ id: "op", code: "010", name: "样品工序", kind: "assembly", keyStation: false, noNewMaterial: false, state: { kind: "draft" } }],
    book: [], views: [], datums: [], substitutions: [],
  }, {
    "/api/projects/p1/pages": () => Response.json([
      first,
      { ...first, id: "sheet-2", sheetName: "样品续页", document: { ...first.document, page: 2 } },
    ]),
  });
  window.history.replaceState(null, "", "/#/operation");
  render(<App />);
  expect(await screen.findByRole("link", { name: "样品首表", current: "page" })).toBeInTheDocument();
  const canvas = within(screen.getByRole("region", { name: "产物画布" }));

  fireEvent.click(canvas.getByRole("link", { name: "样品续页" }));
  expect(await canvas.findByRole("link", { name: "样品续页", current: "page" })).toBeInTheDocument();
  window.history.back();
  expect(await canvas.findByRole("link", { name: "样品首表", current: "page" })).toBeInTheDocument();

  fireEvent.keyDown(canvas.getByRole("tab", { name: "项目设置" }), { key: "Enter" });
  expect(await canvas.findByRole("tab", { name: "项目设置", selected: true })).toBeInTheDocument();
  expect(window.location.hash).toBe("#/project");
  fireEvent.keyDown(canvas.getByRole("tab", { name: "工作簿" }), { key: "Enter" });
  expect(await canvas.findByRole("link", { name: "样品首表", current: "page" })).toBeInTheDocument();
  expect(window.location.hash).toBe("#/operation");
});

it.each(["menu", "open folder"] as const)("窄屏只看 Agent 时从 %s 进入不同项目，打开其工作簿并转移焦点", async (entry) => {
  const next = { id: "p2", name: "合成目标项目", model: "", revision: "", route: [], book: [], views: [] };
  Object.defineProperty(window, "innerWidth", { configurable: true, value: 390 });
  localStorage.setItem("sop-studio.canvas-open", "0");
  window.history.replaceState(null, "", "/?project=p1");
  let opened = entry === "menu";
  const fetch = oneProject({}, {
    "/api/projects": () => Response.json([
      { id: "p1", name: "合成来源项目", model: "", revision: "", route: [] },
      ...(opened ? [next] : []),
    ]),
    "/api/projects/p2": () => Response.json(next),
    "/api/projects/p2/pages": () => Response.json([]),
    "/api/projects/p2/review": () => Response.json({ history: {
      subject: "p2", revisions: [], audits: [], diffs: [], signatures: [], confirmations: [],
    }, gates: [] }),
    "/api/projects/p2/comments": () => Response.json([]),
    "/api/render?projectId=p2": () => Response.json({ available: false }),
    "/api/folders/open": () => { opened = true; return Response.json(next); },
  });
  render(<App />);
  const switcher = await screen.findByRole("button", { name: "切换项目" });
  expect(screen.getByRole("radio", { name: "只看 Agent" })).toBeChecked();
  switcher.focus();
  fireEvent.keyDown(switcher, { key: "Enter" });
  if (entry === "menu") {
    fireEvent.click(await screen.findByRole("menuitem", { name: next.name }));
  } else {
    fireEvent.click(await screen.findByRole("menuitem", { name: "打开文件夹" }));
    fireEvent.change(await screen.findByLabelText("文件夹"), { target: { value: "/fixture/project-two" } });
    fireEvent.click(screen.getByRole("button", { name: "打开" }));
  }

  const heading = await screen.findByRole("heading", { name: next.name });
  const content = screen.getByRole("main", { name: "画布内容" });
  expect(content).toContainElement(heading);
  expect(content).toHaveAccessibleDescription(next.name);
  await waitFor(() => expect(content).toHaveFocus());
  expect(window.location.search).toBe("?project=p2");
  expect(window.location.hash).toBe("#/operation");
  expect(screen.getByRole("radio", { name: "只看画布" })).toBeChecked();
  expect(calls(fetch, "/api/folders/open")).toBe(entry === "menu" ? 0 : 1);
});
