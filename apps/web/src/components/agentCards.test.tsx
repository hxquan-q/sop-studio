// @vitest-environment jsdom

import { cleanup, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import type { JobDetail } from "../lib/api";
import { ReleaseCard, ReviewBoard } from "./agentCards";

afterEach(cleanup);

describe("ReleaseCard", () => {
  it("shows quantity discrepancies and the unsigned count during review without blockers", () => {
    const job = {
      job_id: "ZX-1149-V1.01",
      product_code: "ZX-1149",
      bom_version: "V1.01",
      updated_at: "2026-01-01T00:00:00.000Z",
      has_backdrop: false,
      blockers: [],
      qty_discrepancies: [
        {
          part_code: "110202050358",
          bom_qty: 19,
          allocated_qty: 21,
          op_codes: ["A10-1", "A17"],
        },
      ],
      operations: [
        { signoff: undefined },
        { signoff: { process_engineer: "张工", quality_engineer: "李工", signed_at: "now" } },
      ],
      audit: [],
    } as unknown as JobDetail;

    render(<ReleaseCard job={job} canRelease={false} isHumanReview />);

    expect(screen.getByText("工艺用量与 BOM 不一致（1 项）")).toBeTruthy();
    expect(screen.getByText("110202050358 · BOM 19 · 工艺用量 21 · 工序 A10-1、A17")).toBeTruthy();
    expect(screen.getByText("还有 1 道工序未签署")).toBeTruthy();
  });
});

describe("ReviewBoard", () => {
  it("shows signing progress and keeps failed generations from exposing sign controls", () => {
    const operation = (opCode: string, critical: boolean, generation: "done" | "failed") => ({
      slice: {
        op_code: opCode,
        sheet_name: opCode,
        is_critical_star: critical,
        channel: "cad_3d",
        jig_codes: [],
        active_parts: [],
        historical_occurrences: [],
        authorized_constraints: [],
        allowed_warnings: [],
        ambiguity_flag: false,
        quality_flags: [],
        slice_sha256: "test",
      },
      candidate: { instructions_text: "", callouts: [], active_bboxes_px: [], has_section_cut: false, vlm_clarity_passed: true },
      scorecard: {
        allPassed: true,
        gates: {
          G1: { passed: true, reasons: [] },
          G2: { passed: true, reasons: [] },
          G3: { passed: true, reasons: [] },
          G4: { passed: true, reasons: [] },
        },
      },
      author: "agent",
      generation: { state: generation },
      chat: [],
    });
    const operations = [
      operation("A10", true, "failed"),
      {
        ...operation("A20", false, "done"),
        signoff: { process_engineer: "PE", quality_engineer: "QE", signed_at: "now" },
      },
    ] as unknown as JobDetail["operations"];

    render(<ReviewBoard operations={operations} onSign={() => {}} onView={() => {}} />);

    expect(screen.getByText("已签署 1/2（★ 0/1）")).toBeTruthy();
    expect(screen.getByRole("progressbar", { name: "签署进度" })).toBeTruthy();
    expect(screen.getByRole("textbox", { name: "PE 工艺工程师" })).toBeTruthy();
    expect(screen.getByRole("textbox", { name: "QE 质量工程师" })).toBeTruthy();
    expect(screen.getByText("生成失败")).toBeTruthy();
    expect(screen.queryByRole("button", { name: "签署" })).toBeNull();
    expect(screen.getByRole("button", { name: "查看" })).toBeTruthy();
  });
});
