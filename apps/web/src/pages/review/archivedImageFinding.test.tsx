import { cleanup, render, screen, within } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import type { AuditResult } from "../../model/AuditResult";
import type { Finding } from "../../model/Finding";
import type { Page } from "../../model/Page";
import type { Revision } from "../../model/Revision";
import { ReviewDetails } from "./ReviewDetails";

const projectId = "synthetic-review";
const revision: Revision = {
  number: 2, origin: { kind: "excelReturn", fileName: "sample.xlsx" }, createdAt: "2026-01-01T00:00:00Z",
  file: { path: "sample.xlsx", sha256: "b".repeat(64), size: 20 },
};
const id = "Panel_follow-up_1";
const expected = "0123456789abcdef";
const image = `media/${expected}.png`;
const panel = { id, image, viewId: "saved-view", rect: { x: 0, y: 0, cx: 200, cy: 100 } };
const page: Page = {
  id: "follow-up", sheetName: "合成续页", operationId: "assembly/finish", layoutId: "fixture",
  header: { product: "", operationCode: "20", operationName: "合成工序", hsf: false, esd: false, keyStation: false },
  document: { number: "", templateNo: "", page: 2, pages: 2 },
  materials: [], steps: [], mutualCheck: [], selfCheck: [], notes: [], technicalRequirements: [], parameters: [], tools: [],
  panels: [panel], callouts: [], overrides: [], signoff: {}, history: [],
};
function finding(pageId = page.id, overrides: Partial<Finding> = {}): Finding {
  return {
    id: `${pageId}:panel:${id}:image`, pageId, target: { kind: "panel", id }, severity: "review",
    message: "内嵌图片与已保存出图不同，请人工核对", expected, actual: "fedcba9876543210", sources: [], ...overrides,
  };
}
const home = `/?project=${projectId}#/review/2`;
const savedLink = () => screen.getByRole("link", { name: /查看已保存配图/ });

function view(items: Finding[], pages: Page[] = [page], isLatest = true) {
  const audit: AuditResult = { revision: revision.number, verdict: "needsReview", findings: items };
  const onConfirm = vi.fn();
  const ui = render(<ReviewDetails audit={audit} revision={revision} pages={pages} projectId={projectId} isLatest={isLatest}
    signatures={[]} confirmations={[]} comments={[]} onConfirm={onConfirm} />);
  return { ...ui, onConfirm };
}

afterEach(() => { cleanup(); window.history.replaceState(null, "", "/"); });

it("only links the current finding whose exact worksheet, panel, and archived digest all match", () => {
  window.history.replaceState(null, "", home);
  const wrongImage = { ...page, id: "different-media", panels: [{ ...panel, image: "media/aaaaaaaaaaaaaaaa.png" }] };
  const double = { ...page, id: "two-identical-panels", panels: [panel, panel] };
  const wrongKind = { ...page, id: "layout-review" };
  const { onConfirm } = view([finding(), finding(wrongImage.id), finding(double.id),
    finding(wrongKind.id, { id: `${wrongKind.id}:panel:${id}:bounds` })], [page, wrongImage, double, wrongKind]);
  const link = within(screen.getByRole("region", { name: "独立复审" })).getByRole("link", { name: /查看已保存配图/ });
  const route = new URL((link as HTMLAnchorElement).href);
  expect(route.searchParams.get("project")).toBe(projectId);
  expect(route.hash).toBe(`#/operation/assembly%2Ffinish/follow-up?project=${projectId}&panel=${id}&image=media%2F${expected}.png`);
  expect(onConfirm).not.toHaveBeenCalled();
});

it("links a figure continuation only when its worksheet scope matches the saved panel", () => {
  window.history.replaceState(null, "", home);
  const continuation = { ...panel, id: `${id}p2_0of2` };
  const findingForSheet = (sheet: number) => finding(page.id, {
    id: `${page.id}:figure-sheet:${sheet}:panel:${continuation.id}:image`,
    target: { kind: "panel", id: continuation.id },
  });
  view([findingForSheet(2), findingForSheet(3)], [{ ...page, panels: [panel, continuation] }]);
  const route = new URL((savedLink() as HTMLAnchorElement).href);
  expect(route.hash).toBe(`#/operation/assembly%2Ffinish/follow-up?project=${projectId}&panel=${continuation.id}&image=media%2F${expected}.png`);
});

it("does not send historical image findings to live CAD evidence", () => {
  view([finding()], [page], false);
  expect(screen.getByText("内嵌图片与已保存出图不同，请人工核对")).toBeVisible();
  expect(screen.queryByRole("link", { name: /查看已保存配图/ })).not.toBeInTheDocument();
});

it("restores focus only to the original link bound to that review version", () => {
  window.history.replaceState(null, "", home);
  const first = view([finding()]);
  const to = (savedLink() as HTMLAnchorElement).href;
  first.unmount();
  window.history.replaceState({ keep: "unrelated", sopReviewImageReturn: {
    projectId, revision: `${revision.number}:${revision.file.sha256}`, finding: finding().id,
    from: window.location.href, to,
  } }, "");
  view([finding()]);
  expect(savedLink()).toHaveFocus();
  expect(window.history.state).toEqual({ keep: "unrelated" });
});
