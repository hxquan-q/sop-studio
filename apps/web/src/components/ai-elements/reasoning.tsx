"use client";

import { Brain, ChevronDown } from "lucide-react";
import { useEffect, useState } from "react";
import { formatReasoningDuration } from "../../lib/agentRun";
import { Collapsible, CollapsibleContent, CollapsibleTrigger } from "../ui/shadcn/collapsible";
import { Shimmer } from "./shimmer";

export function Reasoning({ text, ms, streaming }: { text: string; ms?: number; streaming: boolean }) {
  const [open, setOpen] = useState(streaming);

  useEffect(() => {
    setOpen(streaming);
  }, [streaming]);

  const label = streaming ? (
    <Shimmer>思考中…</Shimmer>
  ) : (
    <span>{formatReasoningDuration(ms)}</span>
  );

  return (
    <Collapsible open={streaming || open} onOpenChange={setOpen} className="agent-run-reasoning">
      <CollapsibleTrigger className="agent-run-reasoning-trigger">
        <Brain className="size-4 shrink-0" aria-hidden="true" />
        {label}
        <ChevronDown className="ml-auto size-4 shrink-0 transition-transform group-data-[state=open]:rotate-180" aria-hidden="true" />
      </CollapsibleTrigger>
      <CollapsibleContent className="agent-run-reasoning-content">
        <p>{text}</p>
      </CollapsibleContent>
    </Collapsible>
  );
}
