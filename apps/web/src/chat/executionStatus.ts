import type { WorkbenchTone } from "@/components/workbench";
import type { JobView, ToolCall } from "./replay";

export type ToolPhase = "live" | "paused" | "unsynced" | "settled";
export type ToolState = "done" | "running" | "paused" | "unsynced" | "blocked" | "failed" | "unknown";

export function toolState(call: ToolCall, phase: ToolPhase): ToolState {
  if (call.outcome) return call.outcome.kind === "ok" ? "done" : call.outcome.kind;
  return phase === "live" ? "running" : phase === "settled" ? "unknown" : phase;
}

export function measuredProgress({ done, total }: Pick<JobView, "done" | "total">) {
  return Number.isSafeInteger(done) && Number.isSafeInteger(total) && total > 0 && done >= 0 && done <= total
    ? { done, total, percent: (done / total) * 100 } : undefined;
}

/** 只认原生 render 调用带回的作业 ID，以及同一对话、同一轮的公开作业事件。 */
export function renderEvidence(call: ToolCall, jobs: Record<string, JobView> | undefined, connected: boolean): {
  label: string; tone: WorkbenchTone; count?: string; needsReview: boolean;
} | undefined {
  if (!call.turnId || !call.renderJobId) return;
  const job = jobs?.[call.renderJobId];
  if (!job || job.conversationId !== call.conversationId || job.turnId !== call.turnId) {
    return { label: "出图结果未返回", tone: "neutral", needsReview: true };
  }
  const quantity = measuredProgress(job);
  if (job.state.kind === "completed") return { label: "出图完成", tone: "success", needsReview: false };
  if (job.state.kind === "failed") return { label: "出图失败", tone: "danger", needsReview: true };
  if (job.state.kind === "cancelled") return { label: "已取消出图", tone: "neutral", needsReview: true };
  return {
    label: connected ? "出图中" : "出图状态未同步", tone: connected ? "info" : "neutral",
    count: quantity ? `${connected ? "已报告" : "上次"} ${quantity.done}/${quantity.total}` : undefined,
    needsReview: true,
  };
}
