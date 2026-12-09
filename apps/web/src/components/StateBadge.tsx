import { BadgeCheck, CircleDashed, CircleQuestionMark, Eye, GitMerge, LoaderCircle, OctagonX, type LucideIcon } from "lucide-react";
import { Badge } from "@/components/ui/badge";
import type { WorkState } from "../model/WorkState";
import { stateLabels, type StateKind } from "../lib/labels";

const tones: Record<StateKind, string> = {
  generating: "bg-primary-soft text-primary",
  failed: "bg-destructive-soft text-destructive",
  conflict: "bg-conflict-soft text-conflict",
  needsConfirmation: "bg-warning-soft text-warning",
  readyForReview: "bg-review-soft text-review",
  signed: "bg-success-soft text-success",
  draft: "bg-muted text-muted-foreground",
};

export const stateIcons: Record<StateKind, LucideIcon> = {
  generating: LoaderCircle,
  failed: OctagonX,
  conflict: GitMerge,
  needsConfirmation: CircleQuestionMark,
  readyForReview: Eye,
  signed: BadgeCheck,
  draft: CircleDashed,
};

export function StateBadge({ state }: { state: WorkState }) {
  const Icon = stateIcons[state.kind];
  return (
    <Badge variant="outline" className={tones[state.kind]}>
      <Icon data-icon="inline-start" />
      {stateLabels[state.kind]}
    </Badge>
  );
}

/** 与状态一同显示的一行摘要。 */
export function stateSummary(state: WorkState): string {
  switch (state.kind) {
    case "generating":
      return `${state.step} ${state.done}/${state.total}`;
    case "failed":
      return state.reason;
    case "conflict":
    case "needsConfirmation": {
      const [first] = state.findings;
      if (!first) return "";
      return state.findings.length > 1 ? `${first.message} 等 ${state.findings.length} 条` : first.message;
    }
    case "signed":
      return `修订 ${state.revision}`;
    default:
      return "";
  }
}
