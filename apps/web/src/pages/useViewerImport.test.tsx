import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import type { ViewerImport } from "@/model/ViewerImport";
import type { ViewerBlockBook } from "@/model/ViewerBlockBook";
import { useViewerImport } from "./useViewerImport";

const submit = vi.fn(async (_project: string, _input: ViewerImport<ViewerBlockBook>) => true);
const imported = vi.fn();

function Controls({ projectId = "local", disabled = false }: { projectId?: string; disabled?: boolean }) {
  const upload = useViewerImport({
    projectId, action: "导入模块", fileLabel: "模块文件", signerLabel: "导入人", disabled,
    submit, imported,
  });
  return <>{upload.controls}{upload.alert}</>;
}

function select(text: () => Promise<string>, size = 1) {
  const file = { name: "模块.json", text, size };
  fireEvent.change(screen.getByLabelText("模块文件"), { target: { files: [file] } });
}

afterEach(() => { cleanup(); vi.clearAllMocks(); localStorage.clear(); });

it("focuses the name before choosing a file and never remembers a failed submission", async () => {
  render(<Controls />);
  const action = screen.getByRole("button", { name: "导入模块" });
  const signer = screen.getByRole("textbox", { name: "导入人" });
  fireEvent.change(signer, { target: { value: " " } });
  fireEvent.click(action);
  expect(screen.getByRole("alert")).toHaveTextContent("请填写导入人");
  expect(signer).toHaveFocus();
  fireEvent.change(signer, { target: { value: "工程师甲" } });
  expect(screen.queryByRole("alert")).not.toBeInTheDocument();
  const read = vi.fn(async () => { throw new Error("无法读取本地文件"); });
  select(read, 16 * 1024 * 1024 + 1);
  expect(await screen.findByRole("alert")).toHaveTextContent("超过 16 MiB");
  expect(read).not.toHaveBeenCalled();
  select(read);
  expect(await screen.findByRole("alert")).toHaveTextContent("无法读取本地文件");
  expect(action).toBeEnabled();
  expect(submit).not.toHaveBeenCalled();
  expect(localStorage.getItem("sop-studio.engineer")).toBeNull();
});

it("does not post a late file read after leaving the project", async () => {
  localStorage.setItem("sop-studio.engineer", "工程师甲");
  const panel = render(<Controls />);
  let resolve!: (text: string) => void;
  select(() => new Promise((done) => { resolve = done; }));
  expect(screen.getByRole("button", { name: "导入模块" })).toBeDisabled();
  panel.unmount();
  await act(async () => resolve("{}"));
  expect(submit).not.toHaveBeenCalled();
  expect(imported).not.toHaveBeenCalled();
});

it("ignores a late receipt when its controls have gone away", async () => {
  localStorage.setItem("sop-studio.engineer", "工程师甲");
  let resolve!: (result: boolean) => void;
  submit.mockImplementationOnce(() => new Promise((done) => { resolve = done; }));
  const panel = render(<Controls />);
  select(async () => "{}");
  await waitFor(() => expect(submit).toHaveBeenCalledOnce());
  panel.unmount();
  await act(async () => resolve(true));
  expect(imported).not.toHaveBeenCalled();
});

it("clears the chosen filename before reading and rechecks the project lock before POST", async () => {
  localStorage.setItem("sop-studio.engineer", "工程师甲");
  const { rerender } = render(<Controls />);
  const input = screen.getByLabelText<HTMLInputElement>("模块文件");
  const reset = vi.spyOn(input, "value", "set");
  let resolve!: (text: string) => void;
  select(() => new Promise((done) => { resolve = done; }));
  expect(reset).toHaveBeenCalledWith("");
  rerender(<Controls disabled />);
  await act(async () => resolve("{}"));
  expect(submit).not.toHaveBeenCalled();
  expect(screen.getByRole("alert")).toHaveTextContent("项目正在更新");
});

it("resets busy state and accepts new uploads when projectId changes mid-upload without remounting", async () => {
  localStorage.setItem("sop-studio.engineer", "工程师甲");
  let resolveFirst!: (result: boolean) => void;
  submit.mockImplementationOnce(() => new Promise((done) => { resolveFirst = done; }));
  const { rerender } = render(<Controls projectId="p1" />);
  select(async () => "{}");
  await waitFor(() => expect(submit).toHaveBeenCalledTimes(1));
  expect(screen.getByRole("button", { name: "导入模块" })).toBeDisabled();

  rerender(<Controls projectId="p2" />);
  expect(screen.getByRole("button", { name: "导入模块" })).toBeEnabled();
  await act(async () => resolveFirst(true));
  expect(imported).not.toHaveBeenCalled();

  select(async () => "{}");
  await waitFor(() => expect(submit).toHaveBeenCalledTimes(2));
  expect(submit).toHaveBeenLastCalledWith("p2", expect.objectContaining({ by: "工程师甲" }));
  expect(imported).toHaveBeenCalledTimes(1);
});
