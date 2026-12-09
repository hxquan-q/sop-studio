import { ArrowRight, BadgeCheck, ChevronDown, CircleCheck, CircleDashed, ClipboardCheck, Download, FileSpreadsheet, FileX, History, PenLine } from "lucide-react";
import type { ReactNode } from "react";
import { cn } from "@/lib/utils";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { WorkbenchPageHeader, WorkbenchSection, WorkbenchState, WorkbenchStatus } from "@/components/workbench";
import { DropdownMenu, DropdownMenuContent, DropdownMenuGroup, DropdownMenuItem, DropdownMenuLabel, DropdownMenuTrigger } from "@/components/ui/dropdown-menu";
import type { Comment } from "../model/Comment";
import type { FileChange } from "../model/FileChange";
import type { Page } from "../model/Page";
import type { Revision } from "../model/Revision";
import type { RevisionGate } from "../model/RevisionGate";
import type { ReviewState } from "../model/ReviewState";
import type { SignGate } from "../model/SignGate";
import type { SignRole } from "../model/SignRole";
import { FindingList } from "../components/FindingList";
import { SourceList } from "../components/SourceList";
import { GateBadge, VerdictBadge } from "../components/VerdictBadge";
import { fixtureUrl } from "../data/fixtures";
import { formatBytes, formatDateTime, originLabel, refLabel, signGateReasons, signRoleLabels, signGateLabels, verdictLabels } from "../lib/labels";
import { routeHref } from "../lib/route";
import { ProjectComments } from "./operation/CommentSection";
import { isDraftFinding } from "./operation/drafts";

const signOrder: SignRole[] = ["drafter", "reviewer", "rechecker", "approver"];

const draftSignReason = "有草稿，确认后才能署名";

const reasonTones: Partial<Record<SignGate, string>> = {
  blocked: "text-destructive",
  needsConfirmation: "text-warning",
};

const metaLabel = "mb-1 text-muted-foreground";
const none = "text-sm text-muted-foreground";
const signatureRow = "grid grid-cols-[auto_minmax(0,1fr)] items-baseline gap-x-3 gap-y-1 border-t py-2 @min-[28rem]/ledger:grid-cols-[3.5rem_minmax(0,1fr)_auto_auto]";

export type SignHandler = (revision: number, role: SignRole) => void;

function fileName(path: string): string {
  return path.split(/[/\\]/).pop() || path;
}

function DigestMatch({ sha256, revision }: { sha256: string; revision: Revision }) {
  const matches = sha256 === revision.file.sha256;
  return (
    <span className={cn("inline-flex items-center gap-1 whitespace-nowrap", matches ? "text-success" : "text-destructive")} title={sha256}>
      {matches ? <BadgeCheck className="size-3.5" /> : <FileX className="size-3.5" />}
      {matches ? "摘要一致" : "摘要不符"}
    </span>
  );
}

function pageHref(pageId: string, pages: Page[]) {
  const page = pages.find((item) => item.id === pageId);
  return page && routeHref({ page: "operation", operationId: page.operationId, pageId });
}

/** 签署按钮旁的原因；未解决的评论写明条数和所在页。 */
function gateReason(gate: Exclude<SignGate, "ready">, comments: Comment[]): string {
  if (gate !== "openComments") return signGateReasons[gate];
  const open = comments.filter((comment) => comment.state === "open");
  if (open.length === 0) return signGateReasons[gate];
  return `还有 ${open.length} 条未解决的评论，在 ${[...new Set(open.map((comment) => comment.pageId))].sort().join("、")}`;
}

function ChangeItem({ change, pages }: { change: FileChange; pages: Page[] }) {
  const href = change.pageId ? pageHref(change.pageId, pages) : undefined;
  const pageLink = href
    ? <a className="font-mono text-xs font-semibold text-primary hover:underline" href={href}>{change.pageId}</a>
    : change.pageId && <code className="text-xs text-muted-foreground">{change.pageId}（页已删除）</code>;
  if (change.kind === "fileOnly") {
    return (
      <li className="grid gap-1.5 border-t py-2.5">
        <div className="flex flex-wrap items-center gap-2">
          {pageLink}
          <span className="text-muted-foreground">仅文件</span>
        </div>
        <p className="text-muted-foreground">{change.description}</p>
      </li>
    );
  }
  return (
    <li className="grid gap-1.5 border-t py-2.5">
      <div className="flex flex-wrap items-center gap-2">
        {pageLink}
        <span className="text-muted-foreground">{refLabel(change.field)}</span>
        {change.covered ? (
          <Badge variant="outline" className="text-muted-foreground">
            <CircleCheck data-icon="inline-start" />
            规则覆盖
          </Badge>
        ) : (
          <Badge variant="outline" className="bg-warning-soft text-warning">
            <CircleDashed data-icon="inline-start" />
            待人工核对
          </Badge>
        )}
      </div>
      <div className="flex flex-wrap items-center gap-2 font-mono text-xs wrap-anywhere">
        <span className="rounded-sm bg-destructive-soft px-1.5 py-px text-destructive line-through decoration-destructive/50">
          {change.before || "（空）"}
        </span>
        <ArrowRight className="size-3.5 text-muted-foreground" aria-label="改为" />
        <span className="rounded-sm bg-success-soft px-1.5 py-px text-success">{change.after || "（空）"}</span>
      </div>
      {change.source && <SourceList sources={[change.source]} />}
    </li>
  );
}

type DetailProps = {
  review: ReviewState;
  revision: Revision;
  gate?: RevisionGate;
  pages: Page[];
  isLatest: boolean;
  onSign?: SignHandler;
  onConfirm?: (revision: Revision) => void;
  projectId?: string;
  comments: Comment[];
  updateActions?: ReactNode;
};

function RevisionDetail({ review: { history }, revision, gate, pages, isLatest, onSign, onConfirm, projectId, comments, updateActions }: DetailProps) {
  const diff = history.diffs.find((item) => item.to === revision.number);
  const audit = history.audits.find((item) => item.revision === revision.number);
  const signatures = history.signatures.filter((item) => item.revision === revision.number);
  const confirmations = history.confirmations.filter((item) => item.revision === revision.number);
  const nextRole = signOrder.find((role) => !signatures.some((item) => item.role === role));
  const drafts = audit?.findings.filter(isDraftFinding) ?? [];
  const draftPages = [...new Set(drafts.flatMap((finding) => finding.pageId ?? []))];
  const auditPages = new Set(audit?.findings.map((finding) => finding.pageId).filter(Boolean));
  const linkedPages = isLatest ? pages.filter((page) => auditPages.has(page.id)) : [];
  return (
    <div className="grid grid-cols-1 items-start gap-4 @min-[56rem]/canvas:grid-cols-[minmax(0,1.4fr)_minmax(19rem,1fr)]">
      <div className="grid min-w-0 gap-4">
        <WorkbenchSection title="独立复审" meta={audit && <VerdictBadge verdict={audit.verdict} />}>
          {audit ? <FindingList findings={audit.findings} /> : <p className={none}>未审计</p>}
          {linkedPages.length > 0 && <nav aria-label="复审发现所在工序页" className="mt-3 flex flex-wrap items-center gap-1.5 border-t pt-2">
            {linkedPages.map((page) => <Button key={page.id} asChild size="sm" variant="link" className="h-auto px-1 py-1">
              <a href={routeHref({ page: "operation", operationId: page.operationId, pageId: page.id })}>
                定位 · {page.sheetName}<ArrowRight data-icon="inline-end" />
              </a>
            </Button>)}
          </nav>}
        </WorkbenchSection>
        <WorkbenchSection title={revision.parent === undefined ? "差异" : `差异 R${revision.parent} → R${revision.number}`}
          meta={diff && `${diff.changes.length} 项`}>
          {revision.parent === undefined ? (
            <p className={none}>初始修订</p>
          ) : diff && diff.changes.length > 0 ? (
            <ul className="grid text-sm">
              {diff.changes.map((change, index) => <ChangeItem key={index} change={change} pages={pages} />)}
            </ul>
          ) : (
            <p className={none}>无差异记录</p>
          )}
        </WorkbenchSection>
      </div>
      <div className="@container/ledger grid min-w-0 gap-4 [&>[data-slot=section]]:rounded-lg [&>[data-slot=section]]:border [&>[data-slot=section]]:bg-card [&>[data-slot=section]]:p-4">
        {(confirmations.length > 0 || gate?.gate === "needsConfirmation") && (
          <WorkbenchSection title="确认" meta={confirmations.length > 0 ? `${confirmations.length} 条` : undefined}>
            {confirmations.length === 0 ? (
              isLatest && onConfirm
                ? <Button size="sm" onClick={() => onConfirm(revision)}><ClipboardCheck data-icon="inline-start" />确认改动</Button>
                : <p className={none}>未确认</p>
            ) : (
              <ul className="grid text-sm">
                {confirmations.map((confirmation) => (
                  <li key={`${confirmation.name}-${confirmation.confirmedAt}`} className={signatureRow}>
                    <span className="text-muted-foreground">确认</span>
                    <span className="font-semibold">
                      {confirmation.name}
                      {confirmation.note && <span className="block font-normal text-muted-foreground">{confirmation.note}</span>}
                    </span>
                    <span className="text-muted-foreground">{formatDateTime(confirmation.confirmedAt)}</span>
                    <DigestMatch sha256={confirmation.sha256} revision={revision} />
                  </li>
                ))}
              </ul>
            )}
          </WorkbenchSection>
        )}
        <WorkbenchSection title="署名" meta={`${signatures.length} / ${signOrder.length}`} actions={gate ? <GateBadge gate={gate.gate} /> : <WorkbenchStatus>状态未知</WorkbenchStatus>}>
          {signatures.length === 0 ? (
            <p className={none}>未签署</p>
          ) : (
            <ul className="grid text-sm">
              {signatures.map((signature) => (
                <li key={`${signature.role}-${signature.signedAt}`} className={signatureRow}>
                  <span className="text-muted-foreground">{signRoleLabels[signature.role]}</span>
                  <span className="font-semibold">{signature.name}</span>
                  <span className="text-muted-foreground">{formatDateTime(signature.signedAt)}</span>
                  <DigestMatch sha256={signature.sha256} revision={revision} />
                </li>
              ))}
            </ul>
          )}
          {nextRole && isLatest && (
            <div className="mt-1 flex flex-wrap items-center gap-3 border-t pt-3 text-sm">
              <Button
                size="sm"
                disabled={gate?.gate !== "ready" || drafts.length > 0 || !onSign}
                onClick={() => onSign?.(revision.number, nextRole)}
              >
                <PenLine data-icon="inline-start" />
                签署 · {signRoleLabels[nextRole]}
              </Button>
              {drafts.length > 0 ? (
                <>
                  <span className="text-muted-foreground">{draftSignReason}</span>
                  {draftPages.map((pageId) => {
                    const href = pageHref(pageId, pages);
                    return href && <Button key={pageId} asChild variant="link" size="sm" className="h-auto px-0">
                      <a href={href}>看差异 · {pages.find((page) => page.id === pageId)?.sheetName ?? pageId}</a>
                    </Button>;
                  })}
                </>
              ) : !gate ? <span className="text-muted-foreground">未取得签署状态</span> : (
                gate.gate !== "ready" && (
                  <span className={reasonTones[gate.gate] ?? "text-muted-foreground"}>{gateReason(gate.gate, comments)}</span>
                )
              )}
            </div>
          )}
          {isLatest && updateActions && <div className="flex flex-wrap gap-2 border-t pt-3">{updateActions}</div>}
        </WorkbenchSection>
        {isLatest && projectId && <ProjectComments projectId={projectId} comments={comments} pages={pages} />}
      </div>
    </div>
  );
}

type ReviewPageProps = {
  review: ReviewState;
  pages: Page[];
  revision?: number;
  onSign?: SignHandler;
  onConfirm?: (revision: Revision) => void;
  fileUrl?: (revision: Revision) => string;
  /** 当前修订的项目操作；历史修订只读。 */
  actions?: ReactNode;
  emptyAction?: ReactNode;
  notice?: ReactNode;
  updateActions?: ReactNode;
  /** 在线项目提供，用来列出和处理未解决的评论；Demo 为空。 */
  projectId?: string;
  comments?: Comment[];
};

export function ReviewPage({
  review, pages, revision, onSign, onConfirm, fileUrl, actions, emptyAction, notice, updateActions, projectId, comments = [],
}: ReviewPageProps) {
  const { history } = review;
  const latest = history.revisions.reduce<Revision | undefined>(
    (best, item) => (!best || item.number > best.number ? item : best),
    undefined,
  );
  const current = revision === undefined ? latest : history.revisions.find((item) => item.number === revision);
  const gates = new Map(review.gates.map((item) => [item.revision, item]));
  const verdicts = new Map(history.audits.map((item) => [item.revision, item.verdict]));
  const currentGate = current && gates.get(current.number);
  const download = (item: Revision) => fileUrl ? fileUrl(item) : fixtureUrl(item.file.path);
  const revisions = [...history.revisions].sort((a, b) => b.number - a.number);
  const isLatest = Boolean(current && current.number === latest?.number);
  const missing = revision !== undefined && !current;
  return (
    <div className="mx-auto flex min-h-full w-full max-w-6xl flex-col gap-4 bg-canvas px-3 py-4 @min-[40rem]/canvas:px-5">
      <WorkbenchPageHeader title="工作簿与复审" meta={history.subject} actions={
        actions && (revision === undefined || isLatest) && <div className="flex flex-wrap items-center gap-2" aria-label="工作簿操作">{actions}</div>
      } />
      {notice}
      {current && <section aria-label={`当前修订 R${current.number}`} className="overflow-hidden rounded-lg border bg-card">
        <div className="flex flex-wrap items-start justify-between gap-3 p-4">
          <div className="flex min-w-0 flex-1 items-start gap-3">
            <span className="grid size-10 shrink-0 place-items-center rounded-md bg-primary-soft text-primary"><FileSpreadsheet aria-hidden="true" className="size-5" /></span>
            <div className="min-w-0">
              <div className="mb-1 flex flex-wrap items-center gap-1.5 text-xs">
                <span className="font-mono font-semibold">R{current.number}</span>
                <WorkbenchStatus tone={isLatest ? "info" : "neutral"}>{isLatest ? "最新修订" : "历史修订"}</WorkbenchStatus>
              </div>
              <h2 className="wrap-anywhere text-sm font-semibold">{fileName(current.file.path)}</h2>
            </div>
          </div>
          <div className="flex flex-wrap items-center gap-2">
            {revisions.length > 1 && <DropdownMenu>
              <DropdownMenuTrigger asChild><Button size="sm" variant="outline">
                <History data-icon="inline-start" />修订历史<ChevronDown data-icon="inline-end" />
              </Button></DropdownMenuTrigger>
              <DropdownMenuContent align="end" className="max-h-64 w-[min(23rem,var(--radix-dropdown-menu-content-available-width))] overflow-y-auto">
                <DropdownMenuLabel>选择工作簿修订 · {revisions.length}</DropdownMenuLabel>
                <DropdownMenuGroup>{revisions.map((item) => {
                  const verdict = verdicts.get(item.number);
                  const gate = gates.get(item.number);
                  return <DropdownMenuItem key={item.number} asChild>
                    <a className="grid grid-cols-[auto_1fr] items-baseline gap-x-3" href={routeHref({ page: "review", revision: item.number })}
                      aria-current={current.number === item.number ? "page" : undefined} aria-label={`查看修订 R${item.number}`}>
                      <strong className="row-span-2 font-mono">R{item.number}</strong>
                      <span className="flex flex-wrap items-center justify-between gap-x-2">
                        {originLabel(item.origin)}<span className="text-xs text-muted-foreground">{formatDateTime(item.createdAt)}</span>
                      </span>
                      <span className="text-xs text-muted-foreground">{[verdict ? verdictLabels[verdict] : "未审计", gate && signGateLabels[gate.gate]].filter(Boolean).join(" · ")}</span>
                    </a>
                  </DropdownMenuItem>;
                })}</DropdownMenuGroup>
              </DropdownMenuContent>
            </DropdownMenu>}
            <Button asChild size="sm">
              <a href={download(current)} download={fileUrl ? undefined : fileName(current.file.path)}>
                <Download data-icon="inline-start" />下载 XLSX
              </a>
            </Button>
          </div>
        </div>
        <dl className="grid grid-cols-2 gap-x-4 gap-y-3 border-t bg-muted/25 px-4 py-3 text-xs @min-[48rem]/canvas:grid-cols-[1.15fr_1fr_auto_1.7fr]">
          <div className="min-w-0"><dt className={metaLabel}>修订来源</dt>
            <dd className="wrap-anywhere">{originLabel(current.origin)}{current.origin.kind === "excelReturn" && ` · ${current.origin.fileName}`}</dd></div>
          <div><dt className={metaLabel}>创建时间</dt><dd>{formatDateTime(current.createdAt)}</dd></div>
          <div><dt className={metaLabel}>文件大小</dt><dd>{formatBytes(current.file.size)}</dd></div>
          <div className="min-w-0"><dt className={metaLabel}>SHA-256</dt>
            <dd className="font-mono text-[11px] break-all select-all">{current.file.sha256}</dd></div>
        </dl>
        {!isLatest && latest && <div className="flex flex-wrap items-center justify-between gap-1 border-t px-4 py-2 text-xs text-muted-foreground">
          <span>此修订只读</span><a className="font-medium text-primary hover:underline" href={routeHref({ page: "review", revision: latest.number })}>查看最新修订 R{latest.number}</a>
        </div>}
      </section>}
      {!current && <WorkbenchState kind="empty" title={revision === undefined ? "还没有修订" : `找不到修订 R${revision}`}
        actions={revision !== undefined && latest ? <Button asChild size="sm" variant="outline">
          <a href={routeHref({ page: "review", revision: latest.number })}>查看最新修订</a>
        </Button> : emptyAction} />}
      {current && <RevisionDetail review={review} revision={current} gate={currentGate} pages={pages}
        isLatest={isLatest} onSign={onSign} onConfirm={onConfirm}
        projectId={projectId} comments={comments} updateActions={updateActions} />}
      {!current && !missing && projectId && <ProjectComments projectId={projectId} comments={comments} pages={pages} />}
    </div>
  );
}
