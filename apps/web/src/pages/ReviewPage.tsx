import { Badge, Button, Link, Table } from "@raystack/apsara";
import { ArrowRight, BadgeCheck, CircleCheck, CircleDashed, ClipboardCheck, Download, FileX, PenLine } from "lucide-react";
import type { ReactNode } from "react";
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

export type SignHandler = (revision: number, role: SignRole) => void;

function fileName(path: string): string {
  return path.split("/").pop() ?? path;
}

function DigestMatch({ sha256, revision }: { sha256: string; revision: Revision }) {
  const matches = sha256 === revision.file.sha256;
  return (
    <span className={matches ? "signature-digest is-ok" : "signature-digest is-bad"} title={sha256}>
      {matches ? <BadgeCheck size={14} /> : <FileX size={14} />}
      {matches ? "摘要一致" : "摘要不符"}
    </span>
  );
}

function operationOf(pageId: string, pages: Page[]): string {
  return pages.find((page) => page.id === pageId)?.operationId ?? pageId;
}

/** 签署按钮旁的原因；未解决的评论写明条数和所在页。 */
function gateReason(gate: Exclude<SignGate, "ready">, comments: Comment[]): string {
  if (gate !== "openComments") return signGateReasons[gate];
  const open = comments.filter((comment) => comment.state === "open");
  if (open.length === 0) return signGateReasons[gate];
  return `还有 ${open.length} 条未解决的评论，在 ${[...new Set(open.map((comment) => comment.pageId))].sort().join("、")}`;
}

function ChangeItem({ change, pages }: { change: FileChange; pages: Page[] }) {
  const operationId = change.pageId ? operationOf(change.pageId, pages) : null;
  const pageLink = change.pageId && operationId && (
    <a className="change-page" href={routeHref({ page: "operation", operationId })}>
      {change.pageId}
    </a>
  );
  if (change.kind === "fileOnly") {
    return (
      <li className="change change--file">
        <div className="change-head">
          {pageLink}
          <span className="change-field">仅文件</span>
        </div>
        <p className="change-desc">{change.description}</p>
      </li>
    );
  }
  return (
    <li className="change">
      <div className="change-head">
        {pageLink}
        <span className="change-field">{refLabel(change.field)}</span>
        {change.covered ? (
          <Badge variant="neutral" size="micro" icon={<CircleCheck size={11} />}>
            规则覆盖
          </Badge>
        ) : (
          <Badge variant="warning" size="micro" icon={<CircleDashed size={11} />}>
            待人工核对
          </Badge>
        )}
      </div>
      <div className="change-values">
        <span className="change-before">{change.before || "（空）"}</span>
        <ArrowRight size={14} className="change-arrow" aria-label="改为" />
        <span className="change-after">{change.after || "（空）"}</span>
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
    <div className="review-detail">
      <Section
        title={revision.parent === undefined ? "差异" : `差异 修订 ${revision.parent} → ${revision.number}`}
        count={diff?.changes.length}
      >
        {revision.parent === undefined ? (
          <p className="sop-none">初始修订</p>
        ) : diff && diff.changes.length > 0 ? (
          <ul className="change-list">
            {diff.changes.map((change, index) => (
              <ChangeItem key={index} change={change} pages={pages} />
            ))}
          </ul>
        ) : (
          <p className="sop-none">无差异记录</p>
        )}
      </Section>
      <div className="review-detail-side">
        {(confirmations.length > 0 || gate.gate === "needsConfirmation") && (
          <Section title="确认" count={confirmations.length}>
            {confirmations.length === 0 ? (
              isLatest && onConfirm
                ? <Button size="small" leadingIcon={<ClipboardCheck size={14} />} onClick={() => onConfirm(revision)}>确认改动</Button>
                : <p className="sop-none">未确认</p>
            ) : (
              <ul className="signature-list">
                {confirmations.map((confirmation) => (
                  <li key={`${confirmation.name}-${confirmation.confirmedAt}`} className="signature">
                    <span className="signature-role">确认</span>
                    <span className="signature-name">
                      {confirmation.name}
                      {confirmation.note && <span className="confirmation-note">{confirmation.note}</span>}
                    </span>
                    <span className="signature-time">{formatDateTime(confirmation.confirmedAt)}</span>
                    <DigestMatch sha256={confirmation.sha256} revision={revision} />
                  </li>
                ))}
              </ul>
            )}
          </Section>
        )}
        <Section title="审计" aside={audit && <VerdictBadge verdict={audit.verdict} />}>
          {audit ? <FindingList findings={audit.findings} /> : <p className="sop-none">未审计</p>}
        </Section>
        {isLatest && projectId && <ProjectComments projectId={projectId} comments={comments} pages={pages} />}
        <Section title="署名" count={signatures.length} aside={<GateBadge gate={gate.gate} />}>
          {signatures.length === 0 ? (
            <p className="sop-none">未签署</p>
          ) : (
            <ul className="signature-list">
              {signatures.map((signature) => (
                <li key={`${signature.role}-${signature.signedAt}`} className="signature">
                  <span className="signature-role">{signRoleLabels[signature.role]}</span>
                  <span className="signature-name">{signature.name}</span>
                  <span className="signature-time">{formatDateTime(signature.signedAt)}</span>
                  <DigestMatch sha256={signature.sha256} revision={revision} />
                </li>
              ))}
            </ul>
          )}
          {nextRole && isLatest && (
            <div className="sign-action">
              <Button
                size="small"
                leadingIcon={<PenLine size={14} />}
                disabled={gate.gate !== "ready" || draftPages.length > 0 || !onSign}
                onClick={() => onSign?.(revision.number, nextRole)}
              >
                签署 · {signRoleLabels[nextRole]}
              </Button>
              {draftPages.length > 0 ? (
                <>
                  <span className="sign-reason sign-reason--draft">{draftSignReason}</span>
                  {draftPages.map((pageId) => (
                    <Link key={pageId} href={routeHref({ page: "operation", operationId: operationOf(pageId, pages) })}>
                      看差异 · {pageId}
                    </Link>
                  ))}
                </>
              ) : (
                gate.gate !== "ready" && <span className={`sign-reason sign-reason--${gate.gate}`}>{gateReason(gate.gate, comments)}</span>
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
  const current = history.revisions.find((item) => item.number === revision) ?? latest;
  const currentGate = current && review.gates.find((item) => item.revision === current.number);
  return (
    <div className="review-layout">
      <div className="review-subject">
        <code>{history.subject}</code>
        {actions}
      </div>
      <div className="revision-table-frame">
        <Table className="revision-table">
          <Table.Header>
            <Table.Row>
              <Table.Head>修订</Table.Head>
              <Table.Head>来源</Table.Head>
              <Table.Head className="num">大小</Table.Head>
              <Table.Head>SHA-256</Table.Head>
              <Table.Head>创建</Table.Head>
              <Table.Head>上一修订</Table.Head>
              <Table.Head>审计</Table.Head>
              <Table.Head>签署</Table.Head>
              <Table.Head className="num">署名</Table.Head>
              <Table.Head className="col-action">文件</Table.Head>
            </Table.Row>
          </Table.Header>
          <Table.Body>
            {[...history.revisions]
              .sort((a, b) => b.number - a.number)
              .map((item) => {
                const audit = history.audits.find((entry) => entry.revision === item.number);
                const gate = review.gates.find((entry) => entry.revision === item.number);
                const signed = history.signatures.filter((entry) => entry.revision === item.number).length;
                const selected = item.number === current?.number;
                return (
                  <Table.Row
                    key={item.number}
                    interactive
                    className={selected ? "is-selected" : undefined}
                    aria-selected={selected}
                    onClick={() => navigate({ page: "review", revision: item.number })}
                  >
                    <Table.Cell>
                      <span className="revision-number">{item.number}</span>
                    </Table.Cell>
                    <Table.Cell>
                      {originLabel(item.origin)}
                      {item.origin.kind === "excelReturn" && <span className="muted"> · {item.origin.fileName}</span>}
                    </Table.Cell>
                    <Table.Cell className="num">{formatBytes(item.file.size)}</Table.Cell>
                    <Table.Cell>
                      <code title={item.file.sha256}>{item.file.sha256.slice(0, 8)}</code>
                    </Table.Cell>
                    <Table.Cell className="nowrap">{formatDateTime(item.createdAt)}</Table.Cell>
                    <Table.Cell className="muted">{item.parent ?? "—"}</Table.Cell>
                    <Table.Cell>{audit ? <VerdictBadge verdict={audit.verdict} /> : <span className="muted">—</span>}</Table.Cell>
                    <Table.Cell>{gate && <GateBadge gate={gate.gate} />}</Table.Cell>
                    <Table.Cell className="num">{signed}</Table.Cell>
                    <Table.Cell className="col-action">
                      <Link
                        href={fileUrl ? fileUrl(item) : fixtureUrl(item.file.path)}
                        download={fileUrl ? undefined : fileName(item.file.path)}
                        className="download-link"
                        onClick={(event) => event.stopPropagation()}
                      >
                        <Download size={14} />
                        {fileUrl ? "下载 XLSX" : fileName(item.file.path)}
                      </Link>
                    </Table.Cell>
                  </Table.Row>
                );
              })}
          </Table.Body>
        </Table>
      </div>
      {current && currentGate && (
        <RevisionDetail review={review} revision={current} gate={currentGate} pages={pages}
          isLatest={current.number === latest?.number} onSign={onSign} onConfirm={onConfirm}
          projectId={projectId} comments={comments} />
      )}
      {!current && projectId && <ProjectComments projectId={projectId} comments={comments} pages={pages} />}
    </div>
  );
}
