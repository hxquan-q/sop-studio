import { describe, expect, it } from "vitest";
import { createApiClient } from "./api";
import type { RuntimeEndpoint } from "./transport";

const endpoint: RuntimeEndpoint = {
  mode: "web-bs",
  httpBase: "/api/v1",
  httpBaseUrl: "/api/v1",
  wsBase: "ws://localhost/ws",
  wsUrl: "ws://localhost/ws",
  headers: {},
  authHeader: {},
};

describe("API request headers", () => {
  it("does not set JSON content-type for a bodyless request", async () => {
    let requestInit: RequestInit | undefined;
    const fetchImpl: typeof fetch = async (_input, init) => {
      requestInit = init;
      return new Response(JSON.stringify({ ingest_id: "ingest-1", state: "cancelled" }));
    };

    await createApiClient(endpoint, fetchImpl).cancelIngest("ingest-1");

    expect(requestInit?.method).toBe("DELETE");
    expect(new Headers(requestInit?.headers).has("content-type")).toBe(false);
  });
});
