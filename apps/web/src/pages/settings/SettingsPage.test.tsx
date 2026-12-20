import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import { TooltipProvider } from "@/components/ui/tooltip";
import type { ExtendedChatSettings } from "../../lib/chat";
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

function serve(state: ExtendedChatSettings) {
  const calls: Call[] = [];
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
    return Response.json({ error: "not found" }, { status: 404 });
  });
  vi.stubGlobal("fetch", fetch);
  return { calls, fetch };
}

function lastPatch(calls: Call[]) {
  return [...calls].reverse().find((call) => call.url === "/api/chat/settings" && call.method === "PATCH")?.body;
}

async function renderPage(state = initialSettings()) {
  const server = serve(state);
  render(<TooltipProvider><SettingsPage /></TooltipProvider>);
  await screen.findByRole("heading", { name: "模型服务" });
  return server;
}

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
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
