//! 数据库表结构。每张表的 `body` 是对应数据契约的 JSON，其余列只用于查找和约束。

use rusqlite::{Connection, OptionalExtension};

use crate::error::{Result, StoreError};

const VERSION: &str = "8";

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
CREATE TABLE IF NOT EXISTS workbook_inputs (
    project_id TEXT NOT NULL,
    revision INTEGER NOT NULL,
    schema_version TEXT NOT NULL,
    digest TEXT NOT NULL,
    PRIMARY KEY (project_id, revision),
    FOREIGN KEY (project_id, revision) REFERENCES revisions(project_id, number) ON DELETE CASCADE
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
CREATE TABLE IF NOT EXISTS material_proposals (
    project_id TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    bom_row INTEGER NOT NULL,
    body TEXT NOT NULL,
    PRIMARY KEY (project_id, bom_row)
);
CREATE TABLE IF NOT EXISTS bom_reviews (
    project_id TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    bom_row INTEGER NOT NULL,
    body TEXT NOT NULL,
    PRIMARY KEY (project_id, bom_row)
);
CREATE TABLE IF NOT EXISTS conversations (
    id TEXT PRIMARY KEY,
    project_id TEXT,
    body TEXT NOT NULL,
    updated_at TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS turns (
    conversation_id TEXT NOT NULL REFERENCES conversations(id),
    seq INTEGER NOT NULL,
    id TEXT NOT NULL UNIQUE,
    body TEXT NOT NULL,
    PRIMARY KEY (conversation_id, seq)
);
CREATE TABLE IF NOT EXISTS stopped_work (
    turn_id TEXT PRIMARY KEY REFERENCES turns(id) ON DELETE CASCADE
);
CREATE TABLE IF NOT EXISTS events (
    conversation_id TEXT NOT NULL REFERENCES conversations(id),
    seq INTEGER NOT NULL,
    turn_id TEXT,
    body TEXT NOT NULL,
    PRIMARY KEY (conversation_id, seq)
);
CREATE INDEX IF NOT EXISTS events_renders ON events (
    conversation_id, turn_id, json_extract(body, '$.body.jobId'), seq DESC
) WHERE turn_id IS NOT NULL
    AND json_extract(body, '$.body.kind') = 'job'
    AND json_extract(body, '$.body.jobId') GLOB 'render-*';
CREATE INDEX IF NOT EXISTS events_artifacts ON events (
    json_extract(body, '$.body.artifact.projectId'), json_extract(body, '$.body.artifact.sha256')
) WHERE json_extract(body, '$.body.kind') = 'artifact';
CREATE TABLE IF NOT EXISTS ledger_tasks (
    conversation_id TEXT NOT NULL REFERENCES conversations(id),
    id TEXT NOT NULL,
    ord INTEGER NOT NULL,
    body TEXT NOT NULL,
    PRIMARY KEY (conversation_id, id)
);
CREATE TABLE IF NOT EXISTS page_writes (
    project_id TEXT NOT NULL REFERENCES projects(id),
    id TEXT NOT NULL,
    page_id TEXT NOT NULL,
    turn_id TEXT NOT NULL,
    state TEXT NOT NULL,
    body TEXT NOT NULL,
    PRIMARY KEY (project_id, id)
);
CREATE INDEX IF NOT EXISTS page_writes_turn ON page_writes (turn_id);
CREATE INDEX IF NOT EXISTS page_writes_page ON page_writes (project_id, page_id);
CREATE TABLE IF NOT EXISTS project_notes (
    project_id TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    version INTEGER NOT NULL,
    sha256 TEXT NOT NULL,
    body TEXT NOT NULL,
    PRIMARY KEY (project_id, version)
);
CREATE TABLE IF NOT EXISTS panel_writes (
    project_id TEXT NOT NULL,
    id TEXT NOT NULL,
    body TEXT NOT NULL,
    PRIMARY KEY (project_id, id),
    FOREIGN KEY (project_id, id) REFERENCES page_writes(project_id, id) ON DELETE CASCADE
);
CREATE TABLE IF NOT EXISTS layout_drafts (
    id TEXT PRIMARY KEY,
    body TEXT NOT NULL,
    updated_at TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS reference_sheet_roles (
    id INTEGER PRIMARY KEY,
    draft_id TEXT NOT NULL REFERENCES layout_drafts(id) ON DELETE CASCADE,
    workbook_sha256 TEXT NOT NULL,
    sheet_index INTEGER NOT NULL,
    sheet_name TEXT NOT NULL,
    sheet_kind TEXT,
    decided_by TEXT NOT NULL,
    decided_at TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS reference_sheet_roles_scope
    ON reference_sheet_roles (draft_id, workbook_sha256, sheet_index, id);
CREATE TABLE IF NOT EXISTS reference_sheet_role_parents (
    decision_id INTEGER PRIMARY KEY REFERENCES reference_sheet_roles(id) ON DELETE CASCADE,
    sheet_index INTEGER NOT NULL,
    sheet_name TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS comments (
    project_id TEXT NOT NULL REFERENCES projects(id),
    id TEXT NOT NULL,
    page_id TEXT NOT NULL,
    page_version INTEGER NOT NULL,
    target TEXT NOT NULL,
    created_at TEXT NOT NULL,
    PRIMARY KEY (project_id, id)
);
CREATE TABLE IF NOT EXISTS comment_entries (
    project_id TEXT NOT NULL,
    comment_id TEXT NOT NULL,
    seq INTEGER NOT NULL,
    body TEXT NOT NULL,
    PRIMARY KEY (project_id, comment_id, seq),
    FOREIGN KEY (project_id, comment_id) REFERENCES comments(project_id, id)
);
CREATE TABLE IF NOT EXISTS folder_roles (
    project_id TEXT NOT NULL REFERENCES projects(id),
    path TEXT NOT NULL,
    role TEXT NOT NULL,
    assigned_by TEXT NOT NULL,
    PRIMARY KEY (project_id, path)
);
";

/// v4 给页面加版本号和最后写入者，对话写入靠它发现并发修改。
const PAGE_VERSION: &str = "
ALTER TABLE pages ADD COLUMN version INTEGER NOT NULL DEFAULT 1;
ALTER TABLE pages ADD COLUMN writer TEXT;
ALTER TABLE pages ADD COLUMN writer_turn TEXT;
";

/// v6 给项目加文件夹：列里存比较用的键，同一文件夹只对应一个项目。
const PROJECT_FOLDER: &str = "
ALTER TABLE projects ADD COLUMN folder TEXT;
CREATE UNIQUE INDEX projects_folder ON projects (folder);
";

/// v7 的新指认跟随内容。没有摘要的老指认只在它升级时的文件夹继续有效。
const ROLE_EVIDENCE: &str = "
ALTER TABLE folder_roles ADD COLUMN file_sha256 TEXT;
ALTER TABLE folder_roles ADD COLUMN bound_folder TEXT;
UPDATE folder_roles SET bound_folder = (
    SELECT projects.folder FROM projects WHERE projects.id = folder_roles.project_id
);
";

// 导入按提交顺序留存。重新裁定或替换模块时，原始备注、署名和当时选定的实例仍可追溯。
const VIEWER_IMPORTS: &str = "
CREATE TABLE IF NOT EXISTS viewer_imports (
    id INTEGER PRIMARY KEY,
    project_id TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    kind TEXT NOT NULL CHECK (kind IN ('review', 'blocks')),
    imported_by TEXT NOT NULL,
    imported_at TEXT NOT NULL,
    body TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS viewer_imports_project ON viewer_imports(project_id, kind, id);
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
    // v2 加导入归属停用标记；v3 曾加逐页问答表 agent_turns；v4 新增对话各表并给页面加版本；
    // v5 删去 agent_turns；v6 加项目文件夹和指认的文件用处。新增的表已由上面的建表语句补齐，
    // 这里只补旧表的列、删旧表。
    let (needs_ingest_column, needs_page_version, needs_project_folder) = match found.as_deref() {
        None | Some("1") => (true, true, true),
        Some("2") | Some("3") => (false, true, true),
        Some("4") | Some("5") => (false, false, true),
        Some("6" | "7") => (false, false, false),
        Some(VERSION) => return Ok(()),
        Some(other) => {
            return Err(StoreError::Invalid(format!(
                "数据库结构版本是 {other}，本程序只认 {VERSION}"
            )));
        }
    };
    let tx = db.unchecked_transaction()?;
    if needs_ingest_column {
        tx.execute_batch(
            "ALTER TABLE projects ADD COLUMN ingest_superseded INTEGER NOT NULL DEFAULT 0;",
        )?;
    }
    if needs_page_version {
        tx.execute_batch(PAGE_VERSION)?;
    }
    if needs_project_folder {
        tx.execute_batch(PROJECT_FOLDER)?;
    }
    if found.as_deref() != Some("7") {
        tx.execute_batch(ROLE_EVIDENCE)?;
        tx.execute_batch("DROP TABLE IF EXISTS agent_turns;")?;
    }
    tx.execute_batch(VIEWER_IMPORTS)?;
    set_version(&tx)?;
    tx.commit()?;
    Ok(())
}

fn set_version(db: &Connection) -> Result<()> {
    db.execute(
        "INSERT INTO meta (key, value) VALUES ('schema', ?1)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        [VERSION],
    )?;
    Ok(())
}
