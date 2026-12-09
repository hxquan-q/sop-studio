import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import { SidebarProvider } from "@/components/ui/sidebar";
import type { Project } from "../model/Project";
import { ProjectPicker } from "./ProjectPicker";

const project: Project = {
  id: "sample", name: "合成项目", model: "", revision: "",
  views: [], datums: [], substitutions: [], book: [], route: [],
};
const next: Project = { ...project, id: "next", name: "后续项目" };

afterEach(cleanup);

it("用原菜单项操作项目，独立操作组回传同一个稳定入口", async () => {
  const onSelectProject = vi.fn();
  const onOpenFolder = vi.fn();
  const onEditProject = vi.fn();
  render(<SidebarProvider>
    <ProjectPicker projects={[project, next]} active={project} activeId={project.id}
      onSelectProject={onSelectProject} onOpenFolder={onOpenFolder} onEditProject={onEditProject} />
  </SidebarProvider>);
  const trigger = screen.getByRole("button", { name: "切换项目" });
  fireEvent.keyDown(trigger, { key: "Enter" });

  const menu = await screen.findByRole("menu");
  const options = within(menu).getByRole("group", { name: "项目" });
  expect(within(menu).getByRole("group", { name: "项目操作" })).toBeInTheDocument();
  expect(within(options).getByRole("menuitem", { name: project.name })).toHaveAttribute("aria-current", "true");
  expect(within(options).getByRole("menuitem", { name: next.name })).not.toHaveAttribute("aria-current");
  fireEvent.click(within(options).getByRole("menuitem", { name: next.name }));
  expect(onSelectProject).toHaveBeenCalledExactlyOnceWith(next.id);

  await waitFor(() => expect(screen.queryByRole("menu")).not.toBeInTheDocument());
  fireEvent.keyDown(trigger, { key: "Enter" });
  fireEvent.click(await screen.findByRole("menuitem", { name: "打开文件夹" }));
  expect(onOpenFolder).toHaveBeenCalledExactlyOnceWith(trigger);

  await waitFor(() => expect(screen.queryByRole("menu")).not.toBeInTheDocument());
  fireEvent.keyDown(trigger, { key: "Enter" });
  fireEvent.click(await screen.findByRole("menuitem", { name: "项目信息" }));
  expect(onEditProject).toHaveBeenCalledExactlyOnceWith(trigger);
});

it("空目录保留一个直接可达的打开入口", () => {
  const onOpenFolder = vi.fn();
  render(<SidebarProvider><ProjectPicker projects={[]} onOpenFolder={onOpenFolder} /></SidebarProvider>);
  const trigger = screen.getByRole("button", { name: "打开文件夹" });
  fireEvent.click(trigger);
  expect(onOpenFolder).toHaveBeenCalledExactlyOnceWith(trigger);
  expect(screen.queryByRole("menu")).not.toBeInTheDocument();
});
