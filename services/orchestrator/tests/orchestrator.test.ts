import { describe, expect, it } from "vitest";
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
  ForbiddenToolError,
  MasterScheduler,
  buildSolidCraftMcpArgs,
  createIsolatedPiWorkerConfig,
} from "../src/pi_worker";
import { runPoseAndJigLoop } from "../src/pose_loop";
import { buildOrchestratorServer } from "../src/server";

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
    await app.close();
  });
});
