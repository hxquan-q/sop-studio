import { cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import type { MaterialLine } from "../model/MaterialLine";
import type { Page } from "../model/Page";
import type { Project } from "../model/Project";
import type { Reference } from "../model/Reference";
import { SentReferences } from "./SentReferences";
import { sentReferenceEvidence } from "./sentReferenceEvidence";

const p: Project = { id: "p", name: "合成样例", model: "", revision: "", book: [], views: [], datums: [], substitutions: [],
  route: [{ id: "op", code: "Q07", name: "终检", kind: "inspection", state: { kind: "draft" }, keyStation: false, noNewMaterial: false }] };
const row: MaterialLine = {
  seq: 1, partNo: "part-1", name: "盖板", role: { kind: "direct" }, qtyPage: { kind: "count", value: 1 }, occurrences: [], sources: [],
};
function sheet(id: string, sheetName: string, page: number, materials: MaterialLine[] = []): Page {
  return {
    id, sheetName, operationId: "op", layoutId: "",
    header: { product: "", operationName: "终检", operationCode: "Q07", hsf: false, esd: false, keyStation: false },
    materials, steps: [], mutualCheck: [], selfCheck: [], notes: [], technicalRequirements: [], parameters: [], tools: [],
    panels: [], callouts: [], overrides: [], signoff: {}, history: [], document: { number: "", templateNo: "", page, pages: 2 },
  };
}

const local = { project: p, projectId: p.id, pages: [sheet("first", "首页", 1), sheet("second", "Q07", 2, [row])] };
const typed: Reference[] = [
  { kind: "operation", operationId: "op" }, { kind: "page", pageId: "second" },
  { kind: "page", pageId: "deleted" }, { kind: "part", partNo: "part-1" },
  { kind: "page", pageId: "second" },
];
afterEach(() => { cleanup(); window.history.replaceState(null, "", "/"); });

it("定位区分同名工序和工作表，链接固定项目，缺失对象不跳替代页", () => {
  window.history.replaceState(null, "", "/?otherView=1");
  const nav = vi.fn();
  render(<SentReferences entries={sentReferenceEvidence(typed, { workspace: local, owner: p.id, conversationLoaded: true })} navigate={nav} />);
  const list = within(screen.getByRole("list", { name: "消息引用" }));
  expect(list.getAllByRole("listitem")).toHaveLength(4);
  const op = list.getByRole("link", { name: "定位工序 Q07 · 终检" });
  const page = list.getByRole("link", { name: "定位页面 Q07 · 工序 Q07 · 第 2 页" });
  expect(op).toHaveAttribute("href", "/?otherView=1&project=p#/operation/op");
  expect(page).toHaveAttribute("href", "/?otherView=1&project=p#/operation/op/second");
  expect(list.getByRole("link", { name: /查看零件所在页 part-1/ })).toHaveAttribute("href", "/?otherView=1&project=p#/operation/op/second");
  expect(list.getByText("deleted")).toBeVisible();
  expect(list.getByText("对象已不可定位")).toBeVisible();
  fireEvent.click(page);
  expect(nav).toHaveBeenCalledExactlyOnceWith({ projectId: p.id, destination: { page: "operation", operationId: "op", pageId: "second" }, origin: page });
  window.history.replaceState(null, "", "/?project=other");
  fireEvent.click(page);
  expect(nav).toHaveBeenCalledOnce();
});

it("所属项目未确认、孤立历史、其他项目以及多页同料号都不猜目标", () => {
  for (const [context, unavailable] of [
    [{ workspace: local, owner: p.id, conversationLoaded: false }, "项目状态未核验"],
    [{ workspace: local, conversationLoaded: true }, "未绑定项目"],
    [{ workspace: local, owner: "elsewhere", conversationLoaded: true }, "其他项目引用"],
    [{ workspace: { ...local, projectId: "elsewhere" }, owner: "elsewhere", activeProjectId: p.id, conversationLoaded: true }, "其他项目引用"],
  ] as const) {
    const entries = sentReferenceEvidence(typed, context);
    expect(entries[0]).toMatchObject({ label: "op", unavailable });
    expect(entries.some((entry) => entry.destination)).toBe(false);
  }
  expect(sentReferenceEvidence([{ kind: "part", partNo: "part-1" }], {
    workspace: { ...local, pages: [sheet("first", "首页", 1, [row]), ...local.pages.slice(1)] },
    owner: p.id, conversationLoaded: true,
  })).toEqual([{ key: '["part","part-1"]', kind: "零件", label: "part-1", unavailable: "出现于 2 张工序页，未记录具体页" }]);
});

it("长引用默认展示前两项，展开状态按消息独立，Esc 回到原展开按钮", () => {
  const items = Array.from({ length: 12 }, (_, i) => ({
    key: `p-${i}`, kind: "页面" as const, label: `工作表 ${i + 1}`, projectId: p.id,
    destination: { page: "operation" as const, operationId: "op", pageId: `p-${i}` },
  }));
  const go = vi.fn();
  const inspect = vi.fn();
  render(<><div aria-label="第一条" role="group"><SentReferences entries={items} navigate={go} onInspect={inspect} /></div>
    <div aria-label="第二条" role="group"><SentReferences entries={items} navigate={go} /></div></>);
  const first = within(screen.getByRole("group", { name: "第一条" }));
  const second = within(screen.getByRole("group", { name: "第二条" }));
  expect(first.getAllByRole("link")).toHaveLength(2);
  const opener = first.getByRole("button", { name: "查看全部 12 个引用" });
  expect(opener).toHaveAttribute("aria-expanded", "false");
  fireEvent.click(opener);
  expect(first.getAllByRole("link")).toHaveLength(12);
  expect(second.getAllByRole("link")).toHaveLength(2);
  const last = first.getByRole("link", { name: "定位页面 工作表 12" });
  last.focus();
  fireEvent.keyDown(last, { key: "Escape" });
  expect(opener).toHaveFocus();
  expect(inspect).toHaveBeenCalledOnce();
  expect(opener).toHaveAttribute("aria-expanded", "false");
  expect(first.getAllByRole("link")).toHaveLength(2);
  expect(go).not.toHaveBeenCalled();
});
