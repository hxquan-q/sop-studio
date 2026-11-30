// @vitest-environment jsdom

import { cleanup, render, screen, waitFor } from "@testing-library/react";
import { MemoryRouter } from "react-router-dom";
import { afterEach, describe, expect, it } from "vitest";
import type { AgentRunTurn } from "../lib/agentRun";
import type { JobDetail } from "../lib/api";
import { AgentChatView } from "./AgentChatView";
import { useAgentPipelineStore } from "../store/agentPipeline";
import { useWorkbenchStore } from "../store/workbench";

afterEach(cleanup);

if (typeof globalThis.ResizeObserver === "undefined") {
  Object.defineProperty(globalThis, "ResizeObserver", {
    configurable: true,
    value: class {
      observe() {}
      unobserve() {}
      disconnect() {}
    },
  });
}

describe("AgentChatView highlight approval hydration", () => {
  it("keeps job-derived render failures on chat approvals after stored turns hydrate", async () => {
    const highlightPart = { part_code: "CURRENT", bom_name: "Current part", occurrences: [] };
    const approval = {
      kind: "approval" as const,
      id: "proposal-current",
      action: "highlight_parts" as const,
      op_code: "A06",
      summary: "Current highlight proposal",
      payload: { parts: [highlightPart], reason: "Tap points" },
      state: "accepted" as const,
    };
    const job = {
      job_id: "job-chat-hydration",
      product_code: "ZX-1149",
      bom_version: "V1",
      updated_at: "2025-01-01T00:00:00.000Z",
      has_backdrop: false,
      blockers: [],
      operations: [{
        slice: {
          op_code: "A06",
          sheet_name: "A06",
          is_critical_star: false,
          channel: "cad_3d",
          jig_codes: [],
          active_parts: [],
          historical_occurrences: [],
          authorized_constraints: [],
          allowed_warnings: [],
          ambiguity_flag: false,
          quality_flags: [],
          slice_sha256: "slice-hash",
        },
        candidate: {
          instructions_text: "Install tap pieces",
          callouts: [],
          active_bboxes_px: [],
          has_section_cut: false,
          vlm_clarity_passed: true,
        },
        scorecard: {
          allPassed: true,
          gates: {
            G1: { passed: true, reasons: [] },
            G2: { passed: true, reasons: [] },
            G3: { passed: true, reasons: [] },
            G4: { passed: true, reasons: [] },
          },
        },
        author: "template",
        chat: [],
        highlight_parts: [highlightPart],
      }],
      agent_proposals: [{
        id: "proposal-current",
        action: "highlight_parts",
        op_code: "A06",
        payload: { parts: [highlightPart], reason: "Tap points" },
        summary: "Current highlight proposal",
        state: "accepted",
        at: "2025-01-01T00:00:00.000Z",
      }],
      view_render_status: { A06: { status: "failed", error: "View render failure" } },
      agent_chat: [{
        id: "turn-current",
        role: "assistant",
        parts: [approval],
        at: "2025-01-01T00:00:00.000Z",
        after_item_id: "welcome",
      }],
    } as unknown as JobDetail;
    const hydratedTurn: AgentRunTurn = {
      id: "turn-current",
      role: "assistant",
      status: "done",
      parts: [{ ...approval, render_status: "failed", error: "Local render failure" }],
      at: "2025-01-01T00:00:00.000Z",
      afterItemId: "welcome",
    };
    useAgentPipelineStore.setState({ agentTurnsByJob: { [job.job_id]: [hydratedTurn] } });
    useWorkbenchStore.setState({ job, jobId: job.job_id, api: null });

    render(
      <MemoryRouter>
        <AgentChatView />
      </MemoryRouter>,
    );

    await waitFor(() => {
      expect(useAgentPipelineStore.getState().agentTurnsByJob[job.job_id]?.[0]?.parts[0]).not.toHaveProperty("error");
    });
    await waitFor(() => {
      expect(screen.getAllByText("View render failure")).toHaveLength(2);
    });
  });
});
