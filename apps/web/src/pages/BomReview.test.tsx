import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { TooltipProvider } from "@/components/ui/tooltip";
import type { BomLineReview } from "../model/BomLineReview";
import type { BomReviewReport } from "../model/BomReviewReport";
import type { BomReviewRequest } from "../model/BomReviewRequest";
import type { IngestRecord } from "../model/IngestRecord";
import type { Project } from "../model/Project";
import type { ViewerStatus } from "../model/ViewerStatus";
import { ProjectPage } from "./ProjectPage";

vi.mock("./operation/ModelViewer", () => ({
  CadBoundsScene: ({ occurrence, bounds }: { occurrence?: string; bounds?: { min: number[]; max: number[] } }) =>
    <div role="img" aria-label={occurrence ?? "装配模型"} data-bounds={JSON.stringify(bounds)} />,
}));

const project: Project = { id: "jig", name: "合成工装", model: "", revision: "", route: [], book: [], views: [], datums: [], substitutions: [] };
const ingest: IngestRecord = { sources: [], bom: [], bomFields: [], bomSheets: [],
  matches: { lines: [], unmatchedOccurrences: [] }, allocations: [], findings: [] };
const step = "a".repeat(64);
const reviewUrl = "/api/projects/jig/bom-reviews";

function line(bomRow: number, name: string, change: Partial<BomLineReview>): BomLineReview {
  return { bomRow, name, partNo: `P-${bomRow}`, drawingNo: null, specification: null, qtyProduct: { kind: "count", value: 2 },
    bomEvidenceSha256: String(bomRow).repeat(64).slice(0, 64), state: "notFound", candidates: [], count: 0, differences: [],
    decisions: [], expired: false, ...change };
}

const bracket = line(3, "支架", { state: "matched", count: 2,
  candidates: [{ component: "JIG-01-A", count: 2, occurrences: ["1/1", "1/2"], reason: "图号一致" }] });
const lever = line(4, "压杆", { state: "needsReview", count: 3, drawingNo: "JIG-02-A",
  candidates: [{ component: "JIG-02-D", count: 3, occurrences: ["2/1", "2/2", "2/3"], reason: "图号主体相同" }],
  differences: [{ field: "revision", bom: "A", model: "D" }, { field: "count", bom: "2", model: "3" }] });
const screw = line(5, "螺钉", { state: "needsReview", count: 2,
  candidates: [
    { component: "SCREW-M3", count: 1, occurrences: ["3/1"], reason: "名称写法相符" },
    { component: "BOLT-M3", count: 1, occurrences: ["3/2"], reason: "尺寸相符" },
  ],
  differences: [
    { field: "drawingNo", bom: null, model: "SCREW-M3" }, { field: "drawingNo", bom: null, model: "BOLT-M3" },
    { field: "contested", bom: null, model: "第 9 行" },
  ] });
const label = line(6, "铭牌", {});

function report(...rows: BomLineReview[]): BomReviewReport {
  return { stepSha256: step, rows, unassigned: [] };
}
const initial = report(bracket, lever, screw, label);

function serve({ read = () => Response.json(initial), decide, viewer }: {
  read?: () => Response;
  decide?: (row: number, body: BomReviewRequest) => Response;
  viewer?: (call: string, body: unknown) => Response;
} = {}) {
  const posted: { row: number; body: BomReviewRequest }[] = [];
  let reads = 0;
  vi.stubGlobal("fetch", vi.fn(async (url: string, init?: RequestInit) => {
    const body: unknown = init?.body ? JSON.parse(String(init.body)) : undefined;
    if (url === reviewUrl) { reads += 1; return read(); }
    if (url.startsWith(`${reviewUrl}/`) && decide) {
      const row = Number(url.slice(reviewUrl.length + 1));
      posted.push({ row, body: body as BomReviewRequest });
      return decide(row, body as BomReviewRequest);
    }
    if (url.startsWith("/api/projects/jig/viewer") && viewer) return viewer(`${init?.method ?? "GET"} ${url.slice("/api/projects/jig/".length)}`, body);
    return new Response(null, { status: 404 });
  }));
  return { posted, reads: () => reads };
}

function mount() {
  const page = (record: IngestRecord) => <TooltipProvider><ProjectPage project={project} pages={[]}
    sources={{ archived: true, ingest: record, onRelocate: () => {}, disabled: false }} /></TooltipProvider>;
  const view = render(page(ingest));
  return { reread: () => view.rerender(page({ ...ingest })) };
}

const row = (name: string) => screen.findByRole("listitem", { name });
const button = (scope: HTMLElement, name: string) => within(scope).getByRole("button", { name });

beforeEach(() => localStorage.setItem("sop-studio.engineer", "王工"));
afterEach(() => { cleanup(); vi.unstubAllGlobals(); localStorage.clear(); });

it("counts the three groups, opens on the rows to review and puts BOM and model values side by side", async () => {
  serve();
  mount();
  const item = await row("第 4 行 压杆");
  expect(screen.getByRole("radio", { name: "需复核 2" })).toBeChecked();
  const table = within(item).getByRole("table", { name: "第 4 行的差异" });
  expect(within(table).getAllByRole("row").map((line) => [...line.children].map((cell) => cell.textContent)))
    .toEqual([["项目", "BOM", "图纸"], ["版次", "A", "D"], ["件数", "2", "3"]]);
  expect(within(item).getByText("图号主体相同")).toBeVisible();
  const other = within(await row("第 5 行 螺钉")).getByRole("table");
  expect(within(other).getByRole("row", { name: "图号 未写 SCREW-M3 BOLT-M3" })).toBeVisible();
  expect(within(other).getByRole("row", { name: "同为候选 第 9 行" })).toBeVisible();
  expect(screen.queryByText("支架")).not.toBeInTheDocument();

  fireEvent.click(screen.getByRole("radio", { name: "对上 1" }));
  const matched = await row("第 3 行 支架");
  expect(within(matched).getAllByRole("button").map((item) => item.textContent)).toEqual(["看位置"]);
  expect(screen.queryByText("压杆")).not.toBeInTheDocument();
  fireEvent.click(screen.getByRole("radio", { name: "没找到 1" }));
  expect(within(await row("第 6 行 铭牌")).queryByRole("button")).not.toBeInTheDocument();
});

it("confirms every candidate of the row with its evidence, keeps the row in place and withdraws", async () => {
  const confirmed = report(bracket, { ...lever, state: "confirmed", differences: [],
    decisions: [{ verdict: "confirmed", occurrences: ["2/1", "2/2", "2/3"], by: "王工", at: "2026-01-02T03:04:00Z" }] }, screw, label);
  const { posted } = serve({ decide: (_row, body) => Response.json(body.verdict === "withdrawn" ? initial : confirmed) });
  mount();
  const confirm = button(await row("第 4 行 压杆"), "确认");
  confirm.focus();
  fireEvent.click(confirm);
  await waitFor(() => expect(screen.getByRole("radio", { name: "对上 2" })).toBeVisible());
  const settled = await row("第 4 行 压杆");
  expect(settled).toHaveFocus();
  expect(within(settled).getByText("工程师确认")).toBeVisible();
  expect(within(settled).getByText(/已确认 3 件 · 王工/)).toBeVisible();
  fireEvent.click(button(settled, "撤回"));
  await waitFor(() => expect(button(settled, "确认")).toBeVisible());
  const evidence = { stepSha256: step, bomEvidenceSha256: lever.bomEvidenceSha256, by: "王工" };
  expect(posted).toEqual([
    { row: 4, body: { verdict: "confirmed", occurrences: ["2/1", "2/2", "2/3"], ...evidence } },
    { row: 4, body: { verdict: "withdrawn", occurrences: [], ...evidence } },
  ]);
});

it("asks which candidate is meant when there are several and rejects only that one", async () => {
  const left = { ...screw, candidates: screw.candidates.slice(1), count: 1,
    decisions: [{ verdict: "rejected" as const, occurrences: ["3/1"], by: "王工", at: "2026-01-02T03:04:00Z" }] };
  const { posted } = serve({ decide: () => Response.json(report(bracket, lever, left, label)) });
  mount();
  const item = await row("第 5 行 螺钉");
  expect(button(item, "确认")).toHaveAttribute("aria-disabled", "true");
  fireEvent.click(button(item, "不是这个"));
  expect(posted).toEqual([]);
  fireEvent.click(within(item).getByRole("checkbox", { name: /SCREW-M3/ }));
  fireEvent.click(button(item, "不是这个"));
  expect(await within(item).findByText(/已排除 1 件 · 王工/)).toBeVisible();
  expect(within(item).queryByRole("checkbox")).not.toBeInTheDocument();
  expect(posted.map(({ body }) => [body.verdict, body.occurrences])).toEqual([["rejected", ["3/1"]]]);
  expect(button(item, "撤回")).toBeVisible();
});

it("lets the engineer pick single instances out of one group", async () => {
  const { posted } = serve({ decide: () => Response.json(initial) });
  mount();
  const item = await row("第 4 行 压杆");
  const whole = within(item).getByRole("checkbox", { name: /JIG-02-D/ });
  expect(whole).toBeChecked();
  fireEvent.click(button(item, "逐件选择 JIG-02-D"));
  fireEvent.click(within(item).getByRole("checkbox", { name: "2/3" }));
  expect(whole).toBePartiallyChecked();
  fireEvent.click(button(item, "确认"));
  await waitFor(() => expect(posted.map(({ body }) => [body.verdict, body.occurrences])).toEqual([["confirmed", ["2/1", "2/2"]]]));
});

it("does not submit without a reviewer name", async () => {
  localStorage.clear();
  const { posted } = serve({ decide: () => Response.json(initial) });
  mount();
  const item = await row("第 4 行 压杆");
  fireEvent.click(button(item, "确认"));
  expect(within(item).getByRole("alert")).toHaveTextContent("请填写复核人");
  expect(screen.getByRole("textbox", { name: "复核人" })).toHaveFocus();
  expect(posted).toEqual([]);
});

it("shows a refused decision on its row and rereads when the evidence changed", async () => {
  const service = serve({ decide: () => Response.json({ error: "STEP 原件或 BOM 行已改变，请重新核对后再裁定" }, { status: 409 }) });
  mount();
  const item = await row("第 4 行 压杆");
  fireEvent.click(button(item, "确认"));
  expect(await within(item).findByRole("alert")).toHaveTextContent("STEP 原件或 BOM 行已改变");
  await waitFor(() => expect(service.reads()).toBe(2));
  expect(within(item).getByRole("alert")).toBeVisible();
  expect(button(item, "确认")).not.toHaveAttribute("aria-disabled");
});

it("shows a failed read with a retry, rereads with the project and stays out of the way without a BOM", async () => {
  let answer = () => Response.json({ error: "项目存储不可用" }, { status: 500 });
  serve({ read: () => answer() });
  const { reread } = mount();
  expect(await screen.findByRole("alert")).toHaveTextContent("项目存储不可用");
  answer = () => Response.json(initial);
  fireEvent.click(screen.getByRole("button", { name: "重新读取" }));
  expect(await row("第 4 行 压杆")).toBeVisible();
  answer = () => Response.json(report(bracket, label));
  reread();
  await waitFor(() => expect(screen.getByRole("radio", { name: "需复核 0" })).toBeVisible());
  answer = () => Response.json({ error: "没有导入记录" }, { status: 404 });
  reread();
  await waitFor(() => expect(screen.queryByRole("button", { name: /BOM 复核/ })).not.toBeInTheDocument());
});

it("opens the model on request and locates the chosen candidate without deciding", async () => {
  let status: ViewerStatus = { step, model: null, session: "closed", job: null };
  const bounds = { min: [0, 0, 0], max: [1, 2, 3] };
  const asked: unknown[] = [];
  const { posted } = serve({ viewer: (call, body) => {
    if (call === "GET viewer") return Response.json(status);
    if (call === "POST viewer") {
      const job = { id: "viewer-1", projectId: "jig", state: { kind: "done" as const } };
      status = { step, model: `viewer/1/${step}.glb`, session: "ready", job };
      return Response.json(job);
    }
    asked.push(body);
    return asked.length < 3 ? Response.json(bounds) : Response.json({ error: "SolidCraft 正忙，请稍后再试" }, { status: 409 });
  } });
  mount();
  const trigger = button(await row("第 4 行 压杆"), "看候选");
  fireEvent.click(trigger);
  const dialog = await screen.findByRole("dialog", { name: "第 4 行 压杆" });
  expect(button(dialog, "实例 2/1")).toBeDisabled();
  fireEvent.click(await within(dialog).findByRole("button", { name: "打开三维模型" }));
  expect(await within(dialog).findByRole("img", { name: "2/1" })).toHaveAttribute("data-bounds", JSON.stringify(bounds));
  fireEvent.click(button(dialog, "实例 2/3"));
  expect(await within(dialog).findByRole("img", { name: "2/3" })).toBeVisible();
  fireEvent.click(button(dialog, "实例 2/2"));
  expect(await within(dialog).findByRole("alert")).toHaveTextContent("SolidCraft 正忙");
  expect(asked).toEqual(["2/1", "2/3", "2/2"].map((occurrence) => ({ step, occurrence })));
  fireEvent.click(button(dialog, "看整机"));
  expect(within(dialog).getByRole("img", { name: "装配模型" })).toBeVisible();
  expect(within(dialog).queryByRole("alert")).not.toBeInTheDocument();
  fireEvent.click(button(dialog, "关闭"));
  await waitFor(() => expect(trigger).toHaveFocus());
  expect(posted).toEqual([]);
});
