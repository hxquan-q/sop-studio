import fs from "node:fs";
import {
  DefaultResourceLoader,
  SessionManager,
  createAgentSession,
  getAgentDir,
  type AgentSessionEvent,
  type ModelRuntime,
} from "@earendil-works/pi-coding-agent";
import { z } from "zod";

import type { ThinkingLevel } from "./app_settings";

type SessionModel = NonNullable<Parameters<typeof createAgentSession>[0]>["model"];

export interface PromptOnceOptions {
  /// 应用级默认模型；不给时由 Pi 按自己的设置选择。
  model?: SessionModel;
  /// 模型目录必须和 model 来自同一个运行时，否则 provider 认证可能对不上。
  modelRuntime?: ModelRuntime;
  thinkingLevel?: ThinkingLevel;
  /// 助手回复的增量文本，用于 SSE 逐字输出。
  onDelta?: (delta: string) => void;
  onEvent?: (event: AgentSessionEvent) => void;
  signal?: AbortSignal;
}

/// Data rows per Pi call: one call for a whole routing table took ~190 s and ~47k output chars,
/// so the table is split by rows and the chunks run in parallel.
const CHUNK_ROWS = 12;
const HEADER_LINES = 2;
const MAX_PARALLEL = 6;

const SYSTEM_PROMPT =
  "你是工艺路线表格解析器。输入是从 Excel/CSV 展开的制表符分隔文本，单元格内的 \\n 表示换行。" +
  "你只输出一个 JSON 数组，不输出解释或代码块标记。";

const FIELDS_SPEC =
  "每道工序一个对象，字段：op_code(工序号), op_name(工序名称), is_key(是否关键工序, bool), std(工序标准), " +
  "steps(作业内容逐条, 去掉行首编号), materials([{code 物料编码, name 物料名称, qty 数量数字或 null}]), " +
  "tools([{name 设备/工具/辅料名称, qty 数字或 null}]), mutual_checks, self_checks, notes, params(工艺参数) —— 后五项均为字符串数组。" +
  "表里没有的字段给空字符串或空数组，不要编造。";

function leadingNumber(value: unknown): number | null {
  if (typeof value === "number") return value;
  const match = /^\s*(\d+(?:\.\d+)?)/.exec(String(value ?? ""));
  return match ? Number(match[1]) : null;
}

const qty = z.unknown().transform(leadingNumber);
const lines = z
  .union([z.array(z.unknown()), z.string(), z.null()])
  .transform((v) =>
    (Array.isArray(v) ? v.map(String) : String(v ?? "").split("\n")).map((s) => s.trim()).filter(Boolean),
  );

export const RoutingStepSchema = z.object({
  op_code: z.coerce.string().trim().min(1),
  op_name: z.coerce.string().trim(),
  is_key: z.union([z.boolean(), z.string()]).transform((v) => v === true || v === "是"),
  std: z.coerce.string().default(""),
  steps: lines,
  materials: z.array(z.object({ code: z.coerce.string().trim(), name: z.coerce.string().default(""), qty })).default([]),
  tools: z.array(z.object({ name: z.coerce.string().trim(), qty })).default([]),
  mutual_checks: lines,
  self_checks: lines,
  notes: lines,
  params: lines,
});

export type RoutingStep = z.output<typeof RoutingStepSchema>;

function abortError(): Error {
  const error = new Error("The operation was aborted");
  error.name = "AbortError";
  return error;
}

function throwIfAborted(signal?: AbortSignal): void {
  if (signal?.aborted) throw abortError();
}

interface RoutingChunk {
  header: string[];
  rows: string[];
  sheetIndex: number;
}

/// `routing-text` emits `# sheet: <name>` before each sheet; the first lines of a sheet are its
/// title/header rows and are repeated as context in every later chunk of that sheet.
export function splitRoutingText(text: string): RoutingChunk[] {
  const sheets: string[][] = [];
  for (const line of text.split(/\r?\n/)) {
    if (line.startsWith("# sheet:")) {
      sheets.push([line]);
    } else if (line.trim()) {
      sheets.at(-1)?.push(line);
    }
  }
  const chunks: RoutingChunk[] = [];
  for (const [sheetIndex, sheet] of sheets.entries()) {
    const [marker, ...body] = sheet;
    if (body.length === 0) continue;
    const header = [marker!, ...body.slice(0, HEADER_LINES)];
    const data = body.slice(HEADER_LINES);
    chunks.push({ header: [], rows: [...header, ...data.slice(0, CHUNK_ROWS)], sheetIndex });
    for (let i = CHUNK_ROWS; i < data.length; i += CHUNK_ROWS) {
      chunks.push({ header, rows: data.slice(i, i + CHUNK_ROWS), sheetIndex });
    }
  }
  return chunks;
}

function chunkPrompt(chunk: RoutingChunk): string {
  const context = chunk.header.length
    ? `以下表头行仅用于理解各列含义，不要输出表头行里的工序：\n${chunk.header.join("\n")}\n\n需要解析的行：\n`
    : "";
  return `把下面工艺路线行转成 JSON 数组。${FIELDS_SPEC}\n\n${context}${chunk.rows.join("\n")}`;
}

export function extractJsonArray(reply: string): unknown {
  const start = reply.indexOf("[");
  const end = reply.lastIndexOf("]");
  if (start < 0 || end <= start) {
    throw new Error(`Pi reply contains no JSON array: ${reply.slice(0, 200)}`);
  }
  return JSON.parse(reply.slice(start, end + 1));
}

export function extractJsonObject(reply: string): unknown {
  const start = reply.indexOf("{");
  const end = reply.lastIndexOf("}");
  if (start < 0 || end <= start) throw new Error(`Pi reply contains no JSON object: ${reply.slice(0, 200)}`);
  return JSON.parse(reply.slice(start, end + 1));
}

export function assistantEventError(event: AgentSessionEvent): string | null {
  const raw = event as unknown as {
    type?: string;
    message?: { role?: string; stopReason?: string; errorMessage?: string };
    messages?: Array<{ role?: string; stopReason?: string; errorMessage?: string }>;
    error?: { message?: string } | string;
  };
  if (raw.type === "message_end" && raw.message?.role === "assistant" && raw.message.stopReason === "error") {
    return raw.message.errorMessage?.trim() || "Pi assistant stopped with an error";
  }
  if (raw.type === "agent_end" && raw.messages) {
    const message = [...raw.messages].reverse().find((item) => item.role === "assistant");
    if (message?.stopReason === "error") return message.errorMessage?.trim() || "Pi assistant stopped with an error";
  }
  if (raw.error) return (typeof raw.error === "string" ? raw.error : raw.error.message)?.trim() || "Pi agent error";
  return null;
}

type RawRoutingStep = Record<string, unknown>;

function isRawRoutingStep(value: unknown): value is RawRoutingStep {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

function rawOpCode(step: RawRoutingStep): string {
  return String(step.op_code ?? "").trim();
}

function lineValues(value: unknown): unknown[] {
  if (Array.isArray(value)) return value;
  if (value === undefined || value === null || value === "") return [];
  return String(value).split(/\r?\n/);
}

function mergeContinuation(previous: RawRoutingStep, continuation: RawRoutingStep) {
  for (const field of ["steps", "mutual_checks", "self_checks", "notes", "params"] as const) {
    if (continuation[field] !== undefined && continuation[field] !== null) {
      previous[field] = [...lineValues(previous[field]), ...lineValues(continuation[field])];
    }
  }
  for (const field of ["materials", "tools"] as const) {
    if (continuation[field] !== undefined && continuation[field] !== null) {
      const existing = previous[field];
      previous[field] = [
        ...(Array.isArray(existing) ? existing : existing === undefined || existing === null ? [] : [existing]),
        ...(Array.isArray(continuation[field]) ? continuation[field] : [continuation[field]]),
      ];
    }
  }
  for (const field of ["op_name", "std"] as const) {
    const value = continuation[field];
    if ((previous[field] === undefined || previous[field] === "") && value !== undefined) {
      previous[field] = value;
    }
  }
  if (continuation.is_key === true || continuation.is_key === "是") previous.is_key = continuation.is_key;
}

function mergeEmptyOpCodeRows(parts: unknown[][], keepLeading = false): unknown[] {
  const rows: unknown[] = [];
  for (const part of parts) {
    for (const value of part) {
      if (!isRawRoutingStep(value)) {
        rows.push(value);
        continue;
      }
      const step = { ...value };
      const opCode = rawOpCode(step);
      if (!opCode) {
        const previous = rows.at(-1);
        if (isRawRoutingStep(previous) && rawOpCode(previous)) {
          mergeContinuation(previous, step);
        } else if (keepLeading) {
          if (isRawRoutingStep(previous) && !rawOpCode(previous)) {
            mergeContinuation(previous, step);
          } else {
            rows.push(step);
          }
        }
        continue;
      }
      step.op_code = opCode;
      rows.push(step);
    }
  }
  return rows;
}

export function parseChunkRows(reply: string): unknown[] {
  const value = extractJsonArray(reply);
  if (!Array.isArray(value)) throw new Error("Routing response must be a JSON array");
  const rows = mergeEmptyOpCodeRows([value], true);
  rows.forEach((row, index) => {
    if (index === 0 && isRawRoutingStep(row) && !rawOpCode(row)) {
      RoutingStepSchema.parse({
        op_name: "",
        is_key: false,
        std: "",
        steps: [],
        materials: [],
        tools: [],
        mutual_checks: [],
        self_checks: [],
        notes: [],
        params: [],
        ...row,
        op_code: "_continuation",
      });
      return;
    }
    RoutingStepSchema.parse(row);
  });
  return rows;
}

/// One tool-less, in-memory Pi session per call; returns the last assistant text.
export async function promptOnce(
  systemPrompt: string,
  prompt: string,
  scratchDir: string,
  opts: PromptOnceOptions = {},
): Promise<string> {
  const loader = new DefaultResourceLoader({
    cwd: scratchDir,
    agentDir: getAgentDir(),
    noExtensions: true,
    noSkills: true,
    noPromptTemplates: true,
    noThemes: true,
    noContextFiles: true,
    systemPrompt,
  });
  await loader.reload();
  const { session } = await createAgentSession({
    cwd: scratchDir,
    noTools: "all",
    tools: [],
    resourceLoader: loader,
    sessionManager: SessionManager.inMemory(scratchDir),
    ...(opts.model ? { model: opts.model } : {}),
    ...(opts.modelRuntime ? { modelRuntime: opts.modelRuntime } : {}),
    ...(opts.thinkingLevel ? { thinkingLevel: opts.thinkingLevel } : {}),
  });
  let assistantError: string | null = null;
  const unsubscribe = session.subscribe((event) => {
    assistantError = assistantEventError(event) ?? assistantError;
    opts.onEvent?.(event);
    if (event.type === "message_update" && event.assistantMessageEvent.type === "text_delta") {
      opts.onDelta?.(event.assistantMessageEvent.delta);
    }
  });
  const abort = () => void session.abort();
  opts.signal?.addEventListener("abort", abort);
  try {
    throwIfAborted(opts.signal);
    await session.prompt(prompt);
    throwIfAborted(opts.signal);
    if (assistantError) throw new Error(`Pi assistant error: ${assistantError}`);
    return session.getLastAssistantText() ?? "";
  } catch (err) {
    if (opts.signal?.aborted) throw abortError();
    throw err;
  } finally {
    opts.signal?.removeEventListener("abort", abort);
    unsubscribe?.();
    session.dispose();
  }
}

export type ResolveModelCandidates = () => Promise<
  Array<{ model: SessionModel; runtime: ModelRuntime; thinkingLevel?: ThinkingLevel }>
>;

/// 按候选顺序调用模型；主模型失败或输出未通过校验且尚未流式输出时自动回退到下一个备用模型。
export async function promptWithCandidates<T = string>(
  systemPrompt: string,
  prompt: string,
  scratchDir: string,
  resolveCandidates?: ResolveModelCandidates,
  opts: Omit<PromptOnceOptions, "model" | "modelRuntime"> = {},
  parse?: (reply: string) => T,
): Promise<T> {
  const candidates = (await resolveCandidates?.()) ?? [];
  throwIfAborted(opts.signal);
  const finalize = (reply: string): T => (parse ? parse(reply) : (reply as unknown as T));
  if (candidates.length === 0) {
    return finalize(await promptOnce(systemPrompt, prompt, scratchDir, opts));
  }
  let lastErr: unknown;
  for (const candidate of candidates) {
    let emitted = false;
    try {
      const reply = await promptOnce(systemPrompt, prompt, scratchDir, {
        ...opts,
        model: candidate.model,
        modelRuntime: candidate.runtime,
        ...(candidate.thinkingLevel ? { thinkingLevel: candidate.thinkingLevel } : {}),
        onDelta: opts.onDelta
          ? (delta) => {
              emitted = true;
              opts.onDelta?.(delta);
            }
          : undefined,
      });
      return finalize(reply);
    } catch (err) {
      if (opts.signal?.aborted || emitted) throw err;
      lastErr = err;
    }
  }
  throw lastErr;
}

/// The model sees only routing text (never the BOM or STEP tree).
async function parseChunk(
  chunk: RoutingChunk,
  scratchDir: string,
  resolveCandidates?: ResolveModelCandidates,
  signal?: AbortSignal,
): Promise<unknown[]> {
  return promptWithCandidates<unknown[]>(
    SYSTEM_PROMPT,
    chunkPrompt(chunk),
    scratchDir,
    resolveCandidates,
    { signal },
    parseChunkRows,
  );
}

/// A row group split across two chunks yields the same op_code twice; its lists are concatenated.
function mergeByOpCode(parts: RoutingStep[][]): RoutingStep[] {
  const merged = new Map<string, RoutingStep>();
  for (const step of parts.flat()) {
    const prev = merged.get(step.op_code);
    if (!prev) {
      merged.set(step.op_code, step);
      continue;
    }
    for (const key of ["steps", "materials", "tools", "mutual_checks", "self_checks", "notes", "params"] as const) {
      (prev[key] as unknown[]).push(...(step[key] as unknown[]));
    }
  }
  return [...merged.values()];
}

export function mergeRoutingSteps(parts: unknown[][]): RoutingStep[] {
  const normalized = mergeEmptyOpCodeRows(parts);
  return mergeByOpCode([normalized.map((step) => RoutingStepSchema.parse(step))]);
}

export function mergeRoutingStepsBySheet(parts: Array<{ sheetIndex: number; rows: unknown[] }>): RoutingStep[] {
  const grouped = new Map<number, unknown[][]>();
  for (const part of parts) {
    const group = grouped.get(part.sheetIndex) ?? [];
    group.push(part.rows);
    grouped.set(part.sheetIndex, group);
  }
  return mergeByOpCode([...grouped.values()].map(mergeRoutingSteps));
}

export async function parseRoutingText(
  text: string,
  scratchDir: string,
  resolveCandidates?: ResolveModelCandidates,
  signal?: AbortSignal,
): Promise<RoutingStep[]> {
  throwIfAborted(signal);
  fs.mkdirSync(scratchDir, { recursive: true });
  const chunks = splitRoutingText(text);
  if (chunks.length === 0) {
    throw new Error("Routing file contains no data rows");
  }
  const results: unknown[][] = new Array(chunks.length);
  let next = 0;
  const worker = async () => {
    while (next < chunks.length) {
      throwIfAborted(signal);
      const idx = next++;
      results[idx] = await parseChunk(chunks[idx]!, scratchDir, resolveCandidates, signal);
    }
  };
  await Promise.all(Array.from({ length: Math.min(MAX_PARALLEL, chunks.length) }, worker));
  throwIfAborted(signal);
  return mergeRoutingStepsBySheet(
    chunks.map((chunk, index) => ({ sheetIndex: chunk.sheetIndex, rows: results[index]! })),
  );
}
