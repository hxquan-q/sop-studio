import type { ErrorBody } from "../model/ErrorBody";
import type { RevisionReceipt } from "../model/RevisionReceipt";
import { projectPath } from "./api";

export type ReceiptScope = { projectId: string; revision: number; sha256: string; size: number };
export type ReceiptIssue = "unsupported" | "missingRevision" | "archiveUnavailable" | "archiveMismatch" | "forbidden"
  | "unexpectedReceipt" | "unsupportedFormat" | "unavailable";
type ReceiptRead = { kind: "ready"; file: Blob; observed: boolean } | { kind: ReceiptIssue };

function receiptIssue(status: number, detail: string | undefined, revision: number): ReceiptIssue {
  if (status === 401 || status === 403) return "forbidden";
  // The current API uses status and a human-readable error, not a stable error enum.
  // Give precise advice only for its known messages; ambiguous failures stay unknown.
  if (status === 404 && detail === "没有这个接口") return "unsupported";
  if (status === 404 && detail === `找不到修订 ${revision}`) return "missingRevision";
  if (status === 500 && detail === `修订 ${revision} 的归档工作簿读不到，请从备份恢复该修订的原件`) return "archiveUnavailable";
  if (status === 500 && detail === `修订 ${revision} 的归档工作簿校验失败，请从备份恢复该修订的原件`) return "archiveMismatch";
  return "unavailable";
}

export async function readRevisionReceipt({ projectId, revision, sha256, size }: ReceiptScope, signal: AbortSignal): Promise<ReceiptRead> {
  let response: Response;
  try {
    response = await fetch(`/api${projectPath(projectId)}/revisions/${revision}/receipt`, {
      method: "GET", cache: "no-store", signal,
    });
  } catch {
    return { kind: "unavailable" };
  }
  if (!response.ok) {
    const problem: ErrorBody | null = await response.json().catch(() => null);
    return { kind: receiptIssue(response.status, problem?.error, revision) };
  }
  try {
    // Keep the exact JSON bytes the server supplied; never synthesize a receipt from the current project.
    if (response.headers.get("content-type")?.split(";")[0]?.trim() !== "application/json") return { kind: "unsupportedFormat" };
    const bytes = await response.arrayBuffer();
    const proof: Partial<RevisionReceipt> | null = JSON.parse(new TextDecoder("utf-8", { fatal: true }).decode(bytes));
    if (proof?.schemaVersion !== 1 || proof.sourceBinding !== "notRecorded" ||
        (proof.workbook?.kind !== "observed" && proof.workbook?.kind !== "notInspected")) return { kind: "unsupportedFormat" };
    if (proof.projectId !== projectId || proof.revision !== revision || proof.xlsxSha256 !== sha256 || proof.size !== size) {
      return { kind: "unexpectedReceipt" };
    }
    return { kind: "ready", file: new Blob([bytes], { type: "application/json" }), observed: proof.workbook.kind === "observed" };
  } catch {
    return { kind: "unsupportedFormat" };
  }
}
