import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import { TooltipProvider } from "@/components/ui/tooltip";
import type { FolderState } from "../model/FolderState";
import type { Page } from "../model/Page";
import { ChatPanel } from "./ChatPanel";
import { ChatStarters } from "./ChatStarters";
import type { Workspace } from "./labels";
import type { SettingsState } from "./useChatSettings";

const page: Page = {
  id: "page", operationId: "assembly", sheetName: "工序页", layoutId: "layout",
  header: { product: "", operationCode: "010", operationName: "装配", hsf: false, esd: false, keyStation: false },
  materials: [], steps: [], mutualCheck: [], selfCheck: [], notes: [], technicalRequirements: [],
  parameters: [], tools: [], panels: [], callouts: [], overrides: [], signoff: {}, history: [],
  document: { number: "", templateNo: "", page: 1, pages: 1 },
};

const ws: Workspace = {
  projectId: "project", pages: [page],
  project: {
    id: "project", name: "工程项目", model: "", revision: "", folder: "D:/SOP", book: [], views: [], datums: [], substitutions: [],
    route: [{ id: "assembly", code: "010", name: "装配", kind: "assembly", keyStation: false, noNewMaterial: false, state: { kind: "draft" } }],
  },
};

const existingSources: FolderState = {
  projectId: ws.projectId, folder: "D:/SOP", missing: false, truncated: false, outputDir: "输出",
  files: [
    { path: "assembly.step", recognized: ["step"], size: 1, modified: "2026-01-01T00:00:00Z", source: "current" },
    { path: "bom.xlsx", recognized: ["bom"], size: 1, modified: "2026-01-01T00:00:00Z", source: "current" },
    { path: "route.xlsx", recognized: ["route"], size: 1, modified: "2026-01-01T00:00:00Z", source: "current" },
  ],
  import: { kind: "imported", changed: [] },
};

const settings: SettingsState = {
  status: "ready",
  settings: {
    providers: [{ id: "local", name: "本地模型", baseUrl: "http://127.0.0.1:9000/v1", keySet: true,
      models: [{ id: "model", contextWindow: 8192, maxOutputTokens: 1024, vision: false }] }],
    subAgents: 2, limits: { subAgentsMin: 1, subAgentsMax: 4, subAgentsDefault: 2 },
  },
};

function renderChat(folder?: FolderState, project = ws) {
  const fetch = vi.fn(async (_url: string, _init?: RequestInit) => Response.json([]));
  vi.stubGlobal("fetch", fetch);
  const navigate = vi.fn();
  render(<TooltipProvider>
    <ChatPanel ws={project} folder={folder} focus={{ kind: "operation", operationId: "assembly" }}
      visible settings={settings} projectNames={new Map()} onNavigate={navigate} />
  </TooltipProvider>);
  return { fetch, navigate };
}

afterEach(() => {
  cleanup();
  localStorage.clear();
  sessionStorage.clear();
  vi.unstubAllGlobals();
});

it("选中项目即可派活编制整本 SOP，编辑后只经会话接口发送一次", async () => {
  const project: Workspace = { ...ws, project: { ...ws.project, folder: undefined, route: [] }, pages: [] };
  const conversation = { id: "author", projectId: project.projectId, mode: "dispatch", model: { providerId: "local", model: "model" } };
  vi.stubGlobal("EventSource", class { close() {} });
  const fetch = vi.fn(async (url: string, init?: RequestInit) => {
    if (url === "/api/conversations") return Response.json(init?.method === "POST" ? conversation : []);
    if (url === "/api/conversations/author") return Response.json({ conversation, turns: [], tasks: [] });
    if (url === "/api/conversations/author/messages") return Response.json({ id: "turn" });
    return new Response(null, { status: 404 });
  });
  vi.stubGlobal("fetch", fetch);
  const writes = () => fetch.mock.calls.filter(([, init]) => init?.method && init.method !== "GET");
  render(<TooltipProvider>
    <ChatPanel ws={project} visible settings={settings} projectNames={new Map()} onNavigate={vi.fn()} />
  </TooltipProvider>);
  const start = await screen.findByRole("button", { name: "编制整本 SOP 草稿" });
  expect(start).toHaveAttribute("data-variant", "default");
  fireEvent.click(start);
  const input = screen.getByLabelText("消息") as HTMLTextAreaElement;
  expect(input).toHaveFocus();
  for (const word of ["工艺路线", "产线", "BOM", "STEP", "局部图", "XLSX", "独立复审", "不要代替工程师"]) {
    expect(input.value).toContain(word);
  }
  const text = input.value + " 注意区分左右支架。";
  fireEvent.change(input, { target: { value: text } });
  expect(start).toBeDisabled();
  expect(writes()).toHaveLength(0);
  fireEvent.click(screen.getByRole("button", { name: "发送" }));
  await waitFor(() => expect(writes()).toHaveLength(2));
  const dispatch = { mode: "dispatch", model: conversation.model };
  expect(writes().map(([url, init]) => [url, JSON.parse(init!.body as string)])).toEqual([
    ["/api/conversations", { ...dispatch, projectId: project.projectId }],
    ["/api/conversations/author/messages", { ...dispatch, interrupt: false, expectWorkbook: true, message: { text, attachments: [], mentions: [] } }],
  ]);
});

it("有归档原件时把当前工序的编制指令填进可编辑草稿，不创建会话也不发送", async () => {
  const { fetch } = renderChat(existingSources);
  fireEvent.click(await screen.findByRole("button", { name: "起草工序 010" }));
  const input = screen.getByLabelText("消息") as HTMLTextAreaElement;
  expect(input.value).toContain('工序编号 "010"');
  expect(input.value).toContain("不要代替工程师确认草稿、署名或放行");
  expect(input).toHaveFocus();
  fireEvent.change(input, { target: { value: "工程师先核对尺寸" } });
  const exportStarter = screen.getByRole("button", { name: "生成 XLSX 与独立复审" });
  expect(exportStarter).toBeDisabled();
  fireEvent.click(exportStarter);
  expect(input).toHaveValue("工程师先核对尺寸");
  expect(fetch.mock.calls.every(([, options]) => !options?.method || options.method === "GET")).toBe(true);
});

it("原件未齐时保留资料入口和只读核对请求，不给直接导出动作", async () => {
  const snapshot: FolderState = { ...existingSources, files: [],
    import: { kind: "waiting", missing: ["step"], duplicated: [], ambiguous: [] } };
  const { fetch, navigate } = renderChat(snapshot);
  fireEvent.click(await screen.findByRole("button", { name: "查看受控原件" }));
  expect(navigate).toHaveBeenCalledWith({ page: "project" });
  expect(screen.queryByRole("button", { name: "生成 XLSX 与独立复审" })).not.toBeInTheDocument();
  fireEvent.click(screen.getByRole("button", { name: "核对 STEP、BOM 和工艺路线" }));
  const input = screen.getByLabelText("消息") as HTMLTextAreaElement;
  expect(input.value).toContain("先让我切换到问答模式");
  expect(input.value).toContain("不更改或导入文件");
  expect(fetch.mock.calls.every(([, options]) => !options?.method || options.method === "GET")).toBe(true);
});

it("只缺路线时可直接在对话里选用现有参考目录", async () => {
  const snapshot: FolderState = { ...existingSources,
    files: [{ path: "reference.xlsx", recognized: ["finishedSop"], size: 1, modified: "2026-01-01T00:00:00Z" }],
    import: { kind: "waiting", missing: ["route"], duplicated: [], ambiguous: [] } };
  const { navigate, fetch } = renderChat(snapshot);
  fireEvent.click(await screen.findByRole("button", { name: "按参考 SOP 的目录起草" }));
  expect((screen.getByLabelText("消息") as HTMLTextAreaElement).value).toContain("用项目文件夹中参考 SOP 的目录");
  expect(navigate).not.toHaveBeenCalled();
  expect(fetch.mock.calls.every(([, options]) => !options?.method || options.method === "GET")).toBe(true);
});

it("项目没绑定文件夹时打开资料，不把旧工序页当作导入就绪", async () => {
  const unbound = { ...ws, project: { ...ws.project, folder: undefined } };
  const { navigate } = renderChat(undefined, unbound);
  expect(screen.queryByRole("button", { name: "起草工序 010" })).not.toBeInTheDocument();
  fireEvent.click(await screen.findByRole("button", { name: "查看资料并绑定文件夹" }));
  expect(navigate).toHaveBeenCalledWith({ page: "project" });
});

function renderForeignEmpty(onOpenProject?: (id: string) => void, knownOwner = true) {
  localStorage.setItem("sop-studio.conversation", "empty-chat");
  vi.stubGlobal("EventSource", class { close() {} });
  const fetch = vi.fn(async (url: string, _init?: RequestInit) => url === "/api/conversations/empty-chat"
    ? Response.json({ conversation: {
      id: "empty-chat", projectId: "owner", title: "已保存的空对话",
      mode: "ask", model: { providerId: "local", model: "model" },
      createdAt: "2026-01-01T00:00:00Z", updatedAt: "2026-01-01T00:00:00Z",
    }, turns: [], tasks: [] })
    : Response.json([]));
  vi.stubGlobal("fetch", fetch);
  const navigate = vi.fn();
  render(<TooltipProvider>
    <ChatPanel ws={ws} folder={existingSources} visible settings={settings} projectNames={new Map(knownOwner ? [["owner", "所属工程"]] : [])}
      onNavigate={navigate} onOpenProject={onOpenProject} />
  </TooltipProvider>);
  return { fetch, navigate };
}

it("另一个项目的空对话只定位它自己的项目，不显示当前画布或不可用附件动作", async () => {
  const owner = vi.fn();
  const { fetch, navigate } = renderForeignEmpty(owner);
  const action = await screen.findByRole("button", { name: "打开所属项目" });
  expect(screen.getByText("归属项目：所属工程")).toBeVisible();
  expect(screen.queryByRole("button", { name: /查看项目资料|抽取版式/ })).not.toBeInTheDocument();
  fireEvent.click(action);
  expect(owner).toHaveBeenCalledExactlyOnceWith("owner");
  expect(navigate).not.toHaveBeenCalled();
  expect(fetch.mock.calls.every(([, options]) => !options?.method || options.method === "GET")).toBe(true);
});

it("没有所属项目导航能力时只标识归属，不画一个无效按钮", async () => {
  renderForeignEmpty();
  expect(await screen.findByText("归属项目：所属工程")).toBeVisible();
  expect(screen.queryByRole("button", { name: "打开所属项目" })).not.toBeInTheDocument();
  expect(screen.queryByRole("button", { name: /查看项目资料|抽取版式/ })).not.toBeInTheDocument();
});

it("未列出该对话的归属项目时不提供打不开的入口", async () => {
  const owner = vi.fn();
  renderForeignEmpty(owner, false);
  expect(await screen.findByText("归属项目暂不可用", { selector: '[data-slot="empty-description"]' })).toBeVisible();
  expect(within(screen.getByRole("banner")).getByText("归属项目暂不可用")).toBeVisible();
  expect(screen.queryByRole("button", { name: "打开所属项目" })).not.toBeInTheDocument();
  expect(owner).not.toHaveBeenCalled();
});

it("未发送的新对话与已保存的空对话有不同标题，保留明确的项目和首个动作", async () => {
  const { fetch } = renderChat();
  expect(await screen.findByRole("heading", { name: "开始新对话" })).toBeVisible();
  expect(within(screen.getByRole("region", { name: "对话起点" })).getByText(ws.project.name)).toBeVisible();
  expect(screen.getByRole("button", { name: "编制整本 SOP 草稿" })).toHaveAttribute("data-variant", "default");
  expect(screen.getByRole("button", { name: "查看受控原件" })).toBeVisible();
  expect(fetch.mock.calls.every(([, options]) => !options?.method || options.method === "GET")).toBe(true);

  cleanup();
  const onNavigate = vi.fn();
  render(<ChatStarters workspace={ws} mode="dispatch" opened canEdit draft="" onCompose={vi.fn()} onFill={vi.fn()} onNavigate={onNavigate} />);
  expect(screen.getByRole("heading", { name: "还没有消息" })).toBeVisible();
  expect(screen.queryByRole("heading", { name: "开始新对话" })).not.toBeInTheDocument();
  fireEvent.click(screen.getByRole("button", { name: "查看受控原件" }));
  expect(onNavigate).toHaveBeenCalledExactlyOnceWith({ page: "project" });
});

it("无归属时只聚焦可用的输入框；离线不画不可用的起点动作", () => {
  const compose = vi.fn();
  const args = { mode: "dispatch" as const, opened: true, draft: "", onCompose: compose, onFill: vi.fn(), onNavigate: vi.fn() };
  const mounted = render(<ChatStarters {...args} canEdit />);
  expect(screen.getByText("未归项目")).toBeVisible();
  expect(screen.queryByRole("button", { name: /查看项目资料|抽取版式/ })).not.toBeInTheDocument();
  fireEvent.click(screen.getByRole("button", { name: "撰写消息" }));
  expect(compose).toHaveBeenCalledTimes(1);
  mounted.rerender(<ChatStarters {...args} canEdit={false} />);
  expect(screen.queryByRole("button", { name: "撰写消息" })).not.toBeInTheDocument();
});


it("问答模式的空对话和 / 菜单只推荐只读操作，切回计划恢复生成建议且不发送", async () => {
  const { fetch } = renderChat(existingSources);
  const input = screen.getByRole("combobox", { name: "消息" }) as HTMLTextAreaElement;
  async function changeMode(current: string, next: string) {
    fireEvent.keyDown(screen.getByRole("button", { name: `模式：${current}` }), { key: "Enter" });
    fireEvent.click(await screen.findByRole("menuitem", { name: next }));
    await screen.findByRole("button", { name: `模式：${next}` });
  }
  const openCommands = () => {
    fireEvent.keyDown(input, { key: "/" });
    return screen.findByRole("menu");
  };

  await changeMode("派活", "问答");
  const starters = within(screen.getByRole("region", { name: "对话起点" }));
  expect(starters.queryByRole("button", { name: "编制整本 SOP 草稿" })).not.toBeInTheDocument();
  expect(starters.queryByRole("button", { name: "生成 XLSX 与独立复审" })).not.toBeInTheDocument();
  expect(starters.queryByRole("button", { name: "起草工序 010" })).not.toBeInTheDocument();
  expect(starters.getByRole("button", { name: "核对工序 010" })).toBeEnabled();
  let menu = await openCommands();
  expect(within(menu).queryByRole("menuitem", { name: "生成 XLSX 与独立复审" })).not.toBeInTheDocument();
  expect(within(menu).queryByRole("menuitem", { name: "编制整本 SOP 草稿" })).not.toBeInTheDocument();
  expect(within(menu).queryByRole("menuitem", { name: "起草工序 010" })).not.toBeInTheDocument();

  fireEvent.keyDown(menu, { key: "Escape" });
  await waitFor(() => expect(input).toHaveFocus());
  expect(input).toHaveValue("");

  menu = await openCommands();
  fireEvent.click(within(menu).getByRole("menuitem", { name: "核对工序 010" }));
  await waitFor(() => expect(input).toHaveFocus());
  expect(input.value).toContain('工序编号 "010"');
  expect(input.value).toContain("不要改草稿、出图或生成修订");
  const query = input.value;

  await changeMode("问答", "计划");
  expect(input).toHaveValue(query);
  fireEvent.change(input, { target: { value: "" } });
  menu = await openCommands();
  expect(within(menu).getByRole("menuitem", { name: "生成 XLSX 与独立复审" })).not.toHaveAttribute("aria-disabled", "true");
  expect(fetch.mock.calls.every(([, options]) => !options?.method || options.method === "GET")).toBe(true);
});

it("只缺路线且有参考表时，问答保留查原件而不建议按参考目录起草", () => {
  const snapshot: FolderState = { ...existingSources,
    files: [{ path: "reference.xlsx", recognized: ["finishedSop"], size: 1, modified: "2026-01-01T00:00:00Z" }],
    import: { kind: "waiting", missing: ["route"], duplicated: [], ambiguous: [] } };
  const onFill = vi.fn();
  render(<ChatStarters workspace={ws} folder={snapshot} mode="ask" opened canEdit draft=""
    onCompose={vi.fn()} onFill={onFill} onNavigate={vi.fn()} />);
  expect(screen.queryByRole("button", { name: "按参考 SOP 的目录起草" })).not.toBeInTheDocument();
  expect(screen.getByRole("button", { name: "查看受控原件" })).toBeVisible();
  fireEvent.click(screen.getByRole("button", { name: "核对 STEP、BOM 和工艺路线" }));
  expect(onFill).toHaveBeenCalledExactlyOnceWith(expect.stringContaining("不指认用途，不更改或导入文件"));
  expect(onFill).not.toHaveBeenCalledWith(expect.stringContaining("切换到问答模式"));
});
