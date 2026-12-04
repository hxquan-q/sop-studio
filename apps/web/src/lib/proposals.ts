import type { DecisionRequest } from "../model/DecisionRequest";
import type { Proposal } from "../model/Proposal";
import { projectPath, request } from "./api";

export function listProposals(projectId: string, signal?: AbortSignal) {
  return request<Proposal[]>(`${projectPath(projectId)}/proposals`, { signal });
}

export function decideProposal(projectId: string, proposalId: string, decision: "accept" | "reject", body: DecisionRequest) {
  return request<Proposal>(`${projectPath(projectId)}/proposals/${encodeURIComponent(proposalId)}/${decision}`, {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify(body),
  });
}
