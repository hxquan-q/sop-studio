import { projectPath, request } from "./api";
import type { BoundsRequest } from "../model/BoundsRequest";
import type { CadCandidateBounds } from "../model/CadCandidateBounds";
import type { PickHit } from "../model/PickHit";
import type { PickRequest } from "../model/PickRequest";
import type { ViewerJob } from "../model/ViewerJob";
import type { ViewerStatus } from "../model/ViewerStatus";

export function getViewer(projectId: string, signal?: AbortSignal) {
  return request<ViewerStatus>(`${projectPath(projectId)}/viewer`, { signal });
}

/** 排队打开模型并导出 GLB；本项目已有排队中的作业时返回那一个。 */
export function prepareViewer(projectId: string) {
  return request<ViewerJob>(`${projectPath(projectId)}/viewer`, { method: "POST" });
}

export function getViewerJob(id: string, signal?: AbortSignal) {
  return request<ViewerJob>(`/viewer-jobs/${encodeURIComponent(id)}`, { signal });
}

/** 未命中时为 `null`。 */
export function pickInstance(projectId: string, ray: PickRequest) {
  return request<PickHit | null>(`${projectPath(projectId)}/viewer/pick`, {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify(ray),
  });
}

export function instanceBounds(projectId: string, target: BoundsRequest, signal?: AbortSignal) {
  return request<CadCandidateBounds>(`${projectPath(projectId)}/viewer/bounds`, {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify(target),
    signal,
  });
}
