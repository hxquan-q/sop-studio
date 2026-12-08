import type { Revision } from "../../model/Revision";
import type { Signature } from "../../model/Signature";
import type { SignRole } from "../../model/SignRole";

export const signOrder: readonly SignRole[] = ["drafter", "reviewer", "rechecker", "approver"];

export function countVerifiedArchiveSignatures(revision: Revision, signatures: readonly Signature[]) {
  return signOrder.filter((role) => signatures.some((item) =>
    item.revision === revision.number && item.role === role && item.sha256 === revision.file.sha256)).length;
}
