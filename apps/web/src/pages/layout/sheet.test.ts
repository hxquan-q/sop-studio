import { describe, expect, it } from "vitest";
import {
  columnIndex,
  columnName,
  coverMerges,
  emuToPx,
  mergeAt,
  parseRange,
  rangeBox,
  rangeName,
  sheetLayout,
  tableColumns,
  type Range,
} from "./sheet";

const range = (ref: string): Range => parseRange(ref)!;

describe("列字母", () => {
  it("列号与字母互换", () => {
    expect([0, 25, 26, 29, 701, 702].map(columnName)).toEqual(["A", "Z", "AA", "AD", "ZZ", "AAA"]);
    expect(["A", "Z", "AA", "AD", "ad"].map(columnIndex)).toEqual([0, 25, 26, 29, 29]);
  });

  it("区域两角顺序不限，单格也是区域", () => {
    expect(parseRange("D3:B1")).toEqual({ c1: 1, r1: 1, c2: 3, r2: 3 });
    expect(rangeName(range("C5"))).toBe("C5:C5");
    expect(parseRange("A0")).toBeUndefined();
    expect(parseRange("A1:")).toBeUndefined();
  });
});

describe("EMU 换算", () => {
  it("一像素 9525 EMU，再乘缩放", () => {
    expect(emuToPx(9525, 1)).toBe(1);
    expect(emuToPx(9525 * 64, 0.5)).toBe(32);
  });

  it("区域按列宽行高累加成像素框，超出画出范围的部分裁掉", () => {
    const layout = sheetLayout(range("A1:C2"), { maxDigitWidthPx: 7, columnsEmu: [9525 * 10, 9525 * 20, 9525 * 30], rowsEmu: [9525 * 5, 9525 * 6] }, 1);
    expect(layout.xs).toEqual([0, 10, 30, 60]);
    expect(rangeBox(layout, range("B2:C2"))).toEqual({ left: 10, top: 5, width: 50, height: 6 });
    expect(rangeBox(layout, range("C1:E9"))).toEqual({ left: 30, top: 0, width: 30, height: 11 });
    expect(rangeBox(layout, range("F1"))).toBeUndefined();
  });
});

describe("合并区命中", () => {
  const merges = [range("B2:D2"), range("D3:E4")];

  it("格落在合并区内时找到那个合并区", () => {
    expect(mergeAt(merges, { col: 2, row: 2 })).toEqual(range("B2:D2"));
    expect(mergeAt(merges, { col: 0, row: 2 })).toBeUndefined();
  });

  it("拖选区域扩到盖住相交的合并区，连带碰到的也扩进来", () => {
    expect(rangeName(coverMerges(range("C2"), merges))).toBe("B2:D2");
    expect(rangeName(coverMerges(range("C2:D3"), merges))).toBe("B2:E4");
    expect(rangeName(coverMerges(range("A5:A6"), merges))).toBe("A5:A6");
  });

  it("表格的列取首行各合并区左上格所在列", () => {
    expect(tableColumns(range("A2:F3"), merges)).toEqual(["A", "B", "E", "F"]);
  });
});
