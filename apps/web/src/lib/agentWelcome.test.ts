import { describe, expect, it } from "vitest";
import type { JobDetail } from "./api";
import { agentWelcomeText } from "./agentWelcome";

function makeJob(): JobDetail {
  return {
    job_id: "ZX-1149KM-V1.01-R4",
    bom_version: "V1.01",
    blockers: ["待签署"],
    operations: [
      {
        slice: { is_critical_star: true },
        generation: { state: "done" },
        signoff: { process_engineer: "PE", quality_engineer: "QE" },
      },
      { slice: { is_critical_star: false }, generation: { state: "failed" } },
    ],
  } as unknown as JobDetail;
}

describe("agentWelcomeText", () => {
  it("summarizes a loaded saved job", () => {
    expect(agentWelcomeText(makeJob(), false)).toBe(
      "已打开作业 ZX-1149KM-V1.01-R4：2 道工序（★ 1），已生成 1/2，已签署 1/2，阻塞 1 项。",
    );
  });

  it("shows release status and reserves import copy for empty sessions", () => {
    expect(agentWelcomeText(makeJob(), false, true)).toContain("，已放行。");
    expect(agentWelcomeText(null, false)).toContain("我在等 STP");
    expect(agentWelcomeText(null, true)).toContain("正在解析已导入");
  });
});
