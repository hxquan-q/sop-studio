/**
 * Typed client for the orchestrator's `/api/v1` surface. Every shape here mirrors
 * services/orchestrator/src/server.ts and guardrails.ts; nothing is recomputed locally, so the
 * release gate the review view shows is the one the server enforces.
 */
import type { RuntimeEndpoint } from "./transport";
import { readSse } from "./sse";
import type { AgentRunPart, AgentSseEvent } from "./agentRun";
export type { AgentSseEvent } from "./agentRun";

export interface AgentProposal {
  id: string;
  action: "revise_instructions" | "regenerate" | "highlight_parts";
  op_code: string;
  payload: Record<string, unknown>;
  summary: string;
  state: "pending" | "accepted" | "rejected";
  base_instructions_sha256?: string;
  at: string;
}

export interface StoredAgentChatTurn {
  id: string;
  role: "user" | "assistant";
  parts: AgentRunPart[];
  at: string;
  after_item_id?: string;
}

export type MaterialTier = "exact" | "gb_fastener" | "pinyin_semantic" | "virtual_consumable";
export type ConstraintKind = "mate" | "align" | "insert" | "thread_mate" | "containment";
export type RenderChannel = "cad_3d" | "hybrid_port_diagram" | "asset_photo_qa";

export interface PartNode {
  part_code: string;
  bom_name: string;
  step_product_name: string | null;
  material_tier: MaterialTier;
  bom_qty: number;
  station_qty?: number | null;
  unit: string;
  occurrences: string[];
  synthesized_anchors_mm: number[][];
}

export interface ConstraintEdge {
  source_id: string;
  target_id: string;
  kind: ConstraintKind;
  axis_mm?: number[] | null;
  torque_spec?: string | null;
  driver_bit?: string | null;
}

export interface OperationSlice {
  op_code: string;
  sheet_name: string;
  is_critical_star: boolean;
  channel: RenderChannel;
  jig_codes: string[];
  active_parts: PartNode[];
  historical_occurrences: string[];
  authorized_constraints: ConstraintEdge[];
  allowed_warnings: string[];
  ambiguity_flag: boolean;
  quality_flags: string[];
  slice_sha256: string;
}

export interface CalloutPlacementDto {
  id: string;
  label: string;
  anchor_px: [number, number];
  member_anchors_px?: [number, number][];
  box_rect_px: [number, number, number, number];
  visible: boolean;
}

export interface CandidateStepOutput {
  instructions_text: string;
  callouts: CalloutPlacementDto[];
  active_bboxes_px: Array<[number, number, number, number]>;
  has_section_cut: boolean;
  vlm_clarity_passed: boolean;
}

export interface GateVerdict {
  passed: boolean;
  reasons: string[];
}

export interface GuardrailScorecard {
  allPassed: boolean;
  gates: { G1: GateVerdict; G2: GateVerdict; G3: GateVerdict; G4: GateVerdict };
}

export interface EngineerSignoff {
  process_engineer?: string;
  quality_engineer?: string;
  signed_at: string;
}

export interface StoredOperationState {
  slice: OperationSlice;
  candidate: CandidateStepOutput;
  scorecard: GuardrailScorecard;
  signoff?: EngineerSignoff;
  author: OperationAuthor;
  generation?: GenerationStatus;
  chat: ChatMessage[];
  op_name?: string;
  routing?: OperationRouting;
  highlight_parts?: Array<{ part_code: string; bom_name: string; occurrences: string[] }>;
}

/// 作业内容当前的出处：导入模板、内置智能体生成、工程师手改（含采纳的对话修改稿）。
export type OperationAuthor = "template" | "agent" | "engineer";

export interface GenerationStatus {
  state: "queued" | "running" | "done" | "failed" | "skipped";
  attempts?: number;
  error?: string;
}

export interface ChatMessage {
  role: "user" | "assistant";
  text: string;
  proposal?: string;
  proposal_scorecard?: GuardrailScorecard;
  at: string;
}

export interface ModelOption {
  id: string;
  name: string;
  contextWindow?: number;
}

export type ChannelProtocol = "openai-completions" | "openai-responses" | "anthropic-messages";

export type AgentTaskKind = "routing" | "material_assign" | "step_author" | "step_chat";

export type ThinkingLevel = "off" | "minimal" | "low" | "medium" | "high" | "xhigh";

export interface ChannelModelEntry {
  id: string;
  name?: string;
  contextWindow?: number;
  maxTokens?: number;
  reasoning?: boolean;
}

export interface AgentChannelDto {
  id: string;
  name: string;
  protocol: ChannelProtocol;
  baseUrl: string;
  hasApiKey: boolean;
  apiKeyMasked: string;
  enabled: boolean;
  models: ChannelModelEntry[];
  headers?: Record<string, string>;
}

export interface ChannelPresetDto {
  id: string;
  name: string;
  protocol: ChannelProtocol;
  baseUrl: string;
  requiresApiKey: boolean;
  defaultModels: ChannelModelEntry[];
}

export interface ChannelUpsertInput {
  id?: string;
  name: string;
  protocol: ChannelProtocol;
  baseUrl: string;
  apiKey?: string;
  enabled: boolean;
  models: ChannelModelEntry[];
  headers?: Record<string, string>;
}

export interface ProviderModels {
  id: string;
  name: string;
  baseUrl?: string;
  configured: boolean;
  source?: "channel" | "pi";
  protocol?: ChannelProtocol;
  models: ModelOption[];
}

export interface ModelSelection {
  provider: string;
  model: string;
  thinkingLevel?: ThinkingLevel;
}

export interface RoutingUpdateInput {
  default?: ModelSelection | null;
  fallback?: ModelSelection | null;
  taskRoutes?: Partial<Record<AgentTaskKind, ModelSelection | null>>;
}

export interface ModelsResponse {
  default: ModelSelection | null;
  fallback?: ModelSelection | null;
  taskRoutes?: Partial<Record<AgentTaskKind, ModelSelection>>;
  channels?: AgentChannelDto[];
  presets?: ChannelPresetDto[];
  providers: ProviderModels[];
  error?: string;
}

export interface ModelTestResult {
  ok: boolean;
  latencyMs: number;
  reply?: string;
  error?: string;
}

export interface GenerationQueuedItem {
  op_code: string;
  state: GenerationStatus["state"];
}

export interface GenerationStreamHandlers {
  onQueued?: (operations: GenerationQueuedItem[]) => void;
  onDelta?: (opCode: string, text: string) => void;
  onOp?: (status: GenerationStatus & { op_code: string }) => void;
}

export interface HighlightSuggestionProgress {
  op_code: string;
  index: number;
  total: number;
  state: "running" | "done" | "failed" | "skipped";
}

export interface HighlightSuggestionResult {
  proposals: AgentProposal[];
  failures: Array<{ op_code: string; code: string; message: string }>;
}

export type OperationRouting = Pick<RoutingStep, "std" | "tools" | "mutual_checks" | "self_checks" | "notes" | "params">;

export interface AuditEvent {
  at: string;
  actor: string;
  action: string;
  op_code?: string;
  detail?: string;
  metadata?: Record<string, unknown>;
}

export interface QtyDiscrepancy {
  part_code: string;
  bom_qty: number;
  allocated_qty: number;
  op_codes: string[];
}

export interface JobDetail {
  job_id: string;
  product_code: string;
  bom_version: string;
  ecn_code?: string;
  updated_at: string;
  has_backdrop: boolean;
  blockers: string[];
  qty_discrepancies?: QtyDiscrepancy[];
  operations: StoredOperationState[];
  audit: AuditEvent[];
  agent_chat?: StoredAgentChatTurn[];
  agent_proposals?: AgentProposal[];
  view_render_status?: Record<string, {
    status: "pending" | "rendering" | "ready" | "failed";
    error?: string;
  }>;
}

export interface JobSummary {
  job_id: string;
  product_code: string;
  bom_version: string;
  ecn_code?: string;
  operation_count: number;
  blocker_count: number;
  updated_at: string;
}

export interface EcnDiffReport {
  ecn_code: string;
  changed_part_codes: string[];
  changed_bodies: string[];
  stale_op_codes: string[];
  preserved_op_codes: string[];
  preserved_signoffs: Record<string, string>;
  unaffected_cache_hit_rate: number;
  revision_summary_line: string;
}

export interface EcnApplyResult {
  job_id: string;
  operation_count: number;
  diff: EcnDiffReport;
}

export interface ReleasePackage {
  status: "released";
  job_id: string;
  xlsx_filename: string;
  sha256?: string;
  released_at?: string;
  download_url?: string;
}

export interface BomRow {
  part_code: string;
  bom_name: string;
  qty: number;
  unit: string;
  bom_sheet: string;
}

export interface RoutingStep {
  op_code: string;
  op_name: string;
  is_key: boolean;
  std: string;
  steps: string[];
  materials: Array<{ code: string; name: string; qty: number | null }>;
  tools: Array<{ name: string; qty: number | null }>;
  mutual_checks: string[];
  self_checks: string[];
  notes: string[];
  params: string[];
}

export type IngestStageName = "bom" | "routing" | "model";

export interface IngestStage {
  state: "running" | "done" | "error";
  error?: string;
}

export interface IngestDetail {
  ingest_id: string;
  product_code: string;
  bom_version: string;
  cancelled?: boolean;
  stages: Record<IngestStageName, IngestStage>;
  bom_rows: BomRow[];
  routing_steps: RoutingStep[];
  has_backdrop: boolean;
}

export interface IngestUpload {
  product_code: string;
  bom_version: string;
  stp: File;
  routing: File;
  bom: File;
}

export interface MaterialAssignment {
  code: string;
  op_code: string;
  reason: string;
}

export interface ReleaseBlocked {
  status: 409;
  code: "RELEASE_GATE_LOCKED";
  message: string;
  blockers: string[];
}

export class ApiError extends Error {
  constructor(
    readonly status: number,
    readonly code: string,
    readonly blockers: string[] = [],
    readonly detail?: string,
  ) {
    super(detail ? `${code}: ${detail}` : `${status} ${code}`);
    this.name = "ApiError";
  }
}

export interface ApiClient {
  readonly endpoint: RuntimeEndpoint;
  startIngest(upload: IngestUpload): Promise<{ ingest_id: string }>;
  getIngest(ingestId: string): Promise<IngestDetail>;
  cancelIngest(ingestId: string): Promise<{ ingest_id: string; state: "cancelled" }>;
  /// Pi suggests one operation per BOM material the given routing does not reference.
  suggestMaterialOps(ingestId: string, routingSteps: RoutingStep[]): Promise<{ assignments: MaterialAssignment[] }>;
  confirmIngest(
    ingestId: string,
    body: { job_id: string; routing_steps: RoutingStep[] },
  ): Promise<{ job_id: string; operation_count: number }>;
  listJobs(): Promise<{ jobs: JobSummary[] }>;
  getJob(jobId: string): Promise<JobDetail>;
  suggestHighlights(
    jobId: string,
    opCodes?: string[],
    onProgress?: (progress: HighlightSuggestionProgress) => void,
  ): Promise<HighlightSuggestionResult>;
  applyEcn(
    jobId: string,
    body: { ingest_id: string; new_job_id: string; ecn_code?: string; routing_steps: RoutingStep[] },
  ): Promise<EcnApplyResult>;
  patchOperation(
    jobId: string,
    opCode: string,
    patch: { instructions_text?: string; callouts?: CalloutPlacementDto[] },
  ): Promise<{ op_code: string; scorecard: GuardrailScorecard; quality_flags: string[] }>;
  signoff(
    jobId: string,
    opCode: string,
    body: { process_engineer: string; quality_engineer: string; clear_flags?: boolean; clear_flags_reason?: string },
  ): Promise<{ op_code: string; signoff: EngineerSignoff }>;
  exportJob(jobId: string): Promise<ReleasePackage>;
  /// 把仍是导入模板的工序排进内置智能体的生成队列。
  generateJob(jobId: string): Promise<{ queued: number }>;
  chat(jobId: string, opCode: string, message: string): Promise<ChatMessage>;
  listModels(refresh?: boolean): Promise<ModelsResponse>;
  setDefaultModel(provider: string, model: string): Promise<{ default: ModelSelection }>;
  updateModelRouting(input: RoutingUpdateInput): Promise<{ models: ModelsResponse }>;
  createChannel(input: ChannelUpsertInput): Promise<{ channel: AgentChannelDto; models: ModelsResponse }>;
  updateChannel(id: string, input: ChannelUpsertInput): Promise<{ channel: AgentChannelDto; models: ModelsResponse }>;
  deleteChannel(id: string): Promise<{ deleted: string; models: ModelsResponse }>;
  fetchChannelModels(input: {
    channelId?: string;
    protocol: ChannelProtocol;
    baseUrl: string;
    apiKey?: string;
    headers?: Record<string, string>;
  }): Promise<{ models: ChannelModelEntry[] }>;
  testModel(provider: string, model: string): Promise<ModelTestResult>;
  /// SSE 对话：正文逐字回调，完成后返回落库的助手消息。
  streamChat(
    jobId: string,
    opCode: string,
    message: string,
    onDelta: (text: string) => void,
    signal?: AbortSignal,
  ): Promise<ChatMessage>;
  streamAgentRun(
    jobId: string,
    input: { message: string; op_code?: string; after_item_id?: string },
    onEvent: (event: AgentSseEvent) => void,
    signal?: AbortSignal,
  ): Promise<void>;
  acceptProposal(jobId: string, proposalId: string): Promise<{
    proposal: AgentProposal;
    render_pending?: boolean;
  }>;
  rejectProposal(jobId: string, proposalId: string): Promise<{ proposal: AgentProposal }>;
  /// SSE 生成：草稿文本和工步状态变化逐条回调，全部完成后返回。
  streamGenerate(jobId: string, handlers: GenerationStreamHandlers, signal?: AbortSignal): Promise<void>;
  /// Authenticated binary GET (backdrop png, exported xlsx); the token rides in headers, not the URL.
  fetchBlob(apiPath: string): Promise<Blob>;
}

interface ErrorBody {
  error?: string;
  code?: string;
  message?: string;
  blockers?: string[];
}

/// 截断或非法的事件数据按流中断处理，界面显示中文错误码。
function parseSseJson<T>(data: string): T {
  try {
    return JSON.parse(data) as T;
  } catch {
    throw new ApiError(502, "STREAM_INCOMPLETE");
  }
}

export function createApiClient(endpoint: RuntimeEndpoint, fetchImpl?: typeof fetch): ApiClient {
  const doFetch = fetchImpl ?? fetch;

  async function parse<T>(res: Response): Promise<T> {
    const body: unknown = await res.json();
    if (!res.ok) {
      const err = body as ErrorBody;
      throw new ApiError(
        res.status,
        err.code ?? err.error ?? `HTTP_${res.status}`,
        err.blockers ?? [],
        err.message,
      );
    }
    return body as T;
  }

  async function call<T>(path: string, init: RequestInit = {}): Promise<T> {
    const res = await doFetch(`${endpoint.httpBaseUrl}${path}`, {
      ...init,
      headers: {
        ...(init.body == null ? {} : { "content-type": "application/json" }),
        ...endpoint.headers,
        ...(init.headers ?? {}),
      },
    });
    return parse<T>(res);
  }

  async function postSse(path: string, body: unknown, signal?: AbortSignal): Promise<Response> {
    const res = await doFetch(`${endpoint.httpBaseUrl}${path}`, {
      method: "POST",
      headers: { "content-type": "application/json", accept: "text/event-stream", ...endpoint.headers },
      body: JSON.stringify(body),
      signal,
    });
    if (!res.ok) {
      const err = (await res.json()) as ErrorBody;
      throw new ApiError(
        res.status,
        err.code ?? err.error ?? `HTTP_${res.status}`,
        err.blockers ?? [],
        err.message,
      );
    }
    return res;
  }

  const apiUrl = (apiPath: string) => `${endpoint.httpBaseUrl}${apiPath.replace(/^\/api\/v1/, "")}`;

  const opPath = (jobId: string, opCode: string) =>
    `/jobs/${encodeURIComponent(jobId)}/operations/${encodeURIComponent(opCode)}`;

  return {
    endpoint,
    startIngest: async (upload) => {
      const form = new FormData();
      form.append("product_code", upload.product_code);
      form.append("bom_version", upload.bom_version);
      form.append("stp", upload.stp);
      form.append("routing", upload.routing);
      form.append("bom", upload.bom);
      const res = await doFetch(apiUrl("/ingest"), { method: "POST", body: form, headers: endpoint.headers });
      return parse(res);
    },
    getIngest: (ingestId) => call(`/ingest/${encodeURIComponent(ingestId)}`),
    cancelIngest: (ingestId) =>
      call(`/ingest/${encodeURIComponent(ingestId)}`, { method: "DELETE" }),
    suggestMaterialOps: (ingestId, routingSteps) =>
      call(`/ingest/${encodeURIComponent(ingestId)}/assign-materials`, {
        method: "POST",
        body: JSON.stringify({ routing_steps: routingSteps }),
      }),
    confirmIngest: (ingestId, body) =>
      call(`/ingest/${encodeURIComponent(ingestId)}/confirm`, { method: "POST", body: JSON.stringify(body) }),
    listJobs: () => call("/jobs"),
    getJob: (jobId) => call(`/jobs/${encodeURIComponent(jobId)}`),
    suggestHighlights: async (jobId, opCodes, onProgress) => {
      const res = await postSse(
        `/jobs/${encodeURIComponent(jobId)}/highlight-suggestions`,
        opCodes ? { op_codes: opCodes } : {},
      );
      let result: HighlightSuggestionResult | null = null;
      await readSse(res, ({ event, data }) => {
        const payload = parseSseJson<unknown>(data);
        if (event === "progress") onProgress?.(payload as HighlightSuggestionProgress);
        if (event === "result") result = payload as HighlightSuggestionResult;
        if (event === "error") {
          const error = payload as ErrorBody;
          throw new ApiError(502, error.code ?? "HIGHLIGHT_SUGGESTION_FAILED", [], error.message);
        }
      });
      if (!result) throw new ApiError(502, "STREAM_INCOMPLETE");
      return result;
    },
    applyEcn: (jobId, body) =>
      call(`/jobs/${encodeURIComponent(jobId)}/ecn/apply`, { method: "POST", body: JSON.stringify(body) }),
    patchOperation: (jobId, opCode, patch) =>
      call(opPath(jobId, opCode), { method: "PATCH", body: JSON.stringify(patch) }),
    signoff: (jobId, opCode, body) =>
      call(`${opPath(jobId, opCode)}/signoff`, { method: "POST", body: JSON.stringify(body) }),
    exportJob: (jobId) =>
      call(`/jobs/${encodeURIComponent(jobId)}/export`, { method: "POST", body: "{}" }),
    generateJob: (jobId) =>
      call(`/jobs/${encodeURIComponent(jobId)}/generate`, { method: "POST", body: "{}" }),
    chat: (jobId, opCode, message) =>
      call(`${opPath(jobId, opCode)}/chat`, { method: "POST", body: JSON.stringify({ message }) }),
    listModels: (refresh = false) => call(`/models${refresh ? "?refresh=1" : ""}`),
    setDefaultModel: (provider, model) =>
      call("/models/default", { method: "PUT", body: JSON.stringify({ provider, model }) }),
    updateModelRouting: (input) =>
      call("/models/routing", { method: "PUT", body: JSON.stringify(input) }),
    createChannel: (input) =>
      call("/channels", { method: "POST", body: JSON.stringify(input) }),
    updateChannel: (id, input) =>
      call(`/channels/${encodeURIComponent(id)}`, { method: "PUT", body: JSON.stringify(input) }),
    deleteChannel: (id) =>
      call(`/channels/${encodeURIComponent(id)}`, { method: "DELETE" }),
    fetchChannelModels: (input) =>
      call("/channels/fetch-models", { method: "POST", body: JSON.stringify(input) }),
    testModel: (provider, model) =>
      call("/models/test", { method: "POST", body: JSON.stringify({ provider, model }) }),
    streamChat: async (jobId, opCode, message, onDelta, signal) => {
      const res = await postSse(`${opPath(jobId, opCode)}/chat/stream`, { message }, signal);
      const outcome: { message?: ChatMessage; error?: ApiError } = {};
      await readSse(res, ({ event, data }) => {
        const payload = parseSseJson<Record<string, unknown>>(data);
        if (event === "delta" && typeof payload.text === "string") onDelta(payload.text);
        else if (event === "done" && payload.message && typeof payload.message === "object") {
          outcome.message = payload.message as ChatMessage;
        }
        else if (event === "error") {
          outcome.error = new ApiError(
            502,
            typeof payload.code === "string" ? payload.code : "AGENT_UNAVAILABLE",
            [],
            typeof payload.message === "string" ? payload.message : undefined,
          );
        }
      });
      if (outcome.error) throw outcome.error;
      if (!outcome.message) throw new ApiError(502, "STREAM_INCOMPLETE");
      return outcome.message;
    },
    streamAgentRun: async (jobId, input, onEvent, signal) => {
      const res = await postSse(`/jobs/${encodeURIComponent(jobId)}/agent/stream`, input, signal);
      let ended = false;
      const eventNames = new Set([
        "run_start",
        "reasoning_delta",
        "reasoning_end",
        "text_delta",
        "tool_start",
        "tool_end",
        "approval",
        "run_end",
        "error",
      ]);
      await readSse(res, ({ event, data }) => {
        if (!eventNames.has(event)) return;
        const payload = parseSseJson<unknown>(data);
        onEvent({ event, data: payload } as AgentSseEvent);
        if (event === "run_end") ended = true;
      });
      if (!ended && !signal?.aborted) throw new ApiError(502, "STREAM_INCOMPLETE");
    },
    acceptProposal: (jobId, proposalId) =>
      call(`/jobs/${encodeURIComponent(jobId)}/agent/proposals/${encodeURIComponent(proposalId)}/accept`, {
        method: "POST",
        body: "{}",
      }),
    rejectProposal: (jobId, proposalId) =>
      call(`/jobs/${encodeURIComponent(jobId)}/agent/proposals/${encodeURIComponent(proposalId)}/reject`, {
        method: "POST",
        body: "{}",
      }),
    streamGenerate: async (jobId, handlers, signal) => {
      const res = await postSse(`/jobs/${encodeURIComponent(jobId)}/generate/stream`, {}, signal);
      let finished = false;
      await readSse(res, ({ event, data }) => {
        const payload = parseSseJson<
          | { operations: GenerationQueuedItem[] }
          | { op_code: string; text: string }
          | (GenerationStatus & { op_code: string })
        >(data);
        if (event === "queued" && "operations" in payload) handlers.onQueued?.(payload.operations);
        else if (event === "delta" && "text" in payload) handlers.onDelta?.(payload.op_code, payload.text);
        else if (event === "op" && "state" in payload) handlers.onOp?.(payload);
        else if (event === "done") finished = true;
      });
      if (!finished) throw new ApiError(502, "STREAM_INCOMPLETE");
    },
    fetchBlob: async (apiPath) => {
      const res = await doFetch(apiUrl(apiPath), { headers: endpoint.headers });
      if (!res.ok) {
        await parse(res);
      }
      return res.blob();
    },
  };
}
