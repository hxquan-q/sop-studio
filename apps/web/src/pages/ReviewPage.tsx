import { ArrowRight, BadgeCheck, CircleCheck, CircleDashed, ClipboardCheck, Download, FileSpreadsheet, FileX, PenLine } from "lucide-react";
import type { ReactNode } from "react";
import { cn } from "@/lib/utils";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Empty, EmptyHeader, EmptyMedia, EmptyTitle } from "@/components/ui/empty";
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from "@/components/ui/table";
import type { Comment } from "../model/Comment";
import type { FileChange } from "../model/FileChange";
import type { Page } from "../model/Page";
import type { Revision } from "../model/Revision";
import type { RevisionGate } from "../model/RevisionGate";
import type { ReviewState } from "../model/ReviewState";
import type { SignGate } from "../model/SignGate";
import type { SignRole } from "../model/SignRole";
import { FindingList } from "../components/FindingList";
import { Section } from "../components/Section";
import { SourceList } from "../components/SourceList";
import { GateBadge, VerdictBadge } from "../components/VerdictBadge";
import { fixtureUrl } from "../data/fixtures";
import { formatBytes, formatDateTime, originLabel, refLabel, signGateReasons, signRoleLabels } from "../lib/labels";
import { navigate, routeHref } from "../lib/route";
import { ProjectComments } from "./operation/CommentSection";
import { isDraftFinding } from "./operation/drafts";

const signOrder: SignRole[] = ["drafter", "reviewer", "rechecker", "approver"];

const draftSignReason = "有草稿，确认后才能署名";

const reasonTones: Partial<Record<SignGate, string>> = {
  blocked: "text-destructive",
  needsConfirmation: "text-warning",
};

const none = "text-sm text-muted-foreground";
const signatureRow = "grid grid-cols-[64px_minmax(0,1fr)_auto_auto] items-center gap-3 border-t py-2";

export type SignHandler = (revision: number, role: SignRole) => void;

function fileName(path: string): string {
  return path.split("/").pop() ?? path;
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

function currentPageHref(page: Page): string {
  return routeHref({ page: "operation", operationId: page.operationId, pageId: page.id });
}

/** 签署按钮旁的原因；未解决的评论写明条数和所在页。 */
function gateReason(gate: Exclude<SignGate, "ready">, comments: Comment[]): string {
  if (gate !== "openComments") return signGateReasons[gate];
  const open = comments.filter((comment) => comment.state === "open");
  if (open.length === 0) return signGateReasons[gate];
  return `还有 ${open.length} 条未解决的评论，在 ${[...new Set(open.map((comment) => comment.pageId))].sort().join("、")}`;
}

function ChangeItem({ change, pages }: { change: FileChange; pages: Page[] }) {
  const page = change.pageId ? pages.find(({ id }) => id === change.pageId) : undefined;
  const pageRef = page ? (
    <a className="max-w-full text-xs font-semibold text-primary wrap-anywhere hover:underline" href={currentPageHref(page)}>
      当前工序页 · {page.sheetName || page.id}
    </a>
  ) : change.pageId ? (
    <code className="max-w-full font-mono text-xs text-muted-foreground wrap-anywhere">{change.pageId}</code>
  ) : null;
  if (change.kind === "fileOnly") {
    return (
      <li className="grid gap-1.5 border-t py-2.5">
        <div className="flex flex-wrap items-center gap-2">
          {pageRef}
          <span className="text-muted-foreground">仅文件</span>
        </div>
        <p className="text-muted-foreground">{change.description}</p>
      </li>
    );
  }
  return (
    <li className="grid gap-1.5 border-t py-2.5">
      <div className="flex flex-wrap items-center gap-2">
        {pageRef}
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
      <div className="flex min-w-0 flex-wrap items-center gap-2 font-mono text-xs">
        <span className="min-w-0 max-w-full rounded-sm bg-destructive-soft px-1.5 py-px whitespace-pre-wrap text-destructive line-through decoration-destructive/50 wrap-anywhere">
          {change.before || "（空）"}
        </span>
        <ArrowRight className="size-3.5 shrink-0 text-muted-foreground" aria-label="改为" />
        <span className="min-w-0 max-w-full rounded-sm bg-success-soft px-1.5 py-px whitespace-pre-wrap text-success wrap-anywhere">{change.after || "（空）"}</span>
      </div>
      {change.source && <SourceList sources={[change.source]} />}
    </li>
  );
}

type DetailProps = {
  review: ReviewState;
  revision: Revision;
  gate: RevisionGate;
  pages: Page[];
  isLatest: boolean;
  onSign?: SignHandler;
  onConfirm?: (revision: Revision) => void;
  projectId?: string;
  comments: Comment[];
};

function RevisionDetail({ review: { history }, revision, gate, pages, isLatest, onSign, onConfirm, projectId, comments }: DetailProps) {
  const diff = history.diffs.find((item) => item.to === revision.number);
  const audit = history.audits.find((item) => item.revision === revision.number);
  const signatures = history.signatures.filter((item) => item.revision === revision.number);
  const confirmations = history.confirmations.filter((item) => item.revision === revision.number);
  const nextRole = signOrder.find((role) => !signatures.some((item) => item.role === role));
  const draftPages = audit?.findings.filter(isDraftFinding).flatMap((finding) => finding.pageId ?? []) ?? [];
  return (
    <div className="grid grid-cols-[minmax(0,1.2fr)_minmax(0,1fr)] items-start gap-4 @max-[880px]/canvas:grid-cols-1">
      <Section
        title={revision.parent === undefined ? "差异" : `差异 修订 ${revision.parent} → ${revision.number}`}
        count={diff?.changes.length}
        className="rounded-lg border bg-card p-4"
      >
        {revision.parent === undefined ? (
          <p className={none}>初始修订</p>
        ) : diff && diff.changes.length > 0 ? (
          <ul className="grid text-sm">
            {diff.changes.map((change, index) => (
              <ChangeItem key={index} change={change} pages={pages} />
            ))}
          </ul>
        ) : (
          <p className={none}>无差异记录</p>
        )}
      </Section>
      <div className="grid gap-4 *:rounded-lg *:border *:bg-card *:p-4">
        {(confirmations.length > 0 || gate.gate === "needsConfirmation") && (
          <Section title="确认" count={confirmations.length}>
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
          </Section>
        )}
        <Section title="审计" aside={audit && <VerdictBadge verdict={audit.verdict} />}>
          {audit ? <FindingList findings={audit.findings} /> : <p className={none}>未审计</p>}
        </Section>
        {isLatest && projectId && <ProjectComments projectId={projectId} comments={comments} pages={pages} />}
        <Section title="署名" count={signatures.length} aside={<GateBadge gate={gate.gate} />}>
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
                disabled={gate.gate !== "ready" || draftPages.length > 0 || !onSign}
                onClick={() => onSign?.(revision.number, nextRole)}
              >
                <PenLine data-icon="inline-start" />
                签署 · {signRoleLabels[nextRole]}
              </Button>
              {draftPages.length > 0 ? (
                <>
                  <span className="text-muted-foreground">{draftSignReason}</span>
                  {draftPages.map((pageId) => {
                    const page = pages.find(({ id }) => id === pageId);
                    return page ? (
                      <Button key={pageId} asChild variant="link" size="sm" className="h-auto min-w-0 max-w-full whitespace-normal px-0 wrap-anywhere">
                        <a href={currentPageHref(page)}>看差异 · {page.sheetName || page.id}</a>
                      </Button>
                    ) : (
                      <span key={pageId} className="max-w-full text-muted-foreground wrap-anywhere">工序页不可用 · {pageId}</span>
                    );
                  })}
                </>
              ) : (
                gate.gate !== "ready" && (
                  <span className={reasonTones[gate.gate] ?? "text-muted-foreground"}>{gateReason(gate.gate, comments)}</span>
                )
              )}
            </div>
          )}
        </Section>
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
  /** 在线项目提供，用来列出和处理未解决的评论；Demo 为空。 */
  projectId?: string;
  comments?: Comment[];
};

export function ReviewPage({ review, pages, revision, onSign, onConfirm, fileUrl, actions, projectId, comments = [] }: ReviewPageProps) {
  const { history } = review;
  const latest = history.revisions.reduce<Revision | undefined>(
    (best, item) => (!best || item.number > best.number ? item : best),
    undefined,
  );
  const current = revision === undefined ? latest : history.revisions.find((item) => item.number === revision);
  const isLatest = current !== undefined && current.number === latest?.number;
  const missing = revision !== undefined && !current;
  const currentGate = current && review.gates.find((item) => item.revision === current.number);
  return (
    <div className="grid h-full auto-rows-max content-start gap-4 overflow-auto bg-canvas px-6 pt-5 pb-10">
      {(history.subject || current) && (
        <div className="flex min-w-0 flex-wrap items-center justify-between gap-3">
          <div className="flex min-w-0 flex-wrap items-center gap-2">
            {history.subject && <code className="max-w-full truncate font-mono text-base font-semibold">{history.subject}</code>}
            {current && (
              <Badge variant={isLatest ? "secondary" : "outline"}>
                {isLatest ? `当前修订 R${current.number}` : `历史修订 R${current.number} · 只读`}
              </Badge>
            )}
          </div>
          {current && (
            <Button asChild variant="outline" size="sm" className="@min-[641px]/canvas:hidden">
              <a href={fileUrl ? fileUrl(current) : fixtureUrl(current.file.path)}
                download={fileUrl ? undefined : fileName(current.file.path)}
                aria-label={`下载修订 R${current.number} XLSX`}>
                <Download data-icon="inline-start" />下载 XLSX
              </a>
            </Button>
          )}
          {isLatest && actions}
        </div>
      )}
      {history.revisions.length === 0 ? (
        <Empty className="border bg-card">
          <EmptyHeader>
            <EmptyMedia variant="icon"><FileSpreadsheet /></EmptyMedia>
            <EmptyTitle>还没有修订</EmptyTitle>
          </EmptyHeader>
        </Empty>
      ) : (
        <div className="overflow-hidden rounded-lg border bg-card">
          <Table>
            <TableHeader>
              <TableRow>
                <TableHead>修订</TableHead>
                <TableHead>来源</TableHead>
                <TableHead className="text-right">大小</TableHead>
                <TableHead className="@max-[1000px]/canvas:hidden">SHA-256</TableHead>
                <TableHead>创建</TableHead>
                <TableHead className="@max-[820px]/canvas:hidden">上一修订</TableHead>
                <TableHead>审计</TableHead>
                <TableHead>签署</TableHead>
                <TableHead className="text-right">署名</TableHead>
                <TableHead className="text-right @max-[640px]/canvas:hidden">文件</TableHead>
              </TableRow>
            </TableHeader>
            <TableBody>
              {[...history.revisions]
                .sort((a, b) => b.number - a.number)
                .map((item) => {
                  const audit = history.audits.find((entry) => entry.revision === item.number);
                  const gate = review.gates.find((entry) => entry.revision === item.number);
                  const signed = history.signatures.filter((entry) => entry.revision === item.number).length;
                  const selected = item.number === current?.number;
                  return (
                    <TableRow
                      key={item.number}
                      className="cursor-pointer aria-selected:bg-primary-soft"
                      aria-selected={selected}
                      onClick={() => navigate({ page: "review", revision: item.number })}
                    >
                      <TableCell className="font-semibold">
                        <Button asChild variant="link" size="sm" className="h-auto min-h-8 px-1 font-semibold">
                          <a
                            href={routeHref({ page: "review", revision: item.number })}
                            aria-label={`修订 R${item.number}`}
                            aria-current={selected ? "page" : undefined}
                            onClick={(event) => event.stopPropagation()}
                          >
                            {item.number}
                          </a>
                        </Button>
                      </TableCell>
                      <TableCell className="max-w-56">
                        <span className="block truncate" title={item.origin.kind === "excelReturn" ? item.origin.fileName : undefined}>
                          {originLabel(item.origin)}
                          {item.origin.kind === "excelReturn" && <span className="text-muted-foreground"> · {item.origin.fileName}</span>}
                        </span>
                      </TableCell>
                      <TableCell className="text-right">{formatBytes(item.file.size)}</TableCell>
                      <TableCell className="@max-[1000px]/canvas:hidden">
                        <code className="font-mono text-xs" title={item.file.sha256}>{item.file.sha256.slice(0, 8)}</code>
                      </TableCell>
                      <TableCell className="whitespace-nowrap">{formatDateTime(item.createdAt)}</TableCell>
                      <TableCell className="text-muted-foreground @max-[820px]/canvas:hidden">{item.parent ?? "—"}</TableCell>
                      <TableCell>{audit ? <VerdictBadge verdict={audit.verdict} /> : <span className="text-muted-foreground">—</span>}</TableCell>
                      <TableCell>{gate && <GateBadge gate={gate.gate} />}</TableCell>
                      <TableCell className="text-right">{signed}</TableCell>
                      <TableCell className="text-right @max-[640px]/canvas:hidden">
                        <Button asChild variant="link" size="sm" className="h-auto px-0">
                          <a
                            href={fileUrl ? fileUrl(item) : fixtureUrl(item.file.path)}
                            download={fileUrl ? undefined : fileName(item.file.path)}
                            onClick={(event) => event.stopPropagation()}
                          >
                            <Download data-icon="inline-start" />
                            {fileUrl ? "下载 XLSX" : fileName(item.file.path)}
                          </a>
                        </Button>
                      </TableCell>
                    </TableRow>
                  );
                })}
            </TableBody>
          </Table>
        </div>
      )}
      {missing && latest && (
        <Empty className="border bg-card">
          <EmptyHeader>
            <EmptyMedia variant="icon"><FileX /></EmptyMedia>
            <EmptyTitle>未找到修订 R{revision}</EmptyTitle>
          </EmptyHeader>
          <Button asChild variant="outline" size="sm">
            <a href={routeHref({ page: "review", revision: latest.number })}>打开当前修订 R{latest.number}</a>
          </Button>
        </Empty>
      )}
      {current && currentGate && (
        <RevisionDetail review={review} revision={current} gate={currentGate} pages={pages}
          isLatest={isLatest} onSign={onSign} onConfirm={onConfirm}
          projectId={projectId} comments={comments} />
      )}
      {!current && !missing && projectId && <ProjectComments projectId={projectId} comments={comments} pages={pages} />}
    </div>
  );
}
