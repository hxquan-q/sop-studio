import { createHash, randomUUID } from "node:crypto";
import fs from "node:fs";
import path from "node:path";
import {
  DefaultResourceLoader,
  SessionManager,
  createAgentSession,
  defineTool,
  getAgentDir,
  type AgentSession,
  type AgentSessionEvent,
} from "@earendil-works/pi-coding-agent";
import { Type } from "typebox";
import { estimatePromptTokenCount } from "./pi_worker";
import type { StepModelSource } from "./models";
import { resolveSupportingBodyProxies, type EvalBody } from "./op_view";
import {
  envelopeOccurrenceNames,
  groundHighlightPartCodesForOperation,
  listHighlightCandidates,
  operationHighlightText,
  resolveHighlightParts,
} from "./highlight_parts";
import type { StoredJobState, StoredOperationState } from "./server";

export const AGENT_TOOL_NAMES = [
  "job_overview",
  "list_operations",
  "get_operation",
  "search_bom",
  "inspect_bodies",
  "propose_revision",
  "propose_regenerate",
  "propose_highlight",
  "list_highlight_candidates",
] as const;

export type AgentToolName = (typeof AGENT_TOOL_NAMES)[number];
export type AgentProposalAction = "revise_instructions" | "regenerate" | "highlight_parts";

export interface AgentProposal {
  id: string;
  action: AgentProposalAction;
  op_code: string;
  payload: Record<string, unknown>;
  summary: string;
  state: "pending" | "accepted" | "rejected";
  base_instructions_sha256?: string;
  at: string;
}

export type AgentRunPart =
  | { kind: "reasoning"; text: string; ms?: number; streaming?: boolean }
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
      action: AgentProposalAction;
      op_code: string;
      summary: string;
      payload: Record<string, unknown>;
      state: "pending" | "accepted" | "rejected";
    };

export interface StoredAgentChatTurn {
  id: string;
  role: "user" | "assistant";
  parts: AgentRunPart[];
  at: string;
  after_item_id?: string;
}

export type AgentSseEvent =
  | { event: "run_start"; data: { run_id: string; model: string } }
  | { event: "reasoning_delta"; data: { text: string } }
  | { event: "reasoning_end"; data: { ms: number } }
  | { event: "text_delta"; data: { text: string } }
  | { event: "tool_start"; data: { id: string; name: string; label: string; args: unknown } }
  | { event: "tool_end"; data: { id: string; ok: boolean; summary: string; data: unknown; ms: number } }
  | { event: "approval"; data: { id: string; action: AgentProposalAction; op_code: string; payload: Record<string, unknown>; summary: string } }
  | { event: "run_end"; data: { ok: boolean; ms: number } }
  | { event: "error"; data: { code: string; message: string } };

const TOOL_LABEL: Record<AgentToolName, string> = {
  job_overview: "查看作业概览",
  list_operations: "查询工序",
  get_operation: "查看工序详情",
  search_bom: "搜索 BOM",
  inspect_bodies: "SolidCraft 实体查询",
  propose_revision: "提出作业指导修订",
  propose_regenerate: "提出重新生成",
  propose_highlight: "提出工位实体高亮",
  list_highlight_candidates: "列出高亮候选零件",
};

export interface PiEventMapState {
  now: () => number;
  reasoningStartedAt: Map<number, number>;
  toolStartedAt: Map<string, number>;
}

export function createPiEventMapState(now = Date.now): PiEventMapState {
  return { now, reasoningStartedAt: new Map(), toolStartedAt: new Map() };
}

export function enforceAgentToolAllowlist(session: AgentSession): void {
  session.setActiveToolsByName([...AGENT_TOOL_NAMES]);
  const activeNames = session.getActiveToolNames().sort();
  const allowlist = [...AGENT_TOOL_NAMES].sort();
  if (JSON.stringify(activeNames) !== JSON.stringify(allowlist)) {
    throw new Error(`Agent tool allowlist mismatch: ${activeNames.join(",")}`);
  }
}

function serializeBounded(value: unknown, maxLength = 4000): unknown {
  try {
    const serialized = JSON.stringify(value);
    if (serialized.length <= maxLength) return value;
    let preview = serialized.slice(0, maxLength);
    while (JSON.stringify({ truncated: true, preview }).length > maxLength) {
      preview = preview.slice(0, Math.max(0, preview.length - 64));
    }
    return { truncated: true, preview };
  } catch {
    return String(value).slice(0, maxLength);
  }
}

export function boundToolData(value: unknown, maxLength = 3900): unknown {
  for (const [arrayLimit, stringLimit] of [[60, 600], [30, 300], [15, 150], [5, 80]] as const) {
    let truncated = false;
    const visit = (item: unknown, key = ""): unknown => {
      if (typeof item === "string") {
        if (item.length <= stringLimit) return item;
        truncated = true;
        return item.slice(0, stringLimit);
      }
      if (Array.isArray(item)) {
        const limit = /^(?:bodies|installed_bodies)$/u.test(key) ? Math.min(20, arrayLimit) : arrayLimit;
        if (item.length > limit) truncated = true;
        return item.slice(0, limit).map((child) => visit(child));
      }
      if (item && typeof item === "object") {
        const entries = Object.entries(item as Record<string, unknown>);
        if (entries.length > 60) truncated = true;
        return Object.fromEntries(entries.slice(0, 60).map(([childKey, child]) => [childKey, visit(child, childKey)]));
      }
      return item;
    };
    const bounded = visit(value);
    const result = Array.isArray(bounded)
      ? { items: bounded, ...(truncated ? { truncated: true } : {}) }
      : bounded && typeof bounded === "object"
        ? { ...(bounded as Record<string, unknown>), ...(truncated ? { truncated: true } : {}) }
        : { value: bounded, ...(truncated ? { truncated: true } : {}) };
    if (JSON.stringify(result).length <= maxLength) return result;
    truncated = true;
  }
  return { truncated: true };
}

function toolSummary(value: unknown): string {
  if (!value || typeof value !== "object") return "工具执行完成";
  const result = value as { content?: Array<{ text?: string }>; details?: { summary?: unknown } };
  const summary = result.details?.summary ?? result.content?.find((part) => part.text)?.text;
  return typeof summary === "string" ? summary.replace(/\s+/gu, " ").slice(0, 180) : "工具执行完成";
}

export function mapPiEvent(event: AgentSessionEvent, state: PiEventMapState): AgentSseEvent[] {
  if (event.type === "message_update") {
    const update = event.assistantMessageEvent;
    if (update.type === "text_delta") return [{ event: "text_delta", data: { text: update.delta } }];
    if (update.type === "thinking_start") {
      state.reasoningStartedAt.set(update.contentIndex, state.now());
      return [];
    }
    if (update.type === "thinking_delta") return [{ event: "reasoning_delta", data: { text: update.delta } }];
    if (update.type === "thinking_end") {
      const startedAt = state.reasoningStartedAt.get(update.contentIndex) ?? state.now();
      state.reasoningStartedAt.delete(update.contentIndex);
      return [{ event: "reasoning_end", data: { ms: Math.max(0, state.now() - startedAt) } }];
    }
    return [];
  }
  if (event.type === "tool_execution_start") {
    state.toolStartedAt.set(event.toolCallId, state.now());
    const name = AGENT_TOOL_NAMES.includes(event.toolName as AgentToolName)
      ? (event.toolName as AgentToolName)
      : "job_overview";
    return [{
      event: "tool_start",
      data: { id: event.toolCallId, name: event.toolName, label: TOOL_LABEL[name], args: serializeBounded(event.args) },
    }];
  }
  if (event.type === "tool_execution_end") {
    const startedAt = state.toolStartedAt.get(event.toolCallId) ?? state.now();
    state.toolStartedAt.delete(event.toolCallId);
    const result = event.result as unknown;
    const resultRecord = result && typeof result === "object" ? result as { details?: unknown } : undefined;
    const details = resultRecord?.details as { approval?: AgentProposal; data?: unknown } | undefined;
    const toolEnd: AgentSseEvent = {
      event: "tool_end",
      data: {
        id: event.toolCallId,
        ok: !event.isError,
        summary: toolSummary(result),
        data: boundToolData(details?.data ?? result),
        ms: Math.max(0, event.durationMs ?? state.now() - startedAt),
      },
    };
    if (!details?.approval) return [toolEnd];
    const approval = details.approval;
    return [
      toolEnd,
      {
        event: "approval",
        data: {
          id: approval.id,
          action: approval.action,
          op_code: approval.op_code,
          payload: approval.payload,
          summary: approval.summary,
        },
      },
    ];
  }
  return [];
}

const truncate = (value: unknown, max = 240): string =>
  readableValue(value).slice(0, max);

function readableValue(value: unknown): string {
  if (Array.isArray(value)) return value.map(readableValue).join("；");
  if (value && typeof value === "object") {
    const record = value as Record<string, unknown>;
    if (typeof record.name === "string") {
      const qty = record.qty == null ? "" : ` × ${readableValue(record.qty)}`;
      const unit = typeof record.unit === "string" && record.unit ? ` ${record.unit}` : "";
      return `${record.name}${qty}${unit}`;
    }
    return Object.entries(record).map(([key, item]) => `${key}：${readableValue(item)}`).join("，");
  }
  return String(value ?? "");
}

function isSigned(op: StoredOperationState): boolean {
  return Boolean(op.signoff?.process_engineer && op.signoff.quality_engineer);
}

export function jobOverview(job: StoredJobState) {
  const operations = [...job.operations.values()];
  const blockers = [...job.operations.entries()].flatMap(([opCode, op]) => [
    ...(op.generation?.state === "queued" || op.generation?.state === "running"
      ? [`${opCode}: agent generation in progress`]
      : []),
    ...(op.generation?.state === "failed" ? [`${opCode}: agent generation failed`] : []),
    ...(op.slice.ambiguity_flag ? [`${opCode}: unresolved ambiguity_flag`] : []),
    ...(op.slice.quality_flags.length
      ? [`${opCode}: unresolved quality_flags [${op.slice.quality_flags.join(", ")}]`]
      : []),
    ...(!op.scorecard.allPassed ? [`${opCode}: guardrail scorecard G1-G4 not all passed`] : []),
    ...(op.slice.is_critical_star && !isSigned(op)
      ? [`${opCode}: critical ★ station requires dual engineer sign-off`]
      : []),
  ]);
  return {
    job_id: job.job_id,
    bom_version: job.bom_version,
    operation_count: operations.length,
    critical_count: operations.filter((op) => op.slice.is_critical_star).length,
    generated_count: operations.filter((op) => op.generation?.state === "done").length,
    signed_count: operations.filter(isSigned).length,
    release_blockers: blockers.slice(0, 20),
  };
}

export function listOperations(
  job: StoredJobState,
  filter: "all" | "unsigned" | "failed" | "critical",
) {
  return [...job.operations.entries()]
    .filter(([, op]) =>
      filter === "all" ||
      (filter === "unsigned" && !isSigned(op)) ||
      (filter === "failed" && op.generation?.state === "failed") ||
      (filter === "critical" && op.slice.is_critical_star),
    )
    .slice(0, 60)
    .map(([opCode, op]) => ({
      op_code: opCode,
      name: op.op_name ?? op.slice.sheet_name,
      critical: op.slice.is_critical_star,
      generation_state: op.generation?.state ?? "done",
      gates_passed: Object.values(op.scorecard.gates).filter((gate) => gate.passed).length,
      signed: isSigned(op),
    }));
}

export function getOperation(job: StoredJobState, opCode: string) {
  const op = job.operations.get(opCode);
  if (!op) return null;
  return {
    op_code: opCode,
    name: op.op_name ?? op.slice.sheet_name,
    routing: Object.fromEntries(
      Object.entries({ ...op.routing, steps: op.routing_steps ?? [] }).map(([key, value]) => [key, truncate(value, 500)]),
    ),
    instructions_text: op.candidate.instructions_text.slice(0, 1500),
    active_parts: op.slice.active_parts.map((part) => ({
      part_code: part.part_code,
      name: part.bom_name || part.step_product_name || part.part_code,
      qty: part.station_qty ?? part.bom_qty,
      occurrence_count: part.occurrences.length,
      occurrences: part.occurrences.slice(0, 3),
    })),
    gates: Object.fromEntries(
      Object.entries(op.scorecard.gates).map(([key, gate]) => [key, { passed: gate.passed, reasons: gate.reasons.slice(0, 5) }]),
    ),
  };
}

export function searchBom(job: StoredJobState, query: string) {
  const needle = query.trim().toLocaleLowerCase();
  if (!needle) return [];
  const parts = new Map<string, { part_code: string; name: string; ops: Array<{ op_code: string; qty: number; unit: string }> }>();
  for (const [opCode, op] of job.operations) {
    for (const part of op.slice.active_parts) {
      if (!`${part.part_code} ${part.bom_name}`.toLocaleLowerCase().includes(needle)) continue;
      const row = parts.get(part.part_code) ?? {
        part_code: part.part_code,
        name: part.bom_name || part.step_product_name || part.part_code,
        ops: [],
      };
      row.ops.push({ op_code: opCode, qty: part.station_qty ?? part.bom_qty, unit: part.unit });
      parts.set(part.part_code, row);
    }
  }
  return [...parts.values()].slice(0, 20);
}

export function inspectBodies(
  job: StoredJobState,
  bodies: EvalBody[] | null,
  options: { part_code?: string; op_code?: string },
) {
  if (!bodies?.length) {
    return { ok: false, summary: "该作业没有 SolidCraft 解析结果", solidcraft_count: 0, count: 0, bodies: [], union: null };
  }
  const operation = options.op_code ? job.operations.get(options.op_code) : undefined;
  const names = options.op_code
    ? new Set(operation?.slice.active_parts.flatMap((part) => part.occurrences) ?? [])
    : undefined;
  const codes = options.part_code
    ? new Set([...job.operations.values()]
        .flatMap((op) => op.slice.active_parts.filter((part) => part.part_code === options.part_code).flatMap((part) => part.occurrences)))
    : undefined;
  const matched = bodies.filter((body) => body.bbox && (!names || names.has(body.name)) && (!codes || codes.has(body.name)));
  const reportInstalled = operation?.slice.active_parts.length === 0;
  const historicalNames = reportInstalled ? new Set(operation.slice.historical_occurrences) : undefined;
  const installed = historicalNames
    ? bodies.filter((body) => body.bbox && historicalNames.has(body.name) && (!codes || codes.has(body.name)))
    : [];
  const mins = [Infinity, Infinity, Infinity];
  const maxs = [-Infinity, -Infinity, -Infinity];
  for (const body of matched) {
    for (let axis = 0; axis < 3; axis += 1) {
      mins[axis] = Math.min(mins[axis]!, body.bbox!.min[axis]!);
      maxs[axis] = Math.max(maxs[axis]!, body.bbox!.max[axis]!);
    }
  }
  return {
    ok: true,
    summary: reportInstalled
      ? `SolidCraft 解析共 ${bodies.length} 个实体；本工序无物料，${matched.length} 个实体；已有安装实体 ${installed.length} 个`
      : `匹配到 ${matched.length} 个实体`,
    solidcraft_count: bodies.length,
    count: matched.length,
    ...(reportInstalled
      ? {
          installed_count: installed.length,
          installed_bodies: installed.slice(0, 20).map((body) => ({
            name: body.name,
            bbox_mm: body.bbox,
            size_mm: body.bbox!.min.map((value, index) => body.bbox!.max[index]! - value),
          })),
        }
      : {}),
    bodies: matched.slice(0, 20).map((body) => ({
      name: body.name,
      bbox_mm: body.bbox,
      size_mm: body.bbox!.min.map((value, index) => body.bbox!.max[index]! - value),
    })),
    union: matched.length ? { min: mins, max: maxs, size: mins.map((value, index) => maxs[index]! - value) } : null,
  };
}

type ToolOutput = { content: Array<{ type: "text"; text: string }>; details: Record<string, unknown> };

export function toolOutput(summary: string, data: unknown): ToolOutput {
  const boundedSummary = summary.slice(0, 180);
  const boundedData = boundToolData(data, 3999 - boundedSummary.length);
  const serialized = JSON.stringify(boundedData);
  return {
    content: [{ type: "text", text: `${boundedSummary}\n${serialized}` }],
    details: { summary: boundedSummary, data: boundedData },
  };
}

export function createAgentTools(
  job: StoredJobState,
  options: {
    loadBodies: () => Promise<EvalBody[] | null>;
    persist: (job: StoredJobState) => void;
  },
) {
  return [
    defineTool({
      name: "job_overview",
      label: TOOL_LABEL.job_overview,
      description: "查询当前作业的 BOM 版本、工序、关键工序、生成、签署和放行阻塞概况。",
      parameters: Type.Object({}),
      async execute() {
        const data = jobOverview(job);
        return toolOutput(`作业 ${data.job_id}：${data.operation_count} 道工序，${data.signed_count} 道已签署`, data);
      },
    }),
    defineTool({
      name: "list_operations",
      label: TOOL_LABEL.list_operations,
      description: "列出工序，可按全部、未签署、生成失败或关键工序筛选，最多返回 60 道。",
      parameters: Type.Object({
        filter: Type.Union([
          Type.Literal("all"),
          Type.Literal("unsigned"),
          Type.Literal("failed"),
          Type.Literal("critical"),
        ]),
      }),
      async execute(_id, params) {
        const rows = listOperations(job, params.filter);
        return toolOutput(`找到 ${rows.length} 道工序`, rows);
      },
    }),
    defineTool({
      name: "get_operation",
      label: TOOL_LABEL.get_operation,
      description: "查看单道工序的工艺路线、作业内容、物料和 G1–G4 状态。",
      parameters: Type.Object({ op_code: Type.String() }),
      async execute(_id, params) {
        const data = getOperation(job, params.op_code);
        return toolOutput(data ? `已读取工序 ${params.op_code}` : `未找到工序 ${params.op_code}`, data);
      },
    }),
    defineTool({
      name: "search_bom",
      label: TOOL_LABEL.search_bom,
      description: "按物料编码或名称搜索当前作业的 BOM。",
      parameters: Type.Object({ query: Type.String() }),
      async execute(_id, params) {
        const rows = searchBom(job, params.query);
        return toolOutput(`找到 ${rows.length} 种匹配物料`, rows);
      },
    }),
    defineTool({
      name: "inspect_bodies",
      label: TOOL_LABEL.inspect_bodies,
      description: "查询 SolidCraft 解析实体总数及边界框；count 是筛选匹配数，solidcraft_count 是解析总数。",
      parameters: Type.Object({
        part_code: Type.Optional(Type.String()),
        op_code: Type.Optional(Type.String()),
      }),
      async execute(_id, params) {
        const result = inspectBodies(job, await options.loadBodies(), params);
        return toolOutput(result.summary, result);
      },
    }),
    defineTool({
      name: "propose_revision",
      label: TOOL_LABEL.propose_revision,
      description: "为单道工序提交待审批的作业指导修改建议，不会直接修改作业。用户明确要求改写、润色或写清楚作业内容时，应在查询工序后直接提交建议，不要先征求是否提交。",
      parameters: Type.Object({
        op_code: Type.String(),
        instructions_text: Type.String(),
        reason: Type.String(),
      }),
      async execute(_id, params) {
        const op = job.operations.get(params.op_code);
        if (!op) return toolOutput(`未找到工序 ${params.op_code}`, { ok: false });
        const proposal: AgentProposal = {
          id: randomUUID(),
          action: "revise_instructions",
          op_code: params.op_code,
          payload: {
            old_instructions_text: op.candidate.instructions_text.slice(0, 4000),
            instructions_text: params.instructions_text.slice(0, 4000),
            reason: params.reason.slice(0, 500),
          },
          summary: `${params.op_code}：${params.reason.slice(0, 160)}`,
          state: "pending",
          base_instructions_sha256: createHash("sha256").update(op.candidate.instructions_text).digest("hex"),
          at: new Date().toISOString(),
        };
        job.agent_proposals ??= {};
        job.agent_proposals[proposal.id] = proposal;
        options.persist(job);
        return {
          content: [{ type: "text", text: proposal.summary }],
          details: { summary: proposal.summary, data: proposal, approval: proposal },
        };
      },
    }),
    defineTool({
      name: "propose_regenerate",
      label: TOOL_LABEL.propose_regenerate,
      description: "提出重新生成单道工序作业内容的建议，不会直接触发生成。",
      parameters: Type.Object({ op_code: Type.String(), reason: Type.String() }),
      async execute(_id, params) {
        if (!job.operations.has(params.op_code)) return toolOutput(`未找到工序 ${params.op_code}`, { ok: false });
        const proposal: AgentProposal = {
          id: randomUUID(),
          action: "regenerate",
          op_code: params.op_code,
          payload: { reason: params.reason.slice(0, 500) },
          summary: `${params.op_code}：${params.reason.slice(0, 160)}`,
          state: "pending",
          at: new Date().toISOString(),
        };
        job.agent_proposals ??= {};
        job.agent_proposals[proposal.id] = proposal;
        options.persist(job);
        return {
          content: [{ type: "text", text: proposal.summary }],
          details: { summary: proposal.summary, data: proposal, approval: proposal },
        };
      },
    }),
    defineTool({
      name: "list_highlight_candidates",
      label: TOOL_LABEL.list_highlight_candidates,
      description: "只读列出无物料工序已安装的高亮候选零件，最多 80 项，并标记包络件。",
      parameters: Type.Object({ op_code: Type.String() }),
      async execute(_id, params) {
        const operation = job.operations.get(params.op_code);
        if (!operation) return toolOutput(`未找到工序 ${params.op_code}`, { ok: false, code: "OP_NOT_FOUND" });
        if (operation.slice.active_parts.length > 0) {
          return toolOutput("只有无物料工序可以查询高亮候选", { ok: false, code: "HIGHLIGHT_REQUIRES_PROCESS_ONLY" });
        }
        const bodies = await options.loadBodies();
        if (!bodies) return toolOutput("SolidCraft eval 不可用", { ok: false, code: "SOLIDCRAFT_EVAL_UNAVAILABLE" });
        const candidates = listHighlightCandidates(job, params.op_code, bodies);
        return toolOutput(`找到 ${candidates.length} 个已安装高亮候选零件`, {
          op_code: params.op_code,
          candidates,
        });
      },
    }),
    defineTool({
      name: "propose_highlight",
      label: TOOL_LABEL.propose_highlight,
      description: "为没有当前物料的工序提交已安装实体高亮建议，不会改变工序物料或数量；必须只选择历史已安装的实体。",
      parameters: Type.Object({
        op_code: Type.String(),
        part_codes: Type.Array(Type.String(), { minItems: 1, maxItems: 20 }),
        reason: Type.String(),
      }),
      async execute(_id, params) {
        const bodies = await options.loadBodies();
        if (!bodies) return toolOutput("SolidCraft eval 不可用", { ok: false, code: "SOLIDCRAFT_EVAL_UNAVAILABLE" });
        const validatedSelection = resolveHighlightParts(job, params.op_code, params.part_codes, bodies);
        if (!validatedSelection.ok) return toolOutput(validatedSelection.message, { ok: false, code: validatedSelection.code });
        const operation = job.operations.get(params.op_code)!;
        const groundedCodes = groundHighlightPartCodesForOperation(
          listHighlightCandidates(job, params.op_code, bodies),
          operationHighlightText(operation),
          params.part_codes,
        );
        const codesChanged = groundedCodes.length !== params.part_codes.length ||
          groundedCodes.some((code, index) => code !== params.part_codes[index]);
        const selection = codesChanged
          ? resolveHighlightParts(job, params.op_code, groundedCodes, bodies)
          : validatedSelection;
        if (!selection.ok) return toolOutput(selection.message, { ok: false, code: selection.code });
        const proxyBodies = resolveSupportingBodyProxies(
          bodies,
          job.operations.get(params.op_code)?.slice.historical_occurrences ?? [],
          selection.parts,
          envelopeOccurrenceNames(job, params.op_code, bodies),
        );
        const proposal: AgentProposal = {
          id: randomUUID(),
          action: "highlight_parts",
          op_code: params.op_code,
          payload: {
            parts: selection.parts,
            reason: params.reason.slice(0, 500),
            proxy_count: new Set(proxyBodies.map(({ body }) => body)).size,
          },
          summary: `${params.op_code}：建议高亮 ${selection.parts.length} 个零件`,
          state: "pending",
          at: new Date().toISOString(),
        };
        job.agent_proposals ??= {};
        job.agent_proposals[proposal.id] = proposal;
        options.persist(job);
        return {
          content: [{ type: "text", text: proposal.summary }],
          details: { summary: proposal.summary, data: proposal, approval: proposal },
        };
      },
    }),
  ];
}

const AGENT_SYSTEM_PROMPT =
  "你是面向制造业 SOP 作业指导书的助手，正在协助处理当前作业。必须先调用工具查询事实，不得猜测工序、物料、尺寸、数量或参数；只根据工具结果回答。通常用不超过 6 行的短句或要点回答，除非用户要求详细说明；简短回答不要加标题。用户明确要求修改、润色或写清楚某工序的作业内容时，查询该工序后应基于已知事实直接调用 propose_revision 提交完整候选文本，不要先询问是否提交建议；该工具只创建待审批提案，不会修改作业内容，是否采纳由人工决定。用户询问无物料工序应关注哪些已安装实体时，先用 list_highlight_candidates 查询可选零件，再用 propose_highlight 提交可视化建议；该工具只创建待审批提案，不影响工序物料。调用 propose_* 后仅用不超过两句话提示用户查看提案卡，不要重述提案内容。只有缺少关键事实导致无法安全改写时才先提问。用户明确要求重新生成时，查询该工序后调用 propose_regenerate 提交建议。你不能签署、不能放行，也不能声称已签署或已放行。";

export function buildAgentPrompt(
  job: StoredJobState,
  message: string,
  opCode?: string,
): string {
  const history = (job.agent_chat ?? [])
    .slice(-8)
    .map((turn) => {
      const text = turn.parts
        .filter((part) => part.kind === "text")
        .map((part) => part.text)
        .join(" ")
        .slice(0, 800);
      return text ? `${turn.role === "user" ? "用户" : "助手"}：${text}` : "";
    })
    .filter(Boolean);
  const prompt = [
    history.length ? `最近对话（仅文本）：\n${history.join("\n")}` : "",
    opCode ? `用户提到的工序提示：${opCode}。仍须用工具核对工序。` : "",
    `用户：${message}`,
  ].filter(Boolean).join("\n\n");
  if (estimatePromptTokenCount(AGENT_SYSTEM_PROMPT + prompt) >= 6000) {
    throw Object.assign(new Error("Agent 对话超过 6000 token 上限"), { code: "CONTEXT_BUDGET_EXCEEDED" });
  }
  return prompt;
}

export async function loadEvalBodies(evalPath?: string): Promise<EvalBody[] | null> {
  if (!evalPath || !fs.existsSync(evalPath)) return null;
  try {
    const parsed = JSON.parse(fs.readFileSync(evalPath, "utf8")) as { bodies?: EvalBody[] };
    return Array.isArray(parsed.bodies) ? parsed.bodies : null;
  } catch {
    return null;
  }
}

export function resolveJobEvalPath(job: StoredJobState, dataRoot: string): string | undefined {
  const reference = job.view_plan?.stp_path ?? job.eval_path;
  const pathApi = reference?.includes("\\") ? path.win32 : path;
  const ingestId = reference ? pathApi.basename(pathApi.dirname(reference)) : "";
  const candidates = [
    /^[\da-f-]+$/iu.test(ingestId) ? path.join(dataRoot, "ingest", ingestId, "eval.json") : undefined,
    job.eval_path,
    job.view_plan ? pathApi.join(pathApi.dirname(job.view_plan.stp_path), "eval.json") : undefined,
  ];
  return candidates.find((candidate): candidate is string => Boolean(candidate && fs.existsSync(candidate)));
}

export async function runAgentTurn(options: {
  job: StoredJobState;
  message: string;
  opCode?: string;
  scratchDir: string;
  resolveModels: () => Promise<StepModelSource[]>;
  loadBodies: () => Promise<EvalBody[] | null>;
  persist: (job: StoredJobState) => void;
  signal: AbortSignal;
  onEvent: (event: AgentSseEvent) => void;
}): Promise<void> {
  const prompt = buildAgentPrompt(options.job, options.message, options.opCode);
  fs.mkdirSync(options.scratchDir, { recursive: true });
  const runId = randomUUID();
  const startedAt = Date.now();
  const candidates = await options.resolveModels();
  const attempts: Array<StepModelSource | undefined> = candidates.length ? candidates : [undefined];
  let emitted = false;
  let lastError: unknown;
  for (const candidate of attempts) {
    if (options.signal.aborted) return;
    let session: Awaited<ReturnType<typeof createAgentSession>>["session"] | undefined;
    let unsubscribe: (() => void) | undefined;
    let removeAbortListener: (() => void) | undefined;
    try {
      const loader = new DefaultResourceLoader({
        cwd: options.scratchDir,
        agentDir: getAgentDir(),
        noExtensions: true,
        noSkills: true,
        noPromptTemplates: true,
        noThemes: true,
        noContextFiles: true,
        systemPrompt: AGENT_SYSTEM_PROMPT,
      });
      await loader.reload();
      const tools = createAgentTools(options.job, {
        loadBodies: options.loadBodies,
        persist: options.persist,
      });
      ({ session } = await createAgentSession({
        cwd: options.scratchDir,
        noTools: "all",
        tools: [...AGENT_TOOL_NAMES],
        customTools: tools,
        resourceLoader: loader,
        sessionManager: SessionManager.inMemory(options.scratchDir),
        ...(candidate ? { model: candidate.model, modelRuntime: candidate.runtime } : {}),
        ...((candidate?.thinkingLevel ?? (candidate?.model.reasoning ? "low" : undefined))
          ? { thinkingLevel: candidate!.thinkingLevel ?? "low" }
          : {}),
      }));
      enforceAgentToolAllowlist(session);
      const abortSession = () => {
        if (session) void session.abort();
      };
      options.signal.addEventListener("abort", abortSession);
      removeAbortListener = () => options.signal.removeEventListener("abort", abortSession);
      if (options.signal.aborted) {
        abortSession();
        return;
      }
      const state = createPiEventMapState();
      unsubscribe = session.subscribe((piEvent) => {
        const mapped = mapPiEvent(piEvent, state);
        if (!mapped.length) return;
        if (!emitted) {
          emitted = true;
          options.onEvent({
            event: "run_start",
            data: { run_id: runId, model: candidate?.model.id ?? "default" },
          });
        }
        for (const event of mapped) options.onEvent(event);
      });
      await session.prompt(prompt);
      if (options.signal.aborted) {
        if (emitted) options.onEvent({ event: "run_end", data: { ok: false, ms: Date.now() - startedAt } });
        return;
      }
      if (!emitted) {
        emitted = true;
        options.onEvent({
          event: "run_start",
          data: { run_id: runId, model: candidate?.model.id ?? "default" },
        });
      }
      options.onEvent({ event: "run_end", data: { ok: true, ms: Date.now() - startedAt } });
      return;
    } catch (error) {
      lastError = error;
      if (options.signal.aborted) {
        if (emitted) options.onEvent({ event: "run_end", data: { ok: false, ms: Date.now() - startedAt } });
        return;
      }
      if (emitted) {
        options.onEvent({
          event: "error",
          data: { code: "AGENT_UNAVAILABLE", message: error instanceof Error ? error.message : String(error) },
        });
        options.onEvent({ event: "run_end", data: { ok: false, ms: Date.now() - startedAt } });
        return;
      }
    } finally {
      removeAbortListener?.();
      unsubscribe?.();
      session?.dispose();
    }
  }
  options.onEvent({
    event: "error",
    data: {
      code: "AGENT_UNAVAILABLE",
      message: lastError instanceof Error ? lastError.message : String(lastError ?? "No model candidates"),
    },
  });
  options.onEvent({ event: "run_end", data: { ok: false, ms: Date.now() - startedAt } });
}
