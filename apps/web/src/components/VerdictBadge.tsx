import { CircleCheck, CircleDashed, CircleDot, CircleQuestionMark, MessageSquare, OctagonX, type LucideIcon } from "lucide-react";
import { Badge } from "@/components/ui/badge";
import type { SignGate } from "../model/SignGate";
import type { Verdict } from "../model/Verdict";
import { signGateLabels, verdictLabels } from "../lib/labels";

type Look = { tone: string; icon: LucideIcon };

const success = "bg-success-soft text-success";
const waiting = "bg-warning-soft text-warning";
const blocking = "bg-destructive-soft text-destructive";
const neutral = "bg-muted text-muted-foreground";

const verdictLooks: Record<Verdict, Look> = {
  pass: { tone: success, icon: CircleCheck },
  draft: { tone: waiting, icon: CircleDashed },
  blocked: { tone: blocking, icon: OctagonX },
  needsReview: { tone: waiting, icon: CircleQuestionMark },
};

const gateLooks: Record<SignGate, Look> = {
  ready: { tone: success, icon: CircleCheck },
  needsConfirmation: { tone: waiting, icon: CircleQuestionMark },
  draft: { tone: waiting, icon: CircleDashed },
  blocked: { tone: blocking, icon: OctagonX },
  unaudited: { tone: neutral, icon: CircleDot },
  openComments: { tone: waiting, icon: MessageSquare },
};

function LookBadge({ look, label }: { look: Look; label: string }) {
  const Icon = look.icon;
  return (
    <Badge variant="outline" className={look.tone}>
      <Icon data-icon="inline-start" />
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
