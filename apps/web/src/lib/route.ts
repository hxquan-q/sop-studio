import { useEffect, useState } from "react";

export type PanelFocus = { projectId: string; id: string; image: string };

export type Route =
  | { page: "project" }
  | { page: "operation"; operationId?: string; pageId?: string; panelFocus?: PanelFocus; cell?: string }
  | { page: "review"; revision?: number }
  | { page: "settings" }
  | { page: "layout"; draftId: string };

export function selectedProjectId() {
  return new URLSearchParams(window.location.search).get("project");
}

/** 地址栏要求从当前项目另起一个无项目的新产品对话。 */
export function isNewProductRoute() {
  const params = new URLSearchParams(window.location.search);
  return params.get("new") === "1" && !params.get("project");
}

export function parseRoute(hash: string): Route {
  const [path, query] = hash.replace(/^#\/?/, "").split("?");
  let segments: string[];
  try { segments = (path ?? "").split("/").map(decodeURIComponent); }
  catch { return { page: "operation" }; }
  const [page, param, pageId] = segments;
  if (page === "operation" && param && pageId && query !== undefined) {
    const q = new URLSearchParams(query);
    if (q.has("panel")) return { page, operationId: param, pageId, panelFocus: {
      projectId: q.get("project") ?? "", id: q.get("panel") ?? "", image: q.get("image") ?? "",
    } };
    const cell = q.get("cell");
    if (cell && /^[A-Z]{1,3}[1-9]\d{0,6}$/.test(cell)) return { page, operationId: param, pageId, cell };
  }
  if (page === "operation") return { page, operationId: param || undefined, pageId: param ? pageId || undefined : undefined };
  if (page === "settings") return { page: "settings" };
  if (page === "layout" && param) return { page: "layout", draftId: param };
  if (page === "project") return { page: "project" };
  if (page === "review") {
    const revision = Number(param);
    return { page: "review", revision: param && Number.isFinite(revision) ? revision : undefined };
  }
  return { page: "operation" };
}

export function routeHref(route: Route): string {
  switch (route.page) {
    case "project":
      return "#/project";
    case "operation": {
      if (!route.operationId) return "#/operation";
      const operation = `#/operation/${encodeURIComponent(route.operationId)}`;
      if (!route.pageId) return operation;
      const sheet = `${operation}/${encodeURIComponent(route.pageId)}`;
      const target = route.panelFocus;
      if (!target && route.cell) return `${sheet}?${new URLSearchParams({ cell: route.cell })}`;
      return target ? `${sheet}?${new URLSearchParams({ project: target.projectId, panel: target.id, image: target.image })}` : sheet;
    }
    case "review":
      return route.revision === undefined ? "#/review" : `#/review/${route.revision}`;
    case "settings":
      return "#/settings";
    case "layout":
      return `#/layout/${encodeURIComponent(route.draftId)}`;
  }
}

export function navigate(route: Route): void {
  window.location.hash = routeHref(route);
}

export function projectRouteHref(projectId: string, route: Route): string {
  const url = new URL(window.location.href);
  url.searchParams.set("project", projectId);
  url.searchParams.delete("new");
  url.hash = routeHref(route);
  return `${url.pathname}${url.search}${url.hash}`;
}

export function navigateProjectRoute(projectId: string, route: Route): void {
  const before = window.location.href;
  const next = new URL(projectRouteHref(projectId, route), before);
  if (next.href === before) return;
  // 查询和哈希属于同一次导航；不要为固定项目再插入一条历史。
  window.history.pushState(null, "", next);
  window.dispatchEvent(new HashChangeEvent("hashchange", { oldURL: before, newURL: next.href }));
}

export function useRoute(): Route {
  const [route, setRoute] = useState(() => parseRoute(window.location.hash));
  useEffect(() => {
    const onChange = () => setRoute(parseRoute(window.location.hash));
    window.addEventListener("hashchange", onChange);
    window.addEventListener("popstate", onChange);
    return () => {
      window.removeEventListener("hashchange", onChange);
      window.removeEventListener("popstate", onChange);
    };
  }, []);
  return route;
}
