import { ArrowRight, ArrowUpRight, BadgeCheck, CircleAlert, CircleCheck, CircleDashed, ClipboardCheck, FileX, ListOrdered, PenLine } from "lucide-react";
import { useLayoutEffect, useRef, useState, type MouseEvent, type Ref } from "react";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Separator } from "@/components/ui/separator";
import { WorkbenchSection, WorkbenchStatus } from "@/components/workbench";
import { FindingList } from "@/components/FindingList";
import { SourceList } from "@/components/SourceList";
import { formatDateTime, panelPosition, refLabel, signGateReasons, signRoleLabels } from "@/lib/labels";
import { projectRouteHref, routeHref } from "@/lib/route";
import { cn } from "@/lib/utils";
import type { AuditResult } from "../../model/AuditResult";
import type { Comment } from "../../model/Comment";
import type { Confirmation } from "../../model/Confirmation";
import type { FileChange } from "../../model/FileChange";
import type { FileDiff } from "../../model/FileDiff";
import type { Finding } from "../../model/Finding";
import type { Page } from "../../model/Page";
import type { Revision } from "../../model/Revision";
import type { RevisionGate } from "../../model/RevisionGate";
import type { Signature } from "../../model/Signature";
import type { SignGate } from "../../model/SignGate";
import type { SignRole } from "../../model/SignRole";
import { ProjectComments } from "../operation/CommentSection";
import type { DecisionInvoker } from "../RevisionDecision";
import { isDraftFinding } from "../operation/drafts";
import { countVerifiedArchiveSignatures, signOrder } from "./archiveSignatures";
import { worksheetOrderEvidence } from "./worksheetOrderEvidence";

const muted = "text-xs text-muted-foreground";

export type SignHandler = (revision: number, role: SignRole, invoker: DecisionInvoker) => void;
export type ConfirmHandler = (revision: Revision, invoker: DecisionInvoker) => void;

function DigestMatch({ sha256, revision }: { sha256: string; revision: Revision }) {
  const matches = sha256 === revision.file.sha256;
  const Icon = matches ? BadgeCheck : FileX;
  return (
    <span className={cn("inline-flex shrink-0 items-center gap-1 text-xs", matches ? "text-success" : "text-destructive")} title={sha256}>
      <Icon aria-hidden="true" className="size-3.5" />{matches ? "摘要一致" : "摘要不符"}
    </span>
  );
}

function pageLocation(pageId: string, pages: readonly Page[]) {
  const page = pages.find((item) => item.id === pageId);
  return page && { name: page.sheetName, href: routeHref({ page: "operation", operationId: page.operationId, pageId }) };
}

function GateReason({ gate, comments }: { gate?: SignGate; comments: readonly Comment[] }) {
  if (gate === "ready") return null;
  if (!gate) return <p className={muted}>未取得签署状态</p>;
  const open = gate === "openComments" ? comments.filter((comment) => comment.state === "open") : [];
  return (
    <p className={cn(muted, "wrap-anywhere", gate === "blocked" && "text-destructive", gate === "needsConfirmation" && "text-warning")}>
      {open.length > 0
        ? `还有 ${open.length} 条未解决的评论，在 ${[...new Set(open.map((comment) => comment.pageId))].sort().join("、")}`
        : signGateReasons[gate]}
    </p>
  );
}

type ReviewEvidenceStatus = "confirmed" | "unchecked" | "unknown";

function ReviewEvidenceBadge({ status }: { status: ReviewEvidenceStatus }) {
  return <WorkbenchStatus tone={status === "confirmed" ? "success" : status === "unchecked" ? "warning" : "neutral"}>
    {status === "confirmed" ? "此修订已有人工确认" : status === "unchecked" ? "待人工核对" : "暂无核对状态"}
  </WorkbenchStatus>;
}

function WorkbookChange({ change, pages, status }: { change: FileChange; pages: Page[]; status: ReviewEvidenceStatus }) {
  const location = change.pageId ? pageLocation(change.pageId, pages) : undefined;
  const order = worksheetOrderEvidence(change);
  if (change.kind === "fileOnly" && order) return (
    <li className="grid min-w-0 gap-2 px-4 py-3">
      <div className="flex min-w-0 flex-wrap items-center gap-2">
        <ListOrdered aria-hidden="true" className="size-4 shrink-0 text-primary" />
        <h3 className="text-sm font-semibold">工作表装订顺序调整</h3>
        <WorkbenchStatus>工作簿级</WorkbenchStatus>
        <span className="sm:ml-auto"><ReviewEvidenceBadge status={status} /></span>
      </div>
      {order.kind === "firstDifference" ? (
        <>
          <p className={muted}>只显示共同工作表的第一处次序差异，不是完整工作表清单。</p>
          <div role="group" aria-label="工作表顺序对照" className="@container/compare min-w-0">
            <dl className="grid min-w-0 overflow-hidden rounded-md border @min-[21rem]/compare:grid-cols-2">
              <div className="min-w-0 bg-muted/40 px-2.5 py-2">
                <dt className={muted}>上一修订 · 共同表第 {order.position} 位</dt>
                <dd className="min-w-0 text-sm font-medium wrap-anywhere">{order.before}</dd>
              </div>
              <div className="min-w-0 border-t px-2.5 py-2 @min-[21rem]/compare:border-t-0 @min-[21rem]/compare:border-l">
                <dt className={muted}>本次回传 · 共同表第 {order.position} 位</dt>
                <dd className="min-w-0 text-sm font-medium wrap-anywhere">{order.after}</dd>
              </div>
            </dl>
          </div>
          <details className="text-xs text-muted-foreground">
            <summary className="w-fit cursor-pointer">查看审计原文</summary>
            <p className="mt-1 wrap-anywhere">{change.description}</p>
          </details>
        </>
      ) : (
        <>
          <p className={muted}>暂无可分列的前后顺序记录。</p>
          <p className="text-sm wrap-anywhere">{change.description}</p>
        </>
      )}
    </li>
  );
  return (
    <li className="flex min-w-0 flex-col gap-2 px-4 py-3 first:border-t-0">
      <div className="flex min-w-0 flex-wrap items-baseline gap-x-2 gap-y-1 text-xs">
        {location ? <Button variant="link" size="xs" asChild className="h-auto min-w-0 px-0 text-left whitespace-normal">
          <a href={location.href} className="wrap-anywhere"><span className="min-w-0">{location.name}</span><ArrowUpRight data-icon="inline-end" /></a>
        </Button> : change.pageId && <code className="text-muted-foreground wrap-anywhere">{change.pageId}（页已删除）</code>}
        {change.kind === "field" && <span className="min-w-0 text-muted-foreground wrap-anywhere">{refLabel(change.field)}</span>}
        {change.kind === "fileOnly" ? <WorkbenchStatus className="ml-auto">仅文件</WorkbenchStatus>
          : <WorkbenchStatus className="ml-auto" tone={change.covered ? "neutral" : "warning"}>
            {change.covered ? "规则覆盖" : "待人工核对"}
          </WorkbenchStatus>}
      </div>
      {change.kind === "fileOnly" ? (
        <p className="text-sm text-muted-foreground wrap-anywhere">{change.description}</p>
      ) : (
        <>
          <dl className="@container/compare min-w-0 overflow-hidden rounded-md border">
            <div className="grid min-w-0 @min-[21rem]/compare:grid-cols-2">
              <div className="min-w-0 bg-destructive-soft/25 px-2.5 py-2 dark:bg-destructive-soft/15">
                <dt className={cn(muted, "flex items-center gap-1")}>
                  {change.before && <span aria-hidden="true" className="font-mono font-semibold text-destructive">-</span>}
                  <span>修改前</span>
                </dt>
                <dd className="font-mono text-xs whitespace-pre-wrap wrap-anywhere">{change.before || "（空）"}</dd>
              </div>
              <div className="min-w-0 border-t bg-success-soft/25 px-2.5 py-2 @min-[21rem]/compare:border-t-0 @min-[21rem]/compare:border-l dark:bg-success-soft/15">
                <dt className={cn(muted, "flex items-center gap-1")}>
                  {change.after && <span aria-hidden="true" className="font-mono font-semibold text-success">+</span>}
                  <span>修改后</span>
                </dt>
                <dd className="font-mono text-xs whitespace-pre-wrap wrap-anywhere">{change.after || "（空）"}</dd>
              </div>
            </div>
          </dl>
          {change.source && <SourceList sources={[change.source]} />}
        </>
      )}
    </li>
  );
}

function savedFigure(finding: Finding, pages: readonly Page[]) {
  const { pageId, target, expected, actual } = finding;
  // 与审计器的结构化图像摘要发现一致，不从文案、工作表名或图位序号猜测。
  if (!pageId || target.kind !== "panel" || finding.severity !== "review" ||
    !expected?.match(/^[0-9a-f]{16}$/) || !actual?.match(/^[0-9a-f]{16}$/) || expected === actual) return;
  const figurePage = panelPosition(pageId, target.id)?.figurePage;
  const sheetScope = figurePage ? `figure-sheet:${figurePage}:` : "";
  if (finding.id !== `${pageId}:${sheetScope}panel:${target.id}:image`) return;
  const matchingPages = pages.filter((page) => page.id === pageId);
  if (matchingPages.length !== 1) return;
  const page = matchingPages[0]!;
  const panels = page.panels.filter((panel) => panel.id === target.id);
  const image = `media/${expected}.png`;
  if (panels.length !== 1 || panels[0]?.image !== image) return;
  return { page, panel: panels[0], image };
}

type ImageReturn = { projectId: string; revision: string; finding: string; from: string; to: string };

function ReviewFindings({ audit, pages, isLatest, revision, projectId, hasOrderChange }: {
  audit?: AuditResult; pages: Page[]; isLatest: boolean; revision: Revision; projectId?: string; hasOrderChange: boolean;
}) {
  const linkedPages = isLatest ? pages.filter((page) => audit?.findings.some((finding) => finding.pageId === page.id)) : [];
  const links = useRef(new Map<string, HTMLAnchorElement>());
  const binding = `${revision.number}:${revision.file.sha256}`;
  const [severityFilter, setSeverityFilter] = useState<"all" | "blocking" | "review">("all");
  const [query, setQuery] = useState("");
  const findings = audit?.findings ?? [];
  const blockingCount = findings.filter((finding) => finding.severity === "blocking").length;
  const reviewCount = findings.length - blockingCount;
  const keyword = query.trim().toLowerCase();
  const visible = findings.filter((finding) => {
    if (severityFilter === "blocking" && finding.severity !== "blocking") return false;
    if (severityFilter === "review" && finding.severity === "blocking") return false;
    if (!keyword) return true;
    return [finding.pageId ?? "", finding.message, finding.expected ?? "", finding.actual ?? "",
      pages.find((page) => page.id === finding.pageId)?.sheetName ?? ""].join("\n").toLowerCase().includes(keyword);
  });
  const clearFilters = () => { setSeverityFilter("all"); setQuery(""); };

  useLayoutEffect(() => {
    const state = window.history.state;
    const pending = state?.sopReviewImageReturn as ImageReturn | undefined;
    if (!pending || pending.from !== window.location.href || pending.projectId !== projectId || pending.revision !== binding) return;
    const { sopReviewImageReturn: _, ...rest } = state;
    window.history.replaceState(rest, "");
    const link = isLatest ? links.current.get(pending.finding) : undefined;
    if (link?.href === pending.to && document.activeElement === document.body) link.focus();
  }, [audit, binding, isLatest, projectId]);

  const renderFigure = (finding: Finding) => {
    const exact = isLatest && projectId && savedFigure(finding, pages);
    if (!exact || !projectId) return null;
    const { page, panel, image } = exact;
    const href = projectRouteHref(projectId, { page: "operation", operationId: page.operationId, pageId: page.id,
      panelFocus: { projectId, id: panel.id, image } });
    function remember(event: MouseEvent<HTMLAnchorElement>) {
      if (!projectId || event.button || event.ctrlKey || event.metaKey || event.altKey || event.shiftKey) return;
      const state = window.history.state;
      if (state != null && (typeof state !== "object" || Array.isArray(state))) return;
      const pending: ImageReturn = { projectId, revision: binding, finding: finding.id, from: window.location.href, to: event.currentTarget.href };
      window.history.replaceState({ ...state, sopReviewImageReturn: pending }, "");
    }
    return <Button asChild variant="outline" size="sm" className="h-auto min-w-0 max-w-full self-start py-1.5 text-left whitespace-normal">
      <a href={href} onClick={remember} ref={(node) => {
        if (node) links.current.set(finding.id, node);
        else links.current.delete(finding.id);
      }}>
        <span className="min-w-0 wrap-anywhere">查看已保存配图 · {page.sheetName}</span><ArrowUpRight data-icon="inline-end" />
      </a>
    </Button>;
  };
  return (
    <WorkbenchSection title="独立复审" meta={audit && `发现 ${audit.findings.length} 项`} bodyClassName="mt-0">
      {audit ? <>
        {audit.findings.length > 1 && <div className="mb-3 flex min-w-0 flex-wrap items-center gap-2">
          <div role="group" aria-label="筛选复审发现" className="flex min-w-0 flex-wrap items-center gap-1">
            <Button type="button" size="xs" variant="outline" aria-pressed={severityFilter === "all"}
              className="rounded-full aria-pressed:border-primary aria-pressed:bg-primary-soft aria-pressed:text-primary"
              onClick={() => setSeverityFilter("all")}>全部 {findings.length}</Button>
            {blockingCount > 0 && <Button type="button" size="xs" variant="outline" aria-pressed={severityFilter === "blocking"}
              className="rounded-full aria-pressed:border-destructive aria-pressed:bg-destructive-soft aria-pressed:text-destructive"
              onClick={() => setSeverityFilter("blocking")}>阻断 {blockingCount}</Button>}
            {reviewCount > 0 && <Button type="button" size="xs" variant="outline" aria-pressed={severityFilter === "review"}
              className="rounded-full aria-pressed:border-warning aria-pressed:bg-warning-soft aria-pressed:text-warning"
              onClick={() => setSeverityFilter("review")}>待核 {reviewCount}</Button>}
          </div>
          {audit.findings.length >= 4 && <Input aria-label="筛选发现" placeholder="按页或说明筛选…" value={query}
            onChange={(event) => setQuery(event.target.value)}
            className="h-7 min-w-32 flex-1 text-xs @min-[30rem]/canvas:max-w-60" />}
        </div>}
        {audit.findings.length > 0 && visible.length === 0 ? (
          <div className="flex min-w-0 flex-wrap items-center gap-2 text-xs text-muted-foreground">
            <span>无匹配发现</span>
            <Button type="button" size="xs" variant="outline" onClick={clearFilters}>清除筛选</Button>
          </div>
        ) : <FindingList findings={visible} variant="inset" renderAction={renderFigure} />}
      </> : <p className={muted}>未审计</p>}
      {audit?.findings.length === 0 && hasOrderChange && (
        <p className="mt-1 text-xs text-muted-foreground">独立复审无发现，不代表文件级次序变动已被人工确认。</p>
      )}
      {linkedPages.length > 0 && <>
        <Separator className="my-3" />
        <nav aria-label="复审发现所在工序页" className="flex min-w-0 flex-wrap items-start gap-x-3 gap-y-1">
          {linkedPages.map((page) => (
            <Button key={page.id} asChild size="sm" variant="link" className="h-auto min-w-0 px-0 text-left whitespace-normal">
              <a href={routeHref({ page: "operation", operationId: page.operationId, pageId: page.id })}>
                <span className="min-w-0 wrap-anywhere">定位 · {page.sheetName}</span><ArrowRight data-icon="inline-end" />
              </a>
            </Button>
          ))}
        </nav>
      </>}
    </WorkbenchSection>
  );
}

function isWorkbookChange(change: FileChange) {
  return change.kind === "fileOnly" && change.pageId == null;
}

function ReviewChanges({ revision, diff, pages, gate, confirmations, focusRef }: {
  revision: Revision; diff?: FileDiff; pages: Page[]; gate?: RevisionGate; confirmations: readonly Confirmation[];
  focusRef?: Ref<HTMLDivElement>;
}) {
  const parent = revision.parent;
  const hasChanges = Boolean(diff?.changes.length);
  const confirmed = confirmations.some((entry) => entry.revision === revision.number && entry.sha256 === revision.file.sha256);
  const evidenceStatus = (change: FileChange): ReviewEvidenceStatus => {
    if (confirmed) return "confirmed";
    if (change.kind === "fileOnly" && gate?.unchecked.some((item) => item.kind === "fileOnly" &&
      item.pageId === change.pageId && item.description === change.description)) return "unchecked";
    return "unknown";
  };
  const changes = diff?.changes ?? [];
  const [changeFilter, setChangeFilter] = useState<"all" | "unchecked">("all");
  const [query, setQuery] = useState("");
  const isUncovered = (change: FileChange) => change.kind === "field" ? !change.covered : evidenceStatus(change) !== "confirmed";
  const uncovered = changes.filter(isUncovered).length;
  const keyword = query.trim().toLowerCase();
  const visible = changes.filter((change) => {
    if (changeFilter === "unchecked" && !isUncovered(change)) return false;
    if (!keyword) return true;
    const page = change.pageId ? pages.find((item) => item.id === change.pageId) : undefined;
    return [
      change.pageId ?? "", page?.sheetName ?? "",
      change.kind === "field" ? refLabel(change.field) : "",
      change.kind === "field" ? change.before : "",
      change.kind === "field" ? change.after : "",
      change.kind === "fileOnly" ? change.description : "",
    ].join("\n").toLowerCase().includes(keyword);
  });
  const clearFilters = () => { setChangeFilter("all"); setQuery(""); };
  const groups = [
    { label: "工作簿级证据", rows: visible.filter(isWorkbookChange) },
    { label: "工作表与字段证据", rows: visible.filter((change) => !isWorkbookChange(change)) },
  ].filter(({ rows }) => rows.length > 0);
  return (
    <div ref={focusRef} role="group" aria-label="当前修订的文件证据" tabIndex={-1}
      className="min-w-0 scroll-mt-3 rounded-lg focus-visible:outline-2 focus-visible:-outline-offset-2 focus-visible:outline-ring">
      <WorkbenchSection title="文件差异" meta={parent !== undefined && <code className="text-xs">R{parent} → R{revision.number}</code>}
        bodyClassName={hasChanges ? "-mx-4 -mb-4 border-t" : undefined}>
        {parent === undefined ? <p className={muted}>初始修订</p> : !diff ? <p className={muted}>无对比记录</p>
          : !diff.changes.length ? <p className={muted}>与上一修订无差异</p> : <>
            {changes.length >= 2 && <div className="flex min-w-0 flex-wrap items-center gap-2 bg-muted/20 px-4 py-2">
              <div role="group" aria-label="筛选文件差异" className="flex min-w-0 flex-wrap items-center gap-1">
                <Button type="button" size="xs" variant="outline" aria-pressed={changeFilter === "all"}
                  className="rounded-full aria-pressed:border-primary aria-pressed:bg-primary-soft aria-pressed:text-primary"
                  onClick={() => setChangeFilter("all")}>全部 {changes.length}</Button>
                {uncovered > 0 && <Button type="button" size="xs" variant="outline" aria-pressed={changeFilter === "unchecked"}
                  className="rounded-full aria-pressed:border-warning aria-pressed:bg-warning-soft aria-pressed:text-warning"
                  onClick={() => setChangeFilter("unchecked")}>仅看未覆盖 {uncovered}</Button>}
              </div>
              {changes.length >= 4 && <Input aria-label="筛选差异" placeholder="按工作表或字段筛选…" value={query}
                onChange={(event) => setQuery(event.target.value)}
                className="h-7 min-w-32 flex-1 text-xs @min-[30rem]/canvas:max-w-60" />}
            </div>}
            {visible.length === 0 ? (
              <div className="flex min-w-0 flex-wrap items-center gap-2 px-4 py-3 text-xs text-muted-foreground">
                <span>无匹配差异</span>
                <Button type="button" size="xs" variant="outline" onClick={clearFilters}>清除筛选</Button>
              </div>
            ) : (
              <div className="divide-y">
                {groups.map(({ label, rows }) => <div key={label} className="min-w-0">
                  {groups.length > 1 && <h3 className="bg-muted/30 px-4 py-1.5 text-xs font-semibold text-muted-foreground">{label}</h3>}
                  <ul aria-label={label} className="divide-y">
                    {rows.map((change, index) => <WorkbookChange key={index} change={change} pages={pages} status={evidenceStatus(change)} />)}
                  </ul>
                </div>)}
              </div>
            )}
          </>}
      </WorkbenchSection>
    </div>
  );
}

type SignoffProps = {
  revision: Revision;
  gate?: RevisionGate;
  audit?: AuditResult;
  signatures: readonly Signature[];
  confirmations: readonly Confirmation[];
  pages: Page[];
  comments: readonly Comment[];
  isLatest: boolean;
  onSign?: SignHandler;
  onConfirm?: ConfirmHandler;
};

function SigningLedger({
  revision, gate, audit, signatures, confirmations, pages, comments, isLatest, onSign, onConfirm,
}: SignoffProps) {
  const signButton = useRef<HTMLButtonElement>(null);
  const confirmButton = useRef<HTMLButtonElement>(null);
  const decisionKey = (action: SignRole | "confirm") => `${revision.number}/${action}`;
  const confirmKey = decisionKey("confirm");
  const currentButton = (button: HTMLButtonElement | null, key: string) =>
    button?.dataset.reviewDecision === key ? button : null;
  const drafts = audit?.findings.filter(isDraftFinding) ?? [];
  const draftPages = [...new Set(drafts.flatMap((finding) => finding.pageId ?? []))];
  const nextRole = signOrder.find((role) => !signatures.some((item) => item.role === role));
  const signKey = nextRole ? decisionKey(nextRole) : "";
  const verified = countVerifiedArchiveSignatures(revision, signatures);
  const verifiedRoles = new Set(signOrder.filter((role) => signatures.some((item) =>
    item.revision === revision.number && item.role === role && item.sha256 === revision.file.sha256)));
  const needsConfirmation = isLatest && gate?.gate === "needsConfirmation";
  return (
    <WorkbenchSection title="人工签审" meta={`已核验 ${verified} / ${signOrder.length} 个角色`}>
      {isLatest && nextRole && <div className="mb-3 flex min-w-0 flex-col items-start gap-2 rounded-md border bg-muted/30 px-3 py-2.5">
        <div className="flex max-w-full min-w-0 flex-wrap items-center gap-2">
          <Button ref={signButton} data-review-decision={signKey} type="button" size="sm" variant="outline"
            disabled={gate?.gate !== "ready" || drafts.length > 0 || !onSign}
            onClick={() => onSign?.(revision.number, nextRole, () => currentButton(signButton.current, signKey))}>
            <PenLine data-icon="inline-start" />签署 · {signRoleLabels[nextRole]}
          </Button>
          {drafts.length > 0 ? <p className="text-xs text-warning">有草稿，确认后才能署名</p>
            : <GateReason gate={gate?.gate} comments={comments} />}
        </div>
        {draftPages.length > 0 && <div className="flex min-w-0 flex-wrap gap-x-3 gap-y-1">
          {draftPages.map((pageId) => {
            const location = pageLocation(pageId, pages);
            return location ? <Button key={pageId} asChild variant="link" size="sm" className="h-auto min-w-0 px-0 text-left whitespace-normal">
              <a href={location.href} className="wrap-anywhere">看差异 · {location.name}</a>
            </Button> : <span key={pageId} className={cn(muted, "wrap-anywhere")}>工序页不可用 · {pageId}</span>;
          })}
        </div>}
      </div>}
      {(needsConfirmation || confirmations.length > 0) && <div className="mb-3 flex min-w-0 flex-col gap-2">
        <div className="flex min-w-0 flex-wrap items-center justify-between gap-2">
          <h3 className="text-xs font-semibold">改动确认</h3>
          {needsConfirmation && gate.unchecked.length > 0 && <WorkbenchStatus tone="warning">待核对 {gate.unchecked.length} 项</WorkbenchStatus>}
        </div>
        {confirmations.length > 0 ? (
          <ul className="divide-y rounded-md border">
            {confirmations.map((item) => (
              <li key={`${item.name}-${item.confirmedAt}`} className="flex min-w-0 flex-wrap items-baseline justify-between gap-x-2 gap-y-1 px-3 py-2 text-xs">
                <strong className="min-w-0 wrap-anywhere">{item.name}</strong>
                <time dateTime={item.confirmedAt} className={muted}>{formatDateTime(item.confirmedAt)}</time>
                <DigestMatch sha256={item.sha256} revision={revision} />
                {item.note && <p className="min-w-0 basis-full text-muted-foreground wrap-anywhere">{item.note}</p>}
              </li>
            ))}
          </ul>
        ) : needsConfirmation && onConfirm ? (
          <Button ref={confirmButton} data-review-decision={confirmKey} size="sm" className="self-start"
            onClick={() => onConfirm(revision, () => currentButton(confirmButton.current, confirmKey))}>
            <ClipboardCheck data-icon="inline-start" />确认改动
          </Button>
        ) : <p className={muted}>未确认</p>}
      </div>}
      <div aria-hidden="true" className="mb-2 flex items-center gap-1">
        {signOrder.map((role) => (
          <span key={role} className={cn("h-1.5 min-w-0 flex-1 rounded-full",
            verifiedRoles.has(role) ? "bg-success" : role === nextRole ? "bg-primary/40" : "bg-muted")} />
        ))}
      </div>
      <ul aria-label="签署角色" className="divide-y rounded-md border">
        {signOrder.map((role) => {
          const signature = signatures.find((item) => item.role === role);
          const verifiedRole = verifiedRoles.has(role);
          const current = isLatest && role === nextRole;
          return (
            <li key={role} className={cn("grid min-w-0 grid-cols-[1rem_2.5rem_minmax(0,1fr)_auto] items-center gap-x-2 gap-y-1 px-3 py-2 text-xs",
              current && "bg-muted/35")}>
              {signature
                ? verifiedRole
                  ? <CircleCheck aria-hidden="true" className="size-3.5 shrink-0 text-success" />
                  : <CircleAlert aria-hidden="true" className="size-3.5 shrink-0 text-destructive" />
                : <CircleDashed aria-hidden="true" className="size-3.5 shrink-0 text-muted-foreground" />}
              <span className="col-start-2 text-muted-foreground">{signRoleLabels[role]}</span>
              {signature ? (
                <>
                  <strong className="col-start-3 min-w-0 wrap-anywhere">{signature.name}</strong>
                  <span className="col-start-4"><DigestMatch sha256={signature.sha256} revision={revision} /></span>
                  <time dateTime={signature.signedAt} className="col-start-3 col-end-5 text-muted-foreground">{formatDateTime(signature.signedAt)}</time>
                </>
              ) : <span className="col-start-4 text-muted-foreground">未签署</span>}
            </li>
          );
        })}
      </ul>
    </WorkbenchSection>
  );
}

export function ReviewDetails({ revision, diff, changesRef, audit, gate, pages, signatures, confirmations, isLatest, onSign, onConfirm, projectId, comments }: {
  revision: Revision; diff?: FileDiff; changesRef?: Ref<HTMLDivElement>; audit?: AuditResult; gate?: RevisionGate; pages: Page[];
  signatures: Signature[]; confirmations: Confirmation[]; isLatest: boolean; onSign?: SignHandler;
  onConfirm?: ConfirmHandler; projectId?: string; comments: Comment[];
}) {
  const showEvidenceFirst = audit?.verdict !== "blocked" && gate?.gate === "needsConfirmation"
    && !!diff?.changes.some(isWorkbookChange);
  const binding = `${revision.number}:${revision.file.sha256}`;
  const findings = <ReviewFindings key={`findings:${binding}`} audit={audit} pages={pages} isLatest={isLatest} revision={revision} projectId={projectId} hasOrderChange={!!diff?.changes.some(worksheetOrderEvidence)} />;
  const evidence = <ReviewChanges key={`evidence:${binding}`} revision={revision} diff={diff} pages={pages} gate={gate} confirmations={confirmations} focusRef={changesRef} />;
  return (
    <div className="grid min-w-0 items-start gap-4 @min-[51rem]/canvas:grid-cols-[minmax(0,1.55fr)_minmax(16.5rem,1fr)]">
      <div className="grid min-w-0 gap-4">
        {showEvidenceFirst ? <>{evidence}{findings}</> : <>{findings}{evidence}</>}
      </div>
      <div className="grid min-w-0 gap-4 [&>[data-slot=section]]:rounded-lg [&>[data-slot=section]]:border [&>[data-slot=section]]:bg-card [&>[data-slot=section]]:p-4">
        <SigningLedger revision={revision} gate={gate} audit={audit} signatures={signatures} confirmations={confirmations}
          pages={pages} comments={comments} isLatest={isLatest} onSign={onSign} onConfirm={onConfirm} />
        {isLatest && projectId && <ProjectComments projectId={projectId} comments={comments} pages={pages} />}
      </div>
    </div>
  );
}
