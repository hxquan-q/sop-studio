import { render, screen } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import { App } from "./App";

afterEach(() => {
  vi.unstubAllGlobals();
  window.history.replaceState(null, "", "/");
});

it("读不到夹具时显示空状态", async () => {
  window.history.replaceState(null, "", "/?demo=1");
  vi.stubGlobal("fetch", vi.fn(async () => new Response("", { status: 404 })));
  render(<App />);
  expect(await screen.findByText("未读取到项目数据")).toBeInTheDocument();
});

it("空存储先引导导入公司库", async () => {
  vi.stubGlobal("fetch", vi.fn(async (url: string) => (
    url === "/api/projects" ? Response.json([]) : new Response("", { status: 404 })
  )));
  render(<App />);
  expect(await screen.findByRole("heading", { name: "导入公司库" })).toBeInTheDocument();
});
