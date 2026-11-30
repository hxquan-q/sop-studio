// @vitest-environment jsdom

import { cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { AgentRunPartGroup } from "../../lib/agentRun";
import { AgentToolActivity } from "./agent-tool-activity";

afterEach(cleanup);

function group(name: string, data: unknown): AgentRunPartGroup {
  return {
    kind: "tool_group",
    id: "group-1",
    tools: [{
      kind: "tool",
      id: "tool-1",
      name,
      label: name === "list_operations" ? "列出工序" : "实体查询",
      args: {},
      state: "running",
      data,
    }],
  };
}

describe("AgentToolActivity", () => {
  it("keeps operation links available for bounded list results", () => {
    const onSelect = vi.fn();
    render(
      <AgentToolActivity
        group={group("list_operations", { items: [{ op_code: "A06" }], truncated: true }) as Extract<AgentRunPartGroup, { kind: "tool_group" }>}
        onSelect={onSelect}
      />,
    );

    fireEvent.click(screen.getByRole("button", { name: "查看工位 A06" }));
    expect(onSelect).toHaveBeenCalledWith("A06");
  });

  it("renders body rows from bounded item results", () => {
    render(
      <AgentToolActivity
        group={group("inspect_bodies", { items: [{ name: "ScrewBody", size_mm: [1, 2, 3] }], truncated: true }) as Extract<AgentRunPartGroup, { kind: "tool_group" }>}
        onSelect={() => {}}
      />,
    );

    const table = screen.getByRole("table");
    expect(within(table).getByText("ScrewBody")).toBeTruthy();
    expect(within(table).getByText("1.00 × 2.00 × 3.00")).toBeTruthy();
  });
});
