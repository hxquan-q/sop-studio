import { cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import { ApiError, uploadRevision } from "../../lib/api";
import { returnFailure, WorkbookReturnFeedback } from "./WorkbookReturnFeedback";

const source = { number: 7, href: "/api/projects/qa-project/revisions/7/file", stale: false };

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
});

it("keeps the returned error code with the precise existing upload path and body", async () => {
  const fetch = vi.fn(async () => Response.json({ error: "说明", code: "excelReturnNoMatchingSheets" }, { status: 400 }));
  vi.stubGlobal("fetch", fetch);
  const file = new File(["合成"], "修正后.xlsx");
  await expect(uploadRevision("项目 甲", file)).rejects.toMatchObject({ status: 400, code: "excelReturnNoMatchingSheets" });
  expect(fetch).toHaveBeenCalledOnce();
  const [url, init] = fetch.mock.calls[0] as unknown as [string, RequestInit];
  expect(url).toContain(`/api/projects/${encodeURIComponent("项目 甲")}/revisions?`);
  expect(new URL(url, "http://localhost").searchParams.get("fileName")).toBe(file.name);
  expect(init.body).toBe(file);
  expect(init.method).toBe("POST");
});

it("suggests only going to the current project's sources when there are no project pages", () => {
  render(<WorkbookReturnFeedback source={source}
    state={returnFailure("回传.xlsx", new ApiError("先导入", 400, "excelReturnNoProjectPages"))} />);
  const feedback = within(screen.getByRole("region", { name: "Excel 回传反馈" }));
  expect(feedback.getByRole("alert")).toHaveTextContent("本次回传未产生新修订");
  expect(feedback.getByRole("link", { name: "前往项目资料" })).toHaveAttribute("href", "#/project");
  expect(feedback.queryByRole("link", { name: /下载/ })).toBeNull();
});

it("uses the current project's provided latest workbook and keeps worksheet names explicit", () => {
  render(<WorkbookReturnFeedback source={source}
    state={returnFailure("其他工程.xlsx", new ApiError("不匹配", 400, "excelReturnNoMatchingSheets"))} />);
  expect(screen.getByRole("alert")).toHaveTextContent("保留原工序工作表名称");
  expect(screen.getByRole("link", { name: "下载本项目工作簿 R7" })).toHaveAttribute("href", source.href);
  expect(screen.getByText("其他工程.xlsx")).toBeVisible();
  expect(screen.queryByRole("button", { name: /签署|生成 SOP/ })).toBeNull();
});

it.each([undefined, { ...source, stale: true }])("does not recommend a guessed or known stale workbook", (available) => {
  render(<WorkbookReturnFeedback source={available} state={{ kind: "unmatched", fileName: "回传.xlsx" }} />);
  expect(screen.getByRole("link", { name: "查看当前工序" })).toHaveAttribute("href", "#/operation");
  expect(screen.queryByRole("link", { name: /下载/ })).toBeNull();
});

it("does not infer a source or claim disjoint revision results from translated legacy text or unknown status", () => {
  const legacy = new ApiError("没有找到与当前项目匹配的工序工作表。", 400);
  const { rerender } = render(<WorkbookReturnFeedback source={source} state={returnFailure("旧版.xlsx", legacy)} />);
  const feedback = within(screen.getByRole("region", { name: "Excel 回传反馈" }));
  expect(feedback.getByRole("alert")).toHaveTextContent("未能确认回传结果");
  expect(feedback.getByText(legacy.message)).toBeVisible();
  expect(feedback.queryByRole("link")).toBeNull();
  expect(feedback.queryByText(/本次回传未产生新修订/)).toBeNull();
  rerender(<WorkbookReturnFeedback source={source} state={returnFailure("旧版.xlsx",
    new ApiError("稍后再试", 500, "excelReturnNoProjectPages"))} />);
  expect(feedback.queryByRole("link", { name: "前往项目资料" })).toBeNull();
});

it("shows a compact status for the actively selected file and keeps a long untyped error in a disclosure", () => {
  const { rerender } = render(<WorkbookReturnFeedback state={{ kind: "reading", fileName: "本次.xlsx" }} />);
  expect(screen.getByRole("status")).toHaveTextContent("现有归档仍显示在下方");
  const fullDetail = ("合成详细错误".repeat(80)) + "最后一行";
  rerender(<WorkbookReturnFeedback state={{ kind: "unknown", fileName: "本次.xlsx", detail: fullDetail }} />);
  const button = screen.getByRole("button", { name: "查看服务返回" });
  expect(button).toHaveAttribute("aria-expanded", "false");
  expect(screen.queryByText(fullDetail)).toBeNull();
  fireEvent.click(button);
  expect(screen.getByText(fullDetail)).toBeVisible();
});
