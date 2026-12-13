import { renderJobEvidence } from "./executionStatus";
import type { Turn } from "../model/Turn";
import type { UserMessage } from "../model/UserMessage";
import { describeArtifact } from "./ArtifactCard";
import type { Workspace } from "./labels";
import type { Block, Part, Replay, ToolCall, TurnView } from "./replay";
import { matchesCadQuestion, questionCanBeAnswered, waitingQuestionIds } from "./replay";

type Group = { kind: "agent"; key: string; blocks: Block[] } | Extract<Part, { kind: "steer" | "compacted" }>;

export const userMessageId = (turnId: string) => `turn:${turnId}:user`;
export const blockAnchorId = (turnId: string, blockKey: string) => `transcript:${encodeURIComponent(turnId)}:${encodeURIComponent(blockKey)}`;
export const toolAnchorId = (anchor: string, index: number) => `${anchor}:tool:${index}`;

/** 同一段在等首个事件和流式追加期间用同一个 scroller 标识。 */
export function turnGroups(turn: TurnView): Group[] {
  const groups: Group[] = [];
  let boundary = "initial";
  const agent = (blocks: Block[]): Group => ({ kind: "agent", key: `turn:${turn.id}:segment:${boundary}`, blocks });
  for (const part of turn.parts) {
    const last = groups.at(-1);
    if (part.kind === "steer" || part.kind === "compacted") {
      groups.push(part);
      boundary = part.key;
    } else if (last?.kind === "agent") last.blocks.push(part);
    else groups.push(agent([part]));
  }
  if (groups.at(-1)?.kind !== "agent") groups.push(agent([]));
  return groups;
}

export type TranscriptDestination = { messageId: string; focusId: string };
export type DirectoryKind = "decision" | "active" | "artifact" | "turn";
export type DirectoryEntry = TranscriptDestination & {
  id: string; group: DirectoryKind; title: string; detail: string; search?: string; questionId?: string;
  attachments?: { names: readonly string[]; only: boolean; source: "opening" | "follow-up" };
};

type DirectoryContext = {
  state: Replay;
  feedAvailable: boolean;
  stopping: boolean;
  unavailableQuestion?: (questionId: string) => boolean;
  cadReplyPending?: (questionId: string) => boolean;
  turns?: readonly Turn[];
  cid?: string;
  conversationProject?: string;
  conversationLoaded?: boolean;
  activeProjectId?: string;
  ws?: Workspace;
};

/** 整理上下文不改变交付；工程师插话或后续生成失败时，不拿旧文件顶替。 */
export function handoffWorkbook(turn: TurnView, { ws, cid, conversationProject }: Pick<DirectoryContext, "ws" | "cid" | "conversationProject">) {
  if (!ws || !cid || conversationProject !== ws.projectId || turn.reverted !== undefined || turn.outcome?.kind !== "completed") return;
  const last = turn.parts.findLast((block) => block.kind === "steer" ||
    (block.kind === "artifact" && block.artifact.kind === "workbook") ||
    (block.kind === "tools" && block.calls.some((call) => call.tool === "generate")));
  if (last?.kind !== "artifact" || last.conversationId !== cid) return;
  const revision = describeArtifact(last.artifact, ws)?.revisionEvidence;
  if (!revision || revision.origin.kind === "excelReturn" || ws.revisions?.some((item) => item.number > revision.number)) return;
  return last;
}

function sentAttachmentNames(message: UserMessage) {
  return message.attachments.flatMap(({ name }) => {
    const file = name.trim();
    // Accept labels only. Path-like or hidden control text is never copied into directory metadata.
    return file && file !== "." && file !== ".." && !/[\\/<>:"|?*\p{Cc}\p{Bidi_Control}]/u.test(file) ? [file] : [];
  });
}

function requestEntry(message: UserMessage, messageId: string, detail: string, filenames: readonly string[],
  source: "opening" | "follow-up" = "opening"): DirectoryEntry {
  const text = message.text.replace(/\s+/g, " ").trim();
  const firstName = filenames[0];
  return { id: messageId, messageId, focusId: messageId, group: "turn",
    title: text.length > 110 ? `${text.slice(0, 110)}…` : text || firstName || "附件请求",
    search: [message.text, ...filenames].join(" "), detail,
    ...(firstName ? { attachments: { names: filenames, only: !text, source } } : {}),
  };
}

export function questionDestination(state: Replay, questionId: string, recordedTurns: readonly Turn[] = [],
  unavailable?: (questionId: string) => boolean): TranscriptDestination | undefined {
  if (unavailable?.(questionId) || !questionCanBeAnswered(state, questionId, recordedTurns)) return undefined;
  const item = state.items.findLast((entry) => entry.kind === "turn" && entry.turn.id === state.asks[questionId]?.turnId);
  if (item?.kind !== "turn") return undefined;
  for (const group of turnGroups(item.turn)) {
    if (group.kind !== "agent") continue;
    if (group.blocks.some((part) => part.kind === "ask" && part.questionId === questionId)) {
      return { messageId: group.key, focusId: `ask-${questionId}` };
    }
  }
  return undefined;
}

export function blockedCadQuestionDestination(ctx: DirectoryContext, call: ToolCall): TranscriptDestination | undefined {
  const target = call.cadQuestion;
  if (call.tool !== "render" || call.outcome?.kind !== "blocked" || call.outcome.code !== "cadSelectionRequired"
    || !target || !ctx.cid || call.conversationId !== ctx.cid || !ctx.conversationLoaded || !ctx.feedAvailable || ctx.stopping
    || target.projectId !== ctx.activeProjectId || target.projectId !== ctx.conversationProject
    || ctx.cadReplyPending?.(target.questionId)
    || !matchesCadQuestion(ctx.state.asks[target.questionId], call, target)) return undefined;
  return questionDestination(ctx.state, target.questionId, ctx.turns, ctx.unavailableQuestion);
}

export function readDirectory({ state, feedAvailable, stopping, cid, conversationProject, conversationLoaded, activeProjectId, ws, turns: recordedTurns, unavailableQuestion }: DirectoryContext) {
  const results: DirectoryEntry[] = [];
  const openQuestions = new Set(feedAvailable && !stopping && conversationLoaded !== false
    ? waitingQuestionIds(state, recordedTurns, unavailableQuestion) : []);
  const turns = state.items.filter((item) => item.kind === "turn").map((item) => item.turn);
  const workspace = cid && ws && conversationProject === ws.projectId ? ws : undefined;
  const available = feedAvailable && !stopping;
  // Replay comes from the selected conversation's server event stream, not the composer or upload receipts.
  const includeAttachments = Boolean(cid && conversationLoaded && conversationProject === activeProjectId);
  let planFound = false;

  for (let index = turns.length - 1; index >= 0; index--) {
    const turn = turns[index]!;
    const userId = userMessageId(turn.id);
    const active = available && state.running?.id === turn.id && !state.stalled;
    const detail = `第 ${index + 1} 轮`;
    results.push(requestEntry(turn.message, userId, detail, includeAttachments ? sentAttachmentNames(turn.message) : []));
    const groups = turnGroups(turn).reverse();
    const handoff = index === turns.length - 1 ? handoffWorkbook(turn, { ws, cid, conversationProject }) : undefined;
    for (const group of groups) {
      if (group.kind === "steer" && includeAttachments) {
        const names = sentAttachmentNames(group.message);
        if (names.length) results.push(requestEntry(group.message, group.key, detail, names, "follow-up"));
      }
      if (group.kind !== "agent") continue;
      for (let i = group.blocks.length - 1; i >= 0; i--) {
        const block = group.blocks[i]!;
        const id = blockAnchorId(turn.id, block.key);
        const location = { id, messageId: block === handoff ? groups[0]!.key : group.key, focusId: id };
        if (block.kind === "ask" && openQuestions.delete(block.questionId)) {
          const question = state.asks[block.questionId];
          const cad = question?.cadSelection;
          const sheet = cad && workspace?.projectId === cad.projectId
            ? workspace.pages.find(({ id, operationId }) => id === cad.pageId && operationId === cad.operationId)?.sheetName : undefined;
          if (question?.prompt) results.push({ ...location, focusId: `ask-${block.questionId}`, questionId: block.questionId,
            group: "decision", title: question.prompt, detail: sheet ? `待回答 · ${sheet}` : "待回答" });
        } else if (block.kind === "plan" && available && !state.running && !block.approved && !block.superseded && !planFound) {
          planFound = true;
          results.push({ ...location, group: "decision", title: "审批执行计划", detail });
        } else if (block.kind === "stall" && available && state.running?.id === turn.id && block.open) {
          results.push({ ...location, group: "decision", title: "本轮已暂停", detail });
        } else if (block.kind === "artifact" && workspace && block.conversationId === cid &&
          (block.artifact.kind !== "panel" || block.artifact.write.turnId === turn.id)) {
          const entry = describeArtifact(block.artifact, workspace);
          if (entry?.target) results.push({ ...location, group: "artifact", title: entry.title, detail: `${detail} · ${entry.detail}` });
        } else if (block.kind === "tools" && active) {
          for (let call = block.calls.length - 1; call >= 0; call--) {
            const tool = block.calls[call]!;
            if (tool.outcome) continue;
            const toolId = toolAnchorId(id, call);
            results.push({ id: toolId, messageId: group.key, focusId: toolId, group: "active", title: tool.title, detail: "工具执行中" });
          }
        } else if (block.kind === "job" && active) {
          const job = state.jobs[block.jobKey];
          if (job?.state.kind === "running") results.push({ ...location, group: "active", title: job.title,
            detail: job.id.startsWith("render-") ? renderJobEvidence(job, available).label : "后台作业执行中" });
        }
      }
    }
  }
  return results;
}
