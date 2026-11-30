import { describe, expect, it } from "vitest";
import {
  createTransport,
  resolveRuntimeEndpoint,
  resolveSidecarCommandTarget,
  type WindowLike,
} from "./transport";

describe("RuntimeTransport dual-mode resolution (M0)", () => {
  it("resolves Web B/S mode on standard HTTP browser environment", async () => {
    const win: WindowLike = {
      location: { protocol: "http:", host: "sop.internal:5173" },
    };
    const ep = await resolveRuntimeEndpoint(win);
    expect(ep.mode).toBe("web-bs");
    expect(ep.httpBase).toBe("/api/v1");
    expect(ep.httpBaseUrl).toBe("/api/v1");
    expect(ep.wsBase).toBe("ws://sop.internal:5173/ws");
    expect(ep.wsUrl).toBe("ws://sop.internal:5173/ws");
    expect(ep.headers).toEqual({});
    expect(ep.authHeader).toEqual({});
  });

  it("upgrades WebSocket scheme to wss:// when served over HTTPS", async () => {
    const win: WindowLike = {
      location: { protocol: "https:", host: "sop.corp.example" },
    };
    const ep = await createTransport(win);
    expect(ep.mode).toBe("web-bs");
    expect(ep.wsBase).toBe("wss://sop.corp.example/ws");
  });

  it("resolves Tauri v2 offline mode via __TAURI_INTERNALS__ and injects Bearer token", async () => {
    const win: WindowLike = {
      location: { protocol: "http:", host: "tauri.localhost" },
      __TAURI_INTERNALS__: {},
    };
    const ep = await resolveRuntimeEndpoint(win, async (cmd) => {
      expect(cmd).toBe("get_sidecar_endpoint");
      return { port: 49215, token: "a1b2c3d4e5f60718293a4b5c6d7e8f90" };
    });
    expect(ep.mode).toBe("tauri-offline");
    expect(ep.httpBase).toBe("http://127.0.0.1:49215/api/v1");
    expect(ep.httpBaseUrl).toBe("http://127.0.0.1:49215/api/v1");
    expect(ep.wsBase).toBe("ws://127.0.0.1:49215/ws");
    expect(ep.wsUrl).toBe("ws://127.0.0.1:49215/ws");
    expect(ep.headers).toEqual({
      Authorization: "Bearer a1b2c3d4e5f60718293a4b5c6d7e8f90",
    });
    expect(ep.authHeader).toEqual(ep.headers);
  });

  it("rejects hostile or malformed sidecar ports and empty tokens in Tauri mode", async () => {
    const win: WindowLike = {
      location: { protocol: "http:", host: "tauri.localhost" },
      __TAURI_INTERNALS__: {},
    };
    await expect(
      resolveRuntimeEndpoint(win, async () => ({ port: 0, token: "validtoken" })),
    ).rejects.toThrow(/Invalid sidecar port/i);

    await expect(
      resolveRuntimeEndpoint(win, async () => ({ port: 70000, token: "validtoken" })),
    ).rejects.toThrow(/Invalid sidecar port/i);

    await expect(
      resolveRuntimeEndpoint(win, async () => ({ port: 18420, token: "   " })),
    ).rejects.toThrow(/Invalid sidecar auth token/i);

    await expect(
      resolveRuntimeEndpoint(win, async () => ({ port: 18420, token: "bad\r\nheader" })),
    ).rejects.toThrow(/Invalid sidecar auth token/i);
  });

  it("retries sidecar endpoint discovery until the port is reported", async () => {
    const win: WindowLike = {
      location: { protocol: "http:", host: "tauri.localhost" },
      __TAURI_INTERNALS__: {},
    };
    const notReady = new Error("sop-orchestrator did not report a port yet");
    let calls = 0;
    let elapsedMs = 0;

    const endpoint = await createTransport(
      win,
      async () => {
        calls += 1;
        if (calls <= 2) throw notReady;
        return { port: 49215, token: "a1b2c3d4e5f60718" };
      },
      {
        retryIntervalMs: 250,
        timeoutMs: 30_000,
        sleep: async (ms) => {
          elapsedMs += ms;
        },
        now: () => elapsedMs,
      },
    );

    expect(calls).toBe(3);
    expect(elapsedMs).toBe(500);
    expect(endpoint.mode).toBe("tauri-offline");
    expect(endpoint.httpBase).toBe("http://127.0.0.1:49215/api/v1");
  });

  it("rejects with the last not-ready error after the retry timeout", async () => {
    const win: WindowLike = {
      location: { protocol: "http:", host: "tauri.localhost" },
      __TAURI_INTERNALS__: {},
    };
    const notReady = new Error("sop-orchestrator did not report a port yet");
    let calls = 0;
    let elapsedMs = 0;

    await expect(
      createTransport(
        win,
        async () => {
          calls += 1;
          throw notReady;
        },
        {
          retryIntervalMs: 250,
          timeoutMs: 500,
          sleep: async (ms) => {
            elapsedMs += ms;
          },
          now: () => elapsedMs,
        },
      ),
    ).rejects.toBe(notReady);

    expect(calls).toBe(3);
    expect(elapsedMs).toBe(500);
  });

  it("does not retry sidecar endpoint errors other than not-ready", async () => {
    const win: WindowLike = {
      location: { protocol: "http:", host: "tauri.localhost" },
      __TAURI_INTERNALS__: {},
    };
    const failure = new Error("permission denied");
    let calls = 0;

    await expect(
      createTransport(win, async () => {
        calls += 1;
        throw failure;
      }),
    ).rejects.toBe(failure);

    expect(calls).toBe(1);
  });

  it("enforces Tauri v2 JS vs Rust sidecar path rule and blocks path traversal", () => {
    expect(resolveSidecarCommandTarget("solidcraft-cli", "js")).toBe("binaries/solidcraft-cli");
    expect(resolveSidecarCommandTarget("solidcraft-cli", "rust")).toBe("solidcraft-cli");
    expect(resolveSidecarCommandTarget("sop-orchestrator", "js")).toBe("binaries/sop-orchestrator");
    expect(resolveSidecarCommandTarget("sop-orchestrator", "rust")).toBe("sop-orchestrator");

    expect(() => resolveSidecarCommandTarget("../cmd.exe", "js")).toThrow(/Disallowed sidecar/i);
    expect(() => resolveSidecarCommandTarget("binaries/solidcraft-cli", "rust")).toThrow(
      /Disallowed sidecar/i,
    );
  });
});
