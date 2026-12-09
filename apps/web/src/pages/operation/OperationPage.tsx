import { ChevronLeft, ChevronRight, FileText, GitCompare, Info, Lightbulb, MessageSquare, OctagonAlert, Star } from "lucide-react";
import { useEffect, useMemo, useRef, useState } from "react";
import { Button } from "@/components/ui/button";
import { Empty, EmptyContent, EmptyHeader, EmptyMedia, EmptyTitle } from "@/components/ui/empty";
import { Spinner } from "@/components/ui/spinner";
import { Tabs, TabsList, TabsTrigger } from "@/components/ui/tabs";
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

const canvasClass = "min-w-0 overflow-auto bg-canvas px-6 pt-5 pb-10";
const sideClass = "w-[340px] overflow-auto border-l bg-card";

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
    activeRef.current?.scrollIntoView({ block: mounted.current ? "nearest" : "center" });
    mounted.current = true;
  }, [activeId]);
  return (
    <nav className="overflow-auto border-r bg-sidebar p-2" aria-label="工序">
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
      {authoring && <div className="flex flex-wrap items-center gap-2 px-4 pt-4">
        <Button type="button" onClick={() => setEditing("recipe")} disabled={authoring.locked}>编制工序</Button>
        {render && slots.length > 0 && <Button type="button" variant="outline" onClick={() => setEditing("render")}
          disabled={authoring.locked}>生成工序图</Button>}
      </div>}
      {render?.pollError && (!render.job || job?.state.kind === "running") ? <div className="flex flex-col items-start gap-2 px-4 pt-4">
        <p className={alertClass} role="alert">无法查询出图进度：{render.pollError}</p>
        <Button type="button" variant="outline" onClick={render.resume}>继续查询</Button>
      </div> : job?.state.kind === "running" && <div className="flex flex-wrap items-center gap-2 px-4 pt-4 text-sm text-muted-foreground" role="status">
        <Spinner />{job.state.stage}
      </div>}
      {job?.state.kind === "failed" && <div className="px-4 pt-4">
        <p className={alertClass} role="alert">{job.state.reason}</p>
      </div>}
      {job?.state.kind === "done" && job.state.findings.length > 0 && <div className="px-4 pt-4" role="status">
        <Section title="配图待核对">
          <ul className="flex flex-col gap-1">{job.state.findings.map((item) => <li key={item.id}>{item.message}</li>)}</ul>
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
    content: <>{pageActions}<div className={inspectorClass}><PageSection page={page} cells={cells} /></div></> });
  const railShown = !selected && !editing;

  return (
    <PreviewProvider value={{ selected, select: setSelected, flagged, drafts: cells, compare }}>
      <div className={canvasClass}>
        {editing === "render" && authoring && render && (
          <ModelViewer projectId={project.id}
            focusFor={(occurrence) => pickedFocus(focusGroups(page, authoring.ingest), occurrence)}
            onFill={(option) => setFill((current) => ({ option, seq: (current?.seq ?? 0) + 1 }))} />
        )}
        <SheetPreview page={page} assetUrl={assetUrl} isIngested={Boolean(authoring)} />
      </div>
      <aside className={cn(sideClass, railShown && "@max-[1180px]/opmain:hidden")}>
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

/** 编审页实际打开的工序：路由没指定或找不到时，取第一道有页面的工序。 */
export function shownOperation(project: Project, pages: readonly Page[], operationId?: string): Operation | undefined {
  return project.route.find((item) => item.id === operationId)
    ?? project.route.find((operation) => pages.some((page) => page.operationId === operation.id))
    ?? project.route[0];
}

export function OperationPage({ project, library, review, pages, operationId, pageId, assetUrl, authoring, render, drafts, comments = [],
  hideList }: OperationPageProps) {
  const pagesByOperation = useMemo(() => {
    const map = new Map<string, Page[]>();
    pages.forEach((page) => map.set(page.operationId, [...(map.get(page.operationId) ?? []), page]));
    return map;
  }, [pages]);
  const operation = shownOperation(project, pages, operationId);
  const operationPages = (operation && pagesByOperation.get(operation.id)) ?? [];
  const page = pageId ? operationPages.find((item) => item.id === pageId && item.operationId === operationId) : operationPages[0];
  const pageDrafts = usePageDrafts(drafts, page?.id);
  const [compare, setCompare] = useState(false);

  if (!operation) {
    return (
      <Empty className="h-full">
        <EmptyHeader>
          <EmptyMedia variant="icon">
            <FileText />
          </EmptyMedia>
          <EmptyTitle>没有工序</EmptyTitle>
        </EmptyHeader>
      </Empty>
    );
  }
  if (pageId && !page) {
    return (
      <Empty className="h-full">
        <EmptyHeader>
          <EmptyMedia variant="icon">
            <FileText />
          </EmptyMedia>
          <EmptyTitle>找不到这张工序页</EmptyTitle>
        </EmptyHeader>
        <EmptyContent>
          <Button onClick={() => navigate({ page: "operation", operationId: operation.id })}>查看工序</Button>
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
    <div className={cn("@container/opmain grid h-full", hideList ? "grid-cols-[minmax(0,1fr)]" : "grid-cols-[248px_minmax(0,1fr)]")}>
      {!hideList && <OperationList route={project.route} activeId={operation.id} pageOps={new Set(pagesByOperation.keys())}
        openOn={(id) => openCount(comments, (pagesByOperation.get(id) ?? []).map((item) => item.id))} />}
      <div className="grid min-h-0 min-w-0 grid-cols-[minmax(0,1fr)_auto] grid-rows-[auto_minmax(0,1fr)]">
        <div className="col-span-full flex min-w-0 items-center gap-2 border-b bg-card px-4 py-2">
          {hideList && project.route.length > 1 && (
            <div className="mr-1 inline-flex items-center gap-0.5 border-r pr-1.5">
              <Tooltip>
                <TooltipTrigger asChild>
                  <Button type="button" variant="ghost" size="icon-sm" aria-label="上一道工序" disabled={!prevOp}
                    onClick={() => prevOp && navigate({ page: "operation", operationId: prevOp.id })}>
                    <ChevronLeft />
                  </Button>
                </TooltipTrigger>
                <TooltipContent>上一道工序</TooltipContent>
              </Tooltip>
              <span className="min-w-9 text-center text-xs text-muted-foreground">{opIndex + 1}/{project.route.length}</span>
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
          <code className="shrink-0 font-mono text-base font-semibold whitespace-nowrap">{operation.code}</code>
          <h1 className="max-w-[50%] shrink-0 truncate text-base font-semibold">{operation.name}</h1>
          <StateBadge state={operation.state} />
          {page && pageDrafts.cells.length > 0 ? <span className="min-w-0 truncate text-sm text-muted-foreground">{draftSummary(pageDrafts.cells)}</span>
            : page && summary && <span className="min-w-0 truncate text-sm text-muted-foreground">{summary}</span>}
          {pageDrafts.error && <span className="min-w-0 truncate text-sm text-destructive" role="alert">{pageDrafts.error}</span>}
          <span className="flex-1" />
          {operationPages.length > 1 ? (
            <Tabs value={page?.id} onValueChange={(value) => navigate({ page: "operation", operationId: operation.id, pageId: value })}>
              <TabsList className="group-data-horizontal/tabs:h-7">
                {operationPages.map((item) => (
                  <TabsTrigger key={item.id} value={item.id}>
                    {item.sheetName}
                    <CommentCount count={openCount(comments, [item.id])} />
                  </TabsTrigger>
                ))}
              </TabsList>
            </Tabs>
          ) : (
            page && (
              <span className="text-sm whitespace-nowrap text-muted-foreground">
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
            <div className={canvasClass}>
              <OperationStatus operation={operation} />
            </div>
            <aside className={sideClass}>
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
