import { create } from "zustand";
import {
  buildSuggestions,
  currentStage,
  deriveStages,
  mergeAcceptedAssignments,
  type AssignmentDecision,
  type SuggestedAssignment,
} from "../lib/agentPipeline";
import type { IngestDetail, IngestUpload } from "../lib/api";
import type { TranscriptEntry } from "../lib/agentTimeline";
import { clearCurrentJobId } from "../lib/jobSession";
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
  confirming: boolean;
  error: string | null;
  signer: { pe: string; qe: string };
  transcript: TranscriptEntry[];
  start: (upload: IngestUpload) => Promise<void>;
  suggest: () => Promise<void>;
  decide: (code: string, decision: AssignmentDecision) => void;
  decideAll: (decision: AssignmentDecision) => void;
  reassign: (code: string, opCode: string) => void;
  confirm: (jobId: string) => Promise<void>;
  setSigner: (pe: string, qe: string) => void;
  say: (text: string) => void;
  reply: (text: string) => void;
  approve: (opCode: string, clearReason?: string) => Promise<void>;
  revise: (opCode: string, text: string) => Promise<void>;
  adopt: (opCode: string) => Promise<void>;
  release: () => Promise<ReleaseOutcome>;
  reset: () => void;
}

let runToken = 0;
let pollTimer: number | null = null;
let transcriptSequence = 0;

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
    case "agent_generate": {
      const operation = workbench.job?.operations.find(
        (candidate) =>
          candidate.generation?.state === "queued" || candidate.generation?.state === "running",
      );
      return operation ? `generate:${operation.slice.op_code}` : "generate";
    }
    case "human_review": {
      const operation = [...(workbench.job?.operations ?? [])].reverse().find(
        (candidate) =>
          !candidate.signoff?.process_engineer || !candidate.signoff.quality_engineer,
      );
      return operation ? `review:${operation.slice.op_code}` : "review";
    }
    case "release":
      return "release_card";
  }
}

function appendTranscript(role: TranscriptEntry["role"], text: string) {
  const entry: TranscriptEntry = {
    id: `transcript-${Date.now()}-${++transcriptSequence}`,
    role,
    text,
    afterItemId: currentTimelineAnchor(),
    at: new Date().toISOString(),
  };
  useAgentPipelineStore.setState((state) => ({ transcript: [...state.transcript, entry] }));
}

export const useAgentPipelineStore = create<AgentPipelineState>((set, get) => ({
  ingestId: null,
  ingest: null,
  uploading: false,
  suggestions: null,
  suggesting: false,
  suggestError: null,
  confirming: false,
  error: null,
  signer: readSigner(),
  transcript: [],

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

  say: (text) => appendTranscript("user", text),
  reply: (text) => appendTranscript("agent", text),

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
      confirming: false,
      error: null,
      transcript: [],
    });
  },
}));
