"use client";

import { useState } from "react";
import type { AgentRunPart } from "../../lib/agentRun";
import { Button } from "../ui/shadcn/button";

type ApprovalPart = Extract<AgentRunPart, { kind: "approval" }>;

export function Confirmation({
  part,
  onAccept,
  onReject,
}: {
  part: ApprovalPart;
  onAccept: () => void | Promise<void>;
  onReject: () => void | Promise<void>;
}) {
  const [requestInFlight, setRequestInFlight] = useState(false);
  const oldText = part.payload.old_instructions_text;
  const newText = part.payload.instructions_text;
  const canShowDiff = typeof oldText === "string" || typeof newText === "string";
  const highlightParts = part.action === "highlight_parts" && Array.isArray(part.payload.parts)
    ? part.payload.parts.filter((value): value is Record<string, unknown> => Boolean(value) && typeof value === "object")
    : [];
  const runAction = async (action: () => void | Promise<void>) => {
    if (requestInFlight) return;
    setRequestInFlight(true);
    try {
      await action();
    } finally {
      setRequestInFlight(false);
    }
  };

  return (
    <section className="agent-run-confirmation" aria-label="Agent 建议审批">
      <div className="agent-run-confirmation-heading">
        <strong>{part.summary}</strong>
        <span className="agent-run-confirmation-state">
          {part.render_status === "rendering"
            ? "渲染中"
            : part.render_status === "failed"
              ? "失败"
              : part.state === "pending"
                ? "待审批"
                : part.state === "accepted"
                  ? "已采纳"
                  : part.state === "rejected" ? "已拒绝" : "已过期"}
        </span>
      </div>
      {part.error ? <p className="agent-run-confirmation-error" role="status">{part.error}</p> : null}
      {part.action === "highlight_parts" ? (
        <>
          {typeof part.payload.proxy_count === "number" && part.payload.proxy_count > 0 ? (
            <p className="agent-run-confirmation-reason">以 {part.payload.proxy_count} 个支撑实体显示</p>
          ) : null}
          <ul className="agent-run-highlight-parts">
            {highlightParts.map((highlight, index) => {
              const partCode = typeof highlight.part_code === "string" ? highlight.part_code : "未知编码";
              const name = typeof highlight.bom_name === "string" ? highlight.bom_name : "未命名零件";
              const bodyCount = Array.isArray(highlight.occurrences) ? highlight.occurrences.length : 0;
              return <li key={`${partCode}-${index}`}><span className="mono">{partCode}</span> · {name} · {bodyCount} 个实体</li>;
            })}
          </ul>
          <p className="agent-run-confirmation-reason">
            {typeof part.payload.reason === "string" ? part.payload.reason : part.summary}
          </p>
        </>
      ) : canShowDiff ? (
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
          <Button type="button" size="sm" disabled={requestInFlight} onClick={() => void runAction(onAccept)}>采纳</Button>
          <Button type="button" size="sm" variant="outline" disabled={requestInFlight} onClick={() => void runAction(onReject)}>拒绝</Button>
        </div>
      ) : null}
    </section>
  );
}
