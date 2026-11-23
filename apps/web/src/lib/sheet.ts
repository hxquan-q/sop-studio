/**
 * Turns a merged-cell step sheet from the orchestrator into a Univer workbook snapshot.
 * Kept free of Univer imports so it is testable in jsdom and reusable by the studio view.
 */
import type { OperationSlice } from "../lib/api";

export interface SopSheetCell {
  v?: string | number;
  s?: string;
}

/** Row-major grid of a single step sheet, one entry per (row, col). */
export interface SopSheet {
  id: string;
  name: string;
  rowCount: number;
  columnCount: number;
  cellData: Record<number, Record<number, SopSheetCell>>;
  mergeData: Array<{ startRow: number; startColumn: number; endRow: number; endColumn: number }>;
}

const MERGED_TITLE = { startRow: 0, startColumn: 0, endRow: 0, endColumn: 5 };
const MERGED_INSTRUCTION = { startRow: 3, startColumn: 0, endRow: 7, endColumn: 5 };

function cell(v: string | number | undefined): SopSheetCell | undefined {
  return v === undefined || v === "" ? undefined : { v };
}

/** The compiler's sheet_name repeats the op_code as a prefix ("P01-1 预制盖板一"); the UI shows the code separately. */
export function opName({ op_code, sheet_name }: { op_code: string; sheet_name: string }): string {
  const rest = sheet_name.startsWith(op_code) ? sheet_name.slice(op_code.length).trim() : sheet_name;
  return rest.replace(/^★\s*/, "");
}

export function buildStepSheet(slice: OperationSlice, instructions: string): SopSheet {
  const rows: string[][] = [
    [`${slice.op_code} ${opName(slice)}`],
    [`产品通道 ${slice.channel}${slice.is_critical_star ? " · ★ 关键工位" : ""}`],
    [
      slice.jig_codes.length > 0
        ? `工装 ${slice.jig_codes.join(", ")}`
        : "无专用工装",
    ],
    // rows 3..7 host the merged instruction block
  ];

  const parts = slice.active_parts.map(
    (p) => `${p.bom_name} (${p.part_code}) × ${p.bom_qty} ${p.unit}`,
  );
  const constraints = slice.authorized_constraints.map((c) => {
    const bits = [c.driver_bit, c.torque_spec].filter(Boolean).join(" ");
    return bits ? `${c.kind}: ${bits}` : c.kind;
  });

  const rowsAfterInstructions = [
    ["物料清单", ...parts],
    ["装配约束", ...constraints],
    slice.allowed_warnings.length > 0 ? ["工艺提示", slice.allowed_warnings.join("；")] : ["工艺提示", "无"],
    ["切片哈希", slice.slice_sha256],
  ];

  const allRows: string[][] = [...rows, ...rowsAfterInstructions];
  const rowCount = Math.max(allRows.length + 8, 20);
  const columnCount = 6;

  const cellData: Record<number, Record<number, SopSheetCell>> = {};
  const put = (row: number, col: number, value: string | number | undefined) => {
    const c = cell(value);
    if (!c) return;
    cellData[row] ??= {};
    cellData[row]![col] = c;
  };

  put(0, 0, allRows[0]![0]);
  put(1, 0, allRows[1]![0]);
  put(2, 0, allRows[2]![0]);
  put(3, 0, instructions);

  let row = 8;
  for (const line of rowsAfterInstructions) {
    line.forEach((value, col) => put(row, col, value));
    row += 1;
  }

  return {
    id: `sheet_${slice.op_code.replace(/[^A-Za-z0-9]/g, "_")}`,
    name: slice.sheet_name.slice(0, 31),
    rowCount,
    columnCount,
    cellData,
    mergeData: [MERGED_TITLE, MERGED_INSTRUCTION],
  };
}

/** Read-back used after an in-place Univer edit: the merged instruction block, rows 3..7. */
export function readInstructions(rows: Array<Array<string | number | null>>): string {
  return rows
    .slice(3, 8)
    .map((r) => String(r[0] ?? "").trim())
    .filter(Boolean)
    .join("\n");
}

/**
 * The inverse of {@link readInstructions} for the 5x1 merged range A4:A8: the whole text goes
 * into the visible top-left cell, as {@link buildStepSheet} writes it; the covered cells are cleared.
 */
export function instructionRowsFor(text: string): Array<Array<string>> {
  return [[text], [""], [""], [""], [""]];
}
