import { PanelRightClose } from "lucide-react";
import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { useGroupRef, type Layout, type LayoutChangedMeta } from "react-resizable-panels";
import { Button } from "@/components/ui/button";
import { Tooltip, TooltipContent, TooltipTrigger } from "@/components/ui/tooltip";
import { ResizableHandle, ResizablePanel, ResizablePanelGroup } from "@/components/ui/resizable";
import { useIsNarrow } from "@/hooks/use-mobile";
import { ChatPanel } from "../chat/ChatPanel";
import type { WorkbookLanding } from "../chat/ArtifactCard";
import type { Workspace } from "../chat/labels";
import { defaultModel, useChatSettings } from "../chat/useChatSettings";
import { navigate, navigateProjectRoute, parseRoute, routeHref, selectedProjectId, type Route } from "../lib/route";
import type { FolderState } from "../model/FolderState";
import type { Project } from "../model/Project";
import type { Revision } from "../model/Revision";
import { LayoutPage } from "../pages/layout/LayoutPage";
import { shownOperation } from "../pages/operation/OperationPage";
import { SettingsPage } from "../pages/settings/SettingsPage";
import { CanvasFrame, canvasArea, useCanvasNav, type CanvasArea } from "./CanvasFrame";
import { SettingsNav } from "./SettingsNav";
import { useCanvasReference } from "./useCanvasReference";
import { WorkbenchToolbar, type ProjectSwitcherMounted } from "./WorkbenchToolbar";
import { paneLayout, preferredPane, savedSplit, savePane, saveSplit, type CompactPane } from "./workbenchLayout";

export type ProjectLanding = { focusReady: boolean; preferAgent?: boolean; finish: () => void };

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
  /** 演示没有后端，不提供。 */
  onOpenFolder?: () => void;
  onEditProject?: (invoker: HTMLButtonElement) => void;
  onOpenProject: (projectId: string) => void;
};

/** 明确的工作簿、工序和设置深链优先于上次的布局。 */
function initialPane(): CompactPane | undefined {
  return window.location.hash.replace(/^#\/?/, "") === "" ? preferredPane(localStorage) : "canvas";
}

export function WorkbenchShell({ project, chat, badge, children }: {
  project?: Project;
  chat: WorkbenchProject;
  badge?: ReactNode;
  children: (route: Route) => ReactNode;
}) {
  const { route, visit } = useCanvasNav();
  const settings = useChatSettings();
  const compact = useIsNarrow(1024);
  const [requestedPane, setRequestedPane] = useState(initialPane);
  const activeProject = project ?? chat.projects?.find(({ id }) => id === chat.currentProjectId);
  const startInChat = activeProject || (chat.projects?.length === 0 && !selectedProjectId());
  const configured = settings.status === "ready" && Boolean(defaultModel(settings.settings));
  const agentFirst = startInChat && configured && chat.folder?.import.kind !== "running";
  const pane = requestedPane ?? (agentFirst ? "agent" : "canvas");
  const mode = compact || pane === "agent" ? pane : "split";
  const showAgent = mode !== "canvas";
  const showCanvas = mode !== "agent";
  const group = useGroupRef();
  const split = useRef(savedSplit(localStorage));
  const initialLayout = useRef(paneLayout(mode, split.current));
  const chatOrigin = useRef<HTMLAnchorElement | null>(null);
  const pendingEntry = useRef<string | null>(null);
  const pendingReturn = useRef<HTMLElement | null>(null);
  const agentPane = useRef<HTMLDivElement>(null);
  const ws = chat.workspace;
  // 空地址也会解析成工作簿；只看对话时，未打开的默认工序不应成为消息焦点。
  const shown = ws && route.page === "operation" && (showCanvas || route.operationId)
    ? shownOperation(ws.project, ws.pages, route.operationId)?.id : undefined;
  const currentPage = route.page === "operation" && shown
    ? ws?.pages.find((page) => page.operationId === shown && (!route.pageId || page.id === route.pageId))?.id
    : undefined;
  const { canvas, requestReference, requestWorkbook, returnToReference } = useCanvasReference(route, ws?.projectId, showCanvas);

  const revealWorkspace = useCallback(() => setRequestedPane("canvas"), []);

  const href = routeHref(route);
  const previousHash = useRef(window.location.hash);
  useEffect(() => {
    const hash = window.location.hash;
    if (hash !== previousHash.current) setRequestedPane(initialPane());
    previousHash.current = hash;
  }, [route]);

  useLayoutEffect(() => {
    group.current?.setLayout(paneLayout(mode, split.current));
  }, [group, mode]);

  const landing = chat.projectLanding;
  useLayoutEffect(() => {
    if (!landing) return;
    if (landing.preferAgent && window.location.hash) {
      landing.finish();
      return;
    }
    if (route.page !== "operation") {
      // hashchange 可晚于新项目的挂载；只有用户已经离开目标才取消。
      if (parseRoute(window.location.hash).page !== "operation") landing.finish();
      return;
    }
    if (!landing.focusReady || (landing.preferAgent && settings.status === "loading")) return;
    // 新目录的整本派活不自动选中第一道工序；无模型时保留工作簿入口。
    const toAgent = landing.preferAgent && configured;
    if (toAgent && requestedPane !== "agent") {
      setRequestedPane("agent");
      return;
    }
    if (!toAgent && !showCanvas) {
      revealWorkspace();
      return;
    }
    const frame = requestAnimationFrame(() => {
      if (document.activeElement === document.body) {
        const target = toAgent ? agentPane.current : canvas.current?.querySelector<HTMLElement>("#workbench-canvas");
        target?.focus({ preventScroll: true });
      }
      landing.finish();
    });
    return () => cancelAnimationFrame(frame);
  }, [landing, route.page, showCanvas, revealWorkspace, configured, settings.status, requestedPane]);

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

  function choosePane(next: CompactPane) {
    if (next === "agent" || landing?.preferAgent) landing?.finish();
    if (next === "agent") {
      pendingEntry.current = null;
      pendingReturn.current = !returnToReference() && canvas.current?.contains(document.activeElement) ? chatOrigin.current ?? agentPane.current : null;
      chatOrigin.current = null;
    }
    setRequestedPane(next);
    savePane(localStorage, next);
  }

  function layoutChanged(layout: Layout, { isUserInteraction, requestedLayout }: LayoutChangedMeta) {
    if (!isUserInteraction || mode !== "split") return;
    // 折叠走显式按钮，拖动只调整宽度。
    if (!layout.agent || !layout.canvas) {
      group.current?.setLayout(paneLayout("split", split.current));
      return;
    }
    const percentage = requestedLayout?.agent ?? layout.agent;
    if (percentage > 0 && percentage < 100) {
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
    revealWorkspace();
    if (projectId !== undefined) navigateProjectRoute(projectId, target);
    else navigate(target);
  }

  function openArea(area: CanvasArea) {
    revealWorkspace();
    visit(area);
  }

  const names = useMemo(() => {
    const result = new Map((chat.projects ?? []).map((item) => [item.id, item.name]));
    if (activeProject) result.set(activeProject.id, activeProject.name);
    return result;
  }, [activeProject, chat.projects]);
  const settingsActive = showCanvas && route.page === "settings";
  // 资料页和空项目的入口页都以项目名为标题。
  const describedBy = project && (route.page === "project" || (route.page === "operation" && !route.operationId && !project.route.length))
    ? "project-overview-title" : undefined;

  return (
    <div className="flex h-dvh min-h-0 flex-col overflow-hidden bg-background lg:flex-row">
      <WorkbenchToolbar project={activeProject} projects={chat.projects} revisions={chat.revisions} badge={badge}
        pane={pane} compact={compact} setPane={choosePane} visible={showCanvas ? route : undefined}
        operationId={shown} onRoute={openRoute} onWorkbook={() => openArea("workbook")}
        settingsActive={settingsActive} onSettings={() => settingsActive ? openArea("workbook") : openRoute({ page: "settings" })}
        onOperation={(operationId) => openRoute({ page: "operation", operationId })}
        onRevision={(revision) => openRoute({ page: "review", revision })}
        onSelectProject={(id) => {
          revealWorkspace();
          chat.onSelectProject?.(id, !showCanvas);
        }} onProjectSwitcherMount={chat.onProjectSwitcherMount} onOpenFolder={chat.onOpenFolder} onEditProject={chat.onEditProject} />
      <div className="flex min-h-0 min-w-0 flex-1 flex-col overflow-hidden bg-background">
        <ResizablePanelGroup orientation="horizontal" groupRef={group} defaultLayout={initialLayout.current}
          onLayoutChanged={layoutChanged}>
          <ResizablePanel id="agent" minSize={304} collapsible collapsedSize={0}>
            <div ref={agentPane} tabIndex={-1} className="h-full min-w-0 focus-visible:outline-none" id="agent-pane" hidden={!showAgent}>
              <ChatPanel key={chat.currentProjectId} draftProjectId={chat.currentProjectId} ws={ws} folder={chat.folderStatusUnknown ? undefined : chat.folder} focus={shown ? { kind: "operation", operationId: shown } : undefined}
                currentPage={currentPage} onOpenChangePage={openChangePage}
                settings={settings} projectNames={names} visible={showAgent} settingsActive={settingsActive}
                onOpenProject={(id) => { revealWorkspace(); chat.onOpenProject(id); }} onNavigate={openRoute}
                onNavigateReference={(request, current) => {
                  if (!inCurrentProject(request.projectId)) return;
                  requestReference(request, current);
                  openRoute(request.destination, request.projectId);
                }} />
            </div>
          </ResizablePanel>
          <ResizableHandle disabled={mode !== "split"} aria-label="调整 Agent 和画布宽度" aria-hidden={mode !== "split"}
            className={mode === "split" ? "bg-border transition-colors hover:bg-foreground/30 active:bg-foreground/60" : "hidden"} />
          <ResizablePanel id="canvas" minSize={420} collapsible collapsedSize={0}>
            <section ref={canvas} aria-label="产物画布" className="h-full min-w-0" hidden={!showCanvas}>
              <CanvasFrame route={route} settingsLabel={activeProject ? "项目设置" : "设置"} onView={openArea}
                describedBy={describedBy}
                accessory={!compact && <Tooltip>
                  <TooltipTrigger asChild>
                    <Button type="button" size="icon-sm" variant="ghost" aria-label="收起画布" aria-controls="workbench-canvas"
                      onClick={() => choosePane("agent")}><PanelRightClose /></Button>
                  </TooltipTrigger>
                  <TooltipContent>收起画布</TooltipContent>
                </Tooltip>}
                nav={canvasArea(route) === "settings" && <SettingsNav route={route} project={activeProject} folder={chat.folder}
                  folderStatusUnknown={chat.folderStatusUnknown} revisions={chat.revisions} settings={settings} />}>
                {route.page === "settings" ? <SettingsPage />
                  : route.page === "layout" ? <LayoutPage key={route.draftId} draftId={route.draftId} />
                  : children(route)}
              </CanvasFrame>
            </section>
          </ResizablePanel>
        </ResizablePanelGroup>
      </div>
    </div>
  );
}
