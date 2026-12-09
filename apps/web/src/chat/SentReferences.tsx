import { ArrowUpRight, AtSign, ChevronDown } from "lucide-react";
import { useLayoutEffect, useRef, useState } from "react";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Collapsible, CollapsibleContent, CollapsibleTrigger } from "@/components/ui/collapsible";
import { routeHref, selectedProjectId, type Route } from "../lib/route";
import type { SentReferenceEvidence } from "./sentReferenceEvidence";

const COLLAPSE_AFTER = 4;
const SUMMARY_ROWS = 2;

function hrefFor(projectId: string, route: Route) {
  const url = new URL(window.location.href);
  url.searchParams.set("project", projectId);
  url.hash = routeHref(route);
  return `${url.pathname}${url.search}${url.hash}`;
}

export type SentReferenceVisit = {
  projectId: string;
  destination: NonNullable<SentReferenceEvidence["destination"]>;
  origin: HTMLAnchorElement;
};

function ReferenceRows({ items, navigate }: { items: readonly SentReferenceEvidence[]; navigate: (visit: SentReferenceVisit) => void }) {
  return items.map(({ key, kind, label, detail, projectId, destination, unavailable, opensPartPage }) => (
    <li key={key} className="flex min-w-0 flex-wrap items-center gap-x-1.5 gap-y-1 py-1.5">
      <Badge variant="outline" className="text-muted-foreground">{kind}</Badge>
      <div className="flex min-w-0 flex-[1_1_10rem] flex-wrap items-baseline gap-x-1.5 gap-y-0.5">
        <span className="min-w-0 text-xs font-medium wrap-anywhere">{label}</span>
        {detail && <span className="min-w-0 text-xs text-muted-foreground wrap-anywhere">{detail}</span>}
        {unavailable && <span className="min-w-0 text-xs text-muted-foreground wrap-anywhere">{unavailable}</span>}
      </div>
      {projectId && destination && <Button asChild size="xs" variant="outline">
        <a href={hrefFor(projectId, destination)}
          aria-label={`${opensPartPage ? "查看零件所在页" : `定位${kind}`} ${label}${detail ? ` · ${detail}` : ""}`}
          onClick={(event) => {
            if ((selectedProjectId() ?? projectId) !== projectId) { event.preventDefault(); return; }
            if (event.button || event.metaKey || event.ctrlKey || event.shiftKey || event.altKey) return;
            event.preventDefault();
            navigate({ projectId, destination, origin: event.currentTarget });
          }}>
          {opensPartPage ? "查看所在页" : "定位"}<ArrowUpRight data-icon="inline-end" />
        </a>
      </Button>}
    </li>
  ));
}

export function SentReferences({ entries, navigate, onInspect }: {
  entries: readonly SentReferenceEvidence[]; navigate: (visit: SentReferenceVisit) => void; onInspect?: () => void;
}) {
  const [expanded, setExpanded] = useState(false);
  const trigger = useRef<HTMLButtonElement>(null);
  const restoreFocus = useRef(false);
  useLayoutEffect(() => {
    if (expanded || !restoreFocus.current) return;
    restoreFocus.current = false;
    trigger.current?.focus();
  }, [expanded]);
  if (!entries.length) return null;
  const compact = entries.length > COLLAPSE_AFTER;
  const primary = compact ? entries.slice(0, SUMMARY_ROWS) : entries;
  return (
    <Collapsible open={expanded} onOpenChange={(open) => {
      if (open) onInspect?.();
      setExpanded(open);
    }} data-slot="sent-reference-panel"
      className="group/references w-full max-w-md min-w-0 overflow-hidden rounded-lg border bg-card px-2.5 py-1.5 text-card-foreground"
      onKeyDown={(event) => {
        if (!compact || !expanded || event.defaultPrevented || event.key !== "Escape" || event.nativeEvent.isComposing) return;
        event.preventDefault();
        event.stopPropagation();
        restoreFocus.current = true;
        setExpanded(false);
      }}>
      <div className="flex min-w-0 flex-wrap items-center gap-x-2 gap-y-1">
        <p className="mr-auto flex items-center gap-1.5 text-xs font-medium text-muted-foreground">
          <AtSign aria-hidden="true" className="size-3.5 shrink-0" />消息引用 <span>{entries.length}</span>
        </p>
        {compact && <CollapsibleTrigger asChild>
          <Button type="button" ref={trigger} size="xs" variant="ghost">
            {expanded ? "收起其余引用" : `查看全部 ${entries.length} 个引用`}
            <ChevronDown data-icon="inline-end" className="group-data-[state=open]/references:rotate-180" />
          </Button>
        </CollapsibleTrigger>}
      </div>
      <ul aria-label="消息引用" className="mt-1 min-w-0 divide-y border-t">
        <ReferenceRows items={primary} navigate={navigate} />
      </ul>
      {compact && <CollapsibleContent className="motion-reduce:animate-none">
        <ul aria-label="其余消息引用" className="min-w-0 divide-y border-t">
          <ReferenceRows items={entries.slice(SUMMARY_ROWS)} navigate={navigate} />
        </ul>
      </CollapsibleContent>}
    </Collapsible>
  );
}
