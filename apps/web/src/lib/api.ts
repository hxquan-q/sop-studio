/**
 * Typed client for the orchestrator's `/api/v1` surface. Every shape here mirrors
 * services/orchestrator/src/server.ts and guardrails.ts; nothing is recomputed locally, so the
 * release gate the review view shows is the one the server enforces.
 */
import type { RuntimeEndpoint } from "./transport";

export type MaterialTier = "exact" | "gb_fastener" | "pinyin_semantic" | "virtual_consumable";
export type ConstraintKind = "mate" | "align" | "insert" | "thread_mate" | "containment";
export type RenderChannel = "cad_3d" | "hybrid_port_diagram" | "asset_photo_qa";

export interface PartNode {
  part_code: string;
  bom_name: string;
  step_product_name: string | null;
  material_tier: MaterialTier;
  bom_qty: number;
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
  promptHistory: string[];
}

export interface JobDetail {
  job_id: string;
  product_code: string;
  bom_version: string;
  blockers: string[];
  operations: StoredOperationState[];
}

export interface CreateJobRequest {
  job_id: string;
  product_code: string;
  bom_version: string;
  ecn_code?: string;
  operations: OperationSlice[];
}

export interface ReleasePackage {
  status: "released";
  job_id: string;
  xlsx_filename: string;
  pdf_filename: string;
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
  ) {
    super(`${status} ${code}`);
    this.name = "ApiError";
  }
}

export interface ApiClient {
  readonly endpoint: RuntimeEndpoint;
  createJob(req: CreateJobRequest): Promise<{ job_id: string; operation_count: number }>;
  getJob(jobId: string): Promise<JobDetail>;
  patchOperation(
    jobId: string,
    opCode: string,
    patch: { instructions_text?: string; callouts?: CalloutPlacementDto[] },
  ): Promise<{ op_code: string; scorecard: GuardrailScorecard; quality_flags: string[] }>;
  signoff(
    jobId: string,
    opCode: string,
    body: { process_engineer: string; quality_engineer: string; clear_flags?: boolean },
  ): Promise<{ op_code: string; signoff: EngineerSignoff }>;
  exportJob(jobId: string): Promise<ReleasePackage>;
}

interface ErrorBody {
  error?: string;
  code?: string;
  message?: string;
  blockers?: string[];
}

export function createApiClient(endpoint: RuntimeEndpoint, fetchImpl?: typeof fetch): ApiClient {
  const doFetch = fetchImpl ?? fetch;

  async function call<T>(path: string, init: RequestInit = {}): Promise<T> {
    const res = await doFetch(`${endpoint.httpBaseUrl}${path}`, {
      ...init,
      headers: {
        "content-type": "application/json",
        ...endpoint.headers,
        ...(init.headers ?? {}),
      },
    });
    // Every route replies 200 with JSON (or 4xx/5xx with a JSON error body); a
    // malformed or empty body is a real failure and must not be masked as `{}`.
    const body: unknown = await res.json();
    if (!res.ok) {
      const err = body as ErrorBody;
      throw new ApiError(
        res.status,
        err.code ?? err.error ?? `HTTP_${res.status}`,
        err.blockers ?? [],
      );
    }
    return body as T;
  }

  const opPath = (jobId: string, opCode: string) =>
    `/jobs/${encodeURIComponent(jobId)}/operations/${encodeURIComponent(opCode)}`;

  return {
    endpoint,
    createJob: (req) => call("/jobs", { method: "POST", body: JSON.stringify(req) }),
    getJob: (jobId) => call(`/jobs/${encodeURIComponent(jobId)}`),
    patchOperation: (jobId, opCode, patch) =>
      call(opPath(jobId, opCode), { method: "PATCH", body: JSON.stringify(patch) }),
    signoff: (jobId, opCode, body) =>
      call(`${opPath(jobId, opCode)}/signoff`, { method: "POST", body: JSON.stringify(body) }),
    exportJob: (jobId) =>
      call(`/jobs/${encodeURIComponent(jobId)}/export`, { method: "POST", body: "{}" }),
  };
}
