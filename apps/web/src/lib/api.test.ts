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

describe("Agent run API", () => {
  it("streams typed events and posts proposal decisions", async () => {
    const calls: string[] = [];
    const requestBodies: Array<string | null> = [];
    const requestHeaders: Headers[] = [];
    const fetchImpl: typeof fetch = async (input, init) => {
      const url = String(input);
      calls.push(url);
      requestBodies.push(typeof init?.body === "string" ? init.body : null);
      requestHeaders.push(new Headers(init?.headers));
      if (url.endsWith("/agent/stream")) {
        return new Response(
          'event: run_start\ndata: {"run_id":"r1","model":"test"}\n\n' +
            'event: run_end\ndata: {"ok":true,"ms":100}\n\n',
          { headers: { "content-type": "text/event-stream" } },
        );
      }
      if (url.endsWith("/highlight-suggestions")) {
        return new Response(
          'event: progress\ndata: {"op_code":"A06","index":1,"total":1,"state":"running"}\n\n' +
            'event: result\ndata: {"proposals":[],"failures":[]}\n\n',
          { headers: { "content-type": "text/event-stream" } },
        );
      }
      return new Response(JSON.stringify({
        proposal: {
          id: "p1",
          action: "revise_instructions",
          op_code: "A06",
          payload: {},
          summary: "补充作业步骤",
          state: "accepted",
          at: "2026-01-01T00:00:00.000Z",
        },
      }));
    };
    const api = createApiClient(endpoint, fetchImpl);
    const events: string[] = [];
    const highlightProgress: string[] = [];
    await api.streamAgentRun(
      "ZX-1149",
      { message: "查一下", op_code: "A06", after_item_id: "review_board" },
      (event) => events.push(event.event),
    );
    await api.acceptProposal("ZX-1149", "p1");
    await api.rejectProposal("ZX-1149", "p1");
    await api.suggestHighlights("ZX-1149", ["A06"], (progress) => highlightProgress.push(`${progress.op_code}:${progress.state}`));

    expect(events).toEqual(["run_start", "run_end"]);
    expect(highlightProgress).toEqual(["A06:running"]);
    expect(calls).toEqual([
      "/api/v1/jobs/ZX-1149/agent/stream",
      "/api/v1/jobs/ZX-1149/agent/proposals/p1/accept",
      "/api/v1/jobs/ZX-1149/agent/proposals/p1/reject",
      "/api/v1/jobs/ZX-1149/highlight-suggestions",
    ]);
    expect(requestBodies[3]).toBe(JSON.stringify({ op_codes: ["A06"] }));
    expect(requestHeaders[3]?.get("accept")).toBe("text/event-stream");
  });
});
