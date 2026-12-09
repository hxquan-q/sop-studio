import { cleanup, render, screen, within } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import { OperationSheetTabs } from "./OperationSheetTabs";

const pages = [
  { id: "first", name: "首表", openComments: 0 },
  { id: "second", name: "合成终检及检查说明", openComments: 0 },
] as const;

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
});

it("reveals the selected page inside its own scroll viewport without moving the surrounding page", () => {
  vi.spyOn(Element.prototype, "getBoundingClientRect").mockImplementation(function (this: Element) {
    if (this.hasAttribute("data-operation-sheet-tab-viewport")) return new DOMRect(0, 0, 200, 28);
    if (this.getAttribute("title") === pages[1].name) return new DOMRect(408, 0, 150, 26);
    return new DOMRect(0, 0, 40, 26);
  });
  const select = vi.fn();
  render(
    <main aria-label="测试画布">
      <OperationSheetTabs items={pages} activeId="second" onSelect={select} />
    </main>,
  );
  const list = screen.getByRole("tablist", { name: "工序页签" });
  expect(within(list).getByRole("tab", { name: pages[1].name, selected: true })).toBeInTheDocument();
  const viewport = list.closest<HTMLElement>("[data-operation-sheet-tab-viewport]");
  expect(viewport?.scrollLeft).toBe(361);
  expect(screen.getByRole("main", { name: "测试画布" }).scrollLeft).toBe(0);
  expect(select).not.toHaveBeenCalled();
});
