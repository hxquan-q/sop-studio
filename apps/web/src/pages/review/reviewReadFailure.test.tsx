import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import { App } from "../../App";
import type { Project } from "../../model/Project";
import type { ReviewState } from "../../model/ReviewState";
import { signOrder } from "./archiveSignatures";

const project: Project = { id: "review-qa", name: "合成复审", model: "", revision: "", book: [], route: [], views: [], substitutions: [], datums: [] };
const when = "2026-01-01T08:00:00Z";
const revisions: ReviewState["history"]["revisions"] = [1, 2, 3].map((number) => ({
  number, ...(number > 1 ? { parent: number - 1 } : {}), createdAt: when,
  origin: { kind: "generated" }, file: { path: `archive/${number}.xlsx`, sha256: String(number).repeat(64), size: 9 },
}));
const review: ReviewState = { history: { subject: "工序工作簿", revisions, audits: [], diffs: [{ from: 1, to: 2, changes: [] }],
  confirmations: [], signatures: signOrder.map((role) => ({ revision: 1, role, name: "合成核验", signedAt: when, sha256: revisions[0]!.file.sha256 })),
}, gates: [] };
const api = `/api/projects/${project.id}`;
const diagnostic = "合成诊断详情。\n".repeat(45) + "末行还在";

function serve(first: () => Response | Promise<Response>, pagesError = false) {
  let current = first;
  const reads: string[] = [];
  const mutations: string[] = [];
  vi.stubGlobal("fetch", vi.fn(async (url: string, init?: RequestInit) => {
    if (init?.method && init.method !== "GET") mutations.push(`${init.method} ${url}`);
    if (url === "/api/projects") return Response.json([project]);
    if (url === api) return Response.json(project);
    if (url === api + "/review") { reads.push(url); return current(); }
    if (url === api + "/pages" && pagesError) return Response.json({ error: "另一个接口读取失败" }, { status: 403 });
    if (url === api + "/pages" || url === api + "/comments") return Response.json([]);
    if (url.startsWith("/api/render?")) return Response.json({ available: false });
    return new Response(null, { status: 404 });
  }));
  return { reads, mutations, respondWith(next: typeof first) { current = next; } };
}

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
  localStorage.clear();
  window.history.replaceState(null, "", "/");
});

function open(number: number) {
  window.history.replaceState(null, "", `/?project=${project.id}#/review/${number}`);
  return render(<App />);
}

it("keeps the requested R2, distinguishes 503/403/old API, and restores keyboard focus after the exact read", async () => {
  const stub = serve(() => Response.json({ error: diagnostic }, { status: 503 }));
  open(2);
  const title = await screen.findByRole("heading", { name: "工作簿与复审" });
  expect(title).toBeVisible();
  expect(screen.getByText("R2 · 请求查看的修订")).toBeVisible();
  expect(screen.queryByText("与上一修订无差异")).toBeNull();
  expect(screen.queryByText("归档已签齐")).toBeNull();
  const details = screen.getByRole("button", { name: "查看读取详情" });
  expect(details).toHaveAttribute("aria-expanded", "false");
  fireEvent.click(details);
  expect(screen.getByText(/末行还在/)).toBeVisible();

  const button = screen.getByRole("button", { name: "重新读取复审" });
  let finish!: (response: Response) => void;
  stub.respondWith(() => new Promise((resolve) => { finish = resolve; }));
  button.focus();
  fireEvent.click(button);
  expect(button).toHaveFocus();
  expect(button).toHaveAttribute("aria-disabled", "true");
  await waitFor(() => expect(stub.reads).toHaveLength(2));
  fireEvent.click(button);
  expect(stub.reads).toHaveLength(2);
  await act(async () => finish(Response.json({ error: "无法读取" }, { status: 403 })));
  expect(await screen.findByText("当前请求无权读取复审记录")).toBeVisible();
  expect(button).toHaveFocus();
  expect(screen.queryByRole("link", { name: "下载 XLSX" })).toBeNull();

  stub.respondWith(() => Response.json({ error: "没有这个接口" }, { status: 404 }));
  fireEvent.click(button);
  expect(await screen.findByText("服务没有返回复审记录")).toBeVisible();
  expect(screen.queryByText("无对比记录")).toBeNull();

  stub.respondWith(() => Response.json(review));
  fireEvent.click(button);
  const restored = await screen.findByRole("region", { name: "当前修订 R2" });
  expect(within(restored).getByRole("link", { name: "下载 XLSX" })).toHaveAttribute("href", api + "/revisions/2/file");
  expect(screen.getByText("与上一修订无差异")).toBeVisible();
  const heading = screen.getByRole("heading", { name: "工作簿与复审" });
  expect(heading.contains(document.activeElement)).toBe(true);
  expect(window.location.hash).toBe("#/review/2");
  expect(stub.mutations).toEqual([]);
});

it("does not attribute an independent project data error to the review endpoint", async () => {
  serve(() => Response.json(review), true);
  open(1);
  expect(await screen.findByText("复审所需资料读取失败")).toBeVisible();
  expect(screen.queryByText("当前请求无权读取复审记录")).toBeNull();
  expect(screen.queryByText("归档已签齐")).toBeNull();
  expect(screen.queryByRole("button", { name: /签署 ·/ })).toBeNull();
});
