import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState, type CSSProperties, type ReactNode } from "react";
import { useGroupRef, type Layout, type LayoutChangedMeta } from "react-resizable-panels";
import { ResizableHandle, ResizablePanel, ResizablePanelGroup } from "@/components/ui/resizable";
import { SidebarProvider } from "@/components/ui/sidebar";
import { useIsNarrow } from "@/hooks/use-mobile";
import { ChatPanel } from "../chat/ChatPanel";
import type { WorkbookLanding } from "../chat/ArtifactCard";
import type { Workspace } from "../chat/labels";
import { useChatSettings, usableModels } from "../chat/useChatSettings";
import { navigate, navigateProjectRoute, routeHref, selectedProjectId, type Route } from "../lib/route";
import type { FolderState } from "../model/FolderState";
import type { Project } from "../model/Project";
import type { Revision } from "../model/Revision";
import { LayoutPage } from "../pages/layout/LayoutPage";
import { shownOperation } from "../pages/operation/OperationPage";
import { SettingsPage } from "../pages/settings/SettingsPage";
import { CanvasFrame, isCanvasRoute, useCanvasNav, type CanvasView } from "./CanvasFrame";
import { ProjectSidebar } from "./ProjectSidebar";
import { useCanvasReference } from "./useCanvasReference";
import { WorkbenchToolbar, type ProjectSwitcherMounted } from "./WorkbenchToolbar";
import { paneLayout, preferredMode, savedSplit, saveMode, saveSplit, type PaneMode } from "./workbenchLayout";

const RAIL_OPEN_KEY = "sop-studio.rail-open";
const SIDEBAR_STYLE = { "--sidebar-width": "14rem" } as CSSProperties;

export type ProjectLanding = { focusReady: boolean; finish: () => void };

export type WorkbenchProject = {
  workspace?: Workspace;
  projectLanding?: ProjectLanding;
  projects?: readonly Project[];
  revisions?: readonly Revision[];
  currentProjectId?: string;
  folder?: FolderState;
  folderStatusUnknown?: boolean;
  onSelectProject?: (projectId: string, enterCanvas: boolean) => void;
  onProjectSwitcherMount?: ProjectSwitcherMounted;
  onOpenFolder: () => void;
  onEditProject?: (invoker: HTMLButtonElement) => void;
  onOpenProject: (projectId: string) => void;
};

export function WorkbenchShell({ project, chat, children }: {
  project?: Project;
  chat: WorkbenchProject;
  children: (route: Route) => ReactNode;
}) {
  const { route, visit, backToWorkspace } = useCanvasNav();
  const settings = useChatSettings();
  const compact = useIsNarrow(1024);
  const [railOpen, setRailOpen] = useState(() => localStorage.getItem(RAIL_OPEN_KEY) !== "0");
  const [desktopChoice, setDesktopChoice] = useState(() => {
    const saved = preferredMode(localStorage);
    return saved === "agent" && route.page !== "project" ? null : saved;
  });
  const [compactPane, setCompactPane] = useState<"agent" | "canvas">(() => desktopChoice === "agent" ? "agent" : "canvas");
  const hasModel = settings.status === "ready" && usableModels(settings.settings).length > 0;
  const automatic = hasModel ? "split" : "canvas";
  const pinned = !isCanvasRoute(route);
  const mode = pinned ? "canvas" : compact ? compactPane : desktopChoice ?? automatic;
  const showAgent = mode !== "canvas";
  const showCanvas = mode !== "agent";
  const group = useGroupRef();
  const navButton = useRef<HTMLButtonElement>(null);
  const split = useRef(savedSplit(localStorage));
  const initialLayout = useRef(paneLayout(mode, split.current));
  const chatOrigin = useRef<HTMLAnchorElement | null>(null);
  const pendingEntry = useRef<string | null>(null);
  const pendingReturn = useRef<HTMLAnchorElement | null>(null);
  const activeProject = project ?? chat.projects?.find(({ id }) => id === chat.currentProjectId);
  const ws = chat.workspace;
  const shown = ws && route.page === "operation" ? shownOperation(ws.project, ws.pages, route.operationId)?.id : undefined;
  const currentPage = route.page === "operation" && shown
    ? ws?.pages.find((page) => page.operationId === shown && (!route.pageId || page.id === route.pageId))?.id
    : undefined;
  const { canvas, requestReference, requestWorkbook, returnToReference } = useCanvasReference(route, ws?.projectId, showCanvas);
  const currentRevision = route.page === "review"
    ? route.revision ?? chat.revisions?.reduce<number | undefined>((max, entry) => Math.max(max ?? 0, entry.number), undefined)
    : undefined;

  useEffect(() => {
    localStorage.setItem(RAIL_OPEN_KEY, railOpen ? "1" : "0");
  }, [railOpen]);

  const setDesktopMode = useCallback((next: PaneMode) => {
    setDesktopChoice(next);
    saveMode(localStorage, next);
  }, []);

  const revealWorkspace = useCallback(() => {
    setCompactPane("canvas");
    if (!compact && desktopChoice === "agent") setDesktopMode(automatic);
  }, [automatic, compact, desktopChoice, setDesktopMode]);

  const href = routeHref(route);
  const previousRoute = useRef({ href, pinned });
  useEffect(() => {
    const previous = previousRoute.current;
    previousRoute.current = { href, pinned };
    if (href !== previous.href && !previous.pinned && !pinned) revealWorkspace();
  }, [href, pinned, revealWorkspace]);

  useLayoutEffect(() => {
    group.current?.setLayout(paneLayout(mode, split.current));
  }, [group, mode]);

  const landing = chat.projectLanding;
  useLayoutEffect(() => {
    if (!landing) return;
    if (route.page !== "project") {
      // hashchange 可晚于新项目的挂载；只有用户已经离开目标才取消。
      if (window.location.hash !== routeHref({ page: "project" })) landing.finish();
      return;
    }
    if (!showCanvas) {
      revealWorkspace();
      return;
    }
    if (!landing.focusReady) return;
    const frame = requestAnimationFrame(() => {
      if (document.activeElement === document.body) {
        canvas.current?.querySelector<HTMLElement>("#workbench-canvas")?.focus({ preventScroll: true });
      }
      landing.finish();
    });
    return () => cancelAnimationFrame(frame);
  }, [landing, route.page, showCanvas, revealWorkspace]);

  useLayoutEffect(() => {
    if (pendingEntry.current && window.location.hash !== pendingEntry.current) {
      // 有别的导航先完成时，日后打开同一地址也不再接管焦点。
      pendingEntry.current = null;
      chatOrigin.current = null;
    }
    if (showCanvas && route.page === "operation" && currentPage && href === pendingEntry.current) {
      pendingEntry.current = null;
      if (document.activeElement === chatOrigin.current || document.activeElement === document.body) {
        canvas.current?.querySelector<HTMLElement>("#workbench-canvas")?.focus({ preventScroll: true });
      }
    }
    if (!showCanvas && pendingReturn.current) {
      const trigger = pendingReturn.current;
      pendingReturn.current = null;
      const active = document.activeElement;
      if (trigger.isConnected && !trigger.closest("[hidden], [inert]") &&
        (active === document.body || canvas.current?.contains(active))) {
        trigger.focus({ preventScroll: true });
      }
    }
  }, [href, route.page, showCanvas, currentPage]);

  function openChangePage(anchor: HTMLAnchorElement) {
    chatOrigin.current = anchor;
    pendingEntry.current = anchor.hash;
  }

  function chooseMode(next: PaneMode) {
    if (next === "agent") {
      landing?.finish();
      pendingEntry.current = null;
      pendingReturn.current = !returnToReference() && canvas.current?.contains(document.activeElement) ? chatOrigin.current : null;
      chatOrigin.current = null;
    }
    if (compact) setCompactPane(next === "agent" ? "agent" : "canvas");
    else setDesktopMode(next);
  }

  function layoutChanged(layout: Layout, { isUserInteraction, requestedLayout }: LayoutChangedMeta) {
    if (!isUserInteraction || mode !== "split") return;
    if (layout.agent === 0 || layout.canvas === 0) {
      setDesktopMode(layout.agent === 0 ? "canvas" : "agent");
      return;
    }
    const percentage = requestedLayout?.agent ?? layout.agent;
    if (percentage !== undefined && percentage > 0 && percentage < 100) {
      split.current = percentage;
      saveSplit(localStorage, percentage);
    }
  }

  function inCurrentProject(id: string) {
    return ws?.projectId === id && ws.project.id === id && (selectedProjectId() ?? ws.projectId) === id;
  }

  function openRoute(target: Route, projectId?: string, workbook?: WorkbookLanding, stillCurrent?: () => boolean) {
    if (projectId !== undefined && !inCurrentProject(projectId)) return;
    if (workbook) {
      if (!projectId || target.page !== "review" || target.revision === undefined || !stillCurrent?.() ||
          !ws?.revisions?.some((item) => item.number === target.revision && item.file.sha256 === workbook.sha256)) return;
      requestWorkbook(projectId, target.revision, workbook, stillCurrent);
    }
    if (isCanvasRoute(target)) revealWorkspace();
    if (projectId !== undefined) navigateProjectRoute(projectId, target);
    else navigate(target);
  }

  function openView(view: CanvasView) {
    revealWorkspace();
    visit(view);
  }

  const names = useMemo(() => {
    const result = new Map((chat.projects ?? []).map((item) => [item.id, item.name]));
    if (activeProject) result.set(activeProject.id, activeProject.name);
    return result;
  }, [activeProject, chat.projects]);
  const onOperation = (operationId: string) => openRoute({ page: "operation", operationId });
  const onRevision = (revision: number) => openRoute({ page: "review", revision });

  return (
    <SidebarProvider open={railOpen} onOpenChange={setRailOpen} style={SIDEBAR_STYLE}
      className="h-svh min-h-0 flex-col overflow-hidden bg-background">
      <WorkbenchToolbar navButton={navButton} project={activeProject} projects={chat.projects} revisions={chat.revisions}
        mode={mode} compact={compact} pinned={pinned} setMode={chooseMode} onBack={backToWorkspace}
        onOperation={onOperation} onRevision={onRevision} onSelectProject={(id) => {
          revealWorkspace();
          chat.onSelectProject?.(id, !showCanvas);
        }} onProjectSwitcherMount={chat.onProjectSwitcherMount} onOpenFolder={chat.onOpenFolder} onEditProject={chat.onEditProject} />
      <div className="flex min-h-0 min-w-0 flex-1">
        <ProjectSidebar navButton={navButton} project={activeProject} folder={chat.folder} folderStatusUnknown={chat.folderStatusUnknown}
          onOpenFolder={chat.onOpenFolder}
          onSources={() => openView("project")} sourcesActive={showCanvas && route.page === "project"}
          currentOperation={showCanvas ? shown : undefined} onSelectOperation={onOperation}
          revisions={chat.revisions} currentRevision={showCanvas ? currentRevision : undefined}
          onSelectRevision={onRevision} settings={settings} settingsActive={route.page === "settings"}
          onSettings={() => route.page === "settings" ? backToWorkspace() : openRoute({ page: "settings" })} />
        <div className="min-h-0 min-w-0 flex-1">
          <ResizablePanelGroup orientation="horizontal" groupRef={group} defaultLayout={initialLayout.current}
            onLayoutChanged={layoutChanged}>
            <ResizablePanel id="agent" minSize={284} collapsible collapsedSize={0}>
              <div className="h-full min-w-0" id="agent-pane" hidden={!showAgent}>
                <ChatPanel ws={ws} folder={chat.folder} focus={shown ? { kind: "operation", operationId: shown } : undefined}
                  currentPage={currentPage} onOpenChangePage={openChangePage}
                  settings={settings} projectNames={names} visible={showAgent} settingsActive={route.page === "settings"}
                  onOpenProject={(id) => { revealWorkspace(); chat.onOpenProject(id); }} onNavigate={openRoute}
                  onNavigateReference={(request, current) => {
                    if (!inCurrentProject(request.projectId)) return;
                    requestReference(request, current);
                    openRoute(request.destination, request.projectId);
                  }} />
              </div>
            </ResizablePanel>
            <ResizableHandle disabled={mode !== "split"} aria-label="调整 Agent 和画布宽度" aria-hidden={mode !== "split"}
              className={mode === "split" ? "hover:bg-primary/60 active:bg-primary" : "hidden"} />
            <ResizablePanel id="canvas" minSize={460} collapsible collapsedSize={0}>
              <section ref={canvas} aria-label="产物画布" className="h-full min-w-0" hidden={!showCanvas}>
                <CanvasFrame route={route} tabbed={Boolean(activeProject) && !pinned} onView={openView}
                  describedBy={route.page === "project" && project ? "project-overview-title" : undefined}
                  title={route.page === "settings" ? "模型与设置" : route.page === "layout" ? "版式" : "工作区"}>
                  {route.page === "settings" ? <SettingsPage />
                    : route.page === "layout" ? <LayoutPage key={route.draftId} draftId={route.draftId} />
                    : children(route)}
                </CanvasFrame>
              </section>
            </ResizablePanel>
          </ResizablePanelGroup>
        </div>
      </div>
    </SidebarProvider>
  );
}
