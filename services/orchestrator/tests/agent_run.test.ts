import { afterEach, describe, expect, it } from "vitest";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import {
  createAgentSession,
  DefaultResourceLoader,
  getAgentDir,
  SessionManager,
  type AgentSessionEvent,
} from "@earendil-works/pi-coding-agent";
import {
  AGENT_TOOL_NAMES,
  boundToolData,
  createAgentTools,
  createPiEventMapState,
  enforceAgentToolAllowlist,
  getOperation,
  inspectBodies,
  jobOverview,
  listOperations,
  loadEvalBodies,
  mapPiEvent,
  resolveJobEvalPath,
  searchBom,
  toolOutput,
} from "../src/agent_run";
import type { StoredJobState, StoredOperationState } from "../src/server";
import type { AgentProposal } from "../src/agent_run";

const scratchDirs: string[] = [];

afterEach(() => {
  for (const dir of scratchDirs.splice(0)) fs.rmSync(dir, { recursive: true, force: true });
});

function fixtureJob(): StoredJobState {
  const operation = {
    slice: {
      op_code: "A06",
      sheet_name: "装配",
      is_critical_star: true,
      channel: "cad_3d",
      jig_codes: [],
      active_parts: [{
        part_code: "SCREW-1",
        bom_name: "螺杆",
        step_product_name: null,
        material_tier: "exact",
        bom_qty: 4,
        station_qty: 2,
        unit: "件",
        occurrences: ["螺杆实体"],
        synthesized_anchors_mm: [],
      }],
      historical_occurrences: [],
      authorized_constraints: [],
      allowed_warnings: [],
      ambiguity_flag: false,
      quality_flags: [],
      slice_sha256: "slice",
    },
    candidate: {
      instructions_text: "1、将螺杆装入。",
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
        G3: { passed: false, reasons: ["未检查"] },
        G4: { passed: true, reasons: [] },
      },
    },
    author: "agent",
    generation: { state: "done" },
    chat: [],
    op_name: "装配螺杆",
    routing: { std: "STD-1", tools: [{ name: "扭力扳手", qty: 2 }], mutual_checks: [], self_checks: [], notes: [], params: [] },
    routing_steps: ["按位置装入"],
  } as unknown as StoredOperationState;
  return {
    job_id: "JOB-1",
    product_code: "P-1",
    bom_version: "V1",
    operations: new Map([["A06", operation]]),
    view_pngs: {},
    audit: [],
    updated_at: "2026-01-01T00:00:00.000Z",
  };
}

function installEarlierPart(
  job: StoredJobState,
  opCode: string,
  partCode: string,
  bomName: string,
  occurrence: string,
): void {
  const operation = job.operations.get(opCode)!;
  const prior = {
    ...operation,
    slice: {
      ...operation.slice,
      op_code: `${opCode}-PRIOR`,
      active_parts: [{ part_code: partCode, bom_name: bomName, occurrences: [occurrence], synthesized_anchors_mm: [] }],
      historical_occurrences: [],
    },
  } as unknown as StoredOperationState;
  const entries: Array<[string, StoredOperationState]> = [[`${opCode}-PRIOR`, prior]];
  for (const [code, existing] of job.operations) {
    if (code !== opCode) entries.push([code, existing]);
  }
  entries.push([opCode, operation]);
  job.operations = new Map(entries);
}

describe("Agent read-only job tools", () => {
  it("keeps bounded tool results structured and marks truncation", () => {
    const bounded = boundToolData({
      rows: Array.from({ length: 80 }, (_, index) => ({ op_code: `OP${index}`, name: "工序".repeat(400) })),
      bodies: Array.from({ length: 25 }, (_, index) => ({ name: `BODY${index}`, size: [1, 2, 3] })),
    }) as { rows: Array<{ name: string }>; bodies: unknown[]; truncated?: boolean };
    expect(bounded.rows.length).toBeLessThanOrEqual(60);
    expect(bounded.rows[0]?.name.length).toBeLessThanOrEqual(600);
    expect(bounded.bodies.length).toBeLessThanOrEqual(20);
    expect(bounded.truncated).toBe(true);
    expect(JSON.stringify(bounded).length).toBeLessThanOrEqual(4000);
  });

  it("summarizes the job and bounds filtered operation lists", () => {
    const job = fixtureJob();
    expect(jobOverview(job)).toMatchObject({
      job_id: "JOB-1",
      bom_version: "V1",
      operation_count: 1,
      critical_count: 1,
      generated_count: 1,
      signed_count: 0,
    });
    expect(listOperations(job, "critical")).toMatchObject([{ op_code: "A06", critical: true, gates_passed: 3, signed: false }]);
    expect(listOperations(job, "unsigned")).toHaveLength(1);
    expect(getOperation(job, "A06")).toMatchObject({
      instructions_text: "1、将螺杆装入。",
      routing: { tools: "扭力扳手 × 2" },
      active_parts: [{ part_code: "SCREW-1", qty: 2, occurrence_count: 1 }],
      gates: { G3: { passed: false, reasons: ["未检查"] } },
    });
    expect(JSON.stringify(getOperation(job, "A06"))).not.toContain("[object Object]");
    expect(getOperation(job, "missing")).toBeNull();
  });

  it("searches distinct BOM parts and returns exact SolidCraft extents", () => {
    const job = fixtureJob();
    expect(searchBom(job, "螺杆")).toEqual([{
      part_code: "SCREW-1",
      name: "螺杆",
      ops: [{ op_code: "A06", qty: 2, unit: "件" }],
    }]);
    expect(inspectBodies(job, null, {})).toMatchObject({
      ok: false,
      summary: "该作业没有 SolidCraft 解析结果",
      solidcraft_count: 0,
    });
    expect(inspectBodies(job, [{
      name: "螺杆实体",
      bbox: { min: [1, 2, 3], max: [4, 6, 8] },
    }], { part_code: "SCREW-1" })).toMatchObject({
      solidcraft_count: 1,
      count: 1,
      bodies: [{ name: "螺杆实体", size_mm: [3, 4, 5] }],
      union: { min: [1, 2, 3], max: [4, 6, 8], size: [3, 4, 5] },
    });
  });

  it("loads eval bodies for a restored job and reports historical installed bodies", async () => {
    const dataRoot = fs.mkdtempSync(path.join(os.tmpdir(), "agent-eval-restore-"));
    scratchDirs.push(dataRoot);
    const ingestId = "b19f286c-86dd-4fe0-a928-f7386f38c699";
    const evalDir = path.join(dataRoot, "ingest", ingestId);
    fs.mkdirSync(evalDir, { recursive: true });
    fs.writeFileSync(path.join(evalDir, "eval.json"), JSON.stringify({
      bodies: [
        { name: "螺杆实体", bbox: { min: [0, 0, 0], max: [10, 10, 10] } },
        { name: "Housing_Base", bbox: { min: [0, 0, 0], max: [20, 20, 20] } },
      ],
    }));

    const job = fixtureJob();
    const original = job.operations.get("A06")!;
    const a06 = {
      ...original,
      slice: { ...original.slice, active_parts: [], historical_occurrences: ["Housing_Base"] },
    } as StoredOperationState;
    const a10 = {
      ...original,
      slice: {
        ...original.slice,
        op_code: "A10-1",
        active_parts: [{ ...original.slice.active_parts[0]!, occurrences: ["螺杆实体"] }],
        historical_occurrences: [],
      },
    } as StoredOperationState;
    job.operations = new Map([["A06", a06], ["A10-1", a10]]);
    job.view_plan = {
      stp_path: path.win32.join("C:\\Users\\Customer\\work", "ingest", ingestId, "stp.stp"),
      body_names: ["螺杆实体", "Housing_Base"],
      size: [100, 100],
      out_dir: "views",
      views: {},
    };

    const evalPath = resolveJobEvalPath(job, dataRoot);
    expect(evalPath).toBe(path.join(evalDir, "eval.json"));
    const bodies = await loadEvalBodies(evalPath);
    const a10Bodies = inspectBodies(job, bodies, { op_code: "A10-1" });
    expect(a10Bodies).toMatchObject({
      ok: true,
      solidcraft_count: 2,
      count: 1,
      bodies: [{ name: "螺杆实体", size_mm: [10, 10, 10] }],
    });
    expect(a10Bodies).not.toHaveProperty("installed_count");
    expect(inspectBodies(job, bodies, { op_code: "A06" })).toMatchObject({
      ok: true,
      summary: "SolidCraft 解析共 2 个实体；本工序无物料，0 个实体；已有安装实体 1 个",
      solidcraft_count: 2,
      count: 0,
      installed_count: 1,
      installed_bodies: [{ name: "Housing_Base" }],
    });
  });

  it("stores revision and regeneration proposals without mutating operation content", async () => {
    const job = fixtureJob();
    const originalInstructions = job.operations.get("A06")!.candidate.instructions_text;
    let persistCalls = 0;
    const tools = createAgentTools(job, {
      loadBodies: async () => null,
      persist: () => { persistCalls += 1; },
    });
    const revision = tools.find((tool) => tool.name === "propose_revision") as unknown as {
      execute: (id: string, params: { op_code: string; instructions_text: string; reason: string }) => Promise<{
        details: { approval: { id: string; action: string; state: string } };
      }>;
    };
    const revisionResult = await revision.execute("revision-call", {
      op_code: "A06",
      instructions_text: "1、补充螺杆锁紧力矩。",
      reason: "明确锁紧要求",
    });
    expect(revisionResult.details.approval).toMatchObject({ action: "revise_instructions", state: "pending" });
    expect(job.operations.get("A06")!.candidate.instructions_text).toBe(originalInstructions);

    const regenerate = tools.find((tool) => tool.name === "propose_regenerate") as unknown as {
      execute: (id: string, params: { op_code: string; reason: string }) => Promise<{
        details: { approval: { id: string; action: string; state: string } };
      }>;
    };
    const regenerateResult = await regenerate.execute("regenerate-call", {
      op_code: "A06",
      reason: "工艺内容需要重新生成",
    });
    expect(regenerateResult.details.approval).toMatchObject({ action: "regenerate", state: "pending" });
    expect(job.operations.get("A06")!.generation).toEqual({ state: "done" });
    expect(Object.keys(job.agent_proposals ?? {})).toHaveLength(2);
    expect(persistCalls).toBe(2);
  });

  it("creates highlight proposals only from installed eval-body candidates", async () => {
    const job = fixtureJob();
    const operation = job.operations.get("A06")!;
    const screwPart = operation.slice.active_parts[0]!;
    operation.slice.active_parts = [];
    operation.slice.historical_occurrences = ["螺杆实体", "柱实体"];
    job.product_graph = {
      parts: [
        { part_code: "SCREW-1", bom_name: "螺杆", occurrences: ["螺杆实体"] },
        { part_code: "POST-1", bom_name: "谐振柱", occurrences: ["柱实体"] },
      ],
    };
    installEarlierPart(job, "A06", "SCREW-1", "螺杆", "螺杆实体");
    job.operations.get("A06-PRIOR")!.slice.active_parts.push({
      ...screwPart,
      part_code: "POST-1",
      bom_name: "谐振柱",
      occurrences: ["柱实体"],
    });
    let persistCalls = 0;
    const tool = createAgentTools(job, {
      loadBodies: async () => [
        { name: "Product", bbox: { min: [0, 0, 0], max: [100, 100, 100] } },
        { name: "螺杆实体", bbox: { min: [10, 10, 10], max: [11, 11, 11] } },
        { name: "柱实体", bbox: { min: [20, 20, 20], max: [21, 21, 21] } },
      ],
      persist: () => { persistCalls += 1; },
    }).find((candidate) => candidate.name === "propose_highlight") as unknown as {
      execute: (id: string, params: { op_code: string; part_codes: string[]; reason: string }) => Promise<{
        details: { approval: AgentProposal };
      }>;
    };

    const invalid = await tool.execute("invalid", {
      op_code: "A06",
      part_codes: ["UNKNOWN"],
      reason: "调试可视化",
    });
    expect(invalid).toMatchObject({ details: { data: { ok: false } } });

    const result = await tool.execute("valid", {
      op_code: "A06",
      part_codes: ["POST-1"],
      reason: "调试时需要确认螺杆位置",
    });
    expect(result.details.approval).toMatchObject({
      action: "highlight_parts",
      op_code: "A06",
      payload: {
        reason: "调试时需要确认螺杆位置",
        parts: [{ part_code: "POST-1", bom_name: "谐振柱", occurrences: ["柱实体"] }],
      },
      state: "pending",
    });
    expect(operation.slice.active_parts).toEqual([]);
    expect(persistCalls).toBe(1);
  });

  it("lists bounded highlight candidates through the read-only Agent tool", async () => {
    const job = fixtureJob();
    const operation = job.operations.get("A06")!;
    operation.slice.active_parts = [];
    operation.slice.historical_occurrences = ["螺杆实体"];
    job.product_graph = {
      parts: [{ part_code: "SCREW-1", bom_name: "螺杆", occurrences: ["螺杆实体"] }],
    };
    installEarlierPart(job, "A06", "SCREW-1", "螺杆", "螺杆实体");
    const tool = createAgentTools(job, {
      loadBodies: async () => [
        { name: "Product", bbox: { min: [0, 0, 0], max: [100, 100, 100] } },
        { name: "螺杆实体", bbox: { min: [10, 10, 10], max: [11, 11, 11] } },
      ],
      persist: () => { throw new Error("read-only tool must not persist"); },
    }).find((candidate) => candidate.name === "list_highlight_candidates") as unknown as {
      execute: (id: string, params: { op_code: string }) => Promise<{
        details: { data: { candidates: unknown[] } };
      }>;
    };

    const result = await tool.execute("list", { op_code: "A06" });

    expect(result.details.data.candidates).toEqual([
      { part_code: "SCREW-1", bom_name: "螺杆", kind: "body", count: 1, envelope: false, named_in_operation: false },
    ]);
  });

  it("exposes exactly the custom allowlist to the active Pi session", async () => {
    const cwd = fs.mkdtempSync(path.join(os.tmpdir(), "agent-run-test-"));
    scratchDirs.push(cwd);
    const loader = new DefaultResourceLoader({
      cwd,
      agentDir: getAgentDir(),
      noExtensions: true,
      noSkills: true,
      noPromptTemplates: true,
      noThemes: true,
      noContextFiles: true,
      systemPrompt: "test",
    });
    await loader.reload();
    const { session } = await createAgentSession({
      cwd,
      noTools: "all",
      tools: [...AGENT_TOOL_NAMES],
      customTools: createAgentTools(fixtureJob(), { loadBodies: async () => null, persist: () => {} }),
      resourceLoader: loader,
      sessionManager: SessionManager.inMemory(cwd),
    });
    enforceAgentToolAllowlist(session);
    expect(AGENT_TOOL_NAMES).toHaveLength(9);
    expect(session.getActiveToolNames().sort()).toEqual([...AGENT_TOOL_NAMES].sort());
  });
});

describe("mapPiEvent", () => {
  it("maps thinking and text deltas into Agent events", () => {
    let now = 1000;
    const state = createPiEventMapState(() => now);
    const event = (assistantMessageEvent: unknown) => ({
      type: "message_update",
      assistantMessageEvent,
    }) as AgentSessionEvent;
    expect(mapPiEvent(event({ type: "thinking_start", contentIndex: 0 }), state)).toEqual([]);
    now = 1800;
    expect(mapPiEvent(event({ type: "thinking_delta", contentIndex: 0, delta: "先核对工序" }), state)).toEqual([
      { event: "reasoning_delta", data: { text: "先核对工序" } },
    ]);
    expect(mapPiEvent(event({ type: "thinking_end", contentIndex: 0 }), state)).toEqual([
      { event: "reasoning_end", data: { ms: 800 } },
    ]);
    expect(mapPiEvent(event({ type: "text_delta", contentIndex: 0, delta: "工序 A06" }), state)).toEqual([
      { event: "text_delta", data: { text: "工序 A06" } },
    ]);
  });

  it("maps tool lifecycle and approval events with bounded output", () => {
    let now = 250;
    const state = createPiEventMapState(() => now);
    expect(mapPiEvent({
      type: "tool_execution_start",
      toolCallId: "t1",
      toolName: "get_operation",
      args: { op_code: "A06" },
    } as AgentSessionEvent, state)).toMatchObject([{
      event: "tool_start",
      data: { id: "t1", name: "get_operation", label: "查看工序详情", args: { op_code: "A06" } },
    }]);
    now = 500;
    const mapped = mapPiEvent({
      type: "tool_execution_end",
      toolCallId: "t1",
      toolName: "propose_revision",
      isError: false,
      durationMs: 250,
      result: {
        content: [{ type: "text", text: "已提出修订" }],
        details: {
          summary: "A06：补充扭矩说明",
          data: { preview: "x".repeat(10000) },
          approval: {
            id: "p1",
            action: "revise_instructions",
            op_code: "A06",
            payload: { instructions_text: "新文本" },
            summary: "A06：补充扭矩说明",
            state: "pending",
            at: "2026-01-01T00:00:00.000Z",
          },
        },
      },
    } as AgentSessionEvent, state);
    expect(mapped.map((event) => event.event)).toEqual(["tool_end", "approval"]);
    const data = mapped[0]!.data as { data: unknown };
    expect(data.data).toMatchObject({ truncated: true, preview: expect.any(String) });
    expect(JSON.stringify(data.data).length).toBeLessThanOrEqual(4000);
  });
});

describe("Agent tool result filtering and bounds", () => {
  it("filters installed historical bodies by the requested part code", () => {
    const job = fixtureJob();
    const operation = job.operations.get("A06")!;
    const activePart = operation.slice.active_parts[0]!;
    operation.slice.active_parts = [];
    operation.slice.historical_occurrences = ["螺杆实体", "盖板实体"];
    job.operations.set("T01", {
      ...operation,
      slice: {
        ...operation.slice,
        op_code: "T01",
        active_parts: [{ ...activePart, part_code: "SCREW-1", occurrences: ["螺杆实体"] }],
      },
    });
    job.operations.set("T02", {
      ...operation,
      slice: {
        ...operation.slice,
        op_code: "T02",
        active_parts: [{ ...activePart, part_code: "COVER-1", occurrences: ["盖板实体"] }],
      },
    });
    const bodies = [
      { name: "螺杆实体", bbox: { min: [0, 0, 0], max: [1, 1, 1] } },
      { name: "盖板实体", bbox: { min: [0, 0, 0], max: [10, 10, 1] } },
    ] as unknown as NonNullable<Parameters<typeof inspectBodies>[1]>;

    expect(inspectBodies(job, bodies, { op_code: "A06", part_code: "SCREW-1" })).toMatchObject({
      count: 0,
      installed_count: 1,
      installed_bodies: [{ name: "螺杆实体" }],
    });
  });

  it("serializes complete bounded tool data under the model content limit", () => {
    const output = toolOutput("工序列表", Array.from({ length: 60 }, (_, index) => ({
      op_code: `A${index}`,
      name: "工序名称".repeat(200),
    })));
    const text = output.content[0]!.text;
    const serialized = text.slice(text.indexOf("\n") + 1);
    const parsed = JSON.parse(serialized);

    expect(text.length).toBeLessThanOrEqual(4000);
    expect(parsed).toEqual(output.details.data);
    expect(parsed).toMatchObject({ truncated: true });
  });
});
