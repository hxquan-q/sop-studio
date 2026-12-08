import type { CompanyLibrary } from "../model/CompanyLibrary";
import type { Confirmation } from "../model/Confirmation";
import type { ConfirmRequest } from "../model/ConfirmRequest";
import type { ErrorBody } from "../model/ErrorBody";
import type { ImportJob } from "../model/ImportJob";
import type { IngestRecord } from "../model/IngestRecord";
import type { Page } from "../model/Page";
import type { Project } from "../model/Project";
import type { ProjectMeta } from "../model/ProjectMeta";
import type { RecipeUpdate } from "../model/RecipeUpdate";
import type { RenderJob } from "../model/RenderJob";
import type { RenderStatus } from "../model/RenderStatus";
import type { Revision } from "../model/Revision";
import type { ReviewState } from "../model/ReviewState";
import type { Signature } from "../model/Signature";
import type { SignRequest } from "../model/SignRequest";
import type { ViewOrder } from "../model/ViewOrder";

export class ApiError extends Error {
  constructor(message: string, readonly status: number) {
    super(message);
  }
}

export async function request<T>(path: string, init?: RequestInit): Promise<T> {
  let response: Response;
  try {
    response = await fetch(`/api${path}`, { cache: "no-store", ...init });
  } catch (error) {
    if (init?.signal?.aborted) throw error;
    throw new Error("无法连接 SOP Studio，请检查服务是否已启动");
  }
  if (!response.ok) {
    const problem: ErrorBody | null = await response.json().catch(() => null);
    throw new ApiError(problem?.error || `请求失败（${response.status}）`, response.status);
  }
  return response.json();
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

export function importLibrary(files: File[]) {
  const body = new FormData();
  for (const file of files) {
    const path = file.webkitRelativePath.split("/").slice(1).join("/");
    if (path === "library.json") body.set("library", file);
    else if (/^templates\/.+\.xlsx$/i.test(path)) body.set(path, file);
  }
  if (!body.has("library")) throw new Error("所选目录缺少 library.json");
  if (Array.from(body.keys()).length < 2) throw new Error("所选目录的 templates 中没有工作簿");
  return request<CompanyLibrary>("/library/import", { method: "POST", body });
}

export async function loadProject(projectId: string, signal?: AbortSignal) {
  const path = projectPath(projectId);
  const scope = new URLSearchParams({ projectId });
  const [project, pages, review, ingest, render] = await Promise.all([
    request<Project>(path, { signal }),
    request<Page[]>(`${path}/pages`, { signal }),
    request<ReviewState>(`${path}/review`, { signal }),
    request<IngestRecord>(`${path}/ingest`, { signal }).catch(absentOn404<IngestRecord>),
    request<RenderStatus>(`/render?${scope}`, { signal }),
  ]);
  return { project, pages, review, ingest, canRender: render.available };
}

export function newProject(meta: ProjectMeta, files: { route: File; bom: File; step: File }) {
  const body = new FormData();
  body.set("meta", JSON.stringify(meta));
  for (const [field, file] of Object.entries(files)) body.set(field, file);
  return request<ImportJob>("/projects/new", { method: "POST", body });
}

export function getImport(id: string, signal: AbortSignal) {
  return request<ImportJob>(`/imports/${encodeURIComponent(id)}`, { signal });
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

export function listRenders(signal: AbortSignal) {
  return request<RenderJob[]>("/renders", { signal });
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

export function projectFileUrl(projectId: string, path: string) {
  return `/api${projectPath(projectId)}/files/${path.split(/[\\/]/).map(encodeURIComponent).join("/")}`;
}

export type ShapeCandidate = {
  id: number;
  name: string;
  cell?: string | null;
  solidFill: boolean;
};

export type TemplateShapeReport = {
  required: string[];
  missing: string[];
  candidates: ShapeCandidate[];
};

export function inspectWorkbookSheets(file: File) {
  const form = new FormData();
  form.append("file", file, file.name);
  return request<{ sheets: string[] }>("/library/inspect-workbook", { method: "POST", body: form });
}

export function inspectTemplateShapes(file: File, sheet: string, layoutId: string) {
  const form = new FormData();
  form.append("file", file, file.name);
  form.append("sheet", sheet);
  form.append("layoutId", layoutId);
  return request<TemplateShapeReport>("/library/inspect-template-shapes", { method: "POST", body: form });
}

export function extractLibraryTemplate(
  file: File,
  sheet: string,
  layoutId: string,
  mapping?: { id: number; target: string }[],
) {
  const form = new FormData();
  form.append("file", file, file.name);
  form.append("sheet", sheet);
  form.append("layoutId", layoutId);
  if (mapping && mapping.length > 0) form.append("mapping", JSON.stringify(mapping));
  return request<CompanyLibrary>("/library/extract-template", { method: "POST", body: form });
}

export function errorText(error: unknown) {
  return error instanceof Error ? error.message : String(error);
}
