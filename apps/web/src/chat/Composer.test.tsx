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
