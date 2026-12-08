import { Badge } from "@raystack/apsara";
import { CircleCheck, CircleDashed, CircleDot, CircleQuestionMark, MessageSquare, OctagonX, type LucideIcon } from "lucide-react";
import type { ComponentProps } from "react";
import type { SignGate } from "../model/SignGate";
import type { Verdict } from "../model/Verdict";
import { signGateLabels, verdictLabels } from "../lib/labels";

type BadgeVariant = NonNullable<ComponentProps<typeof Badge>["variant"]>;
type Look = { variant: BadgeVariant; icon: LucideIcon };

const verdictLooks: Record<Verdict, Look> = {
  pass: { variant: "success", icon: CircleCheck },
  draft: { variant: "neutral", icon: CircleDashed },
  blocked: { variant: "danger", icon: OctagonX },
  needsReview: { variant: "warning", icon: CircleQuestionMark },
};

const gateLooks: Record<SignGate, Look> = {
  ready: { variant: "success", icon: CircleCheck },
  needsConfirmation: { variant: "warning", icon: CircleQuestionMark },
  draft: { variant: "neutral", icon: CircleDashed },
  blocked: { variant: "danger", icon: OctagonX },
  unaudited: { variant: "neutral", icon: CircleDot },
  openComments: { variant: "warning", icon: MessageSquare },
};

function LookBadge({ look, label }: { look: Look; label: string }) {
  const Icon = look.icon;
  return (
    <Badge variant={look.variant} size="small" icon={<Icon size={12} strokeWidth={2.2} />}>
      {label}
    </Badge>
  );
}

export function VerdictBadge({ verdict }: { verdict: Verdict }) {
  return <LookBadge look={verdictLooks[verdict]} label={verdictLabels[verdict]} />;
}

export function GateBadge({ gate }: { gate: SignGate }) {
  return <LookBadge look={gateLooks[gate]} label={signGateLabels[gate]} />;
}
