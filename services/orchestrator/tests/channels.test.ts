import fs from "node:fs";
import http from "node:http";
import os from "node:os";
import path from "node:path";
import { afterEach, describe, expect, it } from "vitest";
import { ModelRuntime } from "@earendil-works/pi-coding-agent";
import { maskApiKey, readAppSettings, writeAppSettings, type AgentChannel } from "../src/app_settings";
import {
  fetchRemoteChannelModels,
  listModels,
  resolveModelCandidates,
  syncChannelsToRuntime,
} from "../src/models";
import { buildOrchestratorServer } from "../src/server";

const tmpDirs: string[] = [];

function makeTempDir(): string {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), "sop-channels-test-"));
  tmpDirs.push(dir);
  return dir;
}

afterEach(() => {
  while (tmpDirs.length > 0) {
    const dir = tmpDirs.pop()!;
    fs.rmSync(dir, { recursive: true, force: true });
  }
});

describe("app_settings channels & masking", () => {
  it("masks API keys without leaking the middle segment", () => {
    expect(maskApiKey(undefined)).toBe("");
    expect(maskApiKey("short")).toBe("****");
    expect(maskApiKey("sk-1234567890abcdef")).toBe("sk-1****cdef");
  });

  it("persists channels, fallback, thinking level, and task routes", () => {
    const dir = makeTempDir();
    const file = path.join(dir, "settings.json");
    const channel: AgentChannel = {
      id: "ch-deepseek",
      name: "DeepSeek",
      protocol: "openai-completions",
      baseUrl: "https://api.deepseek.com/v1",
      apiKey: "sk-secret-key-9999",
      enabled: true,
      models: [{ id: "deepseek-chat", name: "DeepSeek Chat", contextWindow: 65536 }],
    };
    writeAppSettings(file, {
      defaultProvider: "ch-deepseek",
      defaultModel: "deepseek-chat",
      defaultThinkingLevel: "medium",
      fallbackProvider: "ch-ollama",
      fallbackModel: "qwen2.5:14b",
      channels: [channel],
      taskRoutes: {
        routing: { provider: "ch-deepseek", model: "deepseek-chat", thinkingLevel: "low" },
      },
    });

    const loaded = readAppSettings(file);
    expect(loaded.defaultProvider).toBe("ch-deepseek");
    expect(loaded.defaultThinkingLevel).toBe("medium");
    expect(loaded.fallbackProvider).toBe("ch-ollama");
    expect(loaded.channels).toHaveLength(1);
    expect(loaded.channels?.[0]?.apiKey).toBe("sk-secret-key-9999");
    expect(loaded.taskRoutes?.routing?.thinkingLevel).toBe("low");
  });
});

describe("ModelRuntime sync, candidate routing, and /models fetch", () => {
  it("syncs enabled channels to Pi ModelRuntime and orders task -> default -> fallback candidates", async () => {
    const runtime = await ModelRuntime.create();
    const channels: AgentChannel[] = [
      {
        id: "ch-primary",
        name: "Primary OpenAI",
        protocol: "openai-completions",
        baseUrl: "https://api.example.com/v1",
        apiKey: "sk-primary-12345678",
        enabled: true,
        models: [{ id: "gpt-4o-mini", reasoning: true }, { id: "gpt-4o" }],
      },
      {
        id: "ch-local",
        name: "Local Ollama",
        protocol: "openai-completions",
        baseUrl: "http://127.0.0.1:11434/v1",
        enabled: true,
        models: [{ id: "qwen2.5:14b" }],
      },
      {
        id: "ch-disabled",
        name: "Disabled",
        protocol: "anthropic-messages",
        baseUrl: "https://api.anthropic.com",
        apiKey: "sk-ant-12345678",
        enabled: false,
        models: [{ id: "claude-sonnet-4-5" }],
      },
    ];

    syncChannelsToRuntime(runtime, channels);

    expect(runtime.getModel("ch-primary", "gpt-4o-mini")).toBeDefined();
    expect(runtime.getModel("ch-primary", "gpt-4o-mini")?.reasoning).toBe(true);
    expect(runtime.hasConfiguredAuth("ch-primary")).toBe(true);
    expect(runtime.hasConfiguredAuth("ch-local")).toBe(true);
    expect(runtime.getModel("ch-disabled", "claude-sonnet-4-5")).toBeUndefined();

    const candidates = resolveModelCandidates(
      runtime,
      {
        defaultProvider: "ch-primary",
        defaultModel: "gpt-4o-mini",
        defaultThinkingLevel: "medium",
        fallbackProvider: "ch-local",
        fallbackModel: "qwen2.5:14b",
        channels,
        taskRoutes: {
          routing: { provider: "ch-primary", model: "gpt-4o", thinkingLevel: "high" },
        },
      },
      "routing",
    );

    expect(candidates.map((c) => `${c.model.provider}/${c.model.id}`)).toEqual([
      "ch-primary/gpt-4o",
      "ch-primary/gpt-4o-mini",
      "ch-local/qwen2.5:14b",
    ]);
    expect(candidates[0]?.thinkingLevel).toBe("high");
    expect(candidates[1]?.thinkingLevel).toBe("medium");

    const dto = listModels(runtime, { channels });
    const primaryProvider = dto.providers.find((p) => p.id === "ch-primary");
    expect(primaryProvider?.source).toBe("channel");
    expect(primaryProvider?.configured).toBe(true);

    // Removing a channel unregisters it cleanly from runtime.
    syncChannelsToRuntime(runtime, [channels[1]!]);
    expect(runtime.getModel("ch-primary", "gpt-4o-mini")).toBeUndefined();
    expect(runtime.getModel("ch-local", "qwen2.5:14b")).toBeDefined();
  });

  it("fetches remote /models from OpenAI-compatible and Anthropic-compatible endpoints", async () => {
    const server = http.createServer((req, res) => {
      res.setHeader("content-type", "application/json");
      if (req.url === "/v1/models" && req.headers["x-api-key"] === "ant-key") {
        res.end(
          JSON.stringify({
            data: [{ id: "claude-sonnet-4-5", display_name: "Claude Sonnet 4.5" }],
          }),
        );
        return;
      }
      if (req.url === "/v1/models" && req.headers.authorization === "Bearer oa-key") {
        res.end(
          JSON.stringify({
            data: [{ id: "deepseek-chat", context_length: 65536 }, { id: "deepseek-reasoner" }],
          }),
        );
        return;
      }
      res.statusCode = 401;
      res.end(JSON.stringify({ error: "unauthorized" }));
    });

    await new Promise<void>((resolve) => server.listen(0, "127.0.0.1", resolve));
    const addr = server.address();
    const port = typeof addr === "object" && addr ? addr.port : 0;

    try {
      const openaiModels = await fetchRemoteChannelModels({
        protocol: "openai-completions",
        baseUrl: `http://127.0.0.1:${port}/v1`,
        apiKey: "oa-key",
      });
      expect(openaiModels.map((m) => m.id)).toEqual(["deepseek-chat", "deepseek-reasoner"]);
      expect(openaiModels[0]?.contextWindow).toBe(65536);

      const anthropicModels = await fetchRemoteChannelModels({
        protocol: "anthropic-messages",
        baseUrl: `http://127.0.0.1:${port}`,
        apiKey: "ant-key",
      });
      expect(anthropicModels).toEqual([{ id: "claude-sonnet-4-5", name: "Claude Sonnet 4.5" }]);
    } finally {
      await new Promise<void>((resolve) => server.close(() => resolve()));
    }
  });
});

describe("Channel & routing HTTP API", () => {
  it("supports channel CRUD with masked secrets and routing persistence", async () => {
    const dir = makeTempDir();
    const app = await buildOrchestratorServer({
      dataDir: dir,
      authToken: "test-token",
    });
    const headers = { authorization: "Bearer test-token", "content-type": "application/json" };

    try {
      const created = await app.inject({
        method: "POST",
        url: "/api/v1/channels",
        headers,
        payload: {
          name: "Custom DeepSeek",
          protocol: "openai-completions",
          baseUrl: "https://api.deepseek.com/v1",
          apiKey: "sk-live-secret-987654",
          enabled: true,
          models: [{ id: "deepseek-chat" }],
        },
      });
      expect(created.statusCode).toBe(200);
      const createdBody = created.json() as {
        channel: { id: string; hasApiKey: boolean; apiKeyMasked: string; apiKey?: string };
        models: { channels: Array<{ id: string }>; providers: Array<{ id: string; source?: string }> };
      };
      expect(createdBody.channel.hasApiKey).toBe(true);
      expect(createdBody.channel.apiKeyMasked).toBe("sk-l****7654");
      expect(createdBody.channel.apiKey).toBeUndefined();
      expect(createdBody.models.providers.some((p) => p.id === createdBody.channel.id && p.source === "channel")).toBe(
        true,
      );

      // Update channel without sending apiKey preserves existing secret.
      const updated = await app.inject({
        method: "PUT",
        url: `/api/v1/channels/${encodeURIComponent(createdBody.channel.id)}`,
        headers,
        payload: {
          name: "Custom DeepSeek Pro",
          protocol: "openai-completions",
          baseUrl: "https://api.deepseek.com/v1",
          enabled: true,
          models: [{ id: "deepseek-chat" }, { id: "deepseek-reasoner" }],
        },
      });
      expect(updated.statusCode).toBe(200);
      expect(updated.json().channel.apiKeyMasked).toBe("sk-l****7654");

      // Save routing.
      const routed = await app.inject({
        method: "PUT",
        url: "/api/v1/models/routing",
        headers,
        payload: {
          default: { provider: createdBody.channel.id, model: "deepseek-chat", thinkingLevel: "medium" },
          taskRoutes: {
            routing: { provider: createdBody.channel.id, model: "deepseek-reasoner", thinkingLevel: "high" },
          },
        },
      });
      expect(routed.statusCode).toBe(200);
      expect(routed.json().models.default).toEqual({
        provider: createdBody.channel.id,
        model: "deepseek-chat",
        thinkingLevel: "medium",
      });
      expect(routed.json().models.taskRoutes.routing.model).toBe("deepseek-reasoner");

      // Deleting channel clears dependent route references.
      const deleted = await app.inject({
        method: "DELETE",
        url: `/api/v1/channels/${encodeURIComponent(createdBody.channel.id)}`,
        headers: { authorization: "Bearer test-token" },
      });
      expect(deleted.statusCode).toBe(200);
      expect(deleted.json().models.default).toBeNull();
      expect(deleted.json().models.channels).toHaveLength(0);
    } finally {
      await app.close();
    }
  });
});
