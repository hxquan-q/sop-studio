import { describe, expect, it } from "vitest";

const sources = import.meta.glob("./**/*.{ts,tsx}", { query: "?raw", import: "default", eager: true }) as Record<string, string>;

describe("workbench UI rules", () => {
  it("does not use explanatory Alert/Modal/Tooltip components or native title tooltips", () => {
    for (const [file, source] of Object.entries(sources)) {
      if (file.endsWith("ui-rules.test.ts")) continue;
      expect(source, file).not.toMatch(/import\s*\{[^}]*\b(Callout|Tooltip|Modal)\b[^}]*\}\s*from\s*["']@raystack\/apsara/);
      expect(source, file).not.toMatch(/<(Callout|Tooltip|Modal)([\s>]|$)/);
      expect(source, file).not.toMatch(/\stitle=\{/);
      expect(source, file).not.toMatch(/className=\{?["'`][^"'`]*\b(field-note|settings-note)\b/);
    }
  });
});
