import { describe, expect, it } from "vitest";
import { applyAgentEvent, formatReasoningDuration, groupParts, type AgentRunTurn } from "./agentRun";

describe("formatReasoningDuration", () => {
  it("keeps one decimal below ten seconds", () => {
    expect(formatReasoningDuration(600)).toBe("思考了 0.6 秒");
    expect(formatReasoningDuration(9500)).toBe("思考了 9.5 秒");
    expect(formatReasoningDuration(10_000)).toBe("思考了 10 秒");
  });
});

function turn(): AgentRunTurn {
  return { id: "run-1", role: "assistant", status: "running", parts: [] };
}

describe("applyAgentEvent", () => {
  it("reduces streamed reasoning, text, tools and approvals into parts", () => {
    let current = turn();
    current = applyAgentEvent(current, { event: "reasoning_delta", data: { text: "先核对 " } });
    current = applyAgentEvent(current, { event: "reasoning_delta", data: { text: "A06" } });
    current = applyAgentEvent(current, { event: "reasoning_end", data: { ms: 1200 } });
    current = applyAgentEvent(current, { event: "text_delta", data: { text: "工序有螺杆。" } });
    current = applyAgentEvent(current, {
      event: "tool_start",
      data: { id: "tool-1", name: "get_operation", label: "查看工序详情", args: { op_code: "A06" } },
    });
    current = applyAgentEvent(current, {
      event: "tool_end",
      data: { id: "tool-1", ok: true, summary: "已读取 A06", data: { op_code: "A06" }, ms: 40 },
    });
    current = applyAgentEvent(current, {
      event: "approval",
      data: {
        id: "proposal-1",
        action: "revise_instructions",
        op_code: "A06",
        summary: "补充扭矩说明",
        payload: { instructions_text: "新文本" },
      },
    });
    current = applyAgentEvent(current, { event: "run_end", data: { ok: true, ms: 2000 } });

    expect(current.status).toBe("done");
    expect(current.parts).toEqual([
      { kind: "reasoning", text: "先核对 A06", ms: 1200, streaming: false },
      { kind: "text", text: "工序有螺杆。" },
      {
        kind: "tool",
        id: "tool-1",
        name: "get_operation",
        label: "查看工序详情",
        args: { op_code: "A06" },
        state: "done",
        summary: "已读取 A06",
        data: { op_code: "A06" },
        ms: 40,
      },
      {
        kind: "approval",
        id: "proposal-1",
        action: "revise_instructions",
        op_code: "A06",
        summary: "补充扭矩说明",
        payload: { instructions_text: "新文本" },
        state: "pending",
      },
    ]);
  });

  it("reduces highlight_parts approval events with their selected part payload", () => {
    const current = applyAgentEvent(turn(), {
      event: "approval",
      data: {
        id: "highlight-1",
        action: "highlight_parts",
        op_code: "A06",
        summary: "A06：建议高亮螺杆",
        payload: {
          parts: [{ part_code: "SCREW-1", bom_name: "螺杆", occurrences: ["Screw_1"] }],
          reason: "调试时便于定位。",
        },
      },
    });
    expect(current.parts[0]).toMatchObject({
      kind: "approval",
      action: "highlight_parts",
      op_code: "A06",
      payload: { parts: [{ part_code: "SCREW-1" }], reason: "调试时便于定位。" },
      state: "pending",
    });
  });

  it("records errors and closes any active reasoning part", () => {
    const current = applyAgentEvent(
      applyAgentEvent(
        applyAgentEvent(turn(), { event: "reasoning_delta", data: { text: "正在思考" } }),
        { event: "tool_start", data: { id: "tool-1", name: "get_operation", label: "查看工序", args: {} } },
      ),
      { event: "error", data: { code: "AGENT_UNAVAILABLE", message: "服务不可用" } },
    );
    expect(current.status).toBe("error");
    expect(current.parts).toEqual([
      { kind: "reasoning", text: "正在思考", streaming: false },
      {
        kind: "tool",
        id: "tool-1",
        name: "get_operation",
        label: "查看工序",
        args: {},
        state: "error",
        summary: "已停止",
      },
      { kind: "text", text: "AGENT_UNAVAILABLE: 服务不可用" },
    ]);
  });

  it("marks running tools stopped when a run ends unsuccessfully", () => {
    const started = applyAgentEvent(turn(), {
      event: "tool_start",
      data: { id: "tool-1", name: "inspect_bodies", label: "实体查询", args: {} },
    });
    const stopped = applyAgentEvent(started, { event: "run_end", data: { ok: false, ms: 1 } });
    expect(stopped.parts[0]).toMatchObject({ kind: "tool", state: "error", summary: "已停止" });
  });
});

describe("groupParts", () => {
  it("groups only consecutive tools into one activity group", () => {
    const grouped = groupParts([
      { kind: "text", text: "先查工序。" },
      { kind: "tool", id: "t1", name: "get_operation", label: "查看工序", args: {}, state: "done" },
      { kind: "tool", id: "t2", name: "inspect_bodies", label: "实体查询", args: {}, state: "done" },
      { kind: "reasoning", text: "还需确认", streaming: true },
      { kind: "tool", id: "t3", name: "search_bom", label: "搜索 BOM", args: {}, state: "running" },
    ]);
    expect(grouped.map((part) => part.kind)).toEqual(["text", "tool_group", "reasoning", "tool_group"]);
    expect(grouped[1]).toMatchObject({ kind: "tool_group", tools: [{ id: "t1" }, { id: "t2" }] });
  });
});
