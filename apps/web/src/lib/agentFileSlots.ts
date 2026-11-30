export type FileKey = "stp" | "routing" | "bom";

export function classifySlot(fileName: string, existing: readonly FileKey[]): FileKey {
  if (/\.(?:stp|step)$/i.test(fileName)) return "stp";
  if (/(?:工艺|路线|routing)/i.test(fileName)) return "routing";
  if (/(?:bom|物料|清单|明细)/i.test(fileName)) return "bom";
  return (["routing", "bom"] as const).find((slot) => !existing.includes(slot)) ?? "routing";
}
