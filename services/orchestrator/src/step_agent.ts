import fs from "node:fs";
import { z } from "zod";
import { BANNED_VAGUE_WORDS, formatBomQty, type OperationSliceDto } from "./guardrails";
import { ContextBudgetExceededError, estimatePromptTokenCount } from "./pi_worker";
import type { StepModelSource } from "./models";
import { promptOnce, type PromptOnceOptions } from "./routing_parser";
import type { OperationRouting } from "./server";

/// 智能体只看到本工序的切片、工艺路线行和当前作业内容，不读整份 BOM 或 STEP 树。
export interface StepContext {
  slice: OperationSliceDto;
  op_name?: string;
  routing?: OperationRouting;
  instructions_text: string;
}

export interface ChatTurn {
  role: "user" | "assistant";
  text: string;
}

export interface ChatReply {
  reply: string;
  instructions_text?: string;
}

export interface StreamHooks {
  /// 面向用户的增量文本：生成时是作业内容，对话时是回复正文（不含 JSON 包装）。
  onDelta?: (delta: string) => void;
  signal?: AbortSignal;
}

export interface StepAgent {
  /// `feedback` 是上一稿未通过 G1/G2 校验的原因，首稿为空。
  author(ctx: StepContext, feedback: string[]): Promise<string>;
  chat(ctx: StepContext, history: ChatTurn[], message: string): Promise<ChatReply>;
  /// 与 author 相同，但同时把正在生成的作业内容逐字交给调用方。
  authorStream?(ctx: StepContext, feedback: string[], hooks: StreamHooks): Promise<string>;
  /// 与 chat 相同，但同时把回复正文逐字交给调用方。
  chatStream?(
    ctx: StepContext,
    history: ChatTurn[],
    message: string,
    hooks: StreamHooks,
  ): Promise<ChatReply>;
}

export class AgentReplyError extends Error {
  constructor(reply: string) {
    super(`AGENT_BAD_REPLY: ${reply.slice(0, 200)}`);
    this.name = "AgentReplyError";
  }
}

const TOKEN_LIMIT = 6000;
const CHAT_HISTORY_TURNS = 6;

const SYSTEM_PROMPT =
  "你是装配工艺文件编写助手，负责单道工序的作业内容。只依据给定的工序数据，不编造其中没有的物料、数量或工艺参数。" +
  "你只输出一个 JSON 对象，不输出解释或代码块标记。";

const WRITING_RULES = [
  "作业内容写作规则：",
  "1. 中文祈使句，每行一个动作，行首编号写成“1、”“2、”……",
  "2. 每个物料写成“名称(编码) × 数量 单位”，数量与工序数据逐字一致，一个都不能漏。",
  "3. 工装编码、扭矩、批头照抄原文。",
  "4. 温度、时间、压力等工艺参数只照抄工序数据里已有的值。",
  `5. 禁止出现：${BANNED_VAGUE_WORDS.join("、")}。`,
  "6. 用烙铁焊接的工序写明 430±20 ℃ 与 3-5s；4310 法兰写明 7±0.5 与 26±1 kgf.cm 两段扭矩；互调测试写明 2×43dBm 与 ≥109dBm。",
].join("\n");

function contextPayload(ctx: StepContext): string {
  const { slice } = ctx;
  return JSON.stringify({
    op_code: slice.op_code,
    op_name: ctx.op_name ?? slice.sheet_name,
    critical_station: slice.is_critical_star,
    jig_codes: slice.jig_codes,
    materials: slice.active_parts.map((p) => ({
      code: p.part_code,
      name: p.bom_name,
      qty: formatBomQty(p.station_qty ?? p.bom_qty),
      unit: p.unit,
    })),
    constraints: slice.authorized_constraints
      .filter((c) => c.torque_spec || c.driver_bit)
      .map((c) => ({ part: c.source_id, torque: c.torque_spec, driver_bit: c.driver_bit })),
    warnings: slice.allowed_warnings,
    routing: ctx.routing,
  });
}

function assertBudget(prompt: string): void {
  const tokens = estimatePromptTokenCount(SYSTEM_PROMPT + prompt);
  if (tokens >= TOKEN_LIMIT) {
    throw new ContextBudgetExceededError(tokens);
  }
}

export function buildAuthorPrompt(ctx: StepContext, feedback: string[]): string {
  const prompt = [
    WRITING_RULES,
    `工序数据：${contextPayload(ctx)}`,
    `当前草稿：\n${ctx.instructions_text}`,
    feedback.length ? `上一稿未通过校验，原因：\n${feedback.join("\n")}` : "",
    '在草稿基础上写出完整作业内容，输出 {"instructions_text": "..."}，换行用 \\n。',
  ]
    .filter(Boolean)
    .join("\n\n");
  assertBudget(prompt);
  return prompt;
}

/// 历史从最早的一条开始丢弃，直到提示词落进单工序预算；只剩本轮消息仍超预算时报错。
export function buildChatPrompt(ctx: StepContext, history: ChatTurn[], message: string): string {
  const compose = (turns: ChatTurn[]) =>
    [
      WRITING_RULES,
      `工序数据：${contextPayload(ctx)}`,
      `当前作业内容：\n${ctx.instructions_text}`,
      turns.length
        ? `此前对话：\n${turns.map((t) => `${t.role === "user" ? "工程师" : "助手"}：${t.text}`).join("\n")}`
        : "",
      `工程师：${message}`,
      "用简洁中文回答。需要修改作业内容时，在 instructions_text 给出修改后的完整作业内容，否则给 null。" +
        '输出 {"reply": "...", "instructions_text": "..." 或 null}，换行用 \\n。',
    ]
      .filter(Boolean)
      .join("\n\n");
  let turns = history.slice(-CHAT_HISTORY_TURNS);
  let prompt = compose(turns);
  while (turns.length > 0 && estimatePromptTokenCount(SYSTEM_PROMPT + prompt) >= TOKEN_LIMIT) {
    turns = turns.slice(1);
    prompt = compose(turns);
  }
  assertBudget(prompt);
  return prompt;
}

function parseReply<T>(reply: string, schema: z.ZodType<T>): T {
  const start = reply.indexOf("{");
  const end = reply.lastIndexOf("}");
  if (start < 0 || end <= start) {
    throw new AgentReplyError(reply);
  }
  let value: unknown;
  try {
    value = JSON.parse(reply.slice(start, end + 1));
  } catch {
    throw new AgentReplyError(reply);
  }
  const parsed = schema.safeParse(value);
  if (!parsed.success) {
    throw new AgentReplyError(reply);
  }
  return parsed.data;
}

const AuthorReplySchema = z.object({ instructions_text: z.string().trim().min(1) });
const ChatReplySchema = z.object({
  reply: z.string().trim().min(1),
  instructions_text: z.string().trim().min(1).nullable().optional(),
});

/// 回复是 JSON，界面上要逐字显示的是其中某个字符串字段；只解到当前已到达的部分。
function partialJsonField(buffer: string, field: string): string | null {
  const match = new RegExp(`"${field}"\\s*:\\s*"`).exec(buffer);
  if (!match) return null;
  let i = match.index + match[0].length;
  let out = "";
  while (i < buffer.length) {
    const ch = buffer[i]!;
    if (ch === '"') break;
    if (ch !== "\\") {
      out += ch;
      i += 1;
      continue;
    }
    const esc = buffer[i + 1];
    if (esc === undefined) break;
    if (esc === "n") out += "\n";
    else if (esc === "t") out += "\t";
    else if (esc === "r") out += "\r";
    else if (esc === "b") out += "\b";
    else if (esc === "f") out += "\f";
    else if (esc === "u") {
      if (i + 6 > buffer.length) break;
      const code = Number.parseInt(buffer.slice(i + 2, i + 6), 16);
      if (!Number.isNaN(code)) out += String.fromCharCode(code);
      i += 6;
      continue;
    } else out += esc;
    i += 2;
  }
  return out;
}

class JsonFieldStream {
  private buffer = "";
  private emitted = "";

  constructor(
    private readonly field: string,
    private readonly emit: (delta: string) => void,
  ) {}

  push(delta: string): void {
    this.buffer += delta;
    const value = partialJsonField(this.buffer, this.field);
    if (value === null || value.length <= this.emitted.length) return;
    if (!value.startsWith(this.emitted)) return;
    this.emit(value.slice(this.emitted.length));
    this.emitted = value;
  }
}

export interface PiStepAgentOptions {
  /// 每次调用前解析当前设置的应用级默认模型；返回 undefined 时用 Pi 自己的默认模型。
  resolveModel?: () => Promise<StepModelSource | undefined>;
  /// 按任务返回有序候选模型列表（任务覆盖 -> 全局默认 -> 备用渠道），主模型失败时自动回退。
  resolveModelCandidates?: (task: "step_author" | "step_chat") => Promise<StepModelSource[]>;
}

/// 本机 magpie 网关偶发返回空内容（实测 5 次生成中 2 次为空），仅在完全为空时重试一次。
export async function promptNonEmpty(run: () => Promise<string>): Promise<string> {
  const reply = await run();
  if (reply.trim()) return reply;
  const retried = await run();
  if (retried.trim()) return retried;
  throw new AgentReplyError("EMPTY_REPLY_AFTER_RETRY");
}

/// 内置 Pi：每次调用一个无工具、内存会话的进程内 Pi。
export function createPiStepAgent(scratchDir: string, options: PiStepAgentOptions = {}): StepAgent {
  fs.mkdirSync(scratchDir, { recursive: true });

  const call = async <T>(
    task: "step_author" | "step_chat",
    run: (promptOpts: PromptOnceOptions, emitDelta: (delta: string) => void) => Promise<T>,
    hooks: StreamHooks = {},
  ): Promise<T> => {
    let candidates: StepModelSource[];
    if (options.resolveModelCandidates) {
      candidates = await options.resolveModelCandidates(task);
    } else {
      const single = await options.resolveModel?.();
      candidates = single ? [single] : [];
    }
    if (candidates.length === 0) {
      return run({ onDelta: hooks.onDelta, signal: hooks.signal }, (d) => hooks.onDelta?.(d));
    }
    let lastErr: unknown;
    for (const candidate of candidates) {
      let emitted = false;
      const emitDelta = (delta: string) => {
        emitted = true;
        hooks.onDelta?.(delta);
      };
      try {
        return await run(
          {
            model: candidate.model,
            modelRuntime: candidate.runtime,
            ...(candidate.thinkingLevel ? { thinkingLevel: candidate.thinkingLevel } : {}),
            onDelta: emitDelta,
            signal: hooks.signal,
          },
          emitDelta,
        );
      } catch (err) {
        if (hooks.signal?.aborted || emitted) throw err;
        lastErr = err;
      }
    }
    throw lastErr;
  };

  const author = (ctx: StepContext, feedback: string[], hooks: StreamHooks = {}) => {
    return call(
      "step_author",
      async (promptOpts, emitDelta) => {
        const stream = hooks.onDelta ? new JsonFieldStream("instructions_text", emitDelta) : undefined;
        const reply = await promptNonEmpty(() =>
          promptOnce(SYSTEM_PROMPT, buildAuthorPrompt(ctx, feedback), scratchDir, {
            ...promptOpts,
            onDelta: (delta) => stream?.push(delta),
          }),
        );
        return parseReply(reply, AuthorReplySchema).instructions_text;
      },
      hooks,
    );
  };

  const chat = (ctx: StepContext, history: ChatTurn[], message: string, hooks: StreamHooks = {}) => {
    return call(
      "step_chat",
      async (promptOpts, emitDelta) => {
        const stream = hooks.onDelta ? new JsonFieldStream("reply", emitDelta) : undefined;
        const reply = await promptNonEmpty(() =>
          promptOnce(SYSTEM_PROMPT, buildChatPrompt(ctx, history, message), scratchDir, {
            ...promptOpts,
            onDelta: (delta) => stream?.push(delta),
          }),
        );
        const parsed = parseReply(reply, ChatReplySchema);
        return { reply: parsed.reply, instructions_text: parsed.instructions_text ?? undefined };
      },
      hooks,
    );
  };

  return {
    author: (ctx, feedback) => author(ctx, feedback),
    chat: (ctx, history, message) => chat(ctx, history, message),
    authorStream: (ctx, feedback, hooks) => author(ctx, feedback, hooks),
    chatStream: (ctx, history, message, hooks) => chat(ctx, history, message, hooks),
  };
}
