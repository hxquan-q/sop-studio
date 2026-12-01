import { create } from "zustand";
import {
  ApiError,
  createApiClient,
  type AgentChannelDto,
  type ApiClient,
  type CalloutPlacementDto,
  type ChannelModelEntry,
  type ChannelProtocol,
  type ChannelUpsertInput,
  type ChatMessage,
  type JobDetail,
  type JobSummary,
  type ModelTestResult,
  type ModelsResponse,
  type ReleasePackage,
  type RoutingStep,
  type RoutingUpdateInput,
  type StoredOperationState,
} from "../lib/api";
import { clearCurrentJobId, readCurrentJobId, writeCurrentJobId } from "../lib/jobSession";
import { resolveRuntimeEndpoint, type RuntimeEndpoint } from "../lib/transport";

export type ReleaseOutcome =
  | { status: "released"; package: ReleasePackage }
  | { status: "blocked"; blockers: string[] };

export interface WorkbenchState {
  endpoint: RuntimeEndpoint | null;
  api: ApiClient | null;
  jobId: string | null;
  job: JobDetail | null;
  jobs: JobSummary[];
  loading: boolean;
  error: string | null;
  lastRelease: ReleaseOutcome | null;
  /// 本机 Pi 的可用模型目录；只在设置页打开时加载。
  models: ModelsResponse | null;
  modelsLoading: boolean;
  /// 生成流中每道工步正在写的作业内容。
  generationDrafts: Record<string, string>;
  generationStreaming: boolean;
  /// 对话流中正在逐字输出的助手正文。
  chatStream: { opCode: string; text: string } | null;
  boot: () => Promise<void>;
  confirmIngest: (ingestId: string, jobId: string, routingSteps: RoutingStep[]) => Promise<string>;
  refreshJobs: () => Promise<void>;
  loadJob: (jobId: string) => Promise<void>;
  /// 后台刷新：不切换 loading、不清除错误，供生成进度轮询和对话后同步使用。
  refreshJob: () => Promise<void>;
  generate: () => Promise<number>;
  generateStream: () => Promise<number>;
  sendChat: (opCode: string, message: string) => Promise<ChatMessage>;
  sendChatStream: (opCode: string, message: string) => Promise<ChatMessage>;
  updateInstructions: (opCode: string, text: string) => Promise<void>;
  updateCallouts: (opCode: string, callouts: CalloutPlacementDto[]) => Promise<void>;
  signoff: (opCode: string, pe: string, qe: string, clearFlags: boolean, clearFlagsReason?: string) => Promise<void>;
  release: () => Promise<ReleaseOutcome>;
  loadModels: (refresh?: boolean) => Promise<void>;
  saveDefaultModel: (provider: string, model: string) => Promise<void>;
  saveModelRouting: (input: RoutingUpdateInput) => Promise<void>;
  createChannel: (input: ChannelUpsertInput) => Promise<AgentChannelDto>;
  updateChannel: (id: string, input: ChannelUpsertInput) => Promise<AgentChannelDto>;
  deleteChannel: (id: string) => Promise<void>;
  fetchChannelModels: (input: {
    channelId?: string;
    protocol: ChannelProtocol;
    baseUrl: string;
    apiKey?: string;
  }) => Promise<ChannelModelEntry[]>;
  testModel: (provider: string, model: string) => Promise<ModelTestResult>;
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
  jobs: [],
  loading: false,
  error: null,
  lastRelease: null,
  models: null,
  modelsLoading: false,
  generationDrafts: {},
  generationStreaming: false,
  chatStream: null,

  boot: async () => {
    if (get().api) return;
    set({ loading: true, error: null });
    try {
      const endpoint = await resolveRuntimeEndpoint();
      set({ endpoint, api: createApiClient(endpoint), loading: false });
      void get().refreshJobs();
      const storedJobId = readCurrentJobId();
      if (storedJobId) void get().loadJob(storedJobId);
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

  refreshJobs: async () => {
    const api = get().api;
    if (!api) return;
    try {
      const payload = await api.listJobs();
      set({ jobs: payload.jobs });
    } catch {
    }
  },

  loadJob: async (jobId) => {
    const api = get().api;
    if (!api) throw new Error("runtime transport is not ready");
    const seq = ++loadSeq;
    set({ loading: true, error: null });
    try {
      const job = await api.getJob(jobId);
      if (seq !== loadSeq) return; // a newer load superseded this response
      const clearRelease = get().jobId !== jobId;
      writeCurrentJobId(jobId);
      set({ job, jobId, loading: false, ...(clearRelease ? { lastRelease: null } : {}) });
    } catch (e) {
      if (seq !== loadSeq) return;
      if (e instanceof ApiError && e.status === 404 && readCurrentJobId() === jobId) {
        clearCurrentJobId();
      }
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
      set((state) => ({
        job,
        jobs: state.jobs.map((summary) =>
          summary.job_id === jobId
            ? { ...summary, blocker_count: job.blockers.length, updated_at: job.updated_at }
            : summary,
        ),
      }));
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

  generateStream: async () => {
    const { api, jobId, generationStreaming } = get();
    if (!api || !jobId) throw new Error("no job loaded");
    if (generationStreaming) return 0;
    set({ generationStreaming: true, generationDrafts: {}, error: null });
    let queued = 0;
    try {
      await api.streamGenerate(jobId, {
        onQueued: (operations) => {
          queued = operations.length;
        },
        onDelta: (opCode, text) =>
          set((s) => ({ generationDrafts: { ...s.generationDrafts, [opCode]: text } })),
        onOp: (status) => {
          if (status.state === "done" || status.state === "failed" || status.state === "skipped") {
            set((s) => {
              const drafts = { ...s.generationDrafts };
              delete drafts[status.op_code];
              return { generationDrafts: drafts };
            });
          }
          void get().refreshJob();
        },
      });
      return queued;
    } catch (e) {
      set({ error: errorMessage(e) });
      throw e;
    } finally {
      set({ generationStreaming: false, generationDrafts: {} });
      await get().refreshJob();
    }
  },

  sendChat: async (opCode, message) => {
    const { api, jobId } = get();
    if (!api || !jobId) throw new Error("no job loaded");
    let answer: ChatMessage;
    try {
      answer = await api.chat(jobId, opCode, message);
    } catch (e) {
      set({ error: e instanceof ApiError ? e.code : errorMessage(e) });
      throw e;
    }
    await get().refreshJob();
    return answer;
  },

  sendChatStream: async (opCode, message) => {
    const { api, jobId } = get();
    if (!api || !jobId) throw new Error("no job loaded");
    set({ chatStream: { opCode, text: "" }, error: null });
    try {
      const answer = await api.streamChat(jobId, opCode, message, (delta) =>
        set((s) =>
          s.chatStream?.opCode === opCode
            ? { chatStream: { opCode, text: s.chatStream.text + delta } }
            : {},
        ),
      );
      await get().refreshJob();
      return answer;
    } catch (e) {
      set({ error: e instanceof ApiError ? e.code : errorMessage(e) });
      throw e;
    } finally {
      set({ chatStream: null });
    }
  },

  loadModels: async (refresh = false) => {
    // 子路由的 effect 会先于 AppShell 的 boot() 执行；这里等运行时就绪再取目录。
    if (!get().api) await get().boot();
    const { api } = get();
    if (!api) throw new Error("runtime transport is not ready");
    set({ modelsLoading: true });
    try {
      const models = await api.listModels(refresh);
      set({ models, modelsLoading: false });
    } catch (e) {
      set({ modelsLoading: false, error: errorMessage(e) });
      throw e;
    }
  },

  saveDefaultModel: async (provider, model) => {
    const { api } = get();
    if (!api) throw new Error("runtime transport is not ready");
    try {
      await api.setDefaultModel(provider, model);
    } catch (e) {
      set({ error: errorMessage(e) });
      throw e;
    }
    await get().loadModels();
  },

  saveModelRouting: async (input) => {
    const { api } = get();
    if (!api) throw new Error("runtime transport is not ready");
    try {
      const res = await api.updateModelRouting(input);
      set({ models: res.models });
    } catch (e) {
      set({ error: errorMessage(e) });
      throw e;
    }
  },

  createChannel: async (input) => {
    const { api } = get();
    if (!api) throw new Error("runtime transport is not ready");
    try {
      const res = await api.createChannel(input);
      set({ models: res.models });
      return res.channel;
    } catch (e) {
      set({ error: errorMessage(e) });
      throw e;
    }
  },

  updateChannel: async (id, input) => {
    const { api } = get();
    if (!api) throw new Error("runtime transport is not ready");
    try {
      const res = await api.updateChannel(id, input);
      set({ models: res.models });
      return res.channel;
    } catch (e) {
      set({ error: errorMessage(e) });
      throw e;
    }
  },

  deleteChannel: async (id) => {
    const { api } = get();
    if (!api) throw new Error("runtime transport is not ready");
    try {
      const res = await api.deleteChannel(id);
      set({ models: res.models });
    } catch (e) {
      set({ error: errorMessage(e) });
      throw e;
    }
  },

  fetchChannelModels: async (input) => {
    const { api } = get();
    if (!api) throw new Error("runtime transport is not ready");
    try {
      const res = await api.fetchChannelModels(input);
      return res.models;
    } catch (e) {
      set({ error: errorMessage(e) });
      throw e;
    }
  },

  testModel: async (provider, model) => {
    const { api } = get();
    if (!api) throw new Error("runtime transport is not ready");
    try {
      return await api.testModel(provider, model);
    } catch (e) {
      set({ error: errorMessage(e) });
      throw e;
    }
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
    set({ lastRelease: null });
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
    set({ error: allPassed ? null : "guardrail scorecard rejected the edit", lastRelease: null });
  },

  signoff: async (opCode, pe, qe, clearFlags, clearFlagsReason) => {
    const { api, jobId } = get();
    if (!api || !jobId) throw new Error("no job loaded");
    try {
      await api.signoff(jobId, opCode, {
        process_engineer: pe,
        quality_engineer: qe,
        clear_flags: clearFlags,
        clear_flags_reason: clearFlagsReason,
      });
    } catch (e) {
      set({ error: errorMessage(e) });
      throw e;
    }
    await get().loadJob(jobId);
    set({ lastRelease: null });
  },

  release: async () => {
    const { api, jobId } = get();
    if (!api || !jobId) throw new Error("no job loaded");
    try {
      const pkg = await api.exportJob(jobId);
      const outcome: ReleaseOutcome = { status: "released", package: pkg };
      set({ lastRelease: outcome, error: null });
      await get().refreshJob();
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
