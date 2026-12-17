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
  fireEvent.change(await screen.findByRole("combobox", { name: "消息" }), { target: { value: "先别发" } });

  fireEvent.click(screen.getByRole("button", { name: "展开右侧面板" }));
  expect(screen.queryByRole("combobox", { name: "消息" })).toBeNull();
  fireEvent.click(screen.getByRole("button", { name: "收起右侧面板" }));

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
  await waitFor(() => expect(screen.queryByRole("dialog", { name: "打开项目文件夹" })).not.toBeInTheDocument());
  fireEvent.click(screen.getByRole("button", { name: "展开右侧面板" }));
  const panel = within(await screen.findByRole("complementary", { name: "右侧面板" }));
  expect(await panel.findByRole("status")).toHaveTextContent("读取 STEP");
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
  await waitFor(() => expect(screen.queryByRole("dialog", { name: "打开项目文件夹" })).not.toBeInTheDocument());

  fireEvent.click(await screen.findByRole("button", { name: "展开右侧面板" }));
  const panel = within(await screen.findByRole("complementary", { name: "右侧面板" }));
  const sources = within(await panel.findByRole("region", { name: "项目文件" }));
  expect(sources.getByText("几何/总装.step")).toBeVisible();
  expect(sources.getByText("受控清单.xlsx")).toBeVisible();
  expect(sources.getByText("流程.xlsx")).toBeVisible();
  expect(sources.getByText("版式.xlsx")).toBeVisible();
  expect(sources.getByText("未确认.xlsx")).toBeVisible();
  expect(sources.getByText("输出/上一份.xlsx")).toBeVisible();
  expect(window.location.search + window.location.hash).toBe("?project=p1");
  fireEvent.click(screen.getByRole("button", { name: "收起右侧面板" }));
  expect(await screen.findByRole("region", { name: "对话" })).toBeVisible();
  expect(screen.getByRole("button", { name: "展开右侧面板" })).toHaveAttribute("aria-expanded", "false");
  expect(screen.queryByRole("button", { name: "去掉焦点" })).toBeNull();
  expect(screen.getByLabelText("消息")).toHaveValue("");
  fireEvent.click(screen.getByRole("button", { name: "编制整本 SOP 草稿" }));
  expect(screen.getByLabelText("消息")).toHaveFocus();
  expect(writes()).toHaveLength(1);
  fireEvent.click(screen.getByRole("button", { name: "发送" }));
  await waitFor(() => expect(writes()).toHaveLength(3));
  expect(JSON.parse(writes()[1]![1]!.body as string)).toMatchObject({ projectId: "p1", mode: "dispatch" });
  const message = JSON.parse(writes()[2]![1]!.body as string).message;
  expect(JSON.parse(writes()[2]![1]!.body as string).expectWorkbook).toBe(true);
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
  expect(screen.getByRole("button", { name: "展开右侧面板" })).toHaveAttribute("aria-expanded", "false");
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
  expect(screen.getByRole("button", { name: "收起右侧面板" })).toHaveAttribute("aria-expanded", "true");
  expect(calls(fetch, "/api/folders/open")).toBe(entry === "menu" ? 0 : 1);
});
it("项目切换菜单的新产品入口清掉记住的旧会话，保留历史和草稿", async () => {
  const prior = { id: "old", projectId: "p1", title: "旧项目对话", mode: "dispatch", model: { providerId: "p", model: "m" } };
  const fetch = oneProject({}, {
    "/api/conversations": () => Response.json([prior]),
    "/api/conversations/old": () => Response.json({ conversation: prior, tasks: [], turns: [] }),
    "/api/conversations/old/messages": () => Response.json({ id: "turn" }),
  });
  vi.stubGlobal("EventSource", class { close() {} });
  localStorage.setItem("sop-studio.conversation", prior.id);
  sessionStorage.setItem("sop-studio.draft:old", JSON.stringify({ text: "旧项目未发草稿", mentions: [], attachments: [] }));
  window.history.replaceState(null, "", "/?project=p1");
  render(<App />);
  expect(await screen.findByRole("heading", { name: prior.title })).toBeInTheDocument();
  expect(screen.getByRole("combobox", { name: "消息" })).toHaveValue("旧项目未发草稿");

  fireEvent.keyDown(screen.getByRole("button", { name: "切换项目" }), { key: "Enter" });
  fireEvent.click(await screen.findByRole("menuitem", { name: "新产品" }));

  await waitFor(() => expect(window.location.search).toBe("?new=1"));
  expect(window.location.hash).toBe("");
  expect(localStorage.getItem("sop-studio.conversation")).toBeNull();
  expect(sessionStorage.getItem("sop-studio.draft:old")).toContain("旧项目未发草稿");
  expect(await screen.findByText("未归项目")).toBeVisible();
  expect(screen.getByRole("combobox", { name: "消息" })).toHaveValue("");
  expect(screen.queryByRole("button", { name: "切换项目" })).not.toBeInTheDocument();
  expect(calls(fetch, "/api/projects/p1")).toBe(1);

  fireEvent.click(screen.getByRole("button", { name: "对话历史" }));
  expect(await screen.findByRole("heading", { name: "样品", level: 3 })).toBeInTheDocument();
  expect(screen.getByRole("button", { name: /^旧项目对话/ })).toBeInTheDocument();
});

it("新对话首次归入项目后原位显示局部图，点图才打开画布", async () => {
  const fresh = { id: "fresh", title: "出图", mode: "dispatch", model: { providerId: "p", model: "m" } };
  const artifact = { projectId: "p1", kind: "detail", title: "支架端部", sha256: "a".repeat(64), size: 123, sources: [], warnings: [] };
  const event = { conversationId: "fresh", turnId: "turn", at: "2026-12-01T09:00:00Z" };
  const events = [
    { ...event, seq: 1, actor: { kind: "engineer" }, body: { kind: "turnStarted", mode: fresh.mode, model: fresh.model,
      message: { text: "画出端部", mentions: [], attachments: [] } } },
    { ...event, seq: 2, actor: { kind: "agent", model: fresh.model }, body: { kind: "artifact", artifact } },
  ];
  let bound = false;
  let emit = () => {};
  vi.stubGlobal("EventSource", class {
    onmessage?: (event: { data: string }) => void;
    constructor() {
      emit = () => events.forEach((item) => this.onmessage?.({ data: JSON.stringify(item) }));
      if (bound) queueMicrotask(emit);
    }
    close() {}
  });
  const fetch = oneProject({}, {
    "/api/conversations": (init) => Response.json(init?.method === "POST" ? fresh : [fresh]),
    "/api/conversations/fresh": () => Response.json({ conversation: bound ? { ...fresh, projectId: "p1" } : fresh, tasks: [], turns: [] }),
    "/api/conversations/fresh/messages": () => Response.json({ id: "turn" }),
    "/api/projects/p1/artifacts": () => Response.json([artifact]),
  });
  window.history.replaceState(null, "", "/?new=1");
  render(<App />);
  fireEvent.change(await screen.findByRole("combobox", { name: "消息" }), { target: { value: "画出端部" } });
  fireEvent.click(screen.getByRole("button", { name: "发送" }));
  await waitFor(() => expect(calls(fetch, "/api/conversations/fresh")).toBeGreaterThan(0));
  bound = true;
  emit();
  await waitFor(() => expect(window.location.search).toBe("?project=p1"));
  expect(window.location.hash).toBe("");
  const preview = await screen.findByRole("button", { name: /支架端部/ });
  expect(screen.queryByRole("complementary", { name: "右侧面板" })).toBeNull();
  expect(localStorage.getItem("sop-studio.conversation")).toBe("fresh");
  fireEvent.click(preview);
  expect(await screen.findByRole("region", { name: "局部视图" })).toBeVisible();
});

it("无项目的新产品对话首次附件不带 projectId，打开项目取消 new 参数并支持历史往返", async () => {
  const prior = { id: "old", projectId: "p1", title: "旧项目对话", mode: "dispatch", model: { providerId: "p", model: "m" } };
  const fresh = { id: "fresh", title: "", mode: "dispatch", model: { providerId: "p", model: "m" } };
  vi.stubGlobal("EventSource", class { close() {} });
  localStorage.setItem("sop-studio.conversation", prior.id);
  sessionStorage.setItem("sop-studio.draft:old", JSON.stringify({ text: "旧草稿", mentions: [], attachments: [] }));
  const fetch = oneProject({}, {
    "/api/conversations": (init) => Response.json(init?.method === "POST" ? fresh : [prior]),
    "/api/conversations/fresh": () => Response.json({ conversation: fresh, tasks: [], turns: [] }),
    "/api/conversations/fresh/attachments": () => Response.json({ id: "a1", name: "零件说明.txt", mediaType: "text/plain", bytes: 4 }),
    "/api/conversations/fresh/messages": () => Response.json({ id: "turn" }),
    "/api/conversations/old": () => Response.json({ conversation: prior, tasks: [], turns: [] }),
  });
  window.history.replaceState(null, "", "/?new=1");
  render(<App />);
  expect((await screen.findAllByText("未归项目")).length).toBeGreaterThan(0);
  expect(localStorage.getItem("sop-studio.conversation")).toBeNull();
  expect(calls(fetch, "/api/projects/p1")).toBe(0);
  expect(screen.queryByRole("button", { name: "切换项目" })).not.toBeInTheDocument();

  const input = screen.getByRole("combobox", { name: "消息" });
  fireEvent.change(input, { target: { value: "按附件说明编制" } });
  const fileInput = document.querySelector('input[type="file"][multiple]') as HTMLInputElement;
  expect(fileInput).toBeTruthy();
  fireEvent.change(fileInput, {
    target: { files: [new File(["data"], "零件说明.txt", { type: "text/plain" })] },
  });
  expect(await screen.findByRole("button", { name: "移除 零件说明.txt" })).toBeVisible();
  const send = screen.getByRole("button", { name: "发送" });
  expect(send).toHaveAttribute("aria-disabled", "false");
  fireEvent.click(send);
  await waitFor(() => expect(calls(fetch, "/api/conversations/fresh/attachments")).toBe(1));
  await waitFor(() => expect(calls(fetch, "/api/conversations/fresh/messages")).toBe(1));
  const sent = fetch.mock.calls.find(([url]) => url === "/api/conversations/fresh/messages");
  expect(JSON.parse(sent![1]!.body as string).message).toMatchObject({
    text: "按附件说明编制", attachments: [{ id: "a1" }],
  });
  await waitFor(() => expect(screen.getByLabelText("消息")).toHaveValue(""));
  const created = fetch.mock.calls.find(([url, init]) => url === "/api/conversations" && init?.method === "POST");
  expect(created).toBeTruthy();
  expect(JSON.parse(created![1]!.body as string)).not.toHaveProperty("projectId");
  expect(sessionStorage.getItem("sop-studio.draft:old")).toContain("旧草稿");

  fireEvent.click(screen.getByRole("button", { name: "展开右侧面板" }));
  const panel = within(await screen.findByRole("complementary", { name: "右侧面板" }));
  fireEvent.keyDown(panel.getByRole("tab", { name: "画布" }), { key: "Enter" });
  fireEvent.click(await panel.findByRole("button", { name: "打开样品" }));
  await waitFor(() => expect(window.location.search).toBe("?project=p1"));
  expect(window.location.hash).toBe("#/operation");
  expect(await screen.findByRole("button", { name: "切换项目" })).toHaveTextContent("样品");

  window.history.back();
  await waitFor(() => expect(window.location.search).toBe("?new=1"));
  expect((await screen.findAllByText("未归项目")).length).toBeGreaterThan(0);
  expect(screen.queryByRole("button", { name: "切换项目" })).not.toBeInTheDocument();
  window.history.forward();
  await waitFor(() => expect(window.location.search).toBe("?project=p1"));
  expect(await screen.findByRole("button", { name: "切换项目" })).toHaveTextContent("样品");
});
