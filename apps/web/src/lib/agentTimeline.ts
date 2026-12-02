import type { JobDetail } from "./api";
import type { AgentRunTurn } from "./agentRun";
import { currentStage, deriveStages, hasReleasedPackage, type PipelineContext, type StageId } from "./agentPipeline";

export interface TranscriptEntry {
  id: string;
  role: "user" | "agent";
  text: string;
  afterItemId: string;
  at: string;
  tag?: "sign";
}

export type TimelineKind =
  | "welcome"
  | "import_card"
  | "parse"
  | "assign_card"
  | "generate_batch"
  | "review_board"
  | "release_card"
  | "sign_summary"
  | "text"
  | "agent_run";

export interface TimelineItem {
  id: string;
  role: "agent" | "user";
  kind: TimelineKind;
  at?: string;
  signOps?: string[];
  agentTurn?: AgentRunTurn;
}

export interface TimelineContext extends PipelineContext {
  ingestId?: string | null;
  transcript: TranscriptEntry[];
  agentTurns?: AgentRunTurn[];
  drafts: Record<string, string>;
  chatStream: { opCode: string; text: string } | null;
}

export function canReleaseAtStage(stage: StageId): boolean {
  return stage === "release";
}

function generationItems(job: JobDetail) {
  return job.operations.length > 0
    ? [{ id: "generate_batch", role: "agent" as const, kind: "generate_batch" as const }]
    : [];
}

function reviewItems(job: JobDetail) {
  return job.operations.length > 0
    ? [{ id: "review_board", role: "agent" as const, kind: "review_board" as const }]
    : [];
}

function transcriptTimelineItems(entries: TranscriptEntry[]): Array<{
  item: TimelineItem;
  afterItemId: string;
}> {
  const result: Array<{ item: TimelineItem; afterItemId: string }> = [];

  for (let index = 0; index < entries.length;) {
    const entry = entries[index]!;
    if (entry.tag !== "sign") {
      result.push({
        item: { id: entry.id, role: entry.role, kind: "text", at: entry.at },
        afterItemId: entry.afterItemId,
      });
      index += 1;
      continue;
    }

    const group: TranscriptEntry[] = [];
    while (index < entries.length && entries[index]?.tag === "sign") {
      group.push(entries[index]!);
      index += 1;
    }

    const completedOps = [...new Set(group.flatMap((item) => {
      if (item.role !== "agent") return [];
      const match = /已签署\s+([^\s，。；]+)/u.exec(item.text);
      return match ? [match[1]!] : [];
    }))];

    if (completedOps.length > 0) {
      result.push({
        item: {
          id: `sign_summary:${group[0]!.id}`,
          role: "agent",
          kind: "sign_summary",
          at: group.at(-1)?.at,
          signOps: completedOps,
        },
        afterItemId: group[0]!.afterItemId,
      });
      continue;
    }

    result.push(...group.map((item) => ({
      item: { id: item.id, role: item.role, kind: "text" as const, at: item.at },
      afterItemId: item.afterItemId,
    })));
  }

  return result;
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
    if (activeStage === "human_review" || canReleaseAtStage(activeStage) || hasReleasedPackage(ctx)) {
      items.push({ id: "release_card", role: "agent", kind: "release_card" });
    }
  }

  const availableIds = new Set(items.map((item) => item.id));
  const dynamicEntries: Array<{ item: TimelineItem; afterItemId: string; order: string }> =
    transcriptTimelineItems(ctx.transcript).map((entry) => ({
    ...entry,
    order: entry.item.at ?? "",
  }));
  for (const turn of ctx.agentTurns ?? []) {
    dynamicEntries.push({
      item: {
        id: turn.id,
        role: turn.role === "user" ? "user" : "agent",
        kind: "agent_run" as const,
        at: turn.at,
        agentTurn: turn,
      },
      afterItemId: turn.afterItemId ?? "welcome",
      order: turn.at ?? "",
    });
  }
  dynamicEntries.sort((a, b) => a.order.localeCompare(b.order));
  const entriesByAnchor = new Map<string, TimelineItem[]>();
  for (const entry of dynamicEntries) {
    const anchor = availableIds.has(entry.afterItemId) ? entry.afterItemId : "welcome";
    const anchored = entriesByAnchor.get(anchor) ?? [];
    anchored.push(entry.item);
    entriesByAnchor.set(anchor, anchored);
  }

  return items.flatMap((item) => [
    item,
    ...(entriesByAnchor.get(item.id) ?? []),
  ]);
}
