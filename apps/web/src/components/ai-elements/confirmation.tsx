"use client";

import type { AgentRunPart } from "../../lib/agentRun";
import { Button } from "../ui/shadcn/button";

type ApprovalPart = Extract<AgentRunPart, { kind: "approval" }>;

export function Confirmation({
  part,
  onAccept,
  onReject,
}: {
  part: ApprovalPart;
  onAccept: () => void;
  onReject: () => void;
}) {
  const oldText = part.payload.old_instructions_text;
  const newText = part.payload.instructions_text;
  const canShowDiff = typeof oldText === "string" || typeof newText === "string";

  return (
    <section className="agent-run-confirmation" aria-label="Agent 建议审批">
      <div className="agent-run-confirmation-heading">
        <strong>{part.summary}</strong>
        <span className="agent-run-confirmation-state">
          {part.state === "pending" ? "待审批" : part.state === "accepted" ? "已采纳" : part.state === "rejected" ? "已拒绝" : "已过期"}
        </span>
      </div>
      {part.error ? <p className="agent-run-confirmation-error" role="status">{part.error}</p> : null}
      {canShowDiff ? (
        <div className="agent-run-confirmation-diff">
          <div>
            <span>原作业内容</span>
            <pre>{typeof oldText === "string" ? oldText : "（无）"}</pre>
          </div>
          <div>
            <span>建议内容</span>
            <pre>{typeof newText === "string" ? newText : "（无）"}</pre>
          </div>
        </div>
      ) : (
        <p className="agent-run-confirmation-reason">
          {typeof part.payload.reason === "string" ? part.payload.reason : part.summary}
        </p>
      )}
      {part.state === "pending" ? (
        <div className="agent-run-confirmation-actions">
          <Button type="button" size="sm" onClick={onAccept}>采纳</Button>
          <Button type="button" size="sm" variant="outline" onClick={onReject}>拒绝</Button>
        </div>
      ) : null}
    </section>
  );
}
