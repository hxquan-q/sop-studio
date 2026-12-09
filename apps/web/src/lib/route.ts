import { useEffect, useState } from "react";

export type Route =
  | { page: "project" }
  | { page: "operation"; operationId?: string; pageId?: string }
  | { page: "review"; revision?: number }
  | { page: "settings" }
  | { page: "layout"; draftId: string };

export function parseRoute(hash: string): Route {
  const [page, param, pageId] = hash.replace(/^#\/?/, "").split("/").map(decodeURIComponent);
  if (page === "operation") return { page, operationId: param || undefined, pageId: param ? pageId || undefined : undefined };
  if (page === "settings") return { page: "settings" };
  if (page === "layout" && param) return { page: "layout", draftId: param };
  if (page === "review") {
    const revision = Number(param);
    return { page: "review", revision: param && Number.isFinite(revision) ? revision : undefined };
  }
  return { page: "project" };
}

export function routeHref(route: Route): string {
  switch (route.page) {
    case "project":
      return "#/project";
    case "operation": {
      if (!route.operationId) return "#/operation";
      const operation = `#/operation/${encodeURIComponent(route.operationId)}`;
      return route.pageId ? `${operation}/${encodeURIComponent(route.pageId)}` : operation;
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

export function useRoute(): Route {
  const [route, setRoute] = useState(() => parseRoute(window.location.hash));
  useEffect(() => {
    const onChange = () => setRoute(parseRoute(window.location.hash));
    window.addEventListener("hashchange", onChange);
    return () => window.removeEventListener("hashchange", onChange);
  }, []);
  return route;
}
