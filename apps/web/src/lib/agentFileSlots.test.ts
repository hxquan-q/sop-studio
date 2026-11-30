import { describe, expect, it } from "vitest";
import { classifySlot } from "./agentFileSlots";

describe("classifySlot", () => {
  it("reserves the model slot for STEP files", () => {
    expect(classifySlot("assembly.step", [])).toBe("stp");
    expect(classifySlot("assembly.stp", ["routing"])).toBe("stp");
  });

  it("classifies routing and BOM files by name", () => {
    expect(classifySlot("工艺路线.csv", [])).toBe("routing");
    expect(classifySlot("物料清单.xls", [])).toBe("bom");
    expect(classifySlot("生产明细.xls", [])).toBe("bom");
  });

  it("uses routing and BOM for unrecognized files even when they arrive before STEP", () => {
    const routingSlot = classifySlot("schedule.xlsx", []);
    const modelSlot = classifySlot("assembly.step", [routingSlot]);
    const bomSlot = classifySlot("export.csv", [routingSlot, modelSlot]);

    expect([routingSlot, modelSlot, bomSlot]).toEqual(["routing", "stp", "bom"]);
  });
});
