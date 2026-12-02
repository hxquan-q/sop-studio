import type { StoredOperationState } from "./api";
import type { StageId } from "./agentPipeline";

export interface StageSuggestion {
  text: string;
  action: "submit" | "fill";
}

function isSigned(operation: StoredOperationState): boolean {
  return Boolean(operation.signoff?.process_engineer && operation.signoff.quality_engineer);
}

export function deriveStageSuggestions(input: {
  stage: StageId;
  defaultJobId: string;
  operations: StoredOperationState[];
  selectedOpCode: string | null;
}): StageSuggestion[] {
  const { stage, defaultJobId, operations, selectedOpCode } = input;
  switch (stage) {
    case "import":
      return [{ text: "开始导入", action: "submit" }];
    case "human_confirm":
      return [
        { text: "全部采纳", action: "submit" },
        { text: defaultJobId ? `确认 ${defaultJobId}` : "确认", action: "submit" },
      ];
    case "human_review": {
      const unsigned = operations.filter((operation) => operation.generation?.state !== "failed" && !isSigned(operation));
      const next = unsigned.find((operation) => operation.slice.is_critical_star) ?? unsigned[0];
      const selected = operations.find((operation) => operation.slice.op_code === selectedOpCode);
      return [
        ...(next ? [{ text: `签署 ${next.slice.op_code}`, action: "submit" as const }] : []),
        ...(selected ? [{ text: `修订 ${selected.slice.op_code}`, action: "fill" as const }] : []),
      ];
    }
    case "release":
      return [
        { text: "放行", action: "submit" },
        { text: "下载 XLSX", action: "submit" },
      ];
    default:
      return [];
  }
}
