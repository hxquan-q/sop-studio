import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { once } from "node:events";
import { Worker } from "node:worker_threads";
import { describe, expect, it } from "vitest";
import { JobStore } from "../src/job_store";

const writeLockWorker = `
const { parentPort, workerData } = require("node:worker_threads");
const { DatabaseSync } = require("node:sqlite");
const db = new DatabaseSync(workerData.dbPath);
db.exec("BEGIN IMMEDIATE");
parentPort.postMessage("locked");
setTimeout(() => {
  db.exec("COMMIT");
  db.close();
  parentPort.postMessage("released");
}, 150);
`;

describe("JobStore", () => {
  it("waits for an external SQLite write lock to release before saving", async () => {
    const dataDir = fs.mkdtempSync(path.join(os.tmpdir(), "sop-job-store-"));
    const store = new JobStore(dataDir);
    const worker = new Worker(writeLockWorker, {
      eval: true,
      workerData: { dbPath: path.join(dataDir, "jobs.sqlite") },
    });

    try {
      expect((await once(worker, "message"))[0]).toBe("locked");
      expect(() => store.save("job-locked", { job_id: "job-locked" })).not.toThrow();
      expect(store.loadAll()).toEqual([{ job_id: "job-locked" }]);
    } finally {
      store.close();
      await worker.terminate();
      fs.rmSync(dataDir, { recursive: true, force: true });
    }
  });
});
