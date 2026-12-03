import { Badge } from "@raystack/apsara";
import { BadgeCheck, CircleDashed, CircleQuestionMark, Eye, GitMerge, LoaderCircle, OctagonX, type LucideIcon } from "lucide-react";
import type { ComponentProps } from "react";
import type { WorkState } from "../model/WorkState";
import { stateLabels, type StateKind } from "../lib/labels";

type BadgeVariant = NonNullable<ComponentProps<typeof Badge>["variant"]>;

const variants: Record<StateKind, BadgeVariant> = {
  generating: "accent",
  failed: "danger",
  conflict: "danger",
  needsConfirmation: "warning",
  readyForReview: "accent",
  signed: "success",
  draft: "neutral",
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
    <Badge variant={variants[state.kind]} size="small" icon={<Icon size={12} strokeWidth={2.2} />}>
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
