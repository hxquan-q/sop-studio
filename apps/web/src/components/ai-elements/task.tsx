"use client";

import { ChevronDownIcon, SearchIcon } from "lucide-react";
import type { ComponentProps, ReactNode } from "react";
import { Collapsible, CollapsibleContent, CollapsibleTrigger } from "../ui/shadcn/collapsible";
import { cn } from "../../lib/utils";

export type TaskProps = ComponentProps<typeof Collapsible>;

export function Task({ className, ...props }: TaskProps) {
  return <Collapsible className={cn("rounded-md border bg-card p-3", className)} {...props} />;
}

export function TaskTrigger({ className, children, ...props }: ComponentProps<typeof CollapsibleTrigger>) {
  return (
    <CollapsibleTrigger className={cn("group flex w-full items-center gap-2 text-left text-sm", className)} {...props}>
      {children}
      <ChevronDownIcon className="ml-auto size-4 shrink-0 transition-transform group-data-[state=open]:rotate-180" aria-hidden="true" />
    </CollapsibleTrigger>
  );
}

export function TaskContent({ className, ...props }: ComponentProps<typeof CollapsibleContent>) {
  return <CollapsibleContent className={cn("mt-3 border-t pt-3", className)} {...props} />;
}

export function TaskItem({ children, className, ...props }: ComponentProps<"div">) {
  return <div className={cn("flex min-w-0 items-start gap-2 text-sm", className)} {...props}>{children}</div>;
}

export function TaskItemFile({ children, className }: { children: ReactNode; className?: string }) {
  return <span className={cn("inline-flex items-center gap-1 text-muted-foreground", className)}><SearchIcon className="size-3" aria-hidden="true" />{children}</span>;
}
