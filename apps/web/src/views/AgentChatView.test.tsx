// @vitest-environment jsdom

import { cleanup, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import type { JobDetail } from "../lib/api";
import { AssignmentTask } from "./AgentChatView";
import { useAgentPipelineStore } from "../store/agentPipeline";
import { useWorkbenchStore } from "../store/workbench";

afterEach(cleanup);

function jobWithEndpointHighlightStatus(status: "rendering" | "failed", error?: string): JobDetail {
  return {
    job_id: "job-render-status",
    product_code: "ZX-1149",
    bom_version: "V1",
    updated_at: "2025-01-01T00:00:00.000Z",
    has_backdrop: false,
    blockers: [],
    operations: [{ slice: { op_code: "A06", sheet_name: "A06", active_parts: [] } }],
    agent_proposals: [{
      id: "proposal-render-status",
      action: "highlight_parts",
      op_code: "A06",
      payload: { parts: [], reason: "Tap points" },
      summary: "A06 highlight suggestion",
      state: "accepted",
      at: "2025-01-01T00:00:00.000Z",
    }],
    view_render_status: { A06: { status, error } },
  } as unknown as JobDetail;
}

describe("AssignmentTask", () => {
  it("renders before a job has any agent chat turns", () => {
    useAgentPipelineStore.setState({ agentTurnsByJob: {} });
    useWorkbenchStore.setState({ job: null, jobId: null });

    expect(() => render(
      <AssignmentTask
        jobId="job-without-chat"
        isConfirmStage={false}
        onJobIdChange={() => {}}
        onConfirm={() => {}}
      />,
    )).not.toThrow();
  });

  it("shows render state from the job operation for endpoint-created proposals", () => {
    const job = jobWithEndpointHighlightStatus("rendering");
    useAgentPipelineStore.setState({ agentTurnsByJob: {} });
    useWorkbenchStore.setState({ job, jobId: job.job_id });

    render(
      <AssignmentTask
        jobId={job.job_id}
        isConfirmStage
        onJobIdChange={() => {}}
        onConfirm={() => {}}
      />,
    );

    expect(screen.getByText("渲染中")).toBeTruthy();
  });

  it("shows job render failures and their errors on endpoint-created proposals", () => {
    const job = jobWithEndpointHighlightStatus("failed", "Synthetic render failure");
    useAgentPipelineStore.setState({ agentTurnsByJob: {} });
    useWorkbenchStore.setState({ job, jobId: job.job_id });

    render(
      <AssignmentTask
        jobId={job.job_id}
        isConfirmStage
        onJobIdChange={() => {}}
        onConfirm={() => {}}
      />,
    );

    expect(screen.getByText("失败")).toBeTruthy();
    expect(screen.getByText("Synthetic render failure")).toBeTruthy();
  });
});
