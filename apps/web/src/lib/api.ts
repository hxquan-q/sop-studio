import type { Comment } from "../model/Comment";
import type { BomReviewReport } from "../model/BomReviewReport";
import type { BomReviewRequest } from "../model/BomReviewRequest";
import type { CompanyLibrary } from "../model/CompanyLibrary";
import type { Confirmation } from "../model/Confirmation";
import type { ConfirmRequest } from "../model/ConfirmRequest";
import type { EditReferenceRole } from "../model/EditReferenceRole";
import type { ErrorBody } from "../model/ErrorBody";
import type { FileRole } from "../model/FileRole";
import type { FolderState } from "../model/FolderState";
import type { IngestRecord } from "../model/IngestRecord";
import type { LayoutCheck } from "../model/LayoutCheck";
import type { LayoutDraft } from "../model/LayoutDraft";
import type { LayoutDraftUpdate } from "../model/LayoutDraftUpdate";
import type { OmitReference } from "../model/OmitReference";
import type { Page } from "../model/Page";
import type { Project } from "../model/Project";
import type { ProjectPatch } from "../model/ProjectPatch";
import type { RecipeUpdate } from "../model/RecipeUpdate";
import type { ReferenceRoleCatalog } from "../model/ReferenceRoleCatalog";
import type { ReferenceRoleDecision } from "../model/ReferenceRoleDecision";
import type { RegisterReferenceRole } from "../model/RegisterReferenceRole";
import type { RenderJob } from "../model/RenderJob";
import type { RenderStatus } from "../model/RenderStatus";
import type { Revision } from "../model/Revision";
import type { ReferenceReview } from "../model/ReferenceReview";
import type { ReviewState } from "../model/ReviewState";
import type { SheetPreview } from "../model/SheetPreview";
import type { Signature } from "../model/Signature";
import type { StudioArtifact } from "../model/StudioArtifact";
import type { SignRequest } from "../model/SignRequest";
import type { TemplateReplace } from "../model/TemplateReplace";
import type { TemplateShapes } from "../model/TemplateShapes";
import type { ViewOrder } from "../model/ViewOrder";
import type { ViewerBlockBook } from "../model/ViewerBlockBook";
import type { ViewerBlocksView } from "../model/ViewerBlocksView";
import type { ViewerImport } from "../model/ViewerImport";
import type { ViewerReviewFile } from "../model/ViewerReviewFile";
import type { ViewerReviewImportReport } from "../model/ViewerReviewImportReport";
import type { WorkbookRecognition } from "../model/WorkbookRecognition";

export class ApiError extends Error {
  constructor(message: string, readonly status: number, readonly code?: string) {
    super(message);
  }
}

export class ReviewReadError extends Error {
  readonly status?: number;
  constructor(error: unknown) {
    super(errorText(error));
    this.status = error instanceof ApiError ? error.status : undefined;
  }
}

async function fetchOk(path: string, init?: RequestInit): Promise<Response> {
  let response: Response;
  try {
    response = await fetch(`/api${path}`, { cache: "no-store", ...init });
  } catch (error) {
    if (init?.signal?.aborted) throw error;
    throw new Error("无法连接 SOP Studio，请检查服务是否已启动");
  }
  if (!response.ok) {
    const body = await response.text().catch(() => "");
    let problem: ErrorBody | null = null;
    try {
      problem = JSON.parse(body);
    } catch {
      // Axum 在进入处理函数之前拒绝无效 JSON 或超限请求时返回纯文本。
      if (body.trim() && response.headers.get("content-type")?.startsWith("text/plain")) {
        throw new ApiError(body, response.status);
      }
    }
    throw new ApiError(problem?.error || `请求失败（${response.status}）`, response.status,
      typeof problem?.code === "string" ? problem.code : undefined);
  }
  return response;
}

export async function request<T>(path: string, init?: RequestInit): Promise<T> {
  return (await fetchOk(path, init)).json();
}

/** 用于成功时不返回响应体的接口；失败仍保留 API 错误。 */
export async function requestNoContent(path: string, init?: RequestInit): Promise<void> {
  await fetchOk(path, init);
}

function absentOn404<T>(error: unknown): T | null {
  if (error instanceof ApiError && error.status === 404) return null;
  throw error;
}

export function projectPath(project: string) {
  return `/projects/${encodeURIComponent(project)}`;
}

export function listProjects(signal?: AbortSignal) {
  return request<Project[]>("/projects", { signal });
}

export function getLibrary(signal?: AbortSignal) {
  return request<CompanyLibrary>("/library", { signal }).catch(absentOn404<CompanyLibrary>);
}

export async function loadProject(projectId: string, signal?: AbortSignal) {
  const path = projectPath(projectId);
  const scope = new URLSearchParams({ projectId });
  const [project, pages, review, ingest, render, comments] = await Promise.all([
    request<Project>(path, { signal }),
    request<Page[]>(`${path}/pages`, { signal }),
    request<ReviewState>(`${path}/review`, { signal }).catch((error: unknown) => {
      if (signal?.aborted) throw error;
      throw new ReviewReadError(error);
    }),
    request<IngestRecord>(`${path}/ingest`, { signal }).catch(absentOn404<IngestRecord>),
    request<RenderStatus>(`/render?${scope}`, { signal }),
    request<Comment[]>(`${path}/comments`, { signal }),
  ]);
  return { project, pages, review, ingest, canRender: render.available, comments };
}

export function openFolder(path: string) {
  return request<Project>("/folders/open", {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({ path }),
  });
}

export function updateProject(projectId: string, patch: ProjectPatch) {
  return request<Project>(projectPath(projectId), {
    method: "PATCH",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify(patch),
  });
}

export function getFolder(projectId: string, signal?: AbortSignal) {
  return request<FolderState>(`${projectPath(projectId)}/folder`, { signal });
}

export function getReferenceReview(projectId: string, signal?: AbortSignal) {
  return request<ReferenceReview>(`${projectPath(projectId)}/folder/reference-review`, { signal })
    .catch(absentOn404<ReferenceReview>);
}

export function omitReference(projectId: string, approval: OmitReference) {
  return request<FolderState>(`${projectPath(projectId)}/folder/reference-review`, {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify(approval),
  });
}

export function getBomReviews(projectId: string, signal?: AbortSignal) {
  return request<BomReviewReport>(`${projectPath(projectId)}/bom-reviews`, { signal })
    .catch(absentOn404<BomReviewReport>);
}

export function decideBomLine(projectId: string, bomRow: number, decision: BomReviewRequest) {
  return request<BomReviewReport>(`${projectPath(projectId)}/bom-reviews/${bomRow}`, {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify(decision),
  });
}

export function importViewerReviews(projectId: string, payload: ViewerImport<ViewerReviewFile>) {
  return request<ViewerReviewImportReport>(`${projectPath(projectId)}/bom-reviews/import-viewer`, {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify(payload),
  });
}

export function importViewerBlocks(projectId: string, payload: ViewerImport<ViewerBlockBook>) {
  return request<ViewerBlocksView>(`${projectPath(projectId)}/viewer-blocks`, {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify(payload),
  });
}

export function getViewerBlocks(projectId: string, signal?: AbortSignal) {
  return request<ViewerBlocksView>(`${projectPath(projectId)}/viewer-blocks`, { signal });
}

export function uploadToFolder(projectId: string, files: readonly File[]) {
  const body = new FormData();
  for (const file of files) body.append("file", file);
  return request<FolderState>(`${projectPath(projectId)}/folder/files`, { method: "POST", body });
}

export function assignFileRole(projectId: string, path: string, role: FileRole | null) {
  return request<FolderState>(`${projectPath(projectId)}/folder/roles`, {
    method: "PUT",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({ path, role }),
  });
}

export function importFolder(projectId: string) {
  return request<FolderState>(`${projectPath(projectId)}/folder/import`, { method: "POST" });
}

export async function getPageWorksheet(projectId: string, pageId: string, part: number, signal?: AbortSignal) {
  const path = `${projectPath(projectId)}/pages/${encodeURIComponent(pageId)}/worksheet`;
  const response = await fetchOk(part === 1 ? path : `${path}?part=${part}`, { signal });
  const count = Number(response.headers.get("x-sop-worksheet-parts"));
  const preview: SheetPreview = await response.json();
  return { preview, count: Number.isSafeInteger(count) && count >= part ? count : part };
}

export function saveRecipe(projectId: string, pageId: string, recipe: RecipeUpdate) {
  return request<Page>(`${projectPath(projectId)}/pages/${encodeURIComponent(pageId)}/recipe`, {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify(recipe),
  });
}

export function renderView(projectId: string, pageId: string, view: ViewOrder) {
  return request<RenderJob>(`${projectPath(projectId)}/pages/${encodeURIComponent(pageId)}/views`, {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify(view),
  });
}

export function getRender(id: string, signal: AbortSignal) {
  return request<RenderJob>(`/renders/${encodeURIComponent(id)}`, { signal });
}

export function listRenders(projectId: string, signal: AbortSignal) {
  return request<RenderJob[]>(`/renders?${new URLSearchParams({ projectId })}`, { signal });
}

export function generate(projectId: string) {
  return request<Revision>(`${projectPath(projectId)}/generate`, { method: "POST" });
}

export function uploadRevision(projectId: string, file: File) {
  const query = new URLSearchParams({ fileName: file.name });
  return request<Revision>(`${projectPath(projectId)}/revisions?${query}`, {
    method: "POST",
    headers: { "Content-Type": "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet" },
    body: file,
  });
}

export function confirmRevision(projectId: string, number: number, confirmation: ConfirmRequest) {
  return request<Confirmation>(`${projectPath(projectId)}/revisions/${number}/confirm`, {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify(confirmation),
  });
}

export function signRevision(projectId: string, number: number, signature: SignRequest) {
  return request<Signature>(`${projectPath(projectId)}/revisions/${number}/sign`, {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify(signature),
  });
}

export function revisionUrl(projectId: string, number: number) {
  return `/api${projectPath(projectId)}/revisions/${number}/file`;
}

export function listArtifacts(projectId: string, signal: AbortSignal) {
  return request<StudioArtifact[]>(`${projectPath(projectId)}/artifacts`, { signal });
}

export function artifactUrl(file: StudioArtifact) {
  return `/api${projectPath(file.projectId)}/artifacts/${encodeURIComponent(file.sha256)}`;
}

export function projectFileUrl(projectId: string, path: string) {
  return `/api${projectPath(projectId)}/files/${path.split(/[\\/]/).map(encodeURIComponent).join("/")}`;
}

export function folderOriginalUrl(projectId: string, path: string) {
  return `/api${projectPath(projectId)}/folder/originals/${path.split(/[\\/]/).map(encodeURIComponent).join("/")}`;
}

function workbookForm(file: File) {
  const body = new FormData();
  body.set("file", file);
  return body;
}

function draftPath(id: string) {
  return `/library/drafts/${encodeURIComponent(id)}`;
}

export function recognizeWorkbook(file: File) {
  return request<WorkbookRecognition>("/library/recognize", { method: "POST", body: workbookForm(file) });
}

export function createLayoutDraft(file: File) {
  return request<LayoutDraft>("/library/drafts", { method: "POST", body: workbookForm(file) });
}

export function getLayoutDraft(id: string, signal?: AbortSignal) {
  return request<LayoutDraft>(draftPath(id), { signal });
}

export function saveLayoutDraft(id: string, update: LayoutDraftUpdate) {
  return request<LayoutDraft>(draftPath(id), {
    method: "PUT",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify(update),
  });
}

export function layoutDraftPreview(id: string, signal?: AbortSignal) {
  return request<SheetPreview>(`${draftPath(id)}/preview`, { signal });
}

export function referenceWorkbookUrl(id: string) {
  return `/api${draftPath(id)}/reference`;
}

export function referenceSheetPreview(id: string, sheet: string, signal?: AbortSignal) {
  const query = new URLSearchParams({ sheet });
  return request<SheetPreview>(`${draftPath(id)}/reference-sheet?${query}`, { signal });
}

export function getReferenceRoles(id: string, signal?: AbortSignal) {
  return request<ReferenceRoleCatalog>(`${draftPath(id)}/reference-roles`, { signal });
}

export function getReferenceRoleHistory(id: string, sheetIndex: number, signal?: AbortSignal) {
  const query = new URLSearchParams({ sheetIndex: String(sheetIndex) });
  return request<ReferenceRoleDecision[]>(`${draftPath(id)}/reference-roles/history?${query}`, { signal });
}

export function registerReferenceRole(id: string, update: RegisterReferenceRole) {
  return request<ReferenceRoleDecision>(`${draftPath(id)}/reference-roles`, {
    method: "POST", headers: { "Content-Type": "application/json" }, body: JSON.stringify(update),
  });
}

export function editReferenceRole(id: string, update: EditReferenceRole) {
  return request<ReferenceRoleDecision>(`${draftPath(id)}/reference-roles`, {
    method: "PATCH", headers: { "Content-Type": "application/json" }, body: JSON.stringify(update),
  });
}

export function checkLayoutDraft(id: string) {
  return request<LayoutCheck>(`${draftPath(id)}/check`, { method: "POST" });
}

export function commitLayoutDraft(id: string, by: string) {
  return request<CompanyLibrary>(`${draftPath(id)}/commit`, {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({ by }),
  });
}

export function draftTemplateShapes(id: string, layoutId: string, signal?: AbortSignal) {
  const query = new URLSearchParams({ layoutId });
  return request<TemplateShapes>(`${draftPath(id)}/template-shapes?${query}`, { signal });
}

export function replaceTemplate(id: string, replace: TemplateReplace) {
  return request<CompanyLibrary>(`${draftPath(id)}/replace-template`, {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify(replace),
  });
}

export function errorText(error: unknown) {
  return error instanceof Error ? error.message : String(error);
}

export type StorageSegment = { id: string; label: string; bytes: number; cleanable: boolean };
export type StorageOverview = { totalBytes: number; cleanableBytes: number; storeDir: string; segments: StorageSegment[] };
export type StorageCleanResult = { freedBytes: number; removedFiles: number; overview: StorageOverview };
export type DiagnosticsSummary = {
  generatedAt: string;
  appVersion: string;
  os: string;
  arch: string;
  chatEnabled: boolean;
  solidcraftEnabled: boolean;
  providerCount: number;
  enabledProviderCount: number;
  modelCount: number;
  projectCount: number;
  conversationCount: number;
  storage: StorageOverview;
  proxyConfigured: boolean;
  subAgents: number;
  stallTimeoutSecs: number;
  idleTimeoutSecs: number;
  repeatLimit: number;
};

export function getSystemStorage(signal?: AbortSignal) {
  return request<StorageOverview>("/system/storage", { signal });
}

export function cleanSystemStorage(targets: string[]) {
  return request<StorageCleanResult>("/system/storage/clean", {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({ targets }),
  });
}

export function getSystemDiagnostics(signal?: AbortSignal) {
  return request<DiagnosticsSummary>("/system/diagnostics", { signal });
}
