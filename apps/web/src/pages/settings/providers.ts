import type { ApiFormat, ExtendedModelSpec } from "../../lib/chat";
import type { ConnectionTest } from "../../model/ConnectionTest";

export type ProviderPreset = {
  label: string;
  name: string;
  baseUrl: string;
  apiFormat?: ApiFormat;
  models: ExtendedModelSpec[];
};

/** 地址和模型规格只取厂商公开文档里写明的：DeepSeek API 文档的模型详情表、阿里云百炼的千问模型说明。 */
export const providerPresets: ProviderPreset[] = [
  {
    label: "DeepSeek",
    name: "DeepSeek",
    baseUrl: "https://api.deepseek.com",
    models: [
      { id: "deepseek-flash", contextWindow: 1_000_000, maxOutputTokens: 384_000, vision: true },
      { id: "deepseek-v4-pro", contextWindow: 1_000_000, maxOutputTokens: 384_000, vision: false },
    ],
  },
  {
    label: "通义千问",
    name: "通义千问",
    baseUrl: "https://dashscope.aliyuncs.com/compatible-mode/v1",
    models: [{ id: "qwen3.8-max", contextWindow: 1_000_000, maxOutputTokens: 131_072, vision: true }],
  },
  {
    label: "OpenAI",
    name: "OpenAI",
    baseUrl: "https://api.openai.com/v1",
    models: [
      { id: "gpt-4.1", contextWindow: 1_047_576, maxOutputTokens: 32_768, vision: true, reasoning: false },
      { id: "o4-mini", contextWindow: 200_000, maxOutputTokens: 100_000, vision: true, reasoning: true, reasoningEffort: "medium" },
    ],
  },
  {
    label: "Anthropic",
    name: "Anthropic",
    baseUrl: "https://api.anthropic.com",
    apiFormat: "anthropic",
    models: [
      { id: "claude-sonnet-4-5", contextWindow: 200_000, maxOutputTokens: 64_000, vision: true, reasoning: true, reasoningEffort: "medium" },
      { id: "claude-haiku-4-5", contextWindow: 200_000, maxOutputTokens: 64_000, vision: true, reasoning: false },
    ],
  },
  {
    label: "OpenRouter",
    name: "OpenRouter",
    baseUrl: "https://openrouter.ai/api/v1",
    models: [
      { id: "anthropic/claude-sonnet-4", contextWindow: 200_000, maxOutputTokens: 64_000, vision: true, reasoning: true },
      { id: "openai/gpt-4.1-mini", contextWindow: 1_047_576, maxOutputTokens: 32_768, vision: true, reasoning: false },
    ],
  },
  {
    label: "Ollama（本地）",
    name: "Ollama",
    baseUrl: "http://127.0.0.1:11434/v1",
    models: [
      { id: "qwen3:8b", contextWindow: 131_072, maxOutputTokens: 32_768, vision: false, reasoning: true },
      { id: "llama3.2:3b", contextWindow: 131_072, maxOutputTokens: 8_192, vision: false, reasoning: false },
    ],
  },
  { label: "OpenAI 兼容自建", name: "自建服务", baseUrl: "", models: [] },
];

/** token 数写成 384K、128K、1M：先按十进制整除，再按 1024 的倍数；都不整除的照原数显示。 */
export function formatTokens(tokens: number): string {
  for (const [unit, size] of [["M", 1_000_000], ["M", 1024 * 1024], ["K", 1000], ["K", 1024]] as const) {
    if (tokens >= size && tokens % size === 0) return `${tokens / size}${unit}`;
  }
  return String(tokens);
}

export function testSummary(test: ConnectionTest): string {
  return test.kind === "ok" ? `${test.latencyMs} ms · ${test.models} 个模型` : `连接失败：${test.message}`;
}
