"use client";

import type { ComponentProps } from "react";
import { ScrollArea, ScrollBar } from "../ui/shadcn/scroll-area";
import { Button } from "../ui/shadcn/button";
import { cn } from "../../lib/utils";

export function Suggestions({ className, children, ...props }: ComponentProps<typeof ScrollArea>) {
  return (
    <ScrollArea className="w-full whitespace-nowrap" {...props}>
      <div className={cn("flex w-max items-center gap-2", className)}>{children}</div>
      <ScrollBar className="hidden" orientation="horizontal" />
    </ScrollArea>
  );
}

export type SuggestionProps = Omit<ComponentProps<typeof Button>, "onClick"> & {
  suggestion: string;
  onClick?: (suggestion: string) => void;
};

export function Suggestion({ suggestion, onClick, children, ...props }: SuggestionProps) {
  return (
    <Button type="button" variant="outline" size="sm" className="rounded-full" onClick={() => onClick?.(suggestion)} {...props}>
      {children ?? suggestion}
    </Button>
  );
}
