import { create } from "zustand";
import {
  ApiError,
  createApiClient,
  type ApiClient,
  type CalloutPlacementDto,
  type CreateJobRequest,
  type JobDetail,
  type ReleasePackage,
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
  createJob: (req: CreateJobRequest) => Promise<string>;
  loadJob: (jobId: string) => Promise<void>;
  updateInstructions: (opCode: string, text: string) => Promise<void>;
  updateCallouts: (opCode: string, callouts: CalloutPlacementDto[]) => Promise<void>;
  signoff: (opCode: string, pe: string, qe: string, clearFlags: boolean) => Promise<void>;
  release: () => Promise<ReleaseOutcome>;
  operation: (opCode: string) => StoredOperationState | undefined;
}

function errorMessage(e: unknown): string {
  if (e instanceof ApiError) {
    return e.blockers.length > 0 ? `${e.code}: ${e.blockers.join("; ")}` : e.code;
  }
  return e instanceof Error ? e.message : String(e);
}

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

  createJob: async (req) => {
    const api = get().api;
    if (!api) throw new Error("runtime transport is not ready");
    const res = await api.createJob(req);
    set({ jobId: res.job_id });
    await get().loadJob(res.job_id);
    return res.job_id;
  },

  loadJob: async (jobId) => {
    const api = get().api;
    if (!api) throw new Error("runtime transport is not ready");
    set({ loading: true, error: null });
    try {
      const job = await api.getJob(jobId);
      set({ job, jobId, loading: false });
    } catch (e) {
      set({ loading: false, error: errorMessage(e) });
    }
  },

  updateInstructions: async (opCode, text) => {
    const { api, jobId } = get();
    if (!api || !jobId) throw new Error("no job loaded");
    await api.patchOperation(jobId, opCode, { instructions_text: text });
    await get().loadJob(jobId);
  },

  updateCallouts: async (opCode, callouts) => {
    const { api, jobId } = get();
    if (!api || !jobId) throw new Error("no job loaded");
    const res = await api.patchOperation(jobId, opCode, { callouts });
    // The server re-scores on every patch; take its verdict rather than recomputing it here.
    set({ error: res.scorecard.allPassed ? null : "guardrail scorecard rejected the edit" });
    await get().loadJob(jobId);
  },

  signoff: async (opCode, pe, qe, clearFlags) => {
    const { api, jobId } = get();
    if (!api || !jobId) throw new Error("no job loaded");
    await api.signoff(jobId, opCode, {
      process_engineer: pe,
      quality_engineer: qe,
      clear_flags: clearFlags,
    });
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
