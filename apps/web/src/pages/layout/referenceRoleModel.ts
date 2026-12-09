import { sheetKindLabels } from "@/lib/labels";
import type { ReferenceRoleCatalog } from "@/model/ReferenceRoleCatalog";
import type { ReferenceRoleSheet } from "@/model/ReferenceRoleSheet";
import type { ReferenceSheetClassification } from "@/model/ReferenceSheetClassification";
import type { SheetKind } from "@/model/SheetKind";
import type { WorkbookSheetIdentity } from "@/model/WorkbookSheetIdentity";

export const roles: SheetKind[] = ["cover", "contents", "flowChart", "repairFlow", "operation", "continuation"];

export function roleName(role: SheetKind) {
  return role === "flowChart" ? "生产流程图" : sheetKindLabels[role];
}

export function sheetName(identity: WorkbookSheetIdentity) {
  return `${identity.sheetName} · 索引 ${identity.sheetIndex}`;
}

export function sameSheet(a?: WorkbookSheetIdentity, b?: WorkbookSheetIdentity) {
  return a?.sheetIndex === b?.sheetIndex && a?.sheetName === b?.sheetName && a?.workbookSha256 === b?.workbookSha256;
}

export function isKnownSheet(catalog: ReferenceRoleCatalog, identity: WorkbookSheetIdentity) {
  return catalog.workbookSha256 === identity.workbookSha256 &&
    catalog.sheets.filter((item) => item.identity.sheetName === identity.sheetName).length === 1;
}

export function sourceRole(value: ReferenceSheetClassification) {
  if (value.basis === "declared") return roleName(value.sheetKind);
  if (value.basis === "notDeclared") return "原件未声明 · 用途未知";
  if (value.basis === "invalidDeclaration") return "原件声明无效 · 不推断";
  return "工作表无法读取 · 不推断";
}

export function eligibleParents(catalog: ReferenceRoleCatalog, child: WorkbookSheetIdentity) {
  return catalog.sheets.filter(({ identity, hidden, decision, sourceClassification }) => !hidden &&
    !sameSheet(identity, child) && isKnownSheet(catalog, identity) &&
    decision?.sheetKind === "operation" && sameSheet(decision.identity, identity) &&
    (sourceClassification.basis === "notDeclared" ||
      (sourceClassification.basis === "declared" && sourceClassification.sheetKind === "operation")));
}

export function dependentContinuations(catalog: ReferenceRoleCatalog, parent: WorkbookSheetIdentity) {
  return catalog.sheets.filter(({ identity, decision }) => decision?.sheetKind === "continuation" &&
    sameSheet(decision.identity, identity) && sameSheet(decision.parentSheet, parent));
}

export function editableRoles(entry: ReferenceRoleSheet, parents: number, dependents: number): SheetKind[] {
  const source = entry.sourceClassification;
  const candidates = source.basis === "notDeclared" ? roles : source.basis === "declared" ? [source.sheetKind] : [];
  return candidates.filter((role) => (role !== "continuation" || parents > 0) && (!dependents || role === "operation"));
}
