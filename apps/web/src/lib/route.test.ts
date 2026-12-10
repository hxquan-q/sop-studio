import { act, renderHook } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { navigateProjectRoute, parseRoute, projectRouteHref, routeHref, selectedProjectId, useRoute, type Route } from "./route";

it("默认打开工作簿，旧的资料、复审、设置和版式链接仍落到原页面", () => {
  expect(parseRoute("")).toEqual({ page: "operation" });
  expect(parseRoute("#/")).toEqual({ page: "operation" });
  expect(parseRoute("#/unknown")).toEqual({ page: "operation" });
  expect(parseRoute("#/project")).toEqual({ page: "project" });
  expect(parseRoute("#project")).toEqual({ page: "project" });
  expect(parseRoute("#/review/3")).toEqual({ page: "review", revision: 3 });
  expect(parseRoute("#/settings")).toEqual({ page: "settings" });
  expect(parseRoute("#/layout/d-1")).toEqual({ page: "layout", draftId: "d-1" });
});

describe("工序页路由", () => {
  it("保留旧工序链接，也能准确定位含特殊字符的续页编号", () => {
    expect(routeHref({ page: "operation", operationId: "op" })).toBe("#/operation/op");
    expect(parseRoute("#/operation/op")).toEqual({ page: "operation", operationId: "op" });
    const route: Route = { page: "operation", operationId: "装配/一", pageId: "续页#2/%" };
    expect(parseRoute(routeHref(route))).toEqual(route);
  });
});

describe("版式路由", () => {
  it("带草稿编号时解析成版式页", () => {
    expect(parseRoute("#/layout/d-1")).toEqual({ page: "layout", draftId: "d-1" });
  });

  it("没有草稿编号时回到工作簿", () => {
    expect(parseRoute("#/layout")).toEqual({ page: "operation" });
    expect(parseRoute("#/layout/")).toEqual({ page: "operation" });
  });

  it("编号编码后写进哈希，能原样解析回来", () => {
    const route: Route = { page: "layout", draftId: "草稿/1" };
    expect(routeHref(route)).toBe(`#/layout/${encodeURIComponent("草稿/1")}`);
    expect(parseRoute(routeHref(route))).toEqual(route);
  });
});

it("同一道工序的明确续页可用链接来回传递，旧工序链接仍兼容", () => {
  const exact = { page: "operation", operationId: "装配/A", pageId: "续页 2/下" } as const;
  expect(parseRoute(routeHref(exact))).toEqual(exact);
  expect(routeHref({ page: "operation", operationId: "op" })).toBe("#/operation/op");
  expect(parseRoute("#/operation/op")).toEqual({ page: "operation", operationId: "op" });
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

it("浏览器同文档历史改了项目查询和哈希时，即使只收到 popstate 也同步画布", () => {
  window.history.replaceState(null, "", "/?project=one#/review/1");
  const { result, unmount } = renderHook(useRoute);
  try {
    expect(result.current).toEqual({ page: "review", revision: 1 });
    act(() => {
      window.history.replaceState(null, "", "/#/project");
      window.dispatchEvent(new PopStateEvent("popstate"));
    });
    expect(result.current).toEqual({ page: "project" });
  } finally {
    unmount();
    window.history.replaceState(null, "", "/");
  }
});
