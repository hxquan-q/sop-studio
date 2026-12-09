import { describe, expect, it } from "vitest";
import { pickedFocus } from "./RenderForm";

type Groups = Parameters<typeof pickedFocus>[0];

const groups = [
  { row: 3, candidates: [{ occurrenceId: "2/16" }, { occurrenceId: "2/16/22" }] },
  { row: 5, candidates: [{ occurrenceId: "2/7" }] },
] as unknown as Groups;

describe("拾取结果换成焦点选项", () => {
  it("实例本身是候选时直接用它", () => {
    expect(pickedFocus(groups, "2/7")).toBe("5:2/7");
    expect(pickedFocus(groups, "2/16/22")).toBe("3:2/16/22");
  });

  it("否则用包含它的最深一级候选", () => {
    expect(pickedFocus(groups, "2/16/22/4")).toBe("3:2/16/22");
    expect(pickedFocus(groups, "2/16/3")).toBe("3:2/16");
  });

  it("编号只按整段比较，不属于本工序用料时为空", () => {
    expect(pickedFocus(groups, "2/160")).toBeUndefined();
    expect(pickedFocus(groups, "2")).toBeUndefined();
    expect(pickedFocus(groups, "3/7")).toBeUndefined();
  });
});
