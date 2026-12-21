import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import type { ComponentProps } from "react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { TooltipProvider } from "@/components/ui/tooltip";
import { ApiError, recognizeWorkbook } from "../lib/api";
import { uploadAttachment } from "../lib/chat";
import { setSendKey } from "../lib/preferences";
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
const step = new File(["data"], "parts.step");
const bom = new File(["id,qty"], "parts.csv");
const receipt = (file: File, id: string): Attachment => ({ id, name: file.name, mediaType: file.type, bytes: file.size });

function renderComposer(props: Partial<ComponentProps<typeof Composer>> = {}) {
  const onSend = vi.fn(async (_message, _interrupt: boolean) => false);
  const ensure = vi.fn(async () => "c1");
  const onValue = vi.fn();
  const onStop = vi.fn();
  const inputRef = { current: null };
  const element = (extra: Partial<ComponentProps<typeof Composer>> = {}) => (
    <TooltipProvider><Composer mode="dispatch" onMode={() => {}} onModel={() => {}} running={false} disabled={false}
      interruptTarget={props.running ? "t1" : undefined}
      value="复核工序" onValue={onValue} inputRef={inputRef} ensureConversation={ensure}
      onSend={onSend} onStop={onStop} {...props} {...extra} /></TooltipProvider>
  );
  const view = render(element());
  const drop = (...files: File[]) => {
    const dataTransfer = { types: ["Files"], files };
    const target = view.container.querySelector("[data-slot=composer]")!;
    fireEvent.dragEnter(target, { dataTransfer });
    fireEvent.drop(target, { dataTransfer });
  };
  return { ...view, drop, ensure, onSend, onValue, onStop,
    update: (extra: Partial<ComponentProps<typeof Composer>>) => view.rerender(element(extra)) };
}

afterEach(() => {
  cleanup();
  discardAttachmentDraft("c1");
  sessionStorage.clear();
});
beforeEach(() => vi.resetAllMocks());

it("选文件和成品 SOP 检查是分开的，不自动上传或者发送", async () => {
  const { drop, ensure, onSend } = renderComposer();
  vi.mocked(recognizeWorkbook).mockResolvedValue({ sheets: [{ name: "S1", sop: true, matches: [] }] });
  vi.mocked(uploadAttachment).mockResolvedValueOnce(receipt(workbook, "xlsx"));
  drop(workbook);
  expect(within(screen.getByRole("list", { name: "待发文件" })).getByText(workbook.name)).toBeVisible();
  expect(recognizeWorkbook).not.toHaveBeenCalled();
  expect(ensure).not.toHaveBeenCalled();
  expect(uploadAttachment).not.toHaveBeenCalled();
  fireEvent.click(screen.getByRole("button", { name: "发送" }));
  expect(onSend).not.toHaveBeenCalled();

  fireEvent.click(screen.getByRole("button", { name: `检查 XLSX：${workbook.name}` }));
  expect(await screen.findByRole("button", { name: "抽取版式" })).toBeVisible();
  expect(screen.queryByRole("button", { name: "回传复审" })).not.toBeInTheDocument();
  expect(recognizeWorkbook).toHaveBeenCalledWith(workbook);
  expect(uploadAttachment).not.toHaveBeenCalled();
  fireEvent.click(screen.getByRole("button", { name: "作为附件" }));
  expect(uploadAttachment).not.toHaveBeenCalled();
  fireEvent.click(screen.getByRole("button", { name: "发送" }));
  await waitFor(() => expect(uploadAttachment).toHaveBeenCalledExactlyOnceWith("c1", workbook));
  expect(onSend).toHaveBeenCalledExactlyOnceWith(expect.objectContaining({ attachments: [receipt(workbook, "xlsx")] }), false);
});

it("XLSX 检查失败不会暗中转成普通附件，保留原件和文字等待人工重试", async () => {
  const { drop, ensure, onValue } = renderComposer();
  vi.mocked(recognizeWorkbook).mockRejectedValueOnce(new Error("检查暂时超时"));
  vi.mocked(recognizeWorkbook).mockResolvedValueOnce({ sheets: [{ name: "S1", sop: false, matches: [] }] });
  drop(workbook);
  fireEvent.click(screen.getByRole("button", { name: `检查 XLSX：${workbook.name}` }));
  expect(await screen.findByRole("alert")).toHaveTextContent("未完成 XLSX 检查，请重试。");
  expect(screen.queryByText("检查暂时超时")).not.toBeInTheDocument();
  expect(screen.queryByRole("button", { name: /更换 XLSX/ })).not.toBeInTheDocument();
  expect(screen.getByRole("combobox", { name: "消息" })).toHaveValue("复核工序");
  expect(screen.getByRole("button", { name: "发送" })).toHaveAttribute("aria-disabled", "true");
  expect(ensure).not.toHaveBeenCalled();
  expect(onValue).not.toHaveBeenCalled();
  expect(uploadAttachment).not.toHaveBeenCalled();
  fireEvent.click(screen.getByRole("button", { name: `重新检查 XLSX：${workbook.name}` }));
  await waitFor(() => expect(screen.getByRole("button", { name: "发送" })).toHaveAttribute("aria-disabled", "false"));
  expect(uploadAttachment).not.toHaveBeenCalled();
});

it("被拒的 XLSX 可逐件更换，仍需明确检查和发送，其他附件及文字不变", async () => {
  const corrected = new File(["xlsx2"], "corrected.xlsx", { type: workbook.type });
  const { drop, onSend } = renderComposer();
  const privateError = "工作簿无法打开：/private/local/sample.xlsx";
  vi.mocked(recognizeWorkbook).mockRejectedValueOnce(new ApiError(privateError, 400))
    .mockResolvedValueOnce({ sheets: [{ name: "S1", sop: false, matches: [] }] });
  vi.mocked(uploadAttachment).mockImplementation(async (_cid, file) => receipt(file, file.name));
  drop(step, bom, workbook);

  fireEvent.click(screen.getByRole("button", { name: `检查 XLSX：${workbook.name}` }));
  const action = await screen.findByRole("button", { name: `更换 XLSX：${workbook.name}` });
  const row = action.closest('[role="listitem"]')!;
  const input = row.querySelector<HTMLInputElement>('input[type="file"][accept=".xlsx"]')!;
  expect(within(row as HTMLElement).getByRole("alert")).toHaveTextContent("Studio 无法检查此 XLSX");
  expect(within(row as HTMLElement).getByText(/XLSX 检查未完成/)).toBeVisible();
  expect(screen.queryByText(privateError)).not.toBeInTheDocument();

  fireEvent.change(input, { target: { files: [bom] } });
  expect(within(row as HTMLElement).getByRole("alert")).toHaveTextContent("原附件未更换");
  expect(within(row as HTMLElement).getByText(workbook.name)).toBeVisible();
  fireEvent.change(input, { target: { files: [corrected] } });
  const check = screen.getByRole("button", { name: `检查 XLSX：${corrected.name}` });
  expect(check).toHaveFocus();
  expect(screen.queryByText(workbook.name)).not.toBeInTheDocument();
  expect(screen.getByRole("combobox", { name: "消息" })).toHaveValue("复核工序");
  expect(screen.getByText(step.name)).toBeVisible();
  expect(screen.getByText(bom.name)).toBeVisible();
  expect(recognizeWorkbook).toHaveBeenCalledExactlyOnceWith(workbook);
  expect(uploadAttachment).not.toHaveBeenCalled();
  const send = screen.getByRole("button", { name: "发送" });
  expect(send).toHaveAttribute("aria-disabled", "true");

  fireEvent.click(check);
  await waitFor(() => expect(send).toHaveAttribute("aria-disabled", "false"));
  expect(recognizeWorkbook).toHaveBeenNthCalledWith(2, corrected);
  expect(uploadAttachment).not.toHaveBeenCalled();
  expect(onSend).not.toHaveBeenCalled();
  fireEvent.click(send);
  await waitFor(() => expect(onSend).toHaveBeenCalledExactlyOnceWith(expect.objectContaining({
    text: "复核工序", attachments: [step, bom, corrected].map((file) => receipt(file, file.name)),
  }), false));
});

it("离开原会话后文件选择器的迟到回执不能更换草稿", async () => {
  let active = true;
  const { drop } = renderComposer({ stillActive: () => active });
  vi.mocked(recognizeWorkbook).mockRejectedValueOnce(new ApiError("无法打开", 400));
  drop(workbook);
  fireEvent.click(screen.getByRole("button", { name: `检查 XLSX：${workbook.name}` }));
  const action = await screen.findByRole("button", { name: `更换 XLSX：${workbook.name}` });
  const input = action.closest('[role="listitem"]')!.querySelector('input[type="file"][accept=".xlsx"]')!;
  active = false;
  const stale = new File(["xlsx2"], "later.xlsx", { type: workbook.type });
  fireEvent.change(input, { target: { files: [stale] } });
  expect(screen.getByText(workbook.name)).toBeVisible();
  expect(screen.queryByText(stale.name)).not.toBeInTheDocument();
  expect(uploadAttachment).not.toHaveBeenCalled();
});

it("XLSX 未检查或未选用途时，发送和输入框都说明阻断原因，不作为附件上传", async () => {
  vi.mocked(recognizeWorkbook).mockResolvedValue({ sheets: [{ name: "S1", sop: true, matches: [] }] });
  const { drop } = renderComposer();
  const send = screen.getByRole("button", { name: "发送" });
  const message = screen.getByRole("combobox", { name: "消息" });
  expect(send).not.toHaveAccessibleDescription();
  drop(workbook);
  expect(send).toHaveAccessibleDescription("先检查 XLSX");
  expect(message).toHaveAccessibleDescription("先检查 XLSX");

  fireEvent.click(screen.getByRole("button", { name: `检查 XLSX：${workbook.name}` }));
  expect(await screen.findByRole("button", { name: "抽取版式" })).toBeInTheDocument();
  expect(send).toHaveAccessibleDescription("请选工作簿用途");
  expect(recognizeWorkbook).toHaveBeenCalledWith(workbook);
  fireEvent.click(screen.getByRole("button", { name: "作为附件" }));
  expect(send).not.toHaveAccessibleDescription();
  expect(message).not.toHaveAccessibleDescription();
  expect(uploadAttachment).not.toHaveBeenCalled();
});

it("只重传未确认的附件，消息失败时已确认回执和完整草稿均保留", async () => {
  const { drop, onSend, onValue } = renderComposer();
  vi.mocked(uploadAttachment).mockResolvedValueOnce(receipt(step, "a1"))
    .mockRejectedValueOnce(new Error("网络中断"))
    .mockResolvedValueOnce(receipt(bom, "a2"));
  onSend.mockResolvedValueOnce(false).mockResolvedValueOnce(true);
  drop(step, bom);
  const submit = screen.getByRole("button", { name: "发送" });
  fireEvent.click(submit);
  expect(await screen.findByRole("alert")).toHaveTextContent("网络中断");
  expect(screen.getByRole("status")).toHaveTextContent("上传未确认");
  expect(screen.getByText(/已上传 · 待发送/)).toBeVisible();
  expect(onSend).not.toHaveBeenCalled();
  expect(onValue).not.toHaveBeenCalled();
  await waitFor(() => expect(submit).toHaveAttribute("aria-disabled", "false"));
  fireEvent.click(submit);
  await waitFor(() => expect(onSend).toHaveBeenCalledOnce());
  expect(vi.mocked(uploadAttachment).mock.calls.map(([, file]) => file)).toEqual([step, bom, bom]);
  expect(onValue).not.toHaveBeenCalled();
  expect(screen.getByRole("list", { name: "待发文件" })).toBeVisible();
  await waitFor(() => expect(submit).toHaveAttribute("aria-disabled", "false"));
  fireEvent.click(submit);
  await waitFor(() => expect(onValue).toHaveBeenCalledWith(""));
  expect(uploadAttachment).toHaveBeenCalledTimes(3);
  expect(screen.queryByRole("list", { name: "待发文件" })).not.toBeInTheDocument();
});

it("IME、自动重复和 Shift+Enter 不提交；排队、插话和停止仍各自独立", async () => {
  const { onSend, onStop } = renderComposer({ running: true });
  const input = screen.getByRole("combobox", { name: "消息" });
  fireEvent.compositionStart(input);
  fireEvent.keyDown(input, { key: "Enter" });
  fireEvent.compositionEnd(input);
  fireEvent.keyDown(input, { key: "Enter", keyCode: 229 });
  fireEvent.keyDown(input, { key: "Enter", repeat: true });
  fireEvent.keyDown(input, { key: "Enter", shiftKey: true });
  fireEvent.keyDown(input, { key: "Escape" });
  expect(onSend).not.toHaveBeenCalled();
  expect(onStop).not.toHaveBeenCalled();
  fireEvent.keyDown(input, { key: "Enter" });
  await waitFor(() => expect(onSend).toHaveBeenLastCalledWith(expect.anything(), false));
  const interrupt = screen.getByRole("button", { name: "立即插话" });
  await waitFor(() => expect(interrupt).toHaveAttribute("aria-disabled", "false"));
  fireEvent.keyDown(input, { key: "Enter", ctrlKey: true });
  await waitFor(() => expect(onSend).toHaveBeenLastCalledWith(expect.anything(), true, expect.any(Function)));
  fireEvent.click(screen.getByRole("button", { name: "停止本轮" }));
  expect(onStop).toHaveBeenCalledOnce();
});

it("异步上传期间切换对话或工作区，不上传后续原件或发送旧消息", async () => {
  let current = true;
  const { drop, onSend, onValue } = renderComposer({ stillActive: () => current });
  let finish!: (attachment: Attachment) => void;
  vi.mocked(uploadAttachment).mockImplementationOnce(() => new Promise((resolve) => { finish = resolve; }));
  drop(step, bom);
  fireEvent.click(screen.getByRole("button", { name: "发送" }));
  await waitFor(() => expect(uploadAttachment).toHaveBeenCalledOnce());
  current = false;
  await act(async () => { finish(receipt(step, "a1")); });
  await waitFor(() => expect(uploadAttachment).toHaveBeenCalledOnce());
  expect(onSend).not.toHaveBeenCalled();
  expect(onValue).not.toHaveBeenCalled();
});

it("其他项目的历史对话不接收当前画布的文件，也不会上传或建对话", () => {
  const { drop, ensure } = renderComposer({ attachmentsDisabled: true });
  drop(step, workbook);
  expect(screen.queryByRole("list", { name: "待发文件" })).not.toBeInTheDocument();
  expect(screen.getByRole("button", { name: "添加文件" })).toBeDisabled();
  expect(ensure).not.toHaveBeenCalled();
  expect(recognizeWorkbook).not.toHaveBeenCalled();
  expect(uploadAttachment).not.toHaveBeenCalled();
});

it("停止本轮会截断尚未提交的附件消息，已上传回执仍可手动复用", async () => {
  const { drop, onStop, onSend } = renderComposer({ running: true });
  let finish!: (result: Attachment) => void;
  vi.mocked(uploadAttachment).mockImplementationOnce(() => new Promise((resolve) => { finish = resolve; }))
    .mockResolvedValueOnce(receipt(bom, "bom"));
  drop(step, bom);
  fireEvent.click(screen.getByRole("button", { name: "立即插话" }));
  await waitFor(() => expect(uploadAttachment).toHaveBeenCalledOnce());
  fireEvent.click(screen.getByRole("button", { name: "停止本轮" }));
  await act(async () => { finish(receipt(step, "step")); });
  expect(onStop).toHaveBeenCalledOnce();
  expect(uploadAttachment).toHaveBeenCalledOnce();
  expect(onSend).not.toHaveBeenCalled();
  expect(screen.getByText(/已上传 · 待发送/)).toBeVisible();
  expect(screen.getByText("发送已中止。草稿和附件已保留。")).toBeVisible();
  fireEvent.click(screen.getByRole("button", { name: "排队发送" }));
  await waitFor(() => expect(onSend).toHaveBeenCalledExactlyOnceWith(expect.objectContaining({
    attachments: [receipt(step, "step"), receipt(bom, "bom")],
  }), false));
  expect(uploadAttachment).toHaveBeenCalledTimes(2);
});

it.each(["下一轮", "连接短暂中断"] as const)("等待上传时%s使原插话意图失效，保留草稿并允许重新选择", async (change) => {
  const { drop, onSend, onValue, onStop, update } = renderComposer({ running: true });
  let finish!: (result: Attachment) => void;
  vi.mocked(uploadAttachment).mockImplementationOnce(() => new Promise((resolve) => { finish = resolve; }));
  drop(step);
  fireEvent.click(screen.getByRole("button", { name: "立即插话" }));
  await waitFor(() => expect(uploadAttachment).toHaveBeenCalledOnce());
  update({ interruptTarget: change === "下一轮" ? "t2" : undefined });
  if (change === "连接短暂中断") update({ interruptTarget: "t1" });
  await act(async () => { finish(receipt(step, "retained")); });
  expect(await screen.findByText(/未立即插话。草稿和附件已保留/)).toBeVisible();
  expect(screen.getByLabelText("消息")).toHaveValue("复核工序");
  expect(screen.getByText(/已上传 · 待发送/)).toBeVisible();
  expect(onValue).not.toHaveBeenCalled();
  expect(onSend).not.toHaveBeenCalled();
  expect(onStop).not.toHaveBeenCalled();
  fireEvent.click(screen.getByRole("button", { name: "排队发送" }));
  await waitFor(() => expect(onSend).toHaveBeenCalledExactlyOnceWith(expect.objectContaining({
    text: "复核工序", attachments: [receipt(step, "retained")],
  }), false));
  expect(uploadAttachment).toHaveBeenCalledOnce();
});

it("实际文件阻断和当前轮发送方式都通过文字呈现", () => {
  const { drop, onSend, onStop } = renderComposer({ running: true });
  const form = screen.getByRole("group", { name: "Agent 输入区" });
  expect(within(form).getByRole("status")).toHaveTextContent("本轮进行中");
  const actions = within(form).getByRole("group", { name: "消息发送动作" });
  expect(within(actions).getByRole("button", { name: "停止本轮" })).toHaveTextContent("停止");
  expect(within(actions).getByRole("button", { name: "立即插话" })).toHaveTextContent("立即插话");
  expect(within(actions).getByRole("button", { name: "排队发送" })).toHaveTextContent("排队发送");
  drop(workbook);
  expect(within(form).getByRole("status")).toHaveTextContent("先检查 XLSX");
  expect(within(actions).getByRole("button", { name: "排队发送" })).toHaveAttribute("aria-disabled", "true");
  expect(onSend).not.toHaveBeenCalled();
  expect(onStop).not.toHaveBeenCalled();
});

it.each(["立即插话", "停止本轮"])("仅在有焦点的「%s」随本轮结束消失时回到草稿", (name) => {
  const { update, onSend, onStop } = renderComposer({ running: true });
  const action = screen.getByRole("button", { name });
  act(() => action.focus());
  expect(action).toHaveFocus();

  update({ running: false, interruptTarget: undefined });

  expect(screen.getByRole("combobox", { name: "消息" })).toHaveFocus();
  expect(screen.getByRole("combobox", { name: "消息" })).toHaveValue("复核工序");
  expect(onSend).not.toHaveBeenCalled();
  expect(onStop).not.toHaveBeenCalled();
});

it.each(["排队按钮", "主动离焦", "对话已切换"])("本轮结束不会越过%s接管焦点", (destination) => {
  let active = true;
  const { update } = renderComposer({ running: true, stillActive: () => active });
  const interrupt = screen.getByRole("button", { name: "立即插话" });
  act(() => interrupt.focus());
  if (destination === "排队按钮") act(() => screen.getByRole("button", { name: "排队发送" }).focus());
  if (destination === "主动离焦") act(() => interrupt.blur());
  if (destination === "对话已切换") active = false;

  update({ running: false, interruptTarget: undefined });

  expect(destination === "排队按钮" ? screen.getByRole("button", { name: "发送" }) : document.body).toHaveFocus();
});

it.each([false, true])("仅附件需用清楚的主按钮，不能从空编辑框发送或插话（运行中：%s）", async (running) => {
  const { drop, ensure, onSend, onStop } = renderComposer({ running, value: "  " });
  const draft = screen.getByRole("combobox", { name: "消息" });
  drop(bom);
  vi.mocked(uploadAttachment).mockResolvedValue(receipt(bom, "a1"));
  const submit = screen.getByRole("button", { name: running ? "排队附件" : "发送附件" });
  expect(submit).toHaveAttribute("aria-disabled", "false");
  fireEvent.keyDown(draft, { key: "Enter" });
  fireEvent.keyDown(draft, { key: "Enter", ctrlKey: true });
  if (running) {
    const interrupt = screen.getByRole("button", { name: "立即插话" });
    expect(interrupt).toHaveAttribute("aria-disabled", "true");
    fireEvent.click(interrupt);
  }
  expect(ensure).not.toHaveBeenCalled();
  expect(uploadAttachment).not.toHaveBeenCalled();
  expect(onSend).not.toHaveBeenCalled();
  expect(onStop).not.toHaveBeenCalled();

  fireEvent.click(submit);
  await waitFor(() => expect(onSend).toHaveBeenCalledExactlyOnceWith({
    text: "", attachments: [receipt(bom, "a1")], mentions: [], focus: undefined,
  }, false));
});

it("只发 XLSX 仍先检查并选择成品用途，选作为附件也不发送", async () => {
  const { drop, onSend } = renderComposer({ value: "" });
  drop(workbook);
  const submit = screen.getByRole("button", { name: "发送附件" });
  expect(submit).toHaveAttribute("aria-disabled", "true");
  fireEvent.click(submit);
  vi.mocked(recognizeWorkbook).mockResolvedValue({ sheets: [{ name: "S1", sop: true, matches: [] }] });
  fireEvent.click(screen.getByRole("button", { name: "检查 XLSX：sample.xlsx" }));
  const choice = await screen.findByRole("button", { name: "作为附件" });
  expect(submit).toHaveAttribute("aria-disabled", "true");
  fireEvent.click(choice);
  expect(submit).toHaveAttribute("aria-disabled", "false");
  expect(uploadAttachment).not.toHaveBeenCalled();
  expect(onSend).not.toHaveBeenCalled();
});

it("附件上传已确认不代表消息已确认，显式重试复用附件回执", async () => {
  const { drop, onSend } = renderComposer({ value: "" });
  drop(bom);
  vi.mocked(uploadAttachment).mockResolvedValue(receipt(bom, "a1"));
  onSend.mockResolvedValueOnce(false).mockResolvedValueOnce(true);
  const send = screen.getByRole("button", { name: "发送附件" });
  fireEvent.click(send);
  expect(await screen.findByText("消息未确认")).toBeVisible();
  expect(screen.getByText(/已上传 · 待发送/)).toBeVisible();
  expect(onSend).toHaveBeenCalledTimes(1);
  fireEvent.click(send);
  await waitFor(() => expect(screen.queryByRole("list", { name: "待发文件" })).not.toBeInTheDocument());
  expect(screen.queryByText("消息未确认")).not.toBeInTheDocument();
  expect(uploadAttachment).toHaveBeenCalledExactlyOnceWith("c1", bom);
  expect(onSend.mock.calls[0]).toEqual(onSend.mock.calls[1]);
});

it("异步检查失败时焦点留在同一份文件的重新检查按钮，忙碌时不会再次调用", async () => {
  const { drop, onSend } = renderComposer({ value: "" });
  let reject!: (reason: Error) => void;
  vi.mocked(recognizeWorkbook).mockImplementationOnce(() => new Promise((_, fail) => { reject = fail; }));
  drop(workbook);
  const check = screen.getByRole("button", { name: "检查 XLSX：sample.xlsx" });
  act(() => check.focus());
  fireEvent.click(check);
  expect(check).toHaveFocus();
  expect(check).toHaveAttribute("aria-disabled", "true");
  expect(check).toHaveAttribute("aria-busy", "true");
  fireEvent.click(check);
  expect(recognizeWorkbook).toHaveBeenCalledTimes(1);

  await act(async () => reject(new Error("检查失败")));
  expect(check).toHaveFocus();
  expect(check).toHaveTextContent("重新检查");
  expect(check).toHaveAccessibleName("重新检查 XLSX：sample.xlsx");
  expect(check).toHaveAttribute("aria-disabled", "false");
  expect(check).not.toHaveAttribute("aria-busy");
  expect(onSend).not.toHaveBeenCalled();
});

it("当前所选模型不可用时保留文字、附件和切换能力，不能发消息或上传", async () => {
  const { drop, onSend, onValue, ensure } = renderComposer({ modelUnavailable: true });
  drop(bom);
  const draft = screen.getByRole("combobox", { name: "消息" });
  const send = screen.getByRole("button", { name: "发送" });
  expect(send).toHaveAttribute("aria-disabled", "true");
  expect(screen.getByRole("button", { name: /^模型：/ })).not.toBeDisabled();
  expect(draft).toHaveValue("复核工序");
  fireEvent.click(send);
  fireEvent.keyDown(draft, { key: "Enter" });
  expect(ensure).not.toHaveBeenCalled();
  expect(uploadAttachment).not.toHaveBeenCalled();
  expect(onSend).not.toHaveBeenCalled();
  expect(onValue).not.toHaveBeenCalled();
  expect(screen.getByRole("list", { name: "待发文件" })).toHaveTextContent(bom.name);
});

it("上传中不重复发送；失败后显式重试只上传未确认文件", async () => {
  const route = new File(["route"], "route.csv");
  let finish!: (attachment: Attachment) => void;
  vi.mocked(uploadAttachment)
    .mockImplementationOnce(() => new Promise((resolve) => { finish = resolve; }))
    .mockRejectedValueOnce(new Error("暂不可接收"))
    .mockResolvedValueOnce(receipt(bom, "bom"))
    .mockResolvedValueOnce(receipt(route, "route"));
  const { drop, onSend } = renderComposer();
  const send = screen.getByRole("button", { name: "发送" });
  const message = screen.getByRole("combobox", { name: "消息" });
  drop(step, bom, route);
  expect(uploadAttachment).not.toHaveBeenCalled();
  fireEvent.click(send);
  await waitFor(() => expect(send).toHaveAccessibleDescription("正在上传附件"));
  expect(send).toHaveAttribute("aria-disabled", "true");
  fireEvent.keyDown(message, { key: "Enter" });
  expect(onSend).not.toHaveBeenCalled();

  await act(async () => { finish(receipt(step, "step")); });
  expect(await screen.findByRole("alert")).toHaveTextContent("暂不可接收");
  expect(uploadAttachment).toHaveBeenCalledTimes(2);
  expect(onSend).not.toHaveBeenCalled();
  fireEvent.click(send);
  await waitFor(() => expect(onSend).toHaveBeenCalledExactlyOnceWith(expect.objectContaining({
    text: "复核工序", attachments: [receipt(step, "step"), receipt(bom, "bom"), receipt(route, "route")],
  }), false));
  expect(vi.mocked(uploadAttachment).mock.calls.map(([, file]) => file)).toEqual([step, bom, bom, route]);
});

it.each(["failed", "uploaded"])("移除附件（%s）后保留草稿和另一份附件，键盘焦点回到消息", async (kind) => {
  const { drop, onSend } = renderComposer();
  const uploaded = receipt(step, "step");
  const recovered = receipt(bom, "bom");
  vi.mocked(uploadAttachment).mockResolvedValueOnce(uploaded)
    .mockRejectedValueOnce(new Error("读取失败")).mockResolvedValueOnce(recovered);
  const send = screen.getByRole("button", { name: "发送" });
  const message = screen.getByRole("combobox", { name: "消息" });
  drop(step, bom);
  fireEvent.click(send);
  expect(await screen.findByRole("alert")).toHaveTextContent("读取失败");
  const removed = kind === "failed" ? bom : step;
  const remove = screen.getByRole("button", { name: `移除 ${removed.name}` });
  remove.focus();
  fireEvent.click(remove);
  expect(message).toHaveFocus();
  expect(message).toHaveValue("复核工序");
  expect(screen.queryByRole("button", { name: `移除 ${removed.name}` })).toBeNull();
  expect(onSend).not.toHaveBeenCalled();
  fireEvent.keyDown(message, { key: "Enter" });
  await waitFor(() => expect(onSend).toHaveBeenCalledExactlyOnceWith(expect.objectContaining({
    text: "复核工序", attachments: [kind === "failed" ? uploaded : recovered],
  }), false));
});

it("切出再回来仍保留原会话附件，迟到的上传回执不会自动发送", async () => {
  const uploaded = receipt(step, "step");
  let finish!: (value: Attachment) => void;
  vi.mocked(uploadAttachment).mockImplementationOnce(() => new Promise((resolve) => { finish = resolve; })).mockResolvedValueOnce(uploaded);
  const first = renderComposer({ draftKey: "c1", value: "原会话草稿" });
  first.drop(step);
  fireEvent.click(screen.getByRole("button", { name: "发送" }));
  expect(await screen.findByText("正在上传附件")).toBeVisible();
  first.unmount();

  const other = renderComposer({ draftKey: "c2", value: "另一个会话" });
  expect(screen.queryByText(step.name)).not.toBeInTheDocument();
  other.unmount();

  const returned = renderComposer({ draftKey: "c1", value: "原会话草稿" });
  expect(screen.getByText(step.name)).toBeVisible();
  await act(async () => { finish(uploaded); });
  expect(first.onSend).not.toHaveBeenCalled();
  expect(returned.onSend).not.toHaveBeenCalled();
  expect(screen.getByRole("combobox", { name: "消息" })).toHaveValue("原会话草稿");
  fireEvent.click(screen.getByRole("button", { name: "发送" }));
  await waitFor(() => expect(returned.onSend).toHaveBeenCalledExactlyOnceWith(expect.objectContaining({
    text: "原会话草稿", attachments: [uploaded],
  }), false));
});

it("已删除会话淘汰正在上传的队列，迟到的回执不会再写回草稿", async () => {
  let finish!: (value: Attachment) => void;
  vi.mocked(uploadAttachment).mockImplementationOnce(() => new Promise((resolve) => { finish = resolve; }));
  const mount = renderComposer({ draftKey: "c1", value: "将删除的会话" });
  mount.drop(step, bom);
  fireEvent.click(screen.getByRole("button", { name: "发送" }));
  expect(await screen.findByText("正在上传附件")).toBeVisible();
  act(() => { discardAttachmentDraft("c1"); });
  mount.unmount();
  await act(async () => { finish(receipt(step, "late")); });
  expect(uploadAttachment).toHaveBeenCalledExactlyOnceWith("c1", step);
  expect(mount.onSend).not.toHaveBeenCalled();
  expect(sessionStorage.getItem("sop-studio.draft:c1")).toBeNull();
});

it("空输入框键入 / 打开快捷指令，选中只填入不发送；正文中的 / 照常输入", async () => {
  const commands = [{ label: "生成 XLSX 与独立复审", prompt: "合成复审指令" }];
  const { onValue, onSend, update } = renderComposer({ value: "", commands });
  const input = screen.getByRole("combobox", { name: "消息" });
  fireEvent.keyDown(input, { key: "/" });
  fireEvent.click(await screen.findByRole("menuitem", { name: "生成 XLSX 与独立复审" }));
  expect(onValue).toHaveBeenCalledExactlyOnceWith("合成复审指令");
  update({ value: "合成复审指令", commands });
  await waitFor(() => expect(screen.getByRole("combobox", { name: "消息" })).toHaveFocus());
  expect(screen.getByRole("combobox", { name: "消息" })).toHaveValue("合成复审指令");
  expect(onSend).not.toHaveBeenCalled();

  update({ value: "A05", commands });
  expect(fireEvent.keyDown(screen.getByRole("combobox", { name: "消息" }), { key: "/" })).toBe(true);
  expect(screen.queryByRole("menu")).not.toBeInTheDocument();
});

it("快捷指令打开时输入框被禁用，恢复后菜单不会自己弹出", async () => {
  const commands = [{ label: "生成 XLSX 与独立复审", prompt: "合成复审指令" }];
  const { update } = renderComposer({ value: "", commands });
  fireEvent.keyDown(screen.getByRole("combobox", { name: "消息" }), { key: "/" });
  expect(await screen.findByRole("menu")).toBeInTheDocument();
  update({ value: "", commands, disabled: true });
  expect(screen.queryByRole("menu")).not.toBeInTheDocument();
  update({ value: "", commands, disabled: false });
  expect(screen.queryByRole("menu")).not.toBeInTheDocument();
});

it("发送快捷键切换 Enter 与 Ctrl+Enter，保存的提示词模板并入 / 菜单", async () => {
  setSendKey("ctrl-enter");
  const { onSend, onValue, update } = renderComposer({ value: "复核工序" });
  const input = screen.getByRole("combobox", { name: "消息" });
  fireEvent.keyDown(input, { key: "Enter" });
  expect(onSend).not.toHaveBeenCalled();
  fireEvent.keyDown(input, { key: "Enter", ctrlKey: true });
  await waitFor(() => expect(onSend).toHaveBeenLastCalledWith(expect.anything(), false));

  update({ value: "" });
  fireEvent.keyDown(screen.getByRole("combobox", { name: "消息" }), { key: "/" });
  const menu = await screen.findByRole("menu");
  fireEvent.click(within(menu).getByRole("menuitem", { name: "核对 BOM 与图纸差异" }));
  expect(onValue).toHaveBeenLastCalledWith(expect.stringContaining("生产 BOM"));
  setSendKey("enter");
});

it("从剪贴板粘贴图片只加入待发文件，不自动上传或发送", () => {
  const { ensure, onSend } = renderComposer({ value: "" });
  const input = screen.getByRole("combobox", { name: "消息" });
  const image = new File(["png"], "", { type: "image/png" });
  const event = new Event("paste", { bubbles: true, cancelable: true });
  Object.defineProperty(event, "clipboardData", {
    value: {
      items: [{ kind: "file", getAsFile: () => image }],
      files: [image],
    },
  });
  fireEvent(input, event);
  expect(event.defaultPrevented).toBe(true);
  const list = screen.getByRole("list", { name: "待发文件" });
  expect(within(list).getByText(/^paste-\d{8}-\d{6}\.png$/)).toBeVisible();
  expect(ensure).not.toHaveBeenCalled();
  expect(uploadAttachment).not.toHaveBeenCalled();
  expect(onSend).not.toHaveBeenCalled();
});

it("Shift+Tab 依次切换派活、计划、问答模式", () => {
  const onMode = vi.fn();
  const { update } = renderComposer({ onMode });
  const input = () => screen.getByRole("combobox", { name: "消息" });
  expect(fireEvent.keyDown(input(), { key: "Tab", shiftKey: true })).toBe(false);
  expect(onMode).toHaveBeenLastCalledWith("plan");
  update({ onMode, mode: "plan" });
  fireEvent.keyDown(input(), { key: "Tab", shiftKey: true });
  expect(onMode).toHaveBeenLastCalledWith("ask");
  update({ onMode, mode: "ask" });
  fireEvent.keyDown(input(), { key: "Tab", shiftKey: true });
  expect(onMode).toHaveBeenLastCalledWith("dispatch");
});
