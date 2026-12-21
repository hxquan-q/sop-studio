import { PanelRightClose } from "lucide-react";
import { lazy, Suspense, useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { useGroupRef, type Layout, type LayoutChangedMeta } from "react-resizable-panels";
import { toast } from "sonner";
import { Button } from "@/components/ui/button";
import { Spinner } from "@/components/ui/spinner";
import { Tooltip, TooltipContent, TooltipTrigger } from "@/components/ui/tooltip";
import { ResizableHandle, ResizablePanel, ResizablePanelGroup } from "@/components/ui/resizable";
import { useIsNarrow } from "@/hooks/use-mobile";
import { ChatPanel, type ChatPanelActions } from "../chat/ChatPanel";
import { rememberConversation, selectedConversationId } from "../chat/drafts";
import { ImageCanvas, ProjectFiles, type ImageSelection } from "../chat/StudioFiles";
import type { WorkbookLanding } from "../chat/ArtifactCard";
import type { Workspace } from "../chat/labels";
import type { ChatProgress } from "../chat/Ledger";
import { defaultModel, useChatSettings } from "../chat/useChatSettings";
import { deleteConversation as deleteConversationApi, requestSettingsSection, updateConversation as patchConversation, type ConversationOverview } from "../lib/chat";
import { playChime, sendDesktopNotification, useNotificationPrefs } from "../lib/preferences";
import { isNewProductRoute, navigate, navigateProjectRoute, parseRoute, routeHref, selectedProjectId, type Route } from "../lib/route";
import type { FolderState } from "../model/FolderState";
import type { Project } from "../model/Project";
import type { Revision } from "../model/Revision";
import { shownOperation } from "../pages/operation/OperationPage";

const LayoutPage = lazy(() => import("../pages/layout/LayoutPage").then(({ LayoutPage }) => ({ default: LayoutPage })));
const SettingsPage = lazy(() => import("../pages/settings/SettingsPage").then(({ SettingsPage }) => ({ default: SettingsPage })));

function RouteChunkFallback() {
  return (
    <div className="flex h-full items-center justify-center">
      <Spinner aria-label="读取中" className="size-5 text-muted-foreground" />
    </div>
  );
}
import { CanvasFrame, canvasArea, useCanvasNav, type CanvasArea } from "./CanvasFrame";
import { AgentSidebar, useConversationOverviews } from "./AgentSidebar";
import { SettingsNav } from "./SettingsNav";
import { ShortcutsDialog } from "./ShortcutsDialog";
import { useCanvasReference } from "./useCanvasReference";
import { WorkbenchToolbar, type ProjectSwitcherMounted } from "./WorkbenchToolbar";
import { WorkspacePanel } from "./WorkspacePanel";
import { paneLayout, preferredPane, savedSplit, savePane, saveSplit } from "./workbenchLayout";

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
  onNewProduct?: () => void;
  onOpenProject: (projectId: string, keepChat?: boolean) => void;
};

/** 明确的工作簿、工序和设置深链优先于上次的布局。 */
function initialPanelOpen(): boolean | undefined {
  if (window.location.hash.replace(/^#\/?/, "") !== "") return true;
  const preferred = preferredPane(localStorage);
  return preferred === undefined ? undefined : preferred === "canvas";
}

function initialTab() {
  if (window.location.hash.replace(/^#\/?/, "") !== "") return "canvas";
  return preferredPane(localStorage) === "canvas" ? "canvas" : "files";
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
  const newProduct = !project && !chat.currentProjectId && isNewProductRoute();
  const [requestedOpen, setRequestedOpen] = useState<boolean | undefined>(() => newProduct ? false : initialPanelOpen());
  const [tab, setTab] = useState(() => newProduct ? "files" : initialTab());
  const [sidebarOpen, setSidebarOpen] = useState(() => {
    const saved = localStorage.getItem("sop-studio.sidebar-open");
    if (saved === "1") return true;
    if (saved === "0") return false;
    return window.innerWidth >= 1280;
  });
  const [progress, setProgress] = useState<ChatProgress>();
  const [selection, setSelection] = useState<ImageSelection>();
  const [shortcutsOpen, setShortcutsOpen] = useState(false);
  const [activeCid, setActiveCid] = useState<string | undefined>(() => selectedConversationId());
  const overviews = useConversationOverviews();
  const notificationPrefs = useNotificationPrefs();
  const chatActions = useRef<ChatPanelActions | null>(null);
  const activeProject = project ?? chat.projects?.find(({ id }) => id === chat.currentProjectId);
  const startInChat = activeProject || newProduct || (chat.projects?.length === 0 && !selectedProjectId());
  const configured = settings.status === "ready" && Boolean(defaultModel(settings.settings));
  const agentFirst = startInChat && configured && chat.folder?.import.kind !== "running";
  const panelOpen = requestedOpen ?? (settings.status === "loading" ? false : !agentFirst);
  const mode = compact ? (panelOpen ? "canvas" : "agent") : panelOpen ? "split" : "agent";
  const showChat = !compact || !panelOpen;
  const image = selection?.current.projectId === activeProject?.id ? selection : undefined;
  const showCanvas = panelOpen && tab === "canvas" && !image;
  const group = useGroupRef();
  const split = useRef(savedSplit(localStorage));
  const initialLayout = useRef(paneLayout(mode, split.current));
  const chatOrigin = useRef<HTMLAnchorElement | null>(null);
  const pendingEntry = useRef<string | null>(null);
  const pendingReturn = useRef<HTMLElement | null>(null);
  const agentPane = useRef<HTMLDivElement>(null);
  const panelRegion = useRef<HTMLDivElement>(null);
  const panelToggle = useRef<HTMLButtonElement>(null);
  const ws = chat.workspace;
  // 空地址也会解析成工作簿；只看对话时，未打开的默认工序不应成为消息焦点。
  const shown = ws && route.page === "operation" && (showCanvas || route.operationId)
    ? shownOperation(ws.project, ws.pages, route.operationId)?.id : undefined;
  const currentPage = route.page === "operation" && shown
    ? ws?.pages.find((page) => page.operationId === shown && (!route.pageId || page.id === route.pageId))?.id
    : undefined;
  const { canvas, requestReference, requestWorkbook, returnToReference } = useCanvasReference(route, ws?.projectId, showCanvas);

  const revealWorkspace = useCallback(() => {
    setSelection(undefined);
    setRequestedOpen(true);
    setTab("canvas");
  }, []);

  const openConversation = useCallback((overview: ConversationOverview) => {
    const conversation = overview.conversation;
    const target = conversation.projectId;
    const current = ws?.projectId ?? chat.currentProjectId;
    if (target && target !== current) {
      rememberConversation(conversation.id);
      setActiveCid(conversation.id);
      chat.onOpenProject(target, true);
      return;
    }
    chatActions.current?.openConversation(conversation.id);
  }, [chat.currentProjectId, chat.onOpenProject, ws?.projectId]);

  const newConversation = useCallback((projectId?: string) => {
    const target = projectId ?? activeProject?.id;
    if (target && target !== activeProject?.id) {
      rememberConversation(undefined);
      setActiveCid(undefined);
      chat.onOpenProject(target, true);
      return;
    }
    chatActions.current?.newChat();
  }, [activeProject?.id, chat.onOpenProject]);

  const renameConversation = useCallback(async (id: string, title: string) => {
    if (chatActions.current) return chatActions.current.renameConversation(id, title);
    await patchConversation(id, { title });
  }, []);

  const removeConversation = useCallback(async (id: string) => {
    if (chatActions.current) return chatActions.current.deleteConversation(id);
    await deleteConversationApi(id);
    if (selectedConversationId() === id) rememberConversation(undefined);
  }, []);

  const archiveConversation = useCallback(async (id: string, archived: boolean) => {
    await patchConversation(id, { archived });
  }, []);

  const previousOverviews = useRef<Map<string, { running: boolean; pendingQuestions: number }>>(new Map());
  useEffect(() => {
    const previous = previousOverviews.current;
    const next = new Map<string, { running: boolean; pendingQuestions: number }>();
    for (const item of overviews.list) {
      const id = item.conversation.id;
      next.set(id, { running: item.running, pendingQuestions: item.pendingQuestions });
      const prior = previous.get(id);
      if (!prior) continue;
      if (prior.running && !item.running) {
        const title = item.lastOutcome?.kind === "failed" ? "执行失败" : "对话已完成";
        const elsewhere = document.hidden || id !== activeCid;
        if (notificationPrefs.desktop && elsewhere) {
          sendDesktopNotification(title, item.conversation.title, () => openConversation(item));
          if (!document.hidden && id !== activeCid) {
            toast(title, {
              description: item.conversation.title,
              action: { label: "查看", onClick: () => openConversation(item) },
            });
          }
        }
        if (notificationPrefs.sound) playChime("done");
      }
      if (item.pendingQuestions > prior.pendingQuestions && (document.hidden || id !== activeCid)) {
        if (notificationPrefs.desktop) {
          sendDesktopNotification("待回答提问", item.conversation.title, () => openConversation(item));
        }
        if (notificationPrefs.sound) playChime("attention");
      }
    }
    previousOverviews.current = next;
  }, [overviews.list, activeCid, notificationPrefs, openConversation]);

  const agentRunning = overviews.list.some((item) => item.running || item.runningSubAgents > 0);
  useEffect(() => {
    if (!agentRunning) return;
    const onBeforeUnload = (event: BeforeUnloadEvent) => {
      event.preventDefault();
      event.returnValue = "";
    };
    window.addEventListener("beforeunload", onBeforeUnload);
    return () => window.removeEventListener("beforeunload", onBeforeUnload);
  }, [agentRunning]);

  useEffect(() => {
    localStorage.setItem("sop-studio.sidebar-open", sidebarOpen ? "1" : "0");
  }, [sidebarOpen]);

  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      if (event.defaultPrevented || event.isComposing || event.repeat || event.shiftKey || event.altKey) return;
      if (!(event.ctrlKey || event.metaKey)) return;
      if (event.key.toLowerCase() === "b") {
        event.preventDefault();
        setSidebarOpen((value) => !value);
      } else if (event.key === "\\") {
        event.preventDefault();
        togglePanel();
      } else if (event.key === ",") {
        event.preventDefault();
        if (settingsActive) openArea("workbook");
        else openRoute({ page: "settings" });
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  });

  const reportProgress = useCallback((next: ChatProgress) => {
    setProgress((previous) => previous && previous.cid === next.cid && previous.connected === next.connected
      && previous.tasks === next.tasks && previous.run === next.run ? previous : next);
  }, []);

  const href = routeHref(route);
  const previousHash = useRef(window.location.hash);
  useEffect(() => {
    const hash = window.location.hash;
    if (hash === previousHash.current) return;
    previousHash.current = hash;
    setSelection(undefined);
    if (hash.replace(/^#\/?/, "") === "") {
      setRequestedOpen(false);
      setTab("files");
    } else {
      setRequestedOpen(true);
      setTab("canvas");
    }
  }, [route]);

  useLayoutEffect(() => {
    if (requestedOpen === undefined && settings.status !== "loading" && !agentFirst && tab !== "canvas") setTab("canvas");
  }, [requestedOpen, settings.status, agentFirst, tab]);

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
    if (toAgent) {
      if (panelOpen) setRequestedOpen(false);
      landing.finish();
      return;
    }
    if (!toAgent && !showCanvas) {
      revealWorkspace();
      return;
    }
    const frame = requestAnimationFrame(() => {
      if (document.activeElement === document.body) {
        const target = canvas.current?.querySelector<HTMLElement>("#workbench-canvas");
        target?.focus({ preventScroll: true });
      }
      landing.finish();
    });
    return () => cancelAnimationFrame(frame);
  }, [landing, route.page, showCanvas, revealWorkspace, configured, settings.status, panelOpen]);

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
        (active === document.body || panelRegion.current?.contains(active) || active?.closest?.("[hidden], [inert]"))) {
        trigger.focus({ preventScroll: true });
      }
    }
  }, [href, route.page, showCanvas, currentPage, panelOpen]);

  function openChangePage(anchor: HTMLAnchorElement) {
    chatOrigin.current = anchor;
    pendingEntry.current = anchor.hash;
  }

  function closePanel() {
    landing?.finish();
    if (tab === "canvas") {
      const returned = returnToReference();
      if (!returned && panelRegion.current?.contains(document.activeElement)) pendingReturn.current = panelToggle.current;
    } else if (panelRegion.current?.contains(document.activeElement)) {
      pendingReturn.current = panelToggle.current;
    }
    setRequestedOpen(false);
    savePane(localStorage, "agent");
  }

  function openPanelTab(next: string) {
    landing?.finish();
    setRequestedOpen(true);
    setTab(next);
    savePane(localStorage, "canvas");
  }

  function togglePanel() {
    if (panelOpen) closePanel();
    else openPanelTab(tab);
  }

  function openImage(next: ImageSelection) {
    if (next.current.projectId !== activeProject?.id) return;
    setSelection(next);
    openPanelTab("canvas");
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
  const modelRef = settings.status === "ready" ? defaultModel(settings.settings) : undefined;
  const modelProvider = settings.status === "ready" && modelRef
    ? settings.settings.providers.find((item) => item.id === modelRef.providerId) : undefined;
  const defaultModelLabel = modelRef ? `${modelProvider?.name ?? modelRef.providerId} · ${modelRef.model}` : "未配置模型";
  const settingsActive = showCanvas && route.page === "settings";
  // 资料页和空项目的入口页都以项目名为标题。
  const describedBy = project && (route.page === "project" || (route.page === "operation" && !route.operationId && !project.route.length))
    ? "project-overview-title" : undefined;

  const canvasContent = (
    <section ref={canvas} aria-label="产物画布" className="h-full min-w-0" hidden={!showCanvas}>
      <CanvasFrame route={route} settingsLabel={activeProject ? "项目设置" : "设置"} onView={openArea}
        describedBy={describedBy}
        accessory={!compact && <Tooltip>
          <TooltipTrigger asChild>
            <Button type="button" size="icon-sm" variant="ghost" aria-label="收起画布" aria-controls="workbench-canvas"
              onClick={closePanel}><PanelRightClose /></Button>
          </TooltipTrigger>
          <TooltipContent>收起画布</TooltipContent>
        </Tooltip>}
        nav={canvasArea(route) === "settings"
          ? <SettingsNav route={route} project={activeProject} folder={chat.folder}
            folderStatusUnknown={chat.folderStatusUnknown} revisions={chat.revisions} settings={settings} />
          : undefined}>
        {route.page === "settings" ? <Suspense fallback={<RouteChunkFallback />}><SettingsPage /></Suspense>
          : route.page === "layout" ? <Suspense fallback={<RouteChunkFallback />}><LayoutPage key={route.draftId} draftId={route.draftId} /></Suspense>
          : children(route)}
      </CanvasFrame>
    </section>
  );

  return (
    <div className="flex h-dvh min-h-0 flex-col overflow-hidden bg-background">
      <WorkbenchToolbar project={activeProject} projects={chat.projects} revisions={chat.revisions} badge={badge}
        panelOpen={panelOpen} onTogglePanel={togglePanel} toggleRef={panelToggle}
        progress={progress} progressVisible={panelOpen && tab === "progress"} onOpenProgress={() => openPanelTab("progress")}
        settingsActive={settingsActive} onSettings={() => settingsActive ? openArea("workbook") : openRoute({ page: "settings" })}
        onOperation={(operationId) => openRoute({ page: "operation", operationId })}
        onRevision={(revision) => openRoute({ page: "review", revision })}
        onSelectProject={(id) => {
          revealWorkspace();
          chat.onSelectProject?.(id, !showCanvas);
        }} onProjectSwitcherMount={chat.onProjectSwitcherMount} onOpenFolder={chat.onOpenFolder} onEditProject={chat.onEditProject} onNewProduct={chat.onNewProduct}
        sidebarOpen={sidebarOpen && !compact} onToggleSidebar={compact ? undefined : () => setSidebarOpen((value) => !value)}
        overviews={overviews.list} currentConversationId={activeCid}
        onOpenConversation={openConversation} onNewConversation={() => newConversation()}
        onOpenSettingsSection={(sectionId) => {
          openRoute({ page: "settings" });
          requestSettingsSection(sectionId);
        }}
        onOpenShortcuts={() => setShortcutsOpen(true)} />
      <div className="flex min-h-0 min-w-0 flex-1 overflow-hidden bg-background">
        {sidebarOpen && !compact && (
          <AgentSidebar projects={chat.projects ?? []} activeProjectId={activeProject?.id}
            activeConversationId={activeCid} overviews={overviews.list} error={overviews.error}
            defaultModelLabel={defaultModelLabel}
            onOpenConversation={openConversation} onNewConversation={newConversation}
            onRenameConversation={renameConversation} onDeleteConversation={removeConversation}
            onArchiveConversation={archiveConversation} />
        )}
        <ResizablePanelGroup orientation="horizontal" groupRef={group} defaultLayout={initialLayout.current}
          className="min-w-0 flex-1" onLayoutChanged={layoutChanged}>
          <ResizablePanel id="agent" minSize={304} collapsible collapsedSize={0}>
            <div ref={agentPane} tabIndex={-1} className="h-full min-w-0 focus-visible:outline-none" id="agent-pane" hidden={!showChat}>
              <ChatPanel key={chat.currentProjectId} draftProjectId={chat.currentProjectId} ws={ws} folder={chat.folderStatusUnknown ? undefined : chat.folder} focus={shown ? { kind: "operation", operationId: shown } : undefined}
                currentPage={currentPage} onOpenChangePage={openChangePage}
                settings={settings} projectNames={names} visible={showChat} settingsActive={settingsActive}
                sidebarOpen={sidebarOpen && !compact} actionsRef={chatActions} onConversationChange={setActiveCid}
                onProgress={reportProgress} onOpenImage={openImage}
                onOpenProject={(id, keepChat) => {
                  if (!keepChat) revealWorkspace();
                  chat.onOpenProject(id, keepChat);
                }} onNavigate={openRoute}
                onNavigateReference={(request, current) => {
                  if (!inCurrentProject(request.projectId)) return;
                  requestReference(request, current);
                  openRoute(request.destination, request.projectId);
                }} />
            </div>
          </ResizablePanel>
          <ResizableHandle disabled={mode !== "split"} aria-label="调整对话和右侧面板宽度" aria-hidden={mode !== "split"}
            className={mode === "split" ? "bg-border transition-colors hover:bg-foreground/30 active:bg-foreground/60" : "hidden"} />
          <ResizablePanel id="canvas" minSize={320} collapsible collapsedSize={0}>
            <div ref={panelRegion} className="h-full min-w-0" hidden={!panelOpen}>
              <WorkspacePanel tab={tab} onTabChange={setTab} project={activeProject} folder={chat.folder}
                folderStatusUnknown={chat.folderStatusUnknown} revisions={chat.revisions} progress={progress}
                overviews={overviews.list} currentConversationId={activeCid} onOpenConversation={openConversation}
                onNavigate={openRoute} files={panelOpen && tab === "files" && activeProject &&
                  <ProjectFiles key={activeProject.id} projectId={activeProject.id} onOpen={openImage} />}
                canvas={<>{canvasContent}{image && <ImageCanvas selection={image} onOpen={openImage} onClose={revealWorkspace} />}</>} />
            </div>
          </ResizablePanel>
        </ResizablePanelGroup>
      </div>
      <ShortcutsDialog open={shortcutsOpen} onOpenChange={setShortcutsOpen} />
    </div>
  );
}
