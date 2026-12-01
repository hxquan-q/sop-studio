import { create } from "zustand";
import {
  buildSuggestions,
  currentStage,
  deriveStages,
  mergeAcceptedAssignments,
  type AssignmentDecision,
  type SuggestedAssignment,
} from "../lib/agentPipeline";
import {
  ApiError,
  type HighlightSuggestionProgress,
  type IngestDetail,
  type IngestUpload,
  type StoredAgentChatTurn,
} from "../lib/api";
import type { TranscriptEntry } from "../lib/agentTimeline";
import { clearCurrentJobId } from "../lib/jobSession";
import { applyAgentEvent, type AgentRunTurn } from "../lib/agentRun";
import type { ReleaseOutcome } from "./workbench";
import { useWorkbenchStore } from "./workbench";

const SIGNER_STORAGE_KEY = "sop-studio.signer";

export interface AgentPipelineState {
  ingestId: string | null;
  ingest: IngestDetail | null;
  uploading: boolean;
  suggestions: SuggestedAssignment[] | null;
  suggesting: boolean;
  suggestError: string | null;
  highlightSuggestionsLoading: Record<string, boolean>;
  highlightSuggestionsError: Record<string, string>;
  highlightSuggestionsProgress: Record<string, HighlightSuggestionProgress>;
  confirming: boolean;
  error: string | null;
  signer: { pe: string; qe: string };
  transcript: TranscriptEntry[];
  agentTurnsByJob: Record<string, AgentRunTurn[]>;
  activeAgentRunId: string | null;
  activeAgentRunJobId: string | null;
  start: (upload: IngestUpload) => Promise<void>;
  suggest: () => Promise<void>;
  suggestHighlights: (jobId: string, opCodes?: string[]) => Promise<void>;
  decide: (code: string, decision: AssignmentDecision) => void;
  decideAll: (decision: AssignmentDecision) => void;
  reassign: (code: string, opCode: string) => void;
  confirm: (jobId: string) => Promise<void>;
  setSigner: (pe: string, qe: string) => void;
  say: (text: string, tag?: TranscriptEntry["tag"]) => void;
  reply: (text: string, tag?: TranscriptEntry["tag"]) => void;
  hydrateAgentTurns: (jobId: string, turns: StoredAgentChatTurn[]) => void;
  runAgent: (jobId: string, message: string, opCode?: string, afterItemId?: string) => Promise<void>;
  stopAgentRun: () => void;
  acceptAgentProposal: (jobId: string, proposalId: string) => Promise<void>;
  rejectAgentProposal: (jobId: string, proposalId: string) => Promise<void>;
  approve: (opCode: string, clearReason?: string) => Promise<void>;
  revise: (opCode: string, text: string) => Promise<void>;
  adopt: (opCode: string) => Promise<void>;
  release: () => Promise<ReleaseOutcome>;
  reset: () => void;
}

let runToken = 0;
let pollTimer: number | null = null;
let transcriptSequence = 0;
let agentRunSequence = 0;
let agentRunController: AbortController | null = null;

function readSigner(): { pe: string; qe: string } {
  try {
    const raw = localStorage.getItem(SIGNER_STORAGE_KEY);
    if (!raw) return { pe: "", qe: "" };
    const parsed: unknown = JSON.parse(raw);
    if (typeof parsed !== "object" || parsed === null || !("pe" in parsed) || !("qe" in parsed)) {
      return { pe: "", qe: "" };
    }
    return {
      pe: typeof parsed.pe === "string" ? parsed.pe : "",
      qe: typeof parsed.qe === "string" ? parsed.qe : "",
    };
  } catch {
    return { pe: "", qe: "" };
  }
}

function errorMessage(error: unknown): string {
  return error instanceof Error ? error.message : String(error);
}

function clearPollTimer() {
  if (pollTimer === null) return;
  window.clearTimeout(pollTimer);
  pollTimer = null;
}

function scheduleIngestPoll(token: number, ingestId: string) {
  if (token !== runToken) return;
  clearPollTimer();
  pollTimer = window.setTimeout(() => {
    pollTimer = null;
    void pollIngest(token, ingestId);
  }, 1000);
}

async function pollIngest(token: number, ingestId: string) {
  if (token !== runToken) return;
  const api = useWorkbenchStore.getState().api;
  if (!api) {
    useAgentPipelineStore.setState({ error: "runtime transport is not ready" });
    return;
  }

  try {
    const ingest = await api.getIngest(ingestId);
    if (token !== runToken) return;
    useAgentPipelineStore.setState({ ingest, error: null });

    if (Object.values(ingest.stages).some((stage) => stage.state === "running")) {
      scheduleIngestPoll(token, ingestId);
      return;
    }

    if (ingest.stages.bom.state === "done" && ingest.stages.routing.state === "done") {
      void useAgentPipelineStore.getState().suggest().catch(() => {});
    }
  } catch (error) {
    if (token === runToken) useAgentPipelineStore.setState({ error: errorMessage(error) });
  }
}

function getWorkbenchApi() {
  const api = useWorkbenchStore.getState().api;
  if (!api) throw new Error("runtime transport is not ready");
  return api;
}

function clearWorkbenchJob() {
  clearCurrentJobId();
  useWorkbenchStore.setState({ jobId: null, job: null, lastRelease: null });
}

function currentTimelineAnchor() {
  const pipeline = useAgentPipelineStore.getState();
  const workbench = useWorkbenchStore.getState();
  const stage = currentStage(
    deriveStages({
      ingestId: pipeline.ingestId,
      ingest: pipeline.ingest,
      uploading: pipeline.uploading,
      suggesting: pipeline.suggesting,
      suggestError: pipeline.suggestError,
      suggestions: pipeline.suggestions,
      confirming: pipeline.confirming,
      job: workbench.job,
      generationStreaming: workbench.generationStreaming,
      lastRelease: workbench.lastRelease,
    }),
  );

  switch (stage) {
    case "import":
      return "import_card";
    case "agent_parse":
      return "parse";
    case "agent_assign":
    case "human_confirm":
      return "assign_card";
    case "agent_generate":
      return "generate_batch";
    case "human_review":
      return "review_board";
    case "release":
      return "release_card";
  }
}

function appendTranscript(role: TranscriptEntry["role"], text: string, tag?: TranscriptEntry["tag"]) {
  const entry: TranscriptEntry = {
    id: `transcript-${Date.now()}-${++transcriptSequence}`,
    role,
    text,
    afterItemId: currentTimelineAnchor(),
    at: new Date().toISOString(),
    ...(tag ? { tag } : {}),
  };
  useAgentPipelineStore.setState((state) => ({ transcript: [...state.transcript, entry] }));
}

function storedAgentTurn(turn: StoredAgentChatTurn): AgentRunTurn {
  const active = turn.parts.some(
    (part) => part.kind === "tool" && part.state === "running" ||
      part.kind === "reasoning" && part.streaming,
  );
  const failed = turn.parts.some(
    (part) => part.kind === "text" && /^(?:AGENT_|CONTEXT_)/u.test(part.text),
  );
  return {
    id: turn.id,
    role: turn.role === "user" ? "user" : "assistant",
    status: active ? "running" : failed ? "error" : "done",
    parts: turn.parts,
    at: turn.at,
    afterItemId: turn.after_item_id ?? "welcome",
  };
}

function updateProposalPart(
  turns: AgentRunTurn[],
  proposalId: string,
  state: "pending" | "accepted" | "rejected" | "stale",
  error?: string,
  renderStatus?: "rendering" | "failed",
): AgentRunTurn[] {
  return turns.map((turn) => ({
    ...turn,
    parts: turn.parts.map((part) =>
      part.kind === "approval" && part.id === proposalId
        ? {
            ...part,
            state,
            render_status: renderStatus,
            error,
          }
        : part,
    ),
  }));
}

async function waitForHighlightView(jobId: string, opCode: string): Promise<void> {
  const api = getWorkbenchApi();
  const path = `/api/v1/jobs/${encodeURIComponent(jobId)}/operations/${encodeURIComponent(opCode)}/view`;
  for (let attempt = 0; attempt < 60; attempt += 1) {
    if (attempt > 0) await new Promise((resolve) => setTimeout(resolve, 500));
    try {
      await api.fetchBlob(path);
      return;
    } catch (error) {
      if (error instanceof ApiError && error.status === 404) continue;
      throw error;
    }
  }
  throw new Error("等待工位视图渲染超时");
}

export const useAgentPipelineStore = create<AgentPipelineState>((set, get) => ({
  ingestId: null,
  ingest: null,
  uploading: false,
  suggestions: null,
  suggesting: false,
  suggestError: null,
  highlightSuggestionsLoading: {},
  highlightSuggestionsError: {},
  highlightSuggestionsProgress: {},
  confirming: false,
  error: null,
  signer: readSigner(),
  transcript: [],
  agentTurnsByJob: {},
  activeAgentRunId: null,
  activeAgentRunJobId: null,

  start: async (upload) => {
    const token = ++runToken;
    clearPollTimer();
    clearWorkbenchJob();
    set({
      ingestId: null,
      ingest: null,
      uploading: true,
      suggestions: null,
      suggesting: false,
      suggestError: null,
      highlightSuggestionsLoading: {},
      highlightSuggestionsError: {},
      highlightSuggestionsProgress: {},
      confirming: false,
      error: null,
    });
    try {
      const api = getWorkbenchApi();
      const { ingest_id: ingestId } = await api.startIngest(upload);
      if (token !== runToken) {
        void api.cancelIngest(ingestId).catch(() => {});
        return;
      }
      set({ ingestId, uploading: false });
      scheduleIngestPoll(token, ingestId);
    } catch (error) {
      if (token === runToken) set({ uploading: false, error: errorMessage(error) });
      throw error;
    }
  },

  suggest: async () => {
    const { ingestId, ingest, suggesting } = get();
    if (suggesting) return;
    if (!ingestId || !ingest) throw new Error("ingest is not ready");
    const token = runToken;
    set({ suggesting: true, suggestError: null });
    try {
      const { assignments } = await getWorkbenchApi().suggestMaterialOps(ingestId, ingest.routing_steps);
      if (token !== runToken) return;
      set({
        suggestions: buildSuggestions(assignments, ingest.bom_rows, ingest.routing_steps),
        suggesting: false,
      });
    } catch (error) {
      if (token === runToken) set({ suggesting: false, suggestError: errorMessage(error) });
      throw error;
    }
  },

  suggestHighlights: async (jobId, opCodes) => {
    set((state) => {
      const progress = { ...state.highlightSuggestionsProgress };
      delete progress[jobId];
      return {
        highlightSuggestionsLoading: { ...state.highlightSuggestionsLoading, [jobId]: true },
        highlightSuggestionsError: { ...state.highlightSuggestionsError, [jobId]: "" },
        highlightSuggestionsProgress: progress,
      };
    });
    try {
      const result = await getWorkbenchApi().suggestHighlights(jobId, opCodes, (progress) => {
        set((state) => ({
          highlightSuggestionsProgress: { ...state.highlightSuggestionsProgress, [jobId]: progress },
        }));
      });
      set((state) => {
        const errors = { ...state.highlightSuggestionsError };
        if (result.failures.length) {
          errors[jobId] = result.failures.map((failure) => `${failure.op_code}：${failure.message}`).join("；");
        } else {
          delete errors[jobId];
        }
        return {
          highlightSuggestionsLoading: { ...state.highlightSuggestionsLoading, [jobId]: false },
          highlightSuggestionsError: errors,
        };
      });
      const workbench = useWorkbenchStore.getState();
      if (workbench.jobId === jobId) await workbench.refreshJob();
    } catch (error) {
      set((state) => ({
        highlightSuggestionsLoading: { ...state.highlightSuggestionsLoading, [jobId]: false },
        highlightSuggestionsError: {
          ...state.highlightSuggestionsError,
          [jobId]: errorMessage(error),
        },
      }));
      throw error;
    }
  },

  decide: (code, decision) =>
    set((state) => ({
      suggestions:
        state.suggestions?.map((suggestion) =>
          suggestion.code === code ? { ...suggestion, decision } : suggestion,
        ) ?? null,
    })),

  decideAll: (decision) =>
    set((state) => ({
      suggestions: state.suggestions?.map((suggestion) => ({ ...suggestion, decision })) ?? null,
    })),

  reassign: (code, opCode) =>
    set((state) => ({
      suggestions:
        state.suggestions?.map((suggestion) =>
          suggestion.code === code ? { ...suggestion, op_code: opCode, decision: "accepted" } : suggestion,
        ) ?? null,
    })),

  confirm: async (jobId) => {
    const { ingestId, ingest, suggestions } = get();
    if (!ingestId || !ingest || suggestions === null) {
      const error = new Error("material suggestions are not ready");
      set({ error: error.message });
      throw error;
    }
    if (suggestions.some((suggestion) => suggestion.decision === "pending")) {
      const error = new Error("请先接受或驳回所有物料建议");
      set({ error: error.message });
      throw error;
    }

    const token = runToken;
    set({ confirming: true, error: null });
    try {
      const routingSteps = mergeAcceptedAssignments(ingest.routing_steps, suggestions);
      await useWorkbenchStore.getState().confirmIngest(ingestId, jobId, routingSteps);
      if (token !== runToken) {
        if (useWorkbenchStore.getState().jobId === jobId) clearWorkbenchJob();
        return;
      }

      const workbench = useWorkbenchStore.getState();
      if (workbench.job?.job_id !== jobId) await workbench.loadJob(jobId);
      if (token !== runToken) return;

      set({ confirming: false });
      await useWorkbenchStore.getState().generateStream();
    } catch (error) {
      if (token === runToken) set({ confirming: false, error: errorMessage(error) });
      throw error;
    }
  },

  setSigner: (pe, qe) => {
    const signer = { pe, qe };
    try {
      localStorage.setItem(SIGNER_STORAGE_KEY, JSON.stringify({ pe: pe.trim(), qe: qe.trim() }));
    } catch {
    }
    set({ signer });
  },

  say: (text, tag) => appendTranscript("user", text, tag),
  reply: (text, tag) => appendTranscript("agent", text, tag),

  hydrateAgentTurns: (jobId, turns) => {
    if (get().activeAgentRunJobId === jobId) return;
    set((state) => ({
      agentTurnsByJob: {
        ...state.agentTurnsByJob,
        [jobId]: turns.map(storedAgentTurn),
      },
    }));
  },

  runAgent: async (jobId, message, opCode, afterItemId = currentTimelineAnchor()) => {
    if (agentRunController) throw new Error("Agent 正在运行");
    const api = getWorkbenchApi();
    const controller = new AbortController();
    agentRunController = controller;
    const runId = `agent-run-${Date.now()}-${++agentRunSequence}`;
    const at = new Date().toISOString();
    const userTurn: AgentRunTurn = {
      id: `${runId}-user`,
      role: "user",
      status: "done",
      parts: [{ kind: "text", text: message }],
      at,
      afterItemId,
    };
    const assistantTurn: AgentRunTurn = {
      id: runId,
      role: "assistant",
      status: "running",
      parts: [],
      at: new Date().toISOString(),
      afterItemId,
    };
    set((state) => ({
      agentTurnsByJob: {
        ...state.agentTurnsByJob,
        [jobId]: [...(state.agentTurnsByJob[jobId] ?? []), userTurn, assistantTurn],
      },
      activeAgentRunId: runId,
      activeAgentRunJobId: jobId,
    }));
    try {
      await api.streamAgentRun(
        jobId,
        { message, ...(opCode ? { op_code: opCode } : {}), after_item_id: afterItemId },
        (event) => {
          set((state) => ({
            agentTurnsByJob: {
              ...state.agentTurnsByJob,
              [jobId]: (state.agentTurnsByJob[jobId] ?? []).map((turn) =>
                turn.id === runId ? applyAgentEvent(turn, event) : turn,
              ),
            },
          }));
        },
        controller.signal,
      );
      if (controller.signal.aborted) {
        set((state) => ({
          agentTurnsByJob: {
            ...state.agentTurnsByJob,
            [jobId]: (state.agentTurnsByJob[jobId] ?? []).map((turn) =>
              turn.id === runId && turn.status === "running"
                ? applyAgentEvent(turn, { event: "run_end", data: { ok: false, ms: 0 } })
                : turn,
            ),
          },
        }));
      }
      const workbench = useWorkbenchStore.getState();
      if (workbench.jobId === jobId) await workbench.refreshJob();
    } catch (error) {
      if (controller.signal.aborted) {
        set((state) => ({
          agentTurnsByJob: {
            ...state.agentTurnsByJob,
            [jobId]: (state.agentTurnsByJob[jobId] ?? []).map((turn) =>
              turn.id === runId && turn.status === "running"
                ? applyAgentEvent(turn, { event: "run_end", data: { ok: false, ms: 0 } })
                : turn,
            ),
          },
        }));
      } else {
        set((state) => ({
          agentTurnsByJob: {
            ...state.agentTurnsByJob,
            [jobId]: (state.agentTurnsByJob[jobId] ?? []).map((turn) =>
              turn.id === runId
                ? applyAgentEvent(turn, {
                    event: "error",
                    data: {
                      code: error instanceof ApiError ? error.code : "AGENT_UNAVAILABLE",
                      message: errorMessage(error),
                    },
                  })
                : turn,
            ),
          },
        }));
      }
    } finally {
      if (agentRunController === controller) agentRunController = null;
      set({ activeAgentRunId: null, activeAgentRunJobId: null });
    }
  },

  stopAgentRun: () => agentRunController?.abort(),

  acceptAgentProposal: async (jobId, proposalId) => {
    let highlightRenderOpCode: string | null = null;
    try {
      const result = await getWorkbenchApi().acceptProposal(jobId, proposalId);
      if (result.render_pending && result.proposal.action === "highlight_parts") {
        highlightRenderOpCode = result.proposal.op_code;
      }
    } catch (error) {
      if (error instanceof ApiError && error.code === "PROPOSAL_NOT_PENDING") {
        const refreshedJob = await getWorkbenchApi().getJob(jobId);
        const workbench = useWorkbenchStore.getState();
        if (workbench.jobId === jobId) useWorkbenchStore.setState({ job: refreshedJob });
        const actual = refreshedJob.agent_proposals?.find((proposal) => proposal.id === proposalId);
        if (actual && ["pending", "accepted", "rejected", "stale"].includes(actual.state)) {
          set((state) => ({
            agentTurnsByJob: {
              ...state.agentTurnsByJob,
              [jobId]: updateProposalPart(
                state.agentTurnsByJob[jobId] ?? [],
                proposalId,
                actual.state as "pending" | "accepted" | "rejected" | "stale",
              ),
            },
          }));
        }
        return;
      }
      if (error instanceof ApiError && error.code === "PROPOSAL_STALE") {
        set((state) => ({
          agentTurnsByJob: {
            ...state.agentTurnsByJob,
            [jobId]: updateProposalPart(
              state.agentTurnsByJob[jobId] ?? [],
              proposalId,
              "stale",
              "作业内容已更新，此提案已过期，请重新向 Agent 提出修改。",
            ),
          },
        }));
        return;
      }
      throw error;
    }
    set((state) => ({
      agentTurnsByJob: {
        ...state.agentTurnsByJob,
        [jobId]: updateProposalPart(
          state.agentTurnsByJob[jobId] ?? [],
          proposalId,
          "accepted",
          undefined,
          highlightRenderOpCode ? "rendering" : undefined,
        ),
      },
    }));
    const workbench = useWorkbenchStore.getState();
    if (workbench.jobId === jobId) {
      await workbench.refreshJob();
      useWorkbenchStore.setState({ lastRelease: null });
    }
    if (highlightRenderOpCode) {
      void waitForHighlightView(jobId, highlightRenderOpCode).then(async () => {
        set((state) => ({
          agentTurnsByJob: {
            ...state.agentTurnsByJob,
            [jobId]: updateProposalPart(state.agentTurnsByJob[jobId] ?? [], proposalId, "accepted"),
          },
        }));
        const currentWorkbench = useWorkbenchStore.getState();
        if (currentWorkbench.jobId === jobId) await currentWorkbench.refreshJob();
      }).catch(async (error) => {
        set((state) => ({
          agentTurnsByJob: {
            ...state.agentTurnsByJob,
            [jobId]: updateProposalPart(
              state.agentTurnsByJob[jobId] ?? [],
              proposalId,
              "accepted",
              error instanceof Error ? error.message : String(error),
              "failed",
            ),
          },
        }));
        const currentWorkbench = useWorkbenchStore.getState();
        if (currentWorkbench.jobId === jobId) await currentWorkbench.refreshJob().catch(() => {});
      });
    }
  },

  rejectAgentProposal: async (jobId, proposalId) => {
    await getWorkbenchApi().rejectProposal(jobId, proposalId);
    set((state) => ({
      agentTurnsByJob: {
        ...state.agentTurnsByJob,
        [jobId]: updateProposalPart(state.agentTurnsByJob[jobId] ?? [], proposalId, "rejected"),
      },
    }));
    const workbench = useWorkbenchStore.getState();
    if (workbench.jobId === jobId) await workbench.refreshJob();
  },

  approve: async (opCode, clearReason) => {
    const { signer } = get();
    const pe = signer.pe.trim();
    const qe = signer.qe.trim();
    if (!pe || !qe) throw new Error("请填写 PE 和 QE 签署人");
    const reason = clearReason?.trim() || undefined;
    await useWorkbenchStore.getState().signoff(opCode, pe, qe, Boolean(reason), reason);
  },

  revise: async (opCode, text) => {
    await useWorkbenchStore.getState().sendChatStream(opCode, text);
  },

  adopt: async (opCode) => {
    const operation = useWorkbenchStore.getState().job?.operations.find((op) => op.slice.op_code === opCode);
    const proposal = operation?.chat
      .filter((message) => message.role === "assistant" && message.proposal !== undefined)
      .at(-1)?.proposal;
    if (proposal === undefined) throw new Error("没有可采纳的修改稿");
    if (proposal === operation?.candidate.instructions_text) return;
    await useWorkbenchStore.getState().updateInstructions(opCode, proposal);
  },

  release: async () => useWorkbenchStore.getState().release(),

  reset: () => {
    const { ingestId, ingest } = get();
    const api = useWorkbenchStore.getState().api;
    if (
      ingestId !== null &&
      (!ingest || Object.values(ingest.stages).some((stage) => stage.state === "running")) &&
      api
    ) {
      void api.cancelIngest(ingestId).catch(() => {});
    }
    runToken += 1;
    clearPollTimer();
    clearWorkbenchJob();
    set({
      ingestId: null,
      ingest: null,
      uploading: false,
      suggestions: null,
      suggesting: false,
      suggestError: null,
      highlightSuggestionsLoading: {},
      highlightSuggestionsError: {},
      highlightSuggestionsProgress: {},
      confirming: false,
      error: null,
      transcript: [],
    });
  },
}));
