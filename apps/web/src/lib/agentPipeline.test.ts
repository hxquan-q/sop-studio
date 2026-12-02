import { describe, expect, it } from "vitest";
import type { BomRow, IngestDetail, JobDetail, MaterialAssignment, RoutingStep } from "./api";
import {
  STAGE_LABEL,
  STAGE_ORDER,
  STAGE_OWNER,
  buildSuggestions,
  currentStage,
  deriveStages,
  mergeAcceptedAssignments,
  type PipelineContext,
  type SuggestedAssignment,
} from "./agentPipeline";

function routingStep(
  opCode: string,
  materials: RoutingStep["materials"] = [],
): RoutingStep {
  return {
    op_code: opCode,
    op_name: `${opCode} 装配`,
    is_key: false,
    std: "",
    steps: [],
    materials,
    tools: [],
    mutual_checks: [],
    self_checks: [],
    notes: [],
    params: [],
  };
}

function bomRow(partCode: string, bomName: string, qty: number): BomRow {
  return { part_code: partCode, bom_name: bomName, qty, unit: "件", bom_sheet: "BOM" };
}

function ingest(overrides: Partial<IngestDetail> = {}): IngestDetail {
  return {
    ingest_id: "ingest-1",
    product_code: "ZX-1149",
    bom_version: "V1.01",
    stages: {
      bom: { state: "done" },
      routing: { state: "done" },
      model: { state: "done" },
    },
    bom_rows: [],
    routing_steps: [],
    has_backdrop: true,
    ...overrides,
  };
}

function job(
  overrides: Omit<Partial<JobDetail>, "operations"> & {
    operations?: Array<{
      generation?: NonNullable<JobDetail["operations"][number]["generation"]>;
      signoff?: { process_engineer?: string; quality_engineer?: string };
    }>;
  } = {},
): JobDetail {
  return {
    job_id: "ZX-1149-V1.01",
    product_code: "ZX-1149",
    bom_version: "V1.01",
    updated_at: "2026-01-01T00:00:00.000Z",
    has_backdrop: false,
    blockers: [],
    operations: [],
    audit: [],
    ...overrides,
  } as JobDetail;
}

function context(overrides: Partial<PipelineContext> = {}): PipelineContext {
  return {
    ingest: null,
    uploading: false,
    suggesting: false,
    suggestError: null,
    suggestions: null,
    confirming: false,
    job: null,
    generationStreaming: false,
    lastRelease: null,
    ...overrides,
  };
}

describe("agent pipeline suggestion helpers", () => {
  it("filters referenced materials and unknown operations, sums BOM quantities, and keeps the first assignment per code", () => {
    const assignments: MaterialAssignment[] = [
      { code: "SCREW", op_code: "OP10", reason: "固定支架" },
      { code: "SCREW", op_code: "OP20", reason: "后续装配" },
      { code: "REFERENCED", op_code: "OP10", reason: "已经引用" },
      { code: "UNKNOWN-OP", op_code: "OP99", reason: "工序不存在" },
      { code: "NOT-IN-BOM", op_code: "OP20", reason: "不在 BOM" },
    ];
    const rows = [bomRow("SCREW", "合成螺钉", 2), bomRow("SCREW", "第二行名称", 3), bomRow("REFERENCED", "已有件", 1)];
    const steps = [
      routingStep("OP10", [{ code: "REFERENCED", name: "已有件", qty: 1 }]),
      routingStep("OP20"),
    ];

    expect(buildSuggestions(assignments, rows, steps)).toEqual([
      {
        code: "SCREW",
        name: "合成螺钉",
        qty: 5,
        op_code: "OP10",
        reason: "固定支架",
        decision: "pending",
      },
    ]);
  });

  it("merges accepted assignments only, skips duplicates, and preserves the input routing", () => {
    const steps = [
      routingStep("OP10", [{ code: "EXISTING", name: "现有件", qty: 1 }]),
      routingStep("OP20"),
    ];
    const suggestions: SuggestedAssignment[] = [
      { code: "SCREW", name: "螺钉", qty: 2, op_code: "OP10", reason: "固定", decision: "accepted" },
      { code: "EXISTING", name: "现有件", qty: 1, op_code: "OP10", reason: "重复", decision: "accepted" },
      { code: "WASHER", name: "垫圈", qty: 1, op_code: "OP20", reason: "支撑", decision: "rejected" },
      { code: "OIL", name: "润滑油", qty: 1, op_code: "OP20", reason: "润滑", decision: "pending" },
    ];

    const merged = mergeAcceptedAssignments(steps, suggestions);

    expect(merged).toEqual([
      routingStep("OP10", [
        { code: "EXISTING", name: "现有件", qty: 1 },
        { code: "SCREW", name: "螺钉", qty: 2 },
      ]),
      routingStep("OP20"),
    ]);
    expect(merged).not.toBe(steps);
    expect(merged[0]).not.toBe(steps[0]);
    expect(steps[0]?.materials).toEqual([{ code: "EXISTING", name: "现有件", qty: 1 }]);
  });
});

describe("agent pipeline stage derivation", () => {
  it("defines the ordered stages, owners, and Chinese labels", () => {
    expect(STAGE_ORDER).toEqual([
      "import",
      "agent_parse",
      "agent_assign",
      "human_confirm",
      "agent_generate",
      "human_review",
      "release",
    ]);
    expect(STAGE_OWNER).toEqual({
      import: "human",
      agent_parse: "agent",
      agent_assign: "agent",
      human_confirm: "human",
      agent_generate: "agent",
      human_review: "human",
      release: "human",
    });
    expect(STAGE_LABEL).toEqual({
      import: "导入",
      agent_parse: "Agent 解析",
      agent_assign: "Agent 物料匹配",
      human_confirm: "人工确认工艺",
      agent_generate: "Agent 逐工序生成",
      human_review: "人工逐工序验收",
      release: "人工放行",
    });
  });

  it("derives import, parse, assignment, confirmation, and generation transitions", () => {
    expect(deriveStages(context()).import.state).toBe("pending");
    expect(deriveStages(context({ uploading: true })).import.state).toBe("running");

    const parsing = ingest({ stages: { bom: { state: "running" }, routing: { state: "running" }, model: { state: "running" } } });
    expect(deriveStages(context({ ingest: parsing })).agent_parse.state).toBe("running");

    const parsed = ingest();
    expect(deriveStages(context({ ingest: parsed })).agent_parse.state).toBe("done");
    expect(deriveStages(context({ ingest: parsed })).agent_assign.state).toBe("pending");
    expect(deriveStages(context({ ingest: parsed, suggesting: true })).agent_assign.state).toBe("running");
    expect(deriveStages(context({ ingest: parsed, suggestError: "AGENT_UNAVAILABLE" })).agent_assign).toEqual({
      state: "failed",
      error: "AGENT_UNAVAILABLE",
    });
    expect(deriveStages(context({ ingest: parsed, suggestions: [] })).human_confirm.state).toBe("awaiting_human");
    expect(deriveStages(context({ ingest: parsed, suggestions: [], confirming: true })).human_confirm.state).toBe("running");
    expect(deriveStages(context({ ingest: parsed, suggestions: [], job: job() })).human_confirm.state).toBe("done");

    expect(
      deriveStages(
        context({
          job: job({ operations: [{ generation: { state: "queued" } }] }),
        }),
      ).agent_generate.state,
    ).toBe("running");
    expect(
      deriveStages(
        context({
          generationStreaming: true,
          job: job(),
        }),
      ).agent_generate.state,
    ).toBe("running");
  });

  it("keeps a failed batch at generation until the failed operation is recovered", () => {
    const signoff = { process_engineer: "PE", quality_engineer: "QE" };
    const failed = { generation: { state: "failed" as const, error: "AGENT_TIMEOUT" }, signoff };
    const done = { generation: { state: "done" as const }, signoff };
    const failedJob = job({ operations: [done, failed] });
    const stalled = deriveStages(context({ job: failedJob }));
    expect(currentStage(stalled)).toBe("agent_generate");
    expect(stalled.agent_generate).toEqual({ state: "failed", error: "AGENT_TIMEOUT" });
    expect(stalled.human_review.state).toBe("pending");
    expect(stalled.release.state).toBe("pending");
    const previouslyReleased = deriveStages(context({
      job: failedJob,
      lastRelease: { status: "released", package: { job_id: failedJob.job_id } },
    }));
    expect(previouslyReleased.release.state).toBe("pending");

    const retrying = deriveStages(context({
      job: job({ operations: [failed, { generation: { state: "queued" } }] }),
    }));
    expect(retrying.agent_generate.state).toBe("running");
    expect(retrying.human_review.state).toBe("pending");

    const recovered = deriveStages(context({
      job: job({ operations: [done, { generation: { state: "skipped" } }], blockers: ["OP20 未签署"] }),
    }));
    expect(recovered.agent_generate.state).toBe("done");
    expect(currentStage(recovered)).toBe("human_review");
  });

  it("distinguishes BOM/routing failures from model failures", () => {
    const failedRouting = ingest({
      stages: {
        bom: { state: "done" },
        routing: { state: "error", error: "ROUTING_PARSE_FAILED" },
        model: { state: "done" },
      },
    });
    expect(deriveStages(context({ ingest: failedRouting })).agent_parse).toEqual({
      state: "failed",
      error: "ROUTING_PARSE_FAILED",
    });

    const failedModel = ingest({
      stages: {
        bom: { state: "done" },
        routing: { state: "done" },
        model: { state: "error", error: "MODEL_FAILED" },
      },
    });
    expect(deriveStages(context({ ingest: failedModel })).agent_parse.state).toBe("done");
  });

  it("treats earlier stages as done when an existing job is loaded without ingest context", () => {
    const stages = deriveStages(context({ job: job() }));
    expect(stages.import.state).toBe("done");
    expect(stages.agent_parse.state).toBe("done");
    expect(stages.agent_assign.state).toBe("done");
    expect(stages.human_confirm.state).toBe("done");
    expect(stages.agent_generate.state).toBe("done");
    expect(stages.human_review.state).toBe("done");
    expect(stages.release.state).toBe("awaiting_human");
  });

  it("waits for an empty blocker list before review completes and release awaits a human", () => {
    const blockedJob = job({ blockers: ["OP10 质量标记未清除"] });
    const waiting = deriveStages(context({ job: blockedJob }));
    expect(waiting.agent_generate.state).toBe("done");
    expect(waiting.human_review.state).toBe("awaiting_human");
    expect(waiting.release.state).toBe("pending");

    const cleared = deriveStages(context({ job: job() }));
    expect(cleared.human_review.state).toBe("done");
    expect(cleared.release.state).toBe("awaiting_human");
    expect(deriveStages(context({ job: job(), lastRelease: { status: "blocked" } })).release.state).toBe(
      "awaiting_human",
    );
    expect(
      deriveStages(
        context({
          job: job(),
          lastRelease: { status: "released", package: { job_id: "ZX-1149-V1.01" } },
        }),
      ).release.state,
    ).toBe("done");
  });

  it("shows the released workbook for its job even if cached blockers remain", () => {
    const blockedJob = job({ blockers: ["stale cached blocker"] });
    const released = deriveStages(
      context({
        job: blockedJob,
        lastRelease: { status: "released", package: { job_id: blockedJob.job_id } },
      }),
    );
    expect(released.human_review.state).toBe("done");
    expect(released.release.state).toBe("done");

    const otherJobRelease = deriveStages(
      context({
        job: blockedJob,
        lastRelease: { status: "released", package: { job_id: "OTHER-JOB" } },
      }),
    );
    expect(otherJobRelease.human_review.state).toBe("awaiting_human");
    expect(otherJobRelease.release.state).toBe("pending");
  });

  it("requires every operation to have both engineer signoffs before review completes", () => {
    const unsigned = job({ operations: [{ signoff: { process_engineer: "张工" } }] });
    const waiting = deriveStages(context({ job: unsigned }));
    expect(waiting.human_review.state).toBe("awaiting_human");
    expect(waiting.release.state).toBe("pending");

    const signed = job({
      operations: [{ signoff: { process_engineer: "张工", quality_engineer: "李工" } }],
    });
    const ready = deriveStages(context({ job: signed }));
    expect(ready.human_review.state).toBe("done");
    expect(ready.release.state).toBe("awaiting_human");
  });

  it("returns the first stage that is not complete", () => {
    const stages = deriveStages(
      context({
        ingest: ingest(),
        suggestions: [],
        job: job({ blockers: ["检查项待处理"] }),
      }),
    );
    expect(currentStage(stages)).toBe("human_review");
    expect(currentStage(deriveStages(context()))).toBe("import");
  });
});
