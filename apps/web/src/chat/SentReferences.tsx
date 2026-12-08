import { ArrowUpRight, AtSign } from "lucide-react";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { routeHref, selectedProjectId, type Route } from "../lib/route";
import type { SentReferenceEvidence } from "./sentReferenceEvidence";

function hrefFor(projectId: string, route: Route) {
  const url = new URL(window.location.href);
  url.searchParams.set("project", projectId);
  url.hash = routeHref(route);
  return `${url.pathname}${url.search}${url.hash}`;
}

export function SentReferences({ entries, navigate }: { entries: readonly SentReferenceEvidence[]; navigate: (route: Route) => void }) {
  if (!entries.length) return null;
  return (
    <div className="w-full max-w-md min-w-0 overflow-hidden rounded-lg border bg-card px-2.5 py-1.5 text-card-foreground">
      <p className="flex items-center gap-1.5 text-xs font-medium text-muted-foreground">
        <AtSign aria-hidden="true" className="size-3.5 shrink-0" />消息引用 <span>{entries.length}</span>
      </p>
      <ul aria-label="消息引用" className="mt-1 min-w-0 divide-y border-t">
        {entries.map(({ key, kind, label, detail, projectId, destination, unavailable, opensPartPage }) => (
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
                  navigate(destination);
                }}>
                {opensPartPage ? "查看所在页" : "定位"}<ArrowUpRight data-icon="inline-end" />
              </a>
            </Button>}
          </li>
        ))}
      </ul>
    </div>
  );
}
