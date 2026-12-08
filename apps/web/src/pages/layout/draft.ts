import type { CellField } from "../../model/CellField";
import type { ColumnMap } from "../../model/ColumnMap";
import type { DraftCheckbox } from "../../model/DraftCheckbox";
import type { PreviewShape } from "../../model/PreviewShape";
import type { SheetField } from "../../model/SheetField";
import type { SheetMap } from "../../model/SheetMap";
import type { TableColumn } from "../../model/TableColumn";
import type { TableMap } from "../../model/TableMap";
import type { TableKey } from "./labels";
import { columnIndex, coverMerges, rangeName, type Range } from "./sheet";

/** 等工程师在工作表上点选的指认。 */
export type Pending =
  | { kind: "field"; field: SheetField }
  | { kind: "table"; table: TableKey; addGroup: boolean }
  | { kind: "slot" }
  | { kind: "checkbox" };

/** 各表各组框选到的全部列，含选了“不用”、没写进版式的列。 */
export type Regions = Record<TableKey, string[][]>;

export function withField(fields: readonly CellField[], field: SheetField, cell?: string): CellField[] {
  const rest = fields.filter((item) => item.field !== field);
  return cell ? [...rest, { field, cell }] : rest;
}

export function withTable(map: SheetMap, key: TableKey, table: TableMap): SheetMap {
  const next = { ...map };
  next[key] = table;
  return next;
}

export function withColumn(group: readonly ColumnMap[], column: string, attr: TableColumn | undefined): ColumnMap[] {
  const rest = group.filter((item) => item.column !== column);
  const next = attr ? [...rest, { attr, column }] : rest;
  return next.sort((a, b) => columnIndex(a.column) - columnIndex(b.column));
}

export function groupColumns(group: readonly ColumnMap[], region: readonly string[] = []): string[] {
  return [...new Set([...region, ...group.map((item) => item.column)])].sort((a, b) => columnIndex(a) - columnIndex(b));
}

/** 各组在工作表上的区域：行取表格的行，列从组里最左到最右。 */
export function tableRanges(table: TableMap, regions: readonly string[][], merges: readonly Range[]): string[] {
  if (table.rows <= 0) return [];
  return table.groups.flatMap((group, at) => {
    const columns = groupColumns(group, regions[at]).map(columnIndex);
    if (!columns.length) return [];
    const range = { c1: Math.min(...columns), r1: table.firstRow, c2: Math.max(...columns), r2: table.firstRow + table.rows - 1 };
    return [rangeName(coverMerges(range, merges))];
  });
}

export type Candidate = PreviewShape & { fill: string };

/** 能当勾选框的形状：有纯色填充、没有文字的普通形状。 */
export function isCandidate(shape: PreviewShape): shape is Candidate {
  return shape.kind === "shape" && Boolean(shape.fill) && !shape.text.trim();
}

/** 未选中色取形状当前的填充；选中色取其他候选形状里出现最多的另一种填充，没有就用黑色。 */
export function newCheckbox(shape: Candidate, candidates: readonly Candidate[]): DraftCheckbox {
  const counts = new Map<string, number>();
  for (const other of candidates) {
    if (other.id !== shape.id && other.fill !== shape.fill) counts.set(other.fill, (counts.get(other.fill) ?? 0) + 1);
  }
  let checkedFill = "000000";
  let most = 0;
  for (const [fill, count] of counts) {
    if (count > most) {
      checkedFill = fill;
      most = count;
    }
  }
  return { shapeId: shape.id, flag: "hsf", value: true, checkedFill, uncheckedFill: shape.fill };
}
