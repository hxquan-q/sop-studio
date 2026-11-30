"use client";

import { Check, CircleAlert, CircleDashed, LoaderCircle, UserRound } from "lucide-react";
import type { ComponentProps, ReactNode } from "react";
import { Badge } from "../ui/shadcn/badge";
import { Collapsible, CollapsibleContent, CollapsibleTrigger } from "../ui/shadcn/collapsible";
import { cn } from "../../lib/utils";

export type ToolState = "pending" | "running" | "awaiting_human" | "done" | "failed";

export const TOOL_STATE_LABEL: Record<ToolState, string> = {
  pending: "待开始",
  running: "进行中",
  awaiting_human: "待人工",
  done: "完成",
  failed: "失败",
};

const stateIcon: Record<ToolState, typeof CircleDashed> = {
  pending: CircleDashed,
  running: LoaderCircle,
  awaiting_human: UserRound,
  done: Check,
  failed: CircleAlert,
};

export type ToolProps = ComponentProps<typeof Collapsible> & { state?: ToolState };

export function Tool({ className, state = "pending", ...props }: ToolProps) {
  return <Collapsible data-tool-state={state} className={cn("rounded-md border bg-card", className)} {...props} />;
}

export function ToolHeader({ title, state, detail }: { title: ReactNode; state: ToolState; detail?: string }) {
  const Icon = stateIcon[state];
  return (
    <CollapsibleTrigger type="button" className="flex w-full min-w-0 items-center gap-2 px-3 py-2 text-left">
      <Icon className={cn("size-4 shrink-0", state === "running" && "animate-spin")} aria-hidden="true" />
      <strong className="min-w-0 flex-1 text-sm">{title}</strong>
      {detail ? <span className="text-xs text-muted-foreground">{detail}</span> : null}
      <Badge variant={state === "failed" ? "destructive" : state === "done" ? "secondary" : "outline"}>
        {TOOL_STATE_LABEL[state]}
      </Badge>
    </CollapsibleTrigger>
  );
}

export type ToolContentProps = ComponentProps<typeof CollapsibleContent>;

export function ToolContent({ className, ...props }: ToolContentProps) {
  return <CollapsibleContent className={cn("border-t px-3 py-2", className)} {...props} />;
}

export function ToolOutput({ children, className }: { children: ReactNode; className?: string }) {
  return <div className={cn("grid gap-2 text-sm", className)}>{children}</div>;
}
