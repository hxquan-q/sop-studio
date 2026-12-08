import { describe, expect, it, vi } from "vitest";
import { navigateProjectRoute, parseRoute, projectRouteHref, routeHref, selectedProjectId, type Route } from "./route";

describe("版式路由", () => {
  it("带草稿编号时解析成版式页", () => {
    expect(parseRoute("#/layout/d-1")).toEqual({ page: "layout", draftId: "d-1" });
  });

  it("没有草稿编号时回到项目页", () => {
    expect(parseRoute("#/layout")).toEqual({ page: "project" });
    expect(parseRoute("#/layout/")).toEqual({ page: "project" });
  });

  it("编号编码后写进哈希，能原样解析回来", () => {
    const route: Route = { page: "layout", draftId: "草稿/1" };
    expect(routeHref(route)).toBe(`#/layout/${encodeURIComponent("草稿/1")}`);
    expect(parseRoute(routeHref(route))).toEqual(route);
  });
});

it("历史引用实际地址与可复制链接一致：只插入一条含项目的历史", () => {
  window.history.replaceState(null, "", "/?view=dense#/project");
  const before = window.location.href;
  const length = window.history.length;
  const changed = vi.fn();
  window.addEventListener("hashchange", changed);
  try {
    const explicit: Route = { page: "operation", operationId: "same/op", pageId: "同名" };
    const href = projectRouteHref("受控项目", explicit);
    navigateProjectRoute("受控项目", explicit);
    expect(window.location.href).toBe(new URL(href, before).href);
    expect(selectedProjectId()).toBe("受控项目");
    expect(new URLSearchParams(window.location.search).get("view")).toBe("dense");
    expect(parseRoute(window.location.hash)).toEqual(explicit);
    expect(window.history.length).toBe(length + 1);
    expect(changed).toHaveBeenCalledExactlyOnceWith(expect.objectContaining({ oldURL: before, newURL: window.location.href }));
    navigateProjectRoute("受控项目", explicit);
    expect(window.history.length).toBe(length + 1);
    expect(changed).toHaveBeenCalledTimes(1);
  } finally {
    window.removeEventListener("hashchange", changed);
    window.history.replaceState(null, "", "/");
  }
});
