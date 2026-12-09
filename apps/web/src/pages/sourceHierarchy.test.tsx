import { cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import { TooltipProvider } from "@/components/ui/tooltip";
import type { Project } from "../model/Project";
import { ProjectInfoDialog } from "../shell/ProjectInfoDialog";
import { ProjectPage } from "./ProjectPage";

const project: Project = {
  id: "synthetic", name: "工装验证甲", model: "JIG", revision: "V2", folder: "D:/合成资料/工装",
  route: [], book: [], views: [], datums: [], substitutions: [],
};

afterEach(cleanup);

it("keeps project metadata clear and exposes the original source-binding action in the empty state", () => {
  const relocate = vi.fn();
  render(<TooltipProvider><ProjectPage project={project} pages={[]}
    sources={{ archived: false, onRelocate: relocate, disabled: false }} /></TooltipProvider>);
  expect(screen.getByRole("heading", { level: 1, name: project.name })).toBeVisible();
  expect(screen.getByText("型号", { selector: "dt" })).toBeVisible();
  expect(screen.getByText("版本", { selector: "dt" })).toBeVisible();
  expect(screen.getByText("目录", { selector: "dt" })).toBeVisible();
  expect(screen.getByText(project.folder!)).toBeVisible();
  const source = within(screen.getByRole("region", { name: "受控原件" }));
  expect(source.getByText("未绑定项目文件夹")).toBeVisible();
  expect(source.getByText("绑定存放图纸、BOM 和工艺路线的目录后，即可核对项目原件。")).toBeVisible();
  const bind = source.getByRole("button", { name: "绑定文件夹" });
  expect(bind).toHaveAttribute("data-variant", "default");
  fireEvent.click(bind);
  expect(relocate).toHaveBeenCalledTimes(1);
  expect(screen.getByText("导入工艺路线后，工序会在这里显示。")).toBeVisible();
});

it("explains the scope of project settings and retains field labels and cancel", () => {
  const change = vi.fn();
  render(<ProjectInfoDialog project={project} open onOpenChange={change} onSaved={vi.fn()} />);
  const dialog = screen.getByRole("dialog", { name: "项目信息" });
  expect(dialog).toHaveAccessibleDescription("名称与型号会写入工序页页眉。修改项目信息不会移动原件。");
  expect(within(dialog).getByRole("textbox", { name: "名称" })).toHaveValue(project.name);
  expect(within(dialog).getByRole("textbox", { name: "型号" })).toHaveValue(project.model);
  expect(within(dialog).getByRole("textbox", { name: "版本" })).toHaveValue(project.revision);
  fireEvent.click(within(dialog).getByRole("button", { name: "取消" }));
  expect(change).toHaveBeenCalledExactlyOnceWith(false);
});
