import { cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import type { Page } from "../model/Page";
import type { Project } from "../model/Project";
import { DraftReferences } from "./DraftReferences";
import { mentionItems, mentionReferences, referenceKey } from "./labels";

afterEach(cleanup);

it("同名工序和工作表仍有独立的对象类型和标识，移除只针对所按的引用", () => {
  const project: Project = {
    id: "p", name: "样例项目", model: "", revision: "", views: [], datums: [], substitutions: [], book: [],
    route: [{ id: "op", code: "Q07", name: "终检", kind: "inspection", state: { kind: "draft" }, keyStation: false, noNewMaterial: false }],
  };
  const page: Page = {
    id: "sheet", operationId: "op", sheetName: "Q07", layoutId: "l",
    header: { product: "", operationCode: "Q07", operationName: "终检", hsf: false, esd: false, keyStation: false },
    materials: [], steps: [], mutualCheck: [], selfCheck: [], notes: [], technicalRequirements: [], parameters: [],
    tools: [], panels: [], callouts: [], overrides: [], signoff: {}, history: [],
    document: { number: "", templateNo: "", page: 1, pages: 1 },
  };
  const refs = mentionItems({ projectId: project.id, project, pages: [page] });
  const remove = vi.fn();
  const removeFocus = vi.fn();
  render(<DraftReferences references={refs} focus="工序编审 · Q07" remove={remove} removeFocus={removeFocus} />);
  const list = within(screen.getByRole("list", { name: "项目引用" }));
  expect(list.getAllByRole("listitem")).toHaveLength(3);
  fireEvent.click(list.getByRole("button", { name: "移除引用：页面 · Q07 · 工序 Q07 · 第 1 页" }));
  expect(remove).toHaveBeenCalledExactlyOnceWith("page:sheet");
  expect(removeFocus).not.toHaveBeenCalled();
  fireEvent.click(list.getByRole("button", { name: "去掉焦点" }));
  expect(removeFocus).toHaveBeenCalledOnce();
  expect(mentionReferences(refs.map(({ value }) => value))).toEqual([
    { kind: "operation", operationId: "op" }, { kind: "page", pageId: "sheet" },
  ]);
  expect(referenceKey({ kind: "operation", operationId: "op" })).toBe("operation:op");
});

it("没有作用中的项目时不会渲染一个虚假的引用组", () => {
  render(<DraftReferences references={[]} remove={vi.fn()} removeFocus={vi.fn()} />);
  expect(screen.queryByRole("list", { name: "项目引用" })).not.toBeInTheDocument();
});
