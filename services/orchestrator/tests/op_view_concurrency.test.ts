import { createHash } from "node:crypto";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

type ExecFileStub = (
  file: string,
  args: readonly string[],
  options: unknown,
  callback: (error: Error | null, stdout: string, stderr: string) => void,
) => unknown;

const mocks = vi.hoisted(() => ({
  execFile: vi.fn<ExecFileStub>(),
}));

vi.mock("node:child_process", async (importOriginal) => {
  const actual = await importOriginal<typeof import("node:child_process")>();
  return { ...actual, execFile: mocks.execFile };
});

import { renderOperationViews, type OperationView } from "../src/op_view";

let activeRenders = 0;
let maxActiveRenders = 0;
let dataDir = "";

function makeViews(prefix: string): Map<string, OperationView> {
  const views = new Map<string, OperationView>();
  for (let index = 1; index <= 3; index += 1) {
    const opCode = `${prefix}-${index}`;
    views.set(opCode, {
      camera: { target: [0, 0, 0], yaw: 0, pitch: 0, distance: 100 },
      highlight: [`body-${opCode}`],
      context: [],
      callouts: [],
      active_bboxes_px: [],
    });
  }
  return views;
}

beforeEach(() => {
  activeRenders = 0;
  maxActiveRenders = 0;
  dataDir = fs.mkdtempSync(path.join(os.tmpdir(), "sop-view-concurrency-"));
  mocks.execFile.mockReset();
  mocks.execFile.mockImplementation((_file, args, _options, callback) => {
    const outPath = args[args.indexOf("--out") + 1]!;
    activeRenders += 1;
    maxActiveRenders = Math.max(maxActiveRenders, activeRenders);
    setTimeout(() => {
      fs.writeFileSync(outPath, "synthetic png");
      activeRenders -= 1;
      callback(null, "", "");
    }, 25);
  });
});

afterEach(() => {
  vi.restoreAllMocks();
  fs.rmSync(dataDir, { recursive: true, force: true });
});

describe("renderOperationViews concurrency", () => {
  it("shares the concurrency limit across simultaneous calls", async () => {
    const first = renderOperationViews(
      "stub-solidcraft",
      path.join(dataDir, "model.step"),
      ["body-first-1", "body-first-2", "body-first-3"],
      makeViews("first"),
      [720, 560],
      path.join(dataDir, "first"),
    );
    const second = renderOperationViews(
      "stub-solidcraft",
      path.join(dataDir, "model.step"),
      ["body-second-1", "body-second-2", "body-second-3"],
      makeViews("second"),
      [720, 560],
      path.join(dataDir, "second"),
    );

    await Promise.all([...first.values(), ...second.values()]);

    expect(maxActiveRenders).toBe(3);
    expect(activeRenders).toBe(0);
  });

  it("uses a short stable SHA-256 filename for each operation", async () => {
    const opCode = "A10-1";
    const view: OperationView = {
      camera: { target: [0, 0, 0], yaw: 0, pitch: 0, distance: 100 },
      highlight: ["body-A10-1"],
      context: [],
      callouts: [],
      active_bboxes_px: [],
    };
    const renders = renderOperationViews(
      "stub-solidcraft",
      path.join(dataDir, "model.step"),
      ["body-A10-1"],
      new Map([[opCode, view]]),
      [720, 560],
      path.join(dataDir, "hashed"),
    );

    const png = await renders.get(opCode);
    const expected = `${createHash("sha256").update(opCode).update(JSON.stringify(view)).digest("hex").slice(0, 16)}.png`;
    expect(path.basename(png!)).toBe(expected);
  });
});
