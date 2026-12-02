import type { BomRow, IngestDetail, JobDetail, MaterialAssignment, RoutingStep } from "./api";

export type StageId =
  | "import"
  | "agent_parse"
  | "agent_assign"
  | "human_confirm"
  | "agent_generate"
  | "human_review"
  | "release";

export const STAGE_ORDER: StageId[] = [
  "import",
  "agent_parse",
  "agent_assign",
  "human_confirm",
  "agent_generate",
  "human_review",
  "release",
];

export const STAGE_OWNER: Record<StageId, "agent" | "human"> = {
  import: "human",
  agent_parse: "agent",
  agent_assign: "agent",
  human_confirm: "human",
  agent_generate: "agent",
  human_review: "human",
  release: "human",
};

export const STAGE_LABEL: Record<StageId, string> = {
  import: "导入",
  agent_parse: "Agent 解析",
  agent_assign: "Agent 物料匹配",
  human_confirm: "人工确认工艺",
  agent_generate: "Agent 逐工序生成",
  human_review: "人工逐工序验收",
  release: "人工放行",
};

export interface StageStatus {
  state: "pending" | "running" | "awaiting_human" | "done" | "failed";
  error?: string;
}

export type AssignmentDecision = "pending" | "accepted" | "rejected";

export interface SuggestedAssignment {
  code: string;
  name: string;
  qty: number;
  op_code: string;
  reason: string;
  decision: AssignmentDecision;
}

export interface PipelineContext {
  ingestId?: string | null;
  ingest: IngestDetail | null;
  uploading: boolean;
  suggesting: boolean;
  suggestError: string | null;
  suggestions: SuggestedAssignment[] | null;
  confirming: boolean;
  job: JobDetail | null;
  generationStreaming: boolean;
  lastRelease: { status: "released"; package: { job_id: string } } | { status: "blocked" } | null;
}

export function buildSuggestions(
  assignments: MaterialAssignment[],
  bomRows: BomRow[],
  steps: RoutingStep[],
): SuggestedAssignment[] {
  const bomByCode = new Map<string, { code: string; name: string; qty: number }>();
  for (const row of bomRows) {
    const code = row.part_code.trim();
    if (!code) continue;
    const previous = bomByCode.get(code);
    if (previous) {
      previous.qty += row.qty;
    } else {
      bomByCode.set(code, { code, name: row.bom_name, qty: row.qty });
    }
  }

  const existingCodes = new Set(steps.flatMap((step) => step.materials.map((material) => material.code.trim())));
  const opCodes = new Map(steps.map((step) => [step.op_code.trim(), step.op_code]));
  const seen = new Set<string>();
  const suggestions: SuggestedAssignment[] = [];

  for (const assignment of assignments) {
    const code = assignment.code.trim();
    const opCode = assignment.op_code.trim();
    const row = bomByCode.get(code);
    const canonicalOpCode = opCodes.get(opCode);
    if (!code || !row || !canonicalOpCode || existingCodes.has(code) || seen.has(code)) continue;

    seen.add(code);
    suggestions.push({
      code: row.code,
      name: row.name,
      qty: row.qty,
      op_code: canonicalOpCode,
      reason: assignment.reason,
      decision: "pending",
    });
  }

  return suggestions;
}

export function mergeAcceptedAssignments(steps: RoutingStep[], suggestions: SuggestedAssignment[]): RoutingStep[] {
  return steps.map((step) => {
    const accepted = suggestions.filter(
      (suggestion) =>
        suggestion.decision === "accepted" &&
        suggestion.op_code === step.op_code &&
        !step.materials.some((material) => material.code === suggestion.code),
    );
    if (accepted.length === 0) return step;

    const materials = [...step.materials];
    for (const suggestion of accepted) {
      if (materials.some((material) => material.code === suggestion.code)) continue;
      materials.push({ code: suggestion.code, name: suggestion.name, qty: suggestion.qty });
    }
    return { ...step, materials };
  });
}

function failedParse(ingest: IngestDetail): StageStatus | null {
  for (const key of ["bom", "routing"] as const) {
    const stage = ingest.stages[key];
    if (stage.state === "error") {
      return { state: "failed", error: stage.error ?? `${key === "bom" ? "BOM" : "工艺路线"}解析失败` };
    }
  }
  return null;
}

export function hasReleasedPackage({ job, lastRelease }: Pick<PipelineContext, "job" | "lastRelease">): boolean {
  return lastRelease?.status === "released" && lastRelease.package.job_id === job?.job_id;
}

export function deriveStages(ctx: PipelineContext): Record<StageId, StageStatus> {
  const jobLoaded = ctx.job !== null;
  const ingestId = ctx.ingestId ?? null;
  const ingest = ctx.ingest;
  const parseFailure = ingest ? failedParse(ingest) : null;
  const parseRunning =
    (ingestId !== null && ingest === null) ||
    (ingest !== null &&
      (ingest.stages.bom.state === "running" || ingest.stages.routing.state === "running"));
  const parseDone =
    ingest !== null && ingest.stages.bom.state === "done" && ingest.stages.routing.state === "done";
  const generationRunning =
    ctx.generationStreaming ||
    (ctx.job?.operations.some(
      (operation) =>
        operation.generation?.state === "queued" || operation.generation?.state === "running",
    ) ??
      false);
  const failedGeneration = ctx.job?.operations.find(
    (operation) => operation.generation?.state === "failed",
  )?.generation;
  const generationStage: StageStatus = generationRunning
    ? { state: "running" }
    : failedGeneration
      ? { state: "failed", error: failedGeneration.error }
      : { state: jobLoaded ? "done" : "pending" };
  const assignmentStage: StageStatus =
    jobLoaded && !ingest
      ? { state: "done" }
      : ctx.suggesting
        ? { state: "running" }
        : ctx.suggestError
          ? { state: "failed", error: ctx.suggestError }
          : ctx.suggestions !== null
            ? { state: "done" }
            : { state: "pending" };
  const released = hasReleasedPackage(ctx);
  const reviewComplete =
    generationStage.state === "done" &&
    (released ||
      (ctx.job?.blockers.length === 0 &&
        ctx.job.operations.every(
          (operation) => Boolean(operation.signoff?.process_engineer && operation.signoff.quality_engineer),
        )));

  const stages: Record<StageId, StageStatus> = {
    import: ctx.uploading
      ? { state: "running" }
      : ingestId || ingest || jobLoaded
        ? { state: "done" }
        : { state: "pending" },
    agent_parse: jobLoaded && !ingest && !ingestId
      ? { state: "done" }
      : parseFailure ??
        (parseRunning
          ? { state: "running" }
          : parseDone
            ? { state: "done" }
            : { state: "pending" }),
    agent_assign: assignmentStage,
    human_confirm: jobLoaded
      ? { state: "done" }
      : ctx.confirming
        ? { state: "running" }
        : assignmentStage.state === "done"
          ? { state: "awaiting_human" }
          : { state: "pending" },
    agent_generate: generationStage,
    human_review: generationStage.state !== "done"
      ? { state: "pending" }
      : reviewComplete
        ? { state: "done" }
        : { state: "awaiting_human" },
    release: !reviewComplete
      ? { state: "pending" }
      : released
        ? { state: "done" }
        : { state: "awaiting_human" },
  };

  return stages;
}

export function currentStage(stages: Record<StageId, StageStatus>): StageId {
  return STAGE_ORDER.find((stage) => stages[stage].state !== "done") ?? "release";
}
