import { ChevronRight, FileSpreadsheet } from "lucide-react";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { routeHref } from "../lib/route";
import type { ThreadContext } from "./Thread";
import type { TurnView } from "./replay";

function reviewHref(projectId: string, revision: number) {
  const url = new URL(window.location.href);
  url.searchParams.set("project", projectId);
  url.hash = routeHref({ page: "review", revision });
  return url.pathname + url.search + url.hash;
}

export function WorkbookArtifacts({ ctx, turn }: { ctx: ThreadContext; turn: TurnView }) {
  const projectId = ctx.ws?.projectId;
  const revisions = ctx.revisions;
  // A conversation's project can be assigned once but never rebound. Match it to the workspace,
  // and verify the exact revision against that project's immutable history, not a model reply.
  if (!projectId || ctx.ws?.project.id !== projectId || ctx.conversationProject !== projectId ||
    !ctx.cid || !revisions || !ctx.turns.some((item) => item.id === turn.id && item.conversationId === ctx.cid)) return null;

  const numbers = new Set(turn.workbooks.filter((result) => result.conversationId === ctx.cid).map(({ revision }) => revision));
  const entries = revisions.filter((item) => numbers.has(item.number) && item.origin.kind !== "excelReturn")
    .sort((a, b) => b.number - a.number);
  if (!entries.length) return null;
  const latest = revisions.reduce((number, item) => Math.max(number, item.number), 0);
  const project = ctx.ws?.project.name || projectId;
  return (
    <section aria-label="本轮工作簿" className="min-w-0 rounded-lg border bg-card text-sm">
      <div className="flex items-center gap-2 border-b px-3 py-1.5 font-medium">
        <FileSpreadsheet aria-hidden="true" className="size-4 text-muted-foreground" />本轮工作簿
      </div>
      <ul className="divide-y px-2">
        {entries.map(({ number }) => (
          <li key={number} className="flex min-w-0 flex-wrap items-center gap-2 px-1 py-1.5">
            <span className="min-w-0 flex-1 font-mono text-xs font-medium">R{number} · XLSX</span>
            <Badge variant={number === latest ? "secondary" : "outline"}>{number === latest ? "最新归档" : "历史归档"}</Badge>
            <Button size="xs" variant="ghost" asChild>
              <a href={reviewHref(projectId, number)} aria-label={["查看修订 R" + number, project].join(" · ")} onClick={(event) => {
                if (event.button === 0 && !event.ctrlKey && !event.metaKey && !event.shiftKey && !event.altKey &&
                    event.currentTarget.search === window.location.search) {
                  ctx.onOpenChangePage?.(event.currentTarget);
                }
              }}>查看修订<ChevronRight aria-hidden="true" /></a>
            </Button>
          </li>
        ))}
      </ul>
    </section>
  );
}
