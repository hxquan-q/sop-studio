import Fastify, { type FastifyInstance, type FastifyReply, type FastifyRequest } from "fastify";
import multipart from "@fastify/multipart";
import websocket from "@fastify/websocket";
import { ModelRuntime } from "@earendil-works/pi-coding-agent";
import { createHash, randomUUID } from "node:crypto";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { pipeline } from "node:stream/promises";
import { z } from "zod";
import {
  formatBomQty,
  SOPStepPostGuardrail,
  type CalloutPlacementDto,
  type CandidateStepOutput,
  type GuardrailScorecard,
  type OperationSliceDto,
} from "./guardrails";
import {
  BACKDROP_SIZE_PX,
  BomConservationError,
  compileOperations,
  computeEcnDiff,
  exportWorkbook,
  runIngestPipeline,
  type IngestConfig,
  type IngestRecord,
} from "./ingest";
import { RoutingStepSchema, extractJsonObject, promptOnce, type RoutingStep } from "./routing_parser";
import { suggestMaterialOps, unreferencedMaterials } from "./material_assigner";
import {
  chooseProcessViewDirection,
  measureProcessViewDirection,
  planOperationView,
  renderOperationViews,
  resolveSupportingBodyProxies,
  type EvalBody,
  type HighlightPart,
  type OperationView,
} from "./op_view";
import {
  envelopeOccurrenceNames,
  groundHighlightPartCodesForOperation,
  highlightCandidates,
  listHighlightCandidates,
  operationHighlightText,
  rankHighlightCandidatesForOperation,
  resolveHighlightParts,
} from "./highlight_parts";
import { ContextBudgetExceededError, MasterScheduler, estimatePromptTokenCount } from "./pi_worker";
import {
  AgentReplyError,
  createPiStepAgent,
  promptNonEmpty,
  type ChatReply,
  type StepAgent,
  type StepContext,
} from "./step_agent";
import { JobStore } from "./job_store";
import {
  readAppSettings,
  writeAppSettings,
  type AgentChannel,
  type AgentTaskKind,
  type ChannelProtocol,
  type ModelRef,
  type ThinkingLevel,
} from "./app_settings";
import {
  buildAgentPrompt,
  loadEvalBodies,
  resolveJobEvalPath,
  runAgentTurn,
  type AgentProposal,
  type AgentRunPart,
  type AgentSseEvent,
  type StoredAgentChatTurn,
} from "./agent_run";
import {
  CHANNEL_PRESETS,
  fetchRemoteChannelModels,
  listModels,
  resolveModelCandidates,
  syncChannelsToRuntime,
  toChannelDto,
} from "./models";

export interface EngineerSignoff {
  process_engineer?: string;
  quality_engineer?: string;
  signed_at: string;
}

/// Station-sheet content that comes from the routing table rather than from the BOM/STEP slice.
export type OperationRouting = Pick<RoutingStep, "std" | "tools" | "mutual_checks" | "self_checks" | "notes" | "params">;

export function buildGenerationCacheKey(input: {
  sliceSha256: string;
  opName: string | undefined;
  routing: OperationRouting | undefined;
  instructionsText: string;
  processSources: unknown;
  snapshot?: string;
}): string {
  const values: unknown[] = [
    input.sliceSha256,
    input.opName,
    input.routing,
    input.instructionsText,
    input.processSources,
  ];
  if (input.snapshot !== undefined) values.push(input.snapshot);
  return createHash("sha256").update(JSON.stringify(values)).digest("hex");
}

/// 作业内容当前的出处：导入时的模板拼接、内置智能体生成、工程师手改（含采纳对话修改稿）。
export type OperationAuthor = "template" | "agent" | "engineer";

export interface GenerationStatus {
  state: "queued" | "running" | "done" | "failed" | "skipped";
  attempts?: number;
  error?: string;
}

export interface ChatMessage {
  role: "user" | "assistant";
  text: string;
  /// 助手给出的完整修改稿；工程师采纳后经 PATCH 写入。
  proposal?: string;
  proposal_scorecard?: GuardrailScorecard;
  at: string;
}

export interface StoredOperationState {
  slice: OperationSliceDto;
  candidate: CandidateStepOutput;
  scorecard: GuardrailScorecard;
  signoff?: EngineerSignoff;
  author: OperationAuthor;
  generation?: GenerationStatus;
  chat: ChatMessage[];
  op_name?: string;
  routing?: OperationRouting;
  routing_steps?: string[];
  highlight_parts?: HighlightPart[];
}

export interface AuditEvent {
  at: string;
  actor: string;
  action: string;
  op_code?: string;
  detail?: string;
  metadata?: Record<string, unknown>;
}

export interface ViewRenderPlan {
  stp_path: string;
  body_names: string[];
  size: [number, number];
  out_dir: string;
  views: Record<string, OperationView>;
}

export interface StoredJobState {
  job_id: string;
  product_code: string;
  bom_version: string;
  ecn_code?: string;
  operations: Map<string, StoredOperationState>;
  backdrop_png?: string;
  /// 按工序渲染的 3D 视图（工序号 → png），后台生成；没有对应实体的工序不在其中，沿用整机图。
  views?: Map<string, Promise<string>>;
  /// 已渲染完成的视图，随作业落盘；重启后据此恢复 `views`。
  view_pngs: Record<string, string>;
  view_render_errors?: Record<string, string>;
  view_plan?: ViewRenderPlan;
  eval_path?: string;
  xlsx_path?: string;
  product_graph?: unknown;
  body_fingerprints?: Record<string, unknown>;
  agent_chat?: StoredAgentChatTurn[];
  agent_proposals?: Record<string, AgentProposal>;
  audit: AuditEvent[];
  updated_at: string;
}

type PersistedJob = Omit<StoredJobState, "operations" | "views"> & { operations: StoredOperationState[] };

export interface ServerBuildOptions {
  authToken?: string;
  /// Enables the STP + routing + BOM import pipeline and workbook export; without it only JSON jobs exist.
  ingest?: IngestConfig;
  /// 作业落盘、生成缓存和智能体临时目录所在；不给时作业只在内存里。
  dataDir?: string;
  /// 默认用内置 Pi；测试注入替身。
  agent?: StepAgent;
  agentRunner?: typeof runAgentTurn;
  highlightSuggestionRunner?: (systemPrompt: string, prompt: string, opCode: string) => Promise<string>;
  processViewDirectionMeasurer?: typeof measureProcessViewDirection;
  scheduler?: MasterScheduler;
}

interface JobMeta {
  job_id: string;
  product_code: string;
  bom_version: string;
  ecn_code?: string;
  backdrop_png?: string;
  product_graph?: unknown;
  body_fingerprints?: Record<string, unknown>;
}

interface QtyDiscrepancyDto {
  part_code: string;
  bom_qty: number;
  allocated_qty: number;
  op_codes: string[];
}

interface OperationSeed {
  slice: OperationSliceDto;
  op_name?: string;
  routing?: OperationRouting;
  routingSteps?: string[];
  view?: OperationView;
}

type CreateJobResult =
  | { ok: true; job: StoredJobState }
  | { ok: false; status: 400 | 409 | 422; body: Record<string, string> };

const INGEST_FILE_FIELDS = ["stp", "routing", "bom"] as const;
const XLSX_MIME = "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet";
/** Origins the Tauri v2 webview loads `frontendDist` from: Windows, then macOS/Linux. */
const TAURI_ORIGINS = new Set(["http://tauri.localhost", "tauri://localhost"]);

// job_id / product_code / bom_version become path segments of the exported workbook;
// Windows strips a trailing dot, so "A." would alias "A".
function isPathSegment(value: unknown): value is string {
  return typeof value === "string" && /^[A-Za-z0-9_-][A-Za-z0-9._-]*$/.test(value) && !value.endsWith(".");
}

function canonicalJson(value: unknown): string {
  const sortValue = (v: unknown): unknown => {
    if (Array.isArray(v)) return v.map(sortValue);
    if (v && typeof v === "object") {
      return Object.fromEntries(Object.entries(v as Record<string, unknown>).sort(([a], [b]) => a.localeCompare(b)).map(([k, val]) => [k, sortValue(val)]));
    }
    return v;
  };
  return JSON.stringify(sortValue(value));
}

function invalidIdentifier(field: string) {
  return {
    error: "INVALID_IDENTIFIER",
    code: "INVALID_IDENTIFIER",
    field,
    message: field,
  };
}

const PAGE_CODE = /^(.+)-(\d+)$/;

type PageContent = Pick<StoredOperationState, "op_name" | "candidate" | "routing" | "routing_steps">;

/// SOP 一道工序排不下时分页（T05-1、T05-2），续页常只剩工具表，受控工艺值写在同名的前页上。
export function processSpecSources(operations: ReadonlyMap<string, PageContent>, opCode: string): string[] {
  const own = operations.get(opCode)!;
  const sources = [...(own.routing?.params ?? [])];
  const page = PAGE_CODE.exec(opCode);
  if (!page || !own.op_name) {
    return sources;
  }
  for (const [code, other] of operations) {
    const otherPage = PAGE_CODE.exec(code);
    if (otherPage && otherPage[1] === page[1] && Number(otherPage[2]) < Number(page[2]) &&
        other.op_name === own.op_name) {
      sources.push(other.candidate.instructions_text, ...(other.routing?.params ?? []));
    }
  }
  return sources;
}

/// 标注位置取自本工序零件在 3D 视图中的投影；没有视图（无模型或零件无实体）时不标注。
function synthesizeDefaultCandidate(
  slice: OperationSliceDto,
  routingSteps: string[] = [],
  view?: OperationView,
): CandidateStepOutput {
  const partClauses = slice.active_parts.map(
    (p) => `${p.bom_name} (${p.part_code}) × ${formatBomQty(p.station_qty ?? p.bom_qty)} ${p.unit}`,
  );
  const constraintClauses = slice.authorized_constraints.map((c) => {
    const bits = [c.driver_bit, c.torque_spec].filter(Boolean).join(" ");
    return bits ? `按 ${bits} 受控锁紧` : "";
  });
  const instructions = [
    slice.jig_codes.length > 0 ? `使用工装 ${slice.jig_codes.join(", ")} 定位，` : "",
    partClauses.length > 0 ? `领用并装配 ${partClauses.join("；")}，` : `执行工序 ${slice.sheet_name}，`,
    constraintClauses.filter(Boolean).join("，"),
  ]
    .filter(Boolean)
    .join("");
  const instructionsText = routingSteps.length
    ? [...routingSteps.map((s, i) => `${i + 1}、${s}`), `${routingSteps.length + 1}、${instructions}`].join("\n")
    : instructions;

  return {
    instructions_text: instructionsText,
    callouts: view?.callouts ?? [],
    active_bboxes_px: view?.active_bboxes_px ?? [],
    has_section_cut: false,
    vlm_clarity_passed: true,
  };
}

export function computeReleaseBlockers(job: StoredJobState): string[] {
  const blockers: string[] = [];
  for (const [opCode, st] of job.operations.entries()) {
    if (st.generation?.state === "queued" || st.generation?.state === "running") {
      blockers.push(`${opCode}: agent generation in progress`);
    }
    if (st.generation?.state === "failed") {
      blockers.push(`${opCode}: agent generation failed`);
    }
    if (st.slice.ambiguity_flag) {
      blockers.push(`${opCode}: unresolved ambiguity_flag`);
    }
    if (st.slice.quality_flags.length > 0) {
      blockers.push(`${opCode}: unresolved quality_flags [${st.slice.quality_flags.join(", ")}]`);
    }
    if (!st.scorecard.allPassed) {
      blockers.push(`${opCode}: guardrail scorecard G1-G4 not all passed`);
    }
    if (st.slice.is_critical_star) {
      if (!st.signoff?.process_engineer || !st.signoff?.quality_engineer) {
        blockers.push(`${opCode}: critical ★ station requires dual engineer sign-off`);
      }
    }
  }
  return blockers;
}

function serializeJob(job: StoredJobState): PersistedJob {
  const { operations, views: _views, ...rest } = job;
  return { ...rest, operations: [...operations.values()] };
}

/// 服务停止时还在排队或生成的工序不会再有结果，恢复为失败，可重新生成。
function restoreJob(persisted: PersistedJob): StoredJobState {
  const operations = new Map<string, StoredOperationState>();
  for (const op of persisted.operations) {
    if (op.generation?.state === "queued" || op.generation?.state === "running") {
      op.generation = { state: "failed", error: "INTERRUPTED" };
    }
    operations.set(op.slice.op_code, op);
  }
  const view_pngs = { ...(persisted.view_pngs ?? {}) };
  for (const [code, png] of Object.entries(view_pngs)) {
    if (!fs.existsSync(png)) {
      delete view_pngs[code];
    }
  }
  const views = new Map(Object.entries(view_pngs).map(([code, png]) => [code, Promise.resolve(png)]));
  return {
    ...persisted,
    operations,
    view_pngs,
    view_render_errors: { ...(persisted.view_render_errors ?? {}) },
    views,
    audit: persisted.audit ?? [],
    updated_at: persisted.updated_at ?? new Date().toISOString(),
  };
}

function operationViewRenderStatus(job: StoredJobState): Record<string, {
  status: "pending" | "rendering" | "ready" | "failed";
  error?: string;
}> {
  return Object.fromEntries(
    Object.entries(job.view_plan?.views ?? {})
      .filter(([, view]) => view.highlight.length > 0 || view.callouts.length > 0)
      .map(([opCode]) => {
        if (job.view_pngs[opCode]) return [opCode, { status: "ready" as const }];
        const error = job.view_render_errors?.[opCode];
        if (error) return [opCode, { status: "failed" as const, error }];
        if (job.views?.has(opCode)) return [opCode, { status: "rendering" as const }];
        return [opCode, { status: "pending" as const }];
      }),
  );
}

export function createViewRenderPlan(
  stpPath: string,
  bodyNames: string[],
  size: [number, number],
  outDir: string,
  views: ReadonlyMap<string, OperationView>,
): ViewRenderPlan | undefined {
  const highlightedViews = [...views].filter(([, view]) => view.highlight.length > 0 || view.callouts.length > 0);
  if (!highlightedViews.length) return undefined;
  return {
    stp_path: stpPath,
    body_names: bodyNames,
    size,
    out_dir: outDir,
    views: Object.fromEntries(highlightedViews),
  };
}

/** Copies a preserved station render into the revised job's own view directory so later baseline re-renders cannot delete it. */
export function copyPreservedStationRender(savedView: string, opCode: string, destDir: string): string | undefined {
  if (!fs.existsSync(savedView)) return undefined;
  fs.mkdirSync(destDir, { recursive: true });
  const copyPath = path.join(destDir, `preserved-${opCode}-${path.basename(savedView)}`);
  fs.copyFileSync(savedView, copyPath);
  const savedScript = `${savedView}.script.json`;
  if (fs.existsSync(savedScript)) fs.copyFileSync(savedScript, `${copyPath}.script.json`);
  return copyPath;
}

export async function cleanupSupersededStationRenderFiles(
  job: {
    view_pngs: Record<string, string>;
    views?: ReadonlyMap<string, Promise<string>>;
  },
  opCode: string,
  previousPng: string,
  newPng: string,
  renderDir: string,
): Promise<void> {
  const directory = path.resolve(renderDir);
  const previousPath = path.resolve(previousPng);
  const insideDirectory = (file: string) => {
    const relative = path.relative(directory, path.resolve(file));
    return relative !== "" && relative !== ".." &&
      !relative.startsWith(`..${path.sep}`) &&
      !path.isAbsolute(relative);
  };
  if (
    previousPath === path.resolve(newPng) ||
    path.extname(previousPath).toLowerCase() !== ".png" ||
    !insideDirectory(previousPath)
  ) return;

  const otherRenders = [...(job.views?.entries() ?? [])].filter(([code]) => code !== opCode);
  const renderedPaths = await Promise.all(otherRenders.map(([, render]) =>
    render.then((png) => path.resolve(png), () => undefined),
  ));
  if (
    Object.entries(job.view_pngs).some(([code, png]) => code !== opCode && path.resolve(png) === previousPath) ||
    renderedPaths.some((png) => png === previousPath)
  ) return;

  for (const file of [previousPath, `${previousPath}.script.json`]) {
    if (!insideDirectory(file)) continue;
    try {
      await fs.promises.unlink(file);
    } catch (error) {
      const code = error && typeof error === "object" ? (error as { code?: unknown }).code : undefined;
      if (code !== "ENOENT") throw error;
    }
  }
}

function stepContext(st: StoredOperationState): StepContext {
  return { slice: st.slice, op_name: st.op_name, routing: st.routing, instructions_text: st.candidate.instructions_text };
}

export async function buildOrchestratorServer(
  options: ServerBuildOptions = {},
): Promise<FastifyInstance> {
  const app = Fastify({ logger: false });
  await app.register(websocket);

  // The desktop webview serves the UI from its own origin and calls this server cross-origin;
  // preflights carry no Authorization header, so they are answered before the auth hook runs.
  app.addHook("onRequest", async (req, reply) => {
    const origin = req.headers.origin;
    if (!origin || !TAURI_ORIGINS.has(origin)) {
      return;
    }
    reply.header("access-control-allow-origin", origin).header("vary", "Origin");
    if (req.method === "OPTIONS") {
      return reply
        .code(204)
        .header("access-control-allow-methods", "GET, POST, PATCH, PUT, DELETE")
        .header("access-control-allow-headers", "authorization, content-type")
        .send();
    }
  });

  const jobs = new Map<string, StoredJobState>();
  const exportingJobs = new Set<string>();
  const ingests = new Map<string, IngestRecord>();
  const ingestControllers = new Map<string, AbortController>();
  const guardrail = new SOPStepPostGuardrail();
  const ingestCfg = options.ingest;
  // 没有 dataDir 时（纯 JSON 作业）生成缓存放进临时目录。
  const dataRoot = options.dataDir ?? fs.mkdtempSync(path.join(os.tmpdir(), "sop-orchestrator-"));
  const store = options.dataDir ? new JobStore(options.dataDir) : undefined;
  const scheduler = options.scheduler ?? new MasterScheduler({
    cacheDbPath: path.join(dataRoot, "step_cache.sqlite"),
    scratchRoot: path.join(dataRoot, "steps"),
  });

  // 模型目录只读本机 Pi 的配置，不访问网络；失败后清掉缓存，下次请求可重试。
  let runtimePromise: Promise<ModelRuntime> | undefined;
  const getModelRuntime = async (refresh = false): Promise<ModelRuntime> => {
    if (refresh) runtimePromise = undefined;
    if (!runtimePromise) {
      runtimePromise = ModelRuntime.create().catch((err) => {
        runtimePromise = undefined;
        throw err;
      });
    }
    const runtime = await runtimePromise;
    syncChannelsToRuntime(runtime, readAppSettings(dataRoot).channels ?? []);
    return runtime;
  };
  const resolveTaskModels = async (task: AgentTaskKind) => {
    try {
      const runtime = await getModelRuntime();
      return resolveModelCandidates(runtime, readAppSettings(dataRoot), task);
    } catch (err) {
      console.warn(`model settings unavailable: ${err instanceof Error ? err.message : String(err)}`);
      return [];
    }
  };

  const agent =
    options.agent ??
    createPiStepAgent(path.join(dataRoot, "pi"), {
      resolveModelCandidates: (task) => resolveTaskModels(task),
    });
  let closed = false;
  app.addHook("onClose", async () => {
    closed = true;
    scheduler.close();
    store?.close();
  });

  // 关闭后仍在途的后台生成不再写已关闭的库。
  const persist = (job: StoredJobState) => {
    job.updated_at = new Date().toISOString();
    if (!closed) store?.save(job.job_id, serializeJob(job));
  };
  const persistInBackground = (job: StoredJobState, context: string) => {
    try {
      persist(job);
    } catch (err) {
      console.error(`Failed to persist ${context} for job ${job.job_id}:`, err);
    }
  };
  const startViewRenders = (
    job: StoredJobState,
    plan: ViewRenderPlan,
    opCodes: string[],
    previousPngs: ReadonlyMap<string, string> = new Map(),
  ): Map<string, Promise<string>> => {
    const selectedViews = new Map(
      opCodes.flatMap((opCode) => {
        const view = plan.views[opCode];
        return view && (view.highlight.length > 0 || view.callouts.length > 0)
          ? [[opCode, view] as const]
          : [];
      }),
    );
    if (!selectedViews.size) return new Map();
    job.view_render_errors = { ...(job.view_render_errors ?? {}) };
    for (const opCode of selectedViews.keys()) delete job.view_render_errors[opCode];
    const markRenderStartFailure = (error: string) => {
      job.view_render_errors = {
        ...(job.view_render_errors ?? {}),
        ...Object.fromEntries([...selectedViews.keys()].map((opCode) => [opCode, error])),
      };
      persistInBackground(job, "failed to start station view renders");
    };
    if (!fs.existsSync(plan.stp_path)) {
      console.error(`Cannot render station views for ${job.job_id}: STEP file is missing: ${plan.stp_path}`);
      markRenderStartFailure(`STEP file is missing: ${plan.stp_path}`);
      return new Map();
    }
    if (!ingestCfg) {
      console.error(`Cannot render station views for ${job.job_id}: ingest configuration is unavailable`);
      markRenderStartFailure("Ingest configuration is unavailable");
      return new Map();
    }
    let renders: Map<string, Promise<string>>;
    try {
      renders = renderOperationViews(
        ingestCfg.solidcraftBin,
        plan.stp_path,
        plan.body_names,
        selectedViews,
        plan.size,
        plan.out_dir,
      );
    } catch (err) {
      console.error(`Failed to start station view renders for ${job.job_id}:`, err);
      markRenderStartFailure(err instanceof Error ? err.message : String(err));
      return new Map();
    }
    const jobViews = new Map(job.views ?? []);
    for (const [opCode, render] of renders) {
      jobViews.set(opCode, render);
      void render.then(
        (png) => {
          const previousPng = previousPngs.get(opCode) ?? job.view_pngs[opCode];
          job.view_pngs[opCode] = png;
          if (previousPng && path.resolve(previousPng) !== path.resolve(png)) {
            void cleanupSupersededStationRenderFiles(job, opCode, previousPng, png, plan.out_dir).catch((error) => {
              console.error(`Failed to remove superseded station render ${job.job_id}/${opCode}:`, error);
            });
          }
          const errors = { ...(job.view_render_errors ?? {}) };
          delete errors[opCode];
          job.view_render_errors = errors;
          persistInBackground(job, `rendered view ${opCode}`);
        },
        (err) => {
          console.error(`Failed to render station view ${job.job_id}/${opCode}:`, err);
          job.view_render_errors = {
            ...(job.view_render_errors ?? {}),
            [opCode]: err instanceof Error ? err.message : String(err),
          };
          persistInBackground(job, `failed to render view ${opCode}`);
        },
      );
    }
    job.views = jobViews;
    return renders;
  };
  for (const persisted of store?.loadAll() ?? []) {
    const job = restoreJob(persisted as PersistedJob);
    jobs.set(job.job_id, job);
    if (!job.view_plan) continue;
    const missingViews = Object.keys(job.view_plan.views).filter((opCode) => !job.view_pngs[opCode]);
    if (missingViews.length) {
      startViewRenders(job, job.view_plan, missingViews);
    }
  }

  const appendAudit = (
    job: StoredJobState,
    action: string,
    actor = "local_user",
    detail?: string,
    opCode?: string,
    metadata?: Record<string, unknown>,
  ) => {
    job.audit.push({ at: new Date().toISOString(), actor, action, detail, op_code: opCode, metadata });
    if (job.audit.length > 1000) job.audit.splice(0, job.audit.length - 1000);
  };

  // 续页的 G2 引用前页内容，前页改动后同名续页的结论随之变化。
  const rescore = (job: StoredJobState) => {
    for (const [code, state] of job.operations) {
      state.scorecard = guardrail.evaluate(state.slice, state.candidate, processSpecSources(job.operations, code));
    }
  };

  const buildAssistantMessage = (
    job: StoredJobState,
    opState: StoredOperationState,
    opCode: string,
    answer: ChatReply,
  ): ChatMessage => {
    const assistant: ChatMessage = { role: "assistant", text: answer.reply, at: new Date().toISOString() };
    if (answer.instructions_text !== undefined) {
      assistant.proposal = answer.instructions_text;
      assistant.proposal_scorecard = guardrail.evaluate(
        opState.slice,
        { ...opState.candidate, instructions_text: answer.instructions_text },
        processSpecSources(job.operations, opCode),
      );
    }
    return assistant;
  };

  // 生成流只推送“正在写的作业内容”；状态变化由 /generate/stream 轮询工序状态得到。
  const draftListeners = new Map<string, Set<(opCode: string, text: string) => void>>();
  const publishDraft = (jobId: string, opCode: string, text: string) => {
    for (const listener of draftListeners.get(jobId) ?? []) listener(opCode, text);
  };

  const sseHead = (req: FastifyRequest, reply: FastifyReply) => {
    reply.hijack();
    const origin = req.headers.origin;
    const cors =
      origin && TAURI_ORIGINS.has(origin)
        ? { "access-control-allow-origin": origin, vary: "Origin" }
        : {};
    reply.raw.writeHead(200, {
      "content-type": "text/event-stream; charset=utf-8",
      "cache-control": "no-cache, no-transform",
      connection: "keep-alive",
      "x-accel-buffering": "no",
      ...cors,
    });
  };
  const sendEvent = (reply: FastifyReply, event: string, data: unknown) => {
    if (reply.raw.writableEnded || reply.raw.destroyed) return;
    reply.raw.write(`event: ${event}\ndata: ${JSON.stringify(data)}\n\n`);
  };

  // 只替换仍是模板的作业内容：排队或生成期间工程师改过的工序以工程师为准。
  const engineerOwned = (st: StoredOperationState) => st.author !== "template" || st.signoff !== undefined;
  const generationInputSnapshot = (st: StoredOperationState) =>
    JSON.stringify({
      author: st.author,
      signoff: st.signoff,
      instructions_text: st.candidate.instructions_text,
      callouts: st.candidate.callouts,
    });
  const SKIP = Symbol("skip");
  const generateOperation = async (job: StoredJobState, opCode: string, retrySnapshot?: string) => {
    const st = job.operations.get(opCode)!;
    const engineerEditedSinceRetry = () =>
      engineerOwned(st) && (retrySnapshot === undefined || generationInputSnapshot(st) !== retrySnapshot);
    let draft = stepContext(st);
    const cacheKey = buildGenerationCacheKey({
      sliceSha256: st.slice.slice_sha256,
      opName: st.op_name,
      routing: st.routing,
      instructionsText: draft.instructions_text,
      processSources: processSpecSources(job.operations, opCode),
      snapshot: retrySnapshot,
    });
    // 后台任务没有调用方等待，失败要记成工序状态而不是未处理的 rejection。
    try {
      const result = await scheduler.runSlice(
        st.slice,
        async (attempt, feedback) => {
          if (attempt === 1) {
            if (closed || engineerEditedSinceRetry()) {
              throw SKIP;
            }
            st.generation = { state: "running" };
            persistInBackground(job, `generation state for ${opCode}`);
          }
          let live = "";
          const stream = agent.authorStream;
          const text = stream
            ? await stream(draft, feedback, {
                onDelta: (delta) => {
                  if (!draftListeners.get(job.job_id)?.size) return;
                  live += delta;
                  publishDraft(job.job_id, opCode, live);
                },
              })
            : await agent.author(draft, feedback);
          draft = { ...draft, instructions_text: text };
          return { ...st.candidate, instructions_text: text };
        },
        { cacheKey, processParams: processSpecSources(job.operations, opCode) },
      );
      // 缓存命中时 scorecard 是旧的，续页 G2 依赖的前页可能已变，按当前内容重新判。
      const { G1, G2 } = guardrail.evaluate(st.slice, result.output, processSpecSources(job.operations, opCode)).gates;
      if (engineerEditedSinceRetry()) {
        st.generation = { state: "skipped", attempts: result.attempts };
      } else if (!G1.passed || !G2.passed) {
        st.generation = {
          state: "failed",
          attempts: result.attempts,
          error: `GUARDRAIL_REJECTED: ${[...G1.reasons, ...G2.reasons].join("; ")}`,
        };
      } else {
        st.candidate.instructions_text = result.output.instructions_text;
        st.author = "agent";
        st.signoff = undefined;
        st.slice.quality_flags = st.slice.quality_flags.filter(
          (flag) => flag !== "MANUAL_EDIT_GUARDRAIL_FAIL",
        );
        rescore(job);
        st.generation = { state: "done", attempts: result.attempts };
      }
    } catch (err) {
      if (err === SKIP) {
        st.generation = { state: "skipped" };
      } else if (err instanceof ContextBudgetExceededError) {
        st.generation = { state: "failed", error: `CONTEXT_BUDGET_EXCEEDED: ${err.message}` };
      } else {
        st.generation = { state: "failed", error: err instanceof Error ? err.message : String(err) };
      }
    }
    persistInBackground(job, `generation result for ${opCode}`);
  };

  const queueGeneration = (job: StoredJobState): string[] => {
    const eligible = [...job.operations].filter(
      ([, st]) =>
        (!engineerOwned(st) || st.generation?.state === "failed") &&
        st.generation?.state !== "queued" &&
        st.generation?.state !== "running" &&
        st.generation?.state !== "done",
    );
    const codes = eligible.map(([code]) => code);
    const retrySnapshots = new Map<string, string | undefined>(
      eligible.map(
        ([code, st]) =>
          [code, st.generation?.state === "failed" ? generationInputSnapshot(st) : undefined] as const,
      ),
    );
    for (const code of codes) {
      job.operations.get(code)!.generation = { state: "queued" };
    }
    if (codes.length) {
      persist(job);
    }
    for (const code of codes) {
      void generateOperation(job, code, retrySnapshots.get(code)).catch((err) => {
        console.error(`Background generation failed for ${job.job_id}/${code}:`, err);
      });
    }
    return codes;
  };

  // Re-importing an existing job_id would silently replace its manual instructions and
  // sign-offs, and duplicate op_codes would silently drop all but the last slice.
  const createJob = (meta: JobMeta, seeds: OperationSeed[]): CreateJobResult => {
    const badField = (["job_id", "product_code", "bom_version"] as const).find((f) => !isPathSegment(meta[f]));
    if (badField) {
      return { ok: false, status: 400, body: invalidIdentifier(badField) };
    }
    if (jobs.has(meta.job_id)) {
      return { ok: false, status: 409, body: { error: "JOB_EXISTS", code: "JOB_EXISTS" } };
    }
    const pages = new Map<string, PageContent & { slice: OperationSliceDto }>();
    for (const seed of seeds) {
      const { slice } = seed;
      if (pages.has(slice.op_code)) {
        return {
          ok: false,
          status: 422,
          body: { error: "DUPLICATE_OP_CODE", code: "DUPLICATE_OP_CODE", op_code: slice.op_code },
        };
      }
      pages.set(slice.op_code, {
        slice: structuredClone(slice),
        candidate: synthesizeDefaultCandidate(slice, seed.routingSteps, seed.view),
        op_name: seed.op_name,
        routing: seed.routing,
        routing_steps: [...(seed.routingSteps ?? [])],
      });
    }
    const opMap = new Map<string, StoredOperationState>();
    for (const [code, page] of pages) {
      opMap.set(code, {
        ...page,
        scorecard: guardrail.evaluate(page.slice, page.candidate, processSpecSources(pages, code)),
        author: "template",
        chat: [],
      });
    }
    const job: StoredJobState = {
      ...meta,
      operations: opMap,
      view_pngs: {},
      view_render_errors: {},
      audit: [],
      updated_at: new Date().toISOString(),
    };
    appendAudit(job, "job_created", "local_user", `创建作业 ${meta.job_id}`);
    jobs.set(meta.job_id, job);
    persist(job);
    return { ok: true, job };
  };

  if (options.authToken) {
    const expected = `Bearer ${options.authToken}`;
    app.addHook("onRequest", async (req, reply) => {
      if (req.url === "/api/v1/health") {
        return;
      }
      // The browser WebSocket API cannot set an Authorization header, so /ws also
      // accepts the token as a query parameter; every other route stays header-only.
      const url = new URL(req.url, "http://127.0.0.1");
      if (url.pathname === "/ws" && url.searchParams.get("token") === options.authToken) {
        return;
      }
      if (req.headers.authorization !== expected) {
        return reply.code(401).send({ error: "UNAUTHORIZED" });
      }
    });
  }

  app.get("/api/v1/health", async () => ({
    status: "ok",
    node: process.version,
  }));

  // `refresh=1` 丢弃缓存的目录，重新读本机 Pi 配置（设置页“重新读取”）。
  app.get<{ Querystring: { refresh?: string } }>("/api/v1/models", async (req, reply) => {
    try {
      return listModels(await getModelRuntime(req.query.refresh === "1"), readAppSettings(dataRoot));
    } catch (err) {
      return reply.code(502).send({
        error: "MODELS_UNAVAILABLE",
        code: "MODELS_UNAVAILABLE",
        message: err instanceof Error ? err.message : String(err),
      });
    }
  });

  // 只改 SOP Studio 的应用级默认模型，不写 ~/.pi/agent/settings.json。
  app.put<{ Body: { provider?: unknown; model?: unknown } }>("/api/v1/models/default", async (req, reply) => {
    const provider = typeof req.body.provider === "string" ? req.body.provider.trim() : "";
    const model = typeof req.body.model === "string" ? req.body.model.trim() : "";
    if (!provider || !model) {
      return reply.code(400).send({ error: "INVALID_MODEL_SELECTION", code: "INVALID_MODEL_SELECTION" });
    }
    let runtime: ModelRuntime;
    try {
      runtime = await getModelRuntime();
    } catch (err) {
      return reply.code(502).send({
        error: "MODELS_UNAVAILABLE",
        code: "MODELS_UNAVAILABLE",
        message: err instanceof Error ? err.message : String(err),
      });
    }
    if (!runtime.getModel(provider, model)) {
      return reply.code(404).send({ error: "MODEL_NOT_FOUND", code: "MODEL_NOT_FOUND" });
    }
    writeAppSettings(dataRoot, { ...readAppSettings(dataRoot), defaultProvider: provider, defaultModel: model });
    return { default: { provider, model } };
  });

  const ChannelModelSchema = z.object({
    id: z.string().trim().min(1),
    name: z.string().trim().optional(),
    contextWindow: z.number().int().positive().optional(),
    maxTokens: z.number().int().positive().optional(),
    reasoning: z.boolean().optional(),
  });

  const ChannelInputSchema = z.object({
    id: z.string().trim().min(1).max(64).regex(/^[a-zA-Z0-9._-]+$/).optional(),
    name: z.string().trim().min(1).max(80),
    protocol: z.enum(["openai-completions", "openai-responses", "anthropic-messages"]),
    baseUrl: z.string().trim().url(),
    apiKey: z.string().optional(),
    enabled: z.boolean().default(true),
    models: z.array(ChannelModelSchema).default([]),
    headers: z.record(z.string(), z.string()).optional(),
  });

  const ModelRefSchema = z.object({
    provider: z.string().trim().min(1),
    model: z.string().trim().min(1),
    thinkingLevel: z.enum(["off", "minimal", "low", "medium", "high", "xhigh"]).optional(),
  });

  const RoutingBodySchema = z.object({
    default: ModelRefSchema.nullable().optional(),
    fallback: ModelRefSchema.nullable().optional(),
    taskRoutes: z
      .object({
        routing: ModelRefSchema.nullable().optional(),
        material_assign: ModelRefSchema.nullable().optional(),
        step_author: ModelRefSchema.nullable().optional(),
        step_chat: ModelRefSchema.nullable().optional(),
      })
      .optional(),
  });

  app.get("/api/v1/channels", async () => {
    const settings = readAppSettings(dataRoot);
    return {
      channels: (settings.channels ?? []).map(toChannelDto),
      presets: CHANNEL_PRESETS,
      default:
        settings.defaultProvider && settings.defaultModel
          ? {
              provider: settings.defaultProvider,
              model: settings.defaultModel,
              ...(settings.defaultThinkingLevel ? { thinkingLevel: settings.defaultThinkingLevel } : {}),
            }
          : null,
      fallback:
        settings.fallbackProvider && settings.fallbackModel
          ? { provider: settings.fallbackProvider, model: settings.fallbackModel }
          : null,
      taskRoutes: settings.taskRoutes ?? {},
    };
  });

  app.post("/api/v1/channels", async (req, reply) => {
    const parsed = ChannelInputSchema.safeParse(req.body);
    if (!parsed.success) {
      return reply.code(400).send({
        error: "INVALID_CHANNEL",
        code: "INVALID_CHANNEL",
        message: parsed.error.issues[0]?.message ?? "渠道配置无效",
      });
    }
    const settings = readAppSettings(dataRoot);
    const channels = [...(settings.channels ?? [])];
    const id = parsed.data.id ?? `ch-${randomUUID().slice(0, 8)}`;
    if (channels.some((c) => c.id === id)) {
      return reply.code(409).send({ error: "CHANNEL_ID_EXISTS", code: "CHANNEL_ID_EXISTS" });
    }
    const channel: AgentChannel = {
      id,
      name: parsed.data.name,
      protocol: parsed.data.protocol,
      baseUrl: parsed.data.baseUrl,
      ...(parsed.data.apiKey?.trim() ? { apiKey: parsed.data.apiKey.trim() } : {}),
      enabled: parsed.data.enabled,
      models: parsed.data.models,
      ...(parsed.data.headers && Object.keys(parsed.data.headers).length > 0 ? { headers: parsed.data.headers } : {}),
    };
    channels.push(channel);
    const nextSettings = writeAppSettings(dataRoot, { ...settings, channels });
    const runtime = await getModelRuntime();
    return { channel: toChannelDto(channel), models: listModels(runtime, nextSettings) };
  });

  app.put<{ Params: { id: string } }>("/api/v1/channels/:id", async (req, reply) => {
    const parsed = ChannelInputSchema.safeParse(req.body);
    if (!parsed.success) {
      return reply.code(400).send({
        error: "INVALID_CHANNEL",
        code: "INVALID_CHANNEL",
        message: parsed.error.issues[0]?.message ?? "渠道配置无效",
      });
    }
    const settings = readAppSettings(dataRoot);
    const channels = [...(settings.channels ?? [])];
    const idx = channels.findIndex((c) => c.id === req.params.id);
    if (idx < 0) {
      return reply.code(404).send({ error: "CHANNEL_NOT_FOUND", code: "CHANNEL_NOT_FOUND" });
    }
    const existing = channels[idx]!;
    // 未传 apiKey 字段时保留已存密钥；显式传空字符串则清空密钥。
    const nextKey = parsed.data.apiKey === undefined ? existing.apiKey : parsed.data.apiKey.trim() || undefined;
    const updated: AgentChannel = {
      id: existing.id,
      name: parsed.data.name,
      protocol: parsed.data.protocol,
      baseUrl: parsed.data.baseUrl,
      ...(nextKey ? { apiKey: nextKey } : {}),
      enabled: parsed.data.enabled,
      models: parsed.data.models,
      ...(parsed.data.headers && Object.keys(parsed.data.headers).length > 0 ? { headers: parsed.data.headers } : {}),
    };
    channels[idx] = updated;
    const validModelIds = new Set(updated.models.map((m) => m.id));
    const isStillValid = (provider?: string, model?: string) =>
      provider !== updated.id || (Boolean(model) && validModelIds.has(model!));
    const prunedTaskRoutes: Partial<Record<AgentTaskKind, ModelRef>> = {};
    for (const [k, ref] of Object.entries(settings.taskRoutes ?? {})) {
      if (ref && isStillValid(ref.provider, ref.model)) {
        prunedTaskRoutes[k as AgentTaskKind] = ref;
      }
    }
    const nextSettings = writeAppSettings(dataRoot, {
      ...settings,
      channels,
      ...(!isStillValid(settings.defaultProvider, settings.defaultModel)
        ? { defaultProvider: undefined, defaultModel: undefined, defaultThinkingLevel: undefined }
        : {}),
      ...(!isStillValid(settings.fallbackProvider, settings.fallbackModel)
        ? { fallbackProvider: undefined, fallbackModel: undefined }
        : {}),
      taskRoutes: Object.keys(prunedTaskRoutes).length > 0 ? prunedTaskRoutes : undefined,
    });
    const runtime = await getModelRuntime();
    return { channel: toChannelDto(updated), models: listModels(runtime, nextSettings) };
  });

  app.delete<{ Params: { id: string } }>("/api/v1/channels/:id", async (req, reply) => {
    const settings = readAppSettings(dataRoot);
    const channels = settings.channels ?? [];
    if (!channels.some((c) => c.id === req.params.id)) {
      return reply.code(404).send({ error: "CHANNEL_NOT_FOUND", code: "CHANNEL_NOT_FOUND" });
    }
    const remaining = channels.filter((c) => c.id !== req.params.id);
    const nextTaskRoutes: Partial<Record<AgentTaskKind, ModelRef>> = {};
    for (const [k, ref] of Object.entries(settings.taskRoutes ?? {})) {
      if (ref && ref.provider !== req.params.id) {
        nextTaskRoutes[k as AgentTaskKind] = ref;
      }
    }
    const nextSettings = writeAppSettings(dataRoot, {
      ...settings,
      channels: remaining,
      ...(settings.defaultProvider === req.params.id
        ? { defaultProvider: undefined, defaultModel: undefined, defaultThinkingLevel: undefined }
        : {}),
      ...(settings.fallbackProvider === req.params.id
        ? { fallbackProvider: undefined, fallbackModel: undefined }
        : {}),
      taskRoutes: Object.keys(nextTaskRoutes).length > 0 ? nextTaskRoutes : undefined,
    });
    const runtime = await getModelRuntime();
    return { deleted: req.params.id, models: listModels(runtime, nextSettings) };
  });

  app.post<{
    Body: {
      channelId?: unknown;
      protocol?: unknown;
      baseUrl?: unknown;
      apiKey?: unknown;
      headers?: unknown;
    };
  }>("/api/v1/channels/fetch-models", async (req, reply) => {
    const channelId = typeof req.body.channelId === "string" ? req.body.channelId.trim() : "";
    const stored = channelId ? (readAppSettings(dataRoot).channels ?? []).find((c) => c.id === channelId) : undefined;
    const protocol = (typeof req.body.protocol === "string" ? req.body.protocol : stored?.protocol) as
      | ChannelProtocol
      | undefined;
    const baseUrl = typeof req.body.baseUrl === "string" ? req.body.baseUrl.trim() : stored?.baseUrl ?? "";
    const apiKey = typeof req.body.apiKey === "string" ? req.body.apiKey.trim() || stored?.apiKey : stored?.apiKey;
    const headers =
      req.body.headers && typeof req.body.headers === "object" && !Array.isArray(req.body.headers)
        ? (req.body.headers as Record<string, string>)
        : stored?.headers;

    if (!protocol || !baseUrl) {
      return reply.code(400).send({ error: "INVALID_CHANNEL", code: "INVALID_CHANNEL", message: "缺少协议或 Base URL" });
    }
    try {
      const models = await fetchRemoteChannelModels({ protocol, baseUrl, apiKey, headers });
      return { models };
    } catch (err) {
      return reply.code(502).send({
        error: "FETCH_MODELS_FAILED",
        code: "FETCH_MODELS_FAILED",
        message: err instanceof Error ? err.message : String(err),
      });
    }
  });

  app.put("/api/v1/models/routing", async (req, reply) => {
    const parsed = RoutingBodySchema.safeParse(req.body);
    if (!parsed.success) {
      return reply.code(400).send({
        error: "INVALID_MODEL_SELECTION",
        code: "INVALID_MODEL_SELECTION",
        message: parsed.error.issues[0]?.message ?? "路由配置无效",
      });
    }
    const runtime = await getModelRuntime();
    const prev = readAppSettings(dataRoot);
    const channelModels = new Map(
      (prev.channels ?? []).map((c) => [c.id, new Set(c.models.map((m) => m.id))]),
    );
    const checkRef = (ref: ModelRef | null | undefined) =>
      !ref ||
      Boolean(runtime.getModel(ref.provider, ref.model)) ||
      Boolean(channelModels.get(ref.provider)?.has(ref.model));
    const { default: def, fallback, taskRoutes } = parsed.data;
    if (
      !checkRef(def) ||
      !checkRef(fallback) ||
      !checkRef(taskRoutes?.routing) ||
      !checkRef(taskRoutes?.material_assign) ||
      !checkRef(taskRoutes?.step_author) ||
      !checkRef(taskRoutes?.step_chat)
    ) {
      return reply.code(404).send({ error: "MODEL_NOT_FOUND", code: "MODEL_NOT_FOUND" });
    }
    const nextTaskRoutes: Partial<Record<AgentTaskKind, ModelRef>> = { ...(prev.taskRoutes ?? {}) };
    if (taskRoutes) {
      for (const key of ["routing", "material_assign", "step_author", "step_chat"] as const) {
        if (key in taskRoutes) {
          const val = taskRoutes[key];
          if (val) nextTaskRoutes[key] = val;
          else delete nextTaskRoutes[key];
        }
      }
    }
    const nextSettings = writeAppSettings(dataRoot, {
      ...prev,
      ...(def !== undefined
        ? {
            defaultProvider: def?.provider,
            defaultModel: def?.model,
            defaultThinkingLevel: def?.thinkingLevel as ThinkingLevel | undefined,
          }
        : {}),
      ...(fallback !== undefined
        ? { fallbackProvider: fallback?.provider, fallbackModel: fallback?.model }
        : {}),
      taskRoutes: Object.keys(nextTaskRoutes).length > 0 ? nextTaskRoutes : undefined,
    });
    return { models: listModels(runtime, nextSettings) };
  });

  app.post<{ Body: { provider?: unknown; model?: unknown } }>("/api/v1/models/test", async (req, reply) => {
    const provider = typeof req.body.provider === "string" ? req.body.provider.trim() : "";
    const modelId = typeof req.body.model === "string" ? req.body.model.trim() : "";
    if (!provider || !modelId) {
      return reply.code(400).send({ error: "INVALID_MODEL_SELECTION", code: "INVALID_MODEL_SELECTION" });
    }
    let runtime: ModelRuntime;
    try {
      runtime = await getModelRuntime();
    } catch (err) {
      return { ok: false, latencyMs: 0, error: err instanceof Error ? err.message : String(err) };
    }
    const model = runtime.getModel(provider, modelId);
    if (!model) {
      return reply.code(404).send({ error: "MODEL_NOT_FOUND", code: "MODEL_NOT_FOUND" });
    }
    const started = Date.now();
    const probeDir = path.join(dataRoot, "pi", "probe");
    fs.mkdirSync(probeDir, { recursive: true });
    try {
      const text = await promptOnce("你是连通性检查助手。只回复 ok，不输出其他内容。", "只回复 ok", probeDir, {
        model,
        modelRuntime: runtime,
      });
      return { ok: true, latencyMs: Date.now() - started, reply: text.trim().slice(0, 200) };
    } catch (err) {
      return { ok: false, latencyMs: Date.now() - started, error: err instanceof Error ? err.message : String(err) };
    }
  });

  app.get("/ws", { websocket: true }, (socket) => {
    socket.send(JSON.stringify({ type: "connected", ts: new Date().toISOString() }));
  });

  app.post<{
    Body: {
      job_id: string;
      product_code: string;
      bom_version: string;
      ecn_code?: string;
      operations: OperationSliceDto[];
    };
  }>("/api/v1/jobs", async (req, reply) => {
    const { job_id, product_code, bom_version, ecn_code, operations } = req.body;
    const result = createJob(
      { job_id, product_code, bom_version, ecn_code },
      operations.map((slice) => ({ slice })),
    );
    if (!result.ok) {
      return reply.code(result.status).send(result.body);
    }
    return { job_id, operation_count: result.job.operations.size };
  });

  if (ingestCfg) {
    await app.register(multipart, { limits: { fileSize: 500 * 1024 * 1024 } });

    app.post("/api/v1/ingest", async (req, reply) => {
      const ingestId = randomUUID();
      const dir = path.join(ingestCfg.workDir, "ingest", ingestId);
      fs.mkdirSync(dir, { recursive: true });
      const files: Partial<Record<(typeof INGEST_FILE_FIELDS)[number], string>> = {};
      const fields: Record<string, string> = {};
      for await (const part of req.parts()) {
        if (part.type === "file") {
          const field = INGEST_FILE_FIELDS.find((f) => f === part.fieldname);
          if (!field) {
            part.file.resume();
            continue;
          }
          const target = path.join(dir, `${field}${path.extname(part.filename).toLowerCase()}`);
          await pipeline(part.file, fs.createWriteStream(target));
          if (part.file.truncated) {
            fs.rmSync(dir, { recursive: true, force: true });
            return reply.code(413).send({ error: "FILE_TOO_LARGE", code: "FILE_TOO_LARGE", field });
          }
          files[field] = target;
        } else {
          fields[part.fieldname] = String(part.value).trim();
        }
      }
      const missing = [
        ...INGEST_FILE_FIELDS.filter((f) => !files[f]),
        ...(["product_code", "bom_version"] as const).filter((f) => !fields[f]),
      ];
      if (missing.length > 0) {
        fs.rmSync(dir, { recursive: true, force: true });
        return reply.code(400).send({ error: "INGEST_FIELDS_MISSING", code: "INGEST_FIELDS_MISSING", missing });
      }
      const badField = (["product_code", "bom_version"] as const).find((f) => !isPathSegment(fields[f]));
      if (badField) {
        fs.rmSync(dir, { recursive: true, force: true });
        return reply.code(400).send(invalidIdentifier(badField));
      }
      const record: IngestRecord = {
        ingest_id: ingestId,
        product_code: fields.product_code!,
        bom_version: fields.bom_version!,
        cancelled: false,
        dir,
        files: { stp: files.stp!, routing: files.routing!, bom: files.bom! },
        stages: { bom: { state: "running" }, routing: { state: "running" }, model: { state: "running" } },
      };
      ingests.set(ingestId, record);
      const controller = new AbortController();
      ingestControllers.set(ingestId, controller);
      void runIngestPipeline(ingestCfg, record, () => resolveTaskModels("routing"), controller.signal).finally(() => {
        if (ingestControllers.get(ingestId) === controller) ingestControllers.delete(ingestId);
      });
      return { ingest_id: ingestId };
    });

    app.get<{ Params: { ingestId: string } }>("/api/v1/ingest/:ingestId", async (req, reply) => {
      const record = ingests.get(req.params.ingestId);
      if (!record) {
        return reply.code(404).send({ error: "INGEST_NOT_FOUND" });
      }
      return {
        ingest_id: record.ingest_id,
        product_code: record.product_code,
        bom_version: record.bom_version,
        stages: record.stages,
        bom_rows: record.bom_rows ?? [],
        routing_steps: record.routing_steps ?? [],
        has_backdrop: Boolean(record.backdrop_png),
        cancelled: record.cancelled,
      };
    });

    app.delete<{ Params: { ingestId: string } }>("/api/v1/ingest/:ingestId", async (req, reply) => {
      const record = ingests.get(req.params.ingestId);
      if (!record) {
        return reply.code(404).send({ error: "INGEST_NOT_FOUND" });
      }
      record.cancelled = true;
      for (const stageName of ["bom", "routing", "model"] as const) {
        if (record.stages[stageName].state === "running") {
          record.stages[stageName] = { state: "error", error: "CANCELLED" };
        }
      }
      const controller = ingestControllers.get(req.params.ingestId);
      if (controller && !controller.signal.aborted) controller.abort();
      return { ingest_id: record.ingest_id, state: "cancelled" };
    });

    app.post<{ Params: { ingestId: string }; Body: { routing_steps?: unknown } }>(
      "/api/v1/ingest/:ingestId/assign-materials",
      async (req, reply) => {
        const record = ingests.get(req.params.ingestId);
        if (!record) {
          return reply.code(404).send({ error: "INGEST_NOT_FOUND" });
        }
        if (record.cancelled) {
          return reply.code(409).send({ error: "INGEST_CANCELLED" });
        }
        const parsed = z.array(RoutingStepSchema).min(1).safeParse(req.body.routing_steps);
        if (!parsed.success) {
          return reply
            .code(400)
            .send({ error: "INVALID_ROUTING_STEPS", code: "INVALID_ROUTING_STEPS", message: parsed.error.message });
        }
        if (!record.bom_rows) {
          return reply.code(409).send({
            error: "INGEST_NOT_READY",
            code: "INGEST_NOT_READY",
            message: "BOM must be parsed before assigning materials",
          });
        }
        const materials = unreferencedMaterials(record.bom_rows, parsed.data);
        if (materials.length === 0) {
          return { assignments: [] };
        }
        return {
          assignments: await suggestMaterialOps(materials, parsed.data, path.join(record.dir, "pi"), () =>
            resolveTaskModels("material_assign"),
          ),
        };
      },
    );

    app.post<{ Params: { ingestId: string }; Body: { job_id?: string; routing_steps?: unknown } }>(
      "/api/v1/ingest/:ingestId/confirm",
      async (req, reply) => {
        const record = ingests.get(req.params.ingestId);
        if (!record) {
          return reply.code(404).send({ error: "INGEST_NOT_FOUND" });
        }
        if (record.cancelled) {
          return reply.code(409).send({ error: "INGEST_CANCELLED" });
        }
        const jobId = (req.body.job_id ?? "").trim();
        const parsed = z.array(RoutingStepSchema).min(1).safeParse(req.body.routing_steps);
        if (!jobId || !parsed.success) {
          return reply.code(400).send({
            error: "INVALID_CONFIRM",
            code: "INVALID_CONFIRM",
            message: jobId ? parsed.error?.message : "job_id is required",
          });
        }
        if (!isPathSegment(jobId)) {
          return reply.code(400).send(invalidIdentifier("job_id"));
        }
        if (record.stages.bom.state !== "done" || record.stages.model.state === "running") {
          return reply.code(409).send({
            error: "INGEST_NOT_READY",
            code: "INGEST_NOT_READY",
            message: "BOM must be parsed and the model stage must have finished before confirming",
          });
        }
        if (jobs.has(jobId)) {
          return reply.code(409).send({ error: "JOB_EXISTS", code: "JOB_EXISTS" });
        }
        const steps = parsed.data;
        const seen = new Set<string>();
        for (const step of steps) {
          if (seen.has(step.op_code)) {
            return reply
              .code(422)
              .send({ error: "DUPLICATE_OP_CODE", code: "DUPLICATE_OP_CODE", op_code: step.op_code });
          }
          seen.add(step.op_code);
        }
        let slices: OperationSliceDto[];
        let compiled: Awaited<ReturnType<typeof compileOperations>>;
        try {
          compiled = await compileOperations(ingestCfg, record, steps);
          slices = compiled.operations as OperationSliceDto[];
        } catch (err) {
          if (err instanceof BomConservationError) {
            return reply.code(422).send({ error: "BOM_CONSERVATION", code: "BOM_CONSERVATION", message: err.message });
          }
          throw err;
        }
        const bodies: EvalBody[] = record.eval_path
          ? (JSON.parse(fs.readFileSync(record.eval_path, "utf8")) as { bodies: EvalBody[] }).bodies
          : [];
        const views = new Map<string, OperationView>(
          bodies.length ? slices.map((slice) => [slice.op_code, planOperationView(bodies, slice, BACKDROP_SIZE_PX)]) : [],
        );
        const byCode = new Map(steps.map((s) => [s.op_code, s]));
        const result = createJob(
          {
            job_id: jobId,
            product_code: record.product_code,
            bom_version: record.bom_version,
            backdrop_png: record.backdrop_png,
            product_graph: compiled.graph,
            body_fingerprints: compiled.body_fingerprints,
          },
          slices.map((slice) => {
            const step = byCode.get(slice.op_code)!;
            const { std, tools, mutual_checks, self_checks, notes, params } = step;
            return {
              slice,
              op_name: step.op_name,
              routing: { std, tools, mutual_checks, self_checks, notes, params },
              routingSteps: step.steps,
              view: views.get(slice.op_code),
            };
          }),
        );
        if (!result.ok) {
          return reply.code(result.status).send(result.body);
        }
        const job = result.job;
        if (record.eval_path) job.eval_path = record.eval_path;
        const viewPlan = createViewRenderPlan(
          record.files.stp,
          bodies.map((body) => body.name),
          BACKDROP_SIZE_PX,
          path.join(record.dir, "views", jobId),
          views,
        );
        if (viewPlan) {
          job.view_plan = viewPlan;
          persist(job);
          startViewRenders(job, viewPlan, Object.keys(viewPlan.views));
        }
        queueGeneration(result.job);
        return { job_id: jobId, operation_count: result.job.operations.size };
      },
    );
    app.post<{
      Params: { jobId: string };
      Body: { ingest_id?: string; new_job_id?: string; ecn_code?: string; routing_steps?: unknown };
    }>("/api/v1/jobs/:jobId/ecn/apply", async (req, reply) => {
      const baseline = jobs.get(req.params.jobId);
      if (!baseline) return reply.code(404).send({ error: "JOB_NOT_FOUND" });
      if (!baseline.product_graph || !baseline.body_fingerprints) {
        return reply.code(409).send({ error: "BASELINE_GRAPH_MISSING", code: "BASELINE_GRAPH_MISSING" });
      }
      const record = ingests.get(req.body.ingest_id ?? "");
      if (!record) return reply.code(404).send({ error: "INGEST_NOT_FOUND" });
      const newJobId = (req.body.new_job_id ?? "").trim();
      const ecnCode = (req.body.ecn_code ?? "").trim() || undefined;
      const parsed = z.array(RoutingStepSchema).min(1).safeParse(req.body.routing_steps);
      if (!newJobId || !parsed.success) {
        return reply.code(400).send({ error: "INVALID_ECN_APPLY", code: "INVALID_ECN_APPLY" });
      }
      if (!isPathSegment(newJobId)) return reply.code(400).send(invalidIdentifier("new_job_id"));
      if (jobs.has(newJobId)) return reply.code(409).send({ error: "JOB_EXISTS", code: "JOB_EXISTS" });
      if (record.stages.bom.state !== "done" || record.stages.model.state === "running") {
        return reply.code(409).send({ error: "INGEST_NOT_READY", code: "INGEST_NOT_READY" });
      }

      let compiled: Awaited<ReturnType<typeof compileOperations>>;
      try {
        compiled = await compileOperations(ingestCfg, record, parsed.data, ecnCode);
      } catch (err) {
        if (err instanceof BomConservationError) {
          return reply.code(422).send({ error: "BOM_CONSERVATION", code: "BOM_CONSERVATION", message: err.message });
        }
        throw err;
      }
      const signedOperations = Object.fromEntries(
        [...baseline.operations.entries()]
          .filter(([, op]) => op.signoff?.process_engineer)
          .map(([code, op]) => [code, op.signoff!.process_engineer!]),
      );
      const report = (await computeEcnDiff(ingestCfg, path.join(record.dir, "ecn"), {
        baseline_graph: baseline.product_graph,
        revised_graph: compiled.graph,
        baseline_fingerprints: baseline.body_fingerprints,
        revised_fingerprints: compiled.body_fingerprints,
        signed_operations: signedOperations,
      })) as {
        stale_op_codes: string[];
        preserved_op_codes: string[];
        preserved_signoffs: Record<string, string>;
        unaffected_cache_hit_rate: number;
        revision_summary_line: string;
      };
      const preserved = new Set(report.preserved_op_codes);
      const stale = new Set(report.stale_op_codes);
      const slices = compiled.operations as OperationSliceDto[];
      const bodies: EvalBody[] = record.eval_path
        ? (JSON.parse(fs.readFileSync(record.eval_path, "utf8")) as { bodies: EvalBody[] }).bodies
        : [];
      const views = new Map<string, OperationView>(
        bodies.length && slices.length
          ? slices.filter((s) => stale.has(s.op_code)).map((slice) => [slice.op_code, planOperationView(bodies, slice, BACKDROP_SIZE_PX)])
          : [],
      );
      const byCode = new Map(parsed.data.map((s) => [s.op_code, s]));
      for (const step of parsed.data) {
        const opCode = step.op_code;
        if (!preserved.has(opCode)) continue;
        const oldOp = baseline.operations.get(opCode);
        const oldFingerprint = canonicalJson({ routing: oldOp?.routing ?? null, routing_steps: oldOp?.routing_steps ?? null });
        const nextFingerprint = canonicalJson({
          routing: {
            std: step.std,
            tools: step.tools,
            mutual_checks: step.mutual_checks,
            self_checks: step.self_checks,
            notes: step.notes,
            params: step.params,
          },
          routing_steps: step.steps,
        });
        if (!oldOp || oldFingerprint !== nextFingerprint) {
          preserved.delete(opCode);
          stale.add(opCode);
        }
      }
      report.stale_op_codes = [...stale];
      report.preserved_op_codes = [...preserved];
      for (const opCode of report.stale_op_codes) delete report.preserved_signoffs[opCode];
      const comparableCount = slices.filter((slice) => baseline.operations.has(slice.op_code)).length;
      report.unaffected_cache_hit_rate = comparableCount === 0 ? 1 : preserved.size / comparableCount;

      const created = createJob(
        {
          job_id: newJobId,
          product_code: record.product_code,
          bom_version: record.bom_version,
          ecn_code: ecnCode,
          backdrop_png: record.backdrop_png,
          product_graph: compiled.graph,
          body_fingerprints: compiled.body_fingerprints,
        },
        slices.map((slice) => {
          const step = byCode.get(slice.op_code)!;
          const { std, tools, mutual_checks, self_checks, notes, params } = step;
          return {
            slice,
            op_name: step.op_name,
            routing: { std, tools, mutual_checks, self_checks, notes, params },
            routingSteps: step.steps,
            view: views.get(slice.op_code),
          };
        }),
      );
      if (!created.ok) return reply.code(created.status).send(created.body);
      const revised = created.job;
      if (record.eval_path) revised.eval_path = record.eval_path;
      for (const [opCode, nextOp] of revised.operations) {
        const oldOp = baseline.operations.get(opCode);
        if (!oldOp || !preserved.has(opCode)) continue;
        nextOp.candidate = structuredClone(oldOp.candidate);
        nextOp.scorecard = structuredClone(oldOp.scorecard);
        nextOp.signoff = oldOp.signoff ? structuredClone(oldOp.signoff) : undefined;
        nextOp.author = oldOp.author;
        nextOp.chat = structuredClone(oldOp.chat);
        const savedView = baseline.view_pngs[opCode];
        if (savedView) {
          const copyPath = copyPreservedStationRender(savedView, opCode, path.join(record.dir, "views", newJobId));
          if (copyPath) revised.view_pngs[opCode] = copyPath;
        }
      }
      rescore(revised);
      revised.views = new Map(
        Object.entries(revised.view_pngs).map(([code, png]) => [code, Promise.resolve(png)]),
      );
      const viewPlan = createViewRenderPlan(
        record.files.stp,
        bodies.map((body) => body.name),
        BACKDROP_SIZE_PX,
        path.join(record.dir, "views", newJobId),
        views,
      );
      if (viewPlan) revised.view_plan = viewPlan;
      appendAudit(revised, "ecn_applied", "local_user", report.revision_summary_line, undefined, {
        baseline_job_id: baseline.job_id,
        ecn_code: ecnCode,
        stale_op_codes: report.stale_op_codes,
        preserved_op_codes: report.preserved_op_codes,
      });
      persist(revised);
      if (viewPlan) {
        const missingViews = Object.keys(viewPlan.views).filter((opCode) => !revised.view_pngs[opCode]);
        startViewRenders(revised, viewPlan, missingViews);
      }
      queueGeneration(revised);
      return {
        job_id: newJobId,
        operation_count: revised.operations.size,
        diff: report,
      };
    });
  }

  app.get("/api/v1/jobs", async () => ({
    jobs: [...jobs.values()]
      .map((job) => ({
        job_id: job.job_id,
        product_code: job.product_code,
        bom_version: job.bom_version,
        ecn_code: job.ecn_code,
        operation_count: job.operations.size,
        blocker_count: computeReleaseBlockers(job).length,
        updated_at: job.updated_at,
      }))
      .sort((a, b) => b.updated_at.localeCompare(a.updated_at)),
  }));

  app.get<{ Params: { jobId: string } }>("/api/v1/jobs/:jobId", async (req, reply) => {
    const job = jobs.get(req.params.jobId);
    if (!job) {
      return reply.code(404).send({ error: "JOB_NOT_FOUND" });
    }
    const qtyDiscrepancies =
      (job.product_graph as { qty_discrepancies?: QtyDiscrepancyDto[] } | undefined)?.qty_discrepancies ?? [];
    return {
      job_id: job.job_id,
      product_code: job.product_code,
      bom_version: job.bom_version,
      ecn_code: job.ecn_code,
      updated_at: job.updated_at,
      has_backdrop: Boolean(job.backdrop_png || job.views?.size),
      blockers: computeReleaseBlockers(job),
      qty_discrepancies: qtyDiscrepancies,
      operations: Array.from(job.operations.values()),
      audit: job.audit,
      agent_chat: job.agent_chat ?? [],
      agent_proposals: Object.values(job.agent_proposals ?? {}),
      view_render_status: operationViewRenderStatus(job),
    };
  });

  app.get<{ Params: { jobId: string; opCode: string } }>("/api/v1/jobs/:jobId/operations/:opCode/view", async (req, reply) => {
    const job = jobs.get(req.params.jobId);
    if (!job) {
      return reply.code(404).send({ error: "JOB_NOT_FOUND" });
    }
    const render = job.views?.get(req.params.opCode);
    const plannedView = job.view_plan?.views[req.params.opCode];
    const expectsStationView = Boolean(plannedView && (plannedView.highlight.length > 0 || plannedView.callouts.length > 0));
    let png: string | undefined;
    try {
      png = render ? await render : expectsStationView ? undefined : job.backdrop_png;
    } catch {
      if (expectsStationView) {
        return reply.code(503).send({ error: "VIEW_RENDER_FAILED", code: "VIEW_RENDER_FAILED" });
      }
      png = job.backdrop_png;
    }
    if (expectsStationView && !png) {
      return reply.code(503).send({ error: "VIEW_RENDER_FAILED", code: "VIEW_RENDER_FAILED" });
    }
    if (!png) {
      return reply.code(404).send({ error: "VIEW_NOT_FOUND" });
    }
    return reply.type("image/png").send(fs.createReadStream(png));
  });

  app.post<{ Params: { jobId: string } }>("/api/v1/jobs/:jobId/generate", async (req, reply) => {
    const job = jobs.get(req.params.jobId);
    if (!job) {
      return reply.code(404).send({ error: "JOB_NOT_FOUND" });
    }
    return { queued: queueGeneration(job).length };
  });

  // 生成流：先排进队列，再把草稿文本和工步状态变化推给前端。
  // 客户端断开不会中止后台生成，工步仍会写回作业。
  app.post<{ Params: { jobId: string } }>("/api/v1/jobs/:jobId/generate/stream", async (req, reply) => {
    const job = jobs.get(req.params.jobId);
    if (!job) {
      return reply.code(404).send({ error: "JOB_NOT_FOUND" });
    }
    const codes = queueGeneration(job);
    sseHead(req, reply);
    if (codes.length === 0) {
      sendEvent(reply, "done", { queued: [] });
      reply.raw.end();
      return;
    }

    const queued = codes.map((code) => ({ op_code: code, state: job.operations.get(code)?.generation?.state ?? "queued" }));
    sendEvent(reply, "queued", { operations: queued });

    const terminal = new Set(["done", "failed", "skipped"]);
    const lastState = new Map<string, string>();
    for (const item of queued) lastState.set(item.op_code, item.state);

    const onDraft = (opCode: string, text: string) => {
      if (codes.includes(opCode)) sendEvent(reply, "delta", { op_code: opCode, text });
    };
    let listeners = draftListeners.get(job.job_id);
    if (!listeners) {
      listeners = new Set();
      draftListeners.set(job.job_id, listeners);
    }
    const listenerSet = listeners;
    listenerSet.add(onDraft);

    let finished = false;
    const stop = () => {
      if (finished) return;
      finished = true;
      clearInterval(timer);
      clearInterval(keepAlive);
      listenerSet.delete(onDraft);
      if (listenerSet.size === 0) draftListeners.delete(job.job_id);
      reply.raw.off("close", onClose);
    };
    const finish = () => {
      if (finished) return;
      sendEvent(reply, "done", { queued: codes });
      stop();
      reply.raw.end();
    };
    const onClose = () => stop();
    reply.raw.on("close", onClose);

    const tick = () => {
      let pending = false;
      for (const code of codes) {
        const gen = job.operations.get(code)?.generation;
        const state = gen?.state ?? "queued";
        if (lastState.get(code) !== state) {
          lastState.set(code, state);
          sendEvent(reply, "op", {
            op_code: code,
            state,
            ...(gen?.attempts !== undefined ? { attempts: gen.attempts } : {}),
            ...(gen?.error !== undefined ? { error: gen.error } : {}),
          });
        }
        if (!terminal.has(state)) pending = true;
      }
      if (!pending) finish();
    };
    const timer = setInterval(tick, 400);
    const keepAlive = setInterval(() => {
      if (!reply.raw.writableEnded && !reply.raw.destroyed) reply.raw.write(": ping\n\n");
    }, 15000);
    tick();
  });

  app.patch<{
    Params: { jobId: string; opCode: string };
    Body: {
      instructions_text?: string;
      callouts?: CalloutPlacementDto[];
    };
  }>("/api/v1/jobs/:jobId/operations/:opCode", async (req, reply) => {
    const job = jobs.get(req.params.jobId);
    if (!job) {
      return reply.code(404).send({ error: "JOB_NOT_FOUND" });
    }
    // Fastify already decodes path params; decoding again throws on a literal `%`.
    const opCode = req.params.opCode;
    const opState = job.operations.get(opCode);
    if (!opState) {
      return reply.code(404).send({ error: "OP_NOT_FOUND" });
    }
    if (exportingJobs.has(job.job_id)) {
      return reply.code(409).send({ error: "EXPORT_IN_PROGRESS", code: "EXPORT_IN_PROGRESS" });
    }
    // Any content change invalidates the sign-off: a signature must not predate the
    // text and callouts it was given for.
    const changed: string[] = [];
    if (typeof req.body.instructions_text === "string") {
      opState.candidate.instructions_text = req.body.instructions_text;
      opState.author = "engineer";
      if (opState.generation?.state === "failed" && req.body.instructions_text.trim()) {
        opState.generation = { state: "skipped" };
      }
      opState.signoff = undefined;
      changed.push("instructions");
    }
    if (Array.isArray(req.body.callouts)) {
      opState.candidate.callouts = req.body.callouts;
      opState.signoff = undefined;
      changed.push("callouts");
    }
    if (changed.length) appendAudit(job, "operation_edited", "engineer", `修改 ${changed.join("+")}`, opCode);
    rescore(job);
    if (!opState.scorecard.allPassed) {
      if (!opState.slice.quality_flags.includes("MANUAL_EDIT_GUARDRAIL_FAIL")) {
        opState.slice.quality_flags.push("MANUAL_EDIT_GUARDRAIL_FAIL");
      }
    } else {
      opState.slice.quality_flags = opState.slice.quality_flags.filter(
        (f) => f !== "MANUAL_EDIT_GUARDRAIL_FAIL",
      );
    }
    persist(job);
    return {
      op_code: opCode,
      scorecard: opState.scorecard,
      quality_flags: opState.slice.quality_flags,
    };
  });

  app.post<{
    Params: { jobId: string; opCode: string };
    Body: {
      process_engineer: string;
      quality_engineer: string;
      clear_flags?: boolean;
      clear_flags_reason?: string;
    };
  }>("/api/v1/jobs/:jobId/operations/:opCode/signoff", async (req, reply) => {
    const job = jobs.get(req.params.jobId);
    if (!job) {
      return reply.code(404).send({ error: "JOB_NOT_FOUND" });
    }
    // Fastify already decodes path params; decoding again throws on a literal `%`.
    const opCode = req.params.opCode;
    const opState = job.operations.get(opCode);
    if (!opState) {
      return reply.code(404).send({ error: "OP_NOT_FOUND" });
    }
    if (exportingJobs.has(job.job_id)) {
      return reply.code(409).send({ error: "EXPORT_IN_PROGRESS", code: "EXPORT_IN_PROGRESS" });
    }
    const pe = (req.body.process_engineer || "").trim();
    const qe = (req.body.quality_engineer || "").trim();
    if (!pe || !qe) {
      return reply.code(400).send({ error: "BOTH_ENGINEER_SIGNATURES_REQUIRED" });
    }
    if (opState.generation?.state === "queued" || opState.generation?.state === "running") {
      return reply.code(409).send({ error: "GENERATION_IN_PROGRESS", code: "GENERATION_IN_PROGRESS" });
    }
    const clearReason = (req.body.clear_flags_reason ?? "").trim();
    if (req.body.clear_flags) {
      const hadFlags = opState.slice.ambiguity_flag || opState.slice.quality_flags.length > 0;
      if (hadFlags && !clearReason) {
        return reply.code(400).send({ error: "CLEAR_FLAGS_REASON_REQUIRED", code: "CLEAR_FLAGS_REASON_REQUIRED" });
      }
      opState.slice.ambiguity_flag = false;
      opState.slice.quality_flags = [];
      if (hadFlags) appendAudit(job, "quality_flags_cleared", qe, clearReason, opCode);
    }
    opState.signoff = {
      process_engineer: pe,
      quality_engineer: qe,
      signed_at: new Date().toISOString(),
    };
    appendAudit(job, "operation_signed", `${pe}/${qe}`, "双人签核", opCode);
    persist(job);
    return { op_code: opCode, signoff: opState.signoff };
  });

  app.post<{
    Params: { jobId: string; opCode: string };
    Body: { message?: unknown };
  }>("/api/v1/jobs/:jobId/operations/:opCode/chat", async (req, reply) => {
    const job = jobs.get(req.params.jobId);
    if (!job) {
      return reply.code(404).send({ error: "JOB_NOT_FOUND" });
    }
    // Fastify already decodes path params; decoding again throws on a literal `%`.
    const opCode = req.params.opCode;
    const opState = job.operations.get(opCode);
    if (!opState) {
      return reply.code(404).send({ error: "OP_NOT_FOUND" });
    }
    const message = typeof req.body.message === "string" ? req.body.message.trim() : "";
    if (!message) {
      return reply.code(400).send({ error: "INVALID_CHAT", code: "INVALID_CHAT", message: "message is required" });
    }
    let answer;
    try {
      answer = await agent.chat(
        stepContext(opState),
        opState.chat.map(({ role, text }) => ({ role, text })),
        message,
      );
    } catch (err) {
      if (err instanceof ContextBudgetExceededError) {
        return reply.code(422).send({ error: "CONTEXT_BUDGET_EXCEEDED", code: "CONTEXT_BUDGET_EXCEEDED", message: err.message });
      }
      if (err instanceof AgentReplyError) {
        return reply.code(502).send({ error: "AGENT_BAD_REPLY", code: "AGENT_BAD_REPLY", message: err.message });
      }
      console.error(err);
      return reply.code(502).send({ error: "AGENT_UNAVAILABLE", code: "AGENT_UNAVAILABLE", message: err instanceof Error ? err.message : String(err) });
    }
    const assistant = buildAssistantMessage(job, opState, opCode, answer);
    opState.chat.push({ role: "user", text: message, at: new Date().toISOString() }, assistant);
    persist(job);
    return assistant;
  });

  // 对话流：正文边生成边推送；修改稿和分数卡只在 done 事件里给出完整结果。
  app.post<{
    Params: { jobId: string; opCode: string };
    Body: { message?: unknown };
  }>("/api/v1/jobs/:jobId/operations/:opCode/chat/stream", async (req, reply) => {
    const job = jobs.get(req.params.jobId);
    if (!job) {
      return reply.code(404).send({ error: "JOB_NOT_FOUND" });
    }
    const opCode = req.params.opCode;
    const opState = job.operations.get(opCode);
    if (!opState) {
      return reply.code(404).send({ error: "OP_NOT_FOUND" });
    }
    const message = typeof req.body.message === "string" ? req.body.message.trim() : "";
    if (!message) {
      return reply.code(400).send({ error: "INVALID_CHAT", code: "INVALID_CHAT", message: "message is required" });
    }

    sseHead(req, reply);
    const controller = new AbortController();
    const onClose = () => controller.abort();
    reply.raw.on("close", onClose);
    try {
      const ctx = stepContext(opState);
      const history = opState.chat.map(({ role, text }) => ({ role, text }));
      let answer: ChatReply;
      if (agent.chatStream) {
        answer = await agent.chatStream(ctx, history, message, {
          onDelta: (delta) => sendEvent(reply, "delta", { text: delta }),
          signal: controller.signal,
        });
      } else {
        answer = await agent.chat(ctx, history, message);
        sendEvent(reply, "delta", { text: answer.reply });
      }
      // 客户端可能在首个 token 前就断开；此时不落库半截对话。
      if (controller.signal.aborted) return;
      const assistant = buildAssistantMessage(job, opState, opCode, answer);
      opState.chat.push({ role: "user", text: message, at: new Date().toISOString() }, assistant);
      persist(job);
      sendEvent(reply, "done", { message: assistant });
    } catch (err) {
      // 客户端主动断开时不必再回错误事件，半截回复也不写入会话记录。
      if (!controller.signal.aborted) {
        const code =
          err instanceof ContextBudgetExceededError
            ? "CONTEXT_BUDGET_EXCEEDED"
            : err instanceof AgentReplyError
              ? "AGENT_BAD_REPLY"
              : "AGENT_UNAVAILABLE";
        console.error(err);
        sendEvent(reply, "error", { code, message: err instanceof Error ? err.message : String(err) });
      }
    } finally {
      reply.raw.off("close", onClose);
      reply.raw.end();
    }
  });

  const appendAgentEvent = (turn: StoredAgentChatTurn, event: AgentSseEvent) => {
    if (event.event === "reasoning_delta") {
      const last = turn.parts.at(-1);
      if (last?.kind === "reasoning") {
        last.text = `${last.text}${event.data.text}`.slice(-4000);
        last.streaming = true;
      } else {
        turn.parts.push({ kind: "reasoning", text: event.data.text.slice(-4000), streaming: true });
      }
    } else if (event.event === "reasoning_end") {
      const last = [...turn.parts].reverse().find((part) => part.kind === "reasoning");
      if (last?.kind === "reasoning") {
        last.ms = event.data.ms;
        last.streaming = false;
      }
    } else if (event.event === "text_delta") {
      const last = turn.parts.at(-1);
      if (last?.kind === "text") last.text += event.data.text;
      else turn.parts.push({ kind: "text", text: event.data.text });
    } else if (event.event === "tool_start") {
      turn.parts.push({
        kind: "tool",
        id: event.data.id,
        name: event.data.name,
        label: event.data.label,
        args: event.data.args,
        state: "running",
      });
    } else if (event.event === "tool_end") {
      const tool = [...turn.parts].reverse().find((part) => part.kind === "tool" && part.id === event.data.id);
      if (tool?.kind === "tool") {
        tool.state = event.data.ok ? "done" : "error";
        tool.summary = event.data.summary;
        tool.data = event.data.data;
        tool.ms = event.data.ms;
      }
    } else if (event.event === "approval") {
      turn.parts.push({
        kind: "approval",
        id: event.data.id,
        action: event.data.action,
        op_code: event.data.op_code,
        summary: event.data.summary,
        payload: event.data.payload,
        state: "pending",
      });
    } else if (event.event === "error") {
      turn.parts.push({ kind: "text", text: `${event.data.code}: ${event.data.message}` });
    } else if (event.event === "run_end") {
      for (const part of turn.parts) {
        if (part.kind === "reasoning") part.streaming = false;
      }
    }
  };

  app.post<{
    Params: { jobId: string };
    Body: { op_codes?: unknown };
  }>("/api/v1/jobs/:jobId/highlight-suggestions", async (req, reply) => {
    const job = jobs.get(req.params.jobId);
    if (!job) return reply.code(404).send({ error: "JOB_NOT_FOUND", code: "JOB_NOT_FOUND" });
    const requested = req.body?.op_codes;
    if (requested !== undefined && (!Array.isArray(requested) || requested.some((code) => typeof code !== "string"))) {
      return reply.code(400).send({ error: "INVALID_OP_CODES", code: "INVALID_OP_CODES" });
    }
    const codes = requested === undefined
      ? [...job.operations.values()].filter((op) => op.slice.active_parts.length === 0).map((op) => op.slice.op_code)
      : [...new Set(requested as string[])];
    if (codes.length > 80) return reply.code(400).send({ error: "TOO_MANY_OP_CODES", code: "TOO_MANY_OP_CODES" });
    const proposals: AgentProposal[] = [];
    const failures: Array<{ op_code: string; code: string; message: string }> = [];
    const systemPrompt =
      "你是制造业 SOP 工艺助手。选择工序步骤实际操作的具体零件，不得选择外壳或盖板等包络件；调谐工序优先选择调谐螺杆、螺母或谐振柱。优先选择名称与工序步骤或检查中提到对象相符的候选零件；仅当文本明确要求时才包括其他候选。只根据提供的工序和已安装零件候选作出选择，不得猜测或改写物料。只输出严格 JSON：{\"part_codes\":[\"...\"],\"reason\":\"...\"}；选择 1 至 20 个候选编码。";
    const bodies = await loadEvalBodies(resolveJobEvalPath(job, dataRoot));
    const streaming = req.headers.accept?.includes("text/event-stream") ?? false;
    if (streaming) {
      sseHead(req, reply);
      reply.raw.flushHeaders?.();
    }
    const writeEvent = (event: string, data: unknown) => {
      if (streaming && !reply.raw.destroyed) {
        reply.raw.write(`event: ${event}\ndata: ${JSON.stringify(data)}\n\n`);
      }
    };
    const progress = (opCode: string, index: number, state: "running" | "done" | "failed" | "skipped") => {
      writeEvent("progress", { op_code: opCode, index: index + 1, total: codes.length, state });
    };
    let stopAfterModelError = false;

    for (const [index, opCode] of codes.entries()) {
      if (stopAfterModelError) {
        failures.push({
          op_code: opCode,
          code: "SKIPPED_AFTER_MODEL_ERROR",
          message: "前序模型调用发生认证、预算或服务错误，已停止后续建议",
        });
        progress(opCode, index, "skipped");
        continue;
      }
      progress(opCode, index, "running");
      const operation = job.operations.get(opCode);
      if (!operation) {
        failures.push({ op_code: opCode, code: "OP_NOT_FOUND", message: `未找到工序 ${opCode}` });
        progress(opCode, index, "failed");
        continue;
      }
      if (operation.slice.active_parts.length > 0) {
        failures.push({ op_code: opCode, code: "HIGHLIGHT_REQUIRES_PROCESS_ONLY", message: "该工序已有物料，不能设置无物料高亮" });
        progress(opCode, index, "failed");
        continue;
      }
      const pending = Object.values(job.agent_proposals ?? {}).some((proposal) =>
        proposal.op_code === opCode &&
        proposal.action === "highlight_parts" &&
        proposal.state === "pending",
      );
      const accepted = Object.values(job.agent_proposals ?? {}).some((proposal) =>
        proposal.op_code === opCode &&
        proposal.action === "highlight_parts" &&
        proposal.state === "accepted",
      );
      if (pending || (requested === undefined && (accepted || operation.highlight_parts?.length))) {
        progress(opCode, index, "skipped");
        continue;
      }
      try {
        if (!bodies) throw Object.assign(new Error("该作业没有 SolidCraft 解析结果"), { code: "SOLIDCRAFT_EVAL_UNAVAILABLE" });
        const candidatesByCode = new Map(highlightCandidates(job, opCode, bodies, Number.POSITIVE_INFINITY)
          .map((part) => [part.part_code, part]));
        const operationText = operationHighlightText(operation);
        const candidateRows = rankHighlightCandidatesForOperation(
          listHighlightCandidates(job, opCode, bodies, Number.POSITIVE_INFINITY).filter((part) => !part.envelope),
          operationText,
        ).slice(0, 80);
        const candidates = candidateRows
          .map(({ part_code }) => candidatesByCode.get(part_code))
          .filter((part): part is NonNullable<typeof part> => Boolean(part));
        if (!candidates.length) {
          throw Object.assign(new Error("本工序没有可用的已安装实体候选"), { code: "NO_INSTALLED_CANDIDATES" });
        }
        const routing = operation.routing;
        const candidateList = JSON.stringify(candidateRows.map(({ part_code, bom_name, named_in_operation }) => ({
          part_code,
          bom_name: bom_name.slice(0, 24),
          named_in_operation,
        })));
        let maxItems = 12;
        let maxChars = 160;
        const buildPrompt = () => {
          const list = (values: string[] | undefined) =>
            (values ?? []).slice(0, maxItems).map((value) => value.slice(0, maxChars)).join("\n");
          return [
            `工序：${(operation.op_name ?? operation.slice.sheet_name).slice(0, 120)}`,
            `工序号：${opCode}`,
            `工艺标准：${(routing?.std ?? "").slice(0, 200)}`,
            `工艺步骤：${list(operation.routing_steps)}`,
            `互检要求：${list(routing?.mutual_checks)}`,
            `自检要求：${list(routing?.self_checks)}`,
            `工艺参数：${list(routing?.params)}`,
            `备注：${list(routing?.notes)}`,
            `可选的已安装零件（编码、名称）：${candidateList}`,
          ].join("\n");
        };
        let prompt = buildPrompt();
        while (estimatePromptTokenCount(systemPrompt + prompt) >= 6000 && (maxChars > 32 || maxItems > 1)) {
          if (maxChars > 32) maxChars = Math.max(32, Math.floor(maxChars / 2));
          else maxItems -= 1;
          prompt = buildPrompt();
        }
        if (estimatePromptTokenCount(systemPrompt + prompt) >= 6000) {
          throw Object.assign(new Error("高亮建议提示超过 6000 token 上限"), { code: "CONTEXT_BUDGET_EXCEEDED" });
        }
        const scratchDir = path.join(dataRoot, "agent-runs", job.job_id, "highlight-suggestions");
        const generateAnswer = async (): Promise<string> => {
          if (options.highlightSuggestionRunner) {
            return options.highlightSuggestionRunner(systemPrompt, prompt, opCode);
          }
          fs.mkdirSync(scratchDir, { recursive: true });
          const models = await resolveTaskModels("step_chat");
          const attempts = models.length ? models : [undefined];
          let lastError: unknown;
          for (const candidate of attempts) {
            try {
              const promptOptions = candidate ? {
                model: candidate.model,
                modelRuntime: candidate.runtime,
                ...(candidate.thinkingLevel ? { thinkingLevel: candidate.thinkingLevel } : {}),
              } : {};
              return await promptNonEmpty(() => {
                return promptOnce(systemPrompt, prompt, scratchDir, {
                  ...promptOptions,
                });
              });
            } catch (error) {
              lastError = error;
            }
          }
          throw lastError ?? new Error("没有可用的 step_chat 模型");
        };
        const parseAnswer = (answer: string) => {
          try {
            return z.object({
              part_codes: z.array(z.string().trim().min(1)).min(1).max(20),
              reason: z.string().trim().min(1).max(500),
            }).strict().safeParse(extractJsonObject(answer));
          } catch {
            return { success: false as const };
          }
        };
        let answer = await generateAnswer();
        let parsed = parseAnswer(answer);
        if (!parsed.success) {
          answer = await generateAnswer();
          parsed = parseAnswer(answer);
        }
        if (!parsed.success) throw Object.assign(new Error("模型输出不符合高亮建议 JSON 格式"), { code: "INVALID_SUGGESTION_JSON" });
        const candidateCodes = new Set(candidates.map((part) => part.part_code));
        if (parsed.data.part_codes.some((code) => !candidateCodes.has(code))) {
          throw Object.assign(new Error("模型选择了候选列表之外的零件"), { code: "INVALID_HIGHLIGHT_PARTS" });
        }
        const groundedCodes = groundHighlightPartCodesForOperation(
          candidateRows,
          operationText,
          parsed.data.part_codes,
        );
        const selection = resolveHighlightParts(job, opCode, groundedCodes, bodies);
        if (!selection.ok) throw Object.assign(new Error(selection.message), { code: selection.code });
        const filtered = groundedCodes.length !== parsed.data.part_codes.length ||
          groundedCodes.some((code, index) => code !== parsed.data.part_codes[index]);
        const reason = filtered
          ? `${parsed.data.reason}（已按工序步骤和检查内容过滤，仅保留点名零件）`.slice(0, 500)
          : parsed.data.reason;
        const proxyBodies = resolveSupportingBodyProxies(
          bodies,
          operation.slice.historical_occurrences,
          selection.parts,
          envelopeOccurrenceNames(job, opCode, bodies),
        );
        const proposal: AgentProposal = {
          id: randomUUID(),
          action: "highlight_parts",
          op_code: opCode,
          payload: {
            parts: selection.parts,
            reason,
            proxy_count: new Set(proxyBodies.map(({ body }) => body)).size,
          },
          summary: `${opCode}：建议高亮 ${selection.parts.length} 个零件`,
          state: "pending",
          at: new Date().toISOString(),
        };
        job.agent_proposals ??= {};
        job.agent_proposals[proposal.id] = proposal;
        persist(job);
        proposals.push(proposal);
        progress(opCode, index, "done");
      } catch (error) {
        const errorCode = (error as { code?: string }).code ?? "HIGHLIGHT_SUGGESTION_FAILED";
        const errorMessage = error instanceof Error ? error.message : String(error);
        failures.push({
          op_code: opCode,
          code: errorCode,
          message: errorMessage.slice(0, 300),
        });
        progress(opCode, index, "failed");
        if (
          errorCode === "CONTEXT_BUDGET_EXCEEDED" ||
          /^Pi assistant error:/iu.test(errorMessage) ||
          /(?:\b401\b|\b402\b|\b403\b|\b429\b|budget|unauthori[sz]ed|authentication|api key|credential|provider|model unavailable)/iu.test(errorMessage)
        ) {
          stopAfterModelError = true;
        }
      }
    }
    const result = { proposals, failures };
    if (streaming) {
      writeEvent("result", result);
      reply.raw.end();
      return reply;
    }
    return result;
  });

  app.post<{
    Params: { jobId: string };
    Body: { message?: unknown; op_code?: unknown; after_item_id?: unknown };
  }>("/api/v1/jobs/:jobId/agent/stream", async (req, reply) => {
    const job = jobs.get(req.params.jobId);
    if (!job) return reply.code(404).send({ error: "JOB_NOT_FOUND", code: "JOB_NOT_FOUND" });
    const message = typeof req.body?.message === "string" ? req.body.message.trim() : "";
    const opCode = typeof req.body?.op_code === "string" ? req.body.op_code.trim() || undefined : undefined;
    const afterItemId = typeof req.body?.after_item_id === "string" ? req.body.after_item_id.slice(0, 120) : undefined;
    if (!message) {
      return reply.code(400).send({ error: "INVALID_AGENT_MESSAGE", code: "INVALID_AGENT_MESSAGE", message: "message is required" });
    }
    try {
      buildAgentPrompt(job, message, opCode);
    } catch (error) {
      if ((error as { code?: string }).code === "CONTEXT_BUDGET_EXCEEDED") {
        return reply.code(422).send({
          error: "CONTEXT_BUDGET_EXCEEDED",
          code: "CONTEXT_BUDGET_EXCEEDED",
          message: error instanceof Error ? error.message : String(error),
        });
      }
      throw error;
    }

    sseHead(req, reply);
    const controller = new AbortController();
    const onClose = () => controller.abort();
    const keepAlive = setInterval(() => {
      if (!reply.raw.writableEnded && !reply.raw.destroyed) reply.raw.write(": ping\n\n");
    }, 15000);
    reply.raw.on("close", onClose);
    const userTurn: StoredAgentChatTurn = {
      id: randomUUID(),
      role: "user",
      parts: [{ kind: "text", text: message }],
      at: new Date().toISOString(),
      ...(afterItemId ? { after_item_id: afterItemId } : {}),
    };
    const assistantTurn: StoredAgentChatTurn = {
      id: randomUUID(),
      role: "assistant",
      parts: [],
      at: new Date().toISOString(),
      ...(afterItemId ? { after_item_id: afterItemId } : {}),
    };
    try {
      // runAgentTurn builds its prompt from the preceding history before these turns are appended.
      const run = (options.agentRunner ?? runAgentTurn)({
        job,
        message,
        opCode,
        scratchDir: path.join(dataRoot, "agent-runs", job.job_id),
        resolveModels: () => resolveTaskModels("step_chat"),
        loadBodies: () => loadEvalBodies(resolveJobEvalPath(job, dataRoot)),
        persist,
        signal: controller.signal,
        onEvent: (event) => {
          if (controller.signal.aborted || reply.raw.destroyed) return;
          appendAgentEvent(assistantTurn, event);
          sendEvent(reply, event.event, event.data);
        },
      });
      job.agent_chat ??= [];
      job.agent_chat.push(userTurn, assistantTurn);
      await run;
    } catch (error) {
      if (!controller.signal.aborted) {
        const code = (error as { code?: string }).code === "CONTEXT_BUDGET_EXCEEDED"
          ? "CONTEXT_BUDGET_EXCEEDED"
          : "AGENT_UNAVAILABLE";
        const event: AgentSseEvent = {
          event: "error",
          data: { code, message: error instanceof Error ? error.message : String(error) },
        };
        appendAgentEvent(assistantTurn, event);
        sendEvent(reply, event.event, event.data);
      }
    } finally {
      clearInterval(keepAlive);
      reply.raw.off("close", onClose);
      if (controller.signal.aborted) {
        for (const part of assistantTurn.parts) {
          if (part.kind === "reasoning") part.streaming = false;
          if (part.kind === "tool" && part.state === "running") {
            part.state = "error";
            part.summary = "已停止";
          }
        }
      }
      for (const part of assistantTurn.parts) {
        if (part.kind === "reasoning") part.text = part.text.slice(-4000);
      }
      if (job.agent_chat?.includes(assistantTurn)) persist(job);
      if (!reply.raw.writableEnded && !reply.raw.destroyed) reply.raw.end();
    }
  });

  const updateStoredApprovalPart = (job: StoredJobState, proposal: AgentProposal) => {
    for (const turn of job.agent_chat ?? []) {
      for (const part of turn.parts) {
        if (part.kind === "approval" && part.id === proposal.id) part.state = proposal.state;
      }
    }
  };

  app.post<{ Params: { jobId: string; id: string } }>(
    "/api/v1/jobs/:jobId/agent/proposals/:id/accept",
    async (req, reply) => {
      const job = jobs.get(req.params.jobId);
      if (!job) return reply.code(404).send({ error: "JOB_NOT_FOUND", code: "JOB_NOT_FOUND" });
      const proposal = job.agent_proposals?.[req.params.id];
      if (!proposal) return reply.code(404).send({ error: "PROPOSAL_NOT_FOUND", code: "PROPOSAL_NOT_FOUND" });
      if (proposal.state !== "pending") {
        return reply.code(409).send({ error: "PROPOSAL_NOT_PENDING", code: "PROPOSAL_NOT_PENDING" });
      }
      const op = job.operations.get(proposal.op_code);
      if (!op) return reply.code(404).send({ error: "OP_NOT_FOUND", code: "OP_NOT_FOUND" });
      if (exportingJobs.has(job.job_id)) {
        return reply.code(409).send({ error: "EXPORT_IN_PROGRESS", code: "EXPORT_IN_PROGRESS" });
      }
      if (proposal.action === "revise_instructions") {
        if (
          proposal.base_instructions_sha256 &&
          createHash("sha256").update(op.candidate.instructions_text).digest("hex") !== proposal.base_instructions_sha256
        ) {
          return reply.code(409).send({ error: "PROPOSAL_STALE", code: "PROPOSAL_STALE" });
        }
        const nextText = proposal.payload.instructions_text;
        if (typeof nextText !== "string") return reply.code(422).send({ error: "INVALID_PROPOSAL", code: "INVALID_PROPOSAL" });
        op.candidate.instructions_text = nextText;
        op.author = "engineer";
        if (op.generation?.state === "failed" && nextText.trim()) op.generation = { state: "skipped" };
        op.signoff = undefined;
        appendAudit(job, "operation_edited", "engineer", "采纳 Agent 作业指导修订", proposal.op_code, {
          agent_proposal_id: proposal.id,
        });
        rescore(job);
        if (!op.scorecard.allPassed) {
          if (!op.slice.quality_flags.includes("MANUAL_EDIT_GUARDRAIL_FAIL")) {
            op.slice.quality_flags.push("MANUAL_EDIT_GUARDRAIL_FAIL");
          }
        } else {
          op.slice.quality_flags = op.slice.quality_flags.filter((flag) => flag !== "MANUAL_EDIT_GUARDRAIL_FAIL");
        }
        proposal.state = "accepted";
        updateStoredApprovalPart(job, proposal);
        persist(job);
        return { proposal, scorecard: op.scorecard, quality_flags: op.slice.quality_flags };
      }
      if (proposal.action === "highlight_parts") {
        if (!job.view_plan) {
          return reply.code(422).send({ error: "VIEW_PLAN_UNAVAILABLE", code: "VIEW_PLAN_UNAVAILABLE" });
        }
        const bodies = await loadEvalBodies(resolveJobEvalPath(job, dataRoot));
        if (!bodies) {
          return reply.code(422).send({ error: "SOLIDCRAFT_EVAL_UNAVAILABLE", code: "SOLIDCRAFT_EVAL_UNAVAILABLE" });
        }
        const submittedParts = proposal.payload.parts;
        const codes = Array.isArray(submittedParts)
          ? submittedParts.map((part) =>
              part && typeof part === "object" ? (part as { part_code?: unknown }).part_code : undefined,
            )
          : submittedParts;
        const selection = resolveHighlightParts(job, proposal.op_code, codes, bodies);
        if (!selection.ok) {
          return reply.code(422).send({ error: selection.code, code: selection.code, message: selection.message });
        }
        const envelopeBodies = envelopeOccurrenceNames(job, proposal.op_code, bodies);
        const provisionalView = planOperationView(
          bodies,
          op.slice,
          job.view_plan.size,
          selection.parts,
          "positive-z",
          false,
          envelopeBodies,
        );
        if (selection.parts.some((part) => part.occurrences.length > 0) && !provisionalView.highlight.length) {
          return reply.code(422).send({ error: "HIGHLIGHT_VIEW_EMPTY", code: "HIGHLIGHT_VIEW_EMPTY" });
        }
        const emptyScores = { positiveZ: 0, negativeZ: 0, positiveX: 0, negativeX: 0, positiveY: 0, negativeY: 0 };
        let measurement: Awaited<ReturnType<typeof measureProcessViewDirection>> = {
          scores: emptyScores,
          cutawayByDirection: {
            "positive-z": [], "negative-z": [], "positive-x": [],
            "negative-x": [], "positive-y": [], "negative-y": [],
          },
          firstHits: {
            "positive-z": [], "negative-z": [], "positive-x": [],
            "negative-x": [], "positive-y": [], "negative-y": [],
          },
        };
        let probed = false;
        if (ingestCfg && fs.existsSync(job.view_plan.stp_path) && fs.existsSync(ingestCfg.solidcraftBin)) {
          probed = true;
          try {
            measurement = await (options.processViewDirectionMeasurer ?? measureProcessViewDirection)(
              ingestCfg.solidcraftBin,
              job.view_plan.stp_path,
              job.view_plan.body_names,
              bodies,
              provisionalView,
              selection.parts,
              envelopeBodies,
              job.view_plan.size,
            );
          } catch (error) {
            if (proposal.state !== "pending") {
              return reply.code(409).send({ error: "PROPOSAL_NOT_PENDING", code: "PROPOSAL_NOT_PENDING" });
            }
            console.error(`Failed to probe process-only highlight visibility for ${proposal.op_code}:`, error);
            return reply.code(503).send({
              error: "VIEW_DIRECTION_UNAVAILABLE",
              code: "VIEW_DIRECTION_UNAVAILABLE",
              message: "无法判断工位高亮的可见方向，请重试",
            });
          }
        }
        if (proposal.state !== "pending") {
          return reply.code(409).send({ error: "PROPOSAL_NOT_PENDING", code: "PROPOSAL_NOT_PENDING" });
        }
        const directionScores = measurement.scores;
        const direction = chooseProcessViewDirection(directionScores, measurement.cutawayByDirection);
        const cutaway = direction === "iso" ? [] : measurement.cutawayByDirection?.[direction] ?? [];
        if (probed && directionScores.positiveZ === 0 && directionScores.negativeZ === 0) {
          console.warn(
            `Process-only view first-hit samples for ${proposal.op_code}: ` +
            JSON.stringify(Object.fromEntries(Object.entries(measurement.firstHits).map(([key, hits]) => [key, hits.slice(0, 5)]))),
          );
        }
        const view = planOperationView(
          bodies,
          op.slice,
          job.view_plan.size,
          selection.parts,
          direction,
          true,
          envelopeBodies,
          cutaway,
        );
        if (!view.callouts.length) {
          return reply.code(422).send({ error: "HIGHLIGHT_VIEW_EMPTY", code: "HIGHLIGHT_VIEW_EMPTY" });
        }
        console.info(
          `Process-only view direction for ${proposal.op_code}: ${direction} ` +
          `(+Z ${directionScores.positiveZ}, -Z ${directionScores.negativeZ}, ` +
          `+X ${directionScores.positiveX}, -X ${directionScores.negativeX}, ` +
          `+Y ${directionScores.positiveY}, -Y ${directionScores.negativeY})`,
        );
        op.highlight_parts = selection.parts;
        proposal.payload = {
          ...proposal.payload,
          parts: selection.parts,
          proxy_count: view.proxy_bodies?.length ?? 0,
          view_direction: direction,
          view_direction_scores: directionScores,
          view_cutaway: cutaway,
        };
        op.candidate.callouts = view.callouts;
        op.candidate.active_bboxes_px = view.active_bboxes_px;
        op.signoff = undefined;
        job.view_plan = {
          ...job.view_plan,
          views: { ...job.view_plan.views, [proposal.op_code]: view },
        };
        const previousPng = job.view_pngs[proposal.op_code];
        delete job.view_pngs[proposal.op_code];
        job.views = new Map(job.views ?? []);
        job.views.delete(proposal.op_code);
        rescore(job);
        proposal.state = "accepted";
        updateStoredApprovalPart(job, proposal);
        appendAudit(job, "highlight_parts_accepted", "engineer", "采纳无物料工位实体高亮", proposal.op_code, {
          agent_proposal_id: proposal.id,
          part_codes: selection.parts.map((part) => part.part_code),
          view_direction: direction,
          view_direction_scores: directionScores,
          view_cutaway: cutaway,
        });
        persist(job);
        const previousPngs = previousPng ? new Map([[proposal.op_code, previousPng]]) : new Map<string, string>();
        const renders = startViewRenders(job, job.view_plan, [proposal.op_code], previousPngs);
        return { proposal, operation: op, scorecard: op.scorecard, render_pending: renders.has(proposal.op_code) };
      }
      if (op.generation?.state === "queued" || op.generation?.state === "running") {
        return reply.code(409).send({ error: "GENERATION_IN_PROGRESS", code: "GENERATION_IN_PROGRESS" });
      }
      proposal.state = "accepted";
      updateStoredApprovalPart(job, proposal);
      const retrySnapshot = generationInputSnapshot(op);
      op.generation = { state: "queued" };
      persist(job);
      await generateOperation(job, proposal.op_code, retrySnapshot);
      return { proposal, operation: job.operations.get(proposal.op_code) };
    },
  );

  app.post<{ Params: { jobId: string; id: string } }>(
    "/api/v1/jobs/:jobId/agent/proposals/:id/reject",
    async (req, reply) => {
      const job = jobs.get(req.params.jobId);
      if (!job) return reply.code(404).send({ error: "JOB_NOT_FOUND", code: "JOB_NOT_FOUND" });
      const proposal = job.agent_proposals?.[req.params.id];
      if (!proposal) return reply.code(404).send({ error: "PROPOSAL_NOT_FOUND", code: "PROPOSAL_NOT_FOUND" });
      if (proposal.state !== "pending") {
        return reply.code(409).send({ error: "PROPOSAL_NOT_PENDING", code: "PROPOSAL_NOT_PENDING" });
      }
      proposal.state = "rejected";
      updateStoredApprovalPart(job, proposal);
      persist(job);
      return { proposal };
    },
  );

  // Hard Ratchet #11 / R8_RELEASE_GATE: Block export with HTTP 409 when any flag or ★ sign-off is pending
  app.post<{ Params: { jobId: string } }>("/api/v1/jobs/:jobId/export", async (req, reply) => {
    const job = jobs.get(req.params.jobId);
    if (!job) {
      return reply.code(404).send({ error: "JOB_NOT_FOUND" });
    }
    const blockers = computeReleaseBlockers(job);
    if (blockers.length > 0) {
      return reply.code(409).send({
        code: "RELEASE_GATE_LOCKED",
        message: "Cannot export controlled SOP package while quality flags or ★ sign-offs remain open",
        blockers,
      });
    }
    if (exportingJobs.has(job.job_id)) {
      return reply.code(409).send({ error: "EXPORT_IN_PROGRESS", code: "EXPORT_IN_PROGRESS" });
    }
    exportingJobs.add(job.job_id);
    try {
      const xlsxFilename = `${job.product_code}_SOP_${job.bom_version}.xlsx`;
      if (ingestCfg) {
        const outPath = path.join(ingestCfg.workDir, "exports", job.job_id, xlsxFilename);
        const operationSnapshots = Array.from(job.operations.values()).map((st) => ({
          op_code: st.slice.op_code,
          sheet_name: st.slice.sheet_name,
          op_name: st.op_name ?? st.slice.sheet_name,
          is_critical_star: st.slice.is_critical_star,
          active_parts: structuredClone(st.slice.active_parts),
          routing: st.routing ? structuredClone(st.routing) : undefined,
          instructions_text: st.candidate.instructions_text,
          callouts: structuredClone(st.candidate.callouts),
          signoff: st.signoff ? structuredClone(st.signoff) : undefined,
          slice_sha256: st.slice.slice_sha256,
          quality_flags: [...st.slice.quality_flags],
          ambiguity_flag: st.slice.ambiguity_flag,
        }));
        const viewPngs = new Map(
          await Promise.all(
            [...(job.views ?? [])].map(async ([opCode, render]) => {
              try {
                const png = await render;
                return [opCode, fs.existsSync(png) ? png : undefined] as const;
              } catch {
                return [opCode, undefined] as const;
              }
            }),
          ),
        );
        const plannedViewCodes = Object.keys(job.view_plan?.views ?? {});
        const retryCodes = plannedViewCodes.filter((opCode) => !viewPngs.get(opCode));
        if (retryCodes.length && job.view_plan) {
          const retryRenders = startViewRenders(job, job.view_plan, retryCodes);
          const retryPngs = await Promise.all(
            retryCodes.map(async (opCode) => {
              const render = retryRenders.get(opCode) ?? job.views?.get(opCode);
              if (!render) return [opCode, undefined] as const;
              try {
                const png = await render;
                return [opCode, fs.existsSync(png) ? png : undefined] as const;
              } catch {
                return [opCode, undefined] as const;
              }
            }),
          );
          for (const [opCode, png] of retryPngs) {
            viewPngs.set(opCode, png);
          }
          const failedCodes = retryCodes.filter((opCode) => !viewPngs.get(opCode));
          if (failedCodes.length) {
            return reply.code(409).send({ error: "VIEW_RENDER_FAILED", op_codes: failedCodes });
          }
        }
        await exportWorkbook(
          ingestCfg,
          {
            product_code: job.product_code,
            bom_version: job.bom_version,
            backdrop_png: job.backdrop_png,
            canvas: BACKDROP_SIZE_PX,
            operations: operationSnapshots.map((st) => ({
              op_code: st.op_code,
              sheet_name: st.sheet_name,
              op_name: st.op_name,
              is_critical_star: st.is_critical_star,
              active_parts: st.active_parts,
              routing: st.routing,
              instructions_text: st.instructions_text,
              callouts: st.callouts,
              view_png: viewPngs.get(st.op_code),
              signoff: st.signoff,
            })),
          },
          outPath,
        );
        job.xlsx_path = outPath;
        const sha256 = createHash("sha256").update(fs.readFileSync(outPath)).digest("hex");
        const releasedAt = new Date().toISOString();
        const manifest = {
          job_id: job.job_id,
          product_code: job.product_code,
          bom_version: job.bom_version,
          ecn_code: job.ecn_code,
          xlsx_filename: xlsxFilename,
          sha256,
          released_at: releasedAt,
          operations: operationSnapshots.map((op) => ({
            op_code: op.op_code,
            slice_sha256: op.slice_sha256,
            signoff: op.signoff,
            quality_flags: op.quality_flags,
            ambiguity_flag: op.ambiguity_flag,
          })),
        };
        fs.writeFileSync(`${outPath}.manifest.json`, JSON.stringify(manifest, null, 2));
        appendAudit(job, "job_exported", "local_user", `导出 ${xlsxFilename}`, undefined, { sha256 });
        persist(job);
        return {
          status: "released",
          job_id: job.job_id,
          xlsx_filename: xlsxFilename,
          sha256,
          released_at: releasedAt,
          download_url: job.xlsx_path ? `/api/v1/jobs/${encodeURIComponent(job.job_id)}/download` : undefined,
        };
      }
      return {
        status: "released",
        job_id: job.job_id,
        xlsx_filename: xlsxFilename,
        download_url: job.xlsx_path ? `/api/v1/jobs/${encodeURIComponent(job.job_id)}/download` : undefined,
      };
    } finally {
      exportingJobs.delete(job.job_id);
    }
  });

  app.get<{ Params: { jobId: string } }>("/api/v1/jobs/:jobId/download", async (req, reply) => {
    const job = jobs.get(req.params.jobId);
    if (!job?.xlsx_path) {
      return reply.code(404).send({ error: "EXPORT_NOT_FOUND" });
    }
    const filename = path.basename(job.xlsx_path);
    return reply
      .header("content-disposition", `attachment; filename*=UTF-8''${encodeURIComponent(filename)}`)
      .type(XLSX_MIME)
      .send(fs.createReadStream(job.xlsx_path));
  });

  return app;
}
