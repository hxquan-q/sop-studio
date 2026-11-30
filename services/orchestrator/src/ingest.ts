import { execFile } from "node:child_process";
import fs from "node:fs";
import path from "node:path";
import { promisify } from "node:util";
import { parseRoutingText, type ResolveModelCandidates, type RoutingStep } from "./routing_parser";

const execFileAsync = promisify(execFile);

export const BACKDROP_SIZE_PX: [number, number] = [720, 560];

export interface IngestConfig {
  /// argv prefix that runs `sop_cli`: `uv run --project <services/sop-compiler> python -m sop_cli`
  /// in development, or the bundled `sop-cli` executable in the desktop app.
  sopCli: [string, ...string[]];
  /// The per-station workbook template (services/sop-compiler/templates/sop_station.xlsx).
  templatePath: string;
  solidcraftBin: string;
  /// Uploaded files, intermediate JSON and exported workbooks live under here.
  workDir: string;
}

export interface BomRow {
  part_code: string;
  bom_name: string;
  qty: number;
  unit: string;
  bom_sheet: string;
}

export type IngestStageName = "bom" | "routing" | "model";

export interface IngestStage {
  state: "running" | "done" | "error";
  error?: string;
}

export interface IngestRecord {
  ingest_id: string;
  product_code: string;
  bom_version: string;
  cancelled: boolean;
  dir: string;
  files: { stp: string; routing: string; bom: string };
  stages: Record<IngestStageName, IngestStage>;
  bom_rows?: BomRow[];
  routing_steps?: RoutingStep[];
  eval_path?: string;
  backdrop_png?: string;
}

export class BomConservationError extends Error {
  constructor(message: string) {
    super(message);
    this.name = "BomConservationError";
  }
}

function failureText(err: unknown): string {
  const stderr = (err as { stderr?: string }).stderr?.trim();
  return (stderr || (err as Error).message).slice(-800);
}

async function runSopCli(cfg: IngestConfig, args: string[], signal?: AbortSignal): Promise<void> {
  const [command, ...prefix] = cfg.sopCli;
  await execFileAsync(command, [...prefix, ...args], {
    windowsHide: true,
    maxBuffer: 16 * 1024 * 1024,
    ...(signal ? { signal } : {}),
  });
}

function readJson<T>(file: string): T {
  return JSON.parse(fs.readFileSync(file, "utf8")) as T;
}

async function runStage(record: IngestRecord, name: IngestStageName, work: () => Promise<void>): Promise<void> {
  try {
    await work();
    record.stages[name] = record.cancelled ? { state: "error", error: "CANCELLED" } : { state: "done" };
  } catch (err) {
    record.stages[name] = { state: "error", error: record.cancelled ? "CANCELLED" : failureText(err) };
  }
}

/// BOM parsing, routing extraction and the 3D backdrop run concurrently; each stage reports on its own.
export async function runIngestPipeline(
  cfg: IngestConfig,
  record: IngestRecord,
  resolveRoutingModels?: ResolveModelCandidates,
  signal?: AbortSignal,
): Promise<void> {
  const { dir, files } = record;
  await Promise.all([
    runStage(record, "bom", async () => {
      const out = path.join(dir, "bom.json");
      await runSopCli(cfg, ["bom", "--xls", files.bom, "--out", out], signal);
      record.bom_rows = readJson<BomRow[]>(out);
    }),
    runStage(record, "routing", async () => {
      const out = path.join(dir, "routing.txt");
      await runSopCli(cfg, ["routing-text", "--file", files.routing, "--out", out], signal);
      record.routing_steps = await parseRoutingText(
        fs.readFileSync(out, "utf8"),
        path.join(dir, "pi"),
        resolveRoutingModels,
        signal,
      );
    }),
    runStage(record, "model", async () => {
      const evalPath = path.join(dir, "eval.json");
      const pngPath = path.join(dir, "backdrop.png");
      const opts = { windowsHide: true, maxBuffer: 16 * 1024 * 1024, signal };
      await execFileAsync(cfg.solidcraftBin, ["eval", files.stp, "--json-out", evalPath], opts);
      record.eval_path = evalPath;
      const [width, height] = BACKDROP_SIZE_PX;
      await execFileAsync(
        cfg.solidcraftBin,
        ["snapshot", files.stp, "--out", pngPath, "--view", "iso", "--width", String(width), "--height", String(height)],
        opts,
      );
      record.backdrop_png = pngPath;
    }),
  ]);
}

export interface ConfirmedRoutingStep {
  op_code: string;
  op_name: string;
  is_key: boolean;
  materials: Array<{ code: string; qty: number | null }>;
}

export interface CompiledOperations {
  operations: unknown[];
  graph: unknown;
  body_fingerprints: Record<string, unknown>;
}

/// Reconciles BOM + confirmed routing into OperationSlices; BOM conservation failures surface as BomConservationError.
export async function compileOperations(
  cfg: IngestConfig,
  record: IngestRecord,
  routingSteps: ConfirmedRoutingStep[],
  ecnCode?: string,
): Promise<CompiledOperations> {
  const input = path.join(record.dir, "compile_req.json");
  const out = path.join(record.dir, "operations.json");
  const graphOut = path.join(record.dir, "product_graph.json");
  fs.writeFileSync(
    input,
    JSON.stringify({
      product_code: record.product_code,
      bom_version: record.bom_version,
      ecn_code: ecnCode,
      bom_rows: record.bom_rows,
      step_eval_path: record.eval_path,
      routing_steps: routingSteps,
    }),
  );
  try {
    await runSopCli(cfg, ["compile", "--input", input, "--out", out, "--graph-out", graphOut]);
  } catch (err) {
    if ((err as { code?: number }).code === 3) {
      const lastLine = (err as { stderr?: string }).stderr?.trim().split("\n").at(-1) ?? "";
      throw new BomConservationError((JSON.parse(lastLine) as { message: string }).message);
    }
    throw err;
  }
  const graphPayload = readJson<{ graph: unknown; body_fingerprints: Record<string, unknown> }>(graphOut);
  return { operations: readJson<unknown[]>(out), ...graphPayload };
}

export async function computeEcnDiff(cfg: IngestConfig, workDir: string, request: unknown): Promise<unknown> {
  fs.mkdirSync(workDir, { recursive: true });
  const input = path.join(workDir, "ecn_diff_req.json");
  const out = path.join(workDir, "ecn_diff_report.json");
  fs.writeFileSync(input, JSON.stringify(request));
  await runSopCli(cfg, ["ecn-diff", "--input", input, "--out", out]);
  return readJson<unknown>(out);
}

export async function exportWorkbook(cfg: IngestConfig, request: unknown, outPath: string): Promise<void> {
  fs.mkdirSync(path.dirname(outPath), { recursive: true });
  const input = `${outPath}.request.json`;
  fs.writeFileSync(input, JSON.stringify(request));
  await runSopCli(cfg, [
    "export",
    "--input",
    input,
    "--template",
    cfg.templatePath,
    "--out",
    outPath,
  ]);
}
