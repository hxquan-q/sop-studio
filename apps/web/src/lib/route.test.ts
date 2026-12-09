import { describe, expect, it } from "vitest";
import { parseRoute, routeHref, type Route } from "./route";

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

it("同一道工序的明确续页可用链接来回传递，旧工序链接仍兼容", () => {
  const exact = { page: "operation", operationId: "装配/A", pageId: "续页 2/下" } as const;
  expect(parseRoute(routeHref(exact))).toEqual(exact);
  expect(routeHref({ page: "operation", operationId: "op" })).toBe("#/operation/op");
  expect(parseRoute("#/operation/op")).toEqual({ page: "operation", operationId: "op" });
});
