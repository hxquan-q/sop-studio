import { describe, expect, it } from "vitest";
import type { Finding } from "../model/Finding";
import { findingsFor, refHits, sameRef } from "./fieldRef";

const finding = (id: string, target: Finding["target"]): Finding => ({
  id,
  severity: "blocking",
  target,
  message: id,
  sources: [],
});

const qty: Finding["target"] = { kind: "material", partNo: "100", attr: "qtyPage" };

const findings = [
  finding("qty", qty),
  finding("torque", { kind: "parameter", name: "扭矩" }),
  finding("step", { kind: "text", section: "steps", index: 1 }),
  finding("tip", { kind: "callout", id: "c1" }),
];

describe("FieldRef 匹配", () => {
  it("同类同键才算同一元素", () => {
    expect(sameRef({ kind: "callout", id: "c1" }, { kind: "callout", id: "c1" })).toBe(true);
    expect(sameRef({ kind: "callout", id: "c1" }, { kind: "panel", id: "c1" })).toBe(false);
    expect(sameRef({ kind: "history", index: 0 }, { kind: "history", index: 1 })).toBe(false);
  });

  it("选中物料任一列时命中整行的发现", () => {
    expect(refHits({ kind: "material", partNo: "100", attr: "name" }, qty)).toBe(true);
    expect(refHits({ kind: "material", partNo: "200", attr: "qtyPage" }, qty)).toBe(false);
  });

  it("选中整节文本时命中节内各条", () => {
    expect(findingsFor({ kind: "text", section: "steps" }, findings).map((item) => item.id)).toEqual(["step"]);
    expect(findingsFor({ kind: "text", section: "steps", index: 0 }, findings)).toEqual([]);
    expect(findingsFor({ kind: "parameter", name: "扭矩" }, findings).map((item) => item.id)).toEqual(["torque"]);
  });
});