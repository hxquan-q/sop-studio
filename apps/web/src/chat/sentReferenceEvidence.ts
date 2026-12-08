import type { Route } from "../lib/route";
import type { Reference } from "../model/Reference";
import type { Workspace } from "./labels";

type Destination = Extract<Route, { page: "operation" }>;

export type SentReferenceEvidence = {
  key: string;
  projectId?: string;
  kind: "工序" | "页面" | "零件";
  label: string;
  detail?: string;
  unavailable?: string;
  destination?: Destination;
  opensPartPage?: boolean;
};

function identity(ref: Reference) {
  if (ref.kind === "operation") return { kind: "工序" as const, id: ref.operationId };
  if (ref.kind === "page") return { kind: "页面" as const, id: ref.pageId };
  if (ref.kind === "part") return { kind: "零件" as const, id: ref.partNo };
  return undefined;
}

export function sentReferenceEvidence(references: readonly Reference[], { workspace, owner, activeProjectId, conversationLoaded }: {
  workspace?: Workspace; owner?: string; activeProjectId?: string; conversationLoaded: boolean;
}): SentReferenceEvidence[] {
  if (!references.length) return [];
  const seen = new Set<string>();
  const scoped = workspace && owner && workspace.projectId === owner && workspace.project.id === owner ? workspace : undefined;
  const ops = new Map(scoped?.project.route.map((op) => [op.id, op]));
  return references.flatMap<SentReferenceEvidence>((ref) => {
    const record = identity(ref);
    if (!record || typeof record.id !== "string" || !record.id.trim()) return [];
    const { kind, id } = record;
    const key = JSON.stringify([ref.kind, id]);
    if (seen.has(key)) return [];
    seen.add(key);
    const base = { key, kind, label: id };
    if (!conversationLoaded) return [{ ...base, unavailable: "项目状态未核验" }];
    if (!owner) return [{ ...base, unavailable: "未绑定项目" }];
    if (!scoped) return [{ ...base, unavailable: (activeProjectId ?? workspace?.projectId) && (activeProjectId ?? workspace?.projectId) !== owner
      ? "其他项目引用" : "项目状态未核验" }];

    if (ref.kind === "operation") {
      const op = ops.get(id);
      if (op) return [{ ...base, label: op.code, detail: op.name, projectId: owner,
        destination: { page: "operation", operationId: op.id } }];
    } else if (ref.kind === "page") {
      const page = scoped.pages.find((candidate) => candidate.id === id);
      const op = page && ops.get(page.operationId);
      if (page && op) return [{ ...base, label: page.sheetName,
        detail: `工序 ${op.code}${page.document.page ? ` · 第 ${page.document.page} 页` : ""}`,
        projectId: owner, destination: { page: "operation", operationId: op.id, pageId: page.id } }];
    } else {
      const placements = scoped.pages.flatMap((page) => {
        const material = page.materials.find((line) => line.partNo === id);
        const op = ops.get(page.operationId);
        return material && op ? [{ page, op, material }] : [];
      });
      if (placements.length === 1) {
        const { page, op, material } = placements[0]!;
        return [{ ...base, detail: [material.name, `${op.code} · ${page.sheetName}`].filter(Boolean).join(" · "),
          projectId: owner, destination: { page: "operation", operationId: op.id, pageId: page.id }, opensPartPage: true }];
      }
      if (placements.length > 1) return [{ ...base, unavailable: `出现于 ${placements.length} 张工序页，未记录具体页` }];
    }
    return [{ ...base, unavailable: "对象已不可定位" }];
  });
}
