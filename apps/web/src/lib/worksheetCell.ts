import type { FieldRef } from "../model/FieldRef";
import type { Layout } from "../model/Layout";

/** 整节文字（含多条步骤）写在母版映射的同一格。 */
export function mappedCell(target: FieldRef, layout: Layout | undefined): string | undefined {
  if (!layout) return undefined;
  const field = (() => {
    switch (target.kind) {
      case "text": return target.section;
      case "parameter": return "parameters";
      case "header": return target.field;
      case "signoff": return target.role;
      case "document": return target.field === "number" ? "documentNumber" : target.field;
    }
  })();
  return layout.map.fields.find((entry) => entry.field === field)?.cell.toUpperCase();
}
