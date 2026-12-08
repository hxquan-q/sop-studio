import { expect, it } from "vitest";
import type { ChatSettings } from "../model/ChatSettings";
import { configuredModelSpec, defaultModel } from "./useChatSettings";

const spec = { id: "local-test", contextWindow: 8192, maxOutputTokens: 1024, vision: false };
const model = { providerId: "primary", model: spec.id };
const config: ChatSettings = {
  providers: [
    { id: "unconfigured", name: "合成未配置服务", baseUrl: "", keySet: false, models: [spec] },
    { id: "primary", name: "合成服务", baseUrl: "", keySet: true, models: [spec] },
  ],
  subAgents: 1, limits: { maxRework: 1, subAgentsMin: 1, subAgentsDefault: 1, subAgentsMax: 2 },
};

it("可配置选择必须是同服务同模型且已经存有密钥", () => {
  expect(configuredModelSpec(config, model)).toBe(spec);
  for (const unavailable of [
    { providerId: "missing", model: spec.id },
    { providerId: "unconfigured", model: spec.id },
    { providerId: "primary", model: "old-entry" },
    undefined,
  ]) expect(configuredModelSpec(config, unavailable)).toBeUndefined();
});

it("新对话不会预选本机目录里不存在的默认模型，同服务的有效模型仍可选", () => {
  expect(defaultModel({ ...config, defaultModel: { ...model, model: "old-entry" } })).toEqual(model);
  expect(defaultModel({ ...config, providers: [config.providers[0]!] })).toBeUndefined();
});
