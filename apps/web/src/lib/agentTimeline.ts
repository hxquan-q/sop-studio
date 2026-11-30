import type { JobDetail } from "./api";
import { currentStage, deriveStages, type PipelineContext, type StageId } from "./agentPipeline";

export interface TranscriptEntry {
  id: string;
  role: "user" | "agent";
  text: string;
  afterItemId: string;
  at: string;
}

export type TimelineKind =
  | "welcome"
  | "import_card"
  | "parse"
  | "assign_card"
  | "generate_op"
  | "review_card"
  | "release_card"
  | "text";

export interface TimelineItem {
  id: string;
  role: "agent" | "user";
  kind: TimelineKind;
  at?: string;
}

export interface TimelineContext extends PipelineContext {
  ingestId?: string | null;
  transcript: TranscriptEntry[];
  drafts: Record<string, string>;
  chatStream: { opCode: string; text: string } | null;
}

function isGenerating(state: string | undefined) {
  return state === "queued" || state === "running";
}

export function canReleaseAtStage(stage: StageId): boolean {
  return stage === "release";
}

function generationItems(job: JobDetail) {
  return job.operations.map((operation) => ({
    id: `generate:${operation.slice.op_code}`,
    role: "agent" as const,
    kind: "generate_op" as const,
  }));
}

function reviewItems(job: JobDetail) {
  return job.operations
    .filter((operation) => !isGenerating(operation.generation?.state))
    .map((operation) => ({
      id: `review:${operation.slice.op_code}`,
      role: "agent" as const,
      kind: "review_card" as const,
    }));
}

export function buildTimeline(ctx: TimelineContext): TimelineItem[] {
  const items: TimelineItem[] = [{ id: "welcome", role: "agent", kind: "welcome" }];
  const hasIngest = Boolean(ctx.ingestId || ctx.ingest);
  const jobLoaded = ctx.job !== null;

  if (!hasIngest && !jobLoaded) items.push({ id: "import_card", role: "agent", kind: "import_card" });
  if (hasIngest) items.push({ id: "parse", role: "agent", kind: "parse" });
  if (ctx.suggestions !== null || ctx.suggesting || ctx.suggestError) {
    items.push({ id: "assign_card", role: "agent", kind: "assign_card" });
  }
  if (ctx.job) {
    items.push(...generationItems(ctx.job), ...reviewItems(ctx.job));
    const activeStage = currentStage(deriveStages(ctx));
    if (activeStage === "human_review" || canReleaseAtStage(activeStage)) {
      items.push({ id: "release_card", role: "agent", kind: "release_card" });
    }
  }

  const availableIds = new Set(items.map((item) => item.id));
  const entriesByAnchor = new Map<string, TranscriptEntry[]>();
  for (const entry of ctx.transcript) {
    const anchor = availableIds.has(entry.afterItemId) ? entry.afterItemId : "welcome";
    const entries = entriesByAnchor.get(anchor) ?? [];
    entries.push(entry);
    entriesByAnchor.set(anchor, entries);
  }

  return items.flatMap((item) => [
    item,
    ...(entriesByAnchor.get(item.id) ?? []).map((entry) => ({
      id: entry.id,
      role: entry.role,
      kind: "text" as const,
      at: entry.at,
    })),
  ]);
}
