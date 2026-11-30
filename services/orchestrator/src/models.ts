import { ModelRuntime } from "@earendil-works/pi-coding-agent";
import {
  maskApiKey,
  type AgentChannel,
  type AgentTaskKind,
  type AppSettings,
  type ChannelModelEntry,
  type ChannelProtocol,
  type ModelRef,
  type ThinkingLevel,
} from "./app_settings";

export type ResolvedModel = NonNullable<ReturnType<ModelRuntime["getModel"]>>;

export interface StepModelSource {
  model: ResolvedModel;
  runtime: ModelRuntime;
  thinkingLevel?: ThinkingLevel;
}

export interface ModelOptionDto {
  id: string;
  name: string;
  contextWindow?: number;
}

export interface ProviderModelsDto {
  id: string;
  name: string;
  baseUrl?: string;
  configured: boolean;
  source: "channel" | "pi";
  protocol?: ChannelProtocol;
  models: ModelOptionDto[];
}

export interface AgentChannelDto {
  id: string;
  name: string;
  protocol: ChannelProtocol;
  baseUrl: string;
  hasApiKey: boolean;
  apiKeyMasked: string;
  enabled: boolean;
  models: ChannelModelEntry[];
  headers?: Record<string, string>;
}

export interface ChannelPresetDto {
  id: string;
  name: string;
  protocol: ChannelProtocol;
  baseUrl: string;
  requiresApiKey: boolean;
  defaultModels: ChannelModelEntry[];
}

export interface ModelsDto {
  default: ModelRef | null;
  fallback: ModelRef | null;
  taskRoutes: Partial<Record<AgentTaskKind, ModelRef>>;
  channels: AgentChannelDto[];
  presets: ChannelPresetDto[];
  providers: ProviderModelsDto[];
  error?: string;
}

export const CHANNEL_PRESETS: ChannelPresetDto[] = [
  {
    id: "openai",
    name: "OpenAI",
    protocol: "openai-responses",
    baseUrl: "https://api.openai.com/v1",
    requiresApiKey: true,
    defaultModels: [
      { id: "gpt-4.1", name: "GPT-4.1", contextWindow: 1000000, maxTokens: 32768 },
      { id: "gpt-4.1-mini", name: "GPT-4.1 Mini", contextWindow: 1000000, maxTokens: 32768 },
      { id: "gpt-4o", name: "GPT-4o", contextWindow: 128000, maxTokens: 16384 },
    ],
  },
  {
    id: "anthropic",
    name: "Anthropic",
    protocol: "anthropic-messages",
    baseUrl: "https://api.anthropic.com",
    requiresApiKey: true,
    defaultModels: [
      { id: "claude-sonnet-4-5", name: "Claude Sonnet 4.5", contextWindow: 200000, maxTokens: 16384, reasoning: true },
      { id: "claude-opus-4-1", name: "Claude Opus 4.1", contextWindow: 200000, maxTokens: 16384, reasoning: true },
    ],
  },
  {
    id: "deepseek",
    name: "DeepSeek",
    protocol: "openai-completions",
    baseUrl: "https://api.deepseek.com/v1",
    requiresApiKey: true,
    defaultModels: [
      { id: "deepseek-chat", name: "DeepSeek Chat", contextWindow: 128000, maxTokens: 8192 },
      { id: "deepseek-reasoner", name: "DeepSeek Reasoner", contextWindow: 128000, maxTokens: 16384, reasoning: true },
    ],
  },
  {
    id: "dashscope",
    name: "通义千问 (DashScope)",
    protocol: "openai-completions",
    baseUrl: "https://dashscope.aliyuncs.com/compatible-mode/v1",
    requiresApiKey: true,
    defaultModels: [
      { id: "qwen-plus", name: "Qwen Plus", contextWindow: 131072, maxTokens: 8192 },
      { id: "qwen-max", name: "Qwen Max", contextWindow: 131072, maxTokens: 8192 },
      { id: "qwen-turbo", name: "Qwen Turbo", contextWindow: 131072, maxTokens: 8192 },
    ],
  },
  {
    id: "zhipu",
    name: "智谱 GLM",
    protocol: "openai-completions",
    baseUrl: "https://open.bigmodel.cn/api/paas/v4",
    requiresApiKey: true,
    defaultModels: [
      { id: "glm-4.5", name: "GLM-4.5", contextWindow: 128000, maxTokens: 8192 },
      { id: "glm-4-plus", name: "GLM-4 Plus", contextWindow: 128000, maxTokens: 8192 },
    ],
  },
  {
    id: "ollama",
    name: "Ollama 本地模型",
    protocol: "openai-completions",
    baseUrl: "http://127.0.0.1:11434/v1",
    requiresApiKey: false,
    defaultModels: [
      { id: "qwen2.5:14b", name: "Qwen2.5 14B", contextWindow: 32768, maxTokens: 8192 },
      { id: "llama3.1:8b", name: "Llama 3.1 8B", contextWindow: 128000, maxTokens: 8192 },
    ],
  },
  {
    id: "custom-openai",
    name: "自定义 OpenAI 兼容网关",
    protocol: "openai-completions",
    baseUrl: "https://api.example.com/v1",
    requiresApiKey: true,
    defaultModels: [],
  },
  {
    id: "custom-anthropic",
    name: "自定义 Anthropic 兼容网关",
    protocol: "anthropic-messages",
    baseUrl: "https://api.example.com",
    requiresApiKey: true,
    defaultModels: [],
  },
];

const ZERO_COST = { input: 0, output: 0, cacheRead: 0, cacheWrite: 0 };
const syncedChannelIds = new WeakMap<ModelRuntime, Set<string>>();

function isLocalBaseUrl(baseUrl: string): boolean {
  try {
    const host = new URL(baseUrl).hostname.toLowerCase();
    return host === "localhost" || host === "127.0.0.1" || host === "::1";
  } catch {
    return false;
  }
}

export function toChannelDto(channel: AgentChannel): AgentChannelDto {
  return {
    id: channel.id,
    name: channel.name,
    protocol: channel.protocol,
    baseUrl: channel.baseUrl,
    hasApiKey: Boolean(channel.apiKey?.trim()),
    apiKeyMasked: maskApiKey(channel.apiKey),
    enabled: channel.enabled,
    models: channel.models,
    ...(channel.headers ? { headers: channel.headers } : {}),
  };
}

function normalizeRuntimeBaseUrl(protocol: ChannelProtocol, baseUrl: string): string {
  const trimmed = baseUrl.trim().replace(/\/+$/, "");
  if (protocol === "anthropic-messages") {
    return trimmed.replace(/\/v1$/i, "");
  }
  return trimmed;
}

function sanitizeHeaders(headers?: Record<string, string>): Record<string, string> | undefined {
  if (!headers) return undefined;
  const out: Record<string, string> = {};
  for (const [k, v] of Object.entries(headers)) {
    // Reject Pi `!command` shell-execution header syntax from untrusted channel settings.
    if (v.trimStart().startsWith("!")) continue;
    out[k] = v;
  }
  return Object.keys(out).length > 0 ? out : undefined;
}

/// 将应用级渠道同步到 Pi ModelRuntime，使自定义渠道与本机 Pi 提供方走同一运行时与流式协议。
export function syncChannelsToRuntime(runtime: ModelRuntime, channels: readonly AgentChannel[] = []): void {
  const prev = syncedChannelIds.get(runtime) ?? new Set<string>();
  const active = new Set<string>();

  for (const ch of channels) {
    if (!ch.enabled || ch.models.length === 0) continue;
    const effectiveKey = ch.apiKey?.trim() || (isLocalBaseUrl(ch.baseUrl) ? "local" : undefined);
    const safeHeaders = sanitizeHeaders(ch.headers);
    runtime.registerProvider(ch.id, {
      name: ch.name,
      api: ch.protocol,
      baseUrl: normalizeRuntimeBaseUrl(ch.protocol, ch.baseUrl),
      ...(effectiveKey ? { apiKey: "configured" } : {}),
      ...(safeHeaders ? { headers: safeHeaders } : {}),
      models: ch.models.map((m) => ({
        id: m.id,
        name: m.name?.trim() || m.id,
        api: ch.protocol,
        input: ["text"],
        cost: ZERO_COST,
        reasoning: m.reasoning ?? false,
        contextWindow: m.contextWindow ?? 128000,
        maxTokens: m.maxTokens ?? 8192,
      })),
    });
    if (effectiveKey) {
      // Use runtime literal key binding so Pi never executes `!command` credential resolvers.
      runtime.setRuntimeApiKey(ch.id, effectiveKey);
    } else {
      runtime.removeRuntimeApiKey(ch.id);
    }
    active.add(ch.id);
  }

  for (const oldId of prev) {
    if (!active.has(oldId)) {
      runtime.removeRuntimeApiKey(oldId);
      runtime.unregisterProvider(oldId);
    }
  }
  syncedChannelIds.set(runtime, active);
}

export function listModels(runtime: ModelRuntime, settings: AppSettings): ModelsDto {
  const channels = settings.channels ?? [];
  const channelById = new Map(channels.map((c) => [c.id, c]));

  const providers: ProviderModelsDto[] = runtime
    .getProviders()
    .map((provider) => {
      const ch = channelById.get(provider.id);
      return {
        id: provider.id,
        name: provider.name,
        baseUrl: provider.baseUrl,
        configured: runtime.hasConfiguredAuth(provider.id),
        source: (ch ? "channel" : "pi") as "channel" | "pi",
        ...(ch ? { protocol: ch.protocol } : {}),
        models: runtime.getModels(provider.id).map((model) => ({
          id: model.id,
          name: model.name,
          contextWindow: model.contextWindow,
        })),
      };
    })
    .filter((provider) => provider.models.length > 0)
    .sort((a, b) => {
      if (a.source !== b.source) return a.source === "channel" ? -1 : 1;
      if (a.configured !== b.configured) return a.configured ? -1 : 1;
      return a.name.localeCompare(b.name);
    });

  const modelError = runtime.getError();
  return {
    default:
      settings.defaultProvider && settings.defaultModel
        ? {
            provider: settings.defaultProvider,
            model: settings.defaultModel,
            ...(settings.defaultThinkingLevel ? { thinkingLevel: settings.defaultThinkingLevel } : {}),
          }
        : null,
    fallback:
      settings.fallbackProvider && settings.fallbackModel
        ? { provider: settings.fallbackProvider, model: settings.fallbackModel }
        : null,
    taskRoutes: settings.taskRoutes ?? {},
    channels: channels.map(toChannelDto),
    presets: CHANNEL_PRESETS,
    providers,
    ...(modelError ? { error: modelError } : {}),
  };
}

function resolveRef(runtime: ModelRuntime, ref?: ModelRef): StepModelSource | undefined {
  if (!ref?.provider || !ref?.model) return undefined;
  if (!runtime.hasConfiguredAuth(ref.provider)) return undefined;
  const model = runtime.getModel(ref.provider, ref.model);
  return model ? { model, runtime, ...(ref.thinkingLevel ? { thinkingLevel: ref.thinkingLevel } : {}) } : undefined;
}

/// 按「任务覆盖 -> 全局默认 -> 备用渠道」返回去重后的候选模型列表，供调用方自动回退。
export function resolveModelCandidates(
  runtime: ModelRuntime,
  settings: AppSettings,
  task?: AgentTaskKind,
): StepModelSource[] {
  const taskRef = task ? settings.taskRoutes?.[task] : undefined;
  const defaultRef =
    settings.defaultProvider && settings.defaultModel
      ? {
          provider: settings.defaultProvider,
          model: settings.defaultModel,
          ...(settings.defaultThinkingLevel ? { thinkingLevel: settings.defaultThinkingLevel } : {}),
        }
      : undefined;
  // When following local Pi default with no task override, keep candidates empty so Pi's own default is used.
  if (!taskRef && !defaultRef) {
    return [];
  }
  const refs: Array<ModelRef | undefined> = [
    taskRef,
    defaultRef,
    settings.fallbackProvider && settings.fallbackModel
      ? { provider: settings.fallbackProvider, model: settings.fallbackModel }
      : undefined,
  ];

  const out: StepModelSource[] = [];
  const seen = new Set<string>();
  for (const ref of refs) {
    const resolved = resolveRef(runtime, ref);
    if (!resolved) continue;
    const key = `${resolved.model.provider}::${resolved.model.id}`;
    if (seen.has(key)) continue;
    seen.add(key);
    out.push(resolved);
  }
  return out;
}

export function resolveConfiguredModel(
  runtime: ModelRuntime,
  settings: AppSettings,
  task?: AgentTaskKind,
): StepModelSource | undefined {
  return resolveModelCandidates(runtime, settings, task)[0];
}

export async function fetchRemoteChannelModels(
  params: {
    protocol: ChannelProtocol;
    baseUrl: string;
    apiKey?: string;
    headers?: Record<string, string>;
  },
  fetchImpl: typeof fetch = fetch,
): Promise<ChannelModelEntry[]> {
  const trimmed = params.baseUrl.trim().replace(/\/+$/, "");
  if (!trimmed) {
    throw new Error("Base URL 不能为空");
  }

  let url: string;
  const headers: Record<string, string> = {
    accept: "application/json",
    ...(params.headers ?? {}),
  };

  if (params.protocol === "anthropic-messages") {
    url = trimmed.endsWith("/v1") ? `${trimmed}/models` : `${trimmed}/v1/models`;
    if (params.apiKey?.trim()) headers["x-api-key"] = params.apiKey.trim();
    if (!headers["anthropic-version"]) headers["anthropic-version"] = "2023-06-01";
  } else {
    url = `${trimmed}/models`;
    if (params.apiKey?.trim()) headers.authorization = `Bearer ${params.apiKey.trim()}`;
  }

  const controller = new AbortController();
  const timer = setTimeout(() => controller.abort(), 12000);
  try {
    const res = await fetchImpl(url, { method: "GET", headers, signal: controller.signal });
    if (!res.ok) {
      const text = await res.text().catch(() => "");
      throw new Error(`HTTP ${res.status}: ${text.slice(0, 200) || res.statusText}`);
    }
    const payload = (await res.json()) as {
      data?: Array<{ id?: unknown; name?: unknown; display_name?: unknown; context_window?: unknown }>;
      models?: Array<{ id?: unknown; name?: unknown; model?: unknown }>;
    };
    const rawItems = Array.isArray(payload.data)
      ? payload.data
      : Array.isArray(payload.models)
        ? payload.models
        : [];
    const seen = new Set<string>();
    const models: ChannelModelEntry[] = [];
    for (const item of rawItems) {
      const id =
        typeof item.id === "string"
          ? item.id.trim()
          : typeof (item as { model?: unknown }).model === "string"
            ? String((item as { model?: unknown }).model).trim()
            : typeof item.name === "string"
              ? item.name.trim()
              : "";
      if (!id || seen.has(id)) continue;
      seen.add(id);
      const displayName =
        typeof (item as { display_name?: unknown }).display_name === "string"
          ? String((item as { display_name?: unknown }).display_name).trim()
          : typeof item.name === "string"
            ? item.name.trim()
            : undefined;
      const rawCw =
        (item as { context_window?: unknown }).context_window ??
        (item as { context_length?: unknown }).context_length ??
        (item as { contextWindow?: unknown }).contextWindow;
      const contextWindow = typeof rawCw === "number" ? rawCw : undefined;
      models.push({
        id,
        ...(displayName && displayName !== id ? { name: displayName } : {}),
        ...(contextWindow && contextWindow > 0 ? { contextWindow } : {}),
      });
    }
    models.sort((a, b) => a.id.localeCompare(b.id));
    return models;
  } finally {
    clearTimeout(timer);
  }
}
