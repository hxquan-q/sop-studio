import type { FieldRef } from "../model/FieldRef";
import type { Finding } from "../model/Finding";

export function sameRef(a: FieldRef, b: FieldRef): boolean {
  switch (a.kind) {
    case "header":
      return b.kind === "header" && a.field === b.field;
    case "material":
      return b.kind === "material" && a.partNo === b.partNo && a.attr === b.attr;
    case "text":
      return b.kind === "text" && a.section === b.section && a.index === b.index;
    case "parameter":
      return b.kind === "parameter" && a.name === b.name;
    case "tool":
      return b.kind === "tool" && a.seq === b.seq;
    case "callout":
      return b.kind === "callout" && a.id === b.id;
    case "panel":
      return b.kind === "panel" && a.id === b.id;
    case "document":
      return b.kind === "document" && a.field === b.field;
    case "signoff":
      return b.kind === "signoff" && a.role === b.role;
    case "history":
      return b.kind === "history" && a.index === b.index;
    case "operation":
      return b.kind === "operation" && a.operationId === b.operationId;
  }
}

/** 选中元素是否被某个字段引用命中：物料按行匹配，文本缺序号时覆盖整节。 */
export function refHits(selected: FieldRef, target: FieldRef): boolean {
  if (selected.kind === "material") return target.kind === "material" && target.partNo === selected.partNo;
  if (selected.kind === "text") {
    return (
      target.kind === "text" &&
      target.section === selected.section &&
      (selected.index === undefined || target.index === undefined || selected.index === target.index)
    );
  }
  return sameRef(selected, target);
}

export function findingsFor(selected: FieldRef, findings: Finding[]): Finding[] {
  return findings.filter((finding) => refHits(selected, finding.target));
}
