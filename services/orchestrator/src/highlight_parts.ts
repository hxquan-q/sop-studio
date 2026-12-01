import type { EvalBody, HighlightPart, Vec3 } from "./op_view";
import type { StoredJobState, StoredOperationState } from "./server";

export type HighlightSelection =
  | { ok: true; parts: HighlightPart[] }
  | { ok: false; code: string; message: string };

function isVec3(value: unknown): value is Vec3 {
  return Array.isArray(value) && value.length === 3 && value.every((coordinate) => typeof coordinate === "number" && Number.isFinite(coordinate));
}

function collectCandidates(job: StoredJobState, opCode: string, bodies: EvalBody[] | null): HighlightPart[] {
  const operation = job.operations.get(opCode);
  if (!operation || operation.slice.active_parts.length > 0 || !bodies) return [];

  const historical = new Set(operation.slice.historical_occurrences);
  const evalNames = new Set(bodies.filter((body) => body.bbox).map((body) => body.name));
  const graphParts = (job.product_graph as { parts?: unknown[] } | undefined)?.parts ?? [];
  const entries = [...job.operations.entries()];
  const operationIndex = entries.findIndex(([code]) => code === opCode);
  if (operationIndex < 0) return [];
  const installedParts = new Map<string, HighlightPart>();

  for (const [, priorOperation] of entries.slice(0, operationIndex)) {
    for (const part of priorOperation.slice.active_parts) {
      const existing = installedParts.get(part.part_code);
      installedParts.set(part.part_code, {
        part_code: part.part_code,
        bom_name: part.bom_name || existing?.bom_name || part.part_code,
        occurrences: [...new Set([...(existing?.occurrences ?? []), ...part.occurrences])],
        anchors_mm: [
          ...(existing?.anchors_mm ?? []),
          ...(part.synthesized_anchors_mm ?? []).filter(isVec3),
        ],
      });
    }
  }

  for (const value of graphParts) {
    if (!value || typeof value !== "object") continue;
    const part = value as { part_code?: unknown; bom_name?: unknown; occurrences?: unknown; synthesized_anchors_mm?: unknown };
    if (typeof part.part_code !== "string" || !installedParts.has(part.part_code)) continue;
    const installed = installedParts.get(part.part_code)!;
    installedParts.set(part.part_code, {
      ...installed,
      bom_name: typeof part.bom_name === "string" ? part.bom_name : installed.bom_name,
      occurrences: Array.isArray(part.occurrences)
        ? part.occurrences.filter((name): name is string => typeof name === "string")
        : installed.occurrences,
      anchors_mm: Array.isArray(part.synthesized_anchors_mm)
        ? part.synthesized_anchors_mm.filter(isVec3)
        : installed.anchors_mm,
    });
  }

  return [...installedParts.values()]
    .map((part) => {
      const occurrences = [...new Set(part.occurrences.filter((name) => historical.has(name) && evalNames.has(name)))];
      const anchors = [...new Map((part.anchors_mm ?? []).map((anchor) => [anchor.join(","), anchor])).values()];
      const { anchors_mm: _anchors, ...candidate } = part;
      return { ...candidate, occurrences, ...(anchors.length ? { anchors_mm: anchors } : {}) };
    })
    .filter((part) => part.occurrences.length > 0 || (part.anchors_mm?.length ?? 0) > 0);
}

function isEnvelopePart(part: HighlightPart, bodies: EvalBody[]): boolean {
  const boxes = bodies.filter((body) => body.bbox);
  if (boxes.length === 0) return false;
  const wholeMin = [Infinity, Infinity, Infinity];
  const wholeMax = [-Infinity, -Infinity, -Infinity];
  for (const body of boxes) {
    for (let axis = 0; axis < 3; axis += 1) {
      wholeMin[axis] = Math.min(wholeMin[axis]!, body.bbox!.min[axis]!);
      wholeMax[axis] = Math.max(wholeMax[axis]!, body.bbox!.max[axis]!);
    }
  }
  const occurrences = new Set(part.occurrences);
  const partBodies = boxes.filter((body) => occurrences.has(body.name));
  if (partBodies.length === 0) return false;
  const partMin = [Infinity, Infinity, Infinity];
  const partMax = [-Infinity, -Infinity, -Infinity];
  for (const body of partBodies) {
    for (let axis = 0; axis < 3; axis += 1) {
      partMin[axis] = Math.min(partMin[axis]!, body.bbox!.min[axis]!);
      partMax[axis] = Math.max(partMax[axis]!, body.bbox!.max[axis]!);
    }
  }
  const coversAxes = wholeMax.reduce((count, max, axis) => {
    const extent = max - wholeMin[axis]!;
    const partExtent = partMax[axis]! - partMin[axis]!;
    return count + (extent > 0 && partExtent / extent >= 0.7 ? 1 : 0);
  }, 0);
  return coversAxes >= 2;
}

export function envelopeOccurrenceNames(job: StoredJobState, opCode: string, bodies: EvalBody[]): Set<string> {
  return new Set(
    collectCandidates(job, opCode, bodies)
      .filter((part) => isEnvelopePart(part, bodies))
      .flatMap((part) => part.occurrences),
  );
}

export interface HighlightCandidateRow {
  part_code: string;
  bom_name: string;
  kind: "body" | "anchor";
  count: number;
  envelope: boolean;
}

export function operationHighlightText(operation: StoredOperationState): string {
  const routing = operation.routing;
  return [
    operation.op_name ?? operation.slice.sheet_name,
    ...(operation.routing_steps ?? []),
    ...(routing?.mutual_checks ?? []),
    ...(routing?.self_checks ?? []),
    ...(routing?.notes ?? []),
    ...(routing?.params ?? []),
  ].join("\n");
}

export function rankHighlightCandidatesForOperation(
  candidates: HighlightCandidateRow[],
  operationText: string,
): Array<HighlightCandidateRow & { named_in_operation: boolean }> {
  return candidates
    .map((candidate, index) => {
      const baseName = candidate.bom_name.split("\\", 1)[0]!.trim();
      return {
        ...candidate,
        named_in_operation: !candidate.envelope && Array.from(baseName).length >= 3 && operationText.includes(baseName),
        index,
      };
    })
    .sort((a, b) => Number(b.named_in_operation) - Number(a.named_in_operation) || a.index - b.index)
    .map(({ index: _index, ...candidate }) => candidate);
}

/** Filters model picks to operation-named candidates, or passes them through when none are named. */
export function groundHighlightPartCodesForOperation(
  candidates: HighlightCandidateRow[],
  operationText: string,
  proposedCodes: string[],
): string[] {
  const named = rankHighlightCandidatesForOperation(candidates, operationText)
    .filter((candidate) => !candidate.envelope && candidate.named_in_operation);
  if (!named.length) return [...proposedCodes];
  const namedCodes = new Set(named.map((candidate) => candidate.part_code));
  const grounded = proposedCodes.filter((code) => namedCodes.has(code));
  return grounded.length ? grounded : [...proposedCodes];
}

export function listHighlightCandidates(
  job: StoredJobState,
  opCode: string,
  bodies: EvalBody[] | null,
  limit = 80,
): HighlightCandidateRow[] {
  if (!bodies) return [];
  return collectCandidates(job, opCode, bodies)
    .map((part) => ({
      part_code: part.part_code,
      bom_name: part.bom_name.slice(0, 180),
      kind: part.occurrences.length > 0 ? "body" as const : "anchor" as const,
      count: part.occurrences.length > 0 ? part.occurrences.length : part.anchors_mm?.length ?? 0,
      envelope: isEnvelopePart(part, bodies),
    }))
    .sort((a, b) => Number(a.envelope) - Number(b.envelope))
    .slice(0, limit);
}

export function highlightCandidates(
  job: StoredJobState,
  opCode: string,
  bodies: EvalBody[] | null,
  limit = 80,
): HighlightPart[] {
  if (!bodies) return [];
  const candidates = new Set(listHighlightCandidates(job, opCode, bodies, limit)
    .filter((part) => !part.envelope).map((part) => part.part_code));
  return collectCandidates(job, opCode, bodies).filter((part) => candidates.has(part.part_code));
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
  if (!Array.isArray(partCodes) || partCodes.length < 1 || partCodes.length > 20 ||
      partCodes.some((code) => typeof code !== "string" || !code.trim())) {
    return { ok: false, code: "INVALID_HIGHLIGHT_PARTS", message: "高亮零件必须是 1 至 20 个有效物料编码" };
  }
  const codes = partCodes as string[];
  if (new Set(codes).size !== codes.length) {
    return { ok: false, code: "DUPLICATE_HIGHLIGHT_PARTS", message: "高亮零件编码不能重复" };
  }
  const allCandidates = collectCandidates(job, opCode, bodies);
  const listed = listHighlightCandidates(job, opCode, bodies, Number.POSITIVE_INFINITY);
  const envelopeCodes = new Set(listed.filter((part) => part.envelope).map((part) => part.part_code));
  const selectableCodes = new Set(listed.filter((part) => !part.envelope).map((part) => part.part_code));
  const candidates = new Map(allCandidates.filter((part) => selectableCodes.has(part.part_code)).map((part) => [part.part_code, part]));
  const parts = codes.map((code) => candidates.get(code));
  if (parts.some((part) => !part)) {
    if (codes.some((code) => envelopeCodes.has(code))) {
      return {
        ok: false,
        code: "INVALID_HIGHLIGHT_PARTS",
        message: "不能高亮覆盖整机范围的外壳或盖板，请选择工序实际操作的具体零件",
      };
    }
    return { ok: false, code: "INVALID_HIGHLIGHT_PARTS", message: "选择的零件未在本工序历史装配实体中找到" };
  }
  return { ok: true, parts: parts as HighlightPart[] };
}
