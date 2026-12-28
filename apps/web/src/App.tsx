import { FileSearch, FileSpreadsheet, FolderOpen, Upload } from "lucide-react";
import { useCallback, useEffect, useLayoutEffect, useRef, useState, type ReactNode } from "react";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Empty, EmptyContent, EmptyDescription, EmptyHeader, EmptyMedia, EmptyTitle } from "@/components/ui/empty";
import { Spinner } from "@/components/ui/spinner";
import { Toaster } from "@/components/ui/sonner";
import { TooltipProvider } from "@/components/ui/tooltip";
import { fixtureUrl, useFixtures } from "./data/fixtures";
import { errorText, generate, getLibrary, listProjects, loadProject, openFolder, projectFileUrl, revisionUrl, saveRecipe, updateProject, uploadRevision } from "./lib/api";
import { rememberConversation } from "./chat/drafts";
import { confirmRevisionDrafts, onWrites } from "./lib/chat";
import { useThemePreference } from "./lib/preferences";
import { isNewProductRoute, navigate, parseRoute, routeHref, selectedProjectId } from "./lib/route";
import type { CompanyLibrary } from "./model/CompanyLibrary";
import type { Project } from "./model/Project";
import type { RecipeUpdate } from "./model/RecipeUpdate";
import type { Revision } from "./model/Revision";
import { ProjectPage } from "./pages/ProjectPage";
import { OperationPage } from "./pages/operation/OperationPage";
import { BatchConfirmDrafts } from "./pages/operation/DraftActions";
import { isDraftFinding } from "./pages/operation/drafts";
import { ReviewPage } from "./pages/ReviewPage";
import { ReviewReadFailure } from "./pages/review/ReviewReadFailure";
import { RevisionDecision, type RevisionAction } from "./pages/RevisionDecision";
import { WorkbookReturnFeedback, returnFailure, type WorkbookReturnState } from "./pages/review/WorkbookReturnFeedback";
import { FolderDialog } from "./shell/FolderDialog";
import { ProjectInfoDialog } from "./shell/ProjectInfoDialog";
import { WorkbenchShell, type WorkbenchProject } from "./shell/WorkbenchShell";
import { prepareProjectWorkspace } from "./shell/workbenchLayout";
import { useFolder } from "./shell/useFolder";
import { useRenderJob } from "./lib/useRenderJob";
import { useResource } from "./lib/useResource";

type ProjectEntry = { id: string; waitForDialog: boolean; freshFolder?: boolean };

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

/** 空文件夹或尚未导入的项目：工作簿还没有工序，入口指向资料。 */
function ProjectEntryCanvas({ project, importStage }: { project: Project; importStage?: string }) {
  return (
    <div className="flex h-full items-center justify-center p-6">
      <Empty>
        <EmptyHeader>
          <EmptyMedia variant="icon"><FolderOpen /></EmptyMedia>
          <h1 id="project-overview-title" className="text-lg font-semibold wrap-anywhere">{project.name}</h1>
          {importStage
            ? <p role="status" className="flex items-center gap-2 text-sm text-primary"><Spinner aria-hidden="true" />{importStage}</p>
            : <EmptyDescription>还没有工序</EmptyDescription>}
        </EmptyHeader>
        <EmptyContent>
          <Button asChild><a href={routeHref({ page: "project" })}><Upload data-icon="inline-start" />导入资料</a></Button>
        </EmptyContent>
      </Empty>
    </div>
  );
}

const noop = () => {};

function Demo() {
  const fixtures = useFixtures();
  const project = fixtures?.project ?? undefined;
  const revisions = fixtures?.review?.history.revisions;
  return (
    <WorkbenchShell project={project} badge={<Badge variant="secondary">演示</Badge>} chat={{
      workspace: fixtures && project ? { projectId: project.id, project, pages: fixtures.pages, revisions, layouts: fixtures.library?.layouts } : undefined,
      projects: project && [project],
      revisions,
      currentProjectId: project?.id,
      onOpenProject: noop,
    }}>
      {(route) => {
        if (!fixtures) return <Loading />;
        if (!project) return <EmptyCanvas title="未读取到项目数据" />;
        if (route.page === "operation") return !route.operationId && !project.route.length ? <ProjectEntryCanvas project={project} /> : <OperationPage
          project={project} library={fixtures.library} review={fixtures.review?.history ?? null} pages={fixtures.pages}
          operationId={route.operationId} pageId={route.pageId} panelFocus={route.panelFocus} cell={route.cell} assetUrl={fixtureUrl} hideList
        />;
        if (route.page === "review") {
          return fixtures.review
            ? <ReviewPage review={fixtures.review} pages={fixtures.pages} revision={route.revision} />
            : <EmptyCanvas title="未读取到签审数据" />;
        }
        return <ProjectPage project={project} pages={fixtures.pages} assetUrl={fixtureUrl} />;
      }}
    </WorkbenchShell>
  );
}

type ProjectSelector = {
  projects: Project[];
  selectProject: (id: string, enterCanvas: boolean) => void;
};

type WorkbookOrigin = { projectId: string; revision?: number };

function matchesWorkbookOrigin(scope: WorkbookOrigin | undefined, projectId: string, revision: number | undefined) {
  return scope?.projectId === projectId && scope.revision === revision;
}

function LiveProject({
  projectId, library, onOpenFolder, projects, selectProject, onNewProduct, onProjectSwitcherMount, openProject, refreshCatalog, entry, finishEntry,
}: ProjectSelector & {
  onNewProduct: () => void;
  projectId: string;
  library: CompanyLibrary | null;
  onOpenFolder: () => void;
  openProject: (id: string) => void;
  onProjectSwitcherMount: WorkbenchProject["onProjectSwitcherMount"];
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
  const folder = useFolder(projectId, loaded?.folder, onImported);
  const [dialog, setDialog] = useState<"relocate" | "info">();
  const infoInvoker = useRef<HTMLButtonElement | null>(null);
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
  const [workbookError, setWorkbookError] = useState<{ scope: WorkbookOrigin; message: string }>();
  const [returnFeedback, setReturnFeedback] = useState<{ scope: WorkbookOrigin; state: WorkbookReturnState }>();
  const [outputWarning, setOutputWarning] = useState<{ revision: number; reason: string }>();
  const revisionInput = useRef<HTMLInputElement>(null);
  const [reviewReading, setReviewReading] = useState(false);
  const reviewReadPending = useRef(false);
  const reviewReadFocus = useRef<{ revision?: number } | undefined>(undefined);
  useLayoutEffect(() => {
    reviewReadPending.current = false;
    setReviewReading(false);
  }, [result]);

  function retryReview(revision: number | undefined, focused: boolean) {
    if (reviewReadPending.current) return;
    reviewReadPending.current = true;
    reviewReadFocus.current = focused ? { revision } : undefined;
    setReviewReading(true);
    refresh();
  }

  function restoreReviewFocus(revision?: number) {
    const request = reviewReadFocus.current;
    reviewReadFocus.current = undefined;
    return Boolean(request && request.revision === revision);
  }
  const active = useRef(false);
  useLayoutEffect(() => {
    active.current = true;
    return () => { active.current = false; };
  }, []);
  const ownsWorkspace = () => active.current && (selectedProjectId() ?? projectId) === projectId;
  const data = result.status === "ready" ? result.data : undefined;
  const latest = data?.review.history.revisions.reduce<number | undefined>((max, item) => Math.max(max ?? 0, item.number), undefined);
  const render = useRenderJob(projectId, data?.canRender ?? false, refresh);
  const assetUrl = (path: string) => projectFileUrl(projectId, path);
  const authoringLocked = Boolean(mutation) || Boolean(decision) || folder.busy || folder.state?.import.kind === "running";
  const workLocked = authoringLocked || render.busy;

  function workbookOrigin(): WorkbookOrigin | undefined {
    const route = parseRoute(window.location.hash);
    if (route.page !== "review" || (route.revision ?? latest) !== latest || !ownsWorkspace()) return;
    return { projectId, revision: latest };
  }

  async function generateDraft(approval?: { revision: Revision; by: string }) {
    const scope = workbookOrigin();
    if (approval && scope?.revision !== approval.revision.number) throw new Error("当前修订已变化，请重新核对");
    if (!scope) return;
    const startedAt = window.location.href;
    const startedVersion = navigationVersion.current;
    setMutation("generate");
    setWorkbookError(undefined);
    setReturnFeedback(undefined);
    try {
      const revision = approval
        ? await confirmRevisionDrafts(projectId, approval.revision, approval.by)
        : await generate(projectId);
      if (!ownsWorkspace()) return;
      setOutputWarning(revision.outputSkipped ? { revision: revision.number, reason: revision.outputSkipped } : undefined);
      // 回执会更新修订清单，但用户离开后不能替他再选页；走开再返回也算离开。
      if (window.location.href === startedAt && navigationVersion.current === startedVersion) {
        navigate({ page: "review", revision: revision.number });
      }
      refresh();
      if (loaded?.folder) folder.reload();
    } catch (error) {
      if (approval) throw error;
      if (ownsWorkspace()) setWorkbookError({ scope, message: `生成 SOP 失败：${errorText(error)}` });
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
    const scope = workbookOrigin();
    if (!scope) return;
    const startedAt = window.location.href;
    const startedVersion = navigationVersion.current;
    setMutation("return");
    setWorkbookError(undefined);
    setReturnFeedback({ scope, state: { kind: "reading", fileName: file.name } });
    try {
      const revision = await uploadRevision(projectId, file);
      if (!ownsWorkspace()) return;
      setReturnFeedback(undefined);
      if (window.location.href === startedAt && navigationVersion.current === startedVersion) {
        navigate({ page: "review", revision: revision.number });
      }
      refresh();
    } catch (error) {
      if (ownsWorkspace()) setReturnFeedback({ scope, state: returnFailure(file.name, error) });
    } finally {
      setMutation(undefined);
    }
  }

  return (
    <>
      <WorkbenchShell
        project={data?.project}
        chat={{
          workspace: data && { projectId, project: data.project, pages: data.pages, revisions: data.review.history.revisions, layouts: library?.layouts },
          projectLanding: entry && {
            focusReady: result.status !== "loading" && !entry.waitForDialog,
            preferAgent: entry.freshFolder && Boolean(data?.project.folder),
            finish: finishEntry,
          },
          projects,
          revisions: data?.review.history.revisions,
          currentProjectId: projectId,
          folder: loaded?.folder ? folder.state : undefined,
          folderStatusUnknown: Boolean(loaded?.folder && folder.error),
          onSelectProject: selectProject,
          onProjectSwitcherMount,
          onOpenFolder,
          onEditProject: loaded && ((invoker) => {
            infoInvoker.current = invoker;
            setDialog("info");
          }),
          onOpenProject: openProject,
          onNewProduct,
        }}
      >
        {(route) => {
          if (result.status === "loading") return <Loading />;
          if (result.status === "error") return route.page === "review"
            ? <ReviewReadFailure projectName={projects.find((item) => item.id === projectId)?.name} revision={route.revision}
                error={result.error} cause={result.cause} reading={reviewReading} onRetry={(focused) => retryReview(route.revision, focused)} />
            : <LoadError error={result.error} retry={retry} />;
          const { project, pages, review, ingest, canRender, comments } = result.data;
          const viewedRevision = route.page === "review" ? route.revision ?? latest : undefined;
          const errorHere = matchesWorkbookOrigin(workbookError?.scope, projectId, viewedRevision) ? workbookError?.message : undefined;
          const returnHere = matchesWorkbookOrigin(returnFeedback?.scope, projectId, viewedRevision) ? returnFeedback?.state : undefined;
          const candidate = route.page === "review" && viewedRevision === latest
            ? review.history.revisions.find((item) => item.number === latest) : undefined;
          const audit = candidate && review.history.audits.find((item) => item.revision === candidate.number);
          const draftIds = new Set(audit?.findings.filter(isDraftFinding).map((item) => item.pageId));
          const draftPages = pages.filter((page) => draftIds.has(page.id));
          const canReviewDrafts = candidate && candidate.origin.kind !== "excelReturn" && /^[a-f0-9]{64}$/i.test(candidate.file.sha256)
            && review.workbookFreshness?.some((item) => item.revision === latest && item.state === "current")
            && review.gates.some((item) => item.revision === latest && item.gate === "draft")
            && audit?.verdict === "draft" && draftIds.size > 0 && draftPages.length === draftIds.size
            && !audit.findings.some((item) => item.severity === "blocking" && !isDraftFinding(item))
            && !comments.some((comment) => comment.state === "open");
          const regeneratePrimary = latest === undefined ||
            review.workbookFreshness?.some((item) => item.revision === latest && item.state === "stale");
          const activeDecision = decision && decision.revision.number === latest && decision.revision.number === viewedRevision
            ? decision : undefined;
          return (
            <>
              {route.page === "operation" && !route.operationId && !project.route.length ? (
                <ProjectEntryCanvas project={project}
                  importStage={folder.state?.import.kind === "running" ? folder.state.import.stage : undefined} />
              ) : route.page === "operation" ? (
                <OperationPage project={project} library={library} review={review.history} pages={pages}
                  operationId={route.operationId} pageId={route.pageId} panelFocus={route.panelFocus} liveWorksheet cell={route.cell} assetUrl={assetUrl} render={canRender ? render : undefined}
                  authoring={ingest ? { ingest, save: updateRecipe, locked: authoringLocked } : undefined}
                  drafts={{ projectId, refresh }} comments={comments} hideList
                />
              ) : route.page === "review" ? (
                <ReviewPage review={review} pages={pages} revision={route.revision} projectId={projectId} projectName={project.name} comments={comments}
                  restoreFocus={() => restoreReviewFocus(route.revision)}
                  onSign={workLocked ? undefined : (number, role, invoker) => {
                    const revision = review.history.revisions.find((item) => item.number === number);
                    if (revision) setDecision({ kind: "sign", revision, role, invoker });
                  }}
                  onConfirm={workLocked ? undefined : (revision, invoker) => setDecision({ kind: "confirm", revision, invoker })}
                  fileUrl={(item) => revisionUrl(projectId, item.number)}
                  updateActions={canReviewDrafts && (
                    <BatchConfirmDrafts key={JSON.stringify([projectId, candidate.number, candidate.file.sha256, ...draftIds])}
                      projectId={projectId} projectName={project.name} revision={candidate} pages={draftPages} disabled={workLocked}
                      onConfirm={(by) => generateDraft({ revision: candidate, by })} />
                  )}
                  notice={<>
                    {render.pollError ? <div className="flex flex-wrap items-center justify-between gap-2 rounded-md bg-destructive-soft px-3 py-2">
                      <p role="alert" className="min-w-0 text-sm wrap-anywhere text-destructive">读不到出图进度：{render.pollError}</p>
                      <Button type="button" size="sm" variant="outline" onClick={render.resume}>继续查询</Button>
                    </div> : render.busy && <p role="status" className="flex items-center gap-2 rounded-md bg-primary-soft px-3 py-2 text-sm text-primary">
                      <Spinner aria-hidden="true" />
                      {render.job?.state.kind === "running" ? render.job.state.stage : "正在生成工序图…"}
                    </p>}
                    {errorHere && <p role="alert" className="rounded-md bg-destructive-soft px-3 py-2 text-sm wrap-anywhere text-destructive">{errorHere}</p>}
                    {returnHere && <WorkbookReturnFeedback state={returnHere} source={latest === undefined ? undefined : {
                      number: latest, href: revisionUrl(projectId, latest),
                      stale: review.workbookFreshness?.some((item) => item.revision === latest && item.state === "stale") ?? false,
                    }} />}
                    {outputWarning && outputWarning.revision === viewedRevision && (
                      <p role="status" className="rounded-md bg-warning-soft px-3 py-2 text-sm wrap-anywhere text-warning">
                        修订已生成，未另存至项目文件夹：{outputWarning.reason}
                      </p>
                    )}
                  </>}
                  emptyAction={pages.length === 0 && <Button asChild size="sm" variant="outline"><a href={routeHref({ page: "project" })}>查看资料</a></Button>}
                  actions={<>
                    <Button size="sm" variant={regeneratePrimary ? "default" : "outline"}
                      onClick={() => void generateDraft()} disabled={workLocked || !pages.length}>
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
                      <Button type="button" size="sm" variant="outline" aria-disabled={workLocked || undefined}
                        className="aria-disabled:opacity-50" onClick={() => { if (!workLocked) revisionInput.current?.click(); }}>
                        {mutation === "return" ? <Spinner data-icon="inline-start" aria-hidden="true" /> : <Upload data-icon="inline-start" />}
                        回传 XLSX
                      </Button>
                    </>}
                  </>} />
              ) : (
                <ProjectPage project={project} pages={pages} assetUrl={assetUrl} comments={comments}
                  sources={{ folder: project.folder ? folder : undefined, archived: Boolean(ingest), ingest: ingest ?? undefined,
                    referenceDecision: ingest?.referenceAssessment?.decision,
                    onRelocate: () => setDialog("relocate"), disabled: Boolean(mutation) || Boolean(decision) }} />
              )}
              {activeDecision && <RevisionDecision projectId={projectId} action={activeDecision}
                close={() => setDecision(undefined)} onSaved={() => { setDecision(undefined); refresh(); }} />}
            </>
          );
        }}
      </WorkbenchShell>
      {loaded && (
        <>
          <FolderDialog open={dialog === "relocate"} onOpenChange={(open) => setDialog(open ? "relocate" : undefined)}
            title={loaded.folder ? "重新定位项目文件夹" : "绑定项目文件夹"} action={loaded.folder ? "定位" : "绑定"} initialPath={loaded.folder}
            onSubmit={async (path) => {
              const updated = await updateProject(projectId, { folder: path });
              setDialog(undefined);
              refresh();
              refreshCatalog();
              if (updated.folder === loaded.folder) folder.reload();
            }} />
          {dialog === "info" && <ProjectInfoDialog project={loaded} open returnFocusTo={infoInvoker.current}
            onOpenChange={(open) => { if (!open) setDialog(undefined); }}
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

type LocationSelection = { project: string | null; newProduct: boolean };

function readLocationSelection(): LocationSelection {
  return { project: selectedProjectId(), newProduct: isNewProductRoute() };
}

function Live() {
  const { result, retry, refresh } = useResource(loadCatalog);
  useEffect(() => onWrites(() => refresh()), [refresh]);
  const [selection, setSelection] = useState<LocationSelection>(() => {
    const initial = readLocationSelection();
    if (initial.newProduct) rememberConversation(undefined);
    return initial;
  });
  const applySelection = useCallback((next: LocationSelection) => {
    setSelection((previous) => previous.project === next.project && previous.newProduct === next.newProduct ? previous : next);
  }, []);
  const pendingSwitcherFocus = useRef<string | undefined>(undefined);
  useEffect(() => {
    const restore = () => {
      pendingSwitcherFocus.current = undefined;
      applySelection(readLocationSelection());
    };
    window.addEventListener("popstate", restore);
    window.addEventListener("hashchange", restore);
    return () => {
      window.removeEventListener("popstate", restore);
      window.removeEventListener("hashchange", restore);
    };
  }, [applySelection]);
  const [opening, setOpening] = useState(false);
  const [entry, setEntry] = useState<ProjectEntry>();
  const finishEntry = useCallback(() => setEntry(undefined), []);

  const onProjectSwitcherMount = useCallback((projectId: string, button: HTMLButtonElement) => {
    if (pendingSwitcherFocus.current !== projectId) return;
    pendingSwitcherFocus.current = undefined;
    button.focus({ preventScroll: true });
  }, []);

  const selectProject = useCallback((id: string, destination: "workbook" | "switcher" | "newFolder" = "workbook") => {
    const previous = window.location.href;
    const url = new URL(previous);
    url.searchParams.set("project", id);
    url.searchParams.delete("new");
    url.hash = destination === "newFolder" ? "" : routeHref({ page: "operation" });
    if (destination !== "newFolder") prepareProjectWorkspace(localStorage);
    if (url.href !== previous) {
      window.history.pushState(null, "", url);
      // pushState 不触发 hashchange；重新选择当前项目也要同步画布位置。
      window.dispatchEvent(new HashChangeEvent("hashchange", { oldURL: previous, newURL: url.href }));
    }
    // 这次地址变更已同步；只把焦点交接给随后挂载的目标工程。
    pendingSwitcherFocus.current = destination === "switcher" ? id : undefined;
    applySelection({ project: id, newProduct: false });
  }, [applySelection]);

  const selectNewProduct = useCallback(() => {
    rememberConversation(undefined);
    const previous = window.location.href;
    const url = new URL(previous);
    url.searchParams.delete("project");
    url.searchParams.set("new", "1");
    url.hash = "";
    if (url.href !== previous) {
      window.history.pushState(null, "", url);
      window.dispatchEvent(new HashChangeEvent("hashchange", { oldURL: previous, newURL: url.href }));
    }
    pendingSwitcherFocus.current = undefined;
    setEntry(undefined);
    applySelection({ project: null, newProduct: true });
  }, [applySelection]);

  const listed = result.status === "ready" ? result.data.projects : undefined;
  const newProduct = selection.newProduct && !selection.project;
  const active = newProduct ? undefined : selection.project === null
    ? listed?.[0]?.id
    : listed?.find((project) => project.id === selection.project)?.id;
  function selectFromMenu(id: string, enterCanvas: boolean) {
    const switching = id !== active;
    setEntry(switching && enterCanvas ? { id, waitForDialog: false } : undefined);
    selectProject(id, switching && !enterCanvas ? "switcher" : "workbook");
  }

  // 打开文件夹、对话里 Agent 打开的项目，都从这里切过去。列表里已有的项目只在后台重读列表；
  // 新建的项目要等列表读回来才选得中，否则会先落到第一个项目上，所以回到读取中。
  const opened = useCallback((target: string | Project, keepChat = false) => {
    const fromFolder = typeof target !== "string";
    const id = fromFolder ? target.id : target;
    // 为新文件夹挂载工作台时不要恢复旧项目的会话，历史和未发草稿仍归原会话。
    const listedProject = listed?.some((project) => project.id === id);
    const freshFolder = fromFolder && Boolean(target.folder) && !listedProject;
    if (fromFolder && !listedProject) rememberConversation(undefined);
    setEntry(fromFolder && id !== active ? { id, waitForDialog: true, freshFolder } : undefined);
    selectProject(id, freshFolder || keepChat ? "newFolder" : "workbook");
    setOpening(false);
    if (listedProject) refresh();
    else retry();
  }, [active, selectProject, listed, refresh, retry]);

  const dialog = (
    <FolderDialog open={opening} onOpenChange={setOpening} title="打开项目文件夹" action="打开"
      onDismissed={() => setEntry((current) =>
        current?.waitForDialog ? { ...current, waitForDialog: false } : current,
      )}
      onSubmit={async (path) => opened(await openFolder(path))} />
  );
  const chat = {
    projects: listed,
    projectLanding: entry && {
      focusReady: result.status !== "loading" && !entry.waitForDialog,
      finish: finishEntry,
    },
    onOpenFolder: () => setOpening(true),
    onOpenProject: opened,
    onNewProduct: selectNewProduct,
  };
  let body: ReactNode;
  const shellKey = newProduct ? "new-product" : undefined;
  if (result.status === "loading") {
    body = <WorkbenchShell key={shellKey} chat={chat}>{() => <Loading />}</WorkbenchShell>;
  } else if (result.status === "error") {
    body = <WorkbenchShell key={shellKey} chat={chat}>{() => <LoadError error={result.error} retry={retry} />}</WorkbenchShell>;
  } else {
    const { projects, library } = result.data;
    const firstProject = projects[0];
    const projectId = active;
    body = projectId ? (
      <LiveProject key={projectId} projectId={projectId} projects={projects} library={library}
        selectProject={selectFromMenu} onNewProduct={selectNewProduct}
        onProjectSwitcherMount={onProjectSwitcherMount} onOpenFolder={() => setOpening(true)} openProject={opened}
        refreshCatalog={refresh} entry={entry?.id === projectId ? entry : undefined} finishEntry={finishEntry} />
    ) : (
      <WorkbenchShell key={shellKey} chat={chat}>
        {() => (
          <EmptyCanvas title={newProduct ? "新产品" : selection.project === null ? "还没有项目" : "找不到指定项目"}>
            {firstProject && <Button onClick={() => selectProject(firstProject.id)}>打开{firstProject.name}</Button>}
            <Button variant={projects.length ? "outline" : "default"} onClick={() => setOpening(true)}><FolderOpen />打开文件夹</Button>
          </EmptyCanvas>
        )}
      </WorkbenchShell>
    );
  }
  return <>{body}{dialog}</>;
}

export function App() {
  const { theme } = useThemePreference();
  return (
    <TooltipProvider delayDuration={300}>
      {new URLSearchParams(window.location.search).get("demo") === "1" ? <Demo /> : <Live />}
      <Toaster theme={theme} position="bottom-right" />
    </TooltipProvider>
  );
}
