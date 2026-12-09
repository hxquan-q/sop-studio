import { FileSearch, FileSpreadsheet, FolderOpen, Maximize2, Minimize2, Upload, X } from "lucide-react";
import { useCallback, useEffect, useRef, useState, type ReactNode } from "react";
import { useDefaultLayout, usePanelRef } from "react-resizable-panels";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Empty, EmptyContent, EmptyHeader, EmptyMedia, EmptyTitle } from "@/components/ui/empty";
import { ResizableHandle, ResizablePanel, ResizablePanelGroup } from "@/components/ui/resizable";
import { SidebarProvider, SidebarTrigger } from "@/components/ui/sidebar";
import { Spinner } from "@/components/ui/spinner";
import { Tabs, TabsContent, TabsList, TabsTrigger } from "@/components/ui/tabs";
import { Toaster } from "@/components/ui/sonner";
import { Tooltip, TooltipContent, TooltipProvider, TooltipTrigger } from "@/components/ui/tooltip";
import { useIsMobile, useIsNarrow } from "@/hooks/use-mobile";
import { ChatPanel } from "./chat/ChatPanel";
import type { Workspace } from "./chat/labels";
import { useChatSettings } from "./chat/useChatSettings";
import { fixtureUrl, useFixtures } from "./data/fixtures";
import { errorText, generate, getLibrary, listProjects, loadProject, openFolder, projectFileUrl, revisionUrl, saveRecipe, updateProject, uploadRevision } from "./lib/api";
import { onWrites } from "./lib/chat";
import { navigate, routeHref, useRoute, type Route } from "./lib/route";
import type { CompanyLibrary } from "./model/CompanyLibrary";
import type { FolderState } from "./model/FolderState";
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
import { useFolder } from "./shell/useFolder";
import { useRenderJob } from "./lib/useRenderJob";
import { useResource } from "./lib/useResource";

const CANVAS_OPEN_KEY = "sop-studio.canvas-open";
const RAIL_OPEN_KEY = "sop-studio.rail-open";

type CanvasView = "project" | "operation" | "review";

/** 在线模式的主工作台用到的项目数据和操作；Demo 不传。 */
type ChatSlot = {
  workspace?: Workspace;
  projects?: readonly Project[];
  revisions?: readonly Revision[];
  currentProjectId?: string;
  folder?: FolderState;
  onSelectProject?: (projectId: string) => void;
  onOpenFolder: () => void;
  onEditProject?: () => void;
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
    if (route.page === "operation" && route.operationId) lastOperation.current = route;
    if (route.page === "review" && route.revision !== undefined) lastRevision.current = route.revision;
  }, [route]);
  const go = (page: string) => navigate(page === "operation"
    ? lastOperation.current
    : page === "review"
      ? { page, revision: lastRevision.current }
      : { page: "project" });
  return { route, go };
}

function CanvasTabs() {
  return (
    <TabsList variant="line" aria-label="SOP 工作区" className="gap-0 sm:gap-1">
      <TabsTrigger value="project">资料</TabsTrigger>
      <TabsTrigger value="operation">工序</TabsTrigger>
      <TabsTrigger value="review">生成与复审</TabsTrigger>
    </TabsList>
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
  const compact = useIsNarrow(1024);
  const [canvasOpen, setCanvasOpen] = useState(() => localStorage.getItem(CANVAS_OPEN_KEY) !== "0" || route.page !== "project");
  const [railOpen, setRailOpen] = useState(() => localStorage.getItem(RAIL_OPEN_KEY) !== "0");
  const [canvasMax, setCanvasMax] = useState(false);
  const chatPanel = usePanelRef();
  const onSettings = route.page === "settings";
  const layoutDraft = route.page === "layout" ? route.draftId : undefined;
  const pinned = onSettings || layoutDraft !== undefined;
  const showCanvas = canvasOpen || pinned;
  const hasTabs = Boolean(project) && !pinned;
  const layout = useDefaultLayout({ id: "sop-workbench", panelIds: showCanvas ? ["chat", "canvas"] : ["chat"], storage: localStorage });
  // 编审页正开着的工序，作为发消息时 Agent 的焦点。
  const ws = chat.workspace;
  const shown = ws && route.page === "operation" ? shownOperation(ws.project, ws.pages, route.operationId)?.id : undefined;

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
      || (route.page === "operation" && prev.page === "operation"
        && (prev.operationId !== route.operationId || prev.pageId !== route.pageId))
      || (route.page === "review" && prev.page === "review" && prev.revision !== route.revision)
      || (route.page === "layout" && prev.page === "layout" && prev.draftId !== route.draftId);
    if (changed && route.page !== "project") setCanvasOpen(true);
  }, [route]);

  const closeCanvas = useCallback(() => {
    if (pinned) navigate({ page: "project" });
    setCanvasOpen(false);
    setCanvasMax(false);
  }, [pinned]);

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if ((e.ctrlKey || e.metaKey) && !e.shiftKey && !e.altKey && e.key.toLowerCase() === "l") {
        e.preventDefault();
        if (showCanvas) closeCanvas();
        else setCanvasOpen(true);
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [closeCanvas, showCanvas]);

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

  const canvasBody = (
    <>
      <header className="flex h-12 shrink-0 items-center gap-1.5 border-b bg-background px-2 sm:gap-2 sm:px-3">
        {(isMobile || !railOpen) && <SidebarTrigger aria-label="展开侧栏" className="shrink-0 text-muted-foreground" />}
        {onSettings ? (
          <h2 className="text-sm font-medium">模型与设置</h2>
        ) : layoutDraft !== undefined ? (
          <h2 className="text-sm font-medium">版式</h2>
        ) : hasTabs ? (
          <CanvasTabs />
        ) : (
          <h2 className="text-sm font-medium">工作区</h2>
        )}
        <div className="ml-auto flex shrink-0 items-center gap-1">
          {!pinned && actions}
          {!compact && (
            <IconAction label={canvasMax ? "还原画布" : "放大画布"} onClick={() => setCanvasMax((max) => !max)}>
              {canvasMax ? <Minimize2 /> : <Maximize2 />}
            </IconAction>
          )}
          <IconAction label="收起画布" onClick={closeCanvas}><X /></IconAction>
        </div>
      </header>
      <main className="@container/canvas min-h-0 flex-1 overflow-auto">
        {onSettings ? <SettingsPage /> : layoutDraft !== undefined ? <LayoutPage key={layoutDraft} draftId={layoutDraft} />
          : hasTabs ? <TabsContent value={route.page} className="h-full min-h-0">{children(route)}</TabsContent> : children(route)}
      </main>
    </>
  );
  const canvas = (
    <section aria-label="产物画布" className="flex h-full w-full min-w-0 flex-col bg-canvas">
      {hasTabs
        ? <Tabs value={route.page} onValueChange={go} activationMode="manual" className="h-full min-h-0 gap-0">{canvasBody}</Tabs>
        : canvasBody}
    </section>
  );

  return (
    <SidebarProvider open={railOpen} onOpenChange={setRailOpen} className="h-svh min-h-0 overflow-hidden">
      <ProjectSidebar
        ws={ws}
        project={project}
        projects={chat.projects}
        currentProjectId={chat.currentProjectId}
        onSelectProject={(id) => {
          chat.onSelectProject?.(id);
          setCanvasOpen(true);
        }}
        onOpenFolder={chat.onOpenFolder}
        onEditProject={chat.onEditProject}
        folder={chat.folder}
        onSources={() => openView("project")}
        sourcesActive={showCanvas && route.page === "project"}
        currentOperation={shown}
        onSelectOperation={(operationId) => { navigate({ page: "operation", operationId }); setCanvasOpen(true); }}
        revisions={chat.revisions}
        currentRevision={route.page === "review" ? route.revision : undefined}
        onSelectRevision={(revision) => { navigate({ page: "review", revision }); setCanvasOpen(true); }}
        settings={settings}
        settingsActive={onSettings}
        onSettings={() => onSettings ? openView("project") : navigate({ page: "settings" })}
      />
      <div className="flex min-w-0 flex-1">
        {compact ? (
          // 两边都挂着，切换只换显示：对话里没发的草稿和附件不丢。
          <>
            <div className="h-full min-w-0 flex-1" hidden={showCanvas}>{conversation}</div>
            <div hidden={!showCanvas} className="contents">{canvas}</div>
          </>
        ) : (
          <ResizablePanelGroup orientation="horizontal" defaultLayout={layout.defaultLayout} onLayoutChanged={layout.onLayoutChanged}>
            <ResizablePanel id="chat" panelRef={chatPanel} minSize="280px" collapsible collapsedSize={0}
              onResize={(size) => setCanvasMax(showCanvas && size.inPixels === 0)}>
              {conversation}
            </ResizablePanel>
            {showCanvas && (
              <>
                <ResizableHandle aria-label="调整对话和画布宽度" />
                <ResizablePanel id="canvas" minSize="420px" defaultSize="62%">{canvas}</ResizablePanel>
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
  const tabbed = Boolean(project) && (route.page === "project" || route.page === "operation" || route.page === "review");
  const frame = (
    <>
      <header className="flex h-12 shrink-0 items-center gap-2 border-b bg-background px-2 sm:gap-4 sm:px-4">
        <div className="flex min-w-0 items-baseline gap-2">
          <span className="truncate text-sm font-semibold">{project?.name ?? "SOP Studio"}</span>
          {project && (
            <span className="truncate font-mono text-xs text-muted-foreground">
              {[project.model, project.revision].filter(Boolean).join(" · ")}
            </span>
          )}
        </div>
        {tabbed && <CanvasTabs />}
        <div className="ml-auto flex items-center gap-2">{actions}</div>
      </header>
      <main className="@container/canvas min-h-0 flex-1 overflow-auto">
        {tabbed ? <TabsContent value={route.page} className="h-full min-h-0">{children(route)}</TabsContent> : children(route)}
      </main>
    </>
  );
  return tabbed
    ? <Tabs value={route.page} onValueChange={go} activationMode="manual" className="h-svh gap-0 bg-canvas">{frame}</Tabs>
    : <div className="flex h-svh flex-col bg-canvas">{frame}</div>;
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

function LiveProject({ projectId, library, onOpenFolder, projects, selectProject, openProject, refreshCatalog }: ProjectSelector & {
  projectId: string;
  library: CompanyLibrary | null;
  onOpenFolder: () => void;
  openProject: (id: string) => void;
  refreshCatalog: () => void;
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
  const [mutation, setMutation] = useState<"generate" | "recipe" | "return">();
  const [decision, setDecision] = useState<RevisionAction>();
  const [workbookError, setWorkbookError] = useState("");
  const [outputWarning, setOutputWarning] = useState<{ revision: number; reason: string }>();
  const revisionInput = useRef<HTMLInputElement>(null);
  const data = result.status === "ready" ? result.data : undefined;
  const render = useRenderJob(projectId, data?.canRender ?? false, refresh);
  const assetUrl = (path: string) => projectFileUrl(projectId, path);
  const workLocked = Boolean(mutation) || Boolean(decision) || render.busy || folder.busy || folder.state?.import.kind === "running";

  async function generateDraft() {
    setMutation("generate");
    setWorkbookError("");
    try {
      const revision = await generate(projectId);
      setOutputWarning(revision.outputSkipped ? { revision: revision.number, reason: revision.outputSkipped } : undefined);
      navigate({ page: "review", revision: revision.number });
      refresh();
      if (loaded?.folder) folder.reload();
    } catch (error) {
      setWorkbookError(`生成 SOP 失败：${errorText(error)}`);
    } finally {
      setMutation(undefined);
    }
  }

  async function updateRecipe(pageId: string, recipe: RecipeUpdate) {
    setMutation("recipe");
    try {
      await saveRecipe(projectId, pageId, recipe);
      refresh();
    } finally {
      setMutation(undefined);
    }
  }

  async function returnWorkbook(file: File) {
    setMutation("return");
    setWorkbookError("");
    try {
      const revision = await uploadRevision(projectId, file);
      navigate({ page: "review", revision: revision.number });
      refresh();
    } catch (error) {
      setWorkbookError(`回传 XLSX 失败：${errorText(error)}`);
    } finally {
      setMutation(undefined);
    }
  }

  return (
    <>
      <Shell
        project={data?.project}
        chat={{
          workspace: data && { projectId, project: data.project, pages: data.pages },
          projects,
          revisions: data?.review.history.revisions,
          currentProjectId: projectId,
          folder: loaded?.folder ? folder.state : undefined,
          onSelectProject: selectProject,
          onOpenFolder,
          onEditProject: loaded && (() => setDialog("info")),
          onOpenProject: openProject,
        }}
      >
        {(route) => {
          if (result.status === "loading") return <Loading />;
          if (result.status === "error") return <LoadError error={result.error} retry={retry} />;
          const { project, pages, review, ingest, canRender, comments } = result.data;
          const latest = review.history.revisions.reduce<number | undefined>((max, item) => Math.max(max ?? 0, item.number), undefined);
          const viewedRevision = route.page === "review" ? route.revision ?? latest : undefined;
          return (
            <>
              {route.page === "operation" ? (
                <OperationPage project={project} library={library} review={review.history} pages={pages}
                  operationId={route.operationId} pageId={route.pageId} assetUrl={assetUrl} render={canRender ? render : undefined}
                  authoring={ingest ? { ingest, save: updateRecipe, locked: workLocked } : undefined}
                  drafts={{ projectId, refresh }} comments={comments} hideList
                />
              ) : route.page === "review" ? (
                <ReviewPage review={review} pages={pages} revision={route.revision} projectId={projectId} comments={comments}
                  onSign={workLocked ? undefined : (number, role) => {
                    const revision = review.history.revisions.find((item) => item.number === number);
                    if (revision) setDecision({ kind: "sign", revision, role });
                  }}
                  onConfirm={workLocked ? undefined : (revision) => setDecision({ kind: "confirm", revision })}
                  fileUrl={(item) => revisionUrl(projectId, item.number)}
                  updateActions={viewedRevision === latest && review.history.audits.some((a) =>
                    a.revision === latest && a.findings.some(isDraftFinding)) && (
                    <BatchConfirmDrafts projectId={projectId} disabled={workLocked} done={refresh} />
                  )}
                  notice={<>
                    {workbookError && <p role="alert" className="rounded-md bg-destructive-soft px-3 py-2 text-sm wrap-anywhere text-destructive">{workbookError}</p>}
                    {outputWarning && outputWarning.revision === viewedRevision && (
                      <p role="status" className="rounded-md bg-warning-soft px-3 py-2 text-sm wrap-anywhere text-warning">
                        修订已生成，未另存至项目文件夹：{outputWarning.reason}
                      </p>
                    )}
                  </>}
                  emptyAction={pages.length === 0 && <Button asChild size="sm" variant="outline"><a href={routeHref({ page: "project" })}>查看资料</a></Button>}
                  actions={<>
                    <Button size="sm" variant={latest === undefined ? "default" : "outline"}
                      onClick={generateDraft} disabled={workLocked || !pages.length}>
                      {mutation === "generate" ? <Spinner aria-hidden="true" /> : <FileSpreadsheet data-icon="inline-start" />}
                      {mutation === "generate" ? "正在生成与复审…" : latest === undefined ? "生成 SOP" : "重新生成 SOP"}
                    </Button>
                    {latest !== undefined && <>
                      <input ref={revisionInput} type="file" accept=".xlsx" aria-label="回传工作簿" hidden disabled={workLocked}
                        onChange={(event) => {
                          const file = event.currentTarget.files?.[0];
                          event.currentTarget.value = "";
                          if (file && !workLocked) void returnWorkbook(file);
                        }} />
                      <Button size="sm" variant="outline" disabled={workLocked} onClick={() => revisionInput.current?.click()}>
                        {mutation === "return" ? <Spinner aria-hidden="true" /> : <Upload data-icon="inline-start" />}
                        {mutation === "return" ? "正在复审回传…" : "回传 XLSX"}
                      </Button>
                    </>}
                  </>} />
              ) : (
                <ProjectPage project={project} pages={pages} assetUrl={assetUrl} comments={comments}
                  sources={{ folder: project.folder ? folder : undefined, archived: Boolean(ingest),
                    onRelocate: () => setDialog("relocate"), disabled: Boolean(mutation) || Boolean(decision) }} />
              )}
              {decision && <RevisionDecision projectId={projectId} action={decision}
                close={() => setDecision(undefined)} onSaved={() => { setDecision(undefined); refresh(); }} />}
            </>
          );
        }}
      </Shell>
      {loaded && (
        <>
          <FolderDialog open={dialog === "relocate"} onOpenChange={(open) => setDialog(open ? "relocate" : undefined)}
            title={loaded.folder ? "重新定位项目文件夹" : "绑定项目文件夹"} action={loaded.folder ? "定位" : "绑定"} initialPath={loaded.folder}
            onSubmit={async (path) => {
              await updateProject(projectId, { folder: path });
              setDialog(undefined);
              refresh();
              refreshCatalog();
              if (loaded.folder) folder.reload();
            }} />
          {dialog === "info" && <ProjectInfoDialog project={loaded} open onOpenChange={(open) => { if (!open) setDialog(undefined); }}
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

  const selectProject = useCallback((id: string) => {
    const url = new URL(window.location.href);
    url.searchParams.set("project", id);
    window.history.replaceState(null, "", url);
    localStorage.setItem(CANVAS_OPEN_KEY, "1");
    setSelected(id);
    navigate({ page: "project" });
  }, []);

  const listed = result.status === "ready" ? result.data.projects : undefined;

  // 打开文件夹、对话里 Agent 打开的项目，都从这里切过去。列表里已有的项目只在后台重读列表；
  // 新建的项目要等列表读回来才选得中，否则会先落到第一个项目上，所以回到读取中。
  const opened = useCallback((id: string) => {
    selectProject(id);
    setOpening(false);
    if (listed?.some((project) => project.id === id)) refresh();
    else retry();
  }, [selectProject, listed, refresh, retry]);

  const dialog = (
    <FolderDialog open={opening} onOpenChange={setOpening} title="打开项目文件夹" action="打开"
      onSubmit={async (path) => opened((await openFolder(path)).id)} />
  );
  const chat = {
    projects: listed,
    onOpenFolder: () => setOpening(true),
    onOpenProject: opened,
  };
  let body: ReactNode;
  if (result.status === "loading") {
    body = <Shell chat={chat}>{() => <Loading />}</Shell>;
  } else if (result.status === "error") {
    body = <Shell chat={chat}>{() => <LoadError error={result.error} retry={retry} />}</Shell>;
  } else {
    const { projects, library } = result.data;
    const projectId = projects.find((project) => project.id === selected)?.id ?? projects[0]?.id;
    body = projectId ? (
      <LiveProject key={projectId} projectId={projectId} projects={projects} library={library}
        selectProject={selectProject} onOpenFolder={() => setOpening(true)} openProject={opened} refreshCatalog={refresh} />
    ) : (
      <Shell chat={chat}>
        {() => (
          <EmptyCanvas title="还没有项目">
            <Button onClick={() => setOpening(true)}><FolderOpen />打开文件夹</Button>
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
