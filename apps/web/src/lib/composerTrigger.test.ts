import { describe, expect, it } from "vitest";
import { detectComposerTrigger } from "./composerTrigger";

describe("detectComposerTrigger", () => {
  it("detects slash commands at the start of a word", () => {
    expect(detectComposerTrigger("/全部", 3)).toEqual({ kind: "command", query: "全部", start: 0 });
    expect(detectComposerTrigger("请 /签署", 5)).toEqual({ kind: "command", query: "签署", start: 2 });
  });

  it("detects operation references and filters by the text before the caret", () => {
    expect(detectComposerTrigger("@A10-1", 6)).toEqual({ kind: "op", query: "A10-1", start: 0 });
    expect(detectComposerTrigger("修订 @A10-1 内容", 9)).toEqual({ kind: "op", query: "A10-1", start: 3 });
  });

  it("does not treat an in-word marker or a completed operation reference as an autocomplete trigger", () => {
    expect(detectComposerTrigger("mail@example.com", 8)).toBeNull();
    expect(detectComposerTrigger("@A10-1 ", 7)).toBeNull();
    expect(detectComposerTrigger("/确认 ZX-1149", 13)).toBeNull();
    expect(detectComposerTrigger("plain message", 13)).toBeNull();
  });
});
