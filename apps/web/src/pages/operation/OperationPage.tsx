import { ChevronLeft, ChevronRight, FileText, GitCompare, ImagePlus, Info, Lightbulb, MessageSquare, OctagonAlert, PencilLine, Star } from "lucide-react";
import { useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Empty, EmptyContent, EmptyHeader, EmptyMedia, EmptyTitle } from "@/components/ui/empty";
import { Spinner } from "@/components/ui/spinner";
import { Tooltip, TooltipContent, TooltipTrigger } from "@/components/ui/tooltip";
import { cn } from "@/lib/utils";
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
import { alertClass } from "./form";
import { ChangeSection, FindingSection, Inspector, inspectorClass, PageSection } from "./Inspector";
import { InspectorRail, type RailItem } from "./InspectorRail";
import { OperationStatus } from "./OperationStatus";
import { PreviewProvider } from "./preview";
import { ProposalSection, usePageProposals } from "./ProposalSection";
import { RecipeEditor } from "./RecipeEditor";
import { ModelViewer } from "./ModelViewer";
import { focusGroups, pickedFocus, RenderForm, type FocusFill } from "./RenderForm";
import { SheetPreview } from "./SheetPreview";
import { usePageDrafts, type DraftSource } from "./usePageDrafts";

const canvasClass = "row-start-3 min-w-0 overflow-auto bg-canvas px-3 pt-3 pb-6 @min-[40rem]/opmain:px-5";
const sideClass = "row-start-3 w-[340px] overflow-auto border-l bg-card";

type OperationPageProps = {
  project: Project;
  library: CompanyLibrary | null;
  review: ReviewHistory | null;
  pages: Page[];
  operationId?: string;
  pageId?: string;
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
    activeRef.current?.scrollIntoView?.({ block: mounted.current ? "nearest" : "center" });
    mounted.current = true;
  }, [activeId]);
  return (
    <nav className="hidden overflow-auto border-r bg-sidebar p-2 @min-[42rem]/canvas:block" aria-label="工序">
      {route.map((operation) => {
        const active = operation.id === activeId;
        return (
          <a
            key={operation.id}
            ref={active ? activeRef : undefined}
            href={routeHref({ page: "operation", operationId: operation.id })}
            className="grid gap-0.5 rounded-lg px-2.5 py-1.5 outline-none hover:bg-sidebar-accent focus-visible:ring-3 focus-visible:ring-ring/50 aria-[current=page]:bg-primary-soft aria-[current=page]:text-primary"
            aria-current={active ? "page" : undefined}
          >
            <span className="flex items-center gap-1.5 *:last:ml-auto">
              <code className="font-mono text-xs font-semibold">{operation.code}</code>
              {operation.keyStation && <Star className="size-3 fill-current text-primary" aria-label="关键工位" />}
              {pageOps.has(operation.id) && <FileText className="size-3 text-muted-foreground" aria-label="有页面" />}
              <CommentCount count={openOn(operation.id)} />
              <StateBadge state={operation.state} />
            </span>
            <span className="truncate text-sm">{operation.name}</span>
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
  sheetNavigation,
  draftActions,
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
  sheetNavigation?: ReactNode;
  draftActions?: ReactNode;
}) {
  const [selected, setSelected] = useState<FieldRef | null>(null);
  const [editing, setEditing] = useState<"recipe" | "render">();
  const [fill, setFill] = useState<FocusFill>();
  const aside = useRef<HTMLElement>(null);
  const recipeTrigger = useRef<HTMLButtonElement>(null);
  const renderTrigger = useRef<HTMLButtonElement>(null);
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

  useEffect(() => {
    if (editing) aside.current?.focus();
  }, [editing]);

  const closeEditor = () => {
    const trigger = editing === "recipe" ? recipeTrigger : renderTrigger;
    setEditing(undefined);
    window.requestAnimationFrame(() => trigger.current?.focus());
  };

  const pollError = render?.pollError && (!render.job || job?.state.kind === "running") ? render.pollError : undefined;
  const jobStage = job?.state.kind === "running" ? job.state.stage : undefined;
  const jobError = job?.state.kind === "failed" ? job.state.reason : undefined;
  const jobFindings = job?.state.kind === "done" ? job.state.findings : [];
  const workBar = (sheetNavigation || authoring || draftActions || pollError || jobStage || jobError || jobFindings.length > 0) && (
    <div className="col-span-full row-start-2 flex min-w-0 flex-col gap-2 border-b bg-card px-3 py-2 @min-[40rem]/opmain:px-4">
      {sheetNavigation}
      {(authoring || draftActions || jobStage) && <div aria-label="工序操作" className="flex min-w-0 flex-wrap items-center gap-1.5">
        {authoring && <>
          <Button ref={recipeTrigger} type="button" size="sm" onClick={() => setEditing("recipe")}
            disabled={authoring.locked || editing !== undefined}>
            <PencilLine data-icon="inline-start" />编制工序
          </Button>
          {render && slots.length > 0 ? <Button ref={renderTrigger} type="button" size="sm" variant="outline"
            onClick={() => setEditing("render")} disabled={authoring.locked || editing !== undefined}>
            <ImagePlus data-icon="inline-start" />生成工序图
          </Button> : <Badge variant="outline" className="text-muted-foreground">{render ? "未配置图位" : "工序图不可用"}</Badge>}
        </>}
        {draftActions}
        {!pollError && jobStage && <span role="status" className="flex min-w-0 items-center gap-2 text-xs text-muted-foreground">
          <Spinner aria-hidden="true" />{jobStage}
        </span>}
      </div>}
      {pollError && <div className="flex flex-wrap items-center gap-2">
        <p className={alertClass} role="alert">无法查询出图进度：{pollError}</p>
        <Button type="button" size="sm" variant="outline" onClick={render?.resume}>继续查询</Button>
      </div>}
      {jobError && <p className={alertClass} role="alert">{jobError}</p>}
      {jobFindings.length > 0 && <div role="status">
        <Section title="配图待核对">
          <ul className="flex flex-col gap-1 text-sm">{jobFindings.map((item) => <li key={item.id}>{item.message}</li>)}</ul>
        </Section>
      </div>}
    </div>
  );
  const proposalSection = drafts && (proposals.proposals.length > 0 || proposals.error) ? (
    <ProposalSection projectId={drafts.projectId} proposals={proposals.proposals} error={proposals.error}
      decided={proposals.decided} />
  ) : null;
  const rail: RailItem[] = [];
  if (cells.length > 0) rail.push({ label: "本页改动", icon: GitCompare, count: cells.length, tone: "accent",
    content: <div className={inspectorClass}><ChangeSection cells={cells} onSelect={setSelected} assetUrl={assetUrl} /></div> });
  if (proposalSection) rail.push({ label: "修改建议", icon: Lightbulb, count: proposals.proposals.length, tone: "accent",
    content: <div className={inspectorClass}>{proposalSection}</div> });
  if (findings.length > 0) rail.push({ label: "本页发现", icon: OctagonAlert, count: findings.length,
    content: <div className={inspectorClass}><FindingSection findings={findings} onSelect={setSelected} /></div> });
  const commentSection = drafts ? <div className={inspectorClass}>
    <CommentSection projectId={drafts.projectId} pageId={page.id} comments={comments} slots={slots} selected={selected}
      draft={commentDraft} />
  </div> : null;
  if (commentSection) rail.push({ label: "评论", icon: MessageSquare, count: openCount(comments) || undefined, tone: "warning",
    content: commentSection });
  rail.push({ label: "页面", icon: Info,
    content: <div className={inspectorClass}><PageSection page={page} cells={cells} /></div> });
  const railShown = !selected && !editing;

  return (
    <PreviewProvider value={{ selected, select: setSelected, flagged, drafts: cells, compare }}>
      {workBar}
      <div className={cn(canvasClass, !railShown && "@max-[40rem]/opmain:hidden")}>
        {editing === "render" && authoring && render && (
          <ModelViewer projectId={project.id}
            focusFor={(occurrence) => pickedFocus(focusGroups(page, authoring.ingest), occurrence)}
            onFill={(option) => setFill((current) => ({ option, seq: (current?.seq ?? 0) + 1 }))} />
        )}
        <SheetPreview page={page} assetUrl={assetUrl} isIngested={Boolean(authoring)} />
      </div>
      <aside ref={aside} tabIndex={-1} aria-label={editing ? "工序编辑" : "工序检查器"}
        className={cn(sideClass, "outline-none", railShown ? "@max-[1180px]/opmain:hidden"
          : "@max-[40rem]/opmain:col-span-full @max-[40rem]/opmain:w-full @max-[40rem]/opmain:border-l-0")}>
        {editing === "recipe" && authoring ? (
          <RecipeEditor page={page} operation={operation} route={project.route} ingest={authoring.ingest}
            locked={authoring.locked} save={(recipe) => authoring.save(page.id, recipe)}
            close={closeEditor} />
        ) : editing === "render" && authoring && render ? (
          <RenderForm page={page} ingest={authoring.ingest} slots={slots}
            start={(order) => render.start(page.id, order)} close={closeEditor} fill={fill} />
        ) : (
          <>
            <Inspector page={page} project={project} library={library} findings={findings} selected={selected}
              onSelect={setSelected} isIngested={Boolean(authoring)} cells={cells} proposals={proposalSection} assetUrl={assetUrl} />
            {commentSection}
          </>
        )}
      </aside>
      {/* 选中字段或编制时检查器保持展开 */}
      {railShown && <InspectorRail items={rail} />}
    </PreviewProvider>
  );
}

/** 未指定工序时取第一道有页面的工序。 */
export function shownOperation(project: Project, pages: readonly Page[], operationId?: string): Operation | undefined {
  if (operationId) return project.route.find((item) => item.id === operationId);
  return project.route.find((operation) => pages.some((page) => page.operationId === operation.id))
    ?? project.route[0];
}

export function OperationPage({ project, library, review, pages, operationId, pageId, assetUrl, authoring, render, drafts, comments = [],
  hideList }: OperationPageProps) {
  const pagesByOperation = useMemo(() => {
    const map = new Map<string, Page[]>();
    for (const page of pages) {
      const items = map.get(page.operationId) ?? [];
      items.push(page);
      map.set(page.operationId, items);
    }
    return map;
  }, [pages]);
  const operation = shownOperation(project, pages, operationId);
  const operationPages = (operation && pagesByOperation.get(operation.id)) ?? [];
  const page = pageId ? operationPages.find((item) => item.id === pageId) : operationPages[0];
  const pageDrafts = usePageDrafts(drafts, page?.id);
  const [compare, setCompare] = useState(false);

  if (!operation || (pageId && !page)) {
    return (
      <Empty className="h-full">
        <EmptyHeader>
          <EmptyMedia variant="icon">
            <FileText />
          </EmptyMedia>
          <EmptyTitle>{!operation ? operationId ? "找不到这道工序" : "没有工序" : "找不到这张工序页"}</EmptyTitle>
        </EmptyHeader>
        <EmptyContent>
          <Button asChild size="sm" variant="outline">
            {operation ? <a href={routeHref({ page: "operation", operationId: operation.id })}>查看工序</a>
              : <a href={routeHref({ page: "project" })}>查看资料</a>}
          </Button>
        </EmptyContent>
      </Empty>
    );
  }
  const sheets = project.book.filter((sheet) => sheet.operationId === operation.id);
  const summary = stateSummary(operation.state);

  const opIndex = project.route.findIndex((item) => item.id === operation.id);
  const prevOp = opIndex > 0 ? project.route[opIndex - 1] : undefined;
  const nextOp = opIndex >= 0 && opIndex + 1 < project.route.length ? project.route[opIndex + 1] : undefined;

  return (
    <div className={cn("@container/opmain grid h-full", hideList ? "grid-cols-[minmax(0,1fr)]" : "grid-cols-[minmax(0,1fr)] @min-[42rem]/canvas:grid-cols-[200px_minmax(0,1fr)]")}>
      {!hideList && <OperationList route={project.route} activeId={operation.id} pageOps={new Set(pagesByOperation.keys())}
        openOn={(id) => openCount(comments, (pagesByOperation.get(id) ?? []).map((item) => item.id))} />}
      <div className="grid min-h-0 min-w-0 grid-cols-[minmax(0,1fr)_auto] grid-rows-[auto_auto_minmax(0,1fr)]">
        <div className="col-span-full flex min-w-0 items-center gap-2 border-b bg-card px-3 py-2 @min-[40rem]/opmain:px-4">
          {project.route.length > 1 && (
            <div className="inline-flex shrink-0 items-center gap-0.5 border-r pr-1.5">
              <Tooltip>
                <TooltipTrigger asChild>
                  <Button type="button" variant="ghost" size="icon-sm" aria-label="上一道工序" disabled={!prevOp}
                    onClick={() => prevOp && navigate({ page: "operation", operationId: prevOp.id })}>
                    <ChevronLeft />
                  </Button>
                </TooltipTrigger>
                <TooltipContent>上一道工序</TooltipContent>
              </Tooltip>
              <span className="hidden min-w-8 text-center text-xs text-muted-foreground @min-[28rem]/opmain:inline">{opIndex + 1}/{project.route.length}</span>
              <Tooltip>
                <TooltipTrigger asChild>
                  <Button type="button" variant="ghost" size="icon-sm" aria-label="下一道工序" disabled={!nextOp}
                    onClick={() => nextOp && navigate({ page: "operation", operationId: nextOp.id })}>
                    <ChevronRight />
                  </Button>
                </TooltipTrigger>
                <TooltipContent>下一道工序</TooltipContent>
              </Tooltip>
            </div>
          )}
          <code className="shrink-0 font-mono text-xs font-semibold whitespace-nowrap">{operation.code}</code>
          <h1 className="min-w-0 flex-1 truncate text-base font-semibold" title={operation.name}>{operation.name}</h1>
          <StateBadge state={operation.state} />
        </div>
        {page ? (
          <PageWorkspace key={page.id} operation={operation} page={page} project={project} library={library} review={review}
            assetUrl={assetUrl} authoring={authoring} render={render} drafts={drafts}
            cells={pageDrafts.cells} compare={compare && pageDrafts.cells.length > 0}
            sheetNavigation={<div className="flex min-w-0 flex-wrap items-center gap-x-3 gap-y-1">
              {operationPages.length > 1 ? (
                <nav aria-label="工作表" className="flex min-w-0 max-w-full items-center gap-1 overflow-x-auto p-0.5">
                  {operationPages.map((item) => (
                    <Button asChild size="sm" variant={page.id === item.id ? "secondary" : "ghost"} key={item.id}>
                      <a href={routeHref({ page: "operation", operationId: operation.id, pageId: item.id })}
                        aria-current={page.id === item.id ? "page" : undefined}>
                        {item.sheetName}<CommentCount count={openCount(comments, [item.id])} />
                      </a>
                    </Button>
                  ))}
                </nav>
              ) : <span className="min-w-0 truncate font-mono text-xs text-muted-foreground" title={page.sheetName}>
                {page.sheetName} · {page.document.page}/{page.document.pages}<CommentCount count={openCount(comments, [page.id])} />
              </span>}
              {!!pageDrafts.cells.length && <span className="text-xs text-warning">{draftSummary(pageDrafts.cells)}</span>}
              {pageDrafts.cells.length === 0 && summary && <span className="text-xs text-muted-foreground">{summary}</span>}
              {pageDrafts.error && <span className="min-w-0 text-xs wrap-anywhere text-destructive" role="alert">{pageDrafts.error}</span>}
            </div>}
            draftActions={drafts && pageDrafts.cells.length > 0 && <DraftActions projectId={drafts.projectId} pageId={page.id}
              compare={compare} setCompare={setCompare} done={() => {
                pageDrafts.reload();
                drafts.refresh();
              }} />}
            comments={comments.filter((comment) => comment.pageId === page.id)} />
        ) : (
          <>
            <div className={cn(canvasClass, "@max-[40rem]/opmain:col-span-full")}>
              <OperationStatus operation={operation} />
            </div>
            <aside className={cn(sideClass, "@max-[40rem]/opmain:hidden")}>
              <div className={inspectorClass}>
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
