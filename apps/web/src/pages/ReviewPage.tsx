import { FileSpreadsheet } from "lucide-react";
import { useLayoutEffect, useRef, type ReactNode } from "react";
import { Button } from "@/components/ui/button";
import { WorkbenchPageHeader, WorkbenchState } from "@/components/workbench";
import type { Comment } from "../model/Comment";
import type { Page } from "../model/Page";
import type { Revision } from "../model/Revision";
import type { ReviewState } from "../model/ReviewState";
import { fixtureUrl } from "../data/fixtures";
import { routeHref } from "../lib/route";
import { ProjectComments } from "./operation/CommentSection";
import { isDraftFinding } from "./operation/drafts";
import { ReviewDetails, type ConfirmHandler, type SignHandler } from "./review/ReviewDetails";
import { countVerifiedArchiveSignatures } from "./review/archiveSignatures";
import { WorkbookRevision } from "./review/WorkbookRevision";
import { ReviewPendingFigures } from "./review/ReviewPendingFigures";

type ReviewPageProps = {
  review: ReviewState;
  pages: Page[];
  revision?: number;
  onSign?: SignHandler;
  onConfirm?: ConfirmHandler;
  fileUrl?: (revision: Revision) => string;
  /** 当前修订的项目操作；历史修订只读。 */
  actions?: ReactNode;
  emptyAction?: ReactNode;
  notice?: ReactNode;
  updateActions?: ReactNode;
  projectName?: string;
  /** 在线项目提供，用来列出和处理未解决的评论；Demo 为空。 */
  projectId?: string;
  comments?: Comment[];
  restoreFocus?: () => boolean;
};

export function ReviewPage({
  review, pages, revision, onSign, onConfirm, fileUrl, actions, emptyAction, notice, updateActions, projectId, projectName, comments = [], restoreFocus,
}: ReviewPageProps) {
  const recoveryTitle = useRef<HTMLSpanElement>(null);
  useLayoutEffect(() => {
    if (restoreFocus?.() && document.activeElement === document.body) recoveryTitle.current?.focus();
  }, [restoreFocus]);
  const { history } = review;
  const revisions = [...history.revisions].sort((a, b) => b.number - a.number);
  const latest = revisions[0];
  const current = revision === undefined ? latest : revisions.find((item) => item.number === revision);
  const number = current?.number;
  const isLatest = number !== undefined && number === latest?.number;
  const gate = review.gates.find((item) => item.revision === number);
  const signatures = history.signatures.filter((item) => item.revision === number);
  const diff = history.diffs.find((item) => item.to === number && item.from === current?.parent);
  const audit = history.audits.find((item) => item.revision === number);
  const freshness = review.workbookFreshness?.find((item) => item.revision === number)?.state ?? "unknown";
  const verdicts = new Map(history.audits.map((item) => [item.revision, item.verdict]));
  const filesEvidence = useRef<HTMLDivElement>(null);

  return (
    <div className="mx-auto flex min-h-full w-full max-w-6xl flex-col gap-5 bg-background px-4 py-5 @min-[40rem]/canvas:px-6">
      <WorkbenchPageHeader title={<span ref={recoveryTitle} tabIndex={-1} className="rounded-sm focus-visible:outline-2 focus-visible:outline-ring">工作簿与复审</span>} meta={projectName ?? (!current ? history.subject : undefined)} />
      {notice}
      {current && latest ? (
        <>
          <WorkbookRevision current={current} latest={latest} updateActions={updateActions} revisions={revisions} verdicts={verdicts} gate={gate} diff={diff}
            verifiedSignatureCount={countVerifiedArchiveSignatures(current, signatures)}
            hasDrafts={Boolean(audit?.findings.some(isDraftFinding))} freshness={freshness} subject={history.subject}
            projectId={projectId} href={fileUrl?.(current) ?? fixtureUrl(current.file.path)} useDownloadAttribute={!fileUrl} actions={actions}
            onViewChanges={diff?.changes.length ? () => filesEvidence.current?.focus() : undefined} />
          {isLatest && projectId && gate?.gate !== "ready" &&
            <ReviewPendingFigures audit={audit} pages={pages} revision={current} projectId={projectId} />}
          <ReviewDetails revision={current} diff={diff} changesRef={filesEvidence} audit={audit} gate={gate} pages={pages} isLatest={isLatest}
            signatures={signatures}
            confirmations={history.confirmations.filter((item) => item.revision === number)}
            projectId={projectId} comments={comments} onSign={onSign} onConfirm={onConfirm} />
        </>
      ) : (
        <>
          <WorkbenchState className="rounded-lg border bg-card" kind="empty"
            title={revision === undefined ? "还没有修订" : `找不到修订 R${revision}`}
            actions={latest ? <Button asChild size="sm" variant="outline">
              <a href={routeHref({ page: "review", revision: latest.number })}><FileSpreadsheet data-icon="inline-start" />查看最新修订</a>
            </Button> : <div className="flex flex-wrap justify-center gap-2">{revision === undefined && actions}{emptyAction}</div>} />
          {!latest && revision === undefined && projectId && <ProjectComments projectId={projectId} comments={comments} pages={pages} />}
        </>
      )}
    </div>
  );
}
