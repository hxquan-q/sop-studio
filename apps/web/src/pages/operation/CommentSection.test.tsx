import { cleanup, render, screen } from "@testing-library/react";
import { afterEach, expect, it } from "vitest";
import type { Comment } from "../../model/Comment";
import type { Page } from "../../model/Page";
import { ProjectComments } from "./CommentSection";

const workSheet = (id: string, name: string, number: number): Page => ({
  id, operationId: "assembly", sheetName: name, layoutId: "sample",
  header: { product: "合成件", operationCode: "010", operationName: "装配", hsf: false, esd: false, keyStation: false },
  document: { number: "", templateNo: "", page: number, pages: 2 },
  steps: [], materials: [], mutualCheck: [], selfCheck: [], notes: [], technicalRequirements: [],
  parameters: [], tools: [], panels: [], overrides: [], signoff: {}, callouts: [], history: [],
});
const pin = (pageId: string): Comment => ({
  id: "pin-" + pageId, projectId: "demo", pageId, target: { kind: "page" }, state: "open",
  createdAt: "2026-01-01T00:00:00Z", pageVersion: 1, thread: [],
});

afterEach(cleanup);

it("把签审批注定位到同工序的具体工作表，并保留已删除页的非链接提示", () => {
  const pages = [workSheet("main", "装配首表", 1), workSheet("continuation", "装配续页", 2)];
  render(<ProjectComments projectId="demo" pages={pages} comments={[pin("main"), pin("continuation"), pin("removed")]} />);
  expect(screen.getByRole("link", { name: "装配续页" })).toHaveAttribute("href", "#/operation/assembly/continuation");
  expect(screen.getByRole("link", { name: "装配首表" })).toHaveAttribute("href", "#/operation/assembly/main");
  expect(screen.queryByRole("link", { name: /removed/ })).not.toBeInTheDocument();
  expect(screen.getByText("页已删除")).toBeInTheDocument();
});
