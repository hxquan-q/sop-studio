import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { CadCandidatePreview } from "../../model/CadCandidatePreview";
import type { CadSelectionQuestion } from "../../model/CadSelectionQuestion";
import type { ViewerStatus } from "../../model/ViewerStatus";
import { CadCandidatePreviewDialog, previewMatches } from "./CadCandidatePreviewDialog";

vi.mock("./ModelViewer", () => ({
  CadBoundsScene: ({ occurrence, bounds }: { occurrence?: string; bounds?: { min: number[]; max: number[] } }) =>
    <div role="img" aria-label={occurrence ?? "装配模型"} data-bounds={JSON.stringify(bounds)} />,
}));

const step = "a".repeat(64);
const model = `viewer/0.58.1/${step}.glb`;
const selection: CadSelectionQuestion = {
  projectId: "qa-project", pageId: "qa-page", operationId: "qa-operation", materialSeq: 3,
  bomRow: 4, stepSha256: step, bomEvidenceSha256: "b".repeat(64), occurrences: ["2/4", "2/5"],
};
const preview: CadCandidatePreview = {
  questionId: "question", projectId: "qa-project", pageId: "qa-page", operationId: "qa-operation",
  materialSeq: 3, step, model, candidates: [
    { occurrence: "2/4", bounds: { min: [-10, -10, 0], max: [10, 10, 30] } },
    { occurrence: "2/5", bounds: { min: [60, -10, 0], max: [90, 10, 20] } },
  ],
};
const viewer: ViewerStatus = { step, model, session: "ready", job: null };
const previewUrl = "/api/conversations/conversation/questions/question/cad-preview";
const viewerUrl = "/api/projects/qa-project/viewer";

function json(body: unknown, status = 200) {
  return new Response(JSON.stringify(body), { status, headers: { "Content-Type": "application/json" } });
}

function mount() {
  return render(<CadCandidatePreviewDialog conversationId="conversation" questionId="question" selection={selection} />);
}

afterEach(() => { cleanup(); vi.unstubAllGlobals(); });

describe("CAD candidate viewer read-only boundary", () => {
  it("requires exact ordered candidates, scope, and current immutable model; rejects malformed ranges", () => {
    expect(previewMatches(preview, viewer, "question", selection)).toBe(true);
    expect(previewMatches(preview, { ...viewer, session: "busy" }, "question", selection)).toBe(false);
    expect(previewMatches(preview, { ...viewer, model: `viewer/other/${step}.glb` }, "question", selection)).toBe(false);
    expect(previewMatches({ ...preview, model: "a-different-project-file.glb" },
      { ...viewer, model: "a-different-project-file.glb" }, "question", selection)).toBe(false);
    expect(previewMatches({ ...preview, materialSeq: 4 }, viewer, "question", selection)).toBe(false);
    expect(previewMatches({ ...preview, pageId: "other-page" }, viewer, "question", selection)).toBe(false);
    expect(previewMatches(preview, viewer, "other-question", selection)).toBe(false);
    expect(previewMatches({ ...preview, candidates: [...preview.candidates].reverse() }, viewer, "question", selection)).toBe(false);
    expect(previewMatches({ ...preview, candidates: preview.candidates.map((candidate, index) => index
      ? candidate : { ...candidate, bounds: { min: [10, 10, 10], max: [5, 5, 5] } }) }, viewer, "question", selection)).toBe(false);
  });

  it("reads only on open, keeps both candidates unselected initially and returns focus without sending an answer", async () => {
    const fetch = vi.fn(async (url: string, _init?: RequestInit) => json(url === previewUrl ? preview : viewer));
    vi.stubGlobal("fetch", fetch);
    mount();
    const trigger = screen.getByRole("button", { name: "查看候选位置" });
    expect(fetch).not.toHaveBeenCalled();
    fireEvent.click(trigger);
    const dialog = screen.getByRole("dialog", { name: "候选实例位置" });
    expect(within(dialog).getByRole("heading", { name: "候选实例位置" })).toHaveFocus();
    const first = await within(dialog).findByRole("button", { name: "实例 2/4 的范围", pressed: false });
    const second = within(dialog).getByRole("button", { name: "实例 2/5 的范围", pressed: false });
    expect(await within(dialog).findByRole("img", { name: "装配模型" })).toBeVisible();
    fireEvent.click(second);
    expect(first).toHaveAttribute("aria-pressed", "false");
    expect(second).toHaveAttribute("aria-pressed", "true");
    expect(within(dialog).getByRole("img", { name: "2/5" })).toHaveAttribute("data-bounds", JSON.stringify(preview.candidates[1]?.bounds));
    fireEvent.click(within(dialog).getByRole("button", { name: "返回提问" }));
    await waitFor(() => expect(trigger).toHaveFocus());
    expect(fetch.mock.calls.map(([url]) => url)).toEqual([previewUrl, viewerUrl]);
    expect(fetch.mock.calls.every(([, init]) => !init?.method || init.method === "GET")).toBe(true);
  });

  it("never uses a stale response, distinguishes retryable errors and retries explicitly", async () => {
    const fetch = vi.fn(async (url: string) => json(url === previewUrl
      ? { error: "not a user-facing error", code: "cadPreviewBusy" } : viewer, url === previewUrl ? 409 : 200));
    fetch.mockResolvedValueOnce(json({ error: "old snapshot", code: "cadPreviewStale" }, 409));
    vi.stubGlobal("fetch", fetch);
    mount();
    const trigger = screen.getByRole("button", { name: "查看候选位置" });
    fireEvent.click(trigger);
    expect(await screen.findByRole("alert")).toHaveTextContent("此选件问题或模型已变更");
    expect(screen.queryByRole("button", { name: "重试" })).not.toBeInTheDocument();
    expect(screen.queryByRole("img")).not.toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "返回提问" }));
    await waitFor(() => expect(trigger).toHaveFocus());
    fireEvent.click(trigger);
    expect(await screen.findByRole("alert")).toHaveTextContent("三维模型正忙");
    fetch.mockResolvedValueOnce(json(preview));
    fireEvent.click(screen.getByRole("button", { name: "重试" }));
    expect(await screen.findByRole("button", { name: "实例 2/5 的范围", pressed: false })).toBeVisible();
    expect(fetch.mock.calls.map(([url]) => url)).toEqual([previewUrl, previewUrl, previewUrl, viewerUrl]);
  });

  it("abandons late requests when closing or changing question scope", async () => {
    let resolve!: (response: Response) => void;
    const pending = new Promise<Response>((done) => { resolve = done; });
    const fetch = vi.fn((_url: string, _init?: RequestInit) => pending);
    vi.stubGlobal("fetch", fetch);
    const { rerender } = mount();
    fireEvent.click(screen.getByRole("button", { name: "查看候选位置" }));
    expect(await screen.findByRole("status")).toHaveTextContent("读取候选实例位置");
    rerender(<CadCandidatePreviewDialog conversationId="conversation" questionId="other-question" selection={selection} />);
    expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
    expect(fetch.mock.calls[0]?.[1]?.signal?.aborted).toBe(true);
    resolve(json(preview));
    await pending;
    expect(fetch).toHaveBeenCalledTimes(1);
  });
});
