/**
 * Maps the merged-cell `SopSheet` produced by `buildStepSheet` onto Univer's `IWorkbookData`.
 * The Univer checkboxes stay in the studio view; this file only shapes plain data so the mapping
 * can be asserted without a browser.
 */
import type { SopSheet } from "./sheet";

export type UniverCellData = { v?: string | number };
export type UniverCellMatrix = Record<number, Record<number, UniverCellData>>;

export interface UniverMergeRange {
  startRow: number;
  startColumn: number;
  endRow: number;
  endColumn: number;
}

export interface UniverWorksheetData {
  id: string;
  name: string;
  rowCount: number;
  columnCount: number;
  cellData: UniverCellMatrix;
  mergeData: UniverMergeRange[];
  defaultRowHeight: number;
  defaultColumnWidth: number;
}

export interface UniverWorkbookData {
  id: string;
  name: string;
  sheetOrder: string[];
  sheets: Record<string, UniverWorksheetData>;
}

/** Column widths for A..F: the instruction column is the wide one. */
const COLUMN_WIDTHS = [160, 120, 96, 96, 96, 220];

export function toUniverWorksheet(sheet: SopSheet): UniverWorksheetData {
  return {
    id: sheet.id,
    name: sheet.name,
    rowCount: sheet.rowCount,
    columnCount: sheet.columnCount,
    cellData: sheet.cellData as UniverCellMatrix,
    mergeData: sheet.mergeData.map((m) => ({ ...m })),
    defaultRowHeight: 22,
    defaultColumnWidth: 96,
  };
}

export function columnWidths(): number[] {
  return [...COLUMN_WIDTHS];
}

export function toUniverWorkbook(sheet: SopSheet, workbookName: string): UniverWorkbookData {
  const worksheet = toUniverWorksheet(sheet);
  return {
    id: `wb_${sheet.id}`,
    name: workbookName.slice(0, 31),
    sheetOrder: [worksheet.id],
    sheets: { [worksheet.id]: worksheet },
  };
}

/** Univer returns `null`/`undefined` for an empty cell; the compiler side reads an empty string. */
export function valuesToRows(
  values: Array<Array<string | number | boolean | null | undefined | void>>,
): Array<Array<string | number | null>> {
  return values.map((row) =>
    row.map((cell) => {
      if (cell === undefined || cell === null) return null;
      return typeof cell === "boolean" ? String(cell) : cell;
    }),
  );
}
