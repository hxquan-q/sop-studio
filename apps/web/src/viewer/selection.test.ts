import { expect, test } from "vitest";
import type { ViewerMaterial } from "@/model/ViewerMaterial";
import { toggle } from "./selection";
import { selectBodies } from "./scene";
import { Mesh } from "three";

test("同一 BOM 行同时列出父装配和下级候选时，取消一个子件会解除覆盖它的父选项", () => {
  const row: ViewerMaterial = {
    sequence: "1", parentSequence: null,
    bomRow: 2, partNo: "P", drawingNo: "ABC1234-A", name: "盖板", specification: null,
    qtyProduct: { kind: "count", value: 2 }, state: "needsReview", differences: [],
    candidates: [
      { component: "A", count: 1, occurrences: ["1"], reason: "图号一致" },
      { component: "B", count: 2, occurrences: ["1/1", "1/2"], reason: "上级候选里的零件" },
    ],
  };
  const bodies = ["1/1", "1/2", "10/1"].map((path) => ({ path, meshes: [new Mesh()] }));
  const all = toggle(new Map(), row);
  const some = toggle(all, row, "1/1");
  expect(selectBodies(bodies, some.get(2)!).map((b) => b.path)).toEqual(["1/2"]);
  expect(selectBodies(bodies, toggle(some, row, "1").get(2)!)).toHaveLength(2);
});
