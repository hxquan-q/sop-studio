import { ArrowUpRight, Check, ChevronDown, ChevronLeft, ChevronRight, Copy, Download, FileSpreadsheet, History } from "lucide-react";
import { useEffect, useLayoutEffect, useRef, useState, type ReactNode } from "react";
import { Button } from "@/components/ui/button";
import { DropdownMenu, DropdownMenuContent, DropdownMenuGroup, DropdownMenuItem, DropdownMenuLabel, DropdownMenuTrigger } from "@/components/ui/dropdown-menu";
import { Separator } from "@/components/ui/separator";
import { WorkbenchStatus, type WorkbenchTone } from "@/components/workbench";
import { GateBadge, VerdictBadge } from "@/components/VerdictBadge";
import { formatBytes, formatDateTime, originLabel } from "@/lib/labels";
import { routeHref } from "@/lib/route";
import { cn } from "@/lib/utils";
import type { FileDiff } from "../../model/FileDiff";
import type { ReviewState } from "../../model/ReviewState";
import type { Revision } from "../../model/Revision";
import type { RevisionGate } from "../../model/RevisionGate";
import type { Verdict } from "../../model/Verdict";
import { signOrder } from "./archiveSignatures";
import { RevisionReceiptDownload } from "./RevisionReceiptDownload";

type Freshness = NonNullable<ReviewState["workbookFreshness"]>[number]["state"];
const freshnessLabels: Record<Freshness, { label: string; tone: WorkbenchTone }> = {
  current: { label: "快照匹配当前工序", tone: "info" },
  stale: { label: "工序输入已更新", tone: "warning" },
  unknown: { label: "无法核验快照", tone: "neutral" },
};

function ReviewFact({ label, children, className }: { label: ReactNode; children: ReactNode; className?: string }) {
  return (
    <div className={cn("flex min-w-0 flex-col items-start gap-1", className)}>
      <dt className="text-xs text-muted-foreground">{label}</dt>
      <dd className="min-w-0 max-w-full text-sm wrap-anywhere">{children}</dd>
    </div>
  );
}

function RevisionStepper({ revisions, current }: { revisions: readonly Revision[]; current: number }) {
  const index = revisions.findIndex((item) => item.number === current);
  const previous = index >= 0 ? revisions[index + 1] : undefined;
  const next = index > 0 ? revisions[index - 1] : undefined;
  return (
    <div role="group" aria-label="修订切换" className="flex items-center">
      {previous
        ? <Button asChild size="icon-sm" variant="outline" className="rounded-r-none">
          <a href={routeHref({ page: "review", revision: previous.number })} aria-label="上一修订">
            <ChevronLeft aria-hidden="true" />
          </a>
        </Button>
        : <Button type="button" size="icon-sm" variant="outline" className="rounded-r-none" disabled aria-label="上一修订">
          <ChevronLeft aria-hidden="true" />
        </Button>}
      {next
        ? <Button asChild size="icon-sm" variant="outline" className="-ml-px rounded-l-none">
          <a href={routeHref({ page: "review", revision: next.number })} aria-label="下一修订">
            <ChevronRight aria-hidden="true" />
          </a>
        </Button>
        : <Button type="button" size="icon-sm" variant="outline" className="-ml-px rounded-l-none" disabled aria-label="下一修订">
          <ChevronRight aria-hidden="true" />
        </Button>}
    </div>
  );
}

function RevisionHistory({ revisions, current, verdicts }: {
  revisions: readonly Revision[]; current: number; verdicts: ReadonlyMap<number, Verdict>;
}) {
  return (
    <DropdownMenu>
      <DropdownMenuTrigger asChild>
        <Button size="sm" variant="outline">
          <History data-icon="inline-start" />修订历史<ChevronDown data-icon="inline-end" />
        </Button>
      </DropdownMenuTrigger>
      <DropdownMenuContent align="end" className="max-h-72 w-[min(21rem,var(--radix-dropdown-menu-content-available-width))] overflow-auto">
        <DropdownMenuLabel>工作簿修订 · {revisions.length}</DropdownMenuLabel>
        <DropdownMenuGroup>
          {revisions.map((item) => {
            const verdict = verdicts.get(item.number);
            return (
              <DropdownMenuItem key={item.number} asChild>
                <a className="grid min-w-0 grid-cols-[2.5rem_minmax(0,1fr)] items-start gap-x-2 py-2"
                  href={routeHref({ page: "review", revision: item.number })}
                  aria-current={current === item.number ? "page" : undefined} aria-label={`查看修订 R${item.number}`}>
                  <code className="text-xs font-semibold">R{item.number}</code>
                  <span className="flex min-w-0 flex-col items-start gap-1">
                    <span className="flex min-w-0 flex-wrap gap-x-2 gap-y-0.5">{originLabel(item.origin)}
                      {current === item.number && <span className="text-xs text-primary">当前查看</span>}
                    </span>
                    <span className="flex min-w-0 flex-wrap items-center gap-x-2 gap-y-1 text-xs text-muted-foreground">
                      {formatDateTime(item.createdAt)}
                      {verdict && <VerdictBadge verdict={verdict} />}
                    </span>
                  </span>
                </a>
              </DropdownMenuItem>
            );
          })}
        </DropdownMenuGroup>
      </DropdownMenuContent>
    </DropdownMenu>
  );
}

export function WorkbookRevision({
  verifiedSignatureCount,
  current, latest, revisions, verdicts, gate, diff, hasDrafts, freshness, subject, projectId, href, useDownloadAttribute, actions, updateActions, onViewChanges,
}: {
  verifiedSignatureCount: number;
  current: Revision; latest: Revision; revisions: readonly Revision[]; verdicts: ReadonlyMap<number, Verdict>;
  gate?: RevisionGate; diff?: FileDiff; hasDrafts: boolean; freshness: Freshness; subject: string; projectId?: string; href: string; useDownloadAttribute: boolean; actions?: ReactNode;
  updateActions?: ReactNode;
  onViewChanges?: () => void;
}) {
  const titleRef = useRef<HTMLHeadingElement>(null);
  const focusAfterReturn = useRef(false);
  const isLatest = current.number === latest.number;
  const verdict = verdicts.get(current.number);
  const snapshot = freshnessLabels[freshness] ?? freshnessLabels.unknown;
  const displayedGate = gate?.gate === "blocked" ? "blocked" : hasDrafts ? "draft" : gate?.gate;
  const archiveSigned = verifiedSignatureCount === signOrder.length;
  const filename = current.file.path.split(/[/\\]/).pop() || current.file.path;

  const digestName = /^[a-f0-9]{64}\.xlsx$/i.test(filename) && filename.toLowerCase() === `${current.file.sha256}.xlsx`.toLowerCase();
  const [copied, setCopied] = useState(false);

  useLayoutEffect(() => {
    if (isLatest && focusAfterReturn.current) {
      focusAfterReturn.current = false;
      titleRef.current?.focus();
    }
  }, [isLatest]);

  useEffect(() => {
    if (!copied) return;
    const timer = window.setTimeout(() => setCopied(false), 1600);
    return () => window.clearTimeout(timer);
  }, [copied]);

  async function copyDigest() {
    try {
      await navigator.clipboard.writeText(current.file.sha256);
      setCopied(true);
    } catch {
      setCopied(false);
    }
  }

  return (
    <section aria-label={`当前修订 R${current.number}`} tabIndex={-1}
      data-canvas-focus={`workbook:${current.number}:${current.file.sha256}`}
      className="min-w-0 overflow-hidden rounded-lg border bg-card focus-visible:ring-2 focus-visible:ring-inset focus-visible:ring-ring">
      <div className="grid min-w-0 items-start gap-3 px-4 py-4 @min-[37rem]/canvas:grid-cols-[minmax(0,1fr)_auto] @min-[48rem]/canvas:px-5">
        <div className="flex min-w-0 items-start gap-3">
          <span className="grid size-10 shrink-0 place-items-center rounded-md border bg-primary-soft text-primary">
            <FileSpreadsheet className="size-5" aria-hidden="true" />
          </span>
          <div className="flex min-w-0 flex-col gap-1">
            <div className="flex flex-wrap items-center gap-1.5">
              {!digestName && <code className="text-xs font-semibold">R{current.number}</code>}
              <WorkbenchStatus>{isLatest ? "最新修订" : "历史修订 · 只读"}</WorkbenchStatus>
              {archiveSigned && <WorkbenchStatus tone="success">归档已签齐</WorkbenchStatus>}
            </div>
            <h2 ref={titleRef} tabIndex={-1}
              className="rounded-sm text-base leading-6 font-semibold wrap-anywhere focus:ring-2 focus:ring-ring">
              {digestName ? `SOP 工作簿 · R${current.number}` : filename}
            </h2>
            {subject && <span className="font-mono text-xs text-muted-foreground wrap-anywhere">{subject}</span>}
          </div>
        </div>
        <div className="flex min-w-0 flex-wrap items-center gap-2 @min-[37rem]/canvas:justify-end">
          {isLatest && updateActions}
          <Button asChild size="sm" variant={isLatest && (updateActions || freshness === "stale") ? "outline" : "default"}>
            <a href={href} download={useDownloadAttribute ? filename : undefined}>
              <Download data-icon="inline-start" />下载 XLSX
            </a>
          </Button>
          {revisions.length > 1 && <>
            <RevisionStepper revisions={revisions} current={current.number} />
            <RevisionHistory revisions={revisions} current={current.number} verdicts={verdicts} />
          </>}
        </div>
      </div>

      <Separator />
      <dl className="grid min-w-0 grid-cols-2 items-start gap-x-3 gap-y-3 bg-muted/35 px-4 py-3 @min-[34rem]/canvas:grid-cols-4 @min-[34rem]/canvas:gap-x-0 @min-[34rem]/canvas:[&>div]:px-3 @min-[34rem]/canvas:[&>div+div]:border-l @min-[34rem]/canvas:[&>div+div]:border-border/50 @min-[34rem]/canvas:[&>div:first-child]:pl-0 @min-[34rem]/canvas:[&>div:last-child]:pr-0 @min-[48rem]/canvas:px-5"
        aria-label="工作簿状态">
        <ReviewFact label="生成快照"><WorkbenchStatus tone={snapshot.tone}>{snapshot.label}</WorkbenchStatus></ReviewFact>
        <ReviewFact label="独立复审">{verdict ? <VerdictBadge verdict={verdict} /> : <WorkbenchStatus>未审计</WorkbenchStatus>}</ReviewFact>
        <ReviewFact label="签审门禁">{!isLatest ? <WorkbenchStatus>只读</WorkbenchStatus>
          : archiveSigned && displayedGate === "ready" ? <WorkbenchStatus>无待签角色</WorkbenchStatus>
            : displayedGate ? <GateBadge gate={displayedGate} /> : <WorkbenchStatus>状态未知</WorkbenchStatus>}</ReviewFact>
        <ReviewFact label="文件差异">{current.parent === undefined ? "初始修订" : diff ? onViewChanges ? (
          <Button type="button" variant="link" size="xs" className="h-auto px-0 text-start" onClick={onViewChanges}>
            查看证据 · {diff.changes.length} 项 <ArrowUpRight aria-hidden="true" data-icon="inline-end" />
          </Button>
        ) : `${diff.changes.length} 项` : "无对比记录"}</ReviewFact>
      </dl>

      <Separator />
      <dl className="grid min-w-0 grid-cols-2 gap-x-3 gap-y-3 px-4 py-3 @min-[22rem]/canvas:grid-cols-3 @min-[41rem]/canvas:grid-cols-[minmax(0,1.25fr)_minmax(0,1fr)_auto_minmax(0,1.8fr)] @min-[48rem]/canvas:px-5"
        aria-label="归档信息">
        <ReviewFact label="修订来源">
          <span className="text-xs">{originLabel(current.origin)}</span>
          {current.origin.kind === "excelReturn" && <code className="block text-xs text-muted-foreground wrap-anywhere">{current.origin.fileName}</code>}
        </ReviewFact>
        <ReviewFact label="创建时间"><time dateTime={current.createdAt} className="text-xs">{formatDateTime(current.createdAt)}</time></ReviewFact>
        <ReviewFact label="文件大小"><span className="text-xs">{formatBytes(current.file.size)}</span></ReviewFact>
        <ReviewFact className="col-span-full @min-[41rem]/canvas:col-span-1"
          label={<span className="flex min-w-0 items-center gap-1">
            <span>SHA-256</span>
            <Button type="button" variant="ghost" size="icon-xs" className="-my-1"
              aria-label="复制 SHA-256" data-copied={copied || undefined} onClick={() => { void copyDigest(); }}>
              {copied ? <Check aria-hidden="true" className="text-success" /> : <Copy aria-hidden="true" />}
            </Button>
          </span>}>
          <code className="block text-[11px] break-all select-all">{current.file.sha256}</code>
        </ReviewFact>
      </dl>

      {projectId && !useDownloadAttribute && <RevisionReceiptDownload
        key={JSON.stringify([projectId, current.number, current.file.sha256, current.file.size])}
        projectId={projectId} revision={current.number} sha256={current.file.sha256} size={current.file.size} />}

      {(!isLatest || actions) && <>
        <Separator />
        {!isLatest
          ? <div className="flex flex-wrap items-center justify-between gap-x-4 gap-y-1 px-4 py-2.5 @min-[48rem]/canvas:px-5">
            <span className="text-xs text-muted-foreground">历史修订仅供查看和下载</span>
            <Button asChild size="sm" variant="link" className="h-auto p-0">
              <a href={routeHref({ page: "review", revision: latest.number })}
                onClick={(event) => {
                  if (event.button === 0 && !event.metaKey && !event.ctrlKey && !event.shiftKey && !event.altKey) focusAfterReturn.current = true;
                }}>
                查看最新修订 R{latest.number}<ArrowUpRight data-icon="inline-end" />
              </a>
            </Button>
          </div>
          : <div role="group" aria-label="工作簿操作" className="flex min-w-0 flex-wrap items-center justify-end gap-2 px-4 py-2.5 @min-[48rem]/canvas:px-5">
            {actions}
          </div>}
      </>}
    </section>
  );
}
