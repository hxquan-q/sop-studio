import { Button, EmptyState, IconButton, Spinner, Tabs } from "@raystack/apsara";
import { ChevronLeft, ChevronRight, FileText, GitCompare, Info, Lightbulb, MessageSquare, OctagonAlert, Star } from "lucide-react";
import { useEffect, useMemo, useRef, useState } from "react";
import type { Comment } from "../../model/Comment";
import type { CompanyLibrary } from "../../model/CompanyLibrary";
import type { FieldRef } from "../../model/FieldRef";
import type { Finding } from "../../model/Finding";
import type { IngestRecord } from "../../model/IngestRecord";
import type { Operation } from "../../model/Operation";
import type { Page } from "../../model/Page";
import type { Project } from "../../model/Project";
import type { ReviewHistory } from "../../model/ReviewHistory";
import type { RecipeUpdate } from "../../model/RecipeUpdate";
import { FieldList } from "../../components/FieldList";
import { Section } from "../../components/Section";
import { StateBadge, stateSummary } from "../../components/StateBadge";
import { operationKindLabels, sheetKindLabels } from "../../lib/labels";
import { navigate, routeHref } from "../../lib/route";
import type { useRenderJob } from "../../lib/useRenderJob";
import { CommentCount, CommentSection, openCount, useCommentDraft } from "./CommentSection";
import { DraftActions } from "./DraftActions";
import { draftSummary, isDraftFinding, type DraftCell } from "./drafts";
import { ChangeSection, FindingSection, Inspector, PageSection } from "./Inspector";
import { InspectorRail, type RailItem } from "./InspectorRail";
import { OperationStatus } from "./OperationStatus";
import { PreviewProvider } from "./preview";
import { ProposalSection, usePageProposals } from "./ProposalSection";
import { RecipeEditor } from "./RecipeEditor";
import { ModelViewer } from "./ModelViewer";
import { focusGroups, pickedFocus, RenderForm, type FocusFill } from "./RenderForm";
import { SheetPreview } from "./SheetPreview";
import { usePageDrafts, type DraftSource } from "./usePageDrafts";
import "./drafts.css";

type OperationPageProps = {
  project: Project;
  library: CompanyLibrary | null;
  review: ReviewHistory | null;
  pages: Page[];
  operationId?: string;
  assetUrl?: (path: string) => string;
  render?: ReturnType<typeof useRenderJob>;
  authoring?: {
    ingest: IngestRecord;
    save: (id: string, recipe: RecipeUpdate) => Promise<void>;
    locked: boolean;
  };
  /** 在线项目提供，用来读写本页的 Agent 草稿和修改建议；Demo 为空。 */
  drafts?: DraftSource;
  /** 在线项目全部工序页的评论。 */
  comments?: Comment[];
  /** 在 Agent Desktop 画布内使用时隐藏重复的内置工序列表，给 A3 卡片全宽。 */
  hideList?: boolean;
};

/** 本页的发现：工序状态里的，加上最新修订审计中落在本页的，按编号去重。
 *  Agent 草稿的署名阻断项不列：本页改动已逐格列出。 */
function pageFindings(operation: Operation, page: Page, review: ReviewHistory | null): Finding[] {
  const fromState =
    operation.state.kind === "conflict" || operation.state.kind === "needsConfirmation" ? operation.state.findings : [];
  const latest = review?.audits.reduce<ReviewHistory["audits"][number] | undefined>(
    (best, audit) => (!best || audit.revision > best.revision ? audit : best),
    undefined,
  );
  const generatedFromCurrentPage = latest && !page.overrides.some((entry) => entry.revision > latest.revision);
  const fromAudit = generatedFromCurrentPage ? latest.findings.filter((finding) => finding.pageId === page.id) : [];
  const seen = new Set<string>();
  return [...fromState, ...fromAudit].filter((finding) => {
    if (seen.has(finding.id) || isDraftFinding(finding)) return false;
    seen.add(finding.id);
    return true;
  });
}

function OperationList({ route, activeId, pageOps, openOn }: {
  route: Operation[];
  activeId: string;
  pageOps: Set<string>;
  openOn: (operationId: string) => number;
}) {
  const activeRef = useRef<HTMLAnchorElement>(null);
  const mounted = useRef(false);
  useEffect(() => {
    activeRef.current?.scrollIntoView({ block: mounted.current ? "nearest" : "center" });
    mounted.current = true;
  }, [activeId]);
  return (
    <nav className="op-list" aria-label="工序">
      {route.map((operation) => {
        const active = operation.id === activeId;
        return (
          <a
            key={operation.id}
            ref={active ? activeRef : undefined}
            href={routeHref({ page: "operation", operationId: operation.id })}
            className={active ? "op-item is-active" : "op-item"}
            aria-current={active ? "page" : undefined}
          >
            <span className="op-item-line">
              <code>{operation.code}</code>
              {operation.keyStation && <Star className="op-star" size={12} aria-label="关键工位" />}
              {pageOps.has(operation.id) && <FileText className="op-has-page" size={12} aria-label="有页面" />}
              <CommentCount count={openOn(operation.id)} />
              <StateBadge state={operation.state} />
            </span>
            <span className="op-item-name">{operation.name}</span>
          </a>
        );
      })}
    </nav>
  );
}

function PageWorkspace({
  operation,
  page,
  project,
  library,
  review,
  assetUrl,
  authoring,
  render,
  drafts,
  cells,
  compare,
  comments,
}: {
  operation: Operation;
  page: Page;
  project: Project;
  library: CompanyLibrary | null;
  review: ReviewHistory | null;
  assetUrl?: (path: string) => string;
  authoring?: OperationPageProps["authoring"];
  render?: OperationPageProps["render"];
  drafts?: DraftSource;
  cells: DraftCell[];
  compare: boolean;
  comments: Comment[];
}) {
  const [selected, setSelected] = useState<FieldRef | null>(null);
  const [editing, setEditing] = useState<"recipe" | "render">();
  const [fill, setFill] = useState<FocusFill>();
  const slots = library?.layouts.find((layout) => layout.id === page.layoutId)?.map.panelSlots ?? [];
  const job = render?.job?.pageId === page.id ? render?.job : undefined;
  const findings = useMemo(() => pageFindings(operation, page, review), [operation, page, review]);
  const flagged = useMemo(() => findings.map((finding) => finding.target), [findings]);
  const proposals = usePageProposals(drafts, page.id);
  const commentDraft = useCommentDraft();
  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      if (event.key === "Escape") setSelected(null);
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, []);

  const pageActions = (
    <>
      {authoring && <div className="recipe-entry flow-actions">
        <Button type="button" onClick={() => setEditing("recipe")} disabled={authoring.locked}>编制工序</Button>
        {render && slots.length > 0 && <Button type="button" variant="outline" onClick={() => setEditing("render")}
          disabled={authoring.locked}>生成工序图</Button>}
      </div>}
      {render?.pollError && (!render.job || job?.state.kind === "running") ? <div className="recipe-entry">
        <p className="flow-error" role="alert">无法查询出图进度：{render.pollError}</p>
        <Button type="button" variant="outline" onClick={render.resume}>继续查询</Button>
      </div> : job?.state.kind === "running" && <div className="recipe-entry flow-status" role="status">
        <Spinner size={2} />{job.state.stage}
      </div>}
      {job?.state.kind === "failed" && <p className="recipe-entry flow-error" role="alert">{job.state.reason}</p>}
      {job?.state.kind === "done" && job.state.findings.length > 0 && <div className="recipe-entry" role="status">
        <Section title="配图待核对">
          <ul>{job.state.findings.map((item) => <li key={item.id}>{item.message}</li>)}</ul>
        </Section>
      </div>}
    </>
  );
  const proposalSection = drafts && (proposals.proposals.length > 0 || proposals.error) ? (
    <ProposalSection projectId={drafts.projectId} proposals={proposals.proposals} error={proposals.error}
      decided={proposals.decided} />
  ) : null;
  const rail: RailItem[] = [];
  if (cells.length > 0) rail.push({ label: "本页改动", icon: GitCompare, count: cells.length, tone: "accent",
    content: <div className="inspector"><ChangeSection cells={cells} onSelect={setSelected} /></div> });
  if (proposalSection) rail.push({ label: "修改建议", icon: Lightbulb, count: proposals.proposals.length, tone: "accent",
    content: <div className="inspector">{proposalSection}</div> });
  if (findings.length > 0) rail.push({ label: "本页发现", icon: OctagonAlert, count: findings.length,
    content: <div className="inspector"><FindingSection findings={findings} onSelect={setSelected} /></div> });
  const commentSection = drafts ? <div className="inspector">
    <CommentSection projectId={drafts.projectId} pageId={page.id} comments={comments} slots={slots} selected={selected}
      draft={commentDraft} />
  </div> : null;
  if (commentSection) rail.push({ label: "评论", icon: MessageSquare, count: openCount(comments) || undefined,
    content: commentSection });
  rail.push({ label: "页面", icon: Info,
    content: <>{pageActions}<div className="inspector"><PageSection page={page} cells={cells} /></div></> });

  return (
    <PreviewProvider value={{ selected, select: setSelected, flagged, drafts: cells, compare }}>
      <div className="op-canvas">
        {editing === "render" && authoring && render && (
          <ModelViewer projectId={project.id}
            focusFor={(occurrence) => pickedFocus(focusGroups(page, authoring.ingest), occurrence)}
            onFill={(option) => setFill((current) => ({ option, seq: (current?.seq ?? 0) + 1 }))} />
        )}
        <SheetPreview page={page} assetUrl={assetUrl} isIngested={Boolean(authoring)} />
      </div>
      <aside className="op-side">
        {editing === "recipe" && authoring ? (
          <RecipeEditor page={page} operation={operation} route={project.route} ingest={authoring.ingest}
            locked={authoring.locked} save={(recipe) => authoring.save(page.id, recipe)}
            close={() => setEditing(undefined)} />
        ) : editing === "render" && authoring && render ? (
          <RenderForm page={page} ingest={authoring.ingest} slots={slots}
            start={(order) => render.start(page.id, order)} close={() => setEditing(undefined)} fill={fill} />
        ) : (
          <>
            {pageActions}
            <Inspector page={page} project={project} library={library} findings={findings} selected={selected}
              onSelect={setSelected} isIngested={Boolean(authoring)} cells={cells} proposals={proposalSection} />
            {commentSection}
          </>
        )}
      </aside>
      {/* 选中字段或编制时检查器保持展开 */}
      {!selected && !editing && <InspectorRail items={rail} />}
    </PreviewProvider>
  );
}

/** 编审页实际打开的工序：路由没指定或找不到时，取第一道有页面的工序。 */
export function shownOperation(project: Project, pages: readonly Page[], operationId?: string): Operation | undefined {
  return project.route.find((item) => item.id === operationId)
    ?? project.route.find((operation) => pages.some((page) => page.operationId === operation.id))
    ?? project.route[0];
}

export function OperationPage({ project, library, review, pages, operationId, assetUrl, authoring, render, drafts, comments = [],
  hideList }: OperationPageProps) {
  const pagesByOperation = useMemo(() => {
    const map = new Map<string, Page[]>();
    pages.forEach((page) => map.set(page.operationId, [...(map.get(page.operationId) ?? []), page]));
    return map;
  }, [pages]);
  const operation = shownOperation(project, pages, operationId);
  const [pageIndex, setPageIndex] = useState(0);
  useEffect(() => setPageIndex(0), [operation?.id]);
  const operationPages = (operation && pagesByOperation.get(operation.id)) ?? [];
  const page = operationPages[pageIndex] ?? operationPages[0];
  const pageDrafts = usePageDrafts(drafts, page?.id);
  const [compare, setCompare] = useState(false);

  if (!operation) {
    return <EmptyState className="sop-empty" icon={<FileText size={28} />} heading="没有工序" />;
  }
  const sheets = project.book.filter((sheet) => sheet.operationId === operation.id);
  const summary = stateSummary(operation.state);

  const opIndex = project.route.findIndex((item) => item.id === operation.id);
  const prevOp = opIndex > 0 ? project.route[opIndex - 1] : undefined;
  const nextOp = opIndex >= 0 && opIndex + 1 < project.route.length ? project.route[opIndex + 1] : undefined;

  return (
    <div className={hideList ? "op-layout is-canvas" : "op-layout"}>
      {!hideList && <OperationList route={project.route} activeId={operation.id} pageOps={new Set(pagesByOperation.keys())}
        openOn={(id) => openCount(comments, (pagesByOperation.get(id) ?? []).map((item) => item.id))} />}
      <div className="op-center">
        <div className="op-toolbar">
          {hideList && project.route.length > 1 && (
            <div className="op-pager">
              <IconButton size={2} aria-label="上一道工序" disabled={!prevOp}
                onClick={() => prevOp && navigate({ page: "operation", operationId: prevOp.id })}>
                <ChevronLeft size={14} strokeWidth={2} />
              </IconButton>
              <span className="op-pager-pos">{opIndex + 1}/{project.route.length}</span>
              <IconButton size={2} aria-label="下一道工序" disabled={!nextOp}
                onClick={() => nextOp && navigate({ page: "operation", operationId: nextOp.id })}>
                <ChevronRight size={14} strokeWidth={2} />
              </IconButton>
            </div>
          )}
          <code className="op-code">{operation.code}</code>
          <h1>{operation.name}</h1>
          <StateBadge state={operation.state} />
          {page && pageDrafts.cells.length > 0 ? <span className="op-summary">{draftSummary(pageDrafts.cells)}</span>
            : page && summary && <span className="op-summary">{summary}</span>}
          {pageDrafts.error && <span className="op-summary flow-error" role="alert">{pageDrafts.error}</span>}
          <span className="op-toolbar-spacer" />
          {operationPages.length > 1 ? (
            <Tabs value={String(pageIndex)} onValueChange={(value) => setPageIndex(Number(value))} variant="segmented" size="small">
              <Tabs.List>
                {operationPages.map((item, index) => (
                  <Tabs.Tab key={item.id} value={String(index)}>
                    {item.sheetName}
                    <CommentCount count={openCount(comments, [item.id])} />
                  </Tabs.Tab>
                ))}
              </Tabs.List>
            </Tabs>
          ) : (
            page && (
              <span className="op-sheet">
                {page.sheetName} · {page.document.page}/{page.document.pages}
                <CommentCount count={openCount(comments, [page.id])} />
              </span>
            )
          )}
          {drafts && page && pageDrafts.cells.length > 0 && (
            <DraftActions projectId={drafts.projectId} pageId={page.id}
              compare={compare} setCompare={setCompare} done={() => {
                pageDrafts.reload();
                drafts.refresh();
              }} />
          )}
        </div>
        {page ? (
          <PageWorkspace key={page.id} operation={operation} page={page} project={project} library={library} review={review}
            assetUrl={assetUrl} authoring={authoring} render={render} drafts={drafts}
            cells={pageDrafts.cells} compare={compare && pageDrafts.cells.length > 0}
            comments={comments.filter((comment) => comment.pageId === page.id)} />
        ) : (
          <>
            <div className="op-canvas">
              <OperationStatus operation={operation} />
            </div>
            <aside className="op-side">
              <div className="inspector">
                <Section title="工序">
                  <FieldList
                    rows={[
                      { label: "类别", value: operationKindLabels[operation.kind] },
                      { label: "关键工位", value: operation.keyStation ? "是" : "否" },
                      { label: "不投料", value: operation.noNewMaterial ? "是" : "否" },
                      {
                        label: "工作表",
                        value: sheets.map((sheet) => `${sheet.sheetName}（${sheetKindLabels[sheet.kind]}）`).join("、"),
                      },
                    ]}
                  />
                </Section>
              </div>
            </aside>
          </>
        )}
      </div>
    </div>
  );
}
