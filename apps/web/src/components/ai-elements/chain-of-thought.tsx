"use client";

import { BrainIcon, ChevronDownIcon, DotIcon } from "lucide-react";
import type { ComponentProps, ReactNode } from "react";
import { Collapsible, CollapsibleContent, CollapsibleTrigger } from "../ui/shadcn/collapsible";
import { cn } from "../../lib/utils";

export type ChainOfThoughtProps = ComponentProps<typeof Collapsible>;

export function ChainOfThought({ className, ...props }: ChainOfThoughtProps) {
  return <Collapsible className={cn("w-full", className)} {...props} />;
}

export function ChainOfThoughtHeader({ className, children, ...props }: ComponentProps<typeof CollapsibleTrigger>) {
  return (
    <CollapsibleTrigger className={cn("group flex w-full items-center gap-2 text-sm text-muted-foreground hover:text-foreground", className)} {...props}>
      <BrainIcon className="size-4" aria-hidden="true" />
      <span className="flex-1 text-left">{children ?? "Agent 工序进度"}</span>
      <ChevronDownIcon className="size-4 transition-transform group-data-[state=open]:rotate-180" aria-hidden="true" />
    </CollapsibleTrigger>
  );
}

export function ChainOfThoughtStep({
  className,
  label,
  description,
  status = "complete",
  children,
  ...props
}: ComponentProps<"div"> & {
  label: ReactNode;
  description?: ReactNode;
  status?: "complete" | "active" | "pending";
}) {
  return (
    <div className={cn("flex gap-2 text-sm", status === "active" ? "text-foreground" : "text-muted-foreground", className)} {...props}>
      <DotIcon className="mt-0.5 size-4 shrink-0" aria-hidden="true" />
      <div className="min-w-0 flex-1">
        <div>{label}</div>
        {description ? <div className="text-xs text-muted-foreground">{description}</div> : null}
        {children}
      </div>
    </div>
  );
}

export function ChainOfThoughtContent({ className, ...props }: ComponentProps<typeof CollapsibleContent>) {
  return <CollapsibleContent className={cn("mt-3 space-y-3 border-l-2 border-muted pl-4", className)} {...props} />;
}
