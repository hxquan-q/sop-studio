import { DatabaseSync } from "node:sqlite";
import fs from "node:fs";
import path from "node:path";
import {
  SessionManager,
  VERSION as SDK_VERSION,
  type CreateAgentSessionOptions,
} from "@earendil-works/pi-coding-agent";
import {
  SOPStepPostGuardrail,
  type CandidateStepOutput,
  type GuardrailScorecard,
  type OperationSliceDto,
} from "./guardrails";

// SDK 的 VERSION 取自 __dirname 最近的 package.json；单文件 SEA 里那是应用自己的 package.json，
// 因此打包脚本注入它实际打包的 SDK 版本，未注入时（直接跑源码）回退到 SDK 导出的值。
declare const __PI_SDK_VERSION__: string | undefined;
const PI_SDK_VERSION =
  typeof __PI_SDK_VERSION__ === "string" ? __PI_SDK_VERSION__ : SDK_VERSION;

export class ForbiddenToolError extends Error {
  constructor(public readonly toolName: string) {
    super(
      `SECURITY_VIOLATION: arbitrary shell/filesystem tool '${toolName}' is strictly disabled in SOP runtime workers`,
    );
    this.name = "ForbiddenToolError";
  }
}

export class ContextBudgetExceededError extends Error {
  constructor(public readonly tokens: number) {
    super(`SINGLE_STEP_CONTEXT_OVERFLOW: initial slice prompt has ${tokens} tokens (limit < 6000)`);
    this.name = "ContextBudgetExceededError";
  }
}

const DISALLOWED_WORKER_TOOLS = new Set([
  "bash",
  "powershell",
  "exec",
  "write",
  "edit",
  "rm",
  "shell",
]);

const ALLOWED_MCP_PREFIX = "mcp__solidcraft__";
const ALLOWED_DIRECT_TOOLS = new Set([
  "skill_reference",
  "execute",
  "batch",
  "body_topology",
  "measure",
  "screenshot",
  "compare_picture",
  "view_pick",
]);

export function buildSolidCraftMcpArgs(
  pluginLimitsJsonPath: string,
  jobScratchDir: string,
): string[] {
  return [
    "--plugin-limits",
    pluginLimitsJsonPath,
    "mcp",
    "--headless",
    "--compact",
    "--param-check",
    "strict",
    "--allow-path",
    jobScratchDir,
  ];
}

export function estimatePromptTokenCount(text: string): number {
  return Math.ceil(Buffer.byteLength(text, "utf8") / 3.2);
}

export function selectUpstreamModel(slice: OperationSliceDto): string {
  if (slice.is_critical_star || slice.jig_codes.length > 1) {
    return "opencode/frontier-vlm-2026";
  }
  return "opencode/DeepSeek-V4.1-Flash";
}

export interface IsolatedPiWorkerConfig {
  piVersion: string;
  selectedModel: string;
  initialPrompt: string;
  estimatedPromptTokens: number;
  initialHistoryCount: number;
  sessionOptions: CreateAgentSessionOptions;
  assertToolAllowed: (toolName: string) => void;
}

export async function createIsolatedPiWorkerConfig(
  slice: OperationSliceDto,
  jobScratchDir: string,
): Promise<IsolatedPiWorkerConfig> {
  const [majorStr] = PI_SDK_VERSION.split(".");
  const major = Number(majorStr);
  if (!Number.isInteger(major) || major < 1) {
    throw new Error(
      `Unsupported @earendil-works/pi-coding-agent version ${PI_SDK_VERSION} (require >= 1.0.0)`,
    );
  }

  fs.mkdirSync(jobScratchDir, { recursive: true });
  const sessionManager = SessionManager.inMemory(jobScratchDir);

  // Serialize ONLY the authorized OperationSlice (zero full-BOM / full-STEP leakage)
  const slicePayload = JSON.stringify({
    op_code: slice.op_code,
    sheet_name: slice.sheet_name,
    is_critical_star: slice.is_critical_star,
    channel: slice.channel,
    jig_codes: slice.jig_codes,
    active_parts: slice.active_parts.map((part) => ({
      ...part,
      occurrence_count: part.occurrences.length,
      occurrences: part.occurrences.slice(0, 5),
    })),
    authorized_constraints: slice.authorized_constraints,
    allowed_warnings: slice.allowed_warnings,
  });
  const initialPrompt = [
    "You are an isolated zero-history SOP Operation Worker.",
    "Author imperative Chinese work instructions and <=18-char callouts strictly from OperationSlice:",
    slicePayload,
  ].join("\n");

  const estimatedPromptTokens = estimatePromptTokenCount(initialPrompt);
  if (estimatedPromptTokens >= 6000) {
    throw new ContextBudgetExceededError(estimatedPromptTokens);
  }

  const sessionOptions: CreateAgentSessionOptions = {
    cwd: jobScratchDir,
    sessionManager,
    noTools: "builtin",
    tools: ["skill_reference", "mcp__solidcraft__*"],
    excludeTools: ["bash", "powershell", "edit", "write", "exec"],
  };

  const assertToolAllowed = (toolName: string): void => {
    const normalized = toolName.trim().toLowerCase();
    if (DISALLOWED_WORKER_TOOLS.has(normalized)) {
      throw new ForbiddenToolError(toolName);
    }
    if (toolName.startsWith(ALLOWED_MCP_PREFIX) || ALLOWED_DIRECT_TOOLS.has(toolName)) {
      return;
    }
    throw new ForbiddenToolError(toolName);
  };

  return {
    piVersion: PI_SDK_VERSION,
    selectedModel: selectUpstreamModel(slice),
    initialPrompt,
    estimatedPromptTokens,
    initialHistoryCount: 0,
    sessionOptions,
    assertToolAllowed,
  };
}

export interface SchedulerOptions {
  cacheDbPath: string;
  scratchRoot: string;
  maxConcurrency?: number;
}

export interface ScheduledStepResult {
  fromCache: boolean;
  output: CandidateStepOutput;
  scorecard: GuardrailScorecard;
  qualityFlags: string[];
  attempts: number;
}

export interface RunSliceOptions {
  /// 缓存键；生成结果还取决于切片以外的输入（工艺路线、草稿）时由调用方给出，默认 slice_sha256。
  cacheKey?: string;
  /// 传给 G2 的作业步骤以外的受控工艺值，见 SOPStepPostGuardrail.evaluate。
  processParams?: readonly string[];
}

export class MasterScheduler {
  private readonly db: DatabaseSync;
  private readonly maxConcurrency: number;
  private readonly scratchRoot: string;
  private readonly guardrail = new SOPStepPostGuardrail();
  private activeWorkers = 0;
  private readonly waitQueue: Array<() => void> = [];

  constructor(opts: SchedulerOptions) {
    this.maxConcurrency = Math.max(1, opts.maxConcurrency ?? 4);
    this.scratchRoot = opts.scratchRoot;
    fs.mkdirSync(path.dirname(opts.cacheDbPath), { recursive: true });
    this.db = new DatabaseSync(opts.cacheDbPath);
    this.db.exec("PRAGMA busy_timeout = 5000; PRAGMA journal_mode = WAL;");
    this.db.exec(`
      CREATE TABLE IF NOT EXISTS step_cache (
        slice_sha256 TEXT PRIMARY KEY,
        op_code TEXT NOT NULL,
        output_json TEXT NOT NULL,
        scorecard_json TEXT NOT NULL,
        created_at TEXT NOT NULL
      );
    `);
  }

  private async acquireSlot(): Promise<void> {
    if (this.activeWorkers < this.maxConcurrency) {
      this.activeWorkers += 1;
      return;
    }
    await new Promise<void>((resolve) => {
      this.waitQueue.push(resolve);
    });
    this.activeWorkers += 1;
  }

  private releaseSlot(): void {
    this.activeWorkers = Math.max(0, this.activeWorkers - 1);
    const next = this.waitQueue.shift();
    if (next) {
      next();
    }
  }

  async runSlice(
    slice: OperationSliceDto,
    authorStep: (attempt: number, feedback: string[]) => Promise<CandidateStepOutput>,
    opts: RunSliceOptions = {},
  ): Promise<ScheduledStepResult> {
    const cacheKey = opts.cacheKey ?? slice.slice_sha256;
    const cachedStmt = this.db.prepare(
      "SELECT output_json, scorecard_json FROM step_cache WHERE slice_sha256 = ?",
    );
    const cachedRow = cachedStmt.get(cacheKey) as
      | { output_json: string; scorecard_json: string }
      | undefined;

    if (cachedRow) {
      const output = JSON.parse(cachedRow.output_json) as CandidateStepOutput;
      const scorecard = JSON.parse(cachedRow.scorecard_json) as GuardrailScorecard;
      return {
        fromCache: true,
        output,
        scorecard,
        qualityFlags: [...slice.quality_flags],
        attempts: 0,
      };
    }

    await this.acquireSlot();
    try {
      const stepScratch = path.join(
        this.scratchRoot,
        `op_${slice.op_code.replace(/[^a-zA-Z0-9_-]/g, "_")}`,
      );
      await createIsolatedPiWorkerConfig(slice, stepScratch);

      let feedback: string[] = [];
      let lastOutput!: CandidateStepOutput;
      let lastScorecard!: GuardrailScorecard;
      let attempts = 0;

      // 作者只写文字，G3/G4 只看标注；G1/G2 未过时带原因重试，最多 3 次。
      for (let attempt = 1; attempt <= 3; attempt += 1) {
        attempts = attempt;
        lastOutput = await authorStep(attempt, feedback);
        lastScorecard = this.guardrail.evaluate(slice, lastOutput, opts.processParams);
        if (lastScorecard.gates.G1.passed && lastScorecard.gates.G2.passed) {
          const insertStmt = this.db.prepare(`
            INSERT OR REPLACE INTO step_cache (slice_sha256, op_code, output_json, scorecard_json, created_at)
            VALUES (?, ?, ?, ?, ?)
          `);
          insertStmt.run(
            cacheKey,
            slice.op_code,
            JSON.stringify(lastOutput),
            JSON.stringify(lastScorecard),
            new Date().toISOString(),
          );
          return {
            fromCache: false,
            output: lastOutput,
            scorecard: lastScorecard,
            qualityFlags: [...slice.quality_flags],
            attempts,
          };
        }
        feedback = [...lastScorecard.gates.G1.reasons, ...lastScorecard.gates.G2.reasons];
      }

      const flags = new Set(slice.quality_flags);
      if (!lastScorecard.gates.G1.passed) flags.add("G1_MATERIAL_MISMATCH");
      if (!lastScorecard.gates.G2.passed) flags.add("G2_VAGUE_OR_SPEC_VIOLATION");
      if (!lastScorecard.gates.G3.passed) flags.add("G3_ANCHOR_OCCLUDED");
      if (!lastScorecard.gates.G4.passed) flags.add("G4_CROSSING_OR_OVERLAP");

      return {
        fromCache: false,
        output: lastOutput,
        scorecard: lastScorecard,
        qualityFlags: [...flags],
        attempts,
      };
    } finally {
      this.releaseSlot();
    }
  }

  close(): void {
    this.db.close();
  }
}
