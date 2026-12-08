import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { TooltipProvider } from "@/components/ui/tooltip";
import { recognizeWorkbook } from "../lib/api";
import { uploadAttachment } from "../lib/chat";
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

function renderComposer() {
  return render(
    <TooltipProvider><Composer mode="dispatch" onMode={() => {}} onModel={() => {}} running={false} disabled={false}
      value="" onValue={() => {}} inputRef={{ current: null }} ensureConversation={async () => "c1"}
      onSend={async () => true} onStop={() => {}} run={run} /></TooltipProvider>,
  );
}

function drop(target: Element, file: File) {
  const dataTransfer = { types: ["Files"], files: [file] };
  fireEvent.dragEnter(target, { dataTransfer });
  fireEvent.drop(target, { dataTransfer });
}

afterEach(cleanup);

beforeEach(() => {
  vi.clearAllMocks();
  vi.mocked(uploadAttachment).mockResolvedValue({ id: "a1", name: workbook.name, mediaType: workbook.type, bytes: 4 });
});

it("拖入成品 SOP 时出现横幅，不作为附件上传", async () => {
  vi.mocked(recognizeWorkbook).mockResolvedValue({ sheets: [{ name: "S1", sop: true, matches: [] }] });
  const { container } = renderComposer();
  drop(container.querySelector("[data-slot=composer]")!, workbook);

  expect(await screen.findByRole("button", { name: "抽取版式" })).toBeInTheDocument();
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


it("上传中的附件不会被漏发，排队、插话和停止是独立动作", async () => {
  const onSend = vi.fn(async () => false);
  const onStop = vi.fn();
  let resolveUpload!: (attachment: Awaited<ReturnType<typeof uploadAttachment>>) => void;
  vi.mocked(uploadAttachment).mockImplementationOnce(() => new Promise((resolve) => { resolveUpload = resolve; }));
  const file = new File(["data"], "parts.step");
  const { container } = render(
    <TooltipProvider><Composer mode="dispatch" onMode={() => {}} onModel={() => {}} running disabled={false}
      value="复核工序" onValue={() => {}} inputRef={{ current: null }} ensureConversation={async () => "c1"}
      onSend={onSend} onStop={onStop} run={run} /></TooltipProvider>,
  );
  drop(container.querySelector("[data-slot=composer]")!, file);
  await screen.findByText("正在上传 1 个文件");
  const queue = screen.getByRole("button", { name: "排队发送" });
  expect(queue).toHaveAttribute("aria-disabled", "true");
  fireEvent.click(queue);
  expect(onSend).not.toHaveBeenCalled();
  fireEvent.keyDown(container.querySelector("textarea")!, { key: "Escape" });
  expect(onStop).not.toHaveBeenCalled();

  resolveUpload({ id: "a1", name: file.name, bytes: 4, mediaType: "application/octet-stream" });
  await waitFor(() => expect(queue).toHaveAttribute("aria-disabled", "false"));
  fireEvent.click(queue);
  await waitFor(() => expect(onSend).toHaveBeenCalledWith(expect.objectContaining({
    attachments: [expect.objectContaining({ id: "a1" })],
  }), false));
  const interrupt = screen.getByRole("button", { name: "立即插话" });
  await waitFor(() => expect(interrupt).toHaveAttribute("aria-disabled", "false"));
  fireEvent.click(interrupt);
  expect(onSend).toHaveBeenCalledWith(expect.anything(), true);
  fireEvent.click(screen.getByRole("button", { name: "停止本轮" }));
  expect(onStop).toHaveBeenCalledOnce();
});
