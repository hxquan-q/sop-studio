import fs from "node:fs";
import path from "node:path";

export type ChannelProtocol = "openai-completions" | "openai-responses" | "anthropic-messages";

export type AgentTaskKind = "routing" | "material_assign" | "step_author" | "step_chat";

export interface ChannelModelEntry {
  id: string;
  name?: string;
  contextWindow?: number;
  maxTokens?: number;
  reasoning?: boolean;
}

export interface AgentChannel {
  id: string;
  name: string;
  protocol: ChannelProtocol;
  baseUrl: string;
  apiKey?: string;
  enabled: boolean;
  models: ChannelModelEntry[];
  headers?: Record<string, string>;
}

export type ThinkingLevel = "off" | "minimal" | "low" | "medium" | "high" | "xhigh";

export interface ModelRef {
  provider: string;
  model: string;
  thinkingLevel?: ThinkingLevel;
}

/// SOP Studio 自己的应用级设置；Pi 的全局配置（~/.pi/agent）不在这里改。
export interface AppSettings {
  defaultProvider?: string;
  defaultModel?: string;
  defaultThinkingLevel?: ThinkingLevel;
  fallbackProvider?: string;
  fallbackModel?: string;
  channels?: AgentChannel[];
  taskRoutes?: Partial<Record<AgentTaskKind, ModelRef>>;
}

const VALID_PROTOCOLS = new Set<ChannelProtocol>([
  "openai-completions",
  "openai-responses",
  "anthropic-messages",
]);

const VALID_TASKS: readonly AgentTaskKind[] = [
  "routing",
  "material_assign",
  "step_author",
  "step_chat",
];

export function maskApiKey(apiKey?: string): string {
  const key = apiKey?.trim() ?? "";
  if (!key) return "";
  if (key.length <= 8) return "****";
  return `${key.slice(0, 4)}****${key.slice(-4)}`;
}

const VALID_THINKING = new Set<ThinkingLevel>(["off", "minimal", "low", "medium", "high", "xhigh"]);

function parseModelRef(raw: unknown): ModelRef | undefined {
  if (!raw || typeof raw !== "object") return undefined;
  const { provider, model, thinkingLevel } = raw as Record<string, unknown>;
  if (typeof provider !== "string" || typeof model !== "string") return undefined;
  const p = provider.trim();
  const m = model.trim();
  if (!p || !m) return undefined;
  const tl = typeof thinkingLevel === "string" && VALID_THINKING.has(thinkingLevel as ThinkingLevel)
    ? (thinkingLevel as ThinkingLevel)
    : undefined;
  return tl ? { provider: p, model: m, thinkingLevel: tl } : { provider: p, model: m };
}

function parseChannel(raw: unknown): AgentChannel | undefined {
  if (!raw || typeof raw !== "object") return undefined;
  const obj = raw as Record<string, unknown>;
  const id = typeof obj.id === "string" ? obj.id.trim() : "";
  const name = typeof obj.name === "string" ? obj.name.trim() : "";
  const protocol = obj.protocol as ChannelProtocol;
  const baseUrl = typeof obj.baseUrl === "string" ? obj.baseUrl.trim() : "";
  if (!id || !name || !VALID_PROTOCOLS.has(protocol) || !baseUrl) return undefined;

  const models: ChannelModelEntry[] = [];
  if (Array.isArray(obj.models)) {
    const seen = new Set<string>();
    for (const item of obj.models) {
      if (!item || typeof item !== "object") continue;
      const m = item as Record<string, unknown>;
      const mid = typeof m.id === "string" ? m.id.trim() : "";
      if (!mid || seen.has(mid)) continue;
      seen.add(mid);
      models.push({
        id: mid,
        ...(typeof m.name === "string" && m.name.trim() ? { name: m.name.trim() } : {}),
        ...(typeof m.contextWindow === "number" && m.contextWindow > 0 ? { contextWindow: m.contextWindow } : {}),
        ...(typeof m.maxTokens === "number" && m.maxTokens > 0 ? { maxTokens: m.maxTokens } : {}),
        ...(typeof m.reasoning === "boolean" ? { reasoning: m.reasoning } : {}),
      });
    }
  }

  let headers: Record<string, string> | undefined;
  if (obj.headers && typeof obj.headers === "object" && !Array.isArray(obj.headers)) {
    const clean: Record<string, string> = {};
    for (const [k, v] of Object.entries(obj.headers as Record<string, unknown>)) {
      if (k.trim() && typeof v === "string") clean[k.trim()] = v;
    }
    if (Object.keys(clean).length > 0) headers = clean;
  }

  return {
    id,
    name,
    protocol,
    baseUrl,
    ...(typeof obj.apiKey === "string" && obj.apiKey.trim() ? { apiKey: obj.apiKey.trim() } : {}),
    enabled: obj.enabled !== false,
    models,
    ...(headers ? { headers } : {}),
  };
}

export function appSettingsPath(dataRoot: string): string {
  return path.join(dataRoot, "settings.json");
}

export function readAppSettings(dataRoot: string): AppSettings {
  let raw: unknown;
  try {
    raw = JSON.parse(fs.readFileSync(appSettingsPath(dataRoot), "utf8"));
  } catch {
    return {};
  }
  if (!raw || typeof raw !== "object") return {};
  const obj = raw as Record<string, unknown>;
  const channels = Array.isArray(obj.channels)
    ? obj.channels.map(parseChannel).filter((c): c is AgentChannel => Boolean(c))
    : undefined;

  let taskRoutes: Partial<Record<AgentTaskKind, ModelRef>> | undefined;
  if (obj.taskRoutes && typeof obj.taskRoutes === "object") {
    const nextRoutes: Partial<Record<AgentTaskKind, ModelRef>> = {};
    for (const task of VALID_TASKS) {
      const ref = parseModelRef((obj.taskRoutes as Record<string, unknown>)[task]);
      if (ref) nextRoutes[task] = ref;
    }
    if (Object.keys(nextRoutes).length > 0) taskRoutes = nextRoutes;
  }

  const defaultThinkingLevel =
    typeof obj.defaultThinkingLevel === "string" && VALID_THINKING.has(obj.defaultThinkingLevel as ThinkingLevel)
      ? (obj.defaultThinkingLevel as ThinkingLevel)
      : undefined;

  return {
    defaultProvider: typeof obj.defaultProvider === "string" ? obj.defaultProvider : undefined,
    defaultModel: typeof obj.defaultModel === "string" ? obj.defaultModel : undefined,
    ...(defaultThinkingLevel ? { defaultThinkingLevel } : {}),
    fallbackProvider: typeof obj.fallbackProvider === "string" ? obj.fallbackProvider : undefined,
    fallbackModel: typeof obj.fallbackModel === "string" ? obj.fallbackModel : undefined,
    ...(channels && channels.length > 0 ? { channels } : {}),
    ...(taskRoutes ? { taskRoutes } : {}),
  };
}

export function writeAppSettings(dataRoot: string, next: AppSettings): AppSettings {
  fs.mkdirSync(dataRoot, { recursive: true });
  const file = appSettingsPath(dataRoot);
  const tmp = `${file}.${process.pid}.tmp`;
  fs.writeFileSync(tmp, `${JSON.stringify(next, null, 2)}\n`, { encoding: "utf8", mode: 0o600 });
  fs.renameSync(tmp, file);
  return next;
}
