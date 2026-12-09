import { ArrowUpRight } from "lucide-react";
import { useLayoutEffect, useRef, type MouseEvent } from "react";
import { Button } from "@/components/ui/button";
import { WorkbenchSection, WorkbenchStatus } from "@/components/workbench";
import { projectRouteHref } from "@/lib/route";
import type { AuditResult } from "../../model/AuditResult";
import type { Finding } from "../../model/Finding";
import type { Page } from "../../model/Page";
import type { Revision } from "../../model/Revision";

type ReturnPoint = { revision: string; finding: string; from: string; to: string };

function locate(finding: Finding, pages: readonly Page[]) {
  const { pageId, target, expected, actual } = finding;
  if (!pageId || target.kind !== "panel" || finding.severity !== "blocking") return;
  // Only the actual draft gate and the missing-image audit rule describe these states.
  const draft = finding.id === `agent-draft:${pageId}` && expected === undefined && actual === undefined;
  const missing = finding.id === `${pageId}:panel:${target.id}` && Boolean(expected) && actual === undefined;
  if (!draft && !missing) return;
  const matching = pages.filter((p) => p.id === pageId);
  if (matching.length !== 1) return;
  const page = matching[0]!;
  const figures = page.panels.filter((panel) => panel.id === target.id);
  const current = figures.length === 1 ? figures[0]?.image : undefined;
  const image = current && /^media\/[a-f0-9]{16}\.png$/.test(current) && (draft || current === expected)
    ? current : undefined;
  return { finding: finding.id, draft, page, panelId: target.id, image };
}

export function ReviewPendingFigures({ audit, pages, revision, projectId }: {
  audit?: AuditResult; pages: readonly Page[]; revision: Revision; projectId: string;
}) {
  const links = useRef(new Map<string, HTMLAnchorElement>());
  const binding = `${revision.number}:${revision.file.sha256}`;
  const items = audit?.revision === revision.number
    ? audit.findings.flatMap((finding) => locate(finding, pages) ?? []) : [];

  useLayoutEffect(() => {
    const state = window.history.state;
    const pending = state?.sopReviewPendingFigure as ReturnPoint | undefined;
    if (!pending || pending.from !== window.location.href || pending.revision !== binding) return;
    const { sopReviewPendingFigure: _, ...rest } = state;
    window.history.replaceState(rest, "");
    const link = links.current.get(pending.finding);
    if (link?.href === pending.to && document.activeElement === document.body) link.focus();
  }, [audit, binding, pages]);

  function remember(event: MouseEvent<HTMLAnchorElement>, finding: string) {
    if (event.button || event.ctrlKey || event.metaKey || event.altKey || event.shiftKey) return;
    const state = window.history.state;
    if (state != null && (typeof state !== "object" || Array.isArray(state))) return;
    const point: ReturnPoint = { revision: binding, finding, from: window.location.href, to: event.currentTarget.href };
    window.history.replaceState({ ...state, sopReviewPendingFigure: point }, "");
  }

  if (items.length === 0) return null;
  return (
    <WorkbenchSection title="待处理工序配图" className="gap-2 border-warning/35 px-3 py-2.5">
      <ul className="divide-y">
        {items.map(({ finding, draft, page, panelId, image }) => {
          const href = projectRouteHref(projectId, { page: "operation", operationId: page.operationId, pageId: page.id,
            ...(image ? { panelFocus: { projectId, id: panelId, image } } : {}) });
          return (
            <li key={finding} className="flex min-w-0 flex-wrap items-start justify-between gap-x-3 gap-y-1.5 py-1.5">
              <div className="min-w-0 text-xs wrap-anywhere">
                <div className="flex flex-wrap items-center gap-1.5">
                  <WorkbenchStatus tone="warning">{draft ? "配图草稿待确认" : "工作簿缺少配图"}</WorkbenchStatus>
                  <span className="font-medium">{page.header.operationCode} {page.header.operationName}</span>
                </div>
                <div className="mt-1 flex flex-wrap gap-x-2 text-muted-foreground">
                  <span>{page.sheetName}</span><code className="font-mono">{panelId}</code>
                </div>
              </div>
              <Button asChild variant="outline" size="sm" className="h-auto min-w-0 px-2 py-1.5 text-left whitespace-normal">
                <a href={href} onClick={(event) => remember(event, finding)} ref={(node) => {
                  if (node) links.current.set(finding, node);
                  else links.current.delete(finding);
                }}>
                  <span>{image ? draft ? "定位当前草稿图位" : "定位已保存配图" : "定位工序工作表"}</span><ArrowUpRight data-icon="inline-end" />
                </a>
              </Button>
            </li>
          );
        })}
      </ul>
    </WorkbenchSection>
  );
}
