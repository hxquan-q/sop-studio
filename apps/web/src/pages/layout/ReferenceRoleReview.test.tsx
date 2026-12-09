import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import { TooltipProvider } from "@/components/ui/tooltip";
import type { EditReferenceRole } from "@/model/EditReferenceRole";
import type { RegisterReferenceRole } from "@/model/RegisterReferenceRole";
import type { ReferenceRoleCatalog } from "@/model/ReferenceRoleCatalog";
import type { ReferenceRoleDecision } from "@/model/ReferenceRoleDecision";
import type { ReferenceRoleSheet } from "@/model/ReferenceRoleSheet";
import type { SheetKind } from "@/model/SheetKind";
import type { WorkbookSheetIdentity } from "@/model/WorkbookSheetIdentity";
import { eligibleParents } from "./referenceRoleModel";
import { ReferenceRoleReview } from "./ReferenceRoleReview";

const sha = "a".repeat(64);
const alternate = "b".repeat(64);
const now = "2026-01-01T00:00:00Z";
const names = ["无标签样页", "合成续页", "原书封面", "已确认工序", "隐藏工序", "原书自述工序", "维修流程"] as const;
const id = (sheetIndex: number, workbookSha256 = sha): WorkbookSheetIdentity => ({ sheetIndex, workbookSha256, sheetName: names[sheetIndex]! });
const decision = (sheetIndex: number, kind?: SheetKind, decisionId = 1, parentSheet?: WorkbookSheetIdentity): ReferenceRoleDecision => ({
  decisionId, identity: id(sheetIndex), sheetKind: kind, by: "合成人审员", at: now, parentSheet,
});
const original = (overrides: Record<number, Partial<ReferenceRoleSheet>> = {}): ReferenceRoleCatalog => ({
  workbookSha256: sha,
  sheets: names.map((_name, index) => ({
    identity: id(index), hidden: index === 4,
    sourceClassification: index === 2 ? { basis: "declared", sheetKind: "cover" }
      : index === 5 ? { basis: "declared", sheetKind: "operation" }
        : index === 6 ? { basis: "declared", sheetKind: "repairFlow" }
          : { basis: "notDeclared" },
    ...(index === 3 || index === 4 || index === 6 ? { decision: decision(index, "operation", index + 10) } : {}),
    ...overrides[index],
  })),
});

function serve(initial = original(), writeFailure?: number) {
  let catalog = initial;
  const history = new Map<number, ReferenceRoleDecision[]>();
  for (const row of initial.sheets) if (row.decision) history.set(row.identity.sheetIndex, [row.decision]);
  const writes: { method: string; body: RegisterReferenceRole | EditReferenceRole }[] = [];
  const requests: string[] = [];
  vi.stubGlobal("fetch", vi.fn(async (input: string, init?: RequestInit) => {
    requests.push(input);
    const link = new URL(input, "http://fixture.local");
    const { pathname, searchParams } = link;
    const method = init?.method ?? "GET";
    if (pathname.endsWith("/reference-roles/history")) return Response.json(history.get(Number(searchParams.get("sheetIndex"))) ?? []);
    if (pathname.endsWith("/reference-sheet")) return Response.json({
      sheet: searchParams.get("sheet"), area: "A1:B2", orientation: "landscape",
      grid: { maxDigitWidthPx: 7, columnsEmu: [609600, 609600], rowsEmu: [190500, 190500] },
      cells: [{ cell: "A1", text: "只读网格" }], merges: [], shapes: [],
    });
    if (pathname.endsWith("/reference-roles") && method === "GET") return Response.json(catalog);
    if (pathname.endsWith("/reference-roles")) {
      const body: RegisterReferenceRole | EditReferenceRole = JSON.parse(String(init?.body));
      writes.push({ method, body });
      if (writeFailure) return Response.json({ error: "合成写入拒绝" }, { status: writeFailure });
      const stored: ReferenceRoleDecision = {
        decisionId: 100 + writes.length, identity: body.identity, by: body.by, at: now,
        sheetKind: "change" in body ? body.change.kind === "set" ? body.change.sheetKind : undefined : body.sheetKind,
        parentSheet: "change" in body && body.change.kind === "set" ? body.change.parentSheet : undefined,
      };
      history.set(stored.identity.sheetIndex, [...(history.get(stored.identity.sheetIndex) ?? []), stored]);
      catalog = { ...catalog, sheets: catalog.sheets.map((row) =>
        row.identity.sheetIndex === stored.identity.sheetIndex ? { ...row, decision: stored } : row) };
      return Response.json(stored, { status: method === "POST" ? 201 : 200 });
    }
    return new Response(null, { status: 404 });
  }));
  return { requests, writes, changeCatalog: (next: ReferenceRoleCatalog) => { catalog = next; } };
}

async function open() {
  render(<TooltipProvider><ReferenceRoleReview draftId="fixture" name="合成旧参考.xlsx" sha={sha} defaultSheet={names[0]}
    readOnly={false} disabled={false} /></TooltipProvider>);
  fireEvent.click(screen.getByRole("button", { name: "参考原件复核" }));
  return screen.findByRole("dialog", { name: "参考原件复核" });
}

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
  localStorage.clear();
});

it("reads the exact preview without changing the template and only registers explicit reviewed identity", async () => {
  const { requests, writes } = serve();
  const dialog = within(await open());
  expect(await dialog.findByText("原件未声明 · 用途未知")).toBeVisible();
  expect(await dialog.findByRole("group", { name: "工作表 无标签样页" })).toHaveTextContent("只读网格");
  expect(dialog.getByRole("link", { name: "下载只读原件" })).toHaveAttribute("href", "/api/library/drafts/fixture/reference");
  expect(requests.some((request) => new URL(request, "http://fixture.local").searchParams.get("sheet") === names[0])).toBe(true);
  fireEvent.click(dialog.getByRole("button", { name: "登记用途" }));
  expect(dialog.getByRole("combobox", { name: "人工确认的用途" })).toHaveValue("");
  expect(dialog.getByRole("combobox", { name: "人工确认的用途" })).toHaveFocus();
  expect(dialog.getByRole("button", { name: "确认登记" })).toBeDisabled();
  fireEvent.click(dialog.getByRole("button", { name: "取消编辑" }));
  expect(writes).toEqual([]);
  expect(dialog.getByRole("button", { name: "登记用途" })).toHaveFocus();
  fireEvent.click(dialog.getByRole("button", { name: "登记用途" }));
  fireEvent.change(dialog.getByRole("combobox", { name: "人工确认的用途" }), { target: { value: "flowChart" } });
  fireEvent.change(dialog.getByRole("textbox", { name: "登记人" }), { target: { value: " 合成人审甲 " } });
  fireEvent.click(dialog.getByRole("button", { name: "确认登记" }));
  expect(await dialog.findByText("已记录本机人审用途，未写回原件。")).toBeVisible();
  expect(writes).toEqual([{ method: "POST", body: { identity: id(0), sheetKind: "flowChart", by: "合成人审甲" } }]);
  expect(await dialog.findByText("原件未声明 · 用途未知")).toBeVisible();
  fireEvent.click(dialog.getByRole("button", { name: "人审决定历史" }));
  expect(await dialog.findByRole("list", { name: "此页签的人审记录" })).toHaveTextContent("#101 · 生产流程图");
  expect(requests).toContain("/api/library/drafts/fixture/reference-roles/history?sheetIndex=0");
});

it("offers only the confirmed visible operation parent, writes present parent identity, and permits audited revocation", async () => {
  const { writes } = serve(original({ 1: { decision: decision(1, "continuation", 41) } }));
  const dialog = within(await open());
  fireEvent.change(await dialog.findByRole("combobox", { name: "原始页签" }), { target: { value: "1" } });
  expect(await dialog.findByText("尚未关联")).toBeVisible();
  await waitFor(() => expect(dialog.getByRole("button", { name: "更正用途" })).toBeEnabled());
  fireEvent.click(dialog.getByRole("button", { name: "更正用途" }));
  fireEvent.change(dialog.getByRole("combobox", { name: "人工确认的用途" }), { target: { value: "continuation" } });
  const parent = dialog.getByRole("combobox", { name: "确认关联的工序主页" });
  expect(within(parent).getAllByRole("option")).toHaveLength(2);
  expect(within(parent).getByRole("option", { name: "已确认工序 · 索引 3" })).toBeVisible();
  fireEvent.change(dialog.getByRole("textbox", { name: "登记人" }), { target: { value: "合成人审乙" } });
  expect(dialog.getByRole("button", { name: "确认更新" })).toBeDisabled();
  fireEvent.change(parent, { target: { value: "3" } });
  fireEvent.click(dialog.getByRole("button", { name: "确认更新" }));
  await waitFor(() => expect(writes[0]).toEqual({ method: "PATCH", body: {
    identity: id(1), expectedDecisionId: 41, change: { kind: "set", sheetKind: "continuation", parentSheet: id(3) }, by: "合成人审乙",
  } }));
  await waitFor(() => expect(dialog.getByRole("button", { name: "撤销用途" })).toBeEnabled());
  fireEvent.click(dialog.getByRole("button", { name: "撤销用途" }));
  expect(dialog.getByRole("textbox", { name: "登记人" })).toHaveFocus();
  fireEvent.click(dialog.getByRole("button", { name: "取消编辑" }));
  expect(dialog.getByRole("button", { name: "撤销用途" })).toHaveFocus();
  expect(writes).toHaveLength(1);
  fireEvent.click(dialog.getByRole("button", { name: "撤销用途" }));
  fireEvent.click(dialog.getByRole("button", { name: "确认撤销" }));
  await waitFor(() => expect(writes[1]).toEqual({ method: "PATCH", body: {
    identity: id(1), expectedDecisionId: 101, change: { kind: "revoke" }, by: "合成人审乙",
  } }));
  expect(await dialog.findByText("已撤销本机人审用途，历史记录保留。")).toBeVisible();
});

it("requires fresh approval after a 409 and withholds a different workbook SHA", async () => {
  const { writes, changeCatalog } = serve(original(), 409);
  const dialog = within(await open());
  await waitFor(() => expect(dialog.getByRole("button", { name: "登记用途" })).toBeEnabled());
  fireEvent.click(dialog.getByRole("button", { name: "登记用途" }));
  fireEvent.change(dialog.getByRole("combobox", { name: "人工确认的用途" }), { target: { value: "operation" } });
  fireEvent.change(dialog.getByRole("textbox", { name: "登记人" }), { target: { value: "合成人审员" } });
  fireEvent.click(dialog.getByRole("button", { name: "确认登记" }));
  expect(await dialog.findByRole("alert")).toHaveTextContent(/旧决定未继续提交/);
  const retry = dialog.getByRole("button", { name: "重新读取" });
  expect(retry).toHaveFocus();
  expect(dialog.queryByRole("button", { name: "确认登记" })).not.toBeInTheDocument();
  changeCatalog({ ...original(), workbookSha256: alternate });
  fireEvent.click(retry);
  expect(await dialog.findByRole("alert")).toHaveTextContent(/参考原件的 SHA 已变化/);
  expect(dialog.queryByRole("button", { name: "登记用途" })).not.toBeInTheDocument();
  expect(writes).toHaveLength(1);
});

it("does not treat a hidden, declared-only, or non-operation original as an eligible parent", () => {
  expect(eligibleParents(original(), id(1)).map((entry) => entry.identity)).toEqual([id(3)]);
  expect(eligibleParents(original({ 3: { decision: decision(3, undefined, 25) } }), id(1))).toEqual([]);
});
