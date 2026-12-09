import { FileSearch, FolderOpen, Maximize2, Minimize2, Upload, X } from "lucide-react";
import { useCallback, useEffect, useLayoutEffect, useRef, useState, type ReactNode } from "react";
import { useDefaultLayout, usePanelRef } from "react-resizable-panels";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Empty, EmptyContent, EmptyHeader, EmptyMedia, EmptyTitle } from "@/components/ui/empty";
import { ResizableHandle, ResizablePanel, ResizablePanelGroup } from "@/components/ui/resizable";
import { SidebarProvider } from "@/components/ui/sidebar";
import { Spinner } from "@/components/ui/spinner";
import { Tabs, TabsList, TabsTrigger } from "@/components/ui/tabs";
import { Toaster } from "@/components/ui/sonner";
import { Tooltip, TooltipContent, TooltipProvider, TooltipTrigger } from "@/components/ui/tooltip";
import { useIsMobile } from "@/hooks/use-mobile";
import { ChatPanel } from "./chat/ChatPanel";
import type { Workspace } from "./chat/labels";
import { useChatSettings } from "./chat/useChatSettings";
import { fixtureUrl, useFixtures } from "./data/fixtures";
import { errorText, generate, getLibrary, listProjects, loadProject, openFolder, projectFileUrl, revisionUrl, saveRecipe, updateProject, uploadRevision } from "./lib/api";
import { onWrites } from "./lib/chat";
import { navigate, parseRoute, routeHref, useRoute, type Route } from "./lib/route";
import type { CompanyLibrary } from "./model/CompanyLibrary";
import type { Project } from "./model/Project";
import type { RecipeUpdate } from "./model/RecipeUpdate";
import type { Revision } from "./model/Revision";
import { LayoutPage } from "./pages/layout/LayoutPage";
import { ProjectPage } from "./pages/ProjectPage";
import { OperationPage, shownOperation } from "./pages/operation/OperationPage";
import { BatchConfirmDrafts } from "./pages/operation/DraftActions";
import { isDraftFinding } from "./pages/operation/drafts";
import { ReviewPage } from "./pages/ReviewPage";
import { RevisionDecision, type RevisionAction } from "./pages/RevisionDecision";
import { SettingsPage } from "./pages/settings/SettingsPage";
import { FolderDialog } from "./shell/FolderDialog";
import { ProjectInfoDialog } from "./shell/ProjectInfoDialog";
import { ProjectSidebar } from "./shell/ProjectSidebar";
import { useFolder, type FolderView } from "./shell/useFolder";
import { useRenderJob } from "./lib/useRenderJob";
import { useResource } from "./lib/useResource";

const CANVAS_OPEN_KEY = "sop-studio.canvas-open";
const RAIL_OPEN_KEY = "sop-studio.rail-open";

type CanvasView = "project" | "operation" | "review";
type ProjectEntry = { id: string; waitForDialog: boolean };
type ProjectLanding = { focusReady: boolean; finish: () => void };

/** 在线模式的主工作台用到的项目数据和操作；Demo 不传。 */
type ChatSlot = {
  workspace?: Workspace;
  projectLanding?: ProjectLanding;
  projects?: readonly Project[];
  revisions?: readonly Revision[];
  currentProjectId?: string;
  folder?: FolderView;
  onSelectProject?: (projectId: string) => void;
  onOpenFolder: (opener?: HTMLElement) => void;
  onRelocate?: (opener?: HTMLElement) => void;
  onEditProject?: (opener?: HTMLElement) => void;
  onOpenProject: (projectId: string) => void;
};

type ShellProps = {
  project?: Project;
  actions?: ReactNode;
  chat?: ChatSlot;
  children: (route: Route) => ReactNode;
};

function Shell(props: ShellProps) {
  return props.chat ? <Workbench {...props} chat={props.chat} /> : <DemoShell {...props} />;
}

/** 记住最近打开的工序和修订，切页签时回到它们。 */
function useCanvasNav() {
  const route = useRoute();
  const lastOperation = useRef<Extract<Route, { page: "operation" }>>({ page: "operation" });
  const lastRevision = useRef<number | undefined>(undefined);
  useEffect(() => {
    // 浏览器返回默认工序页也是一次导航，不应保留刚离开的续页。
    if (route.page === "operation") lastOperation.current = route;
    if (route.page === "review" && route.revision !== undefined) lastRevision.current = route.revision;
  }, [route]);
  const go = (page: string) => navigate(page === "operation"
    ? lastOperation.current
    : page === "review"
      ? { page, revision: lastRevision.current }
      : { page: "project" });
  return { route, go };
}

function CanvasTabs({ route, go }: { route: Route; go: (page: string) => void }) {
  return (
    <Tabs value={route.page} onValueChange={go}>
      <TabsList variant="line">
        <TabsTrigger value="operation">工序页</TabsTrigger>
        <TabsTrigger value="project">项目</TabsTrigger>
        <TabsTrigger value="review">签审</TabsTrigger>
      </TabsList>
    </Tabs>
  );
}

function IconAction({ label, onClick, children }: { label: string; onClick: () => void; children: ReactNode }) {
  return (
    <Tooltip>
      <TooltipTrigger asChild>
        <Button size="icon-sm" variant="ghost" aria-label={label} onClick={onClick}>{children}</Button>
      </TooltipTrigger>
      <TooltipContent>{label}</TooltipContent>
    </Tooltip>
  );
}

/** 主工作台：左侧项目栏，中间对话，右侧可收起、可放大的画布。 */
function Workbench({ project, actions, chat, children }: ShellProps & { chat: ChatSlot }) {
  const { route, go } = useCanvasNav();
  const settings = useChatSettings();
  const isMobile = useIsMobile();
  const landing = chat.projectLanding;
  const [canvasOpen, setCanvasOpen] = useState(() =>
    Boolean(landing) || localStorage.getItem(CANVAS_OPEN_KEY) === "1" || route.page !== "project",
  );
  const [railOpen, setRailOpen] = useState(() => localStorage.getItem(RAIL_OPEN_KEY) !== "0");
  const [canvasMax, setCanvasMax] = useState(false);
  const chatPanel = usePanelRef();
  const canvasRegion = useRef<HTMLElement>(null);
  const canvasContent = useRef<HTMLElement>(null);
  const chatOrigin = useRef<HTMLAnchorElement | null>(null);
  const pendingEntry = useRef<string | null>(null);
  const pendingReturn = useRef<HTMLAnchorElement | null>(null);
  const onSettings = route.page === "settings";
  const layoutDraft = route.page === "layout" ? route.draftId : undefined;
  const pinned = onSettings || layoutDraft !== undefined;
  const showCanvas = canvasOpen || pinned;
  const layout = useDefaultLayout({ id: "sop-workbench", panelIds: showCanvas ? ["chat", "canvas"] : ["chat"], storage: localStorage });
  // 编审页正开着的工序，作为发消息时 Agent 的焦点。
  const ws = chat.workspace;
  const shown = ws && route.page === "operation" ? shownOperation(ws.project, ws.pages, route.operationId)?.id : undefined;
  const shownPage = shown && route.page === "operation" && (!route.pageId || shown === route.operationId)
    ? ws?.pages.find((page) => page.operationId === shown && (!route.pageId || page.id === route.pageId))?.id : undefined;

  const revisionShown = route.page === "review" && chat.revisions?.some(({ number }) => number === route.revision);

  useEffect(() => {
    localStorage.setItem(CANVAS_OPEN_KEY, canvasOpen ? "1" : "0");
  }, [canvasOpen]);

  useEffect(() => {
    localStorage.setItem(RAIL_OPEN_KEY, railOpen ? "1" : "0");
  }, [railOpen]);

  // 点击对话里的改稿卡片或外链跳到具体工序/签审/设置/版式时，自动展开右侧画布。
  const prevRoute = useRef(route);
  useEffect(() => {
    const prev = prevRoute.current;
    prevRoute.current = route;
    const changed = prev.page !== route.page
      || (route.page === "operation" && prev.page === "operation" &&
        (prev.operationId !== route.operationId || prev.pageId !== route.pageId))
      || (route.page === "review" && prev.page === "review" && prev.revision !== route.revision)
      || (route.page === "layout" && prev.page === "layout" && prev.draftId !== route.draftId);
    if (changed && route.page !== "project") setCanvasOpen(true);
  }, [route]);

  const closeCanvas = useCallback(() => {
    landing?.finish();
    pendingEntry.current = null;
    pendingReturn.current = canvasRegion.current?.contains(document.activeElement) ? chatOrigin.current : null;
    chatOrigin.current = null;
    if (pinned) navigate({ page: "project" });
    setCanvasOpen(false);
    setCanvasMax(false);
  }, [landing, pinned]);

  useLayoutEffect(() => {
    if (!landing) return;
    if (route.page !== "project") {
      // hashchange 可晚于新项目的挂载；只有用户已经离开目标才取消。
      if (window.location.hash !== routeHref({ page: "project" })) landing.finish();
      return;
    }
    if (!canvasOpen) {
      setCanvasOpen(true);
      return;
    }
    if (!landing.focusReady) return;
    const frame = requestAnimationFrame(() => {
      if (document.activeElement === document.body) canvasContent.current?.focus({ preventScroll: true });
      landing.finish();
    });
    return () => cancelAnimationFrame(frame);
  }, [canvasOpen, landing, route.page]);

  function openChangePage(anchor: HTMLAnchorElement) {
    chatOrigin.current = anchor;
    pendingEntry.current = anchor.hash;
    if (window.location.hash === anchor.hash) setCanvasOpen(true);
  }

  useLayoutEffect(() => {
    if (pendingEntry.current && window.location.hash !== pendingEntry.current) {
      // 有别的导航先完成时，日后打开同一地址也不再接管焦点。
      pendingEntry.current = null;
      chatOrigin.current = null;
    }
    if (showCanvas && (shownPage || revisionShown) && routeHref(route) === pendingEntry.current) {
      pendingEntry.current = null;
      if (document.activeElement === chatOrigin.current || document.activeElement === document.body) {
        canvasContent.current?.focus({ preventScroll: true });
      }
    }
    if (!showCanvas && pendingReturn.current) {
      const trigger = pendingReturn.current;
      pendingReturn.current = null;
      const active = document.activeElement;
      if (trigger.isConnected && !trigger.closest("[hidden], [inert]") &&
        (active === document.body || canvasRegion.current?.contains(active))) {
        trigger.focus({ preventScroll: true });
      }
    }
  }, [route, showCanvas, shownPage, revisionShown]);

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if ((e.ctrlKey || e.metaKey) && !e.shiftKey && !e.altKey && e.key.toLowerCase() === "l") {
        e.preventDefault();
        if (canvasOpen && !pinned) closeCanvas();
        else setCanvasOpen((open) => !open);
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [canvasOpen, pinned, closeCanvas]);

  useEffect(() => {
    const panel = chatPanel.current;
    if (!panel || !showCanvas) return;
    if (canvasMax) panel.collapse();
    else panel.expand();
  }, [canvasMax, chatPanel, showCanvas]);

  const openView = (view: CanvasView) => {
    go(view);
    setCanvasOpen(true);
  };

  const names = new Map((chat.projects ?? []).map((p) => [p.id, p.name]));
  if (ws) names.set(ws.projectId, ws.project.name);

  const conversation = (
    <ChatPanel
      ws={ws}
      focus={shown ? { kind: "operation", operationId: shown } : undefined}
      currentOperation={shown}
      currentPage={shownPage}
      revisions={chat.revisions}
      onOpenChangePage={openChangePage}
      settings={settings}
      projectNames={names}
      onOpenProject={(id) => {
        chat.onOpenProject(id);
        setCanvasOpen(true);
      }}
      onOpenCanvasView={openView}
      canvasOpen={showCanvas}
      onToggleCanvas={() => (showCanvas ? closeCanvas() : setCanvasOpen(true))}
    />
  );

  const canvas = (
    <section ref={canvasRegion} aria-label="产物画布" className="flex h-full w-full min-w-0 flex-col bg-canvas">
      <header className="flex h-12 shrink-0 items-center gap-3 border-b bg-background px-3">
        {onSettings ? (
          <h2 className="text-sm font-medium">模型与设置</h2>
        ) : layoutDraft !== undefined ? (
          <h2 className="text-sm font-medium">版式</h2>
        ) : project ? (
          <>
            <CanvasTabs route={route} go={go} />
            <span className="hidden min-w-0 truncate font-mono text-xs text-muted-foreground xl:inline">
              {[project.model, project.revision].filter(Boolean).join(" · ")}
            </span>
          </>
        ) : (
          <h2 className="text-sm font-medium">工作区</h2>
        )}
        <div className="ml-auto flex shrink-0 items-center gap-1">
          {!pinned && actions}
          {!isMobile && (
            <IconAction label={canvasMax ? "还原画布" : "放大画布"} onClick={() => setCanvasMax((max) => !max)}>
              {canvasMax ? <Minimize2 /> : <Maximize2 />}
            </IconAction>
          )}
          <IconAction label="收起画布" onClick={closeCanvas}><X /></IconAction>
        </div>
      </header>
      <main ref={canvasContent} tabIndex={-1} aria-label="画布内容"
        aria-describedby={route.page === "project" && project ? "project-overview-title" : undefined}
        className="@container/canvas min-h-0 flex-1 overflow-auto focus-visible:outline-none focus-visible:ring-1 focus-visible:ring-inset focus-visible:ring-ring">
        {onSettings ? <SettingsPage />
          : layoutDraft !== undefined ? <LayoutPage key={layoutDraft} draftId={layoutDraft} />
          : children(route)}
      </main>
    </section>
  );

  return (
    <SidebarProvider open={railOpen} onOpenChange={setRailOpen} className="h-svh min-h-0 overflow-hidden">
      <ProjectSidebar
        ws={ws}
        project={project}
        projects={chat.projects}
        currentProjectId={chat.currentProjectId}
        onSelectProject={chat.onSelectProject}
        onOpenFolder={chat.onOpenFolder}
        onEditProject={chat.onEditProject}
        folder={chat.folder}
        onRelocate={(opener) => chat.onRelocate?.(opener)}
        currentOperation={shown}
        onSelectOperation={(operationId) => navigate({ page: "operation", operationId })}
        revisions={chat.revisions}
        currentRevision={route.page === "review" ? route.revision : undefined}
        onSelectRevision={(revision) => navigate({ page: "review", revision })}
        settings={settings}
        settingsActive={onSettings}
        onSettings={() => navigate(onSettings ? { page: "project" } : { page: "settings" })}
      />
      <div className="flex min-w-0 flex-1">
        {isMobile ? (
          // 两边都挂着，切换只换显示：对话里没发的草稿和附件不丢。
          <>
            <div hidden={showCanvas} className="contents">{conversation}</div>
            <div hidden={!showCanvas} className="contents">{canvas}</div>
          </>
        ) : (
          <ResizablePanelGroup orientation="horizontal" defaultLayout={layout.defaultLayout} onLayoutChanged={layout.onLayoutChanged}>
            <ResizablePanel id="chat" panelRef={chatPanel} minSize="340px" collapsible collapsedSize={0}
              onResize={(size) => setCanvasMax(showCanvas && size.inPixels === 0)}>
              {conversation}
            </ResizablePanel>
            {showCanvas && (
              <>
                <ResizableHandle />
                <ResizablePanel id="canvas" minSize="420px" defaultSize="58%">{canvas}</ResizablePanel>
              </>
            )}
          </ResizablePanelGroup>
        )}
      </div>
    </SidebarProvider>
  );
}

/** 演示模式：只读夹具，没有对话。 */
function DemoShell({ project, actions, children }: ShellProps) {
  const { route, go } = useCanvasNav();
  return (
    <div className="flex h-svh flex-col bg-canvas">
      <header className="flex h-12 shrink-0 items-center gap-4 border-b bg-background px-4">
        <div className="flex min-w-0 items-baseline gap-2">
          <span className="truncate text-sm font-semibold">{project?.name ?? "SOP Studio"}</span>
          {project && (
            <span className="truncate font-mono text-xs text-muted-foreground">
              {[project.model, project.revision].filter(Boolean).join(" · ")}
            </span>
          )}
        </div>
        {project && <CanvasTabs route={route} go={go} />}
        <div className="ml-auto flex items-center gap-2">{actions}</div>
      </header>
      <main className="@container/canvas min-h-0 flex-1 overflow-auto">{children(route)}</main>
    </div>
  );
}

function Loading() {
  return (
    <div className="flex h-full items-center justify-center">
      <Spinner aria-label="读取中" className="size-5 text-muted-foreground" />
    </div>
  );
}

function EmptyCanvas({ title, children }: { title: string; children?: ReactNode }) {
  return (
    <div className="flex h-full items-center justify-center p-6">
      <Empty>
        <EmptyHeader>
          <EmptyMedia variant="icon"><FileSearch /></EmptyMedia>
          <EmptyTitle>{title}</EmptyTitle>
        </EmptyHeader>
        {children && <EmptyContent>{children}</EmptyContent>}
      </Empty>
    </div>
  );
}

function LoadError({ error, retry }: { error: string; retry: () => void }) {
  return (
    <div className="flex h-full flex-col items-center justify-center gap-3 p-6">
      <p role="alert" className="max-w-md text-center text-sm break-all text-destructive">{error}</p>
      <Button variant="outline" onClick={retry}>重试</Button>
    </div>
  );
}

function Demo() {
  const fixtures = useFixtures();
  const project = fixtures?.project ?? undefined;
  return (
    <Shell project={project} actions={<Badge variant="secondary">演示</Badge>}>
      {(route) => {
        if (!fixtures) return <Loading />;
        if (!project) return <EmptyCanvas title="未读取到项目数据" />;
        if (route.page === "operation") return <OperationPage
          project={project} library={fixtures.library} review={fixtures.review?.history ?? null} pages={fixtures.pages}
          operationId={route.operationId} pageId={route.pageId} assetUrl={fixtureUrl}
        />;
        if (route.page === "review") {
          return fixtures.review
            ? <ReviewPage review={fixtures.review} pages={fixtures.pages} revision={route.revision} />
            : <EmptyCanvas title="未读取到签审数据" />;
        }
        return <ProjectPage project={project} pages={fixtures.pages} assetUrl={fixtureUrl} />;
      }}
    </Shell>
  );
}

type ProjectSelector = {
  projects: Project[];
  selectProject: (id: string) => void;
};

/** 默认签审和同一显式修订是同一个报错上下文。保留 URL 内的项目。 */
function workbookErrorScope(href: string, latest?: number) {
  const url = new URL(href);
  const route = parseRoute(url.hash);
  if (route.page === "review") {
    url.hash = routeHref({ page: "review", revision: route.revision ?? latest });
  }
  return url.href;
}

function LiveProject({
  projectId, library, onOpenFolder, projects, selectProject, openProject, refreshCatalog, entry, finishEntry,
}: ProjectSelector & {
  projectId: string;
  library: CompanyLibrary | null;
  onOpenFolder: (opener?: HTMLElement) => void;
  openProject: (id: string) => void;
  refreshCatalog: () => void;
  entry?: ProjectEntry;
  finishEntry: () => void;
}) {
  const loader = useCallback((signal: AbortSignal) => loadProject(projectId, signal), [projectId]);
  const { result, retry, refresh } = useResource(loader);
  useEffect(() => onWrites(() => refresh()), [refresh]);
  const loaded = result.status === "ready" ? result.data.project : undefined;
  // 首次导入时后端顺带把内置版式建进库，图位从库里读，库也要重读。
  const onImported = useCallback(() => {
    refresh();
    refreshCatalog();
  }, [refresh, refreshCatalog]);
  const folder = useFolder(projectId, Boolean(loaded?.folder), onImported);
  const [dialog, setDialog] = useState<"relocate" | "info">();
  const dialogOpener = useRef<HTMLElement | undefined>(undefined);
  function openDialog(kind: "relocate" | "info", opener?: HTMLElement) {
    dialogOpener.current = opener;
    setDialog(kind);
  }
  const [mutation, setMutation] = useState<"generate" | "recipe" | "return">();
  const [decision, setDecision] = useState<RevisionAction>();
  const navigationVersion = useRef(0);
  useEffect(() => {
    const leftView = () => {
      navigationVersion.current += 1;
      setDecision(undefined);
    };
    window.addEventListener("hashchange", leftView);
    window.addEventListener("popstate", leftView);
    return () => {
      navigationVersion.current += 1;
      window.removeEventListener("hashchange", leftView);
      window.removeEventListener("popstate", leftView);
    };
  }, []);
  const [workbookError, setWorkbookError] = useState<{ scope: string; message: string }>();
  const revisionInput = useRef<HTMLInputElement>(null);
  const data = result.status === "ready" ? result.data : undefined;
  const latest = data?.review.history.revisions.reduce<number | undefined>(
    (number, revision) => number === undefined ? revision.number : Math.max(number, revision.number),
    undefined,
  );
  const render = useRenderJob(projectId, data?.canRender ?? false, refresh);
  const assetUrl = (path: string) => projectFileUrl(projectId, path);

  async function saveWorkbook(kind: "generate" | "return", request: () => Promise<Revision>) {
    const startedAt = window.location.href;
    const failureScope = workbookErrorScope(startedAt, latest);
    const startedVersion = navigationVersion.current;
    setMutation(kind);
    setWorkbookError(undefined);
    try {
      const revision = await request();
      // 回执会更新修订清单，但用户离开后不能替他再选页；走开再返回也算离开。
      if (window.location.href === startedAt && navigationVersion.current === startedVersion) {
        navigate({ page: "review", revision: revision.number });
      }
      refresh();
    } catch (error) {
      setWorkbookError({ scope: failureScope, message: errorText(error) });
    } finally {
      setMutation(undefined);
    }
  }

  function generateDraft() {
    return saveWorkbook("generate", () => generate(projectId));
  }

  async function updateRecipe(pageId: string, recipe: RecipeUpdate) {
    setMutation("recipe");
    setWorkbookError(undefined);
    try {
      await saveRecipe(projectId, pageId, recipe);
      refresh();
    } finally {
      setMutation(undefined);
    }
  }

  function returnWorkbook(file: File) {
    return saveWorkbook("return", () => uploadRevision(projectId, file));
  }

  return (
    <>
      <Shell
        project={data?.project}
        chat={{
          workspace: data && { projectId, project: data.project, pages: data.pages },
          projectLanding: entry && {
            focusReady: result.status !== "loading" && !entry.waitForDialog,
            finish: finishEntry,
          },
          projects,
          revisions: data?.review.history.revisions,
          currentProjectId: projectId,
          folder: loaded?.folder ? folder : undefined,
          onSelectProject: selectProject,
          onOpenFolder,
          onRelocate: (opener) => openDialog("relocate", opener),
          onEditProject: loaded && ((opener) => openDialog("info", opener)),
          onOpenProject: openProject,
        }}
        actions={
          <Button size="sm" onClick={generateDraft} disabled={Boolean(mutation) || render.busy || !data?.pages.length}>
            {mutation === "generate" && <Spinner />}
            {mutation === "generate" ? "正在生成…" : "生成 SOP"}
          </Button>
        }
      >
        {(route) => {
          if (result.status === "loading") return <Loading />;
          if (result.status === "error") return <LoadError error={result.error} retry={retry} />;
          const { project, pages, review, ingest, canRender, comments } = result.data;
          const openRevision = route.page === "review" ? route.revision ?? latest : undefined;
          const activeDecision = decision && decision.revision.number === latest && decision.revision.number === openRevision
            ? decision : undefined;
          // 错误属于发起操作的页面；浏览归档不会继承它，回到发起页仍可处理。
          const workbookErrorHere = workbookError?.scope === workbookErrorScope(window.location.href, latest) ? workbookError.message : undefined;
          return (
            <div className={
              route.page === "operation" ? "flex h-full min-h-0 flex-col overflow-clip" : "flex min-h-full flex-col"
            }>
              {workbookErrorHere && (
                <p role="alert" className="mx-4 mt-4 rounded-md bg-destructive-soft px-3 py-2 text-sm break-all text-destructive">
                  {workbookErrorHere}
                </p>
              )}
              <div className="min-h-0 flex-1">
                {route.page === "operation" ? (
                  <OperationPage project={project} library={library} review={review.history} pages={pages}
                    operationId={route.operationId} pageId={route.pageId} assetUrl={assetUrl} render={canRender ? render : undefined}
                    authoring={ingest ? { ingest, save: updateRecipe, locked: Boolean(mutation) || render.busy } : undefined}
                    drafts={{ projectId, refresh }} comments={comments} hideList
                  />
                ) : route.page === "review" ? (
                  <ReviewPage review={review} pages={pages} revision={route.revision} projectId={projectId} comments={comments}
                    onSign={mutation ? undefined : (number, role) => {
                      const revision = review.history.revisions.find((item) => item.number === number);
                      if (revision) setDecision({ kind: "sign", revision, role });
                    }}
                    onConfirm={mutation ? undefined : (revision) => setDecision({ kind: "confirm", revision })}
                    fileUrl={(item) => revisionUrl(projectId, item.number)}
                    actions={review.history.revisions.length > 0 && <div className="flex items-center gap-2">
                      {review.history.audits.some((a) => a.revision === latest && a.findings.some(isDraftFinding)) && (
                        <BatchConfirmDrafts projectId={projectId} disabled={Boolean(mutation)} done={refresh} />
                      )}
                      <input ref={revisionInput} type="file" accept=".xlsx" aria-label="回传工作簿" hidden
                        onChange={(event) => {
                          const file = event.currentTarget.files?.[0];
                          event.currentTarget.value = "";
                          if (file) void returnWorkbook(file);
                        }} />
                      <Button variant="outline" disabled={Boolean(mutation)} onClick={() => revisionInput.current?.click()}>
                        {mutation === "return" ? <Spinner /> : <Upload />}{mutation === "return" ? "正在复审…" : "回传 XLSX"}
                      </Button>
                    </div>} />
                ) : (
                  <ProjectPage project={project} pages={pages} assetUrl={assetUrl} comments={comments} />
                )}
              </div>
              {activeDecision && <RevisionDecision projectId={projectId} action={activeDecision}
                close={() => setDecision(undefined)} onSaved={() => { setDecision(undefined); refresh(); }} />}
            </div>
          );
        }}
      </Shell>
      {loaded && (
        <>
          <FolderDialog open={dialog === "relocate"} onOpenChange={(open) => setDialog(open ? "relocate" : undefined)}
            title="重新定位项目文件夹" action="定位" initialPath={loaded.folder} returnFocus={dialogOpener.current}
            onSubmit={async (path) => {
              await updateProject(projectId, { folder: path });
              setDialog(undefined);
              refresh();
              folder.reload();
            }} />
          {dialog === "info" && <ProjectInfoDialog project={loaded} open returnFocus={dialogOpener.current} onOpenChange={(open) => { if (!open) setDialog(undefined); }}
            onSaved={() => {
              refresh();
              refreshCatalog();
            }} />}
        </>
      )}
    </>
  );
}

async function loadCatalog(signal: AbortSignal) {
  const [projects, library] = await Promise.all([listProjects(signal), getLibrary(signal)]);
  return { projects, library };
}

function Live() {
  const { result, retry, refresh } = useResource(loadCatalog);
  useEffect(() => onWrites(() => refresh()), [refresh]);
  const [selected, setSelected] = useState(() => new URLSearchParams(window.location.search).get("project"));
  const [opening, setOpening] = useState(false);
  const [entry, setEntry] = useState<ProjectEntry>();
  const finishEntry = useCallback(() => setEntry(undefined), []);
  const folderOpener = useRef<HTMLElement | undefined>(undefined);
  const beginOpenFolder = useCallback((opener?: HTMLElement) => {
    folderOpener.current = opener;
    setOpening(true);
  }, []);

  const selectProject = useCallback((id: string) => {
    const url = new URL(window.location.href);
    url.searchParams.set("project", id);
    window.history.replaceState(null, "", url);
    setSelected(id);
    navigate({ page: "project" });
  }, []);

  const listed = result.status === "ready" ? result.data.projects : undefined;
  const active = listed?.find((project) => project.id === selected)?.id ?? listed?.[0]?.id;
  const chooseProject = (id: string) => {
    if (id !== active) setEntry({ id, waitForDialog: false });
    selectProject(id);
  };

  // 打开文件夹、对话里 Agent 打开的项目，都从这里切过去。列表里已有的项目只在后台重读列表；
  // 新建的项目要等列表读回来才选得中，否则会先落到第一个项目上，所以回到读取中。
  const opened = useCallback((id: string, origin?: "folder") => {
    setEntry(origin === "folder" && id !== active ? { id, waitForDialog: true } : undefined);
    selectProject(id);
    setOpening(false);
    if (listed?.some((project) => project.id === id)) refresh();
    else retry();
  }, [active, selectProject, listed, refresh, retry]);

  const dialog = (
    <FolderDialog open={opening} onOpenChange={setOpening} title="打开项目文件夹" action="打开" returnFocus={folderOpener.current}
      onDismissed={() => setEntry((current) =>
        current?.waitForDialog ? { id: current.id, waitForDialog: false } : current,
      )}
      onSubmit={async (path) => opened((await openFolder(path)).id, "folder")} />
  );
  const chat = {
    projects: listed,
    projectLanding: entry && {
      focusReady: result.status !== "loading" && !entry.waitForDialog,
      finish: finishEntry,
    },
    onOpenFolder: beginOpenFolder,
    onOpenProject: opened,
  };
  let body: ReactNode;
  if (result.status === "loading") {
    body = <Shell chat={chat}>{() => <Loading />}</Shell>;
  } else if (result.status === "error") {
    body = <Shell chat={chat}>{() => <LoadError error={result.error} retry={retry} />}</Shell>;
  } else {
    const { projects, library } = result.data;
    const projectId = active;
    body = projectId ? (
      <LiveProject key={projectId} projectId={projectId} projects={projects} library={library}
        selectProject={chooseProject} onOpenFolder={beginOpenFolder} openProject={opened} refreshCatalog={refresh}
        entry={entry?.id === projectId ? entry : undefined} finishEntry={finishEntry} />
    ) : (
      <Shell chat={chat}>
        {() => (
          <EmptyCanvas title="还没有项目">
            <Button onClick={(event) => beginOpenFolder(event.currentTarget)}><FolderOpen />打开文件夹</Button>
          </EmptyCanvas>
        )}
      </Shell>
    );
  }
  return <>{body}{dialog}</>;
}

export function App() {
  return (
    <TooltipProvider delayDuration={300}>
      {new URLSearchParams(window.location.search).get("demo") === "1" ? <Demo /> : <Live />}
      <Toaster theme="light" position="bottom-right" />
    </TooltipProvider>
  );
}
