import type { Actor } from "../model/Actor";
import type { ChatEvent } from "../model/ChatEvent";

export type WorkbookOutput = { conversationId: string; revision: number };

export function nativeGenerateCall(event: ChatEvent) {
  const { actor, body, turnId } = event;
  // Studio MCP writes a canonical display title and a server-generated ID. ACP's generic cards use
  // the same string as both tool and title; a generic tool called "generate" is not this receipt.
  return Boolean(turnId && (actor.kind === "agent" || actor.kind === "subAgent") &&
    body.kind === "toolCall" && body.tool === "generate" && body.title === "生成修订" &&
    /^[0-9a-f]{16}$/.test(body.callId));
}

function sameSeat(a: Actor, b: Actor) {
  return (a.kind === "agent" && b.kind === "agent" && a.model.providerId === b.model.providerId && a.model.model === b.model.model) ||
    (a.kind === "subAgent" && b.kind === "subAgent" && a.agentId === b.agentId);
}

export function workbookOutput(call: ChatEvent, result: ChatEvent): WorkbookOutput | undefined {
  if (!nativeGenerateCall(call) || call.body.kind !== "toolCall" || result.body.kind !== "toolResult" ||
    call.body.callId !== result.body.callId || call.conversationId !== result.conversationId ||
    call.turnId !== result.turnId || !sameSeat(call.actor, result.actor) || result.body.outcome.kind !== "ok") return;
  try {
    const parsed = JSON.parse(result.body.output) as {
      revision?: unknown; blocking?: unknown; review?: unknown; verified?: unknown;
    } | null;
    const number = parsed?.revision;
    if (typeof number === "number" && Number.isSafeInteger(number) && number > 0 && number <= 0xffffffff &&
        typeof parsed?.blocking === "number" && typeof parsed.review === "number" && Array.isArray(parsed.verified)) {
      return { conversationId: result.conversationId, revision: number };
    }
  } catch {
    // Truncated or legacy text cannot establish which workbook this result refers to.
  }
}
