import type { FileRole } from "../model/FileRole";
import type { FolderImport } from "../model/FolderImport";
import type { FolderFile } from "../model/FolderFile";
import type { FolderImport } from "../model/FolderImport";
import type { FolderState } from "../model/FolderState";

export const importWasCancelled = (status?: FolderImport) => status?.kind === "failed" && status.reason === "已手动取消";

export const roleLabels: Record<FileRole, string> = {
  route: "工艺路线",
  bom: "生产 BOM",
  step: "STEP",
  assembly: "实例清单",
  finishedSop: "成品 SOP",
  revision: "修订",
};

export const requiredSources = [
  { label: "装配几何", roles: ["step", "assembly"] },
  { label: "生产 BOM", roles: ["bom"] },
  { label: "工艺路线", roles: ["route"] },
] as const satisfies readonly { label: string; roles: readonly FileRole[] }[];

/** Describe only the already observed source scan, not permission to import. */
export function waitingSourceStatus(status: Extract<FolderImport, { kind: "waiting" }>) {
  if (status.duplicated.length || status.ambiguous.length) return "review";
  if (status.missing.length) return "missing";
  return "pending";
}

export function isOutput(state: FolderState, file: FolderFile) {
  return file.path.startsWith(`${state.outputDir}/`);
}

export function fileRole(file: FolderFile) {
  return file.assigned ?? (file.recognized.length === 1 ? file.recognized[0] : undefined);
}

export type SourceStatus = "current" | "changed" | "recognized" | "missing" | "duplicated" | "unlisted";

export function sourceStatus(state: FolderState, roles: readonly FileRole[]): { files: FolderFile[]; status: SourceStatus } {
  const files = state.files.filter((file) => {
    const role = fileRole(file);
    return !isOutput(state, file) && role && roles.includes(role) && (state.import.kind !== "imported" || file.source);
  });
  if (state.import.kind === "imported") {
    const status = files.some((file) => file.source === "changed") ? "changed" : files.length ? "current" : "unlisted";
    return { files, status };
  }
  if (state.import.kind === "waiting") {
    if (state.import.duplicated.some((role) => roles.includes(role))) return { files, status: "duplicated" };
    if (state.import.missing.some((role) => roles.includes(role))) {
      return { files, status: state.truncated ? "unlisted" : "missing" };
    }
  }
  return { files, status: files.length ? "recognized" : "unlisted" };
}
