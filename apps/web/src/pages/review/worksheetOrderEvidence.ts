import type { FileChange } from "@/model/FileChange";

type WorksheetOrderEvidence =
  | { kind: "firstDifference"; position: string; before: string; after: string }
  | { kind: "unstructured" };

const orderPrefix = "调整工作表装订顺序";
const encodedStart = /^调整工作表装订顺序：保留表第 ([1-9]\d*) 位由「/u;
const separator = "」变为「";

/** #106 records a single prose observation, not a full sheet manifest. Decode only its exact, unambiguous format. */
export function worksheetOrderEvidence(change: FileChange): WorksheetOrderEvidence | undefined {
  if (change.kind !== "fileOnly" || change.pageId != null || !change.description.startsWith(orderPrefix)) return;
  const prefix = encodedStart.exec(change.description);
  if (!prefix?.[1] || !change.description.endsWith("」")) return { kind: "unstructured" };
  const [before, after, ...extra] = change.description.slice(prefix[0].length, -1).split(separator);
  if (extra.length || !before || !after || before === after) return { kind: "unstructured" };
  return { kind: "firstDifference", position: prefix[1], before, after };
}
