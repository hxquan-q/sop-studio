//! 数据库表结构。每张表的 `body` 是对应数据契约的 JSON，其余列只用于查找和约束。

use rusqlite::{Connection, OptionalExtension};

use crate::error::{Result, StoreError};

const VERSION: &str = "3";

const TABLES: &str = "
CREATE TABLE IF NOT EXISTS meta (
    key TEXT PRIMARY KEY,
    value TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS library (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    body TEXT NOT NULL,
    updated_at TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS projects (
    id TEXT PRIMARY KEY,
    body TEXT NOT NULL,
    updated_at TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS pages (
    project_id TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    page_id TEXT NOT NULL,
    ord INTEGER NOT NULL,
    body TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    PRIMARY KEY (project_id, page_id)
);
CREATE TABLE IF NOT EXISTS revisions (
    project_id TEXT NOT NULL REFERENCES projects(id),
    number INTEGER NOT NULL,
    sha256 TEXT NOT NULL,
    body TEXT NOT NULL,
    PRIMARY KEY (project_id, number)
);
CREATE TABLE IF NOT EXISTS diffs (
    project_id TEXT NOT NULL,
    to_rev INTEGER NOT NULL,
    body TEXT NOT NULL,
    PRIMARY KEY (project_id, to_rev),
    FOREIGN KEY (project_id, to_rev) REFERENCES revisions(project_id, number)
);
CREATE TABLE IF NOT EXISTS audits (
    project_id TEXT NOT NULL,
    revision INTEGER NOT NULL,
    body TEXT NOT NULL,
    PRIMARY KEY (project_id, revision),
    FOREIGN KEY (project_id, revision) REFERENCES revisions(project_id, number)
);
CREATE TABLE IF NOT EXISTS confirmations (
    project_id TEXT NOT NULL,
    revision INTEGER NOT NULL,
    body TEXT NOT NULL,
    FOREIGN KEY (project_id, revision) REFERENCES revisions(project_id, number)
);
CREATE TABLE IF NOT EXISTS signatures (
    project_id TEXT NOT NULL,
    revision INTEGER NOT NULL,
    role TEXT NOT NULL,
    body TEXT NOT NULL,
    PRIMARY KEY (project_id, revision, role),
    FOREIGN KEY (project_id, revision) REFERENCES revisions(project_id, number)
);
CREATE TABLE IF NOT EXISTS proposals (
    project_id TEXT NOT NULL REFERENCES projects(id),
    id TEXT NOT NULL,
    body TEXT NOT NULL,
    PRIMARY KEY (project_id, id)
);
CREATE TABLE IF NOT EXISTS agent_turns (
    project_id TEXT NOT NULL REFERENCES projects(id),
    id TEXT NOT NULL,
    page_id TEXT NOT NULL,
    body TEXT NOT NULL,
    PRIMARY KEY (project_id, id)
);
";

/// 建表并核对库版本。
pub(crate) fn migrate(db: &Connection) -> Result<()> {
    db.execute_batch("PRAGMA journal_mode = WAL; PRAGMA foreign_keys = ON;")?;
    db.execute_batch(TABLES)?;
    let found: Option<String> = db
        .query_row("SELECT value FROM meta WHERE key = 'schema'", [], |r| {
            r.get(0)
        })
        .optional()?;
    // v2 加导入归属停用标记；v3 只新增 agent_turns 表，已由上面的建表语句补齐。
    match found.as_deref() {
        None | Some("1") => {
            let tx = db.unchecked_transaction()?;
            tx.execute_batch(
                "ALTER TABLE projects ADD COLUMN ingest_superseded INTEGER NOT NULL DEFAULT 0;",
            )?;
            set_version(&tx)?;
            tx.commit()?;
            Ok(())
        }
        Some("2") => set_version(db),
        Some(VERSION) => Ok(()),
        Some(other) => Err(StoreError::Invalid(format!(
            "数据库结构版本是 {other}，本程序只认 {VERSION}"
        ))),
    }
}

fn set_version(db: &Connection) -> Result<()> {
    db.execute(
        "INSERT INTO meta (key, value) VALUES ('schema', ?1)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        [VERSION],
    )?;
    Ok(())
}
