import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { useRef, useState } from "react";
import { afterEach, expect, it, vi } from "vitest";
import type { Revision } from "@/model/Revision";
import { RevisionDecision } from "./RevisionDecision";

const revision: Revision = { number: 3, origin: { kind: "excelReturn", fileName: "合成.xlsx" },
  file: { path: "合成.xlsx", sha256: "a".repeat(64), size: 123 }, createdAt: "2026-01-01T00:00:00Z" };

function Harness() {
  const [open, setOpen] = useState(false);
  const target = useRef<HTMLButtonElement>(null);
  return open
    ? <RevisionDecision projectId="fixture" action={{ kind: "confirm", revision, invoker: () => target.current }}
      close={() => setOpen(false)} onSaved={() => setOpen(false)} />
    : <button type="button" ref={target} onClick={() => setOpen(true)}>确认改动</button>;
}

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
});

async function open() {
  const trigger = screen.getByRole("button", { name: "确认改动" });
  trigger.focus();
  fireEvent.click(trigger);
  return within(await screen.findByRole("dialog", { name: "修订 3 · 确认改动" }));
}

it("restores the newest instance of the same decision trigger after Escape or Cancel, without a write", async () => {
  const fetch = vi.fn();
  vi.stubGlobal("fetch", fetch);
  render(<Harness />);
  const first = await open();
  fireEvent.keyDown(first.getByRole("textbox", { name: "确认人姓名" }), { key: "Escape" });
  await waitFor(() => expect(screen.getByRole("button", { name: "确认改动" })).toHaveFocus());
  const second = await open();
  fireEvent.click(second.getByRole("button", { name: "取消" }));
  await waitFor(() => expect(screen.getByRole("button", { name: "确认改动" })).toHaveFocus());
  expect(fetch).not.toHaveBeenCalled();
});

it("keeps focus and blocks duplicate confirmation while the one exact SHA submission is pending or fails", async () => {
  let finish!: (value: Response) => void;
  const fetch = vi.fn(() => new Promise<Response>((resolve) => { finish = resolve; }));
  vi.stubGlobal("fetch", fetch);
  render(<Harness />);
  const dialog = await open();
  fireEvent.change(dialog.getByRole("textbox", { name: "确认人姓名" }), { target: { value: " 合成复审员 " } });
  const submit = dialog.getByRole("button", { name: "确认此修订" });
  submit.focus();
  fireEvent.click(submit);
  expect(submit).toHaveFocus();
  expect(submit).toHaveAttribute("aria-disabled", "true");
  fireEvent.click(submit);
  expect(fetch).toHaveBeenCalledExactlyOnceWith("/api/projects/fixture/revisions/3/confirm", expect.objectContaining({
    method: "POST", body: JSON.stringify({ name: "合成复审员", sha256: revision.file.sha256, note: "" }),
  }));
  finish(Response.json({ error: "无法核实修订摘要" }, { status: 409 }));
  expect(await dialog.findByRole("alert")).toHaveTextContent("无法核实修订摘要");
  expect(submit).toHaveFocus();
  fireEvent.click(dialog.getByRole("button", { name: "取消" }));
  await waitFor(() => expect(screen.getByRole("button", { name: "确认改动" })).toHaveFocus());
  expect(fetch).toHaveBeenCalledTimes(1);
});
