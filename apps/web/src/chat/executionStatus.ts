import type { WorkbenchTone } from "@/components/workbench";
import { scopedJobKey, type JobView, type ToolCall } from "./replay";

export type ToolPhase = "live" | "paused" | "unsynced" | "settled";
/** `blocked` 等工程师处理；`returned` 是 Studio 没执行、把原因交回 Agent 自己补的拒绝。 */
export type ToolState = "done" | "running" | "paused" | "unsynced" | "blocked" | "returned" | "failed" | "unknown";
export type EngineerGate = "cad" | "image";

/** 只有 Studio 给了类别、且类别属于这个工具的拒绝才要工程师处理。 */
export function engineerGate({ tool, outcome }: Pick<ToolCall, "tool" | "outcome">): EngineerGate | undefined {
  if (outcome?.kind !== "blocked") return;
  if (tool === "render" && outcome.code === "cadSelectionRequired") return "cad";
  if (tool === "view_image" && outcome.code === "manualImageReviewRequired") return "image";
}

export function toolState(call: ToolCall, phase: ToolPhase): ToolState {
  if (call.outcome?.kind === "blocked") return engineerGate(call) ? "blocked" : "returned";
  if (call.outcome) return call.outcome.kind === "ok" ? "done" : call.outcome.kind;
  return phase === "live" ? "running" : phase === "settled" ? "unknown" : phase;
}

export function measuredProgress({ done, total }: Pick<JobView, "done" | "total">) {
  return Number.isSafeInteger(done) && Number.isSafeInteger(total) && total > 0 && done >= 0 && done <= total
    ? { done, total, percent: (done / total) * 100 } : undefined;
}

type RenderEvidence = {
  kind: "missing" | "pending" | "running" | "unsynced" | "completed" | "failed" | "cancelled";
  label: string;
  tone: WorkbenchTone;
  count?: string;
  needsReview: boolean;
};

/** 图单里有几张没画成时，作业照常完成，只报实际张数。 */
export function partialFigures(job: JobView) {
  return job.state.kind === "completed" && job.done < job.total ? `已出 ${job.done}/${job.total} 张` : undefined;
}

export function renderJobEvidence(job: JobView, connected: boolean): RenderEvidence {
  const quantity = measuredProgress(job);
  const partial = partialFigures(job);
  if (partial) return { kind: "completed", label: partial, tone: "warning", needsReview: false };
  if (job.state.kind === "completed") return { kind: "completed", label: "出图完成", tone: "success", needsReview: false };
  if (job.state.kind === "failed") return { kind: "failed", label: "出图失败", tone: "danger", needsReview: true };
  if (job.state.kind === "cancelled") return { kind: "cancelled", label: "已取消出图", tone: "neutral", needsReview: true };
  const count = quantity && `${connected ? "已报告" : "上次"} ${quantity.done}/${quantity.total}`;
  if (!connected) return { kind: "unsynced", label: "出图状态未同步", tone: "neutral", count, needsReview: true };
  // 公开流在入队时就会发 running；零进度不能证明引擎已开始。
  return quantity && quantity.done > 0
    ? { kind: "running", label: "出图中", tone: "info", count, needsReview: true }
    : { kind: "pending", label: "已入队，等待结果", tone: "info", count, needsReview: true };
}

/** 只认 render 和 cad_bom_export 调用带回的作业 ID，以及同一对话、同一轮的公开作业事件。 */
export function renderEvidence(call: ToolCall, jobs: Record<string, JobView> | undefined, connected: boolean): RenderEvidence | undefined {
  if (!call.turnId || !call.renderJobId) return;
  const job = jobs?.[scopedJobKey(call.conversationId, call.turnId, call.renderJobId)];
  if (!job) {
    return { kind: "missing", label: "出图结果未返回", tone: "neutral", needsReview: true };
  }
  return renderJobEvidence(job, connected);
}
