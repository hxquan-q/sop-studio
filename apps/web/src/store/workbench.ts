import { create } from "zustand";
import {
  ApiError,
  createApiClient,
  type ApiClient,
  type CalloutPlacementDto,
  type ChatMessage,
  type JobDetail,
  type ReleasePackage,
  type RoutingStep,
  type StoredOperationState,
} from "../lib/api";
import { resolveRuntimeEndpoint, type RuntimeEndpoint } from "../lib/transport";

export type ReleaseOutcome =
  | { status: "released"; package: ReleasePackage }
  | { status: "blocked"; blockers: string[] };

export interface WorkbenchState {
  endpoint: RuntimeEndpoint | null;
  api: ApiClient | null;
  jobId: string | null;
  job: JobDetail | null;
  loading: boolean;
  error: string | null;
  lastRelease: ReleaseOutcome | null;
  boot: () => Promise<void>;
  confirmIngest: (ingestId: string, jobId: string, routingSteps: RoutingStep[]) => Promise<string>;
  loadJob: (jobId: string) => Promise<void>;
  /// 后台刷新：不切换 loading、不清除错误，供生成进度轮询和对话后同步使用。
  refreshJob: () => Promise<void>;
  generate: () => Promise<number>;
  sendChat: (opCode: string, message: string) => Promise<ChatMessage>;
  updateInstructions: (opCode: string, text: string) => Promise<void>;
  updateCallouts: (opCode: string, callouts: CalloutPlacementDto[]) => Promise<void>;
  signoff: (opCode: string, pe: string, qe: string, clearFlags: boolean) => Promise<void>;
  release: () => Promise<ReleaseOutcome>;
  operation: (opCode: string) => StoredOperationState | undefined;
}

function errorMessage(e: unknown): string {
  if (e instanceof ApiError) {
    if (e.blockers.length > 0) return `${e.code}: ${e.blockers.join("; ")}`;
    return e.detail ? `${e.code}: ${e.detail}` : e.code;
  }
  return e instanceof Error ? e.message : String(e);
}

// loadJob has no cancellation, so a stale response must not overwrite a newer one.
let loadSeq = 0;

export const useWorkbenchStore = create<WorkbenchState>((set, get) => ({
  endpoint: null,
  api: null,
  jobId: null,
  job: null,
  loading: false,
  error: null,
  lastRelease: null,

  boot: async () => {
    if (get().api) return;
    set({ loading: true, error: null });
    try {
      const endpoint = await resolveRuntimeEndpoint();
      set({ endpoint, api: createApiClient(endpoint), loading: false });
    } catch (e) {
      set({ loading: false, error: errorMessage(e) });
    }
  },

  confirmIngest: async (ingestId, jobId, routingSteps) => {
    const api = get().api;
    if (!api) throw new Error("runtime transport is not ready");
    try {
      await api.confirmIngest(ingestId, { job_id: jobId, routing_steps: routingSteps });
    } catch (e) {
      set({ error: errorMessage(e) });
      throw e;
    }
    set({ jobId, lastRelease: null });
    await get().loadJob(jobId);
    return jobId;
  },

  loadJob: async (jobId) => {
    const api = get().api;
    if (!api) throw new Error("runtime transport is not ready");
    const seq = ++loadSeq;
    set({ loading: true, error: null });
    try {
      const job = await api.getJob(jobId);
      if (seq !== loadSeq) return; // a newer load superseded this response
      set({ job, jobId, loading: false });
    } catch (e) {
      if (seq !== loadSeq) return;
      set({ loading: false, error: errorMessage(e) });
    }
  },

  refreshJob: async () => {
    const { api, jobId } = get();
    if (!api || !jobId) return;
    const seq = loadSeq;
    try {
      const job = await api.getJob(jobId);
      if (seq !== loadSeq || get().jobId !== jobId) return;
      set({ job });
    } catch (e) {
      if (seq !== loadSeq || get().jobId !== jobId) return;
      set({ error: errorMessage(e) });
    }
  },

  generate: async () => {
    const { api, jobId } = get();
    if (!api || !jobId) throw new Error("no job loaded");
    let queued: number;
    try {
      ({ queued } = await api.generateJob(jobId));
    } catch (e) {
      set({ error: errorMessage(e) });
      throw e;
    }
    await get().refreshJob();
    return queued;
  },

  sendChat: async (opCode, message) => {
    const { api, jobId } = get();
    if (!api || !jobId) throw new Error("no job loaded");
    let answer: ChatMessage;
    try {
      answer = await api.chat(jobId, opCode, message);
    } catch (e) {
      // 对话错误的 detail 是英文提示或智能体原始回复，界面只显示错误码对应的中文。
      set({ error: e instanceof ApiError ? e.code : errorMessage(e) });
      throw e;
    }
    await get().refreshJob();
    return answer;
  },

  updateInstructions: async (opCode, text) => {
    const { api, jobId } = get();
    if (!api || !jobId) throw new Error("no job loaded");
    try {
      await api.patchOperation(jobId, opCode, { instructions_text: text });
    } catch (e) {
      set({ error: errorMessage(e) });
      throw e;
    }
    await get().loadJob(jobId);
  },

  updateCallouts: async (opCode, callouts) => {
    const { api, jobId } = get();
    if (!api || !jobId) throw new Error("no job loaded");
    let allPassed: boolean;
    try {
      const res = await api.patchOperation(jobId, opCode, { callouts });
      allPassed = res.scorecard.allPassed;
    } catch (e) {
      set({ error: errorMessage(e) });
      throw e;
    }
    await get().loadJob(jobId);
    // The server re-scores on every patch; take its verdict rather than recomputing it here.
    // Set after loadJob, which clears the error on success.
    set({ error: allPassed ? null : "guardrail scorecard rejected the edit" });
  },

  signoff: async (opCode, pe, qe, clearFlags) => {
    const { api, jobId } = get();
    if (!api || !jobId) throw new Error("no job loaded");
    try {
      await api.signoff(jobId, opCode, {
        process_engineer: pe,
        quality_engineer: qe,
        clear_flags: clearFlags,
      });
    } catch (e) {
      set({ error: errorMessage(e) });
      throw e;
    }
    await get().loadJob(jobId);
  },

  release: async () => {
    const { api, jobId } = get();
    if (!api || !jobId) throw new Error("no job loaded");
    try {
      const pkg = await api.exportJob(jobId);
      const outcome: ReleaseOutcome = { status: "released", package: pkg };
      set({ lastRelease: outcome, error: null });
      return outcome;
    } catch (e) {
      if (e instanceof ApiError && e.status === 409) {
        const outcome: ReleaseOutcome = { status: "blocked", blockers: e.blockers };
        set({ lastRelease: outcome });
        return outcome;
      }
      set({ error: errorMessage(e) });
      throw e;
    }
  },

  operation: (opCode) => get().job?.operations.find((o) => o.slice.op_code === opCode),
}));
