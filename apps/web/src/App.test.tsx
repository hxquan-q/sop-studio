import { fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import { App } from "./App";

afterEach(() => {
  vi.unstubAllGlobals();
  localStorage.clear();
  window.history.replaceState(null, "", "/");
});

it("读不到夹具时显示空状态", async () => {
  window.history.replaceState(null, "", "/?demo=1");
  vi.stubGlobal("fetch", vi.fn(async () => new Response("", { status: 404 })));
  render(<App />);
  expect(await screen.findByText("未读取到项目数据")).toBeInTheDocument();
});

it("空存储不用先导入公司库就能新建项目", async () => {
  localStorage.setItem("sop-studio.canvas-open", "1");
  vi.stubGlobal("fetch", vi.fn(async (url: string) => (
    url === "/api/projects" ? Response.json([]) : new Response("", { status: 404 })
  )));
  render(<App />);
  expect(await screen.findByText("还没有项目")).toBeInTheDocument();
  expect(screen.queryByText("导入公司库")).not.toBeInTheDocument();
  fireEvent.click(within(screen.getByRole("complementary", { name: "导航" })).getByText("新建项目"));
  expect(await screen.findByRole("heading", { name: "新建项目" })).toBeInTheDocument();
});
