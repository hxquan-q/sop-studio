// @vitest-environment jsdom

import { cleanup, render } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import { AssignmentTask } from "./AgentChatView";
import { useAgentPipelineStore } from "../store/agentPipeline";
import { useWorkbenchStore } from "../store/workbench";

afterEach(cleanup);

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
});
