import type { Actor } from "../model/Actor";
import type { AnswerChoice } from "../model/AnswerChoice";
import type { AskOption } from "../model/AskOption";
import type { CadRenderQuestion } from "../model/CadRenderQuestion";
import type { CadSelectionQuestion } from "../model/CadSelectionQuestion";
import type { ChatEvent } from "../model/ChatEvent";
import type { ChatMode } from "../model/ChatMode";
import type { JobState } from "../model/JobState";
import type { LedgerTask } from "../model/LedgerTask";
import type { ModelRef } from "../model/ModelRef";
import type { PageWrite } from "../model/PageWrite";
import type { RepeatedCall } from "../model/RepeatedCall";
import type { SubAgentInfo } from "../model/SubAgentInfo";
import type { StudioArtifact } from "../model/StudioArtifact";
import type { ToolOutcome } from "../model/ToolOutcome";
import type { Turn } from "../model/Turn";
import type { TurnOutcome } from "../model/TurnOutcome";
import type { WorkbookArtifact } from "../model/WorkbookArtifact";
import type { UserMessage } from "../model/UserMessage";

export type ToolCall = {
  callId: string;
  conversationId: string;
  turnId?: string;
  renderJobId?: string;
  cadQuestion?: CadRenderQuestion;
  tool: string;
  title: string;
  startedAt: string;
  finishedAt?: string;
  outcome?: ToolOutcome;
  pages?: string[];
};

/** 回答里的一段：主 Agent 或子 Agent 的公开回复、执行状态、工具，以及 Studio 插进来的卡片。 */
export type ChatArtifact = { kind: "panel"; write: PageWrite } | { kind: "workbook"; workbook: WorkbookArtifact };
export type Block =
  | { kind: "files"; key: string; conversationId: string; files: StudioArtifact[] }
  | { kind: "artifact"; key: string; conversationId: string; artifact: ChatArtifact }
  | { kind: "thought"; key: string; startedAt: string; endedAt?: string }
  | { kind: "permissionDenied"; key: string }
  | { kind: "reply"; key: string; text: string }
  | { kind: "tools"; key: string; calls: ToolCall[] }
  | { kind: "agents"; key: string; ids: string[] }
  | { kind: "job"; key: string; jobKey: string }
  | { kind: "ask"; key: string; questionId: string }
  /** `superseded`：之后又交了新计划，这份不能再确认。 */
  | { kind: "plan"; key: string; taskIds: string[]; approved: boolean; superseded: boolean }
  | { kind: "stall"; key: string; idleSecs: number; repeat?: RepeatedCall; open: boolean }
  | { kind: "error"; key: string; message: string; provider?: string };

/** 一轮里按顺序出现的东西：回答的各段、工程师中途插的话、上下文整理的分隔。 */
export type Part = Block | { kind: "steer"; key: string; message: UserMessage } | { kind: "compacted"; key: string };

export type TurnView = {
  id: string;
  message: UserMessage;
  mode: ChatMode;
  model: ModelRef;
  startedAt: string;
  finishedAt?: string;
  outcome?: TurnOutcome;
  parts: Part[];
  executionObserved: boolean;
  /** 本轮写入，按写入先后。 */
  writes: PageWrite[];
  conflicts: { pageId: string; by: Actor }[];
  /** 结束时记下的页数和格数。 */
  pages: string[];
  cells: number;
  /** 整轮撤回的格数。 */
  reverted?: number;
};

export type AgentView = { info: SubAgentInfo; blocks: Block[] };
export type JobView = { id: string; conversationId: string; turnId?: string; title: string; done: number; total: number; state: JobState };
export type AskView = {
  prompt: string; options: AskOption[]; conversationId: string; seq: number; turnId?: string; answer?: AnswerChoice;
  cadSelection?: CadSelectionQuestion; superseded?: boolean;
};

export function matchesCadQuestion(ask: AskView | undefined, call: ToolCall, target: CadRenderQuestion) {
  const scope = ask?.cadSelection;
  return call.turnId !== undefined && ask?.conversationId === call.conversationId && ask.turnId === call.turnId &&
    scope?.projectId === target.projectId && scope.operationId === target.operationId &&
    scope.pageId === target.pageId && scope.materialSeq === target.materialSeq;
}

/** 不属于哪一轮的事件，如应用重启后补记的错误。 */
export type Item = { kind: "turn"; turn: TurnView } | { kind: "loose"; block: Block };

export type Replay = {
  items: Item[];
  agents: Record<string, AgentView>;
  jobs: Record<string, JobView>;
  asks: Record<string, AskView>;
  /** 账本，按第一次出现的先后。 */
  tasks: LedgerTask[];
  /** 进行中的一轮。 */
  running?: TurnView;
  /** 进行中的一轮因空转暂停，等工程师继续或停止。 */
  stalled: boolean;
  /** 已处理到的最后一个事件序号。 */
  seq: number;
};

export function scopedJobKey(conversationId: string, turnId: string | undefined, jobId: string) {
  return JSON.stringify([conversationId, turnId, jobId]);
}

/** 把一个对话的事件按序号重放成界面上的对话历史。 */
export function replay(events: readonly ChatEvent[]): Replay {
  const items: Item[] = [];
  const turns = new Map<string, TurnView>();
  const agents: Record<string, AgentView> = {};
  const jobs: Record<string, JobView> = Object.create(null);
  const asks: Record<string, AskView> = {};
  const latestCad = new Map<string, AskView>();
  const tasks = new Map<string, LedgerTask>();
  const calls = new Map<string, ToolCall>();
  const panels = new Map<string, Extract<ChatArtifact, { kind: "panel" }>>();
  let lastPlan: Extract<Block, { kind: "plan" }> | undefined;
  let seq = 0;

  for (const event of events) {
    if (event.seq <= seq) continue;
    seq = event.seq;
    const { body, actor } = event;
    const key = String(event.seq);
    const turn = event.turnId === undefined ? undefined : turns.get(event.turnId);
    const sub = actor.kind === "subAgent" ? agents[actor.agentId] : undefined;
    // 子 Agent 说的话和用的工具归到它自己名下，其余进本轮，没有轮次的单独成条。
    const blocks: Part[] | undefined = sub?.blocks ?? turn?.parts;
    const push = (block: Block) => {
      if (blocks) blocks.push(block);
      else items.push({ kind: "loose", block });
    };
    const last = blocks?.at(-1);
    const activity = publicActivity(body);
    const modelWorking = activity === "modelWorking";
    if (last?.kind === "thought" && last.endedAt === undefined && !modelWorking) last.endedAt = event.at;
    if (modelWorking) {
      if (last?.kind !== "thought" || last.endedAt !== undefined) {
        push({ kind: "thought", key, startedAt: event.at });
      }
      continue;
    }
    if (activity === "toolPermissionDenied") {
      if (last?.kind !== "permissionDenied") push({ kind: "permissionDenied", key });
      continue;
    }
    const callKey = (id: string, owner: string) => JSON.stringify([event.conversationId, event.turnId, owner, id]);
    const owner = actor.kind === "subAgent" ? `subAgent:${actor.agentId}` : actor.kind;

    switch (body.kind) {
      case "turnStarted": {
        const view: TurnView = {
          id: event.turnId ?? key,
          message: body.message,
          mode: body.mode,
          model: body.model,
          startedAt: event.at,
          parts: [],
          executionObserved: false,
          writes: [],
          conflicts: [],
          pages: [],
          cells: 0,
        };
        turns.set(view.id, view);
        items.push({ kind: "turn", turn: view });
        break;
      }
      case "artifact":
        if (actor.kind !== "agent" || !turn) break;
        if (last?.kind === "files") last.files.push(body.artifact);
        else push({ kind: "files", key, conversationId: event.conversationId, files: [body.artifact] });
        break;
      case "reply":
        if (turn && body.text.trim() && (actor.kind === "agent" || sub?.info.turnId === turn.id)) turn.executionObserved = true;
        if (last?.kind === "reply") last.text += body.text;
        else push({ kind: "reply", key, text: body.text });
        break;
      case "toolCall": {
        const call: ToolCall = { callId: body.callId, conversationId: event.conversationId, turnId: event.turnId,
          tool: body.tool, title: body.title, startedAt: event.at };
        calls.set(callKey(body.callId, owner), call);
        if (last?.kind === "tools") last.calls.push(call);
        else push({ kind: "tools", key, calls: [call] });
        break;
      }
      case "toolResult": {
        const call = calls.get(callKey(body.callId, owner)) ??
          (actor.kind === "studio" ? calls.get(callKey(body.callId, "agent")) : undefined);
        if (call && !call.outcome) {
          call.outcome = body.outcome;
          if (turn && body.outcome.kind === "ok") turn.executionObserved = true;
          call.finishedAt = event.at;
          call.pages = body.pages;
          const target = body.cadQuestion;
          if (call.tool === "render" && body.outcome.kind === "blocked" && body.outcome.code === "cadSelectionRequired" && target) {
            const ask = asks[target.questionId];
            if (ask && ask.seq < event.seq && !ask.answer && !ask.superseded && matchesCadQuestion(ask, call, target)) {
              call.cadQuestion = target;
            }
          }
          // 旧服务没有结构化出图回执；不读取 output 来猜作业身份。
          if ((call.tool === "render" || call.tool === "cad_bom_export") && body.outcome.kind === "ok" && "renderJobId" in body &&
              typeof body.renderJobId === "string" && /^render-[a-zA-Z0-9_-]{1,100}$/.test(body.renderJobId)) {
            call.renderJobId = body.renderJobId;
          }
          if (turn && actor.kind === "agent" && call.tool === "generate" && body.outcome.kind === "ok" && body.workbook) {
            push({ kind: "artifact", key, conversationId: event.conversationId, artifact: { kind: "workbook", workbook: body.workbook } });
          }
        }
        break;
      }
      case "job": {
        const jobKey = scopedJobKey(event.conversationId, event.turnId, body.jobId);
        const known = jobs[jobKey];
        if (known && known.state.kind !== "running") break;
        if (turn && (body.state.kind === "running" || body.state.kind === "completed")) turn.executionObserved = true;
        jobs[jobKey] = { id: body.jobId, conversationId: event.conversationId, turnId: event.turnId,
          title: body.title, done: body.done, total: body.total, state: body.state };
        if (!known) push({ kind: "job", key, jobKey });
        break;
      }
      case "task":
        tasks.set(body.task.id, body.task);
        break;
      case "plan":
        if (lastPlan) lastPlan.superseded = true;
        lastPlan = { kind: "plan", key, taskIds: body.taskIds, approved: false, superseded: false };
        push(lastPlan);
        break;
      case "planApproved":
        if (lastPlan) lastPlan.approved = true;
        break;
      case "ask": {
        const cad = event.actor.kind === "studio" ? body.cadSelection : undefined;
        const ask: AskView = { prompt: body.prompt, options: body.options, conversationId: event.conversationId, seq: event.seq,
          turnId: event.turnId, cadSelection: cad };
        if (cad) {
          // 更换了 STEP 或 BOM 依据，仍是这页同一项物料的后续提问。
          const scope = JSON.stringify([cad.projectId, cad.operationId, cad.pageId, cad.materialSeq]);
          const prior = latestCad.get(scope);
          if (prior) prior.superseded = true;
          latestCad.set(scope, ask);
        }
        asks[body.questionId] = ask;
        push({ kind: "ask", key, questionId: body.questionId });
        break;
      }
      case "answer": {
        const ask = asks[body.questionId];
        if (ask) ask.answer = body.answer;
        break;
      }
      case "subAgent": {
        if (turn && body.agent.turnId === turn.id && body.agent.state.kind === "running") turn.executionObserved = true;
        const known = agents[body.agent.id];
        if (known) {
          known.info = body.agent;
          break;
        }
        agents[body.agent.id] = { info: body.agent, blocks: [] };
        const parts = turns.get(body.agent.turnId)?.parts;
        const tail = parts?.at(-1);
        if (tail?.kind === "agents") tail.ids.push(body.agent.id);
        else if (parts) parts.push({ kind: "agents", key, ids: [body.agent.id] });
        else items.push({ kind: "loose", block: { kind: "agents", key, ids: [body.agent.id] } });
        break;
      }
      case "write": {
        const { write } = body;
        const owner = turns.get(write.turnId);
        owner?.writes.push(write);
        if (turn && turn === owner && write.state.kind === "draft") turn.executionObserved = true;
        if (write.target.kind !== "panel") break;
        const id = JSON.stringify([event.conversationId, write.projectId, write.turnId, write.id]);
        const prior = panels.get(id);
        if (prior) prior.write = write;
        else if (owner && turn === owner && write.state.kind === "draft") {
          const artifact = { kind: "panel", write } as const;
          panels.set(id, artifact);
          owner.parts.push({ kind: "artifact", key, conversationId: event.conversationId, artifact });
        }
        break;
      }
      case "conflict":
        turn?.conflicts.push({ pageId: body.pageId, by: body.by });
        break;
      case "steer":
        turn?.parts.push({ kind: "steer", key, message: body.message });
        break;
      case "compacted":
        turn?.parts.push({ kind: "compacted", key });
        break;
      case "stalled": {
        const open = turn?.parts.findLast((p) => p.kind === "stall" && p.open);
        if (open?.kind === "stall") {
          open.idleSecs = body.idleSecs;
          open.repeat = body.repeat;
        } else {
          turn?.parts.push({ kind: "stall", key, idleSecs: body.idleSecs, repeat: body.repeat, open: true });
        }
        break;
      }
      case "resumed":
        if (turn) closeStalls(turn);
        break;
      case "error":
        push({ kind: "error", key, message: body.message, provider: body.provider });
        break;
      case "reverted": {
        const target = turns.get(body.turnId);
        if (target) target.reverted = (target.reverted ?? 0) + body.cells;
        break;
      }
      case "turnFinished":
        if (turn) {
          turn.finishedAt = event.at;
          turn.outcome = body.outcome;
          turn.pages = body.pages;
          turn.cells = body.cells;
          closeStalls(turn);
        }
        break;
    }
  }

  let running: TurnView | undefined;
  for (const turn of turns.values()) if (!turn.outcome) running = turn;
  const stalled = running?.parts.some((p) => p.kind === "stall" && p.open) ?? false;
  return { items, agents, jobs, asks, tasks: [...tasks.values()], running, stalled, seq };
}

function closeStalls(turn: TurnView) {
  for (const part of turn.parts) if (part.kind === "stall") part.open = false;
}

/** 处理了多少秒，至少 1 秒；还在处理时为空。 */
export function thoughtSeconds(block: Extract<Block, { kind: "thought" }>): number | undefined {
  if (block.endedAt === undefined) return undefined;
  const ms = Date.parse(block.endedAt) - Date.parse(block.startedAt);
  return Math.max(1, Math.round(ms / 1000));
}

/** 兼容旧归档与只传公开状态的新事件，不保留模型内部文本。 */
function publicActivity(body: { kind: string }) {
  if (body.kind === "thought") return "modelWorking";
  if (body.kind !== "activity" || !("stage" in body)) return undefined;
  return body.stage === "modelWorking" || body.stage === "toolPermissionDenied" ? body.stage : undefined;
}

/** A legacy tool call can be a request that Studio later rejects, not evidence of execution. */
export function runningTurnActivity(state: Replay): "accepted" | "toolRequested" | "working" | undefined {
  const turn = state.running;
  if (!turn) return undefined;
  if (turn.executionObserved) return "working";
  const pendingToolCall = (part: Part) => part.kind === "tools" && part.calls.some(({ outcome }) => !outcome);
  const pending = turn.parts.some((part) => pendingToolCall(part) ||
    (part.kind === "agents" && part.ids.some((id) => state.agents[id]?.info.turnId === turn.id && state.agents[id]?.blocks.some(pendingToolCall))));
  return pending ? "toolRequested" : "accepted";
}

/** 提问可等到正常结束后再答，但不能让后来的轮次、失败或主动停止复活旧提问。 */
function replyTurn(state: Replay, recordedTurns: readonly Turn[]): TurnView | undefined {
  const last = state.items.findLast((item) => item.kind === "turn")?.turn;
  if (!last || (last.outcome && last.outcome.kind !== "completed")) return;
  const recorded = recordedTurns.find((turn) => turn.id === last.id);
  if (recorded && recordedTurns.some((turn) => turn.seq > recorded.seq)) return;
  return last;
}

export function questionCanBeAnswered(state: Replay, questionId: string, recordedTurns: readonly Turn[]): boolean {
  const ask = state.asks[questionId];
  const turn = replyTurn(state, recordedTurns);
  return Boolean(turn && ask && !ask.answer && !ask.superseded && ask.turnId === turn.id);
}

export function waitingQuestionIds(state: Replay, recordedTurns: readonly Turn[] = [],
  unavailable?: (questionId: string) => boolean): string[] {
  const turn = replyTurn(state, recordedTurns);
  if (!turn) return [];
  const pending = new Set<string>();
  for (let i = turn.parts.length - 1; i >= 0; i--) {
    const part = turn.parts[i];
    if (part?.kind !== "ask") continue;
    const id = part.questionId;
    const ask = state.asks[id];
    if (ask?.turnId === turn.id && !ask.answer && !ask.superseded && !unavailable?.(id)) pending.add(id);
  }
  return [...pending];
}

/** 本轮每页改了几格：同一格改多次只算一格，页按第一次写入的先后。 */
export function changedPages(writes: readonly PageWrite[]): { pageId: string; cells: number }[] {
  const pages = new Map<string, Set<string>>();
  for (const write of writes) {
    const cells = pages.get(write.pageId) ?? new Set<string>();
    cells.add(JSON.stringify(write.target));
    pages.set(write.pageId, cells);
  }
  return [...pages].map(([pageId, cells]) => ({ pageId, cells: cells.size }));
}
