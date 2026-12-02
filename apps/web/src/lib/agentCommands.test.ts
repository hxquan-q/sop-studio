import { describe, expect, it } from "vitest";
import { isExplicitCommand, parseCommand, type AgentCommandContext } from "./agentCommands";

function context(
  stage: AgentCommandContext["stage"] = "human_confirm",
  overrides: Partial<AgentCommandContext> = {},
): AgentCommandContext {
  return {
    stage,
    defaultJobId: "ZX-1149-V1.01",
    signerReady: true,
    reviewOperations: [
      { opCode: "OP10", signed: true },
      { opCode: "OP20", signed: false },
    ],
    ...overrides,
  };
}

describe("parseCommand", () => {
  it.each(["全部采纳", "accept all", "/accept all"])("parses acceptance command %s", (text) => {
    expect(parseCommand(text, context())).toEqual({ type: "accept_all" });
  });

  it.each(["全部拒绝", "reject all"])("parses rejection command %s", (text) => {
    expect(parseCommand(text, context())).toEqual({ type: "reject_all" });
  });

  it("parses confirm with an optional job id and uses the default id", () => {
    expect(parseCommand("确认", context())).toEqual({ type: "confirm", jobId: "ZX-1149-V1.01" });
    expect(parseCommand("/confirm ZX-1149-V2", context())).toEqual({ type: "confirm", jobId: "ZX-1149-V2" });
    expect(parseCommand("确认", context("human_confirm", { defaultJobId: " " }))).toEqual({
      type: "reply",
      text: "请填写作业号后再确认。",
    });
  });

  it("parses signing and reports missing signer identity", () => {
    expect(parseCommand("签署 OP10", context("human_review"))).toEqual({ type: "sign", opCode: "OP10" });
    expect(
      parseCommand("sign OP10", context("human_review", { signerReady: false })),
    ).toEqual({ type: "reply", text: "请先填写 PE 和 QE 签署人" });
  });

  it("parses adoption and release commands", () => {
    expect(parseCommand("采纳 OP10", context("human_review"))).toEqual({ type: "adopt", opCode: "OP10" });
    expect(parseCommand("release", context("release"))).toEqual({ type: "release" });
    expect(parseCommand("放行", context("release"))).toEqual({ type: "release" });
    expect(parseCommand("下载 XLSX", context("release"))).toEqual({ type: "download" });
  });

  it("resolves real routing operation codes case-insensitively", () => {
    const routingOperations = context("human_review", {
      reviewOperations: [
        { opCode: "P02", signed: false },
        { opCode: "T04-1", signed: false },
        { opCode: "PA04", signed: false },
        { opCode: "OP10A", signed: false },
      ],
    });
    expect(parseCommand("签署 P02", routingOperations)).toEqual({ type: "sign", opCode: "P02" });
    expect(parseCommand("签署 OP10A", routingOperations)).toEqual({ type: "sign", opCode: "OP10A" });
    expect(parseCommand("@T04-1 加一步复核", routingOperations).type).toBe("reply");
    expect(isExplicitCommand("@T04-1 加一步复核")).toBe(false);
    expect(parseCommand("采纳 pa04", routingOperations)).toEqual({ type: "adopt", opCode: "PA04" });
    expect(parseCommand("签署 P99", routingOperations)).toEqual({
      type: "reply",
      text: "未找到工序 P99",
    });
  });

  it("parses new conversation commands from any stage", () => {
    expect(parseCommand("新建", context("human_review"))).toEqual({ type: "new" });
    expect(parseCommand("new", context("release"))).toEqual({ type: "new" });
  });

  it("parses only explicit revision commands and leaves ordinary review questions for Agent", () => {
    expect(parseCommand("修订 OP20 补充尺寸复核", context("human_review"))).toEqual({
      type: "revise",
      opCode: "OP20",
      text: "补充尺寸复核",
    });
    expect(parseCommand("A10-1 用到哪些实体？尺寸多大？", context("human_review")).type).toBe("reply");
    expect(parseCommand("请把检验要求写清楚", context("human_review")).type).toBe("reply");
    expect(isExplicitCommand("签署 P99")).toBe(true);
    expect(parseCommand("签署 P99", context("human_review"))).toEqual({ type: "reply", text: "未找到工序 P99" });
    expect(isExplicitCommand("A10-1 需要签署吗？")).toBe(false);
    expect(isExplicitCommand("放行有哪些阻塞？")).toBe(false);
    expect(isExplicitCommand("release blockers")).toBe(false);
    expect(isExplicitCommand("放行")).toBe(true);
  });

  it("explains a failed generation without blocking the existing repair commands", () => {
    const failed = context("agent_generate", { generationFailed: true });
    expect(parseCommand("放行", failed)).toEqual({
      type: "reply",
      text: "有工序生成失败，请在「逐工序生成」卡片中查看原因或重新生成。",
    });
    expect(parseCommand("修订 OP20 补充尺寸复核", failed)).toEqual({
      type: "revise",
      opCode: "OP20",
      text: "补充尺寸复核",
    });
    expect(parseCommand("采纳 OP20", failed)).toEqual({ type: "adopt", opCode: "OP20" });
    expect(parseCommand("签署 OP10", failed)).toEqual({ type: "sign", opCode: "OP10" });
    const previouslyReleased = { ...failed, hasReleasedPackage: true };
    expect(parseCommand("下载 XLSX", previouslyReleased)).toEqual({ type: "download" });
    expect(parseCommand("放行", previouslyReleased)).toEqual(parseCommand("放行", failed));
    expect(parseCommand("放行", context("agent_generate"))).toEqual({
      type: "reply",
      text: "Agent 正在逐工序生成作业内容。",
    });
  });

  it("answers with the current wait state for unrecognized or out-of-stage commands", () => {
    expect(parseCommand("全部采纳", context("agent_parse"))).toEqual({
      type: "reply",
      text: "我正在解析 BOM、工艺路线和 3D 模型。",
    });
    expect(parseCommand("随便说点什么", context("human_confirm"))).toEqual({
      type: "reply",
      text: "我正在等待你确认物料分配并生成工序。",
    });
    expect(parseCommand("再改一下", context("human_review", { reviewOperations: [] }))).toEqual({
      type: "reply",
      text: "我正在等待你逐工序验收；可发送“修订 OPxx 内容”或“签署 OPxx”。",
    });
  });
});
