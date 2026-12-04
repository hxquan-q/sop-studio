import type { FieldRef } from "../../model/FieldRef";
import type { Finding } from "../../model/Finding";
import type { PageWrite } from "../../model/PageWrite";
import type { Source } from "../../model/Source";
import { sameRef } from "../../lib/fieldRef";

/** 一格上的草稿。同一格写过多次时取最早的原值和最后的新值，与确认时的合并方式一致。 */
export type DraftCell = {
  target: FieldRef;
  before: string;
  after: string;
  rationale: string;
  sources: Source[];
  /** 最后一次写入所在的轮次。 */
  round: number;
};

/** 轮次序号：`turnId` 形如 `{对话编号}-t{序号}`。 */
export function turnRound(turnId: string): number {
  return Number(turnId.slice(turnId.lastIndexOf("-t") + 2));
}

/** 按格合并本页草稿；写入按时间先后排列。 */
export function draftCells(writes: PageWrite[]): DraftCell[] {
  const cells: DraftCell[] = [];
  for (const write of writes) {
    const latest = { after: write.after, rationale: write.rationale, sources: write.sources, round: turnRound(write.turnId) };
    const index = cells.findIndex((cell) => sameRef(cell.target, write.target));
    const earlier = cells[index];
    if (earlier) cells[index] = { ...earlier, ...latest };
    else cells.push({ target: write.target, before: write.before, ...latest });
  }
  return cells;
}

/** 画布上“标准”一节只有标题可选，草稿写在它的第 0 条。 */
function cellTarget(target: FieldRef): FieldRef {
  return target.kind === "text" && target.section === "standard" && target.index === undefined ? { ...target, index: 0 } : target;
}

export function cellFor(cells: DraftCell[], target: FieldRef): DraftCell | undefined {
  const ref = cellTarget(target);
  return cells.find((cell) => sameRef(cell.target, ref));
}

/** “第 7 轮”或“第 6、7 轮”。 */
export function roundsLabel(cells: DraftCell[]): string {
  const rounds = [...new Set(cells.map((cell) => cell.round))].sort((a, b) => a - b);
  return `第 ${rounds.join("、")} 轮`;
}

export function draftSummary(cells: DraftCell[]): string {
  return `${roundsLabel(cells)} Agent 写入 ${cells.length} 格`;
}

/** 后端给每张有未确认草稿的页加一条阻断项，挡住署名。 */
export function isDraftFinding(finding: Finding): boolean {
  return finding.id.startsWith("agent-draft:");
}
