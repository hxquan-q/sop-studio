import type { Page } from "../../model/Page";

export function protectionNeedsDecision(page: Page, field: "hsf" | "esd"): boolean {
  const decision = page.overrides.findLast((entry) =>
    entry.field.kind === "header" && entry.field.field === field && entry.basis.kind === "engineer");
  switch (decision?.after.trim()) {
    case "勾选":
    case "true":
      return !page.header[field];
    case "未勾选":
    case "false":
      return page.header[field];
    default:
      return true;
  }
}
