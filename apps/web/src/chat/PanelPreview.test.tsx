import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import type { Page } from "../model/Page";
import type { PageWrite } from "../model/PageWrite";
import type { Workspace } from "./labels";
import { PanelPreview, panelArtifacts, panelPreviews } from "./PanelPreview";

const image = "media/0123456789abcdef.png";
const first = { id: "a", viewId: "a", image: "media/fedcba9876543210.png", rect: { x: 0, y: 0, cx: 2, cy: 1 } };
const page: Page = {
  id: "page-b", operationId: "op", layoutId: "layout", sheetName: "合成装配续页",
  header: { product: "", operationCode: "010", operationName: "装配", hsf: false, esd: false, keyStation: false },
  document: { number: "", templateNo: "", page: 2, pages: 2 },
  materials: [], steps: [], notes: [], mutualCheck: [], selfCheck: [], technicalRequirements: [], parameters: [], tools: [], overrides: [],
  panels: [first, { ...first, id: "panel-b", viewId: "panel-b", image }], signoff: {}, callouts: [], history: [],
};
const ws: Workspace = { projectId: "p", project: { id: "p", name: "合成工程", model: "", revision: "", views: [], datums: [], substitutions: [], book: [], route: [] }, pages: [page] };
const write: PageWrite = {
  id: "w", projectId: "p", pageId: page.id, turnId: "turn", actor: { kind: "agent", model: { providerId: "local", model: "model" } },
  target: { kind: "panel", id: "panel-b" }, before: "", after: image, rationale: "合成配图", sources: [], baseVersion: 1,
  at: "2026-01-01T00:00:00Z", state: { kind: "draft" },
};

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
});

it("同一可见对话项目、轮次、续页、图位和当前图片都核对，重复写入不创建多个入口", () => {
  expect(panelPreviews(ws, "p", "turn", [write, write])).toEqual([{
    id: "panel-b", pageId: page.id, projectId: "p", sheet: "合成装配续页", slot: 2, image,
  }]);
  expect(panelPreviews(ws, "other", "turn", [write])).toEqual([]);
  expect(panelPreviews(ws, undefined, "turn", [write])).toEqual([]);
  expect(panelPreviews(ws, "p", "new-turn", [write])).toEqual([]);
  expect(panelPreviews(ws, "p", "turn", [{ ...write, pageId: "old" }, { ...write, projectId: "other" },
    { ...write, target: { kind: "panel", id: "a" } },
    { ...write, after: first.image }, { ...write, state: { kind: "reverted", by: "合成", at: write.at } },
  ])).toEqual([]);
  const unsafe = `../${image}`;
  const mesh = { ...page, panels: page.panels.map((panel) => ({ ...panel, image: unsafe })) };
  expect(panelPreviews({ ...ws, pages: [mesh] }, "p", "turn", [{ ...write, after: unsafe }])).toEqual([]);
});

it("只在工程师显式打开时加载同项目图片，失败不显示原始路径", () => {
  const entry = panelPreviews(ws, "p", "turn", [write])[0]!;
  const { container } = render(<PanelPreview entry={entry} />);
  expect(container.querySelector("img")).toBeNull();
  fireEvent.click(screen.getByRole("button", { name: /预览.*图位 2.*panel-b/ }));
  expect(screen.getByRole("dialog", { name: "预览工序配图" })).toBeVisible();
  const graphic = document.querySelector("img");
  expect(graphic).toHaveAttribute("src", `/api/projects/p/files/${image}`);
  fireEvent.error(graphic!);
  expect(screen.getByText("图片暂不可用")).toBeVisible();
  expect(document.querySelector("img")).toBeNull();
  expect(screen.queryByText(image)).not.toBeInTheDocument();
});

it("图片校验加载成功后只下载当前预览的字节，不用替代路径", () => {
  const entry = panelPreviews(ws, "p", "turn", [write])[0]!;
  render(<PanelPreview entry={entry} />);
  fireEvent.click(screen.getByRole("button", { name: /预览.*panel-b/ }));
  expect(screen.queryByRole("link", { name: "下载 PNG" })).not.toBeInTheDocument();
  const imageElement = document.querySelector("img")!;
  fireEvent.load(imageElement);
  const download = screen.getByRole("link", { name: "下载 PNG" });
  expect(download).toHaveAttribute("href", imageElement.getAttribute("src"));
  expect(download).toHaveAttribute("download", "panel-b.png");
  fireEvent.error(imageElement);
  expect(screen.queryByRole("link", { name: "下载 PNG" })).not.toBeInTheDocument();
});

it("下载请求失败保留已打开的图片、可重试的原入口和返回动作", async () => {
  const entry = panelPreviews(ws, "p", "turn", [write])[0]!;
  const fetch = vi.fn(async () => new Response("合成权限拒绝", { status: 403 }));
  vi.stubGlobal("fetch", fetch);
  render(<PanelPreview entry={entry} />);
  fireEvent.click(screen.getByRole("button", { name: /预览.*panel-b/ }));
  const graphic = document.querySelector("img")!;
  fireEvent.load(graphic);
  fireEvent.click(screen.getByRole("link", { name: "下载 PNG" }));

  expect(await screen.findByRole("alert")).toHaveTextContent("图片下载失败");
  expect(graphic).toBeVisible();
  expect(screen.getByRole("button", { name: "返回对话" })).toBeVisible();
  expect(screen.getByRole("link", { name: "重试下载 PNG" })).toHaveAttribute("href", graphic.getAttribute("src"));
  expect(fetch).toHaveBeenCalledExactlyOnceWith(graphic.getAttribute("src"), expect.objectContaining({
    signal: expect.any(AbortSignal), cache: "no-store",
  }));
});

it("精确已知的历史图位只保留来源，不向预览传递已替换图片的 URL", () => {
  const updated = { ...page, panels: page.panels.map((panel) =>
    panel.id === "panel-b" ? { ...panel, image: "media/aaaaaaaaaaaaaaaa.png" } : panel) };
  const now = { ...ws, pages: [updated] };
  const next = { ...write, after: "media/aaaaaaaaaaaaaaaa.png" };
  expect(panelArtifacts(now, "p", "turn", [write])).toEqual([{
    kind: "historical", entry: { id: "panel-b", pageId: page.id, projectId: "p", sheet: page.sheetName, slot: 2 },
  }]);
  expect(panelPreviews(now, "p", "turn", [write])).toEqual([]);
  expect(panelArtifacts(now, "p", "turn", [next, write])).toEqual([{
    kind: "current", entry: { id: "panel-b", pageId: page.id, projectId: "p", sheet: page.sheetName, slot: 2, image: next.after },
  }]);
  expect(panelArtifacts(now, "other", "turn", [write])).toEqual([]);
  expect(panelArtifacts({ ...ws, pages: [{ ...page, panels: page.panels.slice(0, 1) }] }, "p", "turn", [write])).toEqual([]);
});

it("图位按钮的名称保留可见文案，预览继续标明真实项目和工位", () => {
  const entry = panelPreviews(ws, "p", "turn", [write])[0]!;
  render(<PanelPreview entry={entry} project={ws.project.name} operation="010 装配" />);
  const trigger = screen.getByRole("button", { name: "预览当前图位 2 · 合成工程 · 010 装配 · 合成装配续页 · panel-b" });
  expect(trigger).toHaveTextContent("预览当前图位 2");
  fireEvent.click(trigger);
  expect(screen.getByRole("dialog", { name: "预览工序配图" }))
    .toHaveAccessibleDescription("当前配图 · 合成工程 · 010 装配 · 合成装配续页 · 图位 2 · panel-b");
});
