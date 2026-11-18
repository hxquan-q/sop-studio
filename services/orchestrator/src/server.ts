import Fastify, { type FastifyInstance } from "fastify";
import websocket from "@fastify/websocket";
import {
  SOPStepPostGuardrail,
  type CalloutPlacementDto,
  type CandidateStepOutput,
  type GuardrailScorecard,
  type OperationSliceDto,
} from "./guardrails";

export interface EngineerSignoff {
  process_engineer?: string;
  quality_engineer?: string;
  signed_at: string;
}

export interface StoredOperationState {
  slice: OperationSliceDto;
  candidate: CandidateStepOutput;
  scorecard: GuardrailScorecard;
  signoff?: EngineerSignoff;
  promptHistory: string[];
}

export interface StoredJobState {
  job_id: string;
  product_code: string;
  bom_version: string;
  ecn_code?: string;
  operations: Map<string, StoredOperationState>;
}

export interface ServerBuildOptions {
  authToken?: string;
}

function synthesizeDefaultCandidate(slice: OperationSliceDto): CandidateStepOutput {
  const partClauses = slice.active_parts.map(
    (p) => `${p.bom_name} (${p.part_code}) × ${p.bom_qty} ${p.unit}`,
  );
  const constraintClauses = slice.authorized_constraints.map((c) => {
    const bits = [c.driver_bit, c.torque_spec].filter(Boolean).join(" ");
    return bits ? `按 ${bits} 受控锁紧` : "";
  });
  const extraSolder =
    slice.sheet_name.includes("焊接") || slice.sheet_name.includes("烙铁")
      ? "烙铁温度 430±20 ℃ 焊接 3–5 s 并干冰清洁。"
      : "";
  const instructions = [
    slice.jig_codes.length > 0 ? `使用工装 ${slice.jig_codes.join(", ")} 定位，` : "",
    partClauses.length > 0 ? `领用并装配 ${partClauses.join("；")}，` : `执行工序 ${slice.sheet_name}，`,
    constraintClauses.filter(Boolean).join("，"),
    extraSolder,
  ]
    .filter(Boolean)
    .join("");

  const callouts: CalloutPlacementDto[] = slice.active_parts.slice(0, 6).map((p, idx) => ({
    id: `callout_${idx + 1}`,
    label: `${p.bom_name.slice(0, 10)}×${p.bom_qty}`,
    anchor_px: [360, 140 + idx * 70],
    box_rect_px: [24, 122 + idx * 70, 176, 158 + idx * 70],
    visible: true,
  }));

  return {
    instructions_text: instructions,
    callouts,
    active_bboxes_px: [[320, 110, 680, 560]],
    has_section_cut: false,
    vlm_clarity_passed: true,
  };
}

export function computeReleaseBlockers(job: StoredJobState): string[] {
  const blockers: string[] = [];
  for (const [opCode, st] of job.operations.entries()) {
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

export async function buildOrchestratorServer(
  options: ServerBuildOptions = {},
): Promise<FastifyInstance> {
  const app = Fastify({ logger: false });
  await app.register(websocket);

  const jobs = new Map<string, StoredJobState>();
  const guardrail = new SOPStepPostGuardrail();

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
    // Re-importing an existing job_id would silently replace its manual instructions and
    // sign-offs, and duplicate op_codes would silently drop all but the last slice.
    if (jobs.has(job_id)) {
      return reply.code(409).send({ error: "JOB_EXISTS", code: "JOB_EXISTS" });
    }
    const opMap = new Map<string, StoredOperationState>();
    for (const slice of operations) {
      if (opMap.has(slice.op_code)) {
        return reply
          .code(422)
          .send({ error: "DUPLICATE_OP_CODE", code: "DUPLICATE_OP_CODE", op_code: slice.op_code });
      }
      const candidate = synthesizeDefaultCandidate(slice);
      const scorecard = guardrail.evaluate(slice, candidate);
      opMap.set(slice.op_code, {
        slice: structuredClone(slice),
        candidate,
        scorecard,
        promptHistory: [],
      });
    }
    jobs.set(job_id, {
      job_id,
      product_code,
      bom_version,
      ecn_code,
      operations: opMap,
    });
    return { job_id, operation_count: opMap.size };
  });

  app.get<{ Params: { jobId: string } }>("/api/v1/jobs/:jobId", async (req, reply) => {
    const job = jobs.get(req.params.jobId);
    if (!job) {
      return reply.code(404).send({ error: "JOB_NOT_FOUND" });
    }
    return {
      job_id: job.job_id,
      product_code: job.product_code,
      bom_version: job.bom_version,
      blockers: computeReleaseBlockers(job),
      operations: Array.from(job.operations.values()),
    };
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
    // Any content change invalidates the sign-off: a signature must not predate the
    // text and callouts it was given for.
    if (typeof req.body.instructions_text === "string") {
      opState.candidate.instructions_text = req.body.instructions_text;
      opState.signoff = undefined;
    }
    if (Array.isArray(req.body.callouts)) {
      opState.candidate.callouts = req.body.callouts;
      opState.signoff = undefined;
    }
    opState.scorecard = guardrail.evaluate(opState.slice, opState.candidate);
    if (!opState.scorecard.allPassed) {
      if (!opState.slice.quality_flags.includes("MANUAL_EDIT_GUARDRAIL_FAIL")) {
        opState.slice.quality_flags.push("MANUAL_EDIT_GUARDRAIL_FAIL");
      }
    } else {
      opState.slice.quality_flags = opState.slice.quality_flags.filter(
        (f) => f !== "MANUAL_EDIT_GUARDRAIL_FAIL",
      );
    }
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
    const pe = (req.body.process_engineer || "").trim();
    const qe = (req.body.quality_engineer || "").trim();
    if (!pe || !qe) {
      return reply.code(400).send({ error: "BOTH_ENGINEER_SIGNATURES_REQUIRED" });
    }
    if (req.body.clear_flags) {
      opState.slice.ambiguity_flag = false;
      opState.slice.quality_flags = [];
    }
    opState.signoff = {
      process_engineer: pe,
      quality_engineer: qe,
      signed_at: new Date().toISOString(),
    };
    return { op_code: opCode, signoff: opState.signoff };
  });

  app.post<{
    Params: { jobId: string; opCode: string };
    Body: { prompt: string; pick_chips?: string[] };
  }>("/api/v1/jobs/:jobId/operations/:opCode/prompt", async (req, reply) => {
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
    const chips = (req.body.pick_chips || []).join(" ");
    opState.promptHistory.push(`${chips} ${req.body.prompt}`.trim());
    return {
      op_code: opCode,
      accepted: true,
      prompt_count: opState.promptHistory.length,
    };
  });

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
    return {
      status: "released",
      job_id: job.job_id,
      xlsx_filename: `${job.product_code}_SOP_${job.bom_version}.xlsx`,
      pdf_filename: `${job.product_code}_SOP_${job.bom_version}.pdf`,
    };
  });

  return app;
}
