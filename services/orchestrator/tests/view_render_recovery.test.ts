import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { IngestConfig } from "../src/ingest";
import { JobStore } from "../src/job_store";
import type { OperationView } from "../src/op_view";

type ExecFileStub = (
  file: string,
  args: readonly string[],
  options: unknown,
  callback: (error: Error | null, stdout: string, stderr: string) => void,
) => unknown;
type ExportWorkbook = (cfg: IngestConfig, request: unknown, outPath: string) => Promise<void>;

const mocks = vi.hoisted(() => ({
  execFile: vi.fn<ExecFileStub>(),
  exportWorkbook: vi.fn<ExportWorkbook>(),
}));

vi.mock("node:child_process", async (importOriginal) => {
  const actual = await importOriginal<typeof import("node:child_process")>();
  return { ...actual, execFile: mocks.execFile };
});

vi.mock("../src/ingest", async (importOriginal) => {
  const actual = await importOriginal<typeof import("../src/ingest")>();
  return { ...actual, exportWorkbook: mocks.exportWorkbook };
});

import { buildOrchestratorServer } from "../src/server";

interface ExportRequest {
  backdrop_png?: string;
  operations: Array<{ op_code: string; view_png?: string }>;
}

interface ViewPlanFixture {
  stp_path: string;
  body_names: string[];
  size: [number, number];
  out_dir: string;
  views: Record<string, OperationView>;
}

const opCodes = ["OP-100", "OP-200", "OP-300"];
const authHeaders = { authorization: "Bearer view-test-token" };
const tempDirs: string[] = [];
const renderCalls: Array<{ outPath: string; highlight: string[]; hidden?: string[] }> = [];
const exportedRequests: ExportRequest[] = [];
const failuresRemaining = new Map<string, number>();
let renderFailure: Error | undefined;

function makeTempDir(): string {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), "sop-view-recovery-"));
  tempDirs.push(dir);
  return dir;
}

function makeView(opCode: string): OperationView {
  return {
    camera: { target: [0, 0, 0], yaw: 0, pitch: 0, distance: 100 },
    highlight: [`body-${opCode}`],
    context: [],
    callouts: [],
    active_bboxes_px: [],
  };
}

function makePlan(dataDir: string): ViewPlanFixture {
  const stpPath = path.join(dataDir, "model.step");
  fs.writeFileSync(stpPath, "synthetic step");
  return {
    stp_path: stpPath,
    body_names: opCodes.map((opCode) => `body-${opCode}`),
    size: [720, 560],
    out_dir: path.join(dataDir, "views"),
    views: Object.fromEntries(opCodes.map((opCode) => [opCode, makeView(opCode)])),
  };
}

function writePng(dir: string, filename: string): string {
  fs.mkdirSync(dir, { recursive: true });
  const pngPath = path.join(dir, filename);
  fs.writeFileSync(pngPath, `synthetic png ${filename}`);
  return pngPath;
}

function seedJob(dataDir: string, viewPlan?: ViewPlanFixture, viewPngs: Record<string, string> = {}) {
  const jobId = "job-view-recovery";
  const store = new JobStore(dataDir);
  const backdrop = writePng(dataDir, "backdrop.png");
  store.save(jobId, {
    job_id: jobId,
    product_code: "SYNTHETIC",
    bom_version: "TEST",
    backdrop_png: backdrop,
    ...(viewPlan ? { view_plan: viewPlan } : {}),
    view_pngs: viewPngs,
    operations: opCodes.map((opCode) => ({
      slice: {
        op_code: opCode,
        sheet_name: opCode,
        is_critical_star: false,
        channel: "cad_3d",
        jig_codes: [],
        active_parts: [],
        historical_occurrences: [],
        authorized_constraints: [],
        allowed_warnings: [],
        ambiguity_flag: false,
        quality_flags: [],
        slice_sha256: `slice-${opCode}`,
      },
      candidate: { instructions_text: "Synthetic station instructions", callouts: [] },
      scorecard: { allPassed: true },
      author: "template",
      generation: { state: "done" },
      chat: [],
    })),
    audit: [],
    updated_at: new Date().toISOString(),
  });
  store.close();
  return jobId;
}

function makeIngestConfig(dataDir: string): IngestConfig {
  return {
    sopCli: [process.execPath, "-e", "process.exit(0)"],
    templatePath: path.join(dataDir, "unused-template.xlsx"),
    solidcraftBin: "stub-solidcraft",
    workDir: path.join(dataDir, "work"),
  };
}

async function exportJob(app: Awaited<ReturnType<typeof buildOrchestratorServer>>) {
  return app.inject({
    method: "POST",
    url: "/api/v1/jobs/job-view-recovery/export",
    headers: authHeaders,
  });
}

beforeEach(() => {
  renderCalls.length = 0;
  exportedRequests.length = 0;
  failuresRemaining.clear();
  renderFailure = undefined;
  mocks.execFile.mockReset();
  mocks.exportWorkbook.mockReset();
  mocks.execFile.mockImplementation((_solidcraftBin, args, _options, callback) => {
    const outPath = args[args.indexOf("--out") + 1]!;
    const scriptPath = args[1]!;
    const script = JSON.parse(fs.readFileSync(scriptPath, "utf8")) as {
      commands: Array<{
        command: string;
        params: { bodies?: string[]; items?: string[] };
      }>;
    };
    const assignments = script.commands.filter((command) => command.command === "appearance.assign");
    renderCalls.push({
      outPath,
      highlight: assignments.at(-1)?.params.bodies ?? [],
      hidden: script.commands.find((command) => command.command === "browser.visibility")?.params.items,
    });
    const opCode = renderCalls.at(-1)?.highlight[0]?.replace("body-", "");
    const failures = failuresRemaining.get(opCode ?? "") ?? 0;
    if (failures > 0) {
      failuresRemaining.set(opCode!, failures - 1);
      queueMicrotask(() => callback(renderFailure ?? new Error("synthetic view render failure"), "", ""));
    } else {
      fs.writeFileSync(outPath, "synthetic png");
      queueMicrotask(() => callback(null, "", ""));
    }
  });
  mocks.exportWorkbook.mockImplementation(async (_cfg, request, outPath) => {
    exportedRequests.push(request as ExportRequest);
    fs.mkdirSync(path.dirname(outPath), { recursive: true });
    fs.writeFileSync(outPath, "synthetic workbook");
  });
});

afterEach(() => {
  vi.restoreAllMocks();
  while (tempDirs.length > 0) {
    fs.rmSync(tempDirs.pop()!, { recursive: true, force: true });
  }
});

describe("operation view render recovery", () => {
  it("rerenders only missing views on restore and exports all three", async () => {
    const dataDir = makeTempDir();
    const plan = makePlan(dataDir);
    const persistedPng = writePng(plan.out_dir, "1.png");
    const missingPng = path.join(dataDir, "missing", "OP-200.png");
    seedJob(dataDir, plan, { "OP-100": persistedPng, "OP-200": missingPng });
    const app = await buildOrchestratorServer({
      authToken: "view-test-token",
      dataDir,
      ingest: makeIngestConfig(dataDir),
    });

    try {
      const response = await exportJob(app);
      expect(response.statusCode).toBe(200);
      expect(renderCalls.map((call) => call.highlight[0]).sort()).toEqual(["body-OP-200", "body-OP-300"]);
      expect(renderCalls.find((call) => call.highlight[0] === "body-OP-200")?.hidden).toEqual([
        "body-OP-100",
        "body-OP-300",
      ]);
      const exported = exportedRequests[0]!;
      const renderedByOperation = new Map(
        renderCalls.map((call) => [call.highlight[0]!.replace("body-", ""), call.outPath]),
      );
      expect(exported.operations.map((op) => op.view_png)).toEqual([
        persistedPng,
        renderedByOperation.get("OP-200"),
        renderedByOperation.get("OP-300"),
      ]);
      expect(exported.operations.some((op) => op.view_png === missingPng)).toBe(false);
      expect(exported.operations.every((op) => fs.existsSync(op.view_png!))).toBe(true);
      expect(fs.readFileSync(persistedPng, "utf8")).toBe("synthetic png 1.png");
    } finally {
      await app.close();
    }
  });

  it("retries a failed planned render once and exports its view", async () => {
    const dataDir = makeTempDir();
    const plan = makePlan(dataDir);
    seedJob(dataDir, plan);
    failuresRemaining.set("OP-200", 1);
    const renderError = (renderFailure = new Error("synthetic view render failure"));
    const log = vi.spyOn(console, "error").mockImplementation(() => {});
    const app = await buildOrchestratorServer({
      authToken: "view-test-token",
      dataDir,
      ingest: makeIngestConfig(dataDir),
    });

    try {
      const response = await exportJob(app);
      expect(response.statusCode).toBe(200);
      expect(log).toHaveBeenCalledWith(expect.stringContaining("OP-200"), renderError);
      const exported = exportedRequests[0]!;
      const op200Renders = renderCalls.filter((call) => call.highlight[0] === "body-OP-200");
      expect(op200Renders).toHaveLength(2);
      expect(exported.operations.find((op) => op.op_code === "OP-200")?.view_png).toBe(
        op200Renders[1]?.outPath,
      );
      expect(fs.existsSync(op200Renders[1]!.outPath)).toBe(true);
    } finally {
      await app.close();
      log.mockRestore();
    }
  });

  it("returns VIEW_RENDER_FAILED without exporting when a retry still fails", async () => {
    const dataDir = makeTempDir();
    const plan = makePlan(dataDir);
    seedJob(dataDir, plan);
    failuresRemaining.set("OP-200", 2);
    const app = await buildOrchestratorServer({
      authToken: "view-test-token",
      dataDir,
      ingest: makeIngestConfig(dataDir),
    });

    try {
      const response = await exportJob(app);
      expect(response.statusCode).toBe(409);
      expect(response.json()).toEqual({ error: "VIEW_RENDER_FAILED", op_codes: ["OP-200"] });
      expect(exportedRequests).toEqual([]);
    } finally {
      await app.close();
    }
  });

  it("returns a render failure instead of the backdrop when a station view render rejects", async () => {
    const dataDir = makeTempDir();
    const plan = makePlan(dataDir);
    seedJob(dataDir, plan);
    failuresRemaining.set("OP-200", 1);
    const log = vi.spyOn(console, "error").mockImplementation(() => {});
    const app = await buildOrchestratorServer({
      authToken: "view-test-token",
      dataDir,
      ingest: makeIngestConfig(dataDir),
    });

    try {
      const response = await app.inject({
        method: "GET",
        url: "/api/v1/jobs/job-view-recovery/operations/OP-200/view",
        headers: authHeaders,
      });
      expect(response.statusCode).toBe(503);
      expect(response.json()).toMatchObject({ error: "VIEW_RENDER_FAILED" });

      const job = await app.inject({
        method: "GET",
        url: "/api/v1/jobs/job-view-recovery",
        headers: authHeaders,
      });
      expect(job.json().view_render_status["OP-200"]).toEqual({
        status: "failed",
        error: "synthetic view render failure",
      });
    } finally {
      await app.close();
      log.mockRestore();
    }
  });

  it("restores jobs without a render plan unchanged", async () => {
    const dataDir = makeTempDir();
    const persistedPng = writePng(dataDir, "OP-100.png");
    seedJob(dataDir, undefined, { "OP-100": persistedPng });
    const app = await buildOrchestratorServer({
      authToken: "view-test-token",
      dataDir,
      ingest: makeIngestConfig(dataDir),
    });

    try {
      const view = await app.inject({
        method: "GET",
        url: "/api/v1/jobs/job-view-recovery/operations/OP-100/view",
        headers: authHeaders,
      });
      expect(view.statusCode).toBe(200);
      expect(renderCalls).toEqual([]);

      const response = await exportJob(app);
      expect(response.statusCode).toBe(200);
      expect(exportedRequests[0]!.operations.map((op) => op.view_png)).toEqual([
        persistedPng,
        undefined,
        undefined,
      ]);
    } finally {
      await app.close();
    }
  });
});
