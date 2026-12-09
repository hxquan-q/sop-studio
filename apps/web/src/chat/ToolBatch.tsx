import { CircleMinus, LoaderCircle, OctagonX, Wrench } from "lucide-react";
import { useState, type ReactNode } from "react";
import {
  TraceCollapsible, TraceCollapsibleContent, TraceCollapsibleTrigger, TraceDescription, TraceIcon, TraceLine, TraceTitle,
} from "@/components/ui/trace";

type BatchState = "interrupted" | "failed" | "running" | "done" | "blocked";

const statuses = [
  { kind: "failed", label: "失败", className: "text-destructive" },
  { kind: "interrupted", label: "未完成", className: "" },
  { kind: "running", label: "运行中", className: "text-primary" },
  { kind: "done", label: "成功", className: "" },
] as const;

export function ToolBatch({ title, states, children }: {
  title: string;
  states: readonly BatchState[];
  children: ReactNode;
}) {
  const [choice, setChoice] = useState<boolean>();
  const counts = { failed: 0, interrupted: 0, running: 0, done: 0, blocked: 0 };
  for (const state of states) counts[state] += 1;
  const attention = counts.failed > 0 || counts.interrupted > 0;
  const Icon = counts.failed ? OctagonX : counts.interrupted ? CircleMinus : counts.running ? LoaderCircle : Wrench;

  return (
    <TraceCollapsible open={choice ?? attention} onOpenChange={setChoice}>
      <TraceCollapsibleTrigger>
        <TraceLine className="items-start" status={counts.failed ? "error" : counts.running ? "running" : undefined}>
          <TraceIcon className="mt-0.5"><Icon className={!attention && counts.running ? "motion-safe:animate-spin" : undefined} /></TraceIcon>
          <span className="flex min-w-0 flex-col">
            <TraceTitle>{`${title} 等`}</TraceTitle>
            <TraceDescription className="flex min-w-0 flex-wrap gap-x-2 gap-y-0.5 text-xs">
              {statuses.map(({ kind, label, className }) => counts[kind]
                ? <span className={className} key={kind}>{`${counts[kind]} ${label}`}</span>
                : null)}
            </TraceDescription>
          </span>
        </TraceLine>
      </TraceCollapsibleTrigger>
      <TraceCollapsibleContent>{children}</TraceCollapsibleContent>
    </TraceCollapsible>
  );
}
