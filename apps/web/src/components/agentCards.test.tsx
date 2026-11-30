// @vitest-environment jsdom

import { cleanup, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import type { JobDetail } from "../lib/api";
import { ReleaseCard } from "./agentCards";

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
