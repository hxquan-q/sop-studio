import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import { TooltipProvider } from "@/components/ui/tooltip";
import type { DiagnosticsSummary, StorageOverview } from "../../lib/api";
import type { ChatCapabilities, ExtendedChatSettings, UsageSummary } from "../../lib/chat";
import { applyDensity, applyFontScale, resetPromptTemplates, setSendKey } from "../../lib/preferences";
import { SettingsPage } from "./SettingsPage";

function initialSettings(): ExtendedChatSettings {
  return {
    providers: [
      {
        id: "p1", name: "合成服务", baseUrl: "https://example.invalid/v1", keySet: true,
        apiFormat: "openai", enabled: true, headers: [{ name: "X-Test", value: "1" }],
        models: [{ id: "m1", contextWindow: 8192, maxOutputTokens: 1024, vision: false }],
      },
    ],
    defaultModel: { providerId: "p1", model: "m1" },
    subAgents: 2,
    limits: {
      subAgentsMin: 1, subAgentsMax: 4, subAgentsDefault: 2,
      stallTimeoutMin: 60, stallTimeoutMax: 1800, stallTimeoutDefault: 300,
    } as ExtendedChatSettings["limits"],
    defaultMode: "dispatch", customInstructions: "", stallTimeoutSecs: 300,
  };
}

type Call = { url: string; method: string; body?: Record<string, unknown> };
type Extras = { capabilities?: ChatCapabilities; storage?: StorageOverview; diagnostics?: DiagnosticsSummary; usage?: UsageSummary };

function serve(state: ExtendedChatSettings, extras: Extras = {}) {
  const calls: Call[] = [];
  let storage = extras.storage;
  const fetch = vi.fn(async (url: string, init?: RequestInit) => {
    const method = init?.method ?? "GET";
    const body = typeof init?.body === "string" ? JSON.parse(init.body) as Record<string, unknown> : undefined;
    calls.push({ url, method, body });
    if (url === "/api/chat/settings" && method === "GET") return Response.json(state);
    if (url === "/api/chat/settings" && method === "PATCH" && body) {
      if (body.clearSubAgentModel) delete state.subAgentModel;
      if (body.subAgentModel !== undefined) state.subAgentModel = body.subAgentModel as ExtendedChatSettings["subAgentModel"];
      if (body.defaultMode !== undefined) state.defaultMode = body.defaultMode as ExtendedChatSettings["defaultMode"];
      if (body.subAgents !== undefined) state.subAgents = body.subAgents as number;
      if (body.defaultModel !== undefined) state.defaultModel = body.defaultModel as ExtendedChatSettings["defaultModel"];
      if (body.stallTimeoutSecs !== undefined) state.stallTimeoutSecs = body.stallTimeoutSecs as number;
      if (body.idleTimeoutSecs !== undefined) state.idleTimeoutSecs = body.idleTimeoutSecs as number;
      if (body.repeatLimit !== undefined) state.repeatLimit = body.repeatLimit as number;
      if (body.customInstructions !== undefined) {
        const trimmed = String(body.customInstructions).trim();
        if (trimmed) state.customInstructions = trimmed;
        else delete state.customInstructions;
      }
      if (body.proxyUrl !== undefined) {
        const trimmed = String(body.proxyUrl).trim();
        if (trimmed) state.proxyUrl = trimmed;
        else delete state.proxyUrl;
      }
      return Response.json(state);
    }
    if (url === "/api/chat/providers" && method === "POST" && body) {
      const existing = state.providers.find((item) => item.id === body.id);
      if (existing) {
        Object.assign(existing, {
          name: body.name, baseUrl: body.baseUrl, apiFormat: body.apiFormat, enabled: body.enabled,
          headers: body.headers, models: body.models,
        });
      } else {
        state.providers.push({
          id: "p-new", name: String(body.name), baseUrl: String(body.baseUrl), keySet: Boolean(body.apiKey),
          apiFormat: body.apiFormat as "openai" | "anthropic" | undefined,
          enabled: body.enabled as boolean | undefined,
          headers: body.headers as ExtendedChatSettings["providers"][number]["headers"],
          models: body.models as ExtendedChatSettings["providers"][number]["models"],
        });
      }
      return Response.json(state);
    }
    if (url === "/api/chat/providers/p1/models" && method === "GET") {
      return Response.json({ models: [{ id: "m2" }, { id: "m3" }, { id: "m1" }] });
    }
    if (url === "/api/chat/providers/p1/test" && method === "POST") {
      return Response.json({ kind: "ok", latencyMs: 12, models: 1 });
    }
    if (url === "/api/chat/capabilities" && method === "GET" && extras.capabilities) {
      return Response.json(extras.capabilities);
    }
    if (url === "/api/system/storage" && method === "GET" && storage) {
      return Response.json(storage);
    }
    if (url === "/api/system/storage/clean" && method === "POST" && body && storage) {
      const current = storage;
      const targets = Array.isArray(body.targets) ? body.targets as string[] : [];
      let freedBytes = 0;
      const segments = current.segments.map((segment) => {
        if (!targets.includes(segment.id) || !segment.cleanable) return segment;
        freedBytes += segment.bytes;
        return { ...segment, bytes: 0 };
      });
      const next: StorageOverview = {
        ...current,
        totalBytes: Math.max(0, current.totalBytes - freedBytes),
        cleanableBytes: segments.filter((segment) => segment.cleanable).reduce((sum, segment) => sum + segment.bytes, 0),
        segments,
      };
      storage = next;
      return Response.json({ freedBytes, removedFiles: targets.length, overview: next });
    }
    if (url === "/api/system/diagnostics" && method === "GET" && extras.diagnostics) {
      return Response.json(extras.diagnostics);
    }
    if (url === "/api/system/usage" && method === "GET" && extras.usage) {
      return Response.json(extras.usage);
    }
    return Response.json({ error: "not found" }, { status: 404 });
  });
  vi.stubGlobal("fetch", fetch);
  return { calls, fetch };
}

function lastPatch(calls: Call[]) {
  return [...calls].reverse().find((call) => call.url === "/api/chat/settings" && call.method === "PATCH")?.body;
}

async function renderPage(state = initialSettings(), extras: Extras = {}) {
  const server = serve(state, extras);
  render(<TooltipProvider><SettingsPage /></TooltipProvider>);
  await screen.findByRole("heading", { name: "模型服务" });
  return server;
}

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
  applyDensity("comfortable");
  applyFontScale("md");
  setSendKey("enter");
  resetPromptTemplates();
  localStorage.clear();
});

it("显示服务列表和协议，启用开关写回服务设置", async () => {
  const state = initialSettings();
  const { calls } = await renderPage(state);
  expect(screen.getByText("合成服务")).toBeVisible();
  expect(screen.getByText("OpenAI")).toBeVisible();
  expect(screen.getByText("https://example.invalid/v1")).toBeVisible();
  expect(screen.getByText("密钥已保存")).toBeVisible();
  expect(screen.getByLabelText("自定义请求头")).toHaveValue("X-Test: 1");

  const toggle = screen.getByRole("switch", { name: "启用 合成服务" });
  expect(toggle).toHaveAttribute("aria-checked", "true");
  fireEvent.click(toggle);
  await waitFor(() => expect(calls.some((call) => call.url === "/api/chat/providers" && call.method === "POST"
    && call.body?.enabled === false)).toBe(true));
  await waitFor(() => expect(screen.getByRole("switch", { name: "启用 合成服务" })).toHaveAttribute("aria-checked", "false"));
});

it("保留模型表格原有标签，拉取模型后点击编号可加入并编辑温度和推理", async () => {
  await renderPage();
  expect(screen.getByLabelText("模型名称")).toBeInTheDocument();
  expect(screen.getByLabelText("上下文窗口（token）")).toBeInTheDocument();
  expect(screen.getByLabelText("最大输出（token）")).toBeInTheDocument();
  expect(screen.queryByLabelText("筛选模型")).not.toBeInTheDocument();
  expect(screen.getByRole("switch", { name: "m1 读图" })).toBeInTheDocument();
  expect(screen.getByRole("radio", { name: "m1 设为默认" })).toBeInTheDocument();
  expect(screen.getByRole("button", { name: "移除 m1" })).toBeInTheDocument();
  expect(screen.getByRole("switch", { name: "新模型读图" })).toBeInTheDocument();
  expect(screen.getByLabelText("m1 温度")).toBeInTheDocument();
  expect(screen.getByRole("switch", { name: "m1 推理" })).toBeInTheDocument();

  fireEvent.click(screen.getByRole("button", { name: /拉取模型/ }));
  fireEvent.click(await screen.findByRole("button", { name: "m2" }));
  expect(await screen.findByLabelText("m2 温度")).toBeInTheDocument();
  expect(screen.getByRole("button", { name: "m2" })).toBeDisabled();
  expect(screen.getByRole("button", { name: "m1" })).toBeDisabled();

  fireEvent.change(screen.getByLabelText("m2 温度"), { target: { value: "0.6" } });
  expect(screen.getByLabelText("m2 温度")).toHaveValue(0.6);
  fireEvent.click(screen.getByRole("switch", { name: "m2 推理" }));
  fireEvent.change(screen.getByLabelText("m2 推理强度"), { target: { value: "high" } });
  expect(screen.getByLabelText("m2 推理强度")).toHaveValue("high");
});

it("添加服务时可选择 Anthropic 协议、切换密钥可见并提交自定义请求头", async () => {
  const { calls } = await renderPage();
  fireEvent.click(screen.getByRole("button", { name: "添加服务" }));
  fireEvent.click(screen.getByRole("button", { name: "Anthropic" }));
  expect(screen.getByLabelText("协议格式")).toHaveValue("anthropic");
  expect(screen.getByRole("switch", { name: "启用此服务" })).toHaveAttribute("aria-checked", "true");

  const key = screen.getByLabelText("密钥");
  expect(key).toHaveAttribute("type", "password");
  fireEvent.click(screen.getByRole("button", { name: "显示密钥" }));
  expect(key).toHaveAttribute("type", "text");
  fireEvent.change(key, { target: { value: "sk-test" } });

  const toggleHeaders = screen.getByRole("button", { name: "自定义请求头" });
  fireEvent.click(toggleHeaders);
  fireEvent.change(screen.getByLabelText("自定义请求头"), { target: { value: "X-Trace: abc\nX-Mode: test" } });
  fireEvent.click(screen.getByRole("button", { name: "保存" }));
  await waitFor(() => {
    const saved = calls.find((call) => call.url === "/api/chat/providers" && call.method === "POST");
    expect(saved?.body).toMatchObject({
      name: "Anthropic", apiFormat: "anthropic", enabled: true, apiKey: "sk-test",
      headers: [{ name: "X-Trace", value: "abc" }, { name: "X-Mode", value: "test" }],
    });
  });
});

it("Agent 设定、指令和代理地址通过 PATCH 写回", async () => {
  const { calls } = await renderPage();
  fireEvent.click(screen.getByRole("button", { name: "计划" }));
  await waitFor(() => expect(lastPatch(calls)).toMatchObject({ defaultMode: "plan" }));

  fireEvent.change(screen.getByLabelText("子 Agent 专用模型"), { target: { value: "p1::m1" } });
  await waitFor(() => expect(lastPatch(calls)).toMatchObject({ subAgentModel: { providerId: "p1", model: "m1" } }));
  fireEvent.change(screen.getByLabelText("子 Agent 专用模型"), { target: { value: "" } });
  await waitFor(() => expect(lastPatch(calls)).toMatchObject({ clearSubAgentModel: true }));

  fireEvent.click(screen.getByRole("button", { name: "3 分钟" }));
  await waitFor(() => expect(lastPatch(calls)).toMatchObject({ stallTimeoutSecs: 180 }));

  fireEvent.change(screen.getByLabelText("自定义 Agent 指令"), { target: { value: "先核对用量" } });
  expect(screen.getByText("5 / 4000")).toBeVisible();
  fireEvent.click(screen.getByRole("button", { name: "保存指令" }));
  await waitFor(() => expect(lastPatch(calls)).toMatchObject({ customInstructions: "先核对用量" }));

  fireEvent.change(screen.getByLabelText("代理地址"), { target: { value: "http://127.0.0.1:7890" } });
  fireEvent.click(screen.getByRole("button", { name: "保存代理" }));
  await waitFor(() => expect(lastPatch(calls)).toMatchObject({ proxyUrl: "http://127.0.0.1:7890" }));
  fireEvent.click(screen.getByRole("button", { name: "清除" }));
  await waitFor(() => expect(lastPatch(calls)).toMatchObject({ proxyUrl: "" }));

  expect(screen.getByText("切换侧栏")).toBeVisible();
  expect(screen.getByText("切换右侧面板")).toBeVisible();
  expect(screen.getByText("立即插话")).toBeVisible();
});

it("外观与通知切换主题并持久化通知偏好", async () => {
  await renderPage();
  const group = screen.getByRole("group", { name: "界面主题" });
  fireEvent.click(within(group).getByRole("button", { name: "深色" }));
  expect(document.documentElement).toHaveClass("dark");
  expect(localStorage.getItem("sop-studio.theme")).toBe("dark");
  fireEvent.click(within(group).getByRole("button", { name: "跟随系统" }));
  expect(localStorage.getItem("sop-studio.theme")).toBe("system");
  expect(document.documentElement).not.toHaveClass("dark");

  const desktop = screen.getByRole("switch", { name: "启用桌面通知" });
  expect(desktop).toHaveAttribute("aria-checked", "true");
  fireEvent.click(desktop);
  await waitFor(() => expect(screen.getByRole("switch", { name: "启用桌面通知" })).toHaveAttribute("aria-checked", "false"));
  expect(JSON.parse(localStorage.getItem("sop-studio.notifications") ?? "{}")).toMatchObject({ desktop: false });

  fireEvent.click(screen.getByRole("switch", { name: "完成时播放提示音" }));
  expect(screen.getByRole("switch", { name: "完成时播放提示音" })).toHaveAttribute("aria-checked", "true");
  expect(JSON.parse(localStorage.getItem("sop-studio.notifications") ?? "{}")).toMatchObject({ desktop: false, sound: true });
  fireEvent.click(screen.getByRole("button", { name: "试听" }));

  fireEvent.click(screen.getByRole("switch", { name: "完成时播放提示音" }));
  fireEvent.click(screen.getByRole("switch", { name: "启用桌面通知" }));
  localStorage.clear();
});

it("Agent 运行支持空闲回收时限和重复调用上限的预设与数值写回", async () => {
  const state = initialSettings();
  const { calls } = await renderPage(state);

  fireEvent.click(within(screen.getByRole("group", { name: "空闲回收预设" })).getByRole("button", { name: "30 分钟" }));
  await waitFor(() => expect(lastPatch(calls)).toMatchObject({ idleTimeoutSecs: 1800 }));

  const idle = screen.getByLabelText("空闲回收时限");
  fireEvent.change(idle, { target: { value: "900" } });
  fireEvent.blur(idle);
  await waitFor(() => expect(lastPatch(calls)).toMatchObject({ idleTimeoutSecs: 900 }));

  const repeat = screen.getByLabelText("重复调用上限");
  fireEvent.change(repeat, { target: { value: "8" } });
  fireEvent.blur(repeat);
  await waitFor(() => expect(lastPatch(calls)).toMatchObject({ repeatLimit: 8 }));
  expect(repeat).toHaveValue(8);
});

it("模型表格支持 Top-P 采样参数", async () => {
  const { calls } = await renderPage();
  const topP = screen.getByLabelText("m1 Top-P");
  expect(topP).toBeInTheDocument();
  fireEvent.change(topP, { target: { value: "0.9" } });
  expect(screen.getByLabelText("m1 Top-P")).toHaveValue(0.9);
  expect(screen.getByLabelText("新模型 Top-P")).toBeInTheDocument();
  fireEvent.click(screen.getByRole("button", { name: "保存" }));
  await waitFor(() => {
    const saved = calls.find((call) => call.url === "/api/chat/providers" && call.method === "POST");
    expect(saved?.body).toMatchObject({ models: [expect.objectContaining({ id: "m1", topP: 0.9 })] });
  });
});

it("提示词模板可添加、删除并恢复默认", async () => {
  await renderPage();
  fireEvent.change(screen.getByLabelText("模板名称"), { target: { value: "工艺核对" } });
  fireEvent.change(screen.getByLabelText("模板内容"), { target: { value: "核对尺寸链和公差" } });
  fireEvent.click(screen.getByRole("button", { name: "添加模板" }));
  expect(await screen.findByText("工艺核对")).toBeVisible();
  expect(screen.getByText("核对尺寸链和公差")).toBeVisible();
  const stored = JSON.parse(localStorage.getItem("sop-studio.prompt-templates") ?? "[]") as { label: string }[];
  expect(stored.some((item) => item.label === "工艺核对")).toBe(true);

  fireEvent.click(screen.getByRole("button", { name: "删除模板 工艺核对" }));
  await waitFor(() => expect(screen.queryByRole("button", { name: "删除模板 工艺核对" })).not.toBeInTheDocument());

  fireEvent.click(screen.getByRole("button", { name: "恢复默认" }));
  expect(screen.getByRole("button", { name: "删除模板 核对 BOM 与图纸差异" })).toBeInTheDocument();
});

it("提示词模板可内联编辑并持久化，取消保留原值", async () => {
  await renderPage();
  fireEvent.click(screen.getByRole("button", { name: "编辑模板 核对 BOM 与图纸差异" }));
  expect(screen.getByLabelText("编辑模板名称")).toHaveValue("核对 BOM 与图纸差异");
  fireEvent.change(screen.getByLabelText("编辑模板名称"), { target: { value: "核对差异" } });
  fireEvent.change(screen.getByLabelText("编辑模板内容"), { target: { value: "逐项列出差异" } });
  fireEvent.click(screen.getByRole("button", { name: "取消" }));
  expect(screen.queryByLabelText("编辑模板名称")).not.toBeInTheDocument();
  expect(screen.getByText("核对 BOM 与图纸差异")).toBeVisible();

  fireEvent.click(screen.getByRole("button", { name: "编辑模板 核对 BOM 与图纸差异" }));
  fireEvent.change(screen.getByLabelText("编辑模板名称"), { target: { value: "核对差异" } });
  fireEvent.change(screen.getByLabelText("编辑模板内容"), { target: { value: "逐项列出差异" } });
  const form = screen.getByRole("form", { name: "编辑模板 核对 BOM 与图纸差异" });
  fireEvent.click(within(form).getByRole("button", { name: "保存" }));
  expect(await screen.findByText("核对差异")).toBeVisible();
  expect(screen.getByText("逐项列出差异")).toBeVisible();
  expect(screen.queryByLabelText("编辑模板名称")).not.toBeInTheDocument();

  const stored = JSON.parse(localStorage.getItem("sop-studio.prompt-templates") ?? "[]") as { id: string; label: string; prompt: string }[];
  expect(stored.find((item) => item.id === "bom-diff")).toMatchObject({ label: "核对差异", prompt: "逐项列出差异" });
});

it("模型多于五个时可按编号实时筛选", async () => {
  const state = initialSettings();
  state.providers[0]!.models = Array.from({ length: 6 }, (_, index) => ({
    id: `m${index + 1}`, contextWindow: 8192, maxOutputTokens: 1024, vision: false,
  }));
  await renderPage(state);
  const filter = screen.getByLabelText("筛选模型");
  expect(screen.getByLabelText("m1 温度")).toBeInTheDocument();

  fireEvent.change(filter, { target: { value: "M6" } });
  expect(screen.getByLabelText("m6 温度")).toBeInTheDocument();
  expect(screen.queryByLabelText("m1 温度")).not.toBeInTheDocument();

  fireEvent.click(screen.getByRole("button", { name: "清除模型筛选" }));
  expect(screen.getByLabelText("m1 温度")).toBeInTheDocument();

  fireEvent.change(filter, { target: { value: "zzz" } });
  expect(screen.getByText("没有匹配的模型")).toBeVisible();
});

it("界面密度、对话字号和发送快捷键立即生效并持久化", async () => {
  await renderPage();
  fireEvent.click(within(screen.getByRole("group", { name: "界面密度" })).getByRole("button", { name: "紧凑" }));
  expect(document.documentElement).toHaveAttribute("data-density", "compact");
  expect(localStorage.getItem("sop-studio.density")).toBe("compact");

  fireEvent.click(within(screen.getByRole("group", { name: "对话字号" })).getByRole("button", { name: "大" }));
  expect(document.documentElement.style.getPropertyValue("--chat-font-size")).toBe("15px");
  expect(localStorage.getItem("sop-studio.font-scale")).toBe("lg");

  fireEvent.click(within(screen.getByRole("group", { name: "发送快捷键" })).getByRole("button", { name: "Ctrl+Enter 发送" }));
  expect(localStorage.getItem("sop-studio.send-key")).toBe("ctrl-enter");
  expect(within(screen.getByRole("group", { name: "发送快捷键" })).getByRole("button", { name: "Ctrl+Enter 发送" }))
    .toHaveAttribute("aria-pressed", "true");
});

it("内置工具与技能按访问级别分组并可搜索", async () => {
  const capabilities: ChatCapabilities = {
    skills: [{ name: "sop-authoring", title: "SOP 编制" }],
    tools: [
      { name: "read_project", access: "all", description: "读取项目资料" },
      { name: "draft_page", access: "drafter", description: "写入工序草稿" },
      { name: "sub_agent_delegate", access: "main", description: "派发子 Agent" },
    ],
  };
  await renderPage(initialSettings(), { capabilities });
  expect(await screen.findByText("SOP 编制")).toBeVisible();
  expect(screen.getByText("全部可用")).toBeVisible();
  expect(screen.getByText("起草可用")).toBeVisible();
  expect(screen.getByText("仅主 Agent")).toBeVisible();
  expect(screen.getByText("draft_page")).toBeVisible();

  fireEvent.change(screen.getByLabelText("搜索工具"), { target: { value: "draft" } });
  expect(screen.getByText("draft_page")).toBeVisible();
  expect(screen.queryByText("read_project")).not.toBeInTheDocument();
});

it("存储面板清理选中缓存并导出脱敏诊断包", async () => {
  const storage: StorageOverview = {
    totalBytes: 4 * 1024 * 1024,
    cleanableBytes: 1536 * 1024,
    storeDir: "C:/SOP Studio",
    segments: [
      { id: "projects", label: "项目文件", bytes: 2 * 1024 * 1024, cleanable: false },
      { id: "geometry", label: "SolidCraft 几何缓存", bytes: 1024 * 1024, cleanable: true },
      { id: "agent", label: "Agent 临时文件", bytes: 512 * 1024, cleanable: true },
    ],
  };
  const diagnostics: DiagnosticsSummary = {
    generatedAt: "2026-01-01T00:00:00Z", appVersion: "0.1.0", os: "windows", arch: "x86_64",
    chatEnabled: true, solidcraftEnabled: true, providerCount: 1, enabledProviderCount: 1, modelCount: 1,
    projectCount: 2, conversationCount: 3, storage, proxyConfigured: false, subAgents: 2,
    stallTimeoutSecs: 300, idleTimeoutSecs: 600, repeatLimit: 5,
  };
  const { calls } = await renderPage(initialSettings(), { storage, diagnostics });
  expect(await screen.findByText("4.0 MB")).toBeVisible();
  const cleanButton = screen.getByRole("button", { name: "清理选中缓存" });
  expect(cleanButton).toBeDisabled();
  fireEvent.click(screen.getByRole("button", { name: "清理缓存：SolidCraft 几何缓存" }));
  expect(cleanButton).not.toBeDisabled();
  fireEvent.click(cleanButton);
  await waitFor(() => {
    const clean = calls.find((call) => call.url === "/api/system/storage/clean" && call.method === "POST");
    expect(clean?.body).toEqual({ targets: ["geometry"] });
  });
  expect(await screen.findByRole("status")).toHaveTextContent("已释放 1.0 MB");

  const createObjectURL = vi.fn(() => "blob:diagnostics");
  Object.defineProperty(URL, "createObjectURL", { value: createObjectURL, configurable: true });
  const clickSpy = vi.spyOn(HTMLAnchorElement.prototype, "click").mockImplementation(() => {});
  fireEvent.click(screen.getByRole("button", { name: "导出诊断包" }));
  await waitFor(() => expect(calls.some((call) => call.url === "/api/system/diagnostics" && call.method === "GET")).toBe(true));
  await waitFor(() => expect(createObjectURL).toHaveBeenCalledOnce());
  expect(clickSpy).toHaveBeenCalled();
  clickSpy.mockRestore();
});

it("用量统计展示汇总指标与分模型明细，配置导出不含密钥和请求头", async () => {
  const usage: UsageSummary = {
    conversations: 5,
    archivedConversations: 2,
    turns: 14,
    completedTurns: 12,
    failedTurns: 1,
    stoppedTurns: 1,
    toolCalls: 48,
    subAgents: 3,
    pageWrites: 19,
    byModel: [{ providerId: "p1", model: "m1", turns: 14, completedTurns: 12, failedTurns: 1 }],
  };
  await renderPage(initialSettings(), { usage });
  const section = await screen.findByRole("region", { name: "用量统计" });
  expect(within(section).getByText("48")).toBeVisible();
  expect(within(section).getByText("已归档 2")).toBeVisible();
  expect(within(section).getByText("子 Agent 3")).toBeVisible();
  expect(within(section).getByText("m1")).toBeVisible();

  let exportedBlob: Blob | undefined;
  const createObjectURL = vi.fn((blob: Blob) => {
    exportedBlob = blob;
    return "blob:config";
  });
  Object.defineProperty(URL, "createObjectURL", { value: createObjectURL, configurable: true });
  const clickSpy = vi.spyOn(HTMLAnchorElement.prototype, "click").mockImplementation(() => {});
  fireEvent.click(screen.getByRole("button", { name: "导出配置" }));
  expect(createObjectURL).toHaveBeenCalledOnce();
  expect(exportedBlob).toBeDefined();
  const text = await new Promise<string>((resolve, reject) => {
    const reader = new FileReader();
    reader.onload = () => resolve(String(reader.result ?? ""));
    reader.onerror = () => reject(reader.error ?? new Error("read failed"));
    reader.readAsText(exportedBlob!);
  });
  const parsed = JSON.parse(text) as Record<string, unknown>;
  const exportedProviders = parsed.providers as Record<string, unknown>[];
  expect(exportedProviders).toHaveLength(1);
  expect(exportedProviders[0]).not.toHaveProperty("apiKey");
  expect(exportedProviders[0]).not.toHaveProperty("keySet");
  expect(exportedProviders[0]).not.toHaveProperty("headers");
  clickSpy.mockRestore();
});
