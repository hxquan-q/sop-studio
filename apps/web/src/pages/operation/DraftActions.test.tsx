import { act, cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import { DraftActions } from "./DraftActions";

const props = {
  projectId: "demo", pageId: "page-next", operationCode: "A05", sheetName: "合成工序续页", count: 1,
  compare: false, setCompare: vi.fn(),
};
const endpoint = "/api/projects/demo/pages/page-next/drafts/revert";
const rememberedKey = "sop-studio.engineer";

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
  localStorage.clear();
});

it("已记名时先确认具体工作表，取消不发请求；仅明确撤回才写本页", async () => {
  localStorage.setItem(rememberedKey, "合成工程师");
  const fetch = vi.fn(async () => Response.json([]));
  const done = vi.fn();
  vi.stubGlobal("fetch", fetch);
  render(<DraftActions {...props} done={done} />);
  const trigger = screen.getByRole("button", { name: "撤回本页" });

  fireEvent.click(trigger);
  expect(fetch).not.toHaveBeenCalled();
  const first = screen.getByRole("alertdialog", { name: "撤回本页草稿？" });
  expect(first).toHaveTextContent("A05");
  expect(first).toHaveTextContent("合成工序续页");
  expect(within(first).getByText("本页待确认草稿", { selector: "dd" })).toBeVisible();
  expect(within(first).getByText("其他工作表、已确认内容", { selector: "dd" })).toBeVisible();
  fireEvent.click(within(first).getByRole("button", { name: "取消" }));
  expect(screen.queryByRole("alertdialog")).not.toBeInTheDocument();
  expect(fetch).not.toHaveBeenCalled();

  fireEvent.click(trigger);
  const second = screen.getByRole("alertdialog", { name: "撤回本页草稿？" });
  await act(async () => { fireEvent.click(within(second).getByRole("button", { name: "撤回本页草稿" })); });
  expect(fetch).toHaveBeenCalledTimes(1);
  expect(fetch).toHaveBeenCalledWith(endpoint, expect.objectContaining({
    method: "POST", body: JSON.stringify({ by: "合成工程师" }),
  }));
  expect(done).toHaveBeenCalledOnce();
});

it("未记名时仍需输入姓名，服务端拒绝时保留工作表范围和可重试原因", async () => {
  const fetch = vi.fn(async () => Response.json({ error: "本页草稿已变化，请重新查看" }, { status: 409 }));
  const done = vi.fn();
  vi.stubGlobal("fetch", fetch);
  render(<DraftActions {...props} done={done} />);
  fireEvent.click(screen.getByRole("button", { name: "撤回本页" }));
  const dialog = screen.getByRole("alertdialog", { name: "撤回本页草稿？" });
  const submit = within(dialog).getByRole("button", { name: "撤回本页草稿" });

  expect(submit).toBeDisabled();
  expect(fetch).not.toHaveBeenCalled();
  fireEvent.change(within(dialog).getByRole("textbox", { name: "撤回人姓名" }), { target: { value: "待核工程师" } });
  await act(async () => { fireEvent.click(submit); });
  expect(within(dialog).getByRole("alert")).toHaveTextContent("本页草稿已变化，请重新查看");
  expect(dialog).toHaveTextContent("合成工序续页");
  expect(screen.getByRole("alertdialog")).toBe(dialog);
  expect(done).not.toHaveBeenCalled();
});

it("确认草稿继续沿用原有项目、页和署名", async () => {
  localStorage.setItem(rememberedKey, "合成工程师");
  const fetch = vi.fn(async () => Response.json([]));
  const done = vi.fn();
  vi.stubGlobal("fetch", fetch);
  render(<DraftActions {...props} done={done} />);
  fireEvent.click(screen.getByRole("button", { name: "确认草稿" }));
  expect(fetch).not.toHaveBeenCalled();
  const dialog = screen.getByRole("alertdialog", { name: "确认草稿" });
  expect(within(dialog).getByRole("textbox", { name: "确认人姓名" })).toHaveValue("合成工程师");
  expect(dialog).toHaveAccessibleDescription("合成工序续页 · 1 项草稿");
  await act(async () => { fireEvent.click(within(dialog).getByRole("button", { name: "确认草稿" })); });
  expect(fetch).toHaveBeenCalledTimes(1);
  expect(fetch).toHaveBeenCalledWith("/api/projects/demo/pages/page-next/drafts/confirm", expect.objectContaining({
    method: "POST", body: JSON.stringify({ by: "合成工程师" }),
  }));
  expect(done).toHaveBeenCalledOnce();
});
