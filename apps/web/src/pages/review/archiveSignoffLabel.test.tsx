import { cleanup, render, screen, within } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import { ReviewPage } from "../ReviewPage";
import type { ReviewState } from "../../model/ReviewState";
import type { Revision } from "../../model/Revision";
import type { Signature } from "../../model/Signature";
import { signOrder } from "./archiveSignatures";

const when = "2026-01-01T08:00:00Z";
const r1: Revision = {
  number: 1, origin: { kind: "generated" }, createdAt: when,
  file: { sha256: "a".repeat(64), size: 16, path: "R1.xlsx" },
};
const r2: Revision = { ...r1, number: 2, parent: 1, file: { ...r1.file, sha256: "b".repeat(64), path: "R2.xlsx" } };
const signatures: Signature[] = signOrder.map((role) => ({
  revision: 1, role, sha256: r1.file.sha256, name: "合成签审", signedAt: when,
}));
const review: ReviewState = {
  history: { subject: "工序合成", revisions: [r1], signatures, diffs: [], audits: [], confirmations: [] },
  gates: [{ revision: 1, gate: "ready", unchecked: [] }],
};

afterEach(cleanup);

it("marks the fully verified selected archive and does not offer another signing action", () => {
  const onSign = vi.fn();
  render(<ReviewPage pages={[]} review={review} onSign={onSign} />);
  const archive = within(screen.getByRole("region", { name: "当前修订 R1" }));
  expect(archive.getByText("归档已签齐")).toBeVisible();
  expect(archive.getByText("无待签角色")).toBeVisible();
  expect(archive.queryByText("可签署")).toBeNull();
  expect(screen.getByText("已核验 4 / 4 个角色")).toBeVisible();
  expect(screen.queryByRole("button", { name: /签署 ·/ })).toBeNull();
  expect(onSign).not.toHaveBeenCalled();
});

it("does not award the archive badge when a present role does not match the workbook SHA", () => {
  const wrong = { ...review, history: { ...review.history,
    signatures: signatures.map((signature) => signature.role === "reviewer" ? { ...signature, sha256: r2.file.sha256 } : signature),
  } };
  render(<ReviewPage pages={[]} review={wrong} />);
  expect(screen.queryByText("归档已签齐")).toBeNull();
  expect(screen.getByText("已核验 3 / 4 个角色")).toBeVisible();
  expect(screen.getByText("摘要不符")).toBeVisible();
});

it("keeps the old archive signed and read-only without giving the new draft its signoff state", () => {
  const state: ReviewState = {
    ...review, history: { ...review.history, revisions: [r1, r2] },
    gates: [...review.gates, { revision: 2, gate: "draft", unchecked: [] }],
  };
  const { rerender } = render(<ReviewPage pages={[]} review={state} revision={1} />);
  const first = within(screen.getByRole("region", { name: "当前修订 R1" }));
  expect(first.getByText("历史修订 · 只读")).toBeVisible();
  expect(first.getByText("归档已签齐")).toBeVisible();
  rerender(<ReviewPage pages={[]} review={state} revision={2} onSign={vi.fn()} />);
  const second = within(screen.getByRole("region", { name: "当前修订 R2" }));
  expect(second.queryByText("归档已签齐")).toBeNull();
  expect(screen.getByText("已核验 0 / 4 个角色")).toBeVisible();
  expect(screen.getByRole("button", { name: /签署 ·/ })).toBeDisabled();
});

it.each([["blocked", "阻断"], ["draft", "草稿"]] as const)(
  "keeps the independent current gate %s even when the same archived SHA has been fully signed", (gate, label) => {
  render(<ReviewPage pages={[]} review={{ ...review, gates: [{ revision: 1, gate, unchecked: [] }] }} />);
  const archive = within(screen.getByRole("region", { name: "当前修订 R1" }));
  expect(archive.getByText("归档已签齐")).toBeVisible();
  expect(archive.getByText(label)).toBeVisible();
  expect(archive.queryByText("无待签角色")).toBeNull();
});
