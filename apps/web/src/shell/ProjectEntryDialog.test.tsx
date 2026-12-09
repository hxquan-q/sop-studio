import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { useRef, useState } from "react";
import { afterEach, expect, it, vi } from "vitest";
import type { Project } from "../model/Project";
import { FolderDialog } from "./FolderDialog";
import { ProjectInfoDialog } from "./ProjectInfoDialog";

const project: Project = {
  id: "fixture", name: "合成项目", model: "", revision: "", route: [], book: [], views: [],
  substitutions: [], datums: [],
};

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

function InfoHarness({ saved }: { saved: () => void }) {
  const [open, setOpen] = useState(false);
  const opener = useRef<HTMLButtonElement>(null);
  return (
    <>
      <button ref={opener} onClick={() => setOpen(true)}>项目入口</button>
      {open && <ProjectInfoDialog project={project} open onOpenChange={setOpen}
        onSaved={saved} returnFocus={opener.current ?? undefined} />}
    </>
  );
}

function FolderHarness({ submit }: { submit: (path: string) => Promise<void> }) {
  const [open, setOpen] = useState(false);
  const opener = useRef<HTMLButtonElement>(null);
  return (
    <>
      <button ref={opener} onClick={() => setOpen(true)}>文件夹入口</button>
      <FolderDialog open={open} onOpenChange={setOpen} title="打开项目文件夹" action="打开"
        onSubmit={submit} returnFocus={opener.current ?? undefined} />
    </>
  );
}

function visibleInDom() {
  vi.spyOn(HTMLElement.prototype, "getClientRects")
    .mockReturnValue([new DOMRect(0, 0, 50, 26)] as unknown as DOMRectList);
}

it("keeps the metadata error in the form body and restores the opener after a retry", async () => {
  visibleInDom();
  const fetch = vi.fn()
    .mockResolvedValueOnce(Response.json({ error: "项目资料未保存" }, { status: 422 }))
    .mockResolvedValueOnce(Response.json({ ...project, name: "已更新的资料" }));
  vi.stubGlobal("fetch", fetch);
  const saved = vi.fn();
  render(<InfoHarness saved={saved} />);
  const opener = screen.getByRole("button", { name: "项目入口" });
  fireEvent.click(opener);

  const dialog = screen.getByRole("dialog", { name: "项目信息" });
  const form = within(dialog);
  const name = form.getByLabelText("名称");
  expect(name).toHaveFocus();
  fireEvent.change(name, { target: { value: "已更新的资料" } });
  fireEvent.click(form.getByRole("button", { name: "保存" }));

  const error = await form.findByRole("alert");
  const body = error.closest("[data-project-dialog-body]");
  expect(error).toHaveTextContent("项目资料未保存");
  expect(body).toContainElement(name);
  expect(body).not.toContainElement(form.getByRole("button", { name: "保存" }));
  expect(name).toHaveValue("已更新的资料");
  fireEvent.click(form.getByRole("button", { name: "保存" }));

  await waitFor(() => expect(opener).toHaveFocus());
  expect(screen.queryByRole("dialog", { name: "项目信息" })).not.toBeInTheDocument();
  expect(saved).toHaveBeenCalledOnce();
  expect(fetch).toHaveBeenCalledTimes(2);
  for (const [url, request] of fetch.mock.calls) {
    expect(url).toBe("/api/projects/fixture");
    expect(request).toMatchObject({ method: "PATCH", body: JSON.stringify({ name: "已更新的资料" }) });
  }
});

it("keeps the folder path after an error and returns focus when the dialog is cancelled", async () => {
  visibleInDom();
  const submit = vi.fn().mockRejectedValue(new Error("未找到目录"));
  render(<FolderHarness submit={submit} />);
  const opener = screen.getByRole("button", { name: "文件夹入口" });
  fireEvent.click(opener);

  const dialog = screen.getByRole("dialog", { name: "打开项目文件夹" });
  const form = within(dialog);
  const path = form.getByLabelText("文件夹");
  expect(path).toHaveFocus();
  fireEvent.change(path, { target: { value: "  /fixture/workspace  " } });
  fireEvent.click(form.getByRole("button", { name: "打开" }));
  expect(await form.findByRole("alert")).toHaveTextContent("未找到目录");
  expect(path).toHaveValue("  /fixture/workspace  ");
  expect(submit).toHaveBeenCalledExactlyOnceWith("/fixture/workspace");
  fireEvent.click(form.getByRole("button", { name: "取消" }));

  await waitFor(() => expect(opener).toHaveFocus());
  expect(screen.queryByRole("dialog", { name: "打开项目文件夹" })).not.toBeInTheDocument();
});
