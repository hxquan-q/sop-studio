import { Badge, Button, EmptyState, IconButton, Spinner, Tabs, Theme } from "@raystack/apsara";
import { FileSearch, Plus, Upload, X } from "lucide-react";
import { useCallback, useEffect, useRef, useState, type ReactNode } from "react";
import { ChatPanel } from "./chat/ChatPanel";
import type { Workspace } from "./chat/labels";
import { fixtureUrl, useFixtures } from "./data/fixtures";
import { errorText, generate, getLibrary, listProjects, loadProject, projectFileUrl, revisionUrl, saveRecipe, uploadRevision } from "./lib/api";
import { onWrites } from "./lib/chat";
import { navigate, useRoute, type Route } from "./lib/route";
import type { CompanyLibrary } from "./model/CompanyLibrary";
import type { Project } from "./model/Project";
import type { RecipeUpdate } from "./model/RecipeUpdate";
import { LibraryImport } from "./pages/LibraryImport";
import { LayoutPage } from "./pages/layout/LayoutPage";
import { NewProjectForm } from "./pages/NewProjectForm";
import { ProjectPage } from "./pages/ProjectPage";
import { OperationPage, shownOperation } from "./pages/operation/OperationPage";
import { BatchConfirmDrafts } from "./pages/operation/DraftActions";
import { isDraftFinding } from "./pages/operation/drafts";
import { ReviewPage } from "./pages/ReviewPage";
import { RevisionDecision, type RevisionAction } from "./pages/RevisionDecision";
import { SettingsPage } from "./pages/settings/SettingsPage";
import { useRenderJob } from "./lib/useRenderJob";
import { useResource } from "./lib/useResource";

const CANVAS_OPEN_KEY = "sop-studio.canvas-open";

/** 在线模式才有 Agent 主工作台和设置页；Demo 不传。 */
type ChatSlot = {
  workspace?: Workspace;
  projects?: readonly Project[];
  currentProjectId?: string;
  onSelectProject?: (projectId: string) => void;
  onNewProject?: () => void;
  onOpenProject: (projectId: string) => void;
  forceCanvas?: boolean;
};

function Shell({ project, actions, chat, children }: {
  project?: Project;
  actions?: ReactNode;
  chat?: ChatSlot;
  children: (route: Route) => ReactNode;
}) {
  const route = useRoute();
  const [canvasOpen, setCanvasOpen] = useState(() =>
    (route.page === "operation" && Boolean(route.pageId)) || localStorage.getItem(CANVAS_OPEN_KEY) === "1");
  const hasChat = Boolean(chat);
  const onSettings = hasChat && route.page === "settings";
  const layoutDraft = hasChat && route.page === "layout" ? route.draftId : undefined;
  const pinned = onSettings || layoutDraft !== undefined;
  // 编审页正开着的工序，作为发消息时 Agent 的焦点。
  const ws = chat?.workspace;
  const shown = ws && route.page === "operation" ? shownOperation(ws.project, ws.pages, route.operationId)?.id : undefined;

  useEffect(() => {
    localStorage.setItem(CANVAS_OPEN_KEY, canvasOpen ? "1" : "0");
  }, [canvasOpen]);

  // 点击对话里的改稿卡片或外链跳到具体工序/签审/设置/版式时，自动展开右侧画布。
  const prevRoute = useRef(route);
  useEffect(() => {
    const prev = prevRoute.current;
    prevRoute.current = route;
    if (!hasChat) return;
    const changed = prev.page !== route.page
      || (route.page === "operation" && prev.page === "operation"
        && (prev.operationId !== route.operationId || prev.pageId !== route.pageId))
      || (route.page === "review" && prev.page === "review" && prev.revision !== route.revision)
      || (route.page === "layout" && prev.page === "layout" && prev.draftId !== route.draftId);
    if (changed && (route.page === "operation" || route.page === "review" || route.page === "settings" || route.page === "layout")) {
      setCanvasOpen(true);
    }
  }, [hasChat, route]);

  useEffect(() => {
    if (!hasChat) return;
    const onKey = (e: KeyboardEvent) => {
      if ((e.ctrlKey || e.metaKey) && !e.shiftKey && !e.altKey && e.key.toLowerCase() === "l") {
        e.preventDefault();
        setCanvasOpen((open) => !open);
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [hasChat]);

  const lastOperation = useRef<Extract<Route, { page: "operation" }>>({ page: "operation" });
  const lastRevision = useRef<number | undefined>(undefined);
  useEffect(() => {
    if (route.page === "operation" && route.operationId) lastOperation.current = route;
    if (route.page === "review" && route.revision !== undefined) lastRevision.current = route.revision;
  }, [route]);

  const go = (page: string) => {
    const next: Route = page === "operation"
      ? lastOperation.current
      : page === "review"
        ? { page, revision: lastRevision.current }
        : { page: "project" };
    navigate(next);
    setCanvasOpen(true);
  };

  if (chat) {
    const showCanvas = canvasOpen || pinned || Boolean(chat.forceCanvas);
    return (
      <Theme value={{ appearance: "light" }} className="sop-app sop-harness">
        <div className={showCanvas ? "harness-shell is-split" : "harness-shell"}>
          <ChatPanel
            ws={chat.workspace}
            projects={chat.projects}
            currentProjectId={chat.currentProjectId}
            onSelectProject={chat.onSelectProject}
            onNewProject={chat.onNewProject ? () => {
              chat.onNewProject?.();
              setCanvasOpen(true);
            } : undefined}
            onOpenProject={(id) => {
              chat.onOpenProject(id);
              setCanvasOpen(true);
            }}
            onOpenCanvasView={(view) => {
              go(view);
            }}
            onSelectOperation={(operationId) => {
              navigate({ page: "operation", operationId });
              setCanvasOpen(true);
            }}
            focus={shown ? { kind: "operation", operationId: shown } : undefined}
            currentOperation={shown}
            canvasOpen={showCanvas}
            onToggleCanvas={() => {
              if (pinned) navigate({ page: "project" });
              setCanvasOpen((open) => !open);
            }}
            onSettings={() => {
              if (onSettings) {
                navigate({ page: "project" });
              } else {
                navigate({ page: "settings" });
                setCanvasOpen(true);
              }
            }}
            settingsActive={onSettings}
          />
          {showCanvas && (
            <section className="harness-canvas" aria-label="产物画布">
              <header className="canvas-header">
                <div className="canvas-header-left">
                  {onSettings ? (
                    <span className="canvas-title">模型与设置</span>
                  ) : layoutDraft !== undefined ? (
                    <span className="canvas-title">版式</span>
                  ) : project ? (
                    <>
                      <Tabs value={route.page} onValueChange={(value) => go(String(value))} variant="segmented" className="canvas-nav">
                        <Tabs.List>
                          <Tabs.Tab value="operation">工序页</Tabs.Tab>
                          <Tabs.Tab value="project">项目</Tabs.Tab>
                          <Tabs.Tab value="review">签审</Tabs.Tab>
                        </Tabs.List>
                      </Tabs>
                      <span className="canvas-meta"><code>{project.model}</code>{project.revision}</span>
                    </>
                  ) : (
                    <span className="canvas-title">工作区</span>
                  )}
                </div>
                <div className="canvas-header-right">
                  {!pinned && actions}
                  <IconButton size={2} aria-label="收起画布" onClick={() => {
                    if (pinned) navigate({ page: "project" });
                    setCanvasOpen(false);
                  }}>
                    <X size={15} strokeWidth={2} />
                  </IconButton>
                </div>
              </header>
              <main className="canvas-body">
                {onSettings ? <SettingsPage />
                  : layoutDraft !== undefined ? <LayoutPage key={layoutDraft} draftId={layoutDraft} />
                  : children(route)}
              </main>
            </section>
          )}
        </div>
      </Theme>
    );
  }

  return (
    <Theme value={{ appearance: "light" }} className="sop-app">
      <header className="sop-topbar">
        <div className="sop-brand">
          <span className="sop-brand-name">{project?.name ?? "SOP Studio"}</span>
          {project && (
            <span className="sop-brand-meta"><code>{project.model}</code>{project.revision}</span>
          )}
        </div>
        {project && (
          <Tabs value={route.page} onValueChange={(value) => go(String(value))} variant="segmented" className="sop-nav">
            <Tabs.List>
              <Tabs.Tab value="project">项目</Tabs.Tab>
              <Tabs.Tab value="operation">工序编审</Tabs.Tab>
              <Tabs.Tab value="review">签审</Tabs.Tab>
            </Tabs.List>
          </Tabs>
        )}
        <div className="sop-actions">{actions}</div>
      </header>
      <div className="sop-body">
        <main className="sop-main">{children(route)}</main>
      </div>
    </Theme>
  );
}

function Loading() {
  return <div className="sop-loading"><Spinner size={3} aria-label="读取中" /></div>;
}

function LoadError({ error, retry }: { error: string; retry: () => void }) {
  return <div className="flow-empty">
    <p className="flow-error" role="alert">{error}</p>
    <Button type="button" variant="outline" onClick={retry}>重试</Button>
  </div>;
}

function Demo() {
  const fixtures = useFixtures();
  const project = fixtures?.project ?? undefined;
  return (
    <Shell project={project} actions={<Badge variant="neutral">演示</Badge>}>
      {(route) => {
        if (!fixtures) return <Loading />;
        if (!project) return <EmptyState className="sop-empty" icon={<FileSearch size={28} />} heading="未读取到项目数据" />;
        if (route.page === "operation") return <OperationPage
          project={project} library={fixtures.library} review={fixtures.review?.history ?? null} pages={fixtures.pages}
          operationId={route.operationId} pageId={route.pageId} assetUrl={fixtureUrl}
        />;
        if (route.page === "review") {
          return fixtures.review
            ? <ReviewPage review={fixtures.review} pages={fixtures.pages} revision={route.revision} />
            : <EmptyState className="sop-empty" icon={<FileSearch size={28} />} heading="未读取到签审数据" />;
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

function LiveProject({ projectId, library, onNew, projects, selectProject, openProject }: ProjectSelector & {
  projectId: string;
  library: CompanyLibrary | null;
  onNew: () => void;
  openProject: (id: string) => void;
}) {
  const loader = useCallback((signal: AbortSignal) => loadProject(projectId, signal), [projectId]);
  const { result, retry, refresh } = useResource(loader);
  useEffect(() => onWrites(() => refresh()), [refresh]);
  const [mutation, setMutation] = useState<"generate" | "recipe" | "return">();
  const [decision, setDecision] = useState<RevisionAction>();
  const [generateError, setGenerateError] = useState("");
  const revisionInput = useRef<HTMLInputElement>(null);
  const data = result.status === "ready" ? result.data : undefined;
  const render = useRenderJob(projectId, data?.canRender ?? false, retry);
  const assetUrl = (path: string) => projectFileUrl(projectId, path);

  async function generateDraft() {
    setMutation("generate");
    setGenerateError("");
    try {
      const revision = await generate(projectId);
      navigate({ page: "review", revision: revision.number });
      retry();
    } catch (error) {
      setGenerateError(errorText(error));
    } finally {
      setMutation(undefined);
    }
  }

  async function updateRecipe(pageId: string, recipe: RecipeUpdate) {
    setMutation("recipe");
    setGenerateError("");
    try {
      await saveRecipe(projectId, pageId, recipe);
      retry();
    } finally {
      setMutation(undefined);
    }
  }

  async function returnWorkbook(file: File) {
    setMutation("return");
    setGenerateError("");
    try {
      const revision = await uploadRevision(projectId, file);
      navigate({ page: "review", revision: revision.number });
      retry();
    } catch (error) {
      setGenerateError(errorText(error));
    } finally {
      setMutation(undefined);
    }
  }

  return (
    <Shell
      project={data?.project}
      chat={{
        workspace: data && { projectId, project: data.project, pages: data.pages },
        projects,
        currentProjectId: projectId,
        onSelectProject: selectProject,
        onNewProject: onNew,
        onOpenProject: openProject,
      }}
      actions={
        <Button type="button" size="small" onClick={generateDraft} disabled={Boolean(mutation) || render.busy || !data?.pages.length}>
          {mutation === "generate" ? "正在生成…" : "生成 SOP"}
        </Button>
      }
    >
      {(route) => {
        if (result.status === "loading") return <Loading />;
        if (result.status === "error") return <LoadError error={result.error} retry={retry} />;
        const { project, pages, review, ingest, canRender, comments } = result.data;
        return (
          <div className="live-body">
            {generateError && <p className="flow-error live-error" role="alert">{generateError}</p>}
            <div className="live-page">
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
                  actions={review.history.revisions.length > 0 && <div className="return-action">
                    {review.history.audits.some((a) => a.revision === review.history.revisions[review.history.revisions.length - 1]?.number && a.findings.some(isDraftFinding)) && (
                      <BatchConfirmDrafts projectId={projectId} disabled={Boolean(mutation)} done={retry} />
                    )}
                    <input ref={revisionInput} type="file" accept=".xlsx" aria-label="回传工作簿" hidden
                      onChange={(event) => {
                        const file = event.currentTarget.files?.[0];
                        event.currentTarget.value = "";
                        if (file) void returnWorkbook(file);
                      }} />
                    <Button type="button" variant="outline" disabled={Boolean(mutation)} onClick={() => revisionInput.current?.click()}>
                      <Upload size={15} />{mutation === "return" ? "正在复审…" : "回传 XLSX"}
                    </Button>
                  </div>} />
              ) : (
                <ProjectPage project={project} pages={pages} assetUrl={assetUrl} comments={comments} />
              )}
            </div>
            {decision && <RevisionDecision projectId={projectId} action={decision}
              close={() => setDecision(undefined)} onSaved={() => { setDecision(undefined); retry(); }} />}
          </div>
        );
      }}
    </Shell>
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
  const [creating, setCreating] = useState(false);

  const selectProject = useCallback((id: string) => {
    const url = new URL(window.location.href);
    url.searchParams.set("project", id);
    window.history.replaceState(null, "", url);
    setSelected(id);
    navigate({ page: "project" });
  }, []);

  const created = useCallback((id: string) => {
    selectProject(id);
    setCreating(false);
    retry();
  }, [selectProject, retry]);

  // 对话里建好项目后从面板打开它，和表单新建走同一条路。
  const chat = { projects: result.status === "ready" ? result.data.projects : undefined, onOpenProject: created };
  if (result.status === "loading") return <Shell chat={chat}>{() => <Loading />}</Shell>;
  if (result.status === "error") return <Shell chat={chat}>{() => <LoadError error={result.error} retry={retry} />}</Shell>;
  const { projects, library } = result.data;

  if (!library?.layouts.length) return <Shell chat={{ ...chat, forceCanvas: true }}>{() => <LibraryImport onImported={retry} />}</Shell>;

  if (creating) return (
    <Shell chat={{ ...chat, forceCanvas: true }}>
      {() => <NewProjectForm layouts={library.layouts} onCancel={() => setCreating(false)} onCreated={created} />}
    </Shell>
  );

  const projectId = projects.find((project) => project.id === selected)?.id ?? projects[0]?.id;
  return projectId ? (
    <LiveProject key={projectId} projectId={projectId} projects={projects} library={library}
      selectProject={selectProject} onNew={() => setCreating(true)} openProject={created} />
  ) : (
    <Shell chat={chat}>
      {() => <div className="flow-empty">
        <EmptyState icon={<FileSearch size={28} />} heading="还没有项目" />
        <Button type="button" onClick={() => setCreating(true)}><Plus size={15} />新建项目</Button>
      </div>}
    </Shell>
  );
}

export function App() {
  return new URLSearchParams(window.location.search).get("demo") === "1" ? <Demo /> : <Live />;
}
