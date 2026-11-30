"use client";

import type { AgentRunTurn } from "../lib/agentRun";
import { groupParts } from "../lib/agentRun";
import { AgentToolActivity } from "./ai-elements/agent-tool-activity";
import { Confirmation } from "./ai-elements/confirmation";
import { Reasoning } from "./ai-elements/reasoning";
import { MessageResponse } from "./ai-elements/message";

export function AgentRunParts({
  turn,
  onSelectOperation,
  onAcceptProposal,
  onRejectProposal,
}: {
  turn: AgentRunTurn;
  onSelectOperation: (opCode: string) => void;
  onAcceptProposal: (proposalId: string) => void | Promise<void>;
  onRejectProposal: (proposalId: string) => void | Promise<void>;
}) {
  if (turn.role === "user") {
    return <p className="agent-user-text">{turn.parts.find((part) => part.kind === "text")?.text ?? ""}</p>;
  }

  return (
    <div className="agent-run-parts">
      {groupParts(turn.parts).map((part, index) => {
        if (part.kind === "reasoning") {
          return <Reasoning key={`reasoning-${index}`} text={part.text} ms={part.ms} streaming={part.streaming} />;
        }
        if (part.kind === "text") {
          return <MessageResponse key={`text-${index}`} className="agent-run-message-response">{part.text}</MessageResponse>;
        }
        if (part.kind === "tool_group") {
          return <AgentToolActivity key={part.id} group={part} onSelect={onSelectOperation} />;
        }
        if (part.kind === "approval") {
          return (
            <Confirmation
              key={part.id}
              part={part}
              onAccept={() => onAcceptProposal(part.id)}
              onReject={() => onRejectProposal(part.id)}
            />
          );
        }
        return null;
      })}
    </div>
  );
}
