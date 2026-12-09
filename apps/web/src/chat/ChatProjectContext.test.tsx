import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, expect, it } from "vitest";
import { ChatProjectContext } from "./ChatProjectContext";

const old = { id: "old", projectId: "home" };
const home = { id: "home", name: "当前工作区甲项目" };
const foreign = { ...old, id: "other", projectId: "away" };
const foreignName = "可辨认的非常长的合成项目名：末尾工程别名乙项目";
const names = new Map([[home.id, home.name], [foreign.projectId, foreignName]]);

afterEach(cleanup);

it("等到所选对话证实归属，旧对话和当前工作区都不是凭证", () => {
  const { rerender } = render(<ChatProjectContext cid={old.id} conversation={old} workspace={home} projectNames={names} />);
  expect(screen.getByRole("button", { name: `归属项目：${home.name}` })).toBeVisible();
  rerender(<ChatProjectContext cid={foreign.id} conversation={old} workspace={home} projectNames={names} />);
  expect(screen.queryByRole("button")).not.toBeInTheDocument();
  rerender(<ChatProjectContext cid={foreign.id} conversation={foreign} workspace={home} projectNames={names} />);
  const scope = screen.getByRole("button", { name: `其他项目：${foreignName}` });
  expect(scope).toHaveTextContent("其他项目");
  expect(scope).not.toHaveTextContent(home.name);
  fireEvent.click(scope);
  expect(screen.getByRole("dialog", { name: "对话项目归属" })).toHaveTextContent(foreignName);
});

it("区别未归项目、名称不可用和新对话的当前工作区", () => {
  const { rerender } = render(<ChatProjectContext cid={old.id} conversation={{ ...old, projectId: undefined }} workspace={home} projectNames={names} />);
  expect(screen.getByText("未归项目")).toBeVisible();
  expect(screen.queryByRole("button")).not.toBeInTheDocument();
  rerender(<ChatProjectContext cid={foreign.id} conversation={{ ...foreign, projectId: "forbidden-guess" }} workspace={home} projectNames={names} />);
  expect(screen.getByText("归属项目暂不可用")).toBeVisible();
  expect(screen.queryByText("forbidden-guess")).not.toBeInTheDocument();
  rerender(<ChatProjectContext workspace={home} projectNames={names} />);
  expect(screen.getByRole("button", { name: `当前项目：${home.name}` })).toBeVisible();
});
