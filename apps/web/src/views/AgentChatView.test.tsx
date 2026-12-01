// @vitest-environment jsdom

import { cleanup, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import type { JobDetail } from "../lib/api";
import { AssignmentTask } from "./AgentChatView";
import { useAgentPipelineStore } from "../store/agentPipeline";
import { useWorkbenchStore } from "../store/workbench";

afterEach(cleanup);

function jobWithEndpointHighlightStatus(status: "rendering" | "failed", error?: string): JobDetail {
  const highlightPart = { part_code: "TAP-001", bom_name: "Tap", occurrences: [] };
  return {
    job_id: "job-render-status",
    product_code: "ZX-1149",
    bom_version: "V1",
    updated_at: "2025-01-01T00:00:00.000Z",
    has_backdrop: false,
    blockers: [],
    operations: [{
      slice: { op_code: "A06", sheet_name: "A06", active_parts: [] },
      highlight_parts: [highlightPart],
    }],
    agent_proposals: [{
      id: "proposal-render-status",
      action: "highlight_parts",
      op_code: "A06",
      payload: { parts: [highlightPart], reason: "Tap points", proxy_count: 2 },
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
    expect(screen.getByText("以 2 个支撑实体显示")).toBeTruthy();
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

  it("shows operation render status only on the proposal matching current highlight parts", () => {
    const job = jobWithEndpointHighlightStatus("failed", "Current render failure");
    const proposal = job.agent_proposals![0]!;
    job.operations = [{
      ...job.operations[0]!,
      highlight_parts: [{ part_code: "CURRENT", bom_name: "Current part", occurrences: [] }],
    }];
    job.agent_proposals = [
      {
        ...proposal,
        id: "proposal-older",
        summary: "Older highlight proposal",
        payload: { parts: [{ part_code: "OLDER", bom_name: "Older part", occurrences: [] }] },
      },
      {
        ...proposal,
        id: "proposal-current",
        summary: "Current highlight proposal",
        payload: { parts: [{ part_code: "CURRENT", bom_name: "Current part", occurrences: [] }] },
      },
    ];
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

    expect(screen.getAllByText("失败")).toHaveLength(1);
    expect(screen.getAllByText("已采纳")).toHaveLength(1);
    expect(screen.getByText("Current render failure")).toBeTruthy();
  });
});
