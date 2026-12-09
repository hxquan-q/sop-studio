import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { TooltipProvider } from "@/components/ui/tooltip";
import { recognizeWorkbook } from "../lib/api";
import { uploadAttachment } from "../lib/chat";
import type { Attachment } from "../model/Attachment";
import type { UserMessage } from "../model/UserMessage";
import { discardAttachmentDraft } from "./attachmentDraft";
import { Composer } from "./Composer";

vi.mock("../lib/api", async (importOriginal) => ({
  ...(await importOriginal<typeof import("../lib/api")>()),
  recognizeWorkbook: vi.fn(),
}));

vi.mock("../lib/chat", async (importOriginal) => ({
  ...(await importOriginal<typeof import("../lib/chat")>()),
  uploadAttachment: vi.fn(),
}));

const workbook = new File(["xlsx"], "sample.xlsx", {
  type: "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
});

async function run(action: () => Promise<unknown>) {
  try {
    await action();
    return true;
  } catch {
    return false;
  }
}

function renderComposer(value = "", onSend = vi.fn(async (_message: UserMessage, _interrupt: boolean) => true), draftKey?: string) {
  return render(
    <TooltipProvider><Composer draftKey={draftKey} mode="dispatch" onMode={() => {}} onModel={() => {}} running={false} disabled={false}
      value={value} onValue={() => {}} inputRef={{ current: null }} ensureConversation={async () => "c1"}
      onSend={onSend} onStop={() => {}} run={run} /></TooltipProvider>,
  );
}

function drop(target: Element, ...files: File[]) {
  const dataTransfer = { types: ["Files"], files };
  fireEvent.dragEnter(target, { dataTransfer });
  fireEvent.drop(target, { dataTransfer });
}

afterEach(() => {
  cleanup();
  discardAttachmentDraft("c1");
  sessionStorage.clear();
});

beforeEach(() => {
  vi.clearAllMocks();
  vi.mocked(uploadAttachment).mockResolvedValue({ id: "a1", name: workbook.name, mediaType: workbook.type, bytes: 4 });
});

it("拖入成品 SOP 时出现横幅，不作为附件上传", async () => {
  vi.mocked(recognizeWorkbook).mockResolvedValue({ sheets: [{ name: "S1", sop: true, matches: [] }] });
  const { container } = renderComposer();
  drop(container.querySelector("[data-slot=composer]")!, workbook);

  expect(await screen.findByRole("button", { name: "抽取版式" })).toBeInTheDocument();
  expect(screen.getByRole("button", { name: "发送" })).toHaveAccessibleDescription("先处理已识别的工作簿，再发送");
  expect(recognizeWorkbook).toHaveBeenCalledWith(workbook);
  expect(uploadAttachment).not.toHaveBeenCalled();
});

it("识别不出的工作簿照旧作为附件上传", async () => {
  vi.mocked(recognizeWorkbook).mockResolvedValue({ sheets: [{ name: "S1", sop: false, matches: [] }] });
  const { container } = renderComposer();
  drop(container.querySelector("[data-slot=composer]")!, workbook);

  await waitFor(() => expect(uploadAttachment).toHaveBeenCalledWith("c1", workbook));
  expect(screen.queryByRole("button", { name: "抽取版式" })).toBeNull();
});

it("附件上传未结束或有失败时不发送；独立重试失败文件，不重复已成功的文件", async () => {
  const step = new File(["STEP"], "input.step");
  const bom = new File(["BOM"], "bom.csv");
  const route = new File(["route"], "route.csv");
  const receipt = (file: File): Attachment => ({ id: file.name, name: file.name, mediaType: file.type, bytes: file.size });
  let first!: (attachment: Attachment) => void;
  vi.mocked(uploadAttachment)
    .mockImplementationOnce(() => new Promise((resolve) => { first = resolve; }))
    .mockRejectedValueOnce(new Error("暂不可接收"))
    .mockResolvedValueOnce(receipt(route))
    .mockResolvedValueOnce(receipt(bom));
  const onSend = vi.fn(async (_message: UserMessage, _interrupt: boolean) => true);
  const { container } = renderComposer("按三份资料核对", onSend);
  const send = screen.getByRole("button", { name: "发送" });
  const message = screen.getByRole("combobox", { name: "消息" });
  drop(container.querySelector("[data-slot=composer]")!, step, bom, route);

  expect(await screen.findByText("正在上传", { exact: true })).toBeInTheDocument();
  expect(send).toHaveAccessibleDescription("3 个附件未完成上传");
  expect(message).toHaveAccessibleDescription("3 个附件未完成上传");
  expect(send).toHaveAttribute("aria-disabled", "true");
  fireEvent.keyDown(message, { key: "Enter" });
  expect(onSend).not.toHaveBeenCalled();

  await act(async () => { first(receipt(step)); });
  const retry = await screen.findByRole("button", { name: "重试 bom.csv" });
  await waitFor(() => expect(uploadAttachment).toHaveBeenNthCalledWith(3, "c1", route));
  expect(screen.getByRole("alert")).toHaveTextContent("上传失败：暂不可接收");
  const blocked = "1 个附件上传失败 · 发送前请重试或移除";
  expect(send).toHaveAccessibleDescription(blocked);
  expect(message).toHaveAccessibleDescription(blocked);
  expect(screen.getByText(blocked)).toHaveAttribute("role", "status");
  fireEvent.keyDown(message, { key: "Enter", ctrlKey: true });
  expect(onSend).not.toHaveBeenCalled();

  fireEvent.click(retry);
  await waitFor(() => expect(send).toHaveAttribute("aria-disabled", "false"));
  expect(send).not.toHaveAccessibleDescription();
  expect(message).not.toHaveAccessibleDescription();
  expect(uploadAttachment).toHaveBeenCalledTimes(4);
  expect(uploadAttachment).toHaveBeenNthCalledWith(4, "c1", bom);
  expect(onSend).not.toHaveBeenCalled();
  fireEvent.keyDown(message, { key: "Enter" });
  expect(onSend).toHaveBeenCalledExactlyOnceWith(expect.objectContaining({
    text: "按三份资料核对", attachments: [receipt(step), receipt(route), receipt(bom)],
  }), false);
});

it("工程师可显式移除失败文件后继续发送，其余文件不被移除", async () => {
  const good = new File(["STEP"], "part.step");
  const bad = new File(["BOM"], "bad.csv");
  const uploaded: Attachment = { id: "step", name: good.name, mediaType: good.type, bytes: good.size };
  vi.mocked(uploadAttachment).mockResolvedValueOnce(uploaded).mockRejectedValueOnce(new Error("读取失败"));
  const onSend = vi.fn(async (_message: UserMessage, _interrupt: boolean) => true);
  const { container } = renderComposer("只核对零件", onSend);
  drop(container.querySelector("[data-slot=composer]")!, good, bad);
  fireEvent.click(await screen.findByRole("button", { name: "移除 bad.csv" }));
  expect(onSend).not.toHaveBeenCalled();
  fireEvent.click(screen.getByRole("button", { name: "发送" }));
  expect(onSend).toHaveBeenCalledExactlyOnceWith(expect.objectContaining({ attachments: [uploaded] }), false);
});

it("移除已上传附件后，焦点回到消息且继续保留草稿和其他附件", async () => {
  const step = new File(["STEP"], "part.step");
  const bom = new File(["BOM"], "bom.csv");
  const receipt = (file: File): Attachment => ({ id: file.name, name: file.name, mediaType: file.type, bytes: file.size });
  vi.mocked(uploadAttachment).mockResolvedValueOnce(receipt(step)).mockResolvedValueOnce(receipt(bom));
  const onSend = vi.fn(async (_message: UserMessage, _interrupt: boolean) => true);
  const { container } = renderComposer("核对材料", onSend);
  drop(container.querySelector("[data-slot=composer]")!, step, bom);
  const remove = await screen.findByRole("button", { name: "移除 part.step" });
  await screen.findByRole("button", { name: "移除 bom.csv" });
  remove.focus();
  fireEvent.click(remove);

  const message = screen.getByRole("combobox", { name: "消息" });
  expect(message).toHaveFocus();
  expect(message).toHaveValue("核对材料");
  expect(screen.queryByRole("button", { name: "移除 part.step" })).toBeNull();
  expect(onSend).not.toHaveBeenCalled();
  fireEvent.keyDown(message, { key: "Enter" });
  expect(onSend).toHaveBeenCalledExactlyOnceWith(expect.objectContaining({ text: "核对材料", attachments: [receipt(bom)] }), false);
});

it("切出再回来仍等待原附件回执，旧编辑器完成上传后直接更新新编辑器", async () => {
  const file = new File(["STEP"], "keep.step");
  const receipt: Attachment = { id: "keep", name: file.name, mediaType: file.type, bytes: file.size };
  let finish!: (value: Attachment) => void;
  vi.mocked(uploadAttachment).mockImplementationOnce(() => new Promise((resolve) => { finish = resolve; }));
  const send = vi.fn(async (_message: UserMessage, _interrupt: boolean) => false);
  const first = renderComposer("原会话草稿", send, "c1");
  drop(first.container.querySelector("[data-slot=composer]")!, file);
  expect(await screen.findByText("正在上传")).toBeVisible();
  first.unmount();

  const other = renderComposer("另一个会话", send, "c2");
  expect(screen.queryByText(file.name)).not.toBeInTheDocument();
  other.unmount();

  renderComposer("原会话草稿", send, "c1");
  const button = screen.getByRole("button", { name: "发送" });
  expect(screen.getByText(file.name)).toBeVisible();
  expect(button).toHaveAttribute("aria-disabled", "true");
  fireEvent.keyDown(screen.getByRole("combobox", { name: "消息" }), { key: "Enter" });
  expect(send).not.toHaveBeenCalled();

  await act(async () => { finish(receipt); });
  expect(screen.getByRole("button", { name: "移除 keep.step" })).toBeVisible();
  expect(button).toHaveAttribute("aria-disabled", "false");
  fireEvent.click(button);
  expect(send).toHaveBeenCalledExactlyOnceWith(expect.objectContaining({ attachments: [receipt] }), false);
});

it("已删除会话淘汰正在上传的队列，迟到的回执不会再写回草稿", async () => {
  const one = new File(["STEP"], "late.step");
  const two = new File(["BOM"], "not-requested.csv");
  let finish!: (value: Attachment) => void;
  vi.mocked(uploadAttachment).mockImplementationOnce(() => new Promise((resolve) => { finish = resolve; }));
  const mount = renderComposer("将删除的会话", undefined, "c1");
  drop(mount.container.querySelector("[data-slot=composer]")!, one, two);
  expect(await screen.findByText("正在上传")).toBeVisible();
  act(() => { discardAttachmentDraft("c1"); });
  mount.unmount();
  await act(async () => { finish({ id: "late", name: one.name, mediaType: one.type, bytes: one.size }); });
  expect(uploadAttachment).toHaveBeenCalledExactlyOnceWith("c1", one);
  expect(sessionStorage.getItem("sop-studio.draft:c1")).toBeNull();
});
