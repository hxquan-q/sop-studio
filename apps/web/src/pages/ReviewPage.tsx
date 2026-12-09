import { ArrowRight, BadgeCheck, ChevronDown, CircleCheck, CircleDashed, ClipboardCheck, Download, FileSpreadsheet, FileX, PenLine } from "lucide-react";
import type { ReactNode } from "react";
import { cn } from "@/lib/utils";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Collapsible, CollapsibleContent, CollapsibleTrigger } from "@/components/ui/collapsible";
import { Empty, EmptyContent, EmptyHeader, EmptyMedia, EmptyTitle } from "@/components/ui/empty";
import { Item, ItemActions, ItemContent, ItemDescription, ItemMedia, ItemTitle } from "@/components/ui/item";
import { Separator } from "@/components/ui/separator";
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
import { routeHref } from "../lib/route";
import { ProjectComments } from "./operation/CommentSection";
import { isDraftFinding } from "./operation/drafts";

const signOrder: SignRole[] = ["drafter", "reviewer", "rechecker", "approver"];

const draftSignReason = "有草稿，确认后才能署名";

const reasonTones: Partial<Record<SignGate, string>> = {
  blocked: "text-destructive",
  needsConfirmation: "text-warning",
};

const none = "text-sm text-muted-foreground";
const signatureRow = "grid grid-cols-[auto_minmax(0,1fr)] items-baseline gap-x-3 gap-y-1 border-t py-2 @min-[44rem]/canvas:grid-cols-[64px_minmax(0,1fr)_auto_auto]";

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
      <div className="flex flex-wrap items-center gap-2 font-mono text-xs">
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
  gate: RevisionGate;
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
  const draftPages = [...new Set(audit?.findings.filter(isDraftFinding).flatMap((finding) => finding.pageId ?? []) ?? [])];
  return (
    <div className="grid grid-cols-[minmax(0,1.2fr)_minmax(0,1fr)] items-start gap-4 @max-[880px]/canvas:grid-cols-1">
      <div className="grid min-w-0 gap-4 *:rounded-lg *:border *:bg-card *:p-4">
        <Section title="独立复审" aside={audit && <VerdictBadge verdict={audit.verdict} />}>
          {audit ? <FindingList findings={audit.findings} /> : <p className={none}>未审计</p>}
        </Section>
        <Section title={revision.parent === undefined ? "差异" : `差异 R${revision.parent} → R${revision.number}`}
          count={diff?.changes.length}>
          {revision.parent === undefined ? (
            <p className={none}>初始修订</p>
          ) : diff && diff.changes.length > 0 ? (
            <ul className="grid text-sm">
              {diff.changes.map((change, index) => <ChangeItem key={index} change={change} pages={pages} />)}
            </ul>
          ) : (
            <p className={none}>无差异记录</p>
          )}
        </Section>
      </div>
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
                    const href = pageHref(pageId, pages);
                    return href && <Button key={pageId} asChild variant="link" size="sm" className="h-auto px-0">
                      <a href={href}>看差异 · {pages.find((page) => page.id === pageId)?.sheetName ?? pageId}</a>
                    </Button>;
                  })}
                </>
              ) : (
                gate.gate !== "ready" && (
                  <span className={reasonTones[gate.gate] ?? "text-muted-foreground"}>{gateReason(gate.gate, comments)}</span>
                )
              )}
            </div>
          )}
          {updateActions && <div className="flex flex-wrap gap-2 border-t pt-3">{updateActions}</div>}
        </Section>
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
  const currentGate = current && review.gates.find((item) => item.revision === current.number);
  const currentAudit = current && history.audits.find((item) => item.revision === current.number);
  const download = (item: Revision) => fileUrl ? fileUrl(item) : fixtureUrl(item.file.path);
  return (
    <div className="mx-auto flex min-h-full w-full max-w-6xl flex-col gap-4 bg-canvas px-3 py-4 @min-[40rem]/canvas:px-5">
      <header className="flex flex-wrap items-center justify-between gap-2">
        <div className="min-w-0 flex-1">
          <h1 className="text-base font-semibold">工作簿与复审</h1>
          {history.subject && <p className="truncate font-mono text-xs text-muted-foreground" title={history.subject}>{history.subject}</p>}
        </div>
        {actions && <div className="flex flex-wrap items-center gap-2" aria-label="工作簿操作">{actions}</div>}
      </header>
      {notice}
      {current && (
        <Item variant="outline" size="sm" className="bg-card" role="region" aria-label={`当前修订 R${current.number}`}>
          <ItemMedia variant="icon" className="text-primary"><FileSpreadsheet aria-hidden="true" /></ItemMedia>
          <ItemContent className="min-w-0">
            <ItemTitle className="font-mono text-xs">R{current.number} {current.number === latest?.number
              ? <Badge variant="outline" className="font-sans text-muted-foreground">最新</Badge>
              : <Badge variant="secondary" className="font-sans">历史修订</Badge>}</ItemTitle>
            <ItemDescription className="font-mono">{originLabel(current.origin)} · {formatDateTime(current.createdAt)} · {formatBytes(current.file.size)}</ItemDescription>
          </ItemContent>
          <ItemActions className="flex-wrap">
            {currentAudit && <VerdictBadge verdict={currentAudit.verdict} />}
            <Button asChild size="sm">
              <a href={download(current)} download={fileUrl ? undefined : fileName(current.file.path)}>
                <Download data-icon="inline-start" />下载 XLSX
              </a>
            </Button>
          </ItemActions>
        </Item>
      )}
      {!current && (
        <Empty className="border bg-card">
          <EmptyHeader>
            <EmptyMedia variant="icon"><FileSpreadsheet /></EmptyMedia>
            <EmptyTitle>{revision === undefined ? "还没有修订" : `找不到修订 R${revision}`}</EmptyTitle>
          </EmptyHeader>
          {revision !== undefined && latest ? <EmptyContent><Button asChild size="sm" variant="outline">
            <a href={routeHref({ page: "review", revision: latest.number })}>查看最新修订</a>
          </Button></EmptyContent> : emptyAction && <EmptyContent>{emptyAction}</EmptyContent>}
        </Empty>
      )}
      {current && currentGate && (
        <RevisionDetail review={review} revision={current} gate={currentGate} pages={pages}
          isLatest={current.number === latest?.number} onSign={onSign} onConfirm={onConfirm}
          projectId={projectId} comments={comments} updateActions={updateActions} />
      )}
      {!current && projectId && <ProjectComments projectId={projectId} comments={comments} pages={pages} />}
      {history.revisions.length > 0 && (
        <Collapsible className="group/history overflow-hidden rounded-lg border bg-card">
          <CollapsibleTrigger asChild>
            <Button variant="ghost" className="w-full justify-start rounded-none px-3">
              修订历史 <span className="text-xs text-muted-foreground">{history.revisions.length}</span>
              <ChevronDown className="ml-auto group-data-[state=open]/history:rotate-180" data-icon="inline-end" />
            </Button>
          </CollapsibleTrigger>
          <CollapsibleContent>
          <Separator />
          <Table aria-label="修订历史">
            <TableHeader>
              <TableRow>
                <TableHead>修订</TableHead>
                <TableHead>来源</TableHead>
                <TableHead className="text-right @max-[640px]/canvas:hidden">大小</TableHead>
                <TableHead className="@max-[1000px]/canvas:hidden">SHA-256</TableHead>
                <TableHead className="@max-[640px]/canvas:hidden">创建</TableHead>
                <TableHead className="@max-[820px]/canvas:hidden">上一修订</TableHead>
                <TableHead>审计</TableHead>
                <TableHead>签署</TableHead>
                <TableHead className="text-right @max-[640px]/canvas:hidden">署名</TableHead>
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
                      className="aria-selected:bg-primary-soft"
                      aria-selected={selected}
                    >
                      <TableCell>
                        <Button asChild variant="link" size="sm" className="h-auto px-0 font-mono text-xs">
                          <a href={routeHref({ page: "review", revision: item.number })} aria-current={selected ? "page" : undefined}
                            aria-label={`查看修订 R${item.number}`}>R{item.number}</a>
                        </Button>
                      </TableCell>
                      <TableCell className="max-w-28 @min-[40rem]/canvas:max-w-56">
                        <span className="block truncate" title={item.origin.kind === "excelReturn" ? item.origin.fileName : undefined}>
                          {originLabel(item.origin)}
                          {item.origin.kind === "excelReturn" && <span className="text-muted-foreground"> · {item.origin.fileName}</span>}
                        </span>
                      </TableCell>
                      <TableCell className="text-right @max-[640px]/canvas:hidden">{formatBytes(item.file.size)}</TableCell>
                      <TableCell className="@max-[1000px]/canvas:hidden">
                        <code className="font-mono text-xs" title={item.file.sha256}>{item.file.sha256.slice(0, 8)}</code>
                      </TableCell>
                      <TableCell className="whitespace-nowrap @max-[640px]/canvas:hidden">{formatDateTime(item.createdAt)}</TableCell>
                      <TableCell className="text-muted-foreground @max-[820px]/canvas:hidden">{item.parent ?? "—"}</TableCell>
                      <TableCell>{audit ? <VerdictBadge verdict={audit.verdict} /> : <span className="text-muted-foreground">—</span>}</TableCell>
                      <TableCell>{gate && <GateBadge gate={gate.gate} />}</TableCell>
                      <TableCell className="text-right @max-[640px]/canvas:hidden">{signed}</TableCell>
                      <TableCell className="text-right @max-[640px]/canvas:hidden">
                        <Button asChild variant="link" size="sm" className="h-auto px-0">
                          <a
                            href={download(item)}
                            download={fileUrl ? undefined : fileName(item.file.path)}
                            aria-label={`下载修订 R${item.number} XLSX`}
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
          </CollapsibleContent>
        </Collapsible>
      )}
    </div>
  );
}
