import type { ViewerMaterial } from "@/model/ViewerMaterial";

export type Selection = ReadonlyMap<number, readonly string[]>;

export function occurrences(row: ViewerMaterial) {
  return row.candidates.flatMap((group) => group.occurrences);
}

export function toggle(current: Selection, row: ViewerMaterial, instance?: string): Selection {
  const next = new Map(current);
  const previous = current.get(row.bomRow) ?? [];
  const all = occurrences(row);
  let paths: readonly string[];
  if (!instance) {
    paths = previous.length === all.length ? [] : all;
  } else if (previous.includes(instance)) {
    // 同一行的下级候选取消时，父装配不能把它重新带回画面。
    paths = previous.filter((p) => p !== instance && !instance.startsWith(p + "/") && !p.startsWith(instance + "/"));
  } else {
    paths = all.filter((p) => previous.includes(p) || p === instance || p.startsWith(instance + "/"));
  }
  if (paths.length) next.set(row.bomRow, paths);
  else next.delete(row.bomRow);
  return next;
}

function normalize(value: string) {
  return value.normalize("NFKC").toLowerCase().replace(/[×*]/g, "x").replace(/[.\s-]/g, "");
}

export function search(rows: ViewerMaterial[], input: string) {
  const terms = input.trim().split(/\s+/).map(normalize).filter(Boolean);
  if (!terms.length) return rows;
  const query = normalize(input);
  const rank = (r: ViewerMaterial) => Number([r.drawingNo, r.partNo].some((s) => s && normalize(s) === query));
  return rows.filter((row) => {
    const fields = [row.drawingNo, row.partNo, row.name, row.specification].map((s) => normalize(s ?? ""));
    return terms.every((term) => fields.some((s) => s.includes(term)));
  }).sort((a, b) => rank(b) - rank(a));
}

// 回车只接受唯一的完整料号或图号，不把相近版次一起选中。
export function exact(rows: ViewerMaterial[], input: string) {
  const row = rows.length === 1 ? rows[0] : undefined;
  if (!row || row.state === "notFound") return;
  const query = normalize(input);
  if (query && [row.drawingNo, row.partNo].some((s) => s && normalize(s) === query)) return row;
}
