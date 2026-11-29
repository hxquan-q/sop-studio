import { Download, Star } from "lucide-react";
import { Button, EmptyState } from "@raystack/apsara";
import { useNavigate } from "react-router-dom";
import type { RenderChannel, StoredOperationState } from "../lib/api";
export { opName } from "../lib/sheet";

export const CHANNEL_LABEL: Record<RenderChannel, string> = {
  cad_3d: "3D 渲染",
  hybrid_port_diagram: "混合接口图",
  asset_photo_qa: "实物照片质检",
};

export type OpStatus = "generating" | "gate_failed" | "await_signoff" | "flagged" | "passed";

/** Critical op codes carry a trailing ★ ("A06★"); views render <StarMark /> beside the code instead. */
export function opCodeLabel(code: string): string {
  return code.replace(/★$/, "");
}

export const STATUS_LABEL: Record<OpStatus, string> = {
  generating: "生成中",
  gate_failed: "门禁未过",
  flagged: "待消除标记",
  await_signoff: "待会签",
  passed: "无阻塞",
};

export function isGenerating(op: StoredOperationState): boolean {
  return op.generation?.state === "queued" || op.generation?.state === "running";
}

/** Mirrors the per-operation rules of the orchestrator's computeReleaseBlockers for display. */
export function opStatus(op: StoredOperationState): OpStatus {
  if (isGenerating(op)) return "generating";
  if (!op.scorecard.allPassed) return "gate_failed";
  if (op.slice.is_critical_star && !(op.signoff?.process_engineer && op.signoff.quality_engineer)) {
    return "await_signoff";
  }
  if (op.slice.ambiguity_flag || op.slice.quality_flags.length > 0) return "flagged";
  return "passed";
}

export function StatusDot({ op }: { op: StoredOperationState }) {
  const status = opStatus(op);
  return <span className={`status-dot status-${status}`} title={STATUS_LABEL[status]} aria-label={STATUS_LABEL[status]} />;
}

export function StatusText({ op }: { op: StoredOperationState }) {
  const status = opStatus(op);
  return (
    <span className="status-text">
      <span className={`status-dot status-${status}`} aria-hidden />
      {STATUS_LABEL[status]}
    </span>
  );
}

export function StarMark() {
  return <Star className="star-mark" size={15} fill="currentColor" strokeWidth={0} aria-label="关键工位" />;
}

export function StarTag() {
  return <span className="tag tag-star">关键工位</span>;
}

export function NoJob() {
  const navigate = useNavigate();
  return (
    <div className="page no-job">
      <EmptyState
        icon={<Download size={28} />}
        heading="还没有打开作业"
        subHeading="先导入编译器产出的工步切片，或按作业号打开已有作业。"
        primaryAction={<Button onClick={() => navigate("/ingest")}>去导入</Button>}
      />
    </div>
  );
}
