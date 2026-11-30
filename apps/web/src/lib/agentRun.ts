export type AgentSseEvent =
  | { event: "run_start"; data: { run_id: string; model: string } }
  | { event: "reasoning_delta"; data: { text: string } }
  | { event: "reasoning_end"; data: { ms: number } }
  | { event: "text_delta"; data: { text: string } }
  | { event: "tool_start"; data: { id: string; name: string; label: string; args: unknown } }
  | { event: "tool_end"; data: { id: string; ok: boolean; summary: string; data: unknown; ms: number } }
  | {
      event: "approval";
      data: {
        id: string;
        action: "revise_instructions" | "regenerate" | "highlight_parts";
        op_code: string;
        payload: Record<string, unknown>;
        summary: string;
      };
    }
  | { event: "run_end"; data: { ok: boolean; ms: number } }
  | { event: "error"; data: { code: string; message: string } };

export function formatReasoningDuration(ms?: number): string {
  const seconds = Math.max(0, ms ?? 0) / 1000;
  return `思考了 ${seconds < 10 ? seconds.toFixed(1) : Math.round(seconds)} 秒`;
}

export type AgentRunPart =
  | { kind: "reasoning"; text: string; ms?: number; streaming: boolean }
  | { kind: "text"; text: string }
  | {
      kind: "tool";
      id: string;
      name: string;
      label: string;
      args: unknown;
      state: "running" | "done" | "error";
      summary?: string;
      data?: unknown;
      ms?: number;
    }
  | {
      kind: "approval";
      id: string;
      action: "revise_instructions" | "regenerate" | "highlight_parts";
      op_code: string;
      summary: string;
      payload: Record<string, unknown>;
      state: "pending" | "accepted" | "rejected" | "stale";
      render_status?: "rendering" | "failed";
      error?: string;
    };

export interface AgentRunTurn {
  id: string;
  role: "user" | "assistant";
  status: "running" | "done" | "error";
  parts: AgentRunPart[];
  at?: string;
  afterItemId?: string;
}

export type AgentRunPartGroup =
  | AgentRunPart
  | { kind: "tool_group"; id: string; tools: Extract<AgentRunPart, { kind: "tool" }>[] };

export function applyAgentEvent(turn: AgentRunTurn, event: AgentSseEvent): AgentRunTurn {
  const parts = [...turn.parts];
  const closeParts = (markToolsStopped: boolean) => parts.map((part) => {
    if (part.kind === "reasoning") return { ...part, streaming: false };
    if (markToolsStopped && part.kind === "tool" && part.state === "running") {
      return { ...part, state: "error" as const, summary: "已停止" };
    }
    return part;
  });
  switch (event.event) {
    case "run_start":
      return { ...turn, status: "running" };
    case "reasoning_delta": {
      const last = parts.at(-1);
      if (last?.kind === "reasoning") {
        parts[parts.length - 1] = { ...last, text: last.text + event.data.text, streaming: true };
      } else {
        parts.push({ kind: "reasoning", text: event.data.text, streaming: true });
      }
      return { ...turn, parts, status: "running" };
    }
    case "reasoning_end": {
      let index = -1;
      for (let cursor = parts.length - 1; cursor >= 0; cursor -= 1) {
        if (parts[cursor]?.kind === "reasoning") {
          index = cursor;
          break;
        }
      }
      if (index >= 0) {
        const part = parts[index]!;
        if (part.kind === "reasoning") parts[index] = { ...part, ms: event.data.ms, streaming: false };
      }
      return { ...turn, parts, status: "running" };
    }
    case "text_delta": {
      const last = parts.at(-1);
      if (last?.kind === "text") parts[parts.length - 1] = { ...last, text: last.text + event.data.text };
      else parts.push({ kind: "text", text: event.data.text });
      return { ...turn, parts, status: "running" };
    }
    case "tool_start":
      parts.push({ kind: "tool", ...event.data, state: "running" });
      return { ...turn, parts, status: "running" };
    case "tool_end": {
      let index = -1;
      for (let cursor = parts.length - 1; cursor >= 0; cursor -= 1) {
        const part = parts[cursor];
        if (part?.kind === "tool" && part.id === event.data.id) {
          index = cursor;
          break;
        }
      }
      if (index >= 0) {
        const part = parts[index]!;
        if (part.kind === "tool") {
          parts[index] = {
            ...part,
            state: event.data.ok ? "done" : "error",
            summary: event.data.summary,
            data: event.data.data,
            ms: event.data.ms,
          };
        }
      }
      return { ...turn, parts, status: "running" };
    }
    case "approval":
      parts.push({ kind: "approval", ...event.data, state: "pending" });
      return { ...turn, parts, status: "running" };
    case "run_end":
      return {
        ...turn,
        status: event.data.ok ? "done" : "error",
        parts: closeParts(!event.data.ok),
      };
    case "error":
      parts.push({ kind: "text", text: `${event.data.code}: ${event.data.message}` });
      return {
        ...turn,
        status: "error",
        parts: closeParts(true),
      };
  }
}

export function groupParts(parts: AgentRunPart[]): AgentRunPartGroup[] {
  const groups: AgentRunPartGroup[] = [];
  for (let index = 0; index < parts.length;) {
    const part = parts[index]!;
    if (part.kind !== "tool") {
      groups.push(part);
      index += 1;
      continue;
    }
    const tools: Extract<AgentRunPart, { kind: "tool" }>[] = [];
    while (index < parts.length && parts[index]?.kind === "tool") {
      const tool = parts[index]!;
      if (tool.kind === "tool") tools.push(tool);
      index += 1;
    }
    groups.push({ kind: "tool_group", id: tools[0]?.id ?? `tools-${index}`, tools });
  }
  return groups;
}
