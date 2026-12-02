import { describe, expect, it } from "vitest";
import type { IngestDetail, JobDetail, StoredOperationState } from "./api";
import type { PipelineContext } from "./agentPipeline";
import { buildTimeline, canReleaseAtStage, type TimelineContext } from "./agentTimeline";

function ingest(state: "running" | "done" = "done"): IngestDetail {
  return {
    ingest_id: "ingest-1",
    product_code: "ZX-1149",
    bom_version: "V1.01",
    stages: {
      bom: { state },
      routing: { state },
      model: { state },
    },
    bom_rows: [],
    routing_steps: [],
    has_backdrop: false,
  };
}

function operation(
  opCode: string,
  state: "queued" | "running" | "done" | "failed" | "skipped",
): StoredOperationState {
  return {
    slice: {
      op_code: opCode,
      sheet_name: opCode,
      is_critical_star: false,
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
      instructions_text: `${opCode} instructions`,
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
    author: "agent",
    generation: { state },
    chat: [],
  };
}

function job(operations: StoredOperationState[], blockers: string[] = []): JobDetail {
  return {
    job_id: "ZX-1149-V1.01",
    product_code: "ZX-1149",
    bom_version: "V1.01",
    updated_at: "2026-01-01T00:00:00.000Z",
    has_backdrop: false,
    blockers,
    operations,
    audit: [],
  };
}

function context(overrides: Partial<TimelineContext> = {}): TimelineContext {
  const base: PipelineContext = {
    ingest: null,
    uploading: false,
    suggesting: false,
    suggestError: null,
    suggestions: null,
    confirming: false,
    job: null,
    generationStreaming: false,
    lastRelease: null,
  };
  return {
    ...base,
    ingestId: null,
    transcript: [],
    drafts: {},
    chatStream: null,
    ...overrides,
  };
}

describe("buildTimeline", () => {
  it("starts with the welcome and import card while no ingest exists", () => {
    expect(buildTimeline(context()).map(({ id, kind }) => [id, kind])).toEqual([
      ["welcome", "welcome"],
      ["import_card", "import_card"],
    ]);
  });

  it("shows parse before assignment, and assignment only when suggestions exist or are running", () => {
    const parsing = buildTimeline(context({ ingestId: "ingest-1", ingest: ingest("running") }));
    expect(parsing.map((item) => item.kind)).toEqual(["welcome", "parse"]);

    const suggesting = buildTimeline(
      context({ ingestId: "ingest-1", ingest: ingest(), suggesting: true }),
    );
    expect(suggesting.map((item) => item.kind)).toEqual(["welcome", "parse", "assign_card"]);

    const assigned = buildTimeline(
      context({ ingestId: "ingest-1", ingest: ingest(), suggestions: [] }),
    );
    expect(assigned.map((item) => item.kind)).toEqual(["welcome", "parse", "assign_card"]);

    const failedSuggestion = buildTimeline(
      context({ ingestId: "ingest-1", ingest: ingest(), suggestError: "Agent unavailable" }),
    );
    expect(failedSuggestion.map((item) => item.kind)).toEqual(["welcome", "parse", "assign_card"]);
  });

  it("shows one generation batch and one review board and keeps release visible during review", () => {
    const partiallyGenerated = buildTimeline(
      context({
        job: job([operation("OP10", "running"), operation("OP20", "done")], ["阻塞"]),
      }),
    );
    expect(partiallyGenerated.map((item) => item.id)).toEqual([
      "welcome",
      "generate_batch",
      "review_board",
    ]);

    const failedJob = job([operation("OP10", "done"), operation("OP20", "failed")], ["OP20: agent generation failed"]);
    const failed = buildTimeline(context({ job: failedJob }));
    expect(failed.map((item) => item.id)).toEqual(["welcome", "generate_batch", "review_board"]);
    const previouslyReleased = buildTimeline(context({
      job: failedJob,
      lastRelease: { status: "released", package: { job_id: failedJob.job_id } },
    }));
    expect(previouslyReleased.map((item) => item.id)).toContain("release_card");

    const readyForReview = buildTimeline(
      context({
        job: job([operation("OP10", "done"), operation("OP20", "done")], ["阻塞"]),
      }),
    );
    expect(readyForReview.map((item) => item.id)).toEqual([
      "welcome",
      "generate_batch",
      "review_board",
      "release_card",
    ]);

    const readyForRelease = buildTimeline(
      context({
        job: job([
          { ...operation("OP10", "done"), signoff: { process_engineer: "PE", quality_engineer: "QE", signed_at: "now" } },
          { ...operation("OP20", "done"), signoff: { process_engineer: "PE", quality_engineer: "QE", signed_at: "now" } },
        ]),
      }),
    );
    expect(readyForRelease.map((item) => item.id)).toContain("release_card");
  });

  it("enables the release action only when the active stage is release", () => {
    expect(canReleaseAtStage("human_review")).toBe(false);
    expect(canReleaseAtStage("release")).toBe(true);
  });

  it("interleaves transcript entries after their stage anchor in insertion order", () => {
    const items = buildTimeline(
      context({
        ingestId: "ingest-1",
        ingest: ingest(),
        suggestions: [],
        transcript: [
          { id: "t1", role: "user", text: "全部采纳", afterItemId: "assign_card", at: "2026-01-01T00:00:00.000Z" },
          { id: "t2", role: "agent", text: "已全部采纳", afterItemId: "assign_card", at: "2026-01-01T00:00:01.000Z" },
        ],
      }),
    );
    const assignmentIndex = items.findIndex((item) => item.id === "assign_card");
    expect(items.slice(assignmentIndex, assignmentIndex + 3).map((item) => item.id)).toEqual([
      "assign_card",
      "t1",
      "t2",
    ]);
    expect(items.slice(assignmentIndex + 1).map((item) => item.role)).toEqual(["user", "agent"]);
  });

  it("interleaves Agent run turns after their send-time anchor", () => {
    const items = buildTimeline(
      context({
        agentTurns: [
          {
            id: "run-user",
            role: "user",
            status: "done",
            parts: [{ kind: "text", text: "A06 做什么？" }],
            at: "2026-01-01T00:00:00.000Z",
            afterItemId: "import_card",
          },
          {
            id: "run-assistant",
            role: "assistant",
            status: "done",
            parts: [{ kind: "text", text: "已查询工序。" }],
            at: "2026-01-01T00:00:01.000Z",
            afterItemId: "import_card",
          },
        ],
      }),
    );
    const importIndex = items.findIndex((item) => item.id === "import_card");
    expect(items.slice(importIndex, importIndex + 3).map((item) => item.id)).toEqual([
      "import_card",
      "run-user",
      "run-assistant",
    ]);
    expect(items[importIndex + 2]?.agentTurn?.parts[0]).toEqual({ kind: "text", text: "已查询工序。" });
  });

  it("folds consecutive successful sign transcript entries into a summary item", () => {
    const items = buildTimeline(
      context({
        job: job([operation("OP10", "done"), operation("OP20", "done")]),
        transcript: [
          { id: "sign-user-1", role: "user", text: "签署 OP10", afterItemId: "review_board", at: "2026-01-01T00:00:00.000Z", tag: "sign" },
          { id: "sign-agent-1", role: "agent", text: "已签署 OP10。", afterItemId: "review_board", at: "2026-01-01T00:00:01.000Z", tag: "sign" },
          { id: "sign-user-2", role: "user", text: "签署 OP20", afterItemId: "review_board", at: "2026-01-01T00:00:02.000Z", tag: "sign" },
          { id: "sign-agent-2", role: "agent", text: "已签署 OP20。", afterItemId: "review_board", at: "2026-01-01T00:00:03.000Z", tag: "sign" },
        ],
      }),
    );
    const summary = items.find((item) => item.kind === "sign_summary");
    expect(summary).toMatchObject({
      id: "sign_summary:sign-user-1",
      role: "agent",
      signOps: ["OP10", "OP20"],
    });
    expect(items.some((item) => item.id === "sign-user-1" || item.id === "sign-agent-2")).toBe(false);
  });

  it("keeps a failed sign attempt as ordinary transcript text", () => {
    const items = buildTimeline(
      context({
        job: job([operation("OP10", "done")]),
        transcript: [
          { id: "sign-user", role: "user", text: "签署 OP10", afterItemId: "review_board", at: "2026-01-01T00:00:00.000Z", tag: "sign" },
          { id: "sign-error", role: "agent", text: "请先填写 PE 和 QE 签署人", afterItemId: "review_board", at: "2026-01-01T00:00:01.000Z" },
        ],
      }),
    );
    expect(items.find((item) => item.id === "sign-user")?.kind).toBe("text");
    expect(items.some((item) => item.kind === "sign_summary")).toBe(false);
  });

  it("keeps transcript visible when its original import card has advanced", () => {
    const items = buildTimeline(
      context({
        ingestId: "ingest-1",
        ingest: ingest("running"),
        transcript: [
          { id: "t1", role: "user", text: "开始", afterItemId: "import_card", at: "2026-01-01T00:00:00.000Z" },
        ],
      }),
    );
    expect(items.map((item) => item.id)).toEqual(["welcome", "t1", "parse"]);
  });
});
