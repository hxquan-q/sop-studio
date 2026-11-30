import { DatabaseSync } from "node:sqlite";
import fs from "node:fs";
import path from "node:path";

/// 作业按 JSON 整行落盘；编排服务重启后从这里恢复全部作业。
export class JobStore {
  private readonly db: DatabaseSync;

  constructor(dataDir: string) {
    fs.mkdirSync(dataDir, { recursive: true });
    this.db = new DatabaseSync(path.join(dataDir, "jobs.sqlite"));
    this.db.exec("PRAGMA busy_timeout = 5000; PRAGMA journal_mode = WAL;");
    this.db.exec(`
      CREATE TABLE IF NOT EXISTS jobs (
        job_id TEXT PRIMARY KEY,
        state_json TEXT NOT NULL,
        updated_at TEXT NOT NULL
      );
    `);
  }

  save(jobId: string, state: unknown): void {
    this.db
      .prepare("INSERT OR REPLACE INTO jobs (job_id, state_json, updated_at) VALUES (?, ?, ?)")
      .run(jobId, JSON.stringify(state), new Date().toISOString());
  }

  loadAll(): unknown[] {
    const rows = this.db.prepare("SELECT state_json FROM jobs").all() as Array<{ state_json: string }>;
    return rows.map((row) => JSON.parse(row.state_json));
  }

  close(): void {
    this.db.close();
  }
}
