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

it("空存储直接打开文件夹建项目", async () => {
  localStorage.setItem("sop-studio.canvas-open", "1");
  const fetch = vi.fn(async (url: string, init?: RequestInit) => {
    if (url === "/api/projects") return Response.json([]);
    if (url === "/api/folders/open" && init?.method === "POST") return new Response(JSON.stringify({ error: "停在这里" }), { status: 400 });
    return new Response("", { status: 404 });
  });
  vi.stubGlobal("fetch", fetch);
  render(<App />);
  expect(await screen.findByText("还没有项目")).toBeInTheDocument();
  fireEvent.click(within(screen.getByRole("complementary", { name: "导航" })).getByText("打开文件夹"));
  expect(await screen.findByRole("heading", { name: "打开项目文件夹" })).toBeInTheDocument();
  fireEvent.change(screen.getByLabelText("文件夹"), { target: { value: "D:/项目/样品" } });
  fireEvent.click(screen.getByRole("button", { name: "打开" }));
  expect(await screen.findByText("停在这里")).toBeInTheDocument();
  expect(fetch).toHaveBeenCalledWith("/api/folders/open", expect.objectContaining({ body: JSON.stringify({ path: "D:/项目/样品" }) }));
});
