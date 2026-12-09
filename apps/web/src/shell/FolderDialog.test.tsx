import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { useState } from "react";
import { afterEach, expect, it, vi } from "vitest";
import { FolderDialog } from "./FolderDialog";

const storedPath = "D:/合成资料/现有";
const rejectedPath = "D:/合成资料/输错";
const correctedPath = "D:/合成资料/更正";

function Harness({ submit }: { submit: (path: string) => Promise<void> }) {
  const [open, setOpen] = useState(false);
  return <>
    <button type="button" onClick={() => setOpen(true)}>重新定位</button>
    <FolderDialog title="重新定位项目文件夹" action="定位" open={open} onOpenChange={setOpen}
      initialPath={storedPath} onSubmit={submit} />
  </>;
}

afterEach(cleanup);

it("restores the invoking control after Escape or cancellation and discards the changed draft", async () => {
  const submit = vi.fn(async () => {});
  render(<Harness submit={submit} />);
  const trigger = screen.getByRole("button", { name: "重新定位" });
  trigger.focus();
  fireEvent.click(trigger);
  const input = screen.getByRole("textbox", { name: "文件夹" });
  expect(input).toHaveFocus();
  expect(input).toHaveValue(storedPath);
  fireEvent.change(input, { target: { value: rejectedPath } });
  fireEvent.keyDown(input, { key: "Escape" });
  await waitFor(() => expect(trigger).toHaveFocus());

  fireEvent.click(trigger);
  expect(screen.getByRole("textbox", { name: "文件夹" })).toHaveValue(storedPath);
  fireEvent.click(screen.getByRole("button", { name: "取消" }));
  await waitFor(() => expect(trigger).toHaveFocus());
  expect(submit).not.toHaveBeenCalled();
});

it("keeps the submitted path steady while pending and removes its diagnostic when edited", async () => {
  let reject!: (reason: Error) => void;
  const submit = vi.fn(() => new Promise<void>((_, fail) => { reject = fail; }));
  render(<Harness submit={submit} />);
  fireEvent.click(screen.getByRole("button", { name: "重新定位" }));
  const modal = within(screen.getByRole("dialog", { name: "重新定位项目文件夹" }));
  const input = modal.getByRole("textbox", { name: "文件夹" });
  fireEvent.change(input, { target: { value: rejectedPath } });
  const action = modal.getByRole("button", { name: "定位" });
  action.focus();
  fireEvent.click(action);
  expect(action).toHaveFocus();
  expect(action).toHaveAttribute("aria-disabled", "true");
  expect(action).toHaveTextContent("正在定位");
  expect(input).toHaveAttribute("readonly");
  fireEvent.click(action);
  expect(submit).toHaveBeenCalledExactlyOnceWith(rejectedPath);
  expect(modal.getByRole("button", { name: "取消" })).toBeDisabled();
  fireEvent.keyDown(action, { key: "Escape" });
  expect(screen.getByRole("dialog")).toBeInTheDocument();

  reject(new Error("文件夹尚不存在"));
  expect(await modal.findByRole("alert")).toHaveTextContent("文件夹尚不存在");
  expect(input).not.toHaveAttribute("readonly");
  expect(input).toHaveAttribute("aria-invalid", "true");
  expect(input).toHaveAccessibleDescription("文件夹尚不存在");
  fireEvent.change(input, { target: { value: correctedPath } });
  expect(input).toHaveValue(correctedPath);
  expect(input).not.toHaveAttribute("aria-invalid");
  expect(input).not.toHaveAccessibleDescription();
  expect(modal.queryByRole("alert")).not.toBeInTheDocument();
  expect(action).toHaveTextContent("定位");
  expect(submit).toHaveBeenCalledTimes(1);
});
