import { cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, expect, it } from "vitest";
import type { FolderState } from "../model/FolderState";
import type { Project } from "../model/Project";
import { WorkspaceFiles } from "./WorkspaceFiles";

afterEach(cleanup);

const project: Project = {
  id: "work", name: "装配项目", model: "", revision: "", views: [], datums: [], substitutions: [], book: [],
  route: [
    { id: "prepare", code: "010", name: "准备原件", kind: "assembly", keyStation: false, noNewMaterial: false, state: { kind: "draft" } },
    { id: "measure", code: "020", name: "检查尺寸", kind: "inspection", keyStation: false, noNewMaterial: true, state: { kind: "readyForReview" } },
  ],
};

const folder: FolderState = {
  projectId: "work", folder: "D:/项目/装配", missing: false, truncated: false, outputDir: "输出",
  files: [
    { path: "几何/总装.step", size: 10, modified: "2026-01-01T00:00:00Z", recognized: ["step"], source: "current" },
    { path: "bom.xlsx", size: 10, modified: "2026-01-01T00:00:00Z", recognized: ["bom"], assigned: "bom", source: "changed" },
    { path: "输出/R1.xlsx", size: 10, modified: "2026-01-01T00:00:00Z", recognized: ["finishedSop"] },
    { path: "工艺路线.csv", size: 10, modified: "2026-01-01T00:00:00Z", recognized: ["route"], source: "current" },
  ],
  import: { kind: "waiting", missing: [], duplicated: [], ambiguous: [] },
};

function mount(folderState: FolderState = folder) {
  return render(<WorkspaceFiles project={project} folder={folderState} onNavigate={() => {}} />);
}

it("按路径和角色标签筛选文件并显示匹配计数，清除后恢复", () => {
  mount();
  const search = screen.getByRole("textbox", { name: "筛选文件" });
  expect(screen.getByText("bom.xlsx")).toBeVisible();
  expect(screen.queryByText("1/4")).not.toBeInTheDocument();

  fireEvent.change(search, { target: { value: "STEP" } });
  expect(screen.getByText("几何/总装.step")).toBeVisible();
  expect(screen.queryByText("bom.xlsx")).not.toBeInTheDocument();
  expect(screen.getByText("1/4")).toBeVisible();

  fireEvent.change(search, { target: { value: "工艺路线" } });
  expect(screen.getByText("工艺路线.csv")).toBeVisible();
  expect(screen.queryByText("几何/总装.step")).not.toBeInTheDocument();

  fireEvent.click(screen.getByRole("button", { name: "清除筛选" }));
  expect(search).toHaveValue("");
  expect(screen.getByText("bom.xlsx")).toBeVisible();
  expect(screen.queryByRole("button", { name: "清除筛选" })).not.toBeInTheDocument();
});

it("仅看改动切换与关键词筛选叠加过滤", () => {
  mount();
  const toggle = screen.getByRole("button", { name: "仅看改动" });
  expect(toggle).toHaveAttribute("aria-pressed", "false");

  fireEvent.click(toggle);
  expect(toggle).toHaveAttribute("aria-pressed", "true");
  expect(screen.getByText("bom.xlsx")).toBeVisible();
  expect(screen.queryByText("几何/总装.step")).not.toBeInTheDocument();
  expect(screen.getByText("1/4")).toBeVisible();

  fireEvent.change(screen.getByRole("textbox", { name: "筛选文件" }), { target: { value: "路线" } });
  expect(screen.getByText("没有匹配的文件")).toBeVisible();
  expect(screen.getByText("0/4")).toBeVisible();
});

it("没有改动文件时不显示仅看改动，工序显示状态徽章且链接名称不变", () => {
  mount({ ...folder, files: folder.files.map((file) => ({ ...file, source: "current" as const })) });
  expect(screen.queryByRole("button", { name: "仅看改动" })).not.toBeInTheDocument();

  const operations = screen.getByRole("region", { name: "工序" });
  expect(within(operations).getByRole("link", { name: "010 准备原件" })).toBeInTheDocument();
  expect(within(operations).getByRole("link", { name: "020 检查尺寸" })).toBeInTheDocument();
  expect(within(operations).getAllByText("草稿")).toHaveLength(2);
  expect(within(operations).getAllByText("待审")).toHaveLength(2);
});
