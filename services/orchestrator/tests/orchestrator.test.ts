import { describe, expect, it, vi } from "vitest";
import { createHash } from "node:crypto";
import os from "node:os";
import path from "node:path";
import fs from "node:fs";
import {
  BANNED_VAGUE_WORDS,
  SOPStepPostGuardrail,
  countSegmentCrossings,
  type CandidateStepOutput,
  type OperationSliceDto,
} from "../src/guardrails";
import {
  ContextBudgetExceededError,
  ForbiddenToolError,
  MasterScheduler,
  buildSolidCraftMcpArgs,
  createIsolatedPiWorkerConfig,
  estimatePromptTokenCount,
} from "../src/pi_worker";
import { runPoseAndJigLoop } from "../src/pose_loop";
import {
  mergeRoutingSteps,
  mergeRoutingStepsBySheet,
  parseChunkRows,
  parseRoutingText,
  splitRoutingText,
} from "../src/routing_parser";
import { buildGenerationCacheKey, buildOrchestratorServer, processSpecSources, type OperationRouting, type ServerBuildOptions } from "../src/server";
import { buildAuthorPrompt, buildChatPrompt, type StepAgent } from "../src/step_agent";
import { JobStore } from "../src/job_store";
import { createAgentTools, type AgentProposal } from "../src/agent_run";
import type { ProcessViewDirectionMeasurement } from "../src/op_view";

const SAMPLE_SLICE: OperationSliceDto = {
  op_code: "A06★",
  sheet_name: "A06★ 焊接抽头并锁紧M2.5螺钉",
  is_critical_star: true,
  channel: "cad_3d",
  jig_codes: ["JIG-1149-A06"],
  active_parts: [
    {
      part_code: "GG110301001234",
      bom_name: "盘头螺钉M2.5x6",
      step_product_name: "PAN_HEAD_M2_5X6",
      material_tier: "gb_fastener",
      bom_qty: 4,
      unit: "PCS",
      occurrences: ["Screw_1", "Screw_2", "Screw_3", "Screw_4"],
      synthesized_anchors_mm: [],
    },
  ],
  historical_occurrences: ["Housing_Base"],
  authorized_constraints: [
    {
      source_id: "GG110301001234",
      target_id: "Housing_Base",
      kind: "thread_mate",
      axis_mm: [0, 0, 1],
      torque_spec: "7±0.5 kgf.cm",
      driver_bit: "T8",
    },
  ],
  allowed_warnings: ["佩戴防静电手环"],
  ambiguity_flag: false,
  quality_flags: [],
  slice_sha256: "f0e1d2c3b4a5968778695a4b3c2d1e0ff0e1d2c3b4a5968778695a4b3c2d1e0f",
};

describe("generation cache key", () => {
  it("keeps the legacy input shape when no retry snapshot exists", () => {
    const input = {
      sliceSha256: "slice-hash",
      opName: "A06",
      routing: { std: "STD-1", tools: [], mutual_checks: [], self_checks: [], notes: [], params: [] } as OperationRouting,
      instructionsText: "装配螺杆。",
      processSources: ["7±0.5 kgf.cm"],
    };
    const legacyKey = createHash("sha256")
      .update(JSON.stringify([
        input.sliceSha256,
        input.opName,
        input.routing,
        input.instructionsText,
        input.processSources,
      ]))
      .digest("hex");

    expect(buildGenerationCacheKey(input)).toBe(legacyKey);
    expect(buildGenerationCacheKey({ ...input, snapshot: "retry-snapshot" })).not.toBe(legacyKey);
  });
});

describe("M3: Pi 1.0 Zero-Context Worker, Pose Loop & 4-Gate PostGuardrail", () => {
  it("verifies @earendil-works/pi-coding-agent >= 1.0.0, disables bash, and enforces < 6000 token budget", async () => {
    const tmpDir = fs.mkdtempSync(path.join(os.tmpdir(), "sop-pi-test-"));
    const cfg = await createIsolatedPiWorkerConfig(SAMPLE_SLICE, tmpDir);

    expect(cfg.piVersion.startsWith("1.")).toBe(true);
    expect(cfg.sessionOptions.noTools).toBe("builtin");
    expect(cfg.sessionOptions.excludeTools).toContain("bash");
    expect(cfg.sessionOptions.excludeTools).toContain("powershell");
    expect(cfg.initialHistoryCount).toBe(0);
    expect(cfg.estimatedPromptTokens).toBeLessThan(6000);

    // Unauthorized bash/exec tool invocation MUST be deterministically blocked
    expect(() => cfg.assertToolAllowed("bash")).toThrow(ForbiddenToolError);
    expect(() => cfg.assertToolAllowed("powershell")).toThrow(ForbiddenToolError);
    expect(() => cfg.assertToolAllowed("exec")).toThrow(ForbiddenToolError);
    expect(() => cfg.assertToolAllowed("write")).toThrow(ForbiddenToolError);

    // Allowlisted SolidCraft MCP and skill_reference tools succeed
    expect(() => cfg.assertToolAllowed("skill_reference")).not.toThrow();
    expect(() => cfg.assertToolAllowed("mcp__solidcraft__execute")).not.toThrow();
    expect(() => cfg.assertToolAllowed("mcp__solidcraft__view_pick")).not.toThrow();

    const mcpArgs = buildSolidCraftMcpArgs("/etc/plugin-limits.json", tmpDir);
    expect(mcpArgs).toContain("--headless");
    expect(mcpArgs).toContain("--compact");
    expect(mcpArgs).toContain("--param-check");
    expect(mcpArgs).toContain("strict");
  });

  it("compacts occurrence lists in the initial prompt without mutating the full slice", async () => {
    const tmpDir = fs.mkdtempSync(path.join(os.tmpdir(), "sop-pi-compact-test-"));
    const slice = {
      ...SAMPLE_SLICE,
      active_parts: Array.from({ length: 5 }, (_, partIndex) => ({
        ...SAMPLE_SLICE.active_parts[0]!,
        part_code: `PART-${partIndex}`,
        occurrences: Array.from(
          { length: 300 },
          (_, occurrenceIndex) => `SGR-${partIndex}-${occurrenceIndex}-${"O".repeat(40)}`,
        ),
      })),
    };

    const cfg = await createIsolatedPiWorkerConfig(slice, tmpDir);
    const payload = JSON.parse(cfg.initialPrompt.split("\n").at(-1)!) as {
      active_parts: Array<{ occurrence_count: number; occurrences: string[] }>;
    };

    expect(cfg.estimatedPromptTokens).toBeLessThan(6000);
    expect(payload.active_parts).toHaveLength(5);
    expect(payload.active_parts[0]?.occurrence_count).toBe(300);
    expect(payload.active_parts[0]?.occurrences).toEqual(slice.active_parts[0]?.occurrences.slice(0, 5));
    expect(slice.active_parts[0]?.occurrences).toHaveLength(300);
  });

  it("checks the station-stated quantity in G1", () => {
    const slice = {
      ...SAMPLE_SLICE,
      active_parts: [
        {
          ...SAMPLE_SLICE.active_parts[0]!,
          bom_qty: 9.5,
          station_qty: 2,
        },
      ],
    };
    const report = new SOPStepPostGuardrail().evaluate(slice, {
      instructions_text: "盘头螺钉M2.5x6 (GG110301001234) × 2 PCS",
      callouts: [],
      active_bboxes_px: [],
      has_section_cut: false,
      vlm_clarity_passed: true,
    });

    expect(report.gates.G1.passed).toBe(true);
  });

  it("rejects vague words ('拧紧即可', '适量') and enforces exact RF torque & soldering specs in G1-G4", () => {
    const guardrail = new SOPStepPostGuardrail();
    expect(BANNED_VAGUE_WORDS).toContain("拧紧即可");

    const badCandidate: CandidateStepOutput = {
      instructions_text:
        "取盘头螺钉M2.5x6 (GG110301001234) × 4 PCS，使用电批拧紧即可，涂适量助焊剂后烙铁焊接。",
      callouts: [
        {
          id: "c1",
          label: "M2.5螺钉×4",
          anchor_px: [300, 300],
          box_rect_px: [40, 280, 160, 320],
          visible: true,
        },
      ],
      active_bboxes_px: [[280, 280, 320, 320]],
      has_section_cut: false,
      vlm_clarity_passed: true,
    };

    const badReport = guardrail.evaluate(SAMPLE_SLICE, badCandidate);
    expect(badReport.allPassed).toBe(false);
    expect(badReport.gates.G1.passed).toBe(true);
    expect(badReport.gates.G2.passed).toBe(false);
    expect(badReport.gates.G2.reasons.join(" ")).toMatch(/拧紧即可/);
    expect(badReport.gates.G2.reasons.join(" ")).toMatch(/适量/);
    expect(badReport.gates.G2.reasons.join(" ")).toMatch(/7±0\.5 kgf\.cm/);

    const goodCandidate: CandidateStepOutput = {
      instructions_text:
        "将工件装入工装 JIG-1149-A06，取盘头螺钉M2.5x6 (GG110301001234) × 4 PCS，使用 T8 批头按 7±0.5 kgf.cm 锁紧；随后用 430±20 ℃ 烙铁焊接抽头 3–5 s 并干冰清洁。",
      callouts: [
        {
          id: "c1",
          label: "M2.5×4 (7±0.5)",
          anchor_px: [300, 260],
          box_rect_px: [20, 240, 150, 280],
          visible: true,
        },
        {
          id: "c2",
          label: "焊点430±20℃",
          anchor_px: [320, 420],
          box_rect_px: [20, 400, 150, 440],
          visible: true,
        },
      ],
      active_bboxes_px: [[280, 240, 360, 450]],
      has_section_cut: false,
      vlm_clarity_passed: true,
    };

    const goodReport = guardrail.evaluate(SAMPLE_SLICE, goodCandidate);
    expect(goodReport.allPassed).toBe(true);
    expect(countSegmentCrossings(goodCandidate.callouts)).toBe(0);
  });

  it("auto-corrects inverted subassembly (locating pin facing up) via 180-degree flip in pose loop", async () => {
    const executedCommands: Array<{ cmd: string; args: Record<string, unknown> }> = [];
    let flipped = false;

    const result = await runPoseAndJigLoop({
      slice: SAMPLE_SLICE,
      cylinderNormals: [[0, 0, -1]],
      regionSpanMm: 120,
      locatingPinVectorMm: [0, 0, 1], // Inverted! Pin pointing +Z (up) instead of -Z (down)
      executeCommand: async (cmd, args) => {
        executedCommands.push({ cmd, args });
        if (cmd === "solid.move") {
          flipped = true;
        }
        return { ok: true };
      },
      evaluateVisibility: async (cam) => {
        // Higher visibility when pitched above horizon
        return cam.pitch > 0.2 ? 0.95 : 0.65;
      },
      vlmInspect: async (_turn) => {
        if (!flipped) {
          return { invertedSubassembly: true, clampOcclusion: false };
        }
        return { invertedSubassembly: false, clampOcclusion: false };
      },
    });

    expect(result.flipped180).toBe(true);
    expect(result.visibleAnchorRatio).toBeGreaterThanOrEqual(0.8);
    expect(result.camera.fov).toBe(0);
    expect(executedCommands.some((c) => c.cmd === "solid.move" && c.args.angle === 180)).toBe(
      true,
    );
  });

  it("caches validated step outputs by slice_sha256 and enforces HTTP 409 Release Gate until ★ sign-off", async () => {
    const tmpDir = fs.mkdtempSync(path.join(os.tmpdir(), "sop-sched-"));
    const dbPath = path.join(tmpDir, "cache.sqlite");
    let workerInvocations = 0;

    const scheduler = new MasterScheduler({
      cacheDbPath: dbPath,
      maxConcurrency: 2,
      scratchRoot: tmpDir,
    });

    const authorFn = async () => {
      workerInvocations += 1;
      return {
        instructions_text:
          "装入 JIG-1149-A06，取盘头螺钉M2.5x6 (GG110301001234) × 4 PCS，用 T8 批头按 7±0.5 kgf.cm 锁紧，430±20 ℃ 焊接 3–5 s。",
        callouts: [
          {
            id: "c1",
            label: "M2.5×4",
            anchor_px: [400, 300] as [number, number],
            box_rect_px: [30, 280, 150, 320] as [number, number, number, number],
            visible: true,
          },
        ],
        active_bboxes_px: [[380, 280, 420, 320] as [number, number, number, number]],
        has_section_cut: false,
        vlm_clarity_passed: true,
      };
    };

    const firstRun = await scheduler.runSlice(SAMPLE_SLICE, authorFn);
    expect(firstRun.fromCache).toBe(false);
    expect(workerInvocations).toBe(1);

    const secondRun = await scheduler.runSlice(SAMPLE_SLICE, authorFn);
    expect(secondRun.fromCache).toBe(true);
    expect(workerInvocations).toBe(1); // 100% cache hit!
    scheduler.close();

    // Verify Fastify HTTP 409 Release Gate before sign-off and HTTP 200 after sign-off
    const app = await buildOrchestratorServer({ authToken: "secret-ephemeral-token-123456" });
    const createRes = await app.inject({
      method: "POST",
      url: "/api/v1/jobs",
      headers: { authorization: "Bearer secret-ephemeral-token-123456" },
      payload: {
        job_id: "job-gate-1",
        product_code: "ZX-1149KM",
        bom_version: "V1.01",
        operations: [SAMPLE_SLICE],
      },
    });
    expect(createRes.statusCode).toBe(200);

    // Export BEFORE signing off A06★ -> MUST return HTTP 409 RELEASE_GATE_LOCKED!
    const blockedExport = await app.inject({
      method: "POST",
      url: "/api/v1/jobs/job-gate-1/export",
      headers: { authorization: "Bearer secret-ephemeral-token-123456" },
    });
    expect(blockedExport.statusCode).toBe(409);
    expect(blockedExport.json().code).toBe("RELEASE_GATE_LOCKED");

    // 默认候选不再虚构焊接参数，A06★ 须写入真实的 430±20 ℃ / 3–5 s 才能过 G2
    const editRes = await app.inject({
      method: "PATCH",
      url: "/api/v1/jobs/job-gate-1/operations/A06%E2%98%85",
      headers: { authorization: "Bearer secret-ephemeral-token-123456" },
      payload: {
        instructions_text:
          "使用工装 JIG-1149-A06 定位，领用盘头螺钉M2.5x6 (GG110301001234) × 4 PCS，用 T8 批头按 7±0.5 kgf.cm 锁紧，430±20 ℃ 烙铁焊接抽头 3–5 s。",
      },
    });
    expect(editRes.statusCode).toBe(200);

    // Sign off A06★ with process & quality engineers
    const signRes = await app.inject({
      method: "POST",
      url: "/api/v1/jobs/job-gate-1/operations/A06%E2%98%85/signoff",
      headers: { authorization: "Bearer secret-ephemeral-token-123456" },
      payload: {
        process_engineer: "张志强",
        quality_engineer: "张建华",
        clear_flags: true,
      },
    });
    expect(signRes.statusCode).toBe(200);

    // Export AFTER sign-off -> HTTP 200!
    const okExport = await app.inject({
      method: "POST",
      url: "/api/v1/jobs/job-gate-1/export",
      headers: { authorization: "Bearer secret-ephemeral-token-123456" },
    });
    expect(okExport.statusCode).toBe(200);
    expect(okExport.json().status).toBe("released");

    const jobsRes = await app.inject({ method: "GET", url: "/api/v1/jobs", headers: { authorization: "Bearer secret-ephemeral-token-123456" } });
    expect(jobsRes.statusCode).toBe(200);
    expect(jobsRes.json().jobs[0]).toMatchObject({ job_id: "job-gate-1", operation_count: 1 });
    const detailRes = await app.inject({ method: "GET", url: "/api/v1/jobs/job-gate-1", headers: { authorization: "Bearer secret-ephemeral-token-123456" } });
    expect(detailRes.json().audit.map((a: { action: string }) => a.action)).toEqual(
      expect.arrayContaining(["operation_edited", "operation_signed"]),
    );
    await app.close();
  });

  it("requires a reason when dual sign-off clears quality flags", async () => {
    const app = await buildOrchestratorServer({ authToken: "audit-token" });
    const headers = { authorization: "Bearer audit-token" };
    const createRes = await app.inject({
      method: "POST",
      url: "/api/v1/jobs",
      headers,
      payload: {
        job_id: "job-audit-flags",
        product_code: "SYN",
        bom_version: "V1",
        operations: [{ ...SAMPLE_SLICE, quality_flags: ["CHECK_REQUIRED"] }],
      },
    });
    expect(createRes.statusCode).toBe(200);

    const rejected = await app.inject({
      method: "POST",
      url: "/api/v1/jobs/job-audit-flags/operations/A06%E2%98%85/signoff",
      headers,
      payload: { process_engineer: "张工", quality_engineer: "李工", clear_flags: true },
    });
    expect(rejected.statusCode).toBe(400);
    expect(rejected.json().code).toBe("CLEAR_FLAGS_REASON_REQUIRED");

    const accepted = await app.inject({
      method: "POST",
      url: "/api/v1/jobs/job-audit-flags/operations/A06%E2%98%85/signoff",
      headers,
      payload: { process_engineer: "张工", quality_engineer: "李工", clear_flags: true, clear_flags_reason: "已按图纸复核" },
    });
    expect(accepted.statusCode).toBe(200);
    const detail = await app.inject({ method: "GET", url: "/api/v1/jobs/job-audit-flags", headers });
    expect(detail.json().operations[0].slice.quality_flags).toEqual([]);
    expect(detail.json().audit.map((a: { action: string }) => a.action)).toEqual(
      expect.arrayContaining(["quality_flags_cleared", "operation_signed"]),
    );
    await app.close();
  });

  it("scopes the G2 soldering rule to iron soldering and lets continuation pages inherit specs", () => {
    const guardrail = new SOPStepPostGuardrail();
    const plain = (sheet_name: string, bom_name = "盖板"): OperationSliceDto => ({
      ...SAMPLE_SLICE,
      op_code: "X01",
      sheet_name,
      is_critical_star: false,
      authorized_constraints: [],
      active_parts: [{ ...SAMPLE_SLICE.active_parts[0]!, bom_name, bom_qty: 1 }],
    });
    const candidate = (instructions_text: string): CandidateStepOutput => ({
      instructions_text,
      callouts: [],
      active_bboxes_px: [],
      has_section_cut: false,
      vlm_clarity_passed: true,
    });

    const brazing = guardrail.evaluate(plain("P04 钎焊盖板"), candidate("盖板 × 1 PCS，钎焊机焊接，钳焊机温度：(2或3档)。"));
    expect(brazing.gates.G2.passed).toBe(true);

    const material = guardrail.evaluate(plain("T01 调试", "调试辅料镀铜焊接"), candidate("调试辅料镀铜焊接 × 1 PCS 涂覆。"));
    expect(material.gates.G2.passed).toBe(true);

    const iron = guardrail.evaluate(plain("A06 焊接抽头"), candidate("盖板 × 1 PCS，烙铁温度：430℃±20。"));
    expect(iron.gates.G2.reasons).toEqual(["Soldering step must specify controlled '430±20 ℃' and '3–5 s'"]);

    const page = (op_name: string, instructions_text: string, params: string[] = []) => ({
      op_name,
      candidate: candidate(instructions_text),
      routing: { params } as unknown as OperationRouting,
    });
    const pages = new Map([
      ["T05-1", page("互调测试", "按 2×43 dBm 测试互调。", ["IM≥109 dBm"])],
      ["T05-2", page("互调测试", "", ["续页参数"])],
      ["T06-1", page("包装", "装箱。")],
      ["T06-2", page("互调测试", "")],
    ]);
    expect(processSpecSources(pages, "T05-2")).toEqual(["续页参数", "按 2×43 dBm 测试互调。", "IM≥109 dBm"]);
    expect(processSpecSources(pages, "T05-1")).toEqual(["IM≥109 dBm"]);
    expect(processSpecSources(pages, "T06-2")).toEqual([]);

    const continuation = guardrail.evaluate(
      plain("T05-2 互调测试"),
      candidate("盖板 × 1 PCS 复测。"),
      processSpecSources(pages, "T05-2"),
    );
    expect(continuation.gates.G2.passed).toBe(true);
  });
});

const GOOD_A06_TEXT =
  "1、使用工装 JIG-1149-A06 定位\n2、领用盘头螺钉M2.5x6(GG110301001234) × 4 PCS，用 T8 批头按 7±0.5 kgf.cm 锁紧\n3、用 430±20 ℃ 烙铁焊接抽头 3–5 s";

describe("Built-in step agent, per-operation chat & job persistence", () => {
  const headers = { authorization: "Bearer agent-token" };
  const createJob = (app: Awaited<ReturnType<typeof buildOrchestratorServer>>, jobId: string, slice = SAMPLE_SLICE) =>
    app.inject({
      method: "POST",
      url: "/api/v1/jobs",
      headers,
      payload: { job_id: jobId, product_code: "ZX-1149KM", bom_version: "V1.01", operations: [slice] },
    });
  const getOp = async (app: Awaited<ReturnType<typeof buildOrchestratorServer>>, jobId: string) => {
    const res = await app.inject({ method: "GET", url: `/api/v1/jobs/${jobId}`, headers });
    const job = res.json();
    return { job, op: job.operations.find((operation: { slice: { op_code: string } }) => operation.slice.op_code === "A06") ?? job.operations[0] };
  };
  const opUrl = (jobId: string) => `/api/v1/jobs/${jobId}/operations/A06%E2%98%85`;
  const highlightBomName = "外壳零件名称非常非常非常非常非常非常非常非常非常长";
  const seedHighlightJob = async (jobId: string, dataDir: string, opCodes = ["A06"], proposals: AgentProposal[] = []) => {
    const seed = await buildOrchestratorServer({ authToken: "agent-token", dataDir });
    const installedParts = [
      { ...SAMPLE_SLICE.active_parts[0]!, part_code: "HOUSING", bom_name: highlightBomName, bom_qty: 1, occurrences: ["Housing_Base"] },
      { ...SAMPLE_SLICE.active_parts[0]!, part_code: "SCREW", bom_name: "调谐螺杆", bom_qty: 1, occurrences: ["Screw_1"] },
      { ...SAMPLE_SLICE.active_parts[0]!, part_code: "POST", bom_name: "谐振柱", bom_qty: 1, occurrences: ["Post_1"] },
    ];
    const slices = [{
      ...SAMPLE_SLICE,
      op_code: "A05",
      sheet_name: "A05 安装候选零件",
      is_critical_star: false,
      active_parts: installedParts,
      historical_occurrences: [],
      authorized_constraints: [],
      slice_sha256: "slice-A05",
    }, ...opCodes.map((opCode) => ({
      ...SAMPLE_SLICE,
      op_code: opCode,
      sheet_name: `${opCode} 调试`,
      is_critical_star: false,
      active_parts: [],
      historical_occurrences: ["Housing_Base", "Screw_1", "Post_1"],
      authorized_constraints: [],
      slice_sha256: `slice-${opCode}`,
    }))];
    const created = await seed.inject({
      method: "POST",
      url: "/api/v1/jobs",
      headers,
      payload: { job_id: jobId, product_code: "ZX-1149KM", bom_version: "V1.01", operations: slices },
    });
    expect(created.statusCode).toBe(200);
    await seed.close();

    const ingestDir = path.join(dataDir, "ingest", "highlight-ingest");
    fs.mkdirSync(ingestDir, { recursive: true });
    const evalPath = path.join(ingestDir, "eval.json");
    fs.writeFileSync(evalPath, JSON.stringify({
      bodies: [
        { name: "Housing_Base", bbox: { min: [0, 0, 0], max: [100, 100, 100] } },
        { name: "Screw_1", bbox: { min: [10, 10, 10], max: [15, 15, 15] } },
        { name: "Post_1", bbox: { min: [30, 30, 30], max: [35, 35, 35] } },
      ],
    }));
    const stpPath = path.join(ingestDir, "product.stp");
    fs.writeFileSync(stpPath, "");

    const store = new JobStore(dataDir);
    const [stored] = store.loadAll() as Array<Record<string, unknown>>;
    const operations = stored!.operations as Array<Record<string, unknown>>;
    for (const operation of operations) {
      const opCode = (operation.slice as { op_code: string }).op_code;
      operation.candidate = {
        instructions_text: opCode === "A05"
          ? `1、安装 ${installedParts.map((part) => `${part.bom_name}（${part.part_code}）${part.bom_qty}件`).join("；")}。`
          : "1、检查外壳位置并记录调试结果。",
        callouts: [],
        active_bboxes_px: [],
        has_section_cut: false,
        vlm_clarity_passed: true,
      };
      operation.signoff = {
        process_engineer: "张工",
        quality_engineer: "李工",
        signed_at: "2026-01-01T00:00:00.000Z",
      };
    }
    store.save(jobId, {
      ...stored,
      operations,
      eval_path: evalPath,
      product_graph: {
        parts: [
          { part_code: "HOUSING", bom_name: highlightBomName, bom_qty: 1, occurrences: ["Housing_Base"] },
          { part_code: "SCREW", bom_name: "调谐螺杆", bom_qty: 1, occurrences: ["Screw_1"] },
          { part_code: "POST", bom_name: "谐振柱", bom_qty: 1, occurrences: ["Post_1"] },
        ],
      },
      view_plan: {
        stp_path: stpPath,
        body_names: ["Housing_Base", "Screw_1", "Post_1"],
        size: [720, 560],
        out_dir: path.join(dataDir, "views", jobId),
        views: {},
      },
      agent_proposals: Object.fromEntries(proposals.map((proposal) => [proposal.id, proposal])),
    });
    store.close();
    return { evalPath, stpPath };
  };

  it("validates Agent stream jobs, messages, and context budget before opening SSE", async () => {
    const app = await buildOrchestratorServer({ authToken: "agent-token" });
    const unknown = await app.inject({
      method: "POST",
      url: "/api/v1/jobs/missing/agent/stream",
      headers,
      payload: { message: "查询工序" },
    });
    expect(unknown.statusCode).toBe(404);
    expect(unknown.json().code).toBe("JOB_NOT_FOUND");

    await createJob(app, "job-agent-stream");
    const empty = await app.inject({
      method: "POST",
      url: "/api/v1/jobs/job-agent-stream/agent/stream",
      headers,
      payload: { message: "  " },
    });
    expect(empty.statusCode).toBe(400);
    expect(empty.json().code).toBe("INVALID_AGENT_MESSAGE");

    const overBudget = await app.inject({
      method: "POST",
      url: "/api/v1/jobs/job-agent-stream/agent/stream",
      headers,
      payload: { message: "长".repeat(20_000) },
    });
    expect(overBudget.statusCode).toBe(422);
    expect(overBudget.json().code).toBe("CONTEXT_BUDGET_EXCEEDED");
    await app.close();
  });

  it("rejects repeat or cross-action transitions of Agent proposals", async () => {
    const dataDir = fs.mkdtempSync(path.join(os.tmpdir(), "sop-agent-proposal-state-"));
    const seed = await buildOrchestratorServer({ authToken: "agent-token", dataDir });
    expect((await createJob(seed, "job-agent-proposal-state")).statusCode).toBe(200);
    await seed.close();

    const proposal = (id: string, state: AgentProposal["state"]): AgentProposal => ({
      id,
      action: "revise_instructions",
      op_code: SAMPLE_SLICE.op_code,
      payload: {
        old_instructions_text: SAMPLE_SLICE.sheet_name,
        instructions_text: "修订后的作业指导。",
        reason: "明确作业内容",
      },
      summary: "明确作业内容",
      state,
      at: "2026-01-01T00:00:00.000Z",
    });
    const store = new JobStore(dataDir);
    const [stored] = store.loadAll() as Array<Record<string, unknown>>;
    store.save("job-agent-proposal-state", {
      ...stored,
      agent_proposals: {
        "proposal-rejected": proposal("proposal-rejected", "pending"),
        "proposal-accepted": proposal("proposal-accepted", "pending"),
        "proposal-stale": {
          ...proposal("proposal-stale", "pending"),
          base_instructions_sha256: "0".repeat(64),
        },
      },
    });
    store.close();

    const app = await buildOrchestratorServer({ authToken: "agent-token", dataDir });
    const proposalUrl = (id: string, action: "accept" | "reject") =>
      `/api/v1/jobs/job-agent-proposal-state/agent/proposals/${id}/${action}`;
    const original = (await getOp(app, "job-agent-proposal-state")).op.candidate.instructions_text;
    const stale = await app.inject({
      method: "POST",
      url: proposalUrl("proposal-stale", "accept"),
      headers,
    });
    expect(stale.statusCode).toBe(409);
    expect(stale.json().code).toBe("PROPOSAL_STALE");
    expect((await getOp(app, "job-agent-proposal-state")).op.candidate.instructions_text).toBe(original);

    const rejected = await app.inject({ method: "POST", url: proposalUrl("proposal-rejected", "reject"), headers });
    expect(rejected.statusCode).toBe(200);
    const rejectAgain = await app.inject({ method: "POST", url: proposalUrl("proposal-rejected", "reject"), headers });
    expect(rejectAgain.statusCode).toBe(409);
    expect(rejectAgain.json().code).toBe("PROPOSAL_NOT_PENDING");
    const acceptRejected = await app.inject({ method: "POST", url: proposalUrl("proposal-rejected", "accept"), headers });
    expect(acceptRejected.statusCode).toBe(409);
    expect(acceptRejected.json().code).toBe("PROPOSAL_NOT_PENDING");
    expect((await getOp(app, "job-agent-proposal-state")).op.candidate.instructions_text).toBe(original);

    const accepted = await app.inject({ method: "POST", url: proposalUrl("proposal-accepted", "accept"), headers });
    expect(accepted.statusCode).toBe(200);
    const acceptAgain = await app.inject({ method: "POST", url: proposalUrl("proposal-accepted", "accept"), headers });
    expect(acceptAgain.statusCode).toBe(409);
    expect(acceptAgain.json().code).toBe("PROPOSAL_NOT_PENDING");
    const rejectAccepted = await app.inject({ method: "POST", url: proposalUrl("proposal-accepted", "reject"), headers });
    expect(rejectAccepted.statusCode).toBe(409);
    expect(rejectAccepted.json().code).toBe("PROPOSAL_NOT_PENDING");
    expect((await getOp(app, "job-agent-proposal-state")).op.candidate.instructions_text).toBe("修订后的作业指导。");

    await app.close();
    fs.rmSync(dataDir, { recursive: true, force: true });
  });

  it("grounds highlight suggestions in named installed parts before model picks", async () => {
    const dataDir = fs.mkdtempSync(path.join(os.tmpdir(), "sop-highlight-grounding-"));
    const { evalPath } = await seedHighlightJob("job-highlight-grounding", dataDir, ["A06", "T01"]);
    const store = new JobStore(dataDir);
    const [stored] = store.loadAll() as Array<Record<string, unknown>>;
    const operations = stored!.operations as Array<Record<string, unknown>>;
    const a05 = operations.find((operation) => (operation.slice as { op_code: string }).op_code === "A05")!;
    const a06 = operations.find((operation) => (operation.slice as { op_code: string }).op_code === "A06")!;
    const t01 = operations.find((operation) => (operation.slice as { op_code: string }).op_code === "T01")!;
    const tapParts = [
      { ...SAMPLE_SLICE.active_parts[0]!, part_code: "TAP1", bom_name: "抽头片\\SGR-A", bom_qty: 1, occurrences: ["Tap_1"] },
      { ...SAMPLE_SLICE.active_parts[0]!, part_code: "TAP2", bom_name: "抽头片\\SGR-B", bom_qty: 1, occurrences: ["Tap_2"] },
    ];
    const extraParts = Array.from({ length: 196 }, (_, index) => ({
      ...SAMPLE_SLICE.active_parts[0]!,
      part_code: `EXTRA${index}`,
      bom_name: `垫片${index}`,
      bom_qty: 1,
      occurrences: [`Extra_${index}`],
    }));
    const addedParts = [...tapParts, ...extraParts];
    (a05.slice as { active_parts: unknown[] }).active_parts.push(...addedParts);
    (a06.slice as { historical_occurrences: string[] }).historical_occurrences.push(
      ...addedParts.flatMap(({ occurrences }) => occurrences),
    );
    a06.op_name = "A06 抽头片调试";
    a06.routing_steps = ["调试抽头片"];
    a06.routing = { std: "", tools: [], mutual_checks: ["互检确认抽头片位置"], self_checks: [], notes: [], params: [] };
    t01.op_name = "T01";
    t01.routing_steps = [];
    t01.routing = { std: "", tools: [], mutual_checks: [], self_checks: [], notes: [], params: [] };
    const graph = stored!.product_graph as { parts: Array<Record<string, unknown>> };
    graph.parts.push(...addedParts.map(({ part_code, bom_name, bom_qty, occurrences }) => ({
      part_code,
      bom_name,
      bom_qty,
      occurrences,
    })));
    const evalData = JSON.parse(fs.readFileSync(evalPath, "utf8")) as { bodies: Array<Record<string, unknown>> };
    evalData.bodies.push(
      { name: "Tap_1", bbox: { min: [40, 40, 40], max: [41, 41, 41] } },
      { name: "Tap_2", bbox: { min: [50, 50, 50], max: [51, 51, 51] } },
      ...extraParts.map((part, index) => {
        const x = index % 90 + 2;
        const y = Math.floor(index / 90) + 2;
        return {
          name: part.occurrences[0],
          bbox: { min: [x, y, 60], max: [x + 0.5, y + 0.5, 60.5] },
        };
      }),
    );
    fs.writeFileSync(evalPath, JSON.stringify(evalData));
    store.save("job-highlight-grounding", { ...stored, operations, product_graph: graph });
    store.close();

    const calls: Array<{ opCode: string; prompt: string }> = [];
    const app = await buildOrchestratorServer({
      authToken: "agent-token",
      dataDir,
      highlightSuggestionRunner: async (_system, prompt, opCode) => {
        calls.push({ opCode, prompt });
        return JSON.stringify({
          part_codes: opCode === "A06" ? ["SCREW", "TAP1"] : ["SCREW"],
          reason: "工序实际操作的零件",
        });
      },
    });
    const response = await app.inject({
      method: "POST",
      url: "/api/v1/jobs/job-highlight-grounding/highlight-suggestions",
      headers,
      payload: { op_codes: ["A06", "T01"] },
    });
    const proposals = response.json().proposals as Array<{ op_code: string; payload: { parts: Array<{ part_code: string }>; reason: string } }>;
    const a06Proposal = proposals.find((proposal) => proposal.op_code === "A06")!;
    const t01Proposal = proposals.find((proposal) => proposal.op_code === "T01")!;
    const candidateJson = calls[0]!.prompt.split("可选的已安装零件（编码、名称）：")[1]!;
    const promptedCandidates = JSON.parse(candidateJson) as Array<{ part_code: string; named_in_operation: boolean }>;

    expect(response.statusCode).toBe(200);
    expect(a06Proposal.payload.parts.map(({ part_code }) => part_code)).toEqual(["TAP1"]);
    expect(a06Proposal.payload.reason).toContain("仅保留点名零件");
    expect(t01Proposal.payload.parts.map(({ part_code }) => part_code)).toEqual(["SCREW"]);
    expect(t01Proposal.payload.reason).not.toContain("仅保留点名零件");
    expect(promptedCandidates).toHaveLength(80);
    expect(promptedCandidates.slice(0, 2)).toEqual([
      expect.objectContaining({ part_code: "TAP1", named_in_operation: true }),
      expect.objectContaining({ part_code: "TAP2", named_in_operation: true }),
    ]);
    expect(promptedCandidates.find(({ part_code }) => part_code === "SCREW")?.named_in_operation).toBe(false);
    await app.close();
    fs.rmSync(dataDir, { recursive: true, force: true });
  });

  it("creates bounded strict-JSON highlight suggestions and reports per-operation failures", async () => {
    const dataDir = fs.mkdtempSync(path.join(os.tmpdir(), "sop-highlight-suggestions-"));
    await seedHighlightJob("job-highlight-suggestions", dataDir, ["A06", "T01"]);
    const store = new JobStore(dataDir);
    const [seededJob] = store.loadAll() as Array<Record<string, unknown>>;
    const operations = seededJob!.operations as Array<Record<string, unknown>>;
    const a06 = operations.find((operation) => (operation.slice as { op_code: string }).op_code === "A06")!;
    a06.routing = {
      std: "",
      tools: [],
      mutual_checks: ["互检确认抽头片位置"],
      self_checks: ["自检确认零件贴合"],
      notes: [],
      params: ["参数符合工艺要求"],
    };
    store.save("job-highlight-suggestions", { ...seededJob, operations });
    store.close();
    const calls: Array<{ opCode: string; system: string; prompt: string }> = [];
    let a06Calls = 0;
    const app = await buildOrchestratorServer({
      authToken: "agent-token",
      dataDir,
      highlightSuggestionRunner: async (system, prompt, opCode) => {
        calls.push({ opCode, system, prompt });
        return opCode === "A06"
          ? JSON.stringify({ part_codes: [a06Calls++ === 0 ? "SCREW" : "POST"], reason: "工序实际操作的零件" })
          : "not strict JSON";
      },
    });
    const result = await app.inject({
      method: "POST",
      url: "/api/v1/jobs/job-highlight-suggestions/highlight-suggestions",
      headers,
      payload: { op_codes: ["A06", "T01"] },
    });
    expect(result.statusCode).toBe(200);
    expect(result.json().proposals).toHaveLength(1);
    expect(result.json().failures).toMatchObject([{ op_code: "T01", code: "INVALID_SUGGESTION_JSON" }]);
    expect(calls).toHaveLength(3);
    expect(calls[0]?.prompt).toContain("SCREW");
    expect(calls[0]?.prompt).toContain("POST");
    expect(calls[0]?.system).toContain("不得选择外壳或盖板");
    expect(calls[0]?.system).toContain("优先选择名称与工序步骤或检查中提到对象相符的候选零件");
    expect(calls[0]?.prompt).toContain("互检确认抽头片位置");
    expect(calls[0]?.prompt).toContain("自检确认零件贴合");
    expect(calls[0]?.prompt).toContain("参数符合工艺要求");
    expect(estimatePromptTokenCount(`${calls[0]?.system}\n${calls[0]?.prompt}`)).toBeLessThan(6000);
    expect(calls[0]?.prompt).not.toContain(highlightBomName);
    const stored = await app.inject({ method: "GET", url: "/api/v1/jobs/job-highlight-suggestions", headers });
    expect(stored.json().agent_proposals[0]).toMatchObject({
      action: "highlight_parts",
      op_code: "A06",
      state: "pending",
      summary: "A06：建议高亮 1 个零件",
      payload: { parts: [{ part_code: "SCREW", bom_name: "调谐螺杆", occurrences: ["Screw_1"] }] },
    });
    const retry = await app.inject({
      method: "POST",
      url: "/api/v1/jobs/job-highlight-suggestions/highlight-suggestions",
      headers,
      payload: { op_codes: ["A06"] },
    });
    expect(retry.json().proposals).toEqual([]);
    expect(calls).toHaveLength(3);

    const firstProposalId = result.json().proposals[0].id;
    const acceptFirst = await app.inject({
      method: "POST",
      url: `/api/v1/jobs/job-highlight-suggestions/agent/proposals/${firstProposalId}/accept`,
      headers,
    });
    expect(acceptFirst.statusCode).toBe(200);
    const resuggest = await app.inject({
      method: "POST",
      url: "/api/v1/jobs/job-highlight-suggestions/highlight-suggestions",
      headers,
      payload: { op_codes: ["A06"] },
    });
    expect(resuggest.json().proposals).toMatchObject([
      { action: "highlight_parts", op_code: "A06", state: "pending", summary: "A06：建议高亮 1 个零件" },
    ]);
    const secondProposalId = resuggest.json().proposals[0].id;
    const acceptSecond = await app.inject({
      method: "POST",
      url: `/api/v1/jobs/job-highlight-suggestions/agent/proposals/${secondProposalId}/accept`,
      headers,
    });
    expect(acceptSecond.statusCode).toBe(200);
    const afterResuggest = await app.inject({
      method: "GET",
      url: "/api/v1/jobs/job-highlight-suggestions",
      headers,
    });
    expect(afterResuggest.json().operations.find((operation: { slice: { op_code: string } }) => operation.slice.op_code === "A06").highlight_parts).toMatchObject([
      { part_code: "POST", occurrences: ["Post_1"] },
    ]);
    expect(afterResuggest.json().operations.find((operation: { slice: { op_code: string } }) => operation.slice.op_code === "A06").candidate.callouts).toMatchObject([{ label: "1 谐振柱" }]);
    await app.close();
    fs.rmSync(dataDir, { recursive: true, force: true });
  });

  it("streams per-operation progress and stops after a provider budget error", async () => {
    const dataDir = fs.mkdtempSync(path.join(os.tmpdir(), "sop-highlight-progress-"));
    await seedHighlightJob("job-highlight-progress", dataDir, ["A06", "T01"]);
    let calls = 0;
    const app = await buildOrchestratorServer({
      authToken: "agent-token",
      dataDir,
      highlightSuggestionRunner: async () => {
        calls += 1;
        throw new Error("Pi assistant error: HTTP 402 Vibe budget exhausted");
      },
    });

    const result = await app.inject({
      method: "POST",
      url: "/api/v1/jobs/job-highlight-progress/highlight-suggestions",
      headers: { ...headers, accept: "text/event-stream", origin: "tauri://localhost" },
      payload: { op_codes: ["A06", "T01"] },
    });

    expect(result.statusCode).toBe(200);
    expect(result.headers["content-type"]).toContain("text/event-stream");
    expect(result.headers["access-control-allow-origin"]).toBe("tauri://localhost");
    expect(result.body).toContain('event: progress\ndata: {"op_code":"A06","index":1,"total":2,"state":"running"}');
    expect(result.body).toContain('"op_code":"A06","index":1,"total":2,"state":"failed"');
    expect(result.body).toContain('"op_code":"T01","index":2,"total":2,"state":"skipped"');
    expect(result.body).toContain('"code":"SKIPPED_AFTER_MODEL_ERROR"');
    expect(calls).toBe(1);

    await app.close();
    fs.rmSync(dataDir, { recursive: true, force: true });
  });

  it("reports missing eval before validating highlight proposal parts", async () => {
    const dataDir = fs.mkdtempSync(path.join(os.tmpdir(), "sop-highlight-missing-eval-"));
    const invalidProposal: AgentProposal = {
      id: "highlight-no-eval",
      action: "highlight_parts",
      op_code: "A06",
      payload: { parts: [{ part_code: "UNKNOWN", bom_name: "未知", occurrences: [] }], reason: "测试" },
      summary: "建议高亮",
      state: "pending",
      at: "2026-01-01T00:00:00.000Z",
    };
    const { evalPath } = await seedHighlightJob("job-highlight-missing-eval", dataDir, ["A06"], [invalidProposal]);
    fs.unlinkSync(evalPath);
    const app = await buildOrchestratorServer({ authToken: "agent-token", dataDir });

    const result = await app.inject({
      method: "POST",
      url: "/api/v1/jobs/job-highlight-missing-eval/agent/proposals/highlight-no-eval/accept",
      headers,
    });

    expect(result.statusCode).toBe(422);
    expect(result.json().code).toBe("SOLIDCRAFT_EVAL_UNAVAILABLE");
    await app.close();
    fs.rmSync(dataDir, { recursive: true, force: true });
  });

  it("accepts a process-only highlight without changing slice materials and keeps export blocked until its view renders", async () => {
    const dataDir = fs.mkdtempSync(path.join(os.tmpdir(), "sop-highlight-accept-"));
    const proposal = (id: string, code: string): AgentProposal => ({
      id,
      action: "highlight_parts",
      op_code: "A06",
      payload: {
        parts: [{
          part_code: code,
          bom_name: code === "SCREW" ? "调谐螺杆" : "ignored",
          occurrences: [code === "SCREW" ? "Screw_1" : "ignored"],
        }],
        reason: "便于调试定位",
      },
      summary: "建议高亮",
      state: "pending",
      at: "2026-01-01T00:00:00.000Z",
    });
    const { stpPath } = await seedHighlightJob("job-highlight-accept", dataDir, ["A06"], [
      proposal("highlight-valid", "SCREW"),
      proposal("highlight-invalid", "UNKNOWN"),
    ]);
    const app = await buildOrchestratorServer({
      authToken: "agent-token",
      dataDir,
      ingest: {
        sopCli: ["node"],
        templatePath: path.join(dataDir, "template.xlsx"),
        solidcraftBin: path.join(dataDir, "missing-solidcraft"),
        workDir: dataDir,
      },
    });
    const before = (await getOp(app, "job-highlight-accept")).op;
    const accepted = await app.inject({
      method: "POST",
      url: "/api/v1/jobs/job-highlight-accept/agent/proposals/highlight-valid/accept",
      headers,
    });
    expect(accepted.statusCode).toBe(200);
    const after = (await getOp(app, "job-highlight-accept")).op;
    expect(after.highlight_parts).toEqual([{
      part_code: "SCREW",
      bom_name: "调谐螺杆",
      occurrences: ["Screw_1"],
    }]);
    expect(after.slice.active_parts).toEqual(before.slice.active_parts);
    expect(after.slice.slice_sha256).toBe(before.slice.slice_sha256);
    expect(after.signoff).toBeUndefined();
    expect(after.candidate.callouts.map((callout: { label: string }) => callout.label)).toEqual([
      "1 调谐螺杆",
    ]);
    expect(after.scorecard.gates.G4.passed).toBe(true);
    expect(countSegmentCrossings(after.candidate.callouts)).toBe(0);
    expect(after.candidate.active_bboxes_px).toEqual([]);
    const job = (await app.inject({ method: "GET", url: "/api/v1/jobs/job-highlight-accept", headers })).json();
    expect(job.audit.some((event: { action: string }) => event.action === "highlight_parts_accepted")).toBe(true);
    expect(job.agent_proposals.find((item: { id: string }) => item.id === "highlight-valid")?.payload).toMatchObject({
      view_direction: "iso",
      view_direction_scores: { positiveZ: 0, negativeZ: 0, positiveX: 0, negativeX: 0, positiveY: 0, negativeY: 0 },
      view_cutaway: [],
    });

    const invalid = await app.inject({
      method: "POST",
      url: "/api/v1/jobs/job-highlight-accept/agent/proposals/highlight-invalid/accept",
      headers,
    });
    expect(invalid.statusCode).toBe(422);
    expect(invalid.json().code).toBe("INVALID_HIGHLIGHT_PARTS");

    expect(fs.existsSync(stpPath)).toBe(true);
    const blocked = await app.inject({
      method: "POST",
      url: "/api/v1/jobs/job-highlight-accept/export",
      headers,
    });
    expect(blocked.statusCode).toBe(409);
    expect(blocked.json()).toMatchObject({ error: "VIEW_RENDER_FAILED", op_codes: ["A06"] });
    await app.close();
    fs.rmSync(dataDir, { recursive: true, force: true });
  });

  it("does not accept a proposal rejected while direction probing is in flight", async () => {
    const dataDir = fs.mkdtempSync(path.join(os.tmpdir(), "sop-highlight-accept-race-"));
    const proposal: AgentProposal = {
      id: "highlight-race",
      action: "highlight_parts",
      op_code: "A06",
      payload: {
        parts: [{ part_code: "SCREW", bom_name: "è°ƒè°èžºæ†", occurrences: ["Screw_1"] }],
        reason: "æµ‹è¯•å¹¶å‘çŠ¶æ€",
      },
      summary: "å»ºè®®é«˜äº®",
      state: "pending",
      at: "2026-01-01T00:00:00.000Z",
    };
    const { stpPath } = await seedHighlightJob("job-highlight-accept-race", dataDir, ["A06"], [proposal]);
    const solidcraftBin = path.join(dataDir, "solidcraft");
    fs.writeFileSync(solidcraftBin, "");
    let startProbe!: () => void;
    const probeStarted = new Promise<void>((resolve) => { startProbe = resolve; });
    let finishProbe!: (measurement: ProcessViewDirectionMeasurement) => void;
    const probeResult = new Promise<ProcessViewDirectionMeasurement>((resolve) => { finishProbe = resolve; });
    const app = await buildOrchestratorServer({
      authToken: "agent-token",
      dataDir,
      ingest: {
        sopCli: ["node"],
        templatePath: path.join(dataDir, "template.xlsx"),
        solidcraftBin,
        workDir: dataDir,
      },
      processViewDirectionMeasurer: async () => {
        startProbe();
        return probeResult;
      },
    });
    const proposalUrl = `/api/v1/jobs/job-highlight-accept-race/agent/proposals/${proposal.id}`;
    const accepting = app.inject({ method: "POST", url: `${proposalUrl}/accept`, headers });
    await probeStarted;
    const rejected = await app.inject({ method: "POST", url: `${proposalUrl}/reject`, headers });
    expect(rejected.statusCode).toBe(200);
    finishProbe({
      scores: { positiveZ: 0, negativeZ: 0, positiveX: 0, negativeX: 0, positiveY: 0, negativeY: 0 },
      firstHits: {
        "positive-z": [],
        "negative-z": [],
        "positive-x": [],
        "negative-x": [],
        "positive-y": [],
        "negative-y": [],
      },
    });

    const accepted = await accepting;
    expect(accepted.statusCode).toBe(409);
    const job = await app.inject({ method: "GET", url: "/api/v1/jobs/job-highlight-accept-race", headers });
    expect(job.json().agent_proposals).toMatchObject([{ id: proposal.id, state: "rejected" }]);
    await app.close();
    fs.rmSync(dataDir, { recursive: true, force: true });
  });

  it("regenerates an already-generated and signed operation when its proposal is accepted", async () => {
    const dataDir = fs.mkdtempSync(path.join(os.tmpdir(), "sop-agent-regenerate-"));
    const seed = await buildOrchestratorServer({ authToken: "agent-token", dataDir });
    expect((await createJob(seed, "job-agent-regenerate")).statusCode).toBe(200);
    await seed.close();

    const store = new JobStore(dataDir);
    const [stored] = store.loadAll() as Array<Record<string, unknown>>;
    const operations = stored!.operations as Array<Record<string, unknown>>;
    const operation = operations[0]!;
    operation.author = "agent";
    operation.generation = { state: "done", attempts: 1 };
    operation.signoff = {
      process_engineer: "张工",
      quality_engineer: "李工",
      signed_at: "2026-01-01T00:00:00.000Z",
    };
    const originalCandidate = operation.candidate as Record<string, unknown>;
    operation.candidate = { ...originalCandidate, instructions_text: "旧版作业指导。" };
    store.save("job-agent-regenerate", {
      ...stored,
      agent_proposals: {
        "regenerate-proposal": {
          id: "regenerate-proposal",
          action: "regenerate",
          op_code: SAMPLE_SLICE.op_code,
          payload: { reason: "重新生成" },
          summary: "重新生成",
          state: "pending",
          at: "2026-01-01T00:00:00.000Z",
        },
      },
    });
    store.close();

    const app = await buildOrchestratorServer({
      authToken: "agent-token",
      dataDir,
      agent: {
        author: async () => GOOD_A06_TEXT,
        chat: async () => ({ reply: "已完成", instructions_text: GOOD_A06_TEXT }),
      },
    });
    const accepted = await app.inject({
      method: "POST",
      url: "/api/v1/jobs/job-agent-regenerate/agent/proposals/regenerate-proposal/accept",
      headers,
    });
    expect(accepted.statusCode).toBe(200);
    const { op } = await getOp(app, "job-agent-regenerate");
    expect(op.candidate.instructions_text).toBe(GOOD_A06_TEXT);
    expect(op.signoff).toBeUndefined();
    await app.close();
    fs.rmSync(dataDir, { recursive: true, force: true });
  });

  it("blocks export while an accepted regeneration waits for a scheduler slot", async () => {
    const dataDir = fs.mkdtempSync(path.join(os.tmpdir(), "sop-agent-queued-regenerate-"));
    const seed = await buildOrchestratorServer({ authToken: "agent-token", dataDir });
    expect((await createJob(seed, "job-agent-queued-regenerate")).statusCode).toBe(200);
    await seed.close();

    const store = new JobStore(dataDir);
    const [stored] = store.loadAll() as Array<Record<string, unknown>>;
    const operations = stored!.operations as Array<Record<string, unknown>>;
    const operation = operations[0]!;
    operation.author = "agent";
    operation.generation = { state: "done", attempts: 1 };
    operation.signoff = {
      process_engineer: "张工",
      quality_engineer: "李工",
      signed_at: "2026-01-01T00:00:00.000Z",
    };
    store.save("job-agent-queued-regenerate", {
      ...stored,
      agent_proposals: {
        "queued-regenerate-proposal": {
          id: "queued-regenerate-proposal",
          action: "regenerate",
          op_code: SAMPLE_SLICE.op_code,
          payload: { reason: "重新生成" },
          summary: "重新生成",
          state: "pending",
          at: "2026-01-01T00:00:00.000Z",
        },
      },
    });
    store.close();

    const scheduler = new MasterScheduler({
      cacheDbPath: path.join(dataDir, "busy-cache.sqlite"),
      scratchRoot: path.join(dataDir, "busy-steps"),
      maxConcurrency: 1,
    });
    let releaseBusy!: () => void;
    const busyGate = new Promise<void>((resolve) => { releaseBusy = resolve; });
    let markBusy!: () => void;
    const busyStarted = new Promise<void>((resolve) => { markBusy = resolve; });
    const busyRun = scheduler.runSlice(
      SAMPLE_SLICE,
      async () => {
        markBusy();
        await busyGate;
        throw new Error("release busy scheduler slot");
      },
      { cacheKey: "busy" },
    ).catch(() => undefined);
    await busyStarted;

    const app = await buildOrchestratorServer({
      authToken: "agent-token",
      dataDir,
      scheduler,
      agent: {
        author: async () => GOOD_A06_TEXT,
        chat: async () => ({ reply: "已完成", instructions_text: GOOD_A06_TEXT }),
      },
    });
    const accept = app.inject({
      method: "POST",
      url: "/api/v1/jobs/job-agent-queued-regenerate/agent/proposals/queued-regenerate-proposal/accept",
      headers,
    });
    try {
      const job = await app.inject({
        method: "GET",
        url: "/api/v1/jobs/job-agent-queued-regenerate",
        headers,
      });
      expect(job.json().operations[0].generation.state).toBe("queued");
      const exported = await app.inject({
        method: "POST",
        url: "/api/v1/jobs/job-agent-queued-regenerate/export",
        headers,
      });
      expect(exported.statusCode).toBe(409);
      expect(exported.json().blockers).toContain(`${SAMPLE_SLICE.op_code}: agent generation in progress`);
    } finally {
      releaseBusy();
      await busyRun;
      await accept;
      await app.close();
      fs.rmSync(dataDir, { recursive: true, force: true });
    }
  });

  it("preserves the existing instructions and sign-off when regeneration fails", async () => {
    const dataDir = fs.mkdtempSync(path.join(os.tmpdir(), "sop-agent-failed-regenerate-"));
    const seed = await buildOrchestratorServer({ authToken: "agent-token", dataDir });
    expect((await createJob(seed, "job-agent-failed-regenerate")).statusCode).toBe(200);
    await seed.close();

    const store = new JobStore(dataDir);
    const [stored] = store.loadAll() as Array<Record<string, unknown>>;
    const operations = stored!.operations as Array<Record<string, unknown>>;
    const operation = operations[0]!;
    operation.author = "agent";
    operation.generation = { state: "done", attempts: 1 };
    const signoff = {
      process_engineer: "张工",
      quality_engineer: "李工",
      signed_at: "2026-01-01T00:00:00.000Z",
    };
    operation.signoff = signoff;
    const originalCandidate = operation.candidate as Record<string, unknown>;
    operation.candidate = { ...originalCandidate, instructions_text: "旧版作业指导。" };
    store.save("job-agent-failed-regenerate", {
      ...stored,
      agent_proposals: {
        "failed-regenerate-proposal": {
          id: "failed-regenerate-proposal",
          action: "regenerate",
          op_code: SAMPLE_SLICE.op_code,
          payload: { reason: "重新生成" },
          summary: "重新生成",
          state: "pending",
          at: "2026-01-01T00:00:00.000Z",
        },
      },
    });
    store.close();

    const app = await buildOrchestratorServer({
      authToken: "agent-token",
      dataDir,
      agent: {
        author: async () => { throw new Error("generator unavailable"); },
        chat: async () => ({ reply: "已完成", instructions_text: GOOD_A06_TEXT }),
      },
    });
    const accepted = await app.inject({
      method: "POST",
      url: "/api/v1/jobs/job-agent-failed-regenerate/agent/proposals/failed-regenerate-proposal/accept",
      headers,
    });
    expect(accepted.statusCode).toBe(200);
    const { op } = await getOp(app, "job-agent-failed-regenerate");
    expect(op.candidate.instructions_text).toBe("旧版作业指导。");
    expect(op.signoff).toEqual(signoff);
    expect(op.generation.state).toBe("failed");
    const exported = await app.inject({
      method: "POST",
      url: "/api/v1/jobs/job-agent-failed-regenerate/export",
      headers,
    });
    expect(exported.statusCode).toBe(409);
    expect(exported.json().blockers).toContain(`${SAMPLE_SLICE.op_code}: agent generation failed`);
    await app.close();
    fs.rmSync(dataDir, { recursive: true, force: true });
  });

  it("streams a fake revision tool call, persists its approval, and accepts it once", async () => {
    const jobId = "job-agent-http-proposal";
    const agentRunner: NonNullable<ServerBuildOptions["agentRunner"]> = async (options) => {
      const tool = createAgentTools(options.job, {
        loadBodies: async () => null,
        persist: options.persist,
      }).find((item) => item.name === "propose_revision") as unknown as {
        execute: (
          id: string,
          params: { op_code: string; instructions_text: string; reason: string },
        ) => Promise<{ details: { approval: AgentProposal; data: unknown } }>;
      };
      const params = {
        op_code: SAMPLE_SLICE.op_code,
        instructions_text: "1、重新核对抽头片并锁紧。",
        reason: "补充锁紧步骤",
      };
      options.onEvent({ event: "run_start", data: { run_id: "fake-run", model: "test" } });
      options.onEvent({
        event: "tool_start",
        data: { id: "fake-call", name: "propose_revision", label: "提出作业指导修订", args: params },
      });
      const output = await tool.execute("fake-call", params);
      const proposal = output.details.approval;
      options.onEvent({
        event: "tool_end",
        data: { id: "fake-call", ok: true, summary: proposal.summary, data: output.details.data, ms: 1 },
      });
      options.onEvent({
        event: "approval",
        data: {
          id: proposal.id,
          action: proposal.action,
          op_code: proposal.op_code,
          payload: proposal.payload,
          summary: proposal.summary,
        },
      });
      options.onEvent({ event: "run_end", data: { ok: true, ms: 1 } });
    };
    const app = await buildOrchestratorServer({ authToken: "agent-token", agentRunner });
    expect((await createJob(app, jobId)).statusCode).toBe(200);

    const streamed = await app.inject({
      method: "POST",
      url: `/api/v1/jobs/${jobId}/agent/stream`,
      headers,
      payload: { message: "请补充工序内容" },
    });
    expect(streamed.statusCode).toBe(200);
    expect(streamed.body).toContain("event: approval");
    const job = await app.inject({ method: "GET", url: `/api/v1/jobs/${jobId}`, headers });
    const proposal = job.json().agent_proposals[0] as AgentProposal;
    expect(proposal).toMatchObject({ action: "revise_instructions", state: "pending" });
    expect(proposal.base_instructions_sha256).toMatch(/^[\da-f]{64}$/u);

    const acceptUrl = `/api/v1/jobs/${jobId}/agent/proposals/${proposal.id}/accept`;
    expect((await app.inject({ method: "POST", url: acceptUrl, headers })).statusCode).toBe(200);
    expect((await getOp(app, jobId)).op.candidate.instructions_text).toBe("1、重新核对抽头片并锁紧。");
    const acceptAgain = await app.inject({ method: "POST", url: acceptUrl, headers });
    expect(acceptAgain.statusCode).toBe(409);
    expect(acceptAgain.json().code).toBe("PROPOSAL_NOT_PENDING");
    await app.close();
  });

  it("keeps the agent prompt inside the single-step budget and trims chat history to fit", () => {
    const ctx = { slice: SAMPLE_SLICE, op_name: "焊接抽头", instructions_text: "草稿" };
    expect(buildAuthorPrompt(ctx, ["Missing authorized driver bit 'T8'"])).toContain("Missing authorized driver bit 'T8'");
    const longTurn = { role: "user" as const, text: "长".repeat(3000) };
    const prompt = buildChatPrompt(ctx, [longTurn, longTurn, { role: "assistant", text: "最近一条" }], "改一下");
    expect(prompt).toContain("最近一条");
    expect(prompt.split("工程师：长").length - 1).toBe(1);
    expect(() => buildChatPrompt(ctx, [], "长".repeat(20000))).toThrow(ContextBudgetExceededError);
  });

  it("generates text with retries, answers chat with a scored proposal and restores jobs after restart", async () => {
    const dataDir = fs.mkdtempSync(path.join(os.tmpdir(), "sop-agent-"));
    const feedbacks: string[][] = [];
    let release!: () => void;
    const gate = new Promise<void>((resolve) => (release = resolve));
    const agent: StepAgent = {
      author: async (_ctx, feedback) => {
        await gate;
        feedbacks.push(feedback);
        return feedback.length ? GOOD_A06_TEXT : "1、领用盘头螺钉M2.5x6(GG110301001234) × 4 PCS 锁紧";
      },
      chat: async (ctx, history, message) => ({
        reply: `第 ${history.length / 2 + 1} 轮：${message}`,
        instructions_text: `${ctx.instructions_text}\n4、目视检查焊点`,
      }),
    };
    const app = await buildOrchestratorServer({ authToken: "agent-token", dataDir, agent });
    expect((await createJob(app, "job-agent-1")).statusCode).toBe(200);
    expect((await getOp(app, "job-agent-1")).op.author).toBe("template");

    expect((await app.inject({ method: "POST", url: "/api/v1/jobs/job-agent-1/generate", headers })).json()).toEqual({ queued: 1 });
    const blocked = await app.inject({ method: "POST", url: "/api/v1/jobs/job-agent-1/export", headers });
    expect(blocked.statusCode).toBe(409);
    expect(blocked.json().blockers).toContain("A06★: agent generation in progress");
    release();

    await vi.waitFor(async () => expect((await getOp(app, "job-agent-1")).op.generation.state).toBe("done"));
    const generated = (await getOp(app, "job-agent-1")).op;
    expect(generated.author).toBe("agent");
    expect(generated.candidate.instructions_text).toBe(GOOD_A06_TEXT);
    expect(generated.generation.attempts).toBe(2);
    expect(generated.scorecard.allPassed).toBe(true);
    expect(feedbacks[1]!.join(" ")).toMatch(/T8/);
    expect((await app.inject({ method: "POST", url: "/api/v1/jobs/job-agent-1/generate", headers })).json()).toEqual({ queued: 0 });

    expect((await app.inject({ method: "POST", url: `${opUrl("job-agent-1")}/chat`, headers, payload: { message: " " } })).statusCode).toBe(400);
    const chatRes = await app.inject({
      method: "POST",
      url: `${opUrl("job-agent-1")}/chat`,
      headers,
      payload: { message: "补一条焊点检查" },
    });
    expect(chatRes.statusCode).toBe(200);
    const answer = chatRes.json();
    expect(answer.text).toBe("第 1 轮：补一条焊点检查");
    expect(answer.proposal).toBe(`${GOOD_A06_TEXT}\n4、目视检查焊点`);
    expect(answer.proposal_scorecard.allPassed).toBe(true);
    const patch = await app.inject({ method: "PATCH", url: opUrl("job-agent-1"), headers, payload: { instructions_text: answer.proposal } });
    expect(patch.statusCode).toBe(200);
    await app.close();

    const restarted = await buildOrchestratorServer({ authToken: "agent-token", dataDir, agent });
    const restored = (await getOp(restarted, "job-agent-1")).op;
    expect(restored.author).toBe("engineer");
    expect(restored.candidate.instructions_text).toBe(answer.proposal);
    expect(restored.chat.map((m: { role: string }) => m.role)).toEqual(["user", "assistant"]);
    expect((await createJob(restarted, "job-agent-1")).statusCode).toBe(409);
    await restarted.close();
  });

  it("requeues failed operations through generate but does not queue completed operations", async () => {
    const dataDir = fs.mkdtempSync(path.join(os.tmpdir(), "sop-agent-retry-generate-"));
    let shouldFail = true;
    const agent: StepAgent = {
      author: async () => {
        if (shouldFail) throw new Error("synthetic generation failure");
        return GOOD_A06_TEXT;
      },
      chat: async () => ({ reply: "" }),
    };
    const app = await buildOrchestratorServer({ authToken: "agent-token", dataDir, agent });
    await createJob(app, "job-retry-generate");

    expect(
      (await app.inject({ method: "POST", url: "/api/v1/jobs/job-retry-generate/generate", headers })).json(),
    ).toEqual({ queued: 1 });
    await vi.waitFor(async () => expect((await getOp(app, "job-retry-generate")).op.generation.state).toBe("failed"));

    const blocked = await app.inject({
      method: "POST",
      url: "/api/v1/jobs/job-retry-generate/export",
      headers,
    });
    expect(blocked.statusCode).toBe(409);
    expect(blocked.json().blockers).toContain("A06★: agent generation failed");

    shouldFail = false;
    expect(
      (await app.inject({ method: "POST", url: "/api/v1/jobs/job-retry-generate/generate", headers })).json(),
    ).toEqual({ queued: 1 });
    await vi.waitFor(async () => expect((await getOp(app, "job-retry-generate")).op.generation.state).toBe("done"));
    expect(
      (await app.inject({ method: "POST", url: "/api/v1/jobs/job-retry-generate/generate", headers })).json(),
    ).toEqual({ queued: 0 });
    await app.close();
  });

  it("requeues failed operations through generate/stream but does not queue completed operations", async () => {
    const dataDir = fs.mkdtempSync(path.join(os.tmpdir(), "sop-agent-retry-stream-"));
    let shouldFail = true;
    const agent: StepAgent = {
      author: async () => {
        if (shouldFail) throw new Error("synthetic generation failure");
        return GOOD_A06_TEXT;
      },
      chat: async () => ({ reply: "" }),
    };
    const app = await buildOrchestratorServer({ authToken: "agent-token", dataDir, agent });
    await createJob(app, "job-retry-stream");
    const url = "/api/v1/jobs/job-retry-stream/generate/stream";

    const first = await app.inject({ method: "POST", url, headers });
    expect(first.statusCode).toBe(200);
    await vi.waitFor(async () => expect((await getOp(app, "job-retry-stream")).op.generation.state).toBe("failed"));
    const blocked = await app.inject({
      method: "POST",
      url: "/api/v1/jobs/job-retry-stream/export",
      headers,
    });
    expect(blocked.statusCode).toBe(409);
    expect(blocked.json().blockers).toContain("A06★: agent generation failed");

    shouldFail = false;
    const retried = await app.inject({ method: "POST", url, headers });
    expect(retried.statusCode).toBe(200);
    expect(retried.payload).toContain('"queued":["A06★"]');
    expect((await getOp(app, "job-retry-stream")).op.generation.state).toBe("done");
    const completed = await app.inject({ method: "POST", url, headers });
    expect(completed.payload).toContain('"queued":[]');
    await app.close();
  });

  it("clears a failed generation blocker when an engineer saves and signs instructions", async () => {
    const dataDir = fs.mkdtempSync(path.join(os.tmpdir(), "sop-agent-failed-edit-"));
    const agent: StepAgent = {
      author: async () => {
        throw new Error("synthetic generation failure");
      },
      chat: async () => ({ reply: "" }),
    };
    const app = await buildOrchestratorServer({ authToken: "agent-token", dataDir, agent });
    await createJob(app, "job-failed-edit");

    expect((await app.inject({ method: "POST", url: "/api/v1/jobs/job-failed-edit/generate", headers })).json())
      .toEqual({ queued: 1 });
    await vi.waitFor(async () =>
      expect((await getOp(app, "job-failed-edit")).op.generation.state).toBe("failed"),
    );
    expect((await getOp(app, "job-failed-edit")).job.blockers).toContain("A06★: agent generation failed");

    const edited = await app.inject({
      method: "PATCH",
      url: opUrl("job-failed-edit"),
      headers,
      payload: { instructions_text: GOOD_A06_TEXT },
    });
    expect(edited.statusCode).toBe(200);

    const signed = await app.inject({
      method: "POST",
      url: `${opUrl("job-failed-edit")}/signoff`,
      headers,
      payload: { process_engineer: "张工", quality_engineer: "李工" },
    });
    expect(signed.statusCode).toBe(200);
    expect((await getOp(app, "job-failed-edit")).job.blockers).not.toContain("A06★: agent generation failed");
    await app.close();
  });

  it("keeps a failed blocker on blank save and lets that engineer-owned operation retry", async () => {
    const dataDir = fs.mkdtempSync(path.join(os.tmpdir(), "sop-agent-failed-blank-"));
    let shouldFail = true;
    const agent: StepAgent = {
      author: async () => {
        if (shouldFail) throw new Error("synthetic generation failure");
        return GOOD_A06_TEXT;
      },
      chat: async () => ({ reply: "" }),
    };
    const app = await buildOrchestratorServer({ authToken: "agent-token", dataDir, agent });
    await createJob(app, "job-failed-blank");

    expect((await app.inject({ method: "POST", url: "/api/v1/jobs/job-failed-blank/generate", headers })).json())
      .toEqual({ queued: 1 });
    await vi.waitFor(async () =>
      expect((await getOp(app, "job-failed-blank")).op.generation.state).toBe("failed"),
    );

    const edited = await app.inject({
      method: "PATCH",
      url: opUrl("job-failed-blank"),
      headers,
      payload: { instructions_text: " \t\n " },
    });
    expect(edited.statusCode).toBe(200);

    const result = await getOp(app, "job-failed-blank");
    expect(result.op.generation.state).toBe("failed");
    expect(result.op.slice.quality_flags).toContain("MANUAL_EDIT_GUARDRAIL_FAIL");
    expect(result.job.blockers).toContain("A06★: agent generation failed");

    shouldFail = false;
    const retry = await app.inject({
      method: "POST",
      url: "/api/v1/jobs/job-failed-blank/generate",
      headers,
    });
    expect(retry.json()).toEqual({ queued: 1 });
    await vi.waitFor(async () =>
      expect((await getOp(app, "job-failed-blank")).op.generation.state).toBe("done"),
    );
    const regenerated = await getOp(app, "job-failed-blank");
    expect(regenerated.op.author).toBe("agent");
    expect(regenerated.op.slice.quality_flags).not.toContain("MANUAL_EDIT_GUARDRAIL_FAIL");
    expect(regenerated.job.blockers.join(" ")).not.toContain("MANUAL_EDIT_GUARDRAIL_FAIL");
    expect(regenerated.job.blockers).not.toContain("A06★: agent generation failed");
    await app.close();
  });

  it("lets an engineer edit made during generation win and marks interrupted generation as failed", async () => {
    const dataDir = fs.mkdtempSync(path.join(os.tmpdir(), "sop-agent-"));
    let release!: () => void;
    const gate = new Promise<void>((resolve) => (release = resolve));
    const agent: StepAgent = {
      author: async () => {
        await gate;
        return GOOD_A06_TEXT;
      },
      chat: async () => ({ reply: "" }),
    };
    const app = await buildOrchestratorServer({ authToken: "agent-token", dataDir, agent });
    await createJob(app, "job-agent-2");
    await app.inject({ method: "POST", url: "/api/v1/jobs/job-agent-2/generate", headers });
    await vi.waitFor(async () => expect((await getOp(app, "job-agent-2")).op.generation.state).toBe("running"));
    const signDuringGeneration = await app.inject({
      method: "POST",
      url: `${opUrl("job-agent-2")}/signoff`,
      headers,
      payload: { process_engineer: "张工", quality_engineer: "李工" },
    });
    expect(signDuringGeneration.statusCode).toBe(409);
    await app.inject({ method: "PATCH", url: opUrl("job-agent-2"), headers, payload: { instructions_text: "工程师手写" } });
    release();
    await vi.waitFor(async () => expect((await getOp(app, "job-agent-2")).op.generation.state).toBe("skipped"));
    expect((await getOp(app, "job-agent-2")).op.candidate.instructions_text).toBe("工程师手写");

    const hanging: StepAgent = { author: () => new Promise<string>(() => {}), chat: agent.chat };
    const second = await buildOrchestratorServer({ authToken: "agent-token", dataDir, agent: hanging });
    await createJob(second, "job-agent-3", { ...SAMPLE_SLICE, slice_sha256: "f".repeat(64) });
    await second.inject({ method: "POST", url: "/api/v1/jobs/job-agent-3/generate", headers });
    await vi.waitFor(async () => expect((await getOp(second, "job-agent-3")).op.generation.state).toBe("running"));
    await app.close();
    await second.close();

    const restarted = await buildOrchestratorServer({ authToken: "agent-token", dataDir, agent });
    expect((await getOp(restarted, "job-agent-3")).op.generation).toEqual({ state: "failed", error: "INTERRUPTED" });
    await restarted.close();
  });

  it("streams chat replies as SSE deltas and persists the final message", async () => {
    const dataDir = fs.mkdtempSync(path.join(os.tmpdir(), "sop-agent-"));
    const agent: StepAgent = {
      author: async () => GOOD_A06_TEXT,
      chat: async () => ({ reply: "非流式回复" }),
      chatStream: async (_ctx, _history, message, hooks) => {
        for (const chunk of ["先确认", "工装编码", `：${message}`]) hooks.onDelta?.(chunk);
        return { reply: `先确认工装编码：${message}`, instructions_text: `${GOOD_A06_TEXT}\n4、目视检查焊点` };
      },
    };
    const app = await buildOrchestratorServer({ authToken: "agent-token", dataDir, agent });
    expect((await createJob(app, "job-stream-chat")).statusCode).toBe(200);

    const res = await app.inject({
      method: "POST",
      url: `${opUrl("job-stream-chat")}/chat/stream`,
      headers,
      payload: { message: "补一条检查" },
    });
    expect(res.statusCode).toBe(200);
    expect(res.headers["content-type"]).toContain("text/event-stream");
    expect(res.payload).toContain('event: delta\ndata: {"text":"先确认"}');
    expect(res.payload).toContain('event: done\ndata: {"message":');
    expect(res.payload).toContain("先确认工装编码：补一条检查");

    const { op } = await getOp(app, "job-stream-chat");
    expect(op.chat.map((m: { role: string }) => m.role)).toEqual(["user", "assistant"]);
    expect(op.chat[1].text).toBe("先确认工装编码：补一条检查");
    expect(op.chat[1].proposal_scorecard.allPassed).toBe(true);
    await app.close();
  });

  it("streams generated instructions as SSE drafts and ends with the queued operations", async () => {
    const dataDir = fs.mkdtempSync(path.join(os.tmpdir(), "sop-agent-"));
    const agent: StepAgent = {
      author: async () => GOOD_A06_TEXT,
      chat: async () => ({ reply: "" }),
      authorStream: async (_ctx, _feedback, hooks) => {
        // 等前端订阅草稿通道后再逐段推送。
        await new Promise((resolve) => setTimeout(resolve, 50));
        for (const chunk of ["1、使用工装 JIG-1149-A06 定位\n", "2、领用盘头螺钉M2.5x6(GG110301001234) × 4 PCS\n"]) {
          hooks.onDelta?.(chunk);
        }
        return GOOD_A06_TEXT;
      },
    };
    const app = await buildOrchestratorServer({ authToken: "agent-token", dataDir, agent });
    expect((await createJob(app, "job-stream-gen")).statusCode).toBe(200);

    const res = await app.inject({
      method: "POST",
      url: "/api/v1/jobs/job-stream-gen/generate/stream",
      headers,
    });
    expect(res.statusCode).toBe(200);
    expect(res.headers["content-type"]).toContain("text/event-stream");
    expect(res.payload).toContain('event: queued\ndata: {"operations":[{"op_code":"A06★","state":"queued"}]}');
    expect(res.payload).toContain('event: delta\ndata: {"op_code":"A06★","text":"1、使用工装 JIG-1149-A06 定位');
    expect(res.payload).toContain('event: done\ndata: {"queued":["A06★"]}');

    const { op } = await getOp(app, "job-stream-gen");
    expect(op.generation.state).toBe("done");
    expect(op.candidate.instructions_text).toBe(GOOD_A06_TEXT);
    await app.close();
  });

  it("cancels an active ingest and returns 404 for unknown ingest IDs", async () => {
    const dataDir = fs.mkdtempSync(path.join(os.tmpdir(), "sop-ingest-cancel-"));
    const app = await buildOrchestratorServer({
      authToken: "agent-token",
      dataDir,
      ingest: {
        sopCli: [process.execPath, "-e", "setTimeout(() => {}, 60000)"],
        templatePath: path.join(dataDir, "unused-template.xlsx"),
        solidcraftBin: process.execPath,
        workDir: path.join(dataDir, "ingest-work"),
      },
    });
    const unknown = await app.inject({
      method: "DELETE",
      url: "/api/v1/ingest/unknown",
      headers,
    });
    expect(unknown.statusCode).toBe(404);

    const boundary = "sop-ingest-cancel-boundary";
    const payload = [
      `--${boundary}`,
      'Content-Disposition: form-data; name="product_code"',
      "",
      "ZX-1149",
      `--${boundary}`,
      'Content-Disposition: form-data; name="bom_version"',
      "",
      "V1.01",
      `--${boundary}`,
      'Content-Disposition: form-data; name="stp"; filename="model.step"',
      "Content-Type: application/octet-stream",
      "",
      "synthetic step",
      `--${boundary}`,
      'Content-Disposition: form-data; name="routing"; filename="routing.csv"',
      "Content-Type: text/csv",
      "",
      "synthetic routing",
      `--${boundary}`,
      'Content-Disposition: form-data; name="bom"; filename="bom.xls"',
      "Content-Type: application/octet-stream",
      "",
      "synthetic bom",
      `--${boundary}--`,
      "",
    ].join("\r\n");
    const started = await app.inject({
      method: "POST",
      url: "/api/v1/ingest",
      headers: { ...headers, "content-type": `multipart/form-data; boundary=${boundary}` },
      payload,
    });
    expect(started.statusCode).toBe(200);
    const ingestId = started.json().ingest_id as string;
    const jsonDelete = await app.inject({
      method: "DELETE",
      url: `/api/v1/ingest/${ingestId}`,
      headers: { ...headers, "content-type": "application/json" },
    });
    expect(jsonDelete.statusCode).toBe(400);
    expect(jsonDelete.json().code).toBe("FST_ERR_CTP_EMPTY_JSON_BODY");

    const abortSpy = vi.spyOn(AbortController.prototype, "abort");

    const cancelled = await app.inject({ method: "DELETE", url: `/api/v1/ingest/${ingestId}`, headers });
    expect(cancelled.statusCode).toBe(200);
    expect(cancelled.json()).toEqual({ ingest_id: ingestId, state: "cancelled" });
    expect(abortSpy).toHaveBeenCalledTimes(1);

    const detail = await app.inject({ method: "GET", url: `/api/v1/ingest/${ingestId}`, headers });
    expect(detail.json().cancelled).toBe(true);
    const stages = detail.json().stages as Record<string, { state: string }>;
    expect(Object.values(stages).some((stage) => stage.state === "running")).toBe(false);
    const repeated = await app.inject({ method: "DELETE", url: `/api/v1/ingest/${ingestId}`, headers });
    expect(repeated.json()).toEqual({ ingest_id: ingestId, state: "cancelled" });
    expect(abortSpy).toHaveBeenCalledTimes(1);

    const assignCancelled = await app.inject({
      method: "POST",
      url: `/api/v1/ingest/${ingestId}/assign-materials`,
      headers,
      payload: { routing_steps: [] },
    });
    expect(assignCancelled.statusCode).toBe(409);
    expect(assignCancelled.json()).toEqual({ error: "INGEST_CANCELLED" });

    const confirmCancelled = await app.inject({
      method: "POST",
      url: `/api/v1/ingest/${ingestId}/confirm`,
      headers,
      payload: { job_id: "cancelled-job", routing_steps: [] },
    });
    expect(confirmCancelled.statusCode).toBe(409);
    expect(confirmCancelled.json()).toEqual({ error: "INGEST_CANCELLED" });

    abortSpy.mockRestore();
    await app.close();
  });
});


describe("routing text preprocessing", () => {
  it("does not create an LLM chunk for an empty sheet marker", () => {
    expect(splitRoutingText("# sheet: routing-empty\n")).toEqual([]);
  });

  it("keeps an escaped quoted multiline cell on one physical row across a chunk boundary", () => {
    const dataRows = Array.from({ length: 13 }, (_, index) => {
      const opCode = `A${String(index + 1).padStart(2, "0")}`;
      const content = index === 11 ? '"定位支架\\n复核螺钉"' : "常规作业";
      return `${opCode}\t装配\t${content}`;
    });
    const chunks = splitRoutingText(
      `# sheet: synthetic\nrouting title\n工序号\t工序名称\t作业内容\n${dataRows.join("\n")}`,
    );

    expect(chunks).toHaveLength(2);
    expect(chunks[0]?.rows.at(-1)).toBe('A12\t装配\t"定位支架\\n复核螺钉"');
    expect(chunks[1]?.rows).toEqual(["A13\t装配\t常规作业"]);
  });

  it("merges empty-code continuation rows within and across chunks before validation", () => {
    const step = (op_code: string, overrides: Record<string, unknown> = {}) => ({
      op_code,
      op_name: "装配",
      is_key: false,
      std: "",
      steps: ["安装支架"],
      materials: [],
      tools: [],
      mutual_checks: [],
      self_checks: [],
      notes: [],
      params: [],
      ...overrides,
    });
    const merged = mergeRoutingSteps([
      [
        step("A01"),
        step("", {
          steps: ["复核安装"],
          materials: [{ code: "P1", name: "螺钉", qty: 2 }],
          tools: [{ name: "电批", qty: 1 }],
        }),
      ],
      [step("", { steps: ["确认扭矩"] })],
    ]);

    expect(merged).toHaveLength(1);
    expect(merged[0]?.steps).toEqual(["安装支架", "复核安装", "确认扭矩"]);
    expect(merged[0]?.materials).toEqual([{ code: "P1", name: "螺钉", qty: 2 }]);
    expect(merged[0]?.tools).toEqual([{ name: "电批", qty: 1 }]);
    expect(
      mergeRoutingSteps([[step("A02"), { steps: ["复核扭矩"] }]])[0]?.steps,
    ).toEqual(["安装支架", "复核扭矩"]);
  });

  it("merges duplicate operation codes across chunks", () => {
    const step = (steps: string[]) => ({
      op_code: "A01",
      op_name: "装配",
      is_key: false,
      std: "",
      steps,
      materials: [],
      tools: [],
      mutual_checks: [],
      self_checks: [],
      notes: [],
      params: [],
    });

    expect(mergeRoutingSteps([[step(["安装支架"])], [step(["复核安装"])]]))
      .toMatchObject([{ op_code: "A01", steps: ["安装支架", "复核安装"] }]);
  });

  it("does not merge a leading continuation row across sheet boundaries", () => {
    const step = (op_code: string, steps: string[]) => ({
      op_code,
      op_name: "装配",
      is_key: false,
      std: "",
      steps,
      materials: [],
      tools: [],
      mutual_checks: [],
      self_checks: [],
      notes: [],
      params: [],
    });
    const sheets = splitRoutingText(
      "# sheet: first\nrouting title\n工序号\t工序名称\t作业内容\nA01\t装配\t安装支架\n" +
        "# sheet: second\nrouting title\n工序号\t工序名称\t作业内容\nB01\t装配\t复核安装",
    );
    const merged = mergeRoutingStepsBySheet([
      { sheetIndex: sheets[0]!.sheetIndex, rows: [step("A01", ["安装支架"])] },
      {
        sheetIndex: sheets[1]!.sheetIndex,
        rows: [step("", ["不应并入上一工作表"]), step("B01", ["复核安装"])],
      },
    ]);

    expect(sheets.map((chunk) => chunk.sheetIndex)).toEqual([0, 1]);
    expect(merged.map((entry) => entry.op_code)).toEqual(["A01", "B01"]);
    expect(merged[0]?.steps).toEqual(["安装支架"]);
  });

  it("validates leading continuation rows before accepting the chunk", () => {
    const invalidLeadingContinuation = {
      op_code: "",
      op_name: "装配",
      is_key: false,
      std: "",
      steps: 42,
      materials: [],
      tools: [],
      mutual_checks: [],
      self_checks: [],
      notes: [],
      params: [],
    };

    expect(() => parseChunkRows(JSON.stringify([invalidLeadingContinuation]))).toThrow();
  });

  it("validates a sparse leading continuation row containing only steps", () => {
    expect(parseChunkRows(JSON.stringify([{ steps: "复核焊点" }]))).toEqual([{ steps: "复核焊点" }]);
  });

  it("rejects a numbered operation that omits notes", () => {
    expect(() =>
      parseChunkRows(
        JSON.stringify([
          {
            op_code: "A01",
            op_name: "装配",
            is_key: false,
            std: "",
            steps: ["安装支架"],
            materials: [],
            tools: [],
            mutual_checks: [],
            self_checks: [],
            params: [],
          },
        ]),
      ),
    ).toThrow();
  });

  it("does not dispatch another routing chunk after cancellation", async () => {
    const rows = Array.from({ length: 13 }, (_, index) => `A${String(index + 1).padStart(2, "0")}\t装配\t常规作业`);
    const text = `# sheet: synthetic\nrouting title\n工序号\t工序名称\t作业内容\n${rows.join("\n")}`;
    expect(splitRoutingText(text)).toHaveLength(2);
    const controller = new AbortController();
    const resolveCandidates = vi.fn(async () => {
      controller.abort();
      return [];
    });

    await expect(
      parseRoutingText(text, path.join(os.tmpdir(), "sop-routing-aborted-test"), resolveCandidates, controller.signal),
    ).rejects.toMatchObject({ name: "AbortError" });
    expect(resolveCandidates).toHaveBeenCalledTimes(1);
  });

});
