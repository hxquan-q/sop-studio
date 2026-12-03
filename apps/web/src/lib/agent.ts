import type { AgentTurn } from "../model/AgentTurn";
import type { AgentTurnRequest } from "../model/AgentTurnRequest";
import type { DecisionRequest } from "../model/DecisionRequest";
import type { Proposal } from "../model/Proposal";
import { projectPath, request } from "./api";

function post<T>(path: string, body?: unknown) {
  return request<T>(path, body === undefined ? { method: "POST" } : {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify(body),
  });
}

export function listTurns(projectId: string, pageId: string, signal?: AbortSignal) {
  const query = new URLSearchParams({ pageId });
  return request<AgentTurn[]>(`${projectPath(projectId)}/agent/turns?${query}`, { signal });
}

export function getTurn(projectId: string, turnId: string, signal?: AbortSignal) {
  return request<AgentTurn>(`${projectPath(projectId)}/agent/turns/${encodeURIComponent(turnId)}`, { signal });
}

export function ask(projectId: string, question: AgentTurnRequest) {
  return post<AgentTurn>(`${projectPath(projectId)}/agent/turns`, question);
}

export function cancelTurn(projectId: string, turnId: string) {
  return post<AgentTurn>(`${projectPath(projectId)}/agent/turns/${encodeURIComponent(turnId)}/cancel`);
}

export function listProposals(projectId: string, signal?: AbortSignal) {
  return request<Proposal[]>(`${projectPath(projectId)}/proposals`, { signal });
}

export function decideProposal(projectId: string, proposalId: string, decision: "accept" | "reject", body: DecisionRequest) {
  return post<Proposal>(`${projectPath(projectId)}/proposals/${encodeURIComponent(proposalId)}/${decision}`, body);
}
