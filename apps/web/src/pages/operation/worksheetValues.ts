import type { Page } from "../../model/Page";
import type { SheetMap } from "../../model/SheetMap";
import type { SheetField } from "../../model/SheetField";
import type { TableMap } from "../../model/TableMap";
import type { TableColumn } from "../../model/TableColumn";
import type { Quantity } from "../../model/Quantity";

function fill(pattern: string, values: Record<string, string | number>) {
  return pattern.replace(/\{(\w+)\}/g, (token, name: string) => String(values[name] ?? token));
}

export function worksheetValues(page: Page, map: SheetMap) {
  const formats = map.formats;
  function fieldValue(field: SheetField): string {
    switch (field) {
      case "product": case "operationName": case "operationCode": return page.header[field];
      case "drafter": case "reviewer": case "rechecker": case "approver": return page.signoff[field] ?? "";
      case "standard": return page.standard ? fill(formats.standard, { standard: page.standard }) : "";
      case "documentNumber": return page.document.number;
      case "templateNo": return fill(formats.templateNo, { templateNo: page.document.templateNo });
      case "pageOf": return fill(formats.pageOf, { page: page.document.page, pages: page.document.pages });
      case "parameters": return page.parameters.map(p => fill(formats.parameter, {
        name: p.name, value: p.value, unit: p.unit ?? "",
      })).join("\n");
      default: return page[field].map((text, i) => fill(formats.item, { n: i + 1, text })).join("\n");
    }
  }
  const values = new Map(map.fields.map(({ field, cell }) => [cell.toUpperCase(), fieldValue(field)]));
  function row(table: TableMap, seq: number, data: Partial<Record<TableColumn, string>>) {
    const offset = (seq - 1) % table.rows;
    const number = table.firstRow + (table.bottomUp ? table.rows - offset - 1 : offset);
    for (const { column, attr } of table.groups[Math.floor((seq - 1) / table.rows)] ?? []) {
      const value = data[attr];
      if (value !== undefined) values.set(column.toUpperCase() + number, value);
    }
  }
  const quantity = (q: Quantity) => q.kind === "asNeeded" ? formats.asNeeded :
    q.kind === "measured" ? String(q.value) + q.unit : String(q.value);
  for (const m of page.materials) row(map.materials, m.seq, {
    partNo: m.role.kind === "restated" ? fill(formats.restatedPartNo, { fromOperation: m.role.fromOperation }) : m.partNo,
    name: m.name, qty: quantity(m.qtyPage),
  });
  for (const t of page.tools) row(map.tools, t.seq, { name: t.name, qty: quantity(t.qty) });
  page.history.forEach((entry, i) => row(map.history, i + 1, entry));
  return values;
}
