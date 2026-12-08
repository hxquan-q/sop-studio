import { describeArtifact } from "./ArtifactCard";
import type { Workspace } from "./labels";
import type { Block, Part, Replay, TurnView } from "./replay";
import { waitingQuestion } from "./replay";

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
export type DirectoryEntry = TranscriptDestination & { id: string; group: DirectoryKind; title: string; detail: string; search?: string };

type DirectoryContext = {
  state: Replay;
  feedAvailable: boolean;
  stopping: boolean;
  cid?: string;
  conversationProject?: string;
  ws?: Workspace;
};

export function questionDestination(state: Replay, questionId: string): TranscriptDestination | undefined {
  if (!state.running) return undefined;
  for (const group of turnGroups(state.running)) {
    if (group.kind !== "agent") continue;
    if (group.blocks.some((part) => part.kind === "ask" && part.questionId === questionId)) {
      return { messageId: group.key, focusId: `ask-${questionId}` };
    }
  }
  return undefined;
}

export function readDirectory({ state, feedAvailable, stopping, cid, conversationProject, ws }: DirectoryContext) {
  const results: DirectoryEntry[] = [];
  const openQuestion = feedAvailable && !stopping ? waitingQuestion(state) : undefined;
  const turns = state.items.filter((item) => item.kind === "turn").map((item) => item.turn);
  const workspace = cid && ws && conversationProject === ws.projectId ? ws : undefined;
  const available = feedAvailable && !stopping;
  let planFound = false;

  for (let index = turns.length - 1; index >= 0; index--) {
    const turn = turns[index]!;
    const userId = userMessageId(turn.id);
    const active = available && state.running?.id === turn.id && !state.stalled;
    const text = turn.message.text.replace(/\s+/g, " ").trim();
    const detail = `第 ${index + 1} 轮`;
    results.push({ id: userId, messageId: userId, focusId: userId, group: "turn",
      title: text.length > 110 ? `${text.slice(0, 110)}…` : text || "附件请求", search: turn.message.text, detail });
    for (const group of turnGroups(turn).reverse()) {
      if (group.kind !== "agent") continue;
      for (let i = group.blocks.length - 1; i >= 0; i--) {
        const block = group.blocks[i]!;
        const id = blockAnchorId(turn.id, block.key);
        const location = { id, messageId: group.key, focusId: id };
        if (block.kind === "ask" && openQuestion && block.questionId === openQuestion) {
          const prompt = state.asks[openQuestion]?.prompt;
          if (prompt) results.push({ ...location, focusId: `ask-${openQuestion}`,
            group: "decision", title: prompt, detail: "待回答" });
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
          const job = state.jobs[block.jobId];
          if (job?.state.kind === "running") results.push({ ...location, group: "active", title: job.title, detail: "后台作业执行中" });
        }
      }
    }
  }
  return results;
}
