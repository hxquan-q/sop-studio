import { cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import { ProjectInfoDialog } from "./ProjectInfoDialog";
import type { Project } from "../model/Project";

const project: Project = {
  id: "synthetic", name: "工装试验", model: "JIG", revision: "V1", route: [], book: [], views: [], datums: [], substitutions: [],
};

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
});

it("keeps a failed save, draft fields, and recovery controls together without truncating the reason", async () => {
  const reason = "保存失败：试验工程信息暂时未更新，请核对名称后重试。".repeat(8);
  const fetch = vi.fn(async () => Response.json({ error: reason }, { status: 422 }));
  const change = vi.fn();
  const saved = vi.fn();
  vi.stubGlobal("fetch", fetch);
  render(<ProjectInfoDialog project={project} open onOpenChange={change} onSaved={saved} />);
  const dialog = within(screen.getByRole("dialog", { name: "项目信息" }));
  const input = dialog.getByRole("textbox", { name: "名称" });
  const save = dialog.getByRole("button", { name: "保存" });
  fireEvent.change(input, { target: { value: "尚未保存的草稿" } });
  fireEvent.click(save);
  const error = await dialog.findByRole("alert");
  expect(error).toHaveTextContent(reason);
  expect(error).toHaveAttribute("tabindex", "0");
  expect(error.parentElement).toContainElement(input);
  expect(error.parentElement).not.toContainElement(save);
  expect(input).toHaveValue("尚未保存的草稿");
  expect(save).toBeEnabled();
  expect(dialog.getByRole("button", { name: "取消" })).toBeEnabled();
  expect(fetch).toHaveBeenCalledTimes(1);
  expect(saved).not.toHaveBeenCalled();
  expect(change).not.toHaveBeenCalled();
});
