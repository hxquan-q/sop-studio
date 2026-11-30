// @vitest-environment jsdom

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { IngestDetail, JobDetail, RoutingStep } from "../lib/api";
import { createApiClient } from "../lib/api";
import type { RuntimeEndpoint } from "../lib/transport";
import { useWorkbenchStore } from "./workbench";
import { useAgentPipelineStore } from "./agentPipeline";

const originalConfirmIngest = useWorkbenchStore.getState().confirmIngest;

const endpoint: RuntimeEndpoint = {
  mode: "web-bs",
  httpBase: "/api/v1",
  httpBaseUrl: "/api/v1",
  wsBase: "ws://localhost/ws",
  wsUrl: "ws://localhost/ws",
  headers: {},
  authHeader: {},
};

function jsonResponse(body: unknown, status = 200): Response {
  return new Response(JSON.stringify(body), {
    status,
    headers: { "content-type": "application/json" },
  });
}

function routingStep(): RoutingStep {
  return {
    op_code: "OP10",
    op_name: "合成支架装配",
    is_key: false,
    std: "",
    steps: [],
    materials: [{ code: "BRACKET", name: "支架", qty: 1 }],
    tools: [],
    mutual_checks: [],
    self_checks: [],
    notes: [],
    params: [],
  };
}

function ingestDetail(state: "running" | "done" = "done"): IngestDetail {
  return {
    ingest_id: "ingest-1",
    product_code: "ZX-1149",
    bom_version: "V1.01",
    stages: {
      bom: { state },
      routing: { state },
      model: { state },
    },
    bom_rows: [
      { part_code: "BRACKET", bom_name: "支架", qty: 1, unit: "件", bom_sheet: "BOM" },
      { part_code: "SCREW", bom_name: "固定螺钉", qty: 2, unit: "个", bom_sheet: "BOM" },
    ],
    routing_steps: [routingStep()],
    has_backdrop: true,
  };
}

function jobDetail(generationState: "queued" | "running" | "done" | "failed" | "skipped" = "queued"): JobDetail {
  return {
    job_id: "ZX-1149-V1.01",
    product_code: "ZX-1149",
    bom_version: "V1.01",
    updated_at: "2026-01-01T00:00:00.000Z",
    has_backdrop: false,
    blockers: ["OP10 质量标记未清除"],
    operations: [
      {
        slice: {
          op_code: "OP10",
          sheet_name: "OP10",
          is_critical_star: true,
          channel: "cad_3d",
          jig_codes: [],
          active_parts: [],
          historical_occurrences: [],
          authorized_constraints: [],
          allowed_warnings: [],
          ambiguity_flag: false,
          quality_flags: [],
          slice_sha256: "test",
        },
        candidate: {
          instructions_text: "模板作业内容",
          callouts: [],
          active_bboxes_px: [],
          has_section_cut: false,
          vlm_clarity_passed: true,
        },
        scorecard: {
          allPassed: true,
          gates: {
            G1: { passed: true, reasons: [] },
            G2: { passed: true, reasons: [] },
            G3: { passed: true, reasons: [] },
            G4: { passed: true, reasons: [] },
          },
        },
        signoff: undefined,
        author: "template",
        generation: { state: generationState },
        chat: [
          { role: "assistant", text: "第一稿", proposal: "第一稿正文", at: "2026-01-01T00:00:00.000Z" },
          { role: "user", text: "再修改", at: "2026-01-01T00:01:00.000Z" },
          { role: "assistant", text: "第二稿", proposal: "第二稿正文", at: "2026-01-01T00:02:00.000Z" },
        ],
      },
    ],
    audit: [],
  };
}

function createHarness() {
  const requests: Array<{ url: string; init?: RequestInit }> = [];
  let pollCount = 0;
  let currentJob = jobDetail();
  const fetchMock = vi.fn(async (input: RequestInfo | URL, init?: RequestInit): Promise<Response> => {
    const url = String(input);
    const method = init?.method ?? "GET";
    requests.push({ url, init });

    if (url === "/api/v1/ingest" && method === "POST") return jsonResponse({ ingest_id: "ingest-1" });
    if (url === "/api/v1/ingest/ingest-1" && method === "GET") {
      pollCount += 1;
      return jsonResponse(ingestDetail(pollCount === 1 ? "running" : "done"));
    }
    if (url === "/api/v1/ingest/ingest-1" && method === "DELETE") {
      return jsonResponse({ ingest_id: "ingest-1", state: "cancelled" });
    }
    if (url === "/api/v1/ingest/ingest-1/assign-materials" && method === "POST") {
      return jsonResponse({
        assignments: [{ code: "SCREW", op_code: "OP10", reason: "用于固定支架" }],
      });
    }
    if (url === "/api/v1/ingest/ingest-1/confirm" && method === "POST") {
      return jsonResponse({ job_id: "ZX-1149-V1.01", operation_count: 1 });
    }
    if (url === "/api/v1/jobs/ZX-1149-V1.01/highlight-suggestions" && method === "POST") {
      return new Response(
        'event: progress\ndata: {"op_code":"OP10","index":1,"total":1,"state":"running"}\n\n' +
          'event: progress\ndata: {"op_code":"OP10","index":1,"total":1,"state":"done"}\n\n' +
          'event: result\ndata: {"proposals":[],"failures":[]}\n\n',
        { headers: { "content-type": "text/event-stream" } },
      );
    }
    if (url === "/api/v1/jobs/ZX-1149-V1.01/generate/stream" && method === "POST") {
      currentJob = jobDetail("done");
      return new Response(
        [
          'event: queued\ndata: {"operations":[{"op_code":"OP10","state":"queued"}]}\n\n',
          'event: delta\ndata: {"op_code":"OP10","text":"草稿"}\n\n',
          'event: op\ndata: {"op_code":"OP10","state":"done"}\n\n',
          "event: done\ndata: {}\n\n",
        ].join(""),
        { headers: { "content-type": "text/event-stream" } },
      );
    }
    if (url === "/api/v1/jobs/ZX-1149-V1.01/operations/OP10/signoff" && method === "POST") {
      return jsonResponse({ op_code: "OP10", signoff: { process_engineer: "张工", quality_engineer: "李工", signed_at: "2026-01-01" } });
    }
    if (url === "/api/v1/jobs/ZX-1149-V1.01/operations/OP10" && method === "PATCH") {
      return jsonResponse({
        op_code: "OP10",
        scorecard: jobDetail().operations[0]?.scorecard,
        quality_flags: [],
      });
    }
    if (url === "/api/v1/jobs/ZX-1149-V1.01/export" && method === "POST") {
      return jsonResponse(
        { code: "RELEASE_GATE_LOCKED", message: "release blockers", blockers: ["OP10 质量标记未清除"] },
        409,
      );
    }
    if (url === "/api/v1/jobs/ZX-1149-V1.01/agent/proposals/proposal-1/accept" && method === "POST") {
      currentJob = jobDetail("done");
      return jsonResponse({
        proposal: {
          id: "proposal-1",
          action: "revise_instructions",
          op_code: "OP10",
          payload: { instructions_text: "更新后的内容" },
          summary: "更新工序",
          state: "accepted",
          at: "2026-01-01T00:00:00.000Z",
        },
      });
    }
    if (url === "/api/v1/jobs/ZX-1149-V1.01/agent/proposals/proposal-rejected/reject" && method === "POST") {
      return jsonResponse({
        proposal: {
          id: "proposal-rejected",
          action: "revise_instructions",
          op_code: "OP10",
          payload: { instructions_text: "更新后的内容" },
          summary: "更新工序",
          state: "rejected",
          at: "2026-01-01T00:00:00.000Z",
        },
      });
    }
    if (url === "/api/v1/jobs/ZX-1149-V1.01/agent/proposals/proposal-stale/accept" && method === "POST") {
      return jsonResponse({ code: "PROPOSAL_STALE", error: "PROPOSAL_STALE" }, 409);
    }
    if (url === "/api/v1/jobs/ZX-1149-V1.01/agent/proposals/proposal-not-pending/accept" && method === "POST") {
      return jsonResponse({ code: "PROPOSAL_NOT_PENDING", error: "PROPOSAL_NOT_PENDING" }, 409);
    }
    if (url === "/api/v1/jobs/ZX-1149-V1.01" && method === "GET") {
      return jsonResponse(currentJob);
    }
    if (url === "/api/v1/jobs" && method === "GET") return jsonResponse({ jobs: [] });
    return jsonResponse({ error: "unexpected request" }, 404);
  });

  const api = createApiClient(endpoint, fetchMock as unknown as typeof fetch);
  useWorkbenchStore.setState({
    endpoint,
    api,
    jobId: null,
    job: null,
    jobs: [],
    loading: false,
    error: null,
    lastRelease: null,
    generationDrafts: {},
    generationStreaming: false,
    chatStream: null,
  });

  return { requests, fetchMock, setCurrentJob: (job: JobDetail) => { currentJob = job; } };
}

describe("agent pipeline store", () => {
  beforeEach(() => {
    localStorage.clear();
    sessionStorage.clear();
    useAgentPipelineStore.getState().reset();
    useAgentPipelineStore.setState({ signer: { pe: "", qe: "" } });
    useWorkbenchStore.setState({
      endpoint: null,
      api: null,
      jobId: null,
      job: null,
      jobs: [],
      loading: false,
      error: null,
      lastRelease: null,
      generationDrafts: {},
      generationStreaming: false,
      chatStream: null,
    });
  });

  afterEach(() => {
    useAgentPipelineStore.getState().reset();
    useWorkbenchStore.setState({ confirmIngest: originalConfirmIngest });
    vi.useRealTimers();
    vi.restoreAllMocks();
  });

  it("polls ingest to completion and automatically suggests materials", async () => {
    vi.useFakeTimers();
    const { requests } = createHarness();
    const upload = {
      product_code: "ZX-1149",
      bom_version: "V1.01",
      stp: new File(["synthetic"], "model.step"),
      routing: new File(["synthetic"], "routing.csv"),
      bom: new File(["synthetic"], "bom.xls"),
    };

    await useAgentPipelineStore.getState().start(upload);
    expect(useAgentPipelineStore.getState().ingestId).toBe("ingest-1");
    expect(useAgentPipelineStore.getState().suggestions).toBeNull();

    await vi.advanceTimersByTimeAsync(2000);
    await vi.waitFor(() => expect(useAgentPipelineStore.getState().suggestions).not.toBeNull());

    expect(requests.filter((request) => request.url === "/api/v1/ingest/ingest-1")).toHaveLength(2);
    expect(requests.some((request) => request.url === "/api/v1/ingest/ingest-1/assign-materials")).toBe(true);
    expect(useAgentPipelineStore.getState().suggestions).toEqual([
      {
        code: "SCREW",
        name: "固定螺钉",
        qty: 2,
        op_code: "OP10",
        reason: "用于固定支架",
        decision: "pending",
      },
    ]);
  });

  it("cancels an in-progress ingest when the pipeline resets", async () => {
    const { requests } = createHarness();
    await useAgentPipelineStore.getState().start({
      product_code: "ZX-1149",
      bom_version: "V1.01",
      stp: new File(["synthetic"], "model.step"),
      routing: new File(["synthetic"], "routing.csv"),
      bom: new File(["synthetic"], "bom.xls"),
    });

    useAgentPipelineStore.getState().reset();
    await vi.waitFor(() => {
      expect(
        requests.some((request) => request.url === "/api/v1/ingest/ingest-1" && request.init?.method === "DELETE"),
      ).toBe(true);
    });
  });

  it("merges accepted suggestions into confirm and starts generation streaming", async () => {
    const { requests } = createHarness();
    useAgentPipelineStore.setState({
      ingestId: "ingest-1",
      ingest: ingestDetail(),
      suggestions: [
        {
          code: "SCREW",
          name: "固定螺钉",
          qty: 2,
          op_code: "OP10",
          reason: "用于固定支架",
          decision: "pending",
        },
      ],
    });
    useAgentPipelineStore.getState().decideAll("accepted");

    await useAgentPipelineStore.getState().confirm("ZX-1149-V1.01");

    const confirmRequest = requests.find((request) => request.url.endsWith("/ingest/ingest-1/confirm"));
    const confirmBody = JSON.parse(String(confirmRequest?.init?.body)) as { routing_steps: RoutingStep[] };
    expect(confirmBody.routing_steps[0]?.materials).toContainEqual({
      code: "SCREW",
      name: "固定螺钉",
      qty: 2,
    });
    expect(requests.some((request) => request.url.endsWith("/jobs/ZX-1149-V1.01/generate/stream"))).toBe(true);
    expect(requests.some((request) => request.url.endsWith("/highlight-suggestions"))).toBe(false);
    expect(useWorkbenchStore.getState().job?.operations[0]?.generation?.state).toBe("done");
    expect(useWorkbenchStore.getState().generationStreaming).toBe(false);
  });

  it("records per-operation progress from the highlight suggestion stream", async () => {
    const { requests } = createHarness();
    const jobId = "ZX-1149-V1.01";
    useWorkbenchStore.setState({ jobId, job: jobDetail("done") });

    await useAgentPipelineStore.getState().suggestHighlights(jobId, ["OP10"]);

    expect(useAgentPipelineStore.getState().highlightSuggestionsProgress[jobId]).toEqual({
      op_code: "OP10",
      index: 1,
      total: 1,
      state: "done",
    });
    expect(useAgentPipelineStore.getState().highlightSuggestionsLoading[jobId]).toBe(false);
    expect(requests.some((request) => request.url.endsWith("/highlight-suggestions"))).toBe(true);
  });

  it("reassigns a suggestion and accepts it", () => {
    useAgentPipelineStore.setState({
      suggestions: [{ code: "SCREW", name: "固定螺钉", qty: 2, op_code: "OP10", reason: "匹配", decision: "rejected" }],
    });
    useAgentPipelineStore.getState().reassign("SCREW", "OP20");
    expect(useAgentPipelineStore.getState().suggestions?.[0]).toMatchObject({
      op_code: "OP20",
      decision: "accepted",
    });
  });

  it("clears a job that finishes confirmation after the pipeline has been reset", async () => {
    createHarness();
    useAgentPipelineStore.setState({
      ingestId: "ingest-1",
      ingest: ingestDetail(),
      suggestions: [{ code: "SCREW", name: "固定螺钉", qty: 2, op_code: "OP10", reason: "匹配", decision: "accepted" }],
    });
    let finishConfirmation: (() => void) | undefined;
    useWorkbenchStore.setState({
      confirmIngest: async (_ingestId, jobId) => {
        await new Promise<void>((resolve) => { finishConfirmation = resolve; });
        useWorkbenchStore.setState({ jobId, job: jobDetail() });
        return jobId;
      },
    });

    const confirmation = useAgentPipelineStore.getState().confirm("ZX-1149-V1.01");
    useAgentPipelineStore.getState().reset();
    finishConfirmation?.();
    await confirmation;

    expect(useWorkbenchStore.getState().jobId).toBeNull();
    expect(useWorkbenchStore.getState().job).toBeNull();
  });

  it("persists signer identity and uses it for approve", async () => {
    const { requests } = createHarness();
    useWorkbenchStore.setState({ jobId: "ZX-1149-V1.01", job: jobDetail() });
    useAgentPipelineStore.getState().setSigner(" 张工 ", " 李工 ");

    await useAgentPipelineStore.getState().approve("OP10", "检查依据");

    expect(useAgentPipelineStore.getState().signer).toEqual({ pe: " 张工 ", qe: " 李工 " });
    const signoffRequest = requests.find((request) => request.url.endsWith("/operations/OP10/signoff"));
    expect(JSON.parse(String(signoffRequest?.init?.body))).toEqual({
      process_engineer: "张工",
      quality_engineer: "李工",
      clear_flags: true,
      clear_flags_reason: "检查依据",
    });
    expect(localStorage.getItem("sop-studio.signer")).toBe(JSON.stringify({ pe: "张工", qe: "李工" }));
  });

  it("rejects approve when signer identity is incomplete", async () => {
    createHarness();
    useWorkbenchStore.setState({ jobId: "ZX-1149-V1.01", job: jobDetail() });

    await expect(useAgentPipelineStore.getState().approve("OP10")).rejects.toThrow("PE 和 QE");
  });

  it("adopts the latest assistant proposal for the selected operation", async () => {
    const { requests } = createHarness();
    useWorkbenchStore.setState({ jobId: "ZX-1149-V1.01", job: jobDetail() });

    await useAgentPipelineStore.getState().adopt("OP10");

    const patchRequest = requests.find(
      (request) => request.url.endsWith("/operations/OP10") && request.init?.method === "PATCH",
    );
    expect(JSON.parse(String(patchRequest?.init?.body))).toEqual({ instructions_text: "第二稿正文" });
  });

  it("reloads the job and clears a stale release outcome after accepting an agent proposal", async () => {
    const { requests } = createHarness();
    const jobId = "ZX-1149-V1.01";
    useWorkbenchStore.setState({
      jobId,
      job: jobDetail("done"),
      lastRelease: { status: "blocked", blockers: ["old blocker"] },
    });
    useAgentPipelineStore.setState({
      agentTurnsByJob: {
        [jobId]: [{
          id: "run-1",
          role: "assistant",
          status: "done",
          parts: [{
            kind: "approval",
            id: "proposal-1",
            action: "revise_instructions",
            op_code: "OP10",
            summary: "更新工序",
            payload: { instructions_text: "更新后的内容" },
            state: "pending",
          }],
        }],
      },
    });

    await useAgentPipelineStore.getState().acceptAgentProposal(jobId, "proposal-1");

    expect(useWorkbenchStore.getState().lastRelease).toBeNull();
    expect(useWorkbenchStore.getState().job).toMatchObject({ job_id: jobId });
    expect(requests.some((request) => request.url === `/api/v1/jobs/${jobId}` && (!request.init?.method || request.init.method === "GET"))).toBe(true);
    expect(useAgentPipelineStore.getState().agentTurnsByJob[jobId]?.[0]?.parts[0]).toMatchObject({
      kind: "approval",
      state: "accepted",
    });
  });

  it("keeps rejected proposal cards and records the rejected state", async () => {
    createHarness();
    const jobId = "ZX-1149-V1.01";
    useAgentPipelineStore.setState({
      agentTurnsByJob: {
        [jobId]: [{
          id: "run-1",
          role: "assistant",
          status: "done",
          parts: [{
            kind: "approval",
            id: "proposal-rejected",
            action: "revise_instructions",
            op_code: "OP10",
            summary: "更新工序",
            payload: { instructions_text: "更新后的内容" },
            state: "pending",
          }],
        }],
      },
    });

    await useAgentPipelineStore.getState().rejectAgentProposal(jobId, "proposal-rejected");

    expect(useAgentPipelineStore.getState().agentTurnsByJob[jobId]?.[0]?.parts[0]).toMatchObject({
      kind: "approval",
      state: "rejected",
    });
  });

  it("marks an out-of-date proposal stale when acceptance is rejected", async () => {
    createHarness();
    const jobId = "ZX-1149-V1.01";
    useAgentPipelineStore.setState({
      agentTurnsByJob: {
        [jobId]: [{
          id: "run-1",
          role: "assistant",
          status: "done",
          parts: [{
            kind: "approval",
            id: "proposal-stale",
            action: "revise_instructions",
            op_code: "OP10",
            summary: "更新工序",
            payload: { instructions_text: "过期内容" },
            state: "pending",
          }],
        }],
      },
    });

    await useAgentPipelineStore.getState().acceptAgentProposal(jobId, "proposal-stale");

    expect(useAgentPipelineStore.getState().agentTurnsByJob[jobId]?.[0]?.parts[0]).toMatchObject({
      kind: "approval",
      state: "stale",
      error: "作业内容已更新，此提案已过期，请重新向 Agent 提出修改。",
    });
  });

  it("refreshes the job and applies the actual status after a proposal is no longer pending", async () => {
    const { requests, setCurrentJob } = createHarness();
    const jobId = "ZX-1149-V1.01";
    const proposal = {
      id: "proposal-not-pending",
      action: "revise_instructions",
      op_code: "OP10",
      payload: { instructions_text: "Already decided" },
      summary: "Revise operation",
      state: "rejected",
      at: "2026-01-01T00:00:00.000Z",
    };
    const job = { ...jobDetail(), agent_proposals: [proposal] } as unknown as JobDetail;
    setCurrentJob(job);
    useWorkbenchStore.setState({ jobId, job });
    useAgentPipelineStore.setState({
      agentTurnsByJob: {
        [jobId]: [{
          id: "run-not-pending",
          role: "assistant",
          status: "done",
          parts: [{
            kind: "approval",
            id: proposal.id,
            action: "revise_instructions",
            op_code: "OP10",
            summary: proposal.summary,
            payload: proposal.payload,
            state: "pending",
          }],
        }],
      },
    });

    await useAgentPipelineStore.getState().acceptAgentProposal(jobId, proposal.id);

    expect(requests.some((request) => request.url === `/api/v1/jobs/${jobId}`)).toBe(true);
    expect(useAgentPipelineStore.getState().agentTurnsByJob[jobId]?.[0]?.parts[0]).toMatchObject({
      kind: "approval",
      state: "rejected",
    });
    expect(useAgentPipelineStore.getState().agentTurnsByJob[jobId]?.[0]?.parts[0]).toMatchObject({ error: undefined });
  });

  it("does not patch instructions when the latest proposal is already current", async () => {
    const { requests } = createHarness();
    const job = jobDetail();
    job.operations[0]!.candidate.instructions_text = "第二稿正文";
    useWorkbenchStore.setState({ jobId: job.job_id, job });

    await useAgentPipelineStore.getState().adopt("OP10");

    expect(requests.some((request) => request.init?.method === "PATCH")).toBe(false);
  });

  it("returns a blocked release outcome from the server's 409 response", async () => {
    createHarness();
    useWorkbenchStore.setState({ jobId: "ZX-1149-V1.01", job: jobDetail() });

    await expect(useAgentPipelineStore.getState().release()).resolves.toEqual({
      status: "blocked",
      blockers: ["OP10 质量标记未清除"],
    });
    expect(useWorkbenchStore.getState().lastRelease).toEqual({
      status: "blocked",
      blockers: ["OP10 质量标记未清除"],
    });
  });
});
