import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import { App } from "../App";
import type { Project } from "../model/Project";

const alpha: Project = {
  id: "alpha", name: "工装试验甲", model: "", revision: "", route: [], book: [], views: [], datums: [], substitutions: [],
};
const beta: Project = { ...alpha, id: "beta", name: "工装试验乙" };

function serve() {
  const fetch = vi.fn(async (url: string) => {
    if (url === "/api/projects") return Response.json([alpha, beta]);
    if (url.startsWith("/api/render?")) return Response.json({ available: false });
    const [, id, endpoint] = url.match(/^\/api\/projects\/(alpha|beta)(?:\/(.*))?$/) ?? [];
    if (id) {
      if (!endpoint) return Response.json(id === "alpha" ? alpha : beta);
      if (endpoint === "pages" || endpoint === "comments") return Response.json([]);
      if (endpoint === "review") return Response.json({
        history: { subject: id, revisions: [], diffs: [], audits: [], confirmations: [], signatures: [] },
        gates: [],
      });
    }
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

it("restores focus to the new project switcher instead of the removed trigger", async () => {
  serve();
  window.history.replaceState(null, "", "/?project=alpha#project");
  render(<App />);
  await screen.findByRole("heading", { name: alpha.name });
  const previous = screen.getByRole("button", { name: "切换项目" });
  previous.focus();
  fireEvent.keyDown(previous, { key: "Enter" });
  const menu = await screen.findByRole("menu");
  const item = within(menu).getByRole("menuitem", { name: beta.name });
  fireEvent.click(item);

  expect(await screen.findByRole("heading", { name: beta.name })).toBeVisible();
  expect(previous).not.toBeInTheDocument();
  const current = screen.getByRole("button", { name: "切换项目" });
  expect(current).toHaveTextContent(beta.name);
  await waitFor(() => expect(current).toHaveFocus());
  expect(window.location.search).toBe("?project=beta");
});

it("recovers an unknown project without auto-focusing the switcher", async () => {
  serve();
  window.history.replaceState(null, "", "/?project=unknown#project");
  render(<App />);
  expect(await screen.findByText("找不到指定项目")).toBeVisible();
  expect(screen.queryByRole("button", { name: "切换项目" })).not.toBeInTheDocument();
  const open = screen.getByRole("button", { name: "打开" + alpha.name });
  open.focus();
  fireEvent.click(open);
  expect(await screen.findByRole("heading", { name: alpha.name })).toBeVisible();
  expect(screen.getByRole("button", { name: "切换项目" })).not.toHaveFocus();
});

it("disambiguates duplicate-name projects with their folder path in the switcher menu", async () => {
  const first: Project = { ...alpha, id: "dup-1", name: "同名总成", folder: "/data/line-a/assembly" };
  const second: Project = { ...alpha, id: "dup-2", name: "同名总成", folder: "/data/line-b/assembly" };
  vi.stubGlobal("fetch", vi.fn(async (url: string) => {
    if (url === "/api/projects") return Response.json([first, second]);
    if (url.startsWith("/api/render?")) return Response.json({ available: false });
    const [, id, endpoint] = url.match(/^\/api\/projects\/(dup-1|dup-2)(?:\/(.*))?$/) ?? [];
    if (id) {
      if (!endpoint) return Response.json(id === "dup-1" ? first : second);
      if (endpoint === "pages" || endpoint === "comments") return Response.json([]);
      if (endpoint === "review") return Response.json({
        history: { subject: id, revisions: [], diffs: [], audits: [], confirmations: [], signatures: [] },
        gates: [],
      });
    }
    return new Response(null, { status: 404 });
  }));
  window.history.replaceState(null, "", "/?project=dup-1#project");
  render(<App />);
  await screen.findByRole("heading", { name: first.name });
  fireEvent.keyDown(screen.getByRole("button", { name: "切换项目" }), { key: "Enter" });
  const menu = await screen.findByRole("menu");
  expect(within(menu).getByText("/data/line-a/assembly")).toBeVisible();
  expect(within(menu).getByText("/data/line-b/assembly")).toBeVisible();
});
