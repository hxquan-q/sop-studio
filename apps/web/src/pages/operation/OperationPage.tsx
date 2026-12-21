import { FileText, GitCompare, ImagePlus, PanelRightClose, PanelRightOpen, PencilLine, Star } from "lucide-react";
import { Suspense, useCallback, useEffect, useId, useMemo, useRef, useState, type ReactNode } from "react";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { WorkbenchPageHeader, WorkbenchState } from "@/components/workbench";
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
import { routeHref, type PanelFocus } from "../../lib/route";
import type { useRenderJob } from "../../lib/useRenderJob";
import { CommentCount, CommentSection, openCount, useCommentDraft } from "./CommentSection";
import { DraftActions } from "./DraftActions";
import { DraftLoadStatus } from "./DraftLoadStatus";
import { draftSummary, isDraftFinding, type DraftCell } from "./drafts";
import { ChangeSection, FindingSection, Inspector, PageSection } from "./Inspector";
import { InspectorTabs, type InspectorTab } from "./InspectorTabs";
import { OperationNavigator, SheetNavigation } from "./OperationNavigator";
import { OperationStatus } from "./OperationStatus";
import { PreviewProvider } from "./preview";
import { ProposalSection, usePageProposals } from "./ProposalSection";
import { RecipeEditor } from "./RecipeEditor";
import { LazyModelViewer, ModelViewerFallback, WorkbenchModelDialog } from "./WorkbenchModelDialog";
import type { Vec3 } from "./modelFrame";
import { focusGroups, pickedFocus, RenderForm, type FocusFill } from "./RenderForm";
import { RenderStatus } from "./RenderStatus";
import { parseRange } from "../layout/sheet";
import { parseRoute } from "../../lib/route";
import { LiveWorksheet, Worksheet } from "./Worksheet";
import { SheetPreview } from "./SheetPreview";
import { usePageDrafts, type DraftSource } from "./usePageDrafts";

type OperationPageProps = {
  liveWorksheet?: boolean;
  cell?: string;
  project: Project;
  library: CompanyLibrary | null;
  review: ReviewHistory | null;
  pages: Page[];
  operationId?: string;
  pageId?: string;
  panelFocus?: PanelFocus;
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
    <nav className="hidden min-h-0 overflow-auto overscroll-contain border-r border-border bg-sidebar px-2 py-3 @min-[64rem]/canvas:block" aria-label="工序">
      {route.map((operation) => {
        const active = operation.id === activeId;
        return (
          <a
            key={operation.id}
            ref={active ? activeRef : undefined}
            href={routeHref({ page: "operation", operationId: operation.id })}
            className="grid gap-0.5 rounded-md border-0 px-2 py-1.5 outline-none transition-colors hover:bg-sidebar-accent focus-visible:ring-2 focus-visible:ring-ring/40 aria-[current=page]:bg-sidebar-accent aria-[current=page]:shadow-[inset_2px_0_0_var(--primary)]"
            aria-current={active ? "page" : undefined}
          >
            <span className="flex items-center gap-1.5 *:last:ml-auto">
              <code className="shrink-0 whitespace-nowrap font-mono text-[11px] font-medium text-muted-foreground">{operation.code}</code>
              {operation.keyStation && <Star className="size-3 fill-current text-warning" aria-label="关键工位" />}
              {pageOps.has(operation.id) && <FileText className="size-3 text-muted-foreground" aria-label="有页面" />}
              <CommentCount count={openOn(operation.id)} />
              <StateBadge state={operation.state} />
            </span>
            <span className="truncate text-[13px]">{operation.name}</span>
          </a>
        );
      })}
    </nav>
  );
}

type Dock = { kind: "recipe" | "render" | "inspect" } | { kind: "field" | "artifact"; target: FieldRef };

function revealPanel(sheet: HTMLElement, id: string, focus = false) {
  const matches = Array.from(sheet.querySelectorAll<HTMLElement>("[data-sheet-panel]"))
    .filter(panel => panel.dataset.sheetPanel === id);
  const panel = matches.length === 1 ? matches[0] : undefined;
  if (!panel) return false;
  if (focus) {
    panel.focus({ preventScroll: true });
    if (document.activeElement !== panel) return false;
  }
  const bounds = panel.getBoundingClientRect();
  const top = bounds.top - sheet.getBoundingClientRect().top - sheet.clientTop;
  if (sheet.clientHeight > 0 && (top < 0 || top + bounds.height > sheet.clientHeight)) {
    sheet.scrollBy({ top: top + (bounds.height - sheet.clientHeight) / 2, behavior: "instant" });
  }
  return true;
}

function PageWorkspace({
  operation, page, pages, project, library, review, assetUrl, authoring, render, drafts,
  cells, compare, comments, draftActions, draftError, draftLoading, retryDrafts, panelFocus, liveWorksheet, cell, setCompare,
}: {
  liveWorksheet?: boolean; cell?: string; setCompare: (on: boolean) => void;
  operation: Operation; page: Page; pages: Page[]; project: Project; library: CompanyLibrary | null; review: ReviewHistory | null;
  assetUrl?: (path: string) => string;
  authoring?: OperationPageProps["authoring"]; render?: OperationPageProps["render"]; drafts?: DraftSource;
  panelFocus?: PanelFocus;
  cells: DraftCell[]; compare: boolean; comments: Comment[]; draftActions?: ReactNode; draftError: string;
  draftLoading: boolean; retryDrafts: () => void;
}) {
  const [dock, setDock] = useState<Dock | null>(null);
  const [tab, setTab] = useState("page");
  const [fill, setFill] = useState<FocusFill>();
  const [currentView, setCurrentView] = useState<() => Vec3>();
  const onView = useCallback((read: (() => Vec3) | undefined) => setCurrentView(() => read), []);
  const dockId = useId();
  const aside = useRef<HTMLElement>(null);
  const opener = useRef<HTMLElement | null>(null);
  const inspectButton = useRef<HTMLButtonElement>(null);
  const paper = useRef<HTMLDivElement>(null);
  const paperScroll = useRef<{ top: number; left: number } | null>(null);
  const selected = dock?.kind === "field" || dock?.kind === "artifact" ? dock.target : null;
  const editing = dock?.kind === "recipe" || dock?.kind === "render";
  const map = library?.layouts.find((layout) => layout.id === page.layoutId)?.map;
  const slots = map?.panelSlots ?? [];
  const area = map?.printArea ? parseRange(map.printArea) : undefined;
  const [paperMode, setPaperMode] = useState(false);
  const [visit, setVisit] = useState(0);
  useEffect(() => {
    if (!liveWorksheet) return;
    // 再次点击当前地址时浏览器不会发出 hashchange。
    const revisit = (event: MouseEvent) => {
      if (!cell || event.button || event.metaKey || event.ctrlKey || event.shiftKey || event.altKey) return;
      const link = event.target instanceof Element && event.target.closest("a");
      if (!link || !event.defaultPrevented || link.hash !== window.location.hash) return;
      const route = parseRoute(link.hash);
      if (route.page === "operation" && route.operationId === operation.id && route.pageId === page.id && route.cell === cell)
        setVisit(n => n + 1);
    };
    window.addEventListener("click", revisit);
    return () => window.removeEventListener("click", revisit);
  }, [liveWorksheet, operation.id, page.id, cell]);
  useEffect(() => {
    // 编辑表单里可能有没保存的改动，打开单元格不关它们。
    if (cell) { setPaperMode(false); setDock((current) => current?.kind === "recipe" || current?.kind === "render" ? current : null); setCompare(false); }
  }, [cell, visit, setCompare]);
  const gridMode = (liveWorksheet || (area && map)) && !paperMode && !compare && dock?.kind !== "render" && !panelFocus;
  const findings = useMemo(() => pageFindings(operation, page, review), [operation, page, review]);
  const flagged = useMemo(() => findings.map((finding) => finding.target), [findings]);
  const proposals = usePageProposals(drafts, page.id);
  const commentDraft = useCommentDraft();

  useEffect(() => {
    if (panelFocus) {
      setPaperMode(true);
      setDock({ kind: "artifact", target: { kind: "panel", id: panelFocus.id } });
    } else setDock((current) => current?.kind === "artifact" ? null : current);
  }, [panelFocus]);

  const leaveArtifact = useCallback(() => {
    if (!panelFocus) return;
    window.history.replaceState(null, "", routeHref({ page: "operation", operationId: operation.id, pageId: page.id }));
    window.dispatchEvent(new Event("hashchange"));
  }, [panelFocus, operation.id, page.id]);

  function openDock(next: Dock, origin?: HTMLElement) {
    leaveArtifact();
    if (origin && !aside.current?.contains(origin)) opener.current = origin;
    if (!dock && paper.current) paperScroll.current = { top: paper.current.scrollTop, left: paper.current.scrollLeft };
    setDock(next);
  }
  const closeDock = useCallback(() => {
    const linkedPanel = dock?.kind === "artifact" && panelFocus?.id;
    const paperHref = routeHref({ page: "operation", operationId: operation.id, pageId: page.id });
    leaveArtifact();
    // 窄画布里检查器占满宽度时纸面被隐藏，滚动位置会丢；关闭后放回原处。
    const sheet = paper.current;
    const saved = sheet && !sheet.getClientRects().length ? paperScroll.current : null;
    paperScroll.current = null;
    setDock(null);
    window.requestAnimationFrame(() => {
      if (sheet && saved) {
        sheet.scrollTop = saved.top;
        sheet.scrollLeft = saved.left;
      }
      if (linkedPanel && sheet?.isConnected && window.location.hash === paperHref && revealPanel(sheet, linkedPanel, true)) return;
      const trigger = opener.current;
      (trigger?.isConnected ? trigger : inspectButton.current)?.focus({ preventScroll: true });
    });
  }, [dock, leaveArtifact, operation.id, page.id, panelFocus]);
  function select(ref: FieldRef | null, origin?: HTMLElement) {
    if (editing) return;
    if (ref) openDock({ kind: "field", target: ref }, origin);
    else if (dock?.kind === "field" || dock?.kind === "artifact") closeDock();
  }
  useEffect(() => {
    if (dock) aside.current?.focus({ preventScroll: true });
    if (dock?.kind === "artifact" && panelFocus && paper.current) revealPanel(paper.current, panelFocus.id);
  }, [dock, panelFocus]);

  const tabs: InspectorTab[] = [{ value: "page", label: "页面", content: <PageSection page={page} cells={cells} /> }];
  if (cells.length) tabs.push({ value: "changes", label: "改动", count: cells.length,
    content: <ChangeSection cells={cells} onSelect={select} assetUrl={assetUrl} /> });
  if (findings.length) tabs.push({ value: "findings", label: "发现", count: findings.length,
    content: <FindingSection findings={findings} onSelect={select} /> });
  if (drafts && (proposals.proposals.length || proposals.error || proposals.showEmpty)) tabs.push({ value: "proposals", label: "建议",
    count: proposals.proposals.length || undefined, content: <ProposalSection projectId={drafts.projectId} proposals={proposals.proposals}
      error={proposals.error} loading={proposals.loading} showEmpty={proposals.showEmpty} retry={proposals.retry} decided={proposals.decided} /> });
  const commentSection = drafts && <CommentSection projectId={drafts.projectId} pageId={page.id}
    comments={comments} slots={slots} selected={selected} draft={commentDraft} />;
  if (commentSection) tabs.push({ value: "comments", label: "评论", count: openCount(comments) || undefined,
    content: commentSection });

  const summary = stateSummary(operation.state);
  const pending = cells.length + findings.length + openCount(comments);

  return <PreviewProvider value={{ selected, select, flagged, drafts: cells, compare }}>
    <div className="flex min-w-0 shrink-0 flex-col border-b border-border bg-background">
      <div className="flex min-w-0 flex-wrap items-center justify-between gap-x-3 gap-y-1.5 px-3 py-1.5 @min-[42rem]/opmain:px-4">
        {(liveWorksheet || area) && <Button size="sm" variant="outline" disabled={compare || editing || Boolean(panelFocus)} aria-pressed={paperMode}
          onClick={() => setPaperMode(value => !value)}>{paperMode ? "工作表视图" : "纸面预览"}</Button>}
        <div role="group" aria-label="工序操作" className="flex min-w-0 flex-wrap items-center gap-1.5">
          {authoring && <>
            <Button type="button" size="sm" variant={cells.length ? "outline" : "default"} disabled={authoring.locked || editing}
              onClick={(event) => openDock({ kind: "recipe" }, event.currentTarget)}>
              <PencilLine data-icon="inline-start" />编制工序
            </Button>
            {render && slots.length ? <Button type="button" size="sm" variant="outline"
              disabled={authoring.locked || editing || render.busy} onClick={(event) => openDock({ kind: "render" }, event.currentTarget)}>
              <ImagePlus data-icon="inline-start" />生成工序图
            </Button> : <Badge variant="outline" className="text-muted-foreground">{render ? "未配置图位" : "工序图不可用"}</Badge>}
            {render && <WorkbenchModelDialog projectId={project.id} disabled={editing || authoring.locked} />}
          </>}
          <Button ref={inspectButton} type="button" variant="ghost" size="sm" aria-label="检查器" aria-expanded={dock?.kind === "inspect"}
            aria-controls={dock ? dockId : undefined} disabled={editing} onClick={(event) => {
              if (dock?.kind === "inspect") closeDock();
              else openDock({ kind: "inspect" }, event.currentTarget);
            }}>
            <PanelRightOpen data-icon="inline-start" />检查器
            {pending > 0 && <span aria-hidden="true"
              className="ml-0.5 inline-flex min-w-4 items-center justify-center rounded-full bg-muted px-1 text-[11px] leading-4 text-muted-foreground tabular-nums">{pending}</span>}
          </Button>
        </div>
      </div>
      {cells.length > 0 && <div role="group" aria-label="本页草稿" className="flex min-w-0 flex-wrap items-center justify-between gap-2 border-t bg-review-soft/50 px-3 py-1.5 @min-[42rem]/opmain:px-4">
        <Button type="button" variant="ghost" size="sm" disabled={editing} onClick={(event) => {
          setTab("changes");
          openDock({ kind: "inspect" }, event.currentTarget);
        }}><GitCompare data-icon="inline-start" />{draftSummary(cells)}</Button>
        {draftActions}
      </div>}
      {(draftError || (draftLoading && !cells.length) || (!cells.length && summary)) && <div className="flex flex-wrap items-center gap-2 px-3 pb-2 text-xs text-muted-foreground @min-[42rem]/opmain:px-4">
        <DraftLoadStatus error={draftError} loading={draftLoading} hasDrafts={cells.length > 0} retry={retryDrafts} />
        {!cells.length && summary && <span>{summary}</span>}
      </div>}
      {render && <RenderStatus render={render} pages={pages} pageId={page.id} />}
    </div>
    <div className={cn("grid min-h-0 min-w-0 flex-1 grid-cols-[minmax(0,1fr)]", dock && "@min-[54rem]/opmain:grid-cols-[minmax(0,1fr)_minmax(18rem,22rem)]")}>
      <div ref={paper} role="region" aria-label="作业指导书纸面" tabIndex={0}
        className={cn("min-w-0 overflow-auto overscroll-contain bg-canvas p-2 pb-6 focus-visible:outline-none focus-visible:ring-1 focus-visible:ring-inset focus-visible:ring-ring @min-[32rem]/opmain:p-4 @min-[56rem]/opmain:p-6",
          gridMode && "overflow-hidden p-0 pb-0 @min-[32rem]/opmain:p-0 @min-[56rem]/opmain:p-0", dock && "@max-[54rem]/opmain:hidden")}>
        {dock?.kind === "render" && authoring && render && (
          <Suspense fallback={<ModelViewerFallback />}>
            <LazyModelViewer projectId={project.id}
              focusFor={(occurrence) => pickedFocus(focusGroups(page, authoring.ingest), occurrence)}
              onFill={(option) => setFill((current) => ({ option, seq: (current?.seq ?? 0) + 1 }))}
              onView={onView} />
          </Suspense>
        )}
        {gridMode && liveWorksheet ? <LiveWorksheet projectId={project.id} page={page} assetUrl={assetUrl} cell={cell} visit={visit} /> :
          gridMode && map && area ? <Worksheet page={page} map={map} area={area} assetUrl={assetUrl} /> :
          <SheetPreview page={page} assetUrl={assetUrl} isIngested={Boolean(authoring)} />}
      </div>
      {dock && <aside id={dockId} ref={aside} tabIndex={-1} aria-label={editing ? "工序编辑" : "工序检查器"}
        onKeyDown={(event) => {
          if (event.key === "Escape" && !editing && !event.defaultPrevented) { event.stopPropagation(); closeDock(); }
        }}
        className="flex min-h-0 min-w-0 flex-col overflow-hidden bg-card outline-none @min-[54rem]/opmain:border-l">
        {dock.kind === "recipe" && authoring ? (
          <RecipeEditor page={page} operation={operation} route={project.route} ingest={authoring.ingest}
            locked={authoring.locked} save={(recipe) => authoring.save(page.id, recipe)} close={closeDock} />
        ) : dock.kind === "render" && authoring && render ? (
          <RenderForm page={page} ingest={authoring.ingest} slots={slots} start={(order) => render.start(page.id, order)} close={closeDock}
            fill={fill} currentView={currentView} />
        ) : <>
          <div className="flex shrink-0 items-center justify-between gap-2 border-b px-4 py-2">
            <h2 className="text-sm font-semibold">{selected ? "字段检查" : "工序检查器"}</h2>
            <Button type="button" variant="ghost" size="sm" onClick={closeDock}>
              <PanelRightClose data-icon="inline-start" />返回纸面
            </Button>
          </div>
          <div className="min-h-0 overflow-auto">
            {selected ? <>
              <Inspector page={page} project={project} library={library} findings={findings} selected={selected}
                isIngested={Boolean(authoring)} cells={cells} assetUrl={assetUrl} />
              {commentSection && <div className="border-t p-4">{commentSection}</div>}
            </> : <InspectorTabs tabs={tabs} value={tab} change={setTab} />}
          </div>
        </>}
      </aside>}
    </div>
  </PreviewProvider>;
}

/** 未指定工序时取第一道有页面的工序。 */
export function shownOperation(project: Project, pages: readonly Page[], operationId?: string): Operation | undefined {
  if (operationId) return project.route.find((item) => item.id === operationId);
  return project.route.find((operation) => pages.some((page) => page.operationId === operation.id))
    ?? project.route[0];
}

export function OperationPage({ project, library, review, pages, operationId, pageId, panelFocus, assetUrl, authoring, render, drafts, comments = [],
  hideList, liveWorksheet, cell }: OperationPageProps) {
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
  const page = pageId
    ? (operationId === operation?.id ? operationPages.find(({ id }) => id === pageId) : undefined)
    : operationPages[0];
  const pageDrafts = usePageDrafts(drafts, page?.id);
  const [compare, setCompare] = useState(false);

  if (!operation || (pageId && !page)) {
    return <WorkbenchState kind="empty" className="h-full"
      title={!operation ? operationId ? "找不到这道工序" : "没有工序" : "找不到这张工序页"}
      actions={<Button asChild size="sm" variant="outline">
        {operation ? <a href={routeHref({ page: "operation", operationId: operation.id })}>查看工序</a>
          : <a href={routeHref({ page: "project" })}>查看资料</a>}
      </Button>} />;
  }
  if (panelFocus && (!page || project.id !== panelFocus.projectId || !/^media\/[a-f0-9]{16}\.png$/.test(panelFocus.image) ||
    !page.panels.some((p) => p.id === panelFocus.id && p.image === panelFocus.image))) {
    return <WorkbenchState kind="empty" className="h-full" title="找不到此版本的工序配图"
      actions={<Button asChild size="sm" variant="outline"><a href={routeHref(panelFocus.projectId === project.id
        ? { page: "operation", operationId: operation.id, pageId: page?.id } : { page: "project" })}>返回工作区</a></Button>} />;
  }
  const sheets = project.book.filter((sheet) => sheet.operationId === operation.id);

  return <div className={cn("grid h-full min-h-0 grid-cols-[minmax(0,1fr)]", !hideList && "@min-[64rem]/canvas:grid-cols-[12rem_minmax(0,1fr)]")}>
    {!hideList && <OperationList route={project.route} activeId={operation.id} pageOps={new Set(pagesByOperation.keys())}
      openOn={(id) => openCount(comments, (pagesByOperation.get(id) ?? []).map((item) => item.id))} />}
    <div className="@container/opmain flex min-h-0 min-w-0 flex-col">
      <WorkbenchPageHeader focusKey={`operation:${operation.id}`} className="shrink-0 border-b border-border bg-background px-4 py-2.5 @min-[42rem]/opmain:px-5" title={operation.name} meta={<>
        <code className="shrink-0 whitespace-nowrap font-mono text-[11px] text-muted-foreground">{operation.code}</code>
        <span>{operationKindLabels[operation.kind]}</span>
        <StateBadge state={operation.state} />
      </>} actions={project.route.length > 1 ? <OperationNavigator route={project.route} active={operation} /> : undefined} />
      {page ? <PageWorkspace key={JSON.stringify([project.id, page.id])} liveWorksheet={liveWorksheet} cell={cell} setCompare={setCompare} panelFocus={panelFocus} operation={operation} page={page} pages={pages} project={project} library={library} review={review}
        assetUrl={assetUrl} authoring={authoring} render={render} drafts={drafts} draftError={pageDrafts.error}
        draftLoading={pageDrafts.loading} retryDrafts={pageDrafts.reload}
        cells={pageDrafts.cells} compare={compare && pageDrafts.cells.length > 0}

        draftActions={drafts && pageDrafts.cells.length > 0 && <DraftActions key={JSON.stringify([drafts.projectId, page.id])}
          projectId={drafts.projectId} pageId={page.id} operationCode={operation.code} sheetName={page.sheetName} count={pageDrafts.cells.length}
          compare={compare} setCompare={setCompare} done={() => { pageDrafts.reload(); drafts.refresh(); }} />}
        comments={comments.filter((comment) => comment.pageId === page.id)} />
        : <div className="min-h-0 flex-1 overflow-auto bg-canvas p-4">
          <div className="mx-auto grid max-w-5xl items-start gap-4 @min-[50rem]/opmain:grid-cols-[minmax(0,1fr)_minmax(15rem,1fr)]">
            <OperationStatus operation={operation} />
            <Section title="工序" className="rounded-lg border bg-card p-4">
              <FieldList rows={[
                { label: "类别", value: operationKindLabels[operation.kind] },
                { label: "关键工位", value: operation.keyStation ? "是" : "否" },
                { label: "不投料", value: operation.noNewMaterial ? "是" : "否" },
                { label: "工作表", value: sheets.map((sheet) => `${sheet.sheetName}（${sheetKindLabels[sheet.kind]}）`).join("、") },
              ]} />
            </Section>
          </div>
        </div>}
      <SheetNavigation pages={project.route.flatMap(item => pagesByOperation.get(item.id) ?? [])} page={page} comments={comments} />
    </div>
  </div>;
}
