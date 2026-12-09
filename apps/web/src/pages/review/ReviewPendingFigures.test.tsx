import { cleanup, render, screen, within } from "@testing-library/react";
import { afterEach, expect, it } from "vitest";
import { TooltipProvider } from "@/components/ui/tooltip";
import type { Finding } from "../../model/Finding";
import type { Page } from "../../model/Page";
import type { ReviewState } from "../../model/ReviewState";
import { ReviewPage } from "../ReviewPage";

const id = "synthetic-proj";
const panelId = "Panel_second_1";
const image = "media/0123456789abcdef.png";
const page: Page = {
  id: "second", sheetName: "合成续页", operationId: "fixture-op/20", layoutId: "layout",
  header: { product: "", operationCode: "20", operationName: "合成装配", hsf: false, esd: false, keyStation: false },
  document: { number: "", templateNo: "", page: 2, pages: 2 },
  materials: [], steps: [], mutualCheck: [], selfCheck: [], notes: [], technicalRequirements: [], parameters: [], tools: [],
  panels: [{ id: panelId, viewId: "view-fixture", image, rect: { x: 0, y: 0, cx: 100, cy: 100 } }],
  callouts: [], signoff: {}, history: [], overrides: [],
};
const finding: Finding = {
  id: `agent-draft:${page.id}`, severity: "blocking", pageId: page.id,
  target: { kind: "panel", id: panelId }, message: "有 Agent 草稿未确认，确认后才能署名", sources: [],
};
const missing: Finding = {
  ...finding, id: `${page.id}:panel:${panelId}`, expected: image, message: "缺少视图图片",
};
function state(findings: Finding[], ready = false): ReviewState {
  const revisions = [1, 2].map((number) => ({
    number, origin: { kind: "generated" as const }, createdAt: "2026-01-01T00:00:00Z",
    file: { path: `sop-${number}.xlsx`, sha256: "a".repeat(64), size: 20 },
  }));
  return {
    history: { subject: id, revisions, audits: [
      { revision: 1, verdict: "draft", findings: [finding] },
      { revision: 2, verdict: ready ? "pass" : "draft", findings },
    ], confirmations: [], signatures: [], diffs: [] },
    gates: [{ revision: 2, gate: ready ? "ready" : "blocked", unchecked: [] }],
  };
}
const renderPage = (findings: Finding[], { pages = [page], rev = 2, ready = false } = {}) =>
  render(<TooltipProvider><ReviewPage review={state(findings, ready)} revision={rev} pages={pages} projectId={id} /></TooltipProvider>);
afterEach(() => { cleanup(); window.history.replaceState(null, "", "/"); });

it("separates the confirmed workbook state from the pending draft's exact live worksheet and panel", () => {
  window.history.replaceState(null, "", `/?project=${id}#/review/2`);
  renderPage([finding, { ...finding, id: "agent-draft:other", pageId: "other", target: { kind: "text", section: "steps" } }]);
  const pending = within(screen.getByRole("region", { name: "待处理工序配图" }));
  expect(pending.getByText("配图草稿待确认")).toBeVisible();
  expect(pending.getByText("20 合成装配")).toBeVisible();
  expect(pending.getByText("合成续页")).toBeVisible();
  expect(pending.getByText(panelId)).toBeVisible();
  const href = new URL((pending.getByRole("link", { name: "定位当前草稿图位" }) as HTMLAnchorElement).href);
  expect(href.searchParams.get("project")).toBe(id);
  expect(href.hash).toBe(`#/operation/fixture-op%2F20/second?project=${id}&panel=${panelId}&image=media%2F0123456789abcdef.png`);
  expect(pending.queryByRole("button", { name: /确认|签署/ })).not.toBeInTheDocument();
});

it("labels missing workbook evidence separately and only locates the worksheet if the saved image differs", () => {
  renderPage([missing], { pages: [{ ...page, panels: [{ ...page.panels[0]!, image: "media/aaaaaaaaaaaaaaaa.png" }] }] });
  const pending = within(screen.getByRole("region", { name: "待处理工序配图" }));
  expect(pending.getByText("工作簿缺少配图")).toBeVisible();
  const link = pending.getByRole("link", { name: "定位工序工作表" }) as HTMLAnchorElement;
  expect(new URL(link.href).hash).toBe("#/operation/fixture-op%2F20/second");
  expect(pending.queryByRole("link", { name: "定位已保存配图" })).not.toBeInTheDocument();
});

it.each([{ rev: 1 }, { ready: true }])("does not add pending image actions for history or a ready gate", (option) => {
  renderPage([finding], option);
  expect(screen.queryByRole("region", { name: "待处理工序配图" })).not.toBeInTheDocument();
});
