import type { Rect } from "../../model/Rect";
import type { SheetGrid } from "../../model/SheetGrid";
import type { SheetPreview } from "../../model/SheetPreview";

/** 96 DPI 下一个像素的 EMU 数。 */
export const EMU_PER_PX = 9525;

/** 列从 0 起，行从 1 起。 */
export type Cell = { col: number; row: number };
/** 单元格区域，四边都含。 */
export type Range = { c1: number; r1: number; c2: number; r2: number };
export type Box = { left: number; top: number; width: number; height: number };

export function columnName(index: number): string {
  let name = "";
  for (let n = index + 1; n > 0; n = Math.floor((n - 1) / 26)) {
    name = String.fromCharCode(65 + ((n - 1) % 26)) + name;
  }
  return name;
}

export function columnIndex(name: string): number {
  let n = 0;
  for (const letter of name.toUpperCase()) n = n * 26 + letter.charCodeAt(0) - 64;
  return n - 1;
}

export function cellName({ col, row }: Cell): string {
  return `${columnName(col)}${row}`;
}

export function parseCell(ref: string): Cell | undefined {
  const match = /^([A-Za-z]{1,3})([1-9]\d*)$/.exec(ref.trim());
  if (!match) return undefined;
  const [, letters = "", digits = ""] = match;
  return { col: columnIndex(letters), row: Number(digits) };
}

/** `A1:B2` 或单格 `A1`；两角顺序不限。 */
export function parseRange(ref: string): Range | undefined {
  const [first = "", second = first, ...rest] = ref.split(":");
  if (rest.length) return undefined;
  const a = parseCell(first);
  const b = parseCell(second);
  if (!a || !b) return undefined;
  return {
    c1: Math.min(a.col, b.col),
    r1: Math.min(a.row, b.row),
    c2: Math.max(a.col, b.col),
    r2: Math.max(a.row, b.row),
  };
}

export function rangeName({ c1, r1, c2, r2 }: Range): string {
  return `${cellName({ col: c1, row: r1 })}:${cellName({ col: c2, row: r2 })}`;
}

export function cellRange({ col, row }: Cell): Range {
  return { c1: col, r1: row, c2: col, r2: row };
}

function overlaps(a: Range, b: Range) {
  return a.c1 <= b.c2 && b.c1 <= a.c2 && a.r1 <= b.r2 && b.r1 <= a.r2;
}

/** 盖住这个格的合并区。 */
export function mergeAt(merges: readonly Range[], { col, row }: Cell): Range | undefined {
  return merges.find((m) => col >= m.c1 && col <= m.c2 && row >= m.r1 && row <= m.r2);
}

/** 把区域扩到完整盖住与它相交的合并区；扩大后可能碰到新的合并区，所以反复到不再变化。 */
export function coverMerges(range: Range, merges: readonly Range[]): Range {
  let current = range;
  for (let grown = true; grown;) {
    grown = false;
    for (const m of merges) {
      if (!overlaps(current, m)) continue;
      if (m.c1 < current.c1 || m.r1 < current.r1 || m.c2 > current.c2 || m.r2 > current.r2) {
        current = {
          c1: Math.min(current.c1, m.c1),
          r1: Math.min(current.r1, m.r1),
          c2: Math.max(current.c2, m.c2),
          r2: Math.max(current.r2, m.r2),
        };
        grown = true;
      }
    }
  }
  return current;
}

/** 表格一组的列：区域首行里各合并区左上格所在的列，没有合并的格就是本列。 */
export function tableColumns(range: Range, merges: readonly Range[]): string[] {
  const columns: string[] = [];
  for (let col = range.c1; col <= range.c2; col++) {
    const merge = mergeAt(merges, { col, row: range.r1 });
    if (!merge || merge.c1 === col) columns.push(columnName(col));
  }
  return columns;
}

export function emuToPx(emu: number, zoom: number): number {
  return (emu / EMU_PER_PX) * zoom;
}

/** 画出范围内各列左边、各行上边的像素位置，末项是右边界和下边界。 */
export type SheetLayout = { area: Range; xs: number[]; ys: number[] };

export function sheetLayout(area: Range, grid: SheetGrid, zoom: number): SheetLayout {
  const edges = (sizes: readonly number[], count: number) => {
    const out = [0];
    for (let i = 0; i < count; i++) out.push((out[i] ?? 0) + emuToPx(sizes[i] ?? 0, zoom));
    return out;
  };
  return { area, xs: edges(grid.columnsEmu, area.c2 - area.c1 + 1), ys: edges(grid.rowsEmu, area.r2 - area.r1 + 1) };
}

/** 区域裁到画出范围内的像素框；完全在范围外时为空。 */
export function rangeBox({ area, xs, ys }: SheetLayout, range: Range): Box | undefined {
  const c1 = Math.max(range.c1, area.c1) - area.c1;
  const c2 = Math.min(range.c2, area.c2) - area.c1;
  const r1 = Math.max(range.r1, area.r1) - area.r1;
  const r2 = Math.min(range.r2, area.r2) - area.r1;
  if (c1 > c2 || r1 > r2) return undefined;
  const left = xs[c1] ?? 0;
  const top = ys[r1] ?? 0;
  return { left, top, width: (xs[c2 + 1] ?? left) - left, height: (ys[r2 + 1] ?? top) - top };
}

/** 形状的 EMU 矩形以工作表左上角为原点，画出范围也从 A1 起，直接换算。 */
export function rectBox(rect: Rect, zoom: number): Box {
  return {
    left: emuToPx(rect.x, zoom),
    top: emuToPx(rect.y, zoom),
    width: emuToPx(rect.cx, zoom),
    height: emuToPx(rect.cy, zoom),
  };
}

export type SheetIndex = { area?: Range; merges: Range[]; texts: Map<string, string> };

export function indexSheet(preview: SheetPreview): SheetIndex {
  return {
    area: parseRange(preview.area),
    merges: preview.merges.flatMap((ref) => parseRange(ref) ?? []),
    texts: new Map(preview.cells.map((cell) => [cell.cell, cell.text])),
  };
}
