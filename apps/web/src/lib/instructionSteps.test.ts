import { describe, expect, it } from "vitest";
import { hasInstructionStepMarkers, splitInstructionSteps } from "./instructionSteps";

describe("splitInstructionSteps", () => {
  it("splits Chinese-numbered steps without breaking part numbers", () => {
    const text =
      "1、检查盖板\\SGR8.040.9779-A..\\Ro\\盖板(一)×1 PC 的外观。2、将调谐杆\\SGR8.926.2941 Ro\\防呆螺杆M4x14 × 4 PC 按对应位置穿入盖板。3、将调谐螺杆…";

    expect(splitInstructionSteps(text)).toEqual([
      "检查盖板\\SGR8.040.9779-A..\\Ro\\盖板(一)×1 PC 的外观",
      "将调谐杆\\SGR8.926.2941 Ro\\防呆螺杆M4x14 × 4 PC 按对应位置穿入盖板",
      "将调谐螺杆…",
    ]);
  });

  it("keeps unmarked text as one item", () => {
    expect(splitInstructionSteps("检查盖板 SGR8.040.9779 后放入工装。")).toEqual([
      "检查盖板 SGR8.040.9779 后放入工装。",
    ]);
    expect(hasInstructionStepMarkers("检查盖板 SGR8.040.9779 后放入工装。")).toBe(false);
  });
});
