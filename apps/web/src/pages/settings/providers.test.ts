import { describe, expect, it } from "vitest";
import { formatTokens, testSummary } from "./providers";

describe("formatTokens", () => {
  it("按十进制和 1024 倍数缩写", () => {
    expect(formatTokens(1_000_000)).toBe("1M");
    expect(formatTokens(384_000)).toBe("384K");
    expect(formatTokens(131_072)).toBe("128K");
    expect(formatTokens(8192)).toBe("8K");
    expect(formatTokens(1500)).toBe("1500");
  });
});

describe("testSummary", () => {
  it("成功写延迟和模型数，失败写原因", () => {
    expect(testSummary({ kind: "ok", latencyMs: 128, models: 6 })).toBe("128 ms · 6 个模型");
    expect(testSummary({ kind: "failed", message: "还没填密钥" })).toBe("连接失败：还没填密钥");
  });
});
