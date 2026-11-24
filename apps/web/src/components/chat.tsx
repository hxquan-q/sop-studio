import { Button, toastManager } from "@raystack/apsara";
import { Check } from "lucide-react";
import { useState } from "react";
import type { ChatMessage, GuardrailScorecard, OperationAuthor, StoredOperationState } from "../lib/api";
import { translateReason } from "../lib/messages";
import { useWorkbenchStore } from "../store/workbench";

export const AUTHOR_LABEL: Record<OperationAuthor, string> = {
  template: "导入模板",
  agent: "智能体生成",
  engineer: "工程师修改",
};

export function generationNote(op: StoredOperationState): string | null {
  const gen = op.generation;
  if (!gen) return null;
  switch (gen.state) {
    case "queued":
      return "排队等待智能体生成";
    case "running":
      return "智能体正在编写作业内容";
    case "done":
      return gen.attempts && gen.attempts > 1 ? `智能体已生成（重试 ${gen.attempts - 1} 次后通过校验）` : "智能体已生成";
    case "skipped":
      return "生成期间已手动修改，保留工程师版本";
    case "failed":
      if (gen.error?.startsWith("GUARDRAIL_REJECTED")) return "智能体生成未通过 G1/G2 校验，已保留模板";
      if (gen.error === "INTERRUPTED") return "生成被服务重启中断，可重新生成";
      if (gen.error?.startsWith("AGENT_BAD_REPLY")) return "智能体回复格式异常，可重新生成";
      if (gen.error?.startsWith("CONTEXT_BUDGET_EXCEEDED")) return "本工序内容超出单工序上下文预算，无法自动生成";
      return "智能体调用失败，请检查 Pi 的模型与认证配置后重新生成";
  }
}

export function GatePills({ scorecard }: { scorecard: GuardrailScorecard }) {
  const reasons = Object.values(scorecard.gates).flatMap((g) => g.reasons);
  return (
    <>
      <div className="chat-gates">
        {(Object.entries(scorecard.gates) as Array<[string, { passed: boolean }]>).map(([gate, verdict]) => (
          <span key={gate} className={`pill pill-sm ${verdict.passed ? "pill-success" : "pill-danger"}`}>
            {gate}
          </span>
        ))}
      </div>
      {reasons.length > 0 ? (
        <ul className="chat-reasons">
          {reasons.map((r) => (
            <li key={r}>{translateReason(r)}</li>
          ))}
        </ul>
      ) : null}
    </>
  );
}

export function ChatBubble({
  message,
  opCode,
  currentText,
}: {
  message: ChatMessage;
  opCode: string;
  currentText: string;
}) {
  const updateInstructions = useWorkbenchStore((s) => s.updateInstructions);
  const [applying, setApplying] = useState(false);
  const applied = message.proposal === currentText;

  async function apply(text: string) {
    setApplying(true);
    try {
      await updateInstructions(opCode, text);
      toastManager.add({ title: "修改稿已写入工步并重新校验", type: "success" });
    } catch {
      // the store surfaced the failure on its error channel
    } finally {
      setApplying(false);
    }
  }

  return (
    <li className={`chat-msg chat-msg-${message.role}`}>
      <p className="chat-text">{message.text}</p>
      {message.proposal !== undefined ? (
        <div className="chat-proposal">
          <span className="chat-proposal-label">修改稿</span>
          <pre className="chat-proposal-text">{message.proposal}</pre>
          {message.proposal_scorecard ? <GatePills scorecard={message.proposal_scorecard} /> : null}
          <Button
            size="small"
            variant={applied ? "outline" : "solid"}
            color={applied ? "neutral" : "accent"}
            leadingIcon={applied ? <Check size={14} /> : undefined}
            disabled={applied}
            loading={applying}
            onClick={() => message.proposal !== undefined && void apply(message.proposal)}
          >
            {applied ? "已是当前内容" : "应用到工步"}
          </Button>
        </div>
      ) : null}
    </li>
  );
}

export function StreamingBubble({ text }: { text: string }) {
  return (
    <li className="chat-msg chat-msg-assistant chat-streaming" aria-live="off">
      <p className="chat-text">
        {text}
        <span className="chat-cursor" aria-hidden />
      </p>
    </li>
  );
}
