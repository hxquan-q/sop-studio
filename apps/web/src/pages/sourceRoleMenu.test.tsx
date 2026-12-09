import { cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import type { FolderFile } from "../model/FolderFile";
import type { FolderState } from "../model/FolderState";
import { useSourceIntake } from "../shell/useSourceIntake";
import type { FolderView } from "../shell/useFolder";
import { SourceInventory } from "./SourceInventory";

const file: FolderFile = {
  path: "工艺说明.csv", recognized: ["route"], assigned: "bom", size: 16,
  modified: "2026-01-01T00:00:00Z",
};
function Fixture({ files = [file], assign, locked = false }: {
  files?: FolderFile[]; assign: FolderView["assign"]; locked?: boolean;
}) {
  const state: FolderState = {
    projectId: "fixture", folder: "D:/合成/原件", missing: false, truncated: false, outputDir: "输出",
    files, import: { kind: "waiting", missing: ["step"], duplicated: [], ambiguous: [] },
  };
  const intake = useSourceIntake(async () => {});
  return <SourceInventory state={state} locked={locked} feedback={() => null} queue={() => null}
    folder={{ state, intake, error: "", actionError: "", busy: locked, scanning: false,
      reload: () => {}, assign, importNow: () => {}, omitReference: async () => {} }} />;
}

afterEach(cleanup);

function openRoleMenu() {
  const trigger = screen.getByRole("button", { name: "指定 工艺说明.csv 的用途" });
  trigger.focus();
  fireEvent.keyDown(trigger, { key: "Enter" });
  return screen.getByRole("menu");
}

it("单选菜单暴露当前有效用途，清除手动指认独立于角色选择", () => {
  const assign = vi.fn();
  render(<Fixture assign={assign} />);
  fireEvent.click(screen.getByRole("button", { name: /^项目文件/ }));
  expect(screen.getByRole("button", { name: "指定 工艺说明.csv 的用途" }))
    .toHaveAccessibleDescription("当前用途：生产 BOM（手动指认）");
  const menu = openRoleMenu();
  expect(within(menu).getByRole("menuitemradio", { name: "生产 BOM", checked: true })).toBeVisible();
  expect(within(menu).getByRole("menuitemradio", { name: "工艺路线", checked: false })).toBeVisible();
  fireEvent.click(within(menu).getByRole("menuitem", { name: "清除手动指认" }));
  expect(assign).toHaveBeenCalledExactlyOnceWith("工艺说明.csv", null);
});

it("自动识别的有效用途也可辨认，锁定时不打开菜单或写入", () => {
  const assign = vi.fn();
  const files = [{ ...file, assigned: undefined }];
  const view = render(<Fixture files={files} assign={assign} />);
  fireEvent.click(screen.getByRole("button", { name: /^项目文件/ }));
  const menu = openRoleMenu();
  expect(within(menu).getByRole("menuitemradio", { name: "工艺路线", checked: true })).toBeVisible();
  expect(within(menu).queryByRole("menuitem", { name: "清除手动指认" })).not.toBeInTheDocument();
  view.rerender(<Fixture files={files} assign={assign} locked />);
  const trigger = screen.getByRole("button", { name: "指定 工艺说明.csv 的用途" });
  expect(trigger).toHaveAttribute("aria-disabled", "true");
  trigger.focus();
  fireEvent.keyDown(trigger, { key: "Enter" });
  expect(screen.queryByRole("menu")).not.toBeInTheDocument();
  expect(trigger).toHaveFocus();
  expect(assign).not.toHaveBeenCalled();
});


it("保存后该行离开当前类别时，将丢失的焦点恢复到搜索框", () => {
  const assign = vi.fn();
  const view = render(<Fixture assign={assign} />);
  fireEvent.click(screen.getByRole("button", { name: "查看原件：生产 BOM" }));
  const menu = openRoleMenu();
  fireEvent.click(within(menu).getByRole("menuitemradio", { name: "工艺路线" }));
  expect(assign).toHaveBeenCalledExactlyOnceWith("工艺说明.csv", "route");
  screen.getByRole("button", { name: "指定 工艺说明.csv 的用途" }).focus();
  view.rerender(<Fixture assign={assign} files={[{ ...file, assigned: "route" }]} />);
  expect(screen.getByText("没有匹配的文件")).toBeVisible();
  expect(screen.getByRole("textbox", { name: "按文件名或路径查找" })).toHaveFocus();
});
