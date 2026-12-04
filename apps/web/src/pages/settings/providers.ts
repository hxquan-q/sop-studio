import type { ConnectionTest } from "../../model/ConnectionTest";
import type { ModelSpec } from "../../model/ModelSpec";

export type ProviderPreset = { label: string; name: string; baseUrl: string; models: ModelSpec[] };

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
