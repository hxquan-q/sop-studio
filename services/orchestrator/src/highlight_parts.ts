import type { EvalBody, HighlightPart } from "./op_view";
import type { StoredJobState } from "./server";

export type HighlightSelection =
  | { ok: true; parts: HighlightPart[] }
  | { ok: false; code: string; message: string };

export function highlightCandidates(job: StoredJobState, opCode: string, bodies: EvalBody[] | null): HighlightPart[] {
  const operation = job.operations.get(opCode);
  if (!operation || operation.slice.active_parts.length > 0 || !bodies) return [];

  const historical = new Set(operation.slice.historical_occurrences);
  const evalNames = new Set(bodies.filter((body) => body.bbox).map((body) => body.name));
  const graphParts = (job.product_graph as { parts?: unknown[] } | undefined)?.parts ?? [];
  const partsByCode = new Map<string, { part_code: string; bom_name: string; occurrences: string[] }>();

  for (const value of graphParts) {
    if (!value || typeof value !== "object") continue;
    const part = value as { part_code?: unknown; bom_name?: unknown; occurrences?: unknown };
    if (typeof part.part_code !== "string" || typeof part.bom_name !== "string" || !Array.isArray(part.occurrences)) continue;
    partsByCode.set(part.part_code, {
      part_code: part.part_code,
      bom_name: part.bom_name,
      occurrences: part.occurrences.filter((name): name is string => typeof name === "string"),
    });
  }

  if (partsByCode.size === 0) {
    for (const operation of job.operations.values()) {
      for (const part of operation.slice.active_parts) {
        if (!partsByCode.has(part.part_code)) {
          partsByCode.set(part.part_code, {
            part_code: part.part_code,
            bom_name: part.bom_name,
            occurrences: part.occurrences,
          });
        }
      }
    }
  }

  return [...partsByCode.values()]
    .map((part) => ({
      ...part,
      occurrences: [...new Set(part.occurrences.filter((name) => historical.has(name) && evalNames.has(name)))],
    }))
    .filter((part) => part.occurrences.length > 0);
}

export function resolveHighlightParts(
  job: StoredJobState,
  opCode: string,
  partCodes: unknown,
  bodies: EvalBody[] | null,
): HighlightSelection {
  const operation = job.operations.get(opCode);
  if (!operation) return { ok: false, code: "OP_NOT_FOUND", message: `未找到工序 ${opCode}` };
  if (operation.slice.active_parts.length > 0) {
    return { ok: false, code: "HIGHLIGHT_REQUIRES_PROCESS_ONLY", message: "只有无物料工序可以设置实体高亮" };
  }
  if (!Array.isArray(partCodes) || partCodes.length < 1 || partCodes.length > 8 ||
      partCodes.some((code) => typeof code !== "string" || !code.trim())) {
    return { ok: false, code: "INVALID_HIGHLIGHT_PARTS", message: "高亮零件必须是 1 至 8 个有效物料编码" };
  }
  const codes = partCodes as string[];
  if (new Set(codes).size !== codes.length) {
    return { ok: false, code: "DUPLICATE_HIGHLIGHT_PARTS", message: "高亮零件编码不能重复" };
  }
  const candidates = new Map(highlightCandidates(job, opCode, bodies).map((part) => [part.part_code, part]));
  const parts = codes.map((code) => candidates.get(code));
  if (parts.some((part) => !part)) {
    return { ok: false, code: "INVALID_HIGHLIGHT_PARTS", message: "选择的零件未在本工序历史装配实体中找到" };
  }
  return { ok: true, parts: parts as HighlightPart[] };
}
