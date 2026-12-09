import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import type { Proposal } from "../../model/Proposal";
import { ProposalSection, usePageProposals } from "./ProposalSection";

const started = "2026-01-01T00:00:00Z";
const pending: Proposal = {
  id: "suggestion", projectId: "engineering", pageId: "continuation", target: { kind: "text", section: "steps", index: 0 },
  before: "合成旧步骤", after: "合成新步骤", rationale: "核对项目内的实际处理结果",
  author: "合成助理", sources: [], createdAt: started, state: { kind: "open" },
};
const receipt: Proposal = { ...pending, state: { kind: "accepted", by: "合成工程师", at: started } };
const secondProjectProposal: Proposal = {
  ...pending, projectId: "other", after: "另一个工程自己的建议",
};
const otherPageProposal: Proposal = {
  ...pending, pageId: "first", id: "other-sheet", after: "另一个工作表自己的建议",
};
const route = "/api/projects/engineering/proposals";

function View({ projectId = pending.projectId, refresh }: { projectId?: string; refresh: () => void }) {
  const suggestions = usePageProposals({ projectId, refresh }, pending.pageId);
  return <ProposalSection projectId={projectId} {...suggestions} />;
}

function heldResponse() {
  let release!: (value: Response) => void;
  const promise = new Promise<Response>((resolve) => { release = resolve; });
  return { promise, release };
}

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
});

it("只在收到本页采纳回执后显示已采纳，之后 GET 失败仍保留，重试只读取", async () => {
  const confirm = heldResponse();
  const firstReload = heldResponse();
  const retry = heldResponse();
  const refresh = vi.fn();
  let reads = 0;
  const fetch = vi.fn((path: string, init?: RequestInit) => {
    if (path === `${route}/suggestion/accept` && init?.method === "POST") return confirm.promise;
    if (path === route && init?.method !== "POST") {
      reads++;
      if (reads === 1) return Promise.resolve(Response.json([pending, otherPageProposal]));
      return reads === 2 ? firstReload.promise : retry.promise;
    }
    throw new Error("意外请求");
  });
  vi.stubGlobal("fetch", fetch);
  render(<View refresh={refresh} />);

  expect(await screen.findByText(pending.after)).toBeInTheDocument();
  expect(screen.queryByText(otherPageProposal.after)).not.toBeInTheDocument();
  fireEvent.change(screen.getByLabelText("处理人"), { target: { value: "合成工程师" } });
  fireEvent.click(screen.getByRole("button", { name: "采纳" }));
  expect(screen.queryByText(/^已采纳/)).not.toBeInTheDocument();

  await act(async () => confirm.release(Response.json(receipt)));
  expect(await screen.findByText(/^已采纳 · 合成工程师/)).toBeInTheDocument();
  expect(screen.getByText("正在读取修改建议")).toBeInTheDocument();
  expect(screen.queryByRole("button", { name: "采纳" })).not.toBeInTheDocument();
  expect(refresh).toHaveBeenCalledTimes(1);

  await act(async () => firstReload.release(Response.json({ error: "合成清单暂不可读" }, { status: 503 })));
  expect(await screen.findByRole("alert")).toHaveTextContent("合成清单暂不可读");
  expect(screen.getByText(/^已采纳 · 合成工程师/)).toBeInTheDocument();
  const retryButton = screen.getByRole("button", { name: "重试读取建议" });
  fireEvent.click(retryButton);
  expect(retryButton).toHaveAttribute("aria-disabled", "true");
  fireEvent.click(retryButton);
  expect(reads).toBe(3);

  await act(async () => retry.release(Response.json([receipt, otherPageProposal])));
  await waitFor(() => expect(screen.queryByRole("alert")).not.toBeInTheDocument());
  expect(screen.getByText(/^已采纳 · 合成工程师/)).toBeInTheDocument();
  const writes = fetch.mock.calls.filter(([, init]) => init?.method === "POST");
  expect(writes).toHaveLength(1);
  expect(writes[0]?.[0]).toBe(`${route}/suggestion/accept`);
  expect(JSON.parse(String(writes[0]?.[1]?.body))).toEqual({ by: "合成工程师" });
});

it("切换到同 ID 工作表的另一工程时，不复用前一工程的建议", async () => {
  const otherRead = heldResponse();
  vi.stubGlobal("fetch", vi.fn((path: string) =>
    path === route ? Promise.resolve(Response.json([receipt])) : otherRead.promise));
  const refresh = vi.fn();
  const { rerender } = render(<View refresh={refresh} />);
  expect(await screen.findByText(pending.after)).toBeInTheDocument();

  rerender(<View projectId="other" refresh={refresh} />);
  expect(screen.queryByText(pending.after)).not.toBeInTheDocument();
  expect(screen.getByText("正在读取修改建议")).toBeInTheDocument();
  await act(async () => otherRead.release(Response.json([secondProjectProposal])));
  expect(await screen.findByText(secondProjectProposal.after)).toBeInTheDocument();
  expect(screen.queryByText(/^已采纳/)).not.toBeInTheDocument();
  expect(refresh).not.toHaveBeenCalled();
});

it("键盘重读成功为空时确认结果并接回焦点，但不把另一工程的首次空清单当成恢复结果", async () => {
  const emptyResponse = heldResponse();
  let reads = 0;
  vi.stubGlobal("fetch", vi.fn((path: string) => {
    if (path !== route) return Promise.resolve(Response.json([]));
    if (++reads > 1) return emptyResponse.promise;
    return Promise.resolve(Response.json({ error: "合成清单暂不可读" }, { status: 503 }));
  }));
  const refresh = vi.fn();
  const { rerender } = render(<View refresh={refresh} />);
  const retry = await screen.findByRole("button", { name: "重试读取建议" });
  retry.focus();
  fireEvent.click(retry);
  expect(retry).toHaveFocus();
  expect(screen.queryByText("本页没有修改建议")).not.toBeInTheDocument();

  await act(async () => emptyResponse.release(Response.json([])));
  expect(await screen.findByText("本页没有修改建议")).toHaveFocus();
  expect(screen.queryByRole("alert")).not.toBeInTheDocument();

  rerender(<View projectId="other" refresh={refresh} />);
  await waitFor(() => expect(screen.queryByText("正在读取修改建议")).not.toBeInTheDocument());
  expect(screen.queryByText("本页没有修改建议")).not.toBeInTheDocument();
  expect(refresh).not.toHaveBeenCalled();
});
