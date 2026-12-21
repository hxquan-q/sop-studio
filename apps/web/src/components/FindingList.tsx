import type { ReactNode } from "react";
import { Badge } from "@/components/ui/badge";
import { cn } from "@/lib/utils";
import type { Finding } from "../model/Finding";
import type { FieldRef } from "../model/FieldRef";
import { refLabel } from "../lib/labels";
import { SourceList } from "./SourceList";

type FindingListProps = {
  findings: Finding[];
  variant?: "cards" | "inset";
  /** 提供时，点击发现会选中它指向的字段。 */
  onPick?: (target: FieldRef, finding: Finding) => void;
  renderAction?: (finding: Finding) => ReactNode;
};

export function FindingList({ findings, onPick, renderAction, variant = "cards" }: FindingListProps) {
  if (findings.length === 0) return <p className="text-xs text-muted-foreground">无发现</p>;
  return (
    <ul className={cn("flex min-w-0 flex-col", variant === "inset" ? "divide-y" : "gap-2")}>
      {[...findings].sort((a, b) => Number(b.severity === "blocking") - Number(a.severity === "blocking")).map((finding) => {
        const blocking = finding.severity === "blocking";
        const body = (
          <>
            <span className="flex flex-wrap items-center gap-1.5 text-xs text-muted-foreground">
              {finding.pageId && <code className="font-mono wrap-anywhere">{finding.pageId}</code>}
              {refLabel(finding.target)}
              {blocking
                ? <Badge variant="outline" className="bg-destructive-soft text-destructive">阻断</Badge>
                : <Badge variant="outline" className="bg-warning-soft text-warning">待核</Badge>}
            </span>
            <span className="font-semibold wrap-anywhere group-hover/finding:text-primary">{finding.message}</span>
            {(finding.expected !== undefined || finding.actual !== undefined) && (
              <span className="flex min-w-0 flex-wrap items-center gap-x-3.5 gap-y-1 text-xs wrap-anywhere">
                {finding.expected !== undefined && (
                  <span>
                    依据 <b className="rounded bg-muted/60 px-1.5 py-0.5 font-mono">{finding.expected || "（空）"}</b>
                  </span>
                )}
                {finding.actual !== undefined && (
                  <span>
                    文件 <b className="rounded bg-destructive-soft/70 px-1.5 py-0.5 font-mono text-destructive">{finding.actual || "（空）"}</b>
                  </span>
                )}
              </span>
            )}
          </>
        );
        return (
          <li key={`${finding.pageId ?? ""}:${finding.id}`} className={cn("flex min-w-0 flex-col gap-2",
            variant === "inset" ? "py-3 pl-3 first:pt-0 last:pb-0" : "rounded-lg border-y border-r bg-card px-3 py-2.5",
            "border-l-2", blocking ? "border-l-destructive" : "border-l-warning/70")}>
            {onPick ? (
              <button type="button" className="group/finding flex w-full cursor-pointer flex-col gap-1 rounded-md text-left outline-none focus-visible:ring-3 focus-visible:ring-ring/50"
                onClick={() => onPick(finding.target, finding)}>
                {body}
              </button>
            ) : (
              <div className="flex flex-col gap-1">{body}</div>
            )}
            {finding.sources.length > 0 && <SourceList sources={finding.sources} />}
            {renderAction?.(finding)}
          </li>
        );
      })}
    </ul>
  );
}
