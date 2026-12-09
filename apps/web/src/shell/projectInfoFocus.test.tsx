import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import { App } from "../App";
import type { Project } from "../model/Project";

const project: Project = {
  id: "synthetic", name: "工装试验", model: "JIG", revision: "V1", route: [], book: [], views: [], datums: [], substitutions: [],
};

function serve() {
  let current = project;
  const fetch = vi.fn(async (url: string, request?: RequestInit) => {
    if (url === "/api/projects") return Response.json([current]);
    if (url.startsWith("/api/render?")) return Response.json({ available: false });
    if (url === "/api/projects/synthetic") {
      if (request?.method === "PATCH") current = { ...current, ...JSON.parse(String(request.body)) };
      return Response.json(current);
    }
    if (url === "/api/projects/synthetic/pages" || url === "/api/projects/synthetic/comments") return Response.json([]);
    if (url === "/api/projects/synthetic/review") return Response.json({
      history: { subject: current.id, revisions: [], diffs: [], audits: [], confirmations: [], signatures: [] }, gates: [],
    });
    return new Response(null, { status: 404 });
  });
  vi.stubGlobal("fetch", fetch);
  return fetch;
}

afterEach(() => {
  cleanup();
  localStorage.clear();
  window.history.replaceState(null, "", "/");
  vi.unstubAllGlobals();
});

async function openInfo(trigger: HTMLElement) {
  trigger.focus();
  fireEvent.keyDown(trigger, { key: "Enter" });
  fireEvent.click(within(await screen.findByRole("menu")).getByRole("menuitem", { name: "项目信息" }));
  return within(await screen.findByRole("dialog", { name: "项目信息" }));
}

it("hands focus from the project menu to its info dialog and back on Escape and Cancel", async () => {
  const fetch = serve();
  render(<App />);
  await screen.findByRole("heading", { name: project.name });
  const trigger = screen.getByRole("button", { name: "切换项目" });
  const first = await openInfo(trigger);
  const name = first.getByRole("textbox", { name: "名称" });
  await waitFor(() => expect(name).toHaveFocus());
  fireEvent.change(name, { target: { value: "仅作草稿" } });
  fireEvent.keyDown(name, { key: "Escape" });
  await waitFor(() => expect(trigger).toHaveFocus());

  const second = await openInfo(trigger);
  expect(second.getByRole("textbox", { name: "名称" })).toHaveValue(project.name);
  fireEvent.click(second.getByRole("button", { name: "取消" }));
  await waitFor(() => expect(trigger).toHaveFocus());
  expect(fetch.mock.calls.filter(([, request]) => request?.method === "PATCH")).toHaveLength(0);

  fireEvent.keyDown(trigger, { key: "Enter" });
  const menu = await screen.findByRole("menu");
  fireEvent.keyDown(within(menu).getByRole("menuitem", { name: "项目信息" }), { key: "Escape" });
  await waitFor(() => expect(trigger).toHaveFocus());
  expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
});

it("restores the same invoker after saving current project information", async () => {
  const fetch = serve();
  render(<App />);
  await screen.findByRole("heading", { name: project.name });
  const trigger = screen.getByRole("button", { name: "切换项目" });
  const info = await openInfo(trigger);
  fireEvent.change(info.getByRole("textbox", { name: "名称" }), { target: { value: "更新后的工装试验" } });
  fireEvent.click(info.getByRole("button", { name: "保存" }));
  expect(await screen.findByRole("heading", { name: "更新后的工装试验" })).toBeVisible();
  await waitFor(() => expect(trigger).toHaveFocus());
  expect(fetch.mock.calls.filter(([, request]) => request?.method === "PATCH")).toHaveLength(1);
});
