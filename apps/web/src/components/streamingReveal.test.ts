import { describe, expect, it } from "vitest";
import { holdBackUnclosedInline, planReveal, REVEAL_TICK_MS, snapToTokenBoundary } from "./streamingReveal";

describe("snapToTokenBoundary", () => {
  it("不拆开英文单词和代理对，中文按字断开", () => {
    expect(snapToTokenBoundary("hello world", 3)).toBe(5);
    expect(snapToTokenBoundary("hello world", 8)).toBe(11);
    expect(snapToTokenBoundary("中文测试", 2)).toBe(2);
    expect(snapToTokenBoundary("a😀b", 2)).toBe(3);
  });

  it("越界或非有限数回到边界", () => {
    expect(snapToTokenBoundary("abc", -1)).toBe(0);
    expect(snapToTokenBoundary("abc", 99)).toBe(3);
    expect(snapToTokenBoundary("abc", Number.NaN)).toBe(0);
  });
});

describe("holdBackUnclosedInline", () => {
  it("藏起未闭合的行内标记和链接", () => {
    expect(holdBackUnclosedInline("**bold")).toBe("");
    expect(holdBackUnclosedInline("前文 **bold")).toBe("前文 ");
    expect(holdBackUnclosedInline("用 `code")).toBe("用 ");
    expect(holdBackUnclosedInline("see [link")).toBe("see ");
    expect(holdBackUnclosedInline("see [link](http://x")).toBe("see ");
  });

  it("闭合的标记、转义和围栏代码块原样保留", () => {
    expect(holdBackUnclosedInline("**bold** 和 `code`")).toBe("**bold** 和 `code`");
    expect(holdBackUnclosedInline("\\*literal")).toBe("\\*literal");
    expect(holdBackUnclosedInline("```\ncode\n```")).toBe("```\ncode\n```");
    expect(holdBackUnclosedInline("a_b_c")).toBe("a_b_c");
  });
});

describe("planReveal", () => {
  const text = "hello world this is a long sentence";

  it("不再流式时立即显示全文", () => {
    expect(planReveal({ shown: "hel", target: text, streaming: false })).toEqual({ shown: text, done: true });
  });

  it("按帧推进并在词元边界停住，落后时追赶", () => {
    const first = planReveal({ shown: "", target: text, streaming: true, elapsedMs: REVEAL_TICK_MS, charsPerSecond: 10 });
    expect(first.shown).toBe("hello");
    expect(first.done).toBe(false);

    const second = planReveal({ shown: first.shown, target: text, streaming: true, elapsedMs: REVEAL_TICK_MS, charsPerSecond: 10 });
    expect(second.shown.startsWith(first.shown)).toBe(true);
    expect(second.shown.length).toBeGreaterThan(first.shown.length);

    const late = planReveal({ shown: "", target: "abcdef ghijkl", streaming: true, elapsedMs: 1000, charsPerSecond: 2 });
    expect(late.shown).toBe("abcdef");
  });

  it("流式中未闭合的行内标记不会闪成字面符号", () => {
    const held = planReveal({ shown: "", target: "**bold", streaming: true, elapsedMs: 1000, charsPerSecond: 1000 });
    expect(held.shown).toBe("");
    expect(held.done).toBe(false);

    const already = planReveal({ shown: "abc", target: "abc**", streaming: true, elapsedMs: 1000, charsPerSecond: 1000 });
    expect(already.shown).toBe("abc");
  });

  it("目标前缀不匹配或已显示完时直接收口", () => {
    expect(planReveal({ shown: "xyz", target: text, streaming: true })).toEqual({ shown: text, done: true });
    expect(planReveal({ shown: text, target: text, streaming: true })).toEqual({ shown: text, done: true });
  });
});
