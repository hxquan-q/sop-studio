//! 存储的主体：打开数据库、读写公司库、项目、工序页和修订文件。

use std::fmt::Write as _;
use std::fs;
use std::path::{Component, Path, PathBuf};

use rusqlite::{Connection, OptionalExtension, params};
use serde::Serialize;
use serde::de::DeserializeOwned;
use sha2::{Digest, Sha256};
use sop_model::{
    Actor, AuditResult, CompanyLibrary, Confirmation, FileDiff, Page, PageConflict, Project,
    ReviewHistory, ReviewState, Revision, Signature, StoredFile, VersionedPage,
};
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;

use crate::error::{Result, StoreError, io_at};
use crate::review::gates;
use crate::schema::migrate;

/// 一个工作目录下的全部数据：`studio.sqlite`、`library/` 和 `projects/`。
pub struct Store {
    pub(crate) root: PathBuf,
    pub(crate) db: Connection,
}

/// 内容摘要，小写十六进制。
pub fn sha256_hex(bytes: &[u8]) -> String {
    hex(&Sha256::digest(bytes))
}

pub(crate) fn hex(digest: &[u8]) -> String {
    let mut out = String::with_capacity(digest.len() * 2);
    for b in digest {
        let _ = write!(out, "{b:02x}");
    }
    out
}

pub(crate) fn now() -> Result<String> {
    OffsetDateTime::now_utc()
        .format(&Rfc3339)
        .map_err(|e| StoreError::Invalid(format!("时间格式化失败：{e}")))
}

pub(crate) fn to_json<T: Serialize>(value: &T) -> Result<String> {
    Ok(serde_json::to_string(value)?)
}

pub(crate) fn from_json<T: DeserializeOwned>(text: &str) -> Result<T> {
    Ok(serde_json::from_str(text)?)
}

/// 项目编号只允许字母、数字和 `._-`，并且不以点开头，直接用作目录名。
pub(crate) fn check_id(id: &str) -> Result<()> {
    let ok = !id.is_empty()
        && !id.starts_with('.')
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'));
    if ok {
        Ok(())
    } else {
        Err(StoreError::Invalid(format!(
            "项目编号「{id}」只能包含字母、数字和 . _ -，且不能以点开头"
        )))
    }
}

/// 相对路径只能由普通目录名组成，不能跳出所在目录。
pub(crate) fn safe_rel(rel: &str) -> Result<&Path> {
    let path = Path::new(rel);
    let ok = !rel.is_empty() && path.components().all(|c| matches!(c, Component::Normal(_)));
    if ok {
        Ok(path)
    } else {
        Err(StoreError::Invalid(format!("文件路径「{rel}」不合法")))
    }
}

impl Store {
    /// 打开或新建工作目录。
    pub fn open(root: impl Into<PathBuf>) -> Result<Self> {
        let root = root.into();
        fs::create_dir_all(&root).map_err(io_at(&root))?;
        let db = Connection::open(root.join("studio.sqlite"))?;
        migrate(&db)?;
        Ok(Self { root, db })
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// SolidCraft 读装配结果的缓存目录；同一 STEP 再次新建项目时不必重读。
    pub fn solidcraft_cache(&self) -> PathBuf {
        self.root.join("cache").join("solidcraft")
    }

    pub fn library(&self) -> Result<CompanyLibrary> {
        let body: Option<String> = self
            .db
            .query_row("SELECT body FROM library WHERE id = 1", [], |r| r.get(0))
            .optional()?;
        let body = body.ok_or_else(|| StoreError::NotFound("公司库".into()))?;
        let mut library: CompanyLibrary = from_json(&body)?;
        for layout in &mut library.layouts {
            if layout.map.steps_capacity.is_none() {
                layout.map.steps_capacity = self.archived_step_capacity(layout);
            }
        }
        Ok(library)
    }

    /// 旧库（含原装 A3）从已归档且仍匹配摘要的母版恢复步骤容量，不改写历史库或工作簿。
    fn archived_step_capacity(
        &self,
        layout: &sop_model::Layout,
    ) -> Option<sop_model::StepCapacity> {
        let filename = layout
            .template_file
            .strip_prefix("templates/")?
            .strip_suffix(".xlsx")?;
        let (_, digest) = filename.rsplit_once('-')?;
        if digest.len() != 12 || !digest.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            return None;
        }
        let path = self.library_file(&layout.template_file).ok()?;
        let bytes = fs::read(path).ok()?;
        if crate::layout_draft::template_rel(&layout.id, &bytes) != layout.template_file {
            return None;
        }
        sop_writer::Template::open(&bytes)
            .ok()?
            .step_capacity(layout)
            .ok()
            .flatten()
    }

    pub fn put_library(&self, library: &CompanyLibrary) -> Result<()> {
        save_library(&self.db, library)
    }

    pub fn projects(&self) -> Result<Vec<Project>> {
        let mut stmt = self.db.prepare("SELECT body FROM projects ORDER BY id")?;
        let rows = stmt.query_map([], |r| r.get::<_, String>(0))?;
        let mut out = Vec::new();
        for body in rows {
            out.push(from_json(&body?)?);
        }
        Ok(out)
    }

    pub fn project(&self, id: &str) -> Result<Project> {
        let body: Option<String> = self
            .db
            .query_row("SELECT body FROM projects WHERE id = ?1", [id], |r| {
                r.get(0)
            })
            .optional()?;
        match body {
            Some(b) => from_json(&b),
            None => Err(StoreError::NotFound(format!("项目 {id}"))),
        }
    }

    /// 整体写入项目和它的工序页，页序按切片顺序。
    pub fn put_project(&mut self, project: &Project, pages: &[Page]) -> Result<()> {
        check_id(&project.id)?;
        let tx = self.db.transaction()?;
        save_project(&tx, project)?;
        save_pages(&tx, &project.id, pages)?;
        tx.commit()?;
        Ok(())
    }

    pub fn pages(&self, id: &str) -> Result<Vec<Page>> {
        self.bodies(
            "SELECT body FROM pages WHERE project_id = ?1 ORDER BY ord",
            id,
        )
    }

    pub fn page(&self, id: &str, page_id: &str) -> Result<Page> {
        let body: Option<String> = self
            .db
            .query_row(
                "SELECT body FROM pages WHERE project_id = ?1 AND page_id = ?2",
                [id, page_id],
                |r| r.get(0),
            )
            .optional()?;
        match body {
            Some(b) => from_json(&b),
            None => Err(StoreError::NotFound(format!("工序页 {page_id}"))),
        }
    }

    /// 工序页和它当前的版本。
    pub fn versioned_page(&self, id: &str, page_id: &str) -> Result<VersionedPage> {
        let row: Option<(String, i64)> = self
            .db
            .query_row(
                "SELECT body, version FROM pages WHERE project_id = ?1 AND page_id = ?2",
                [id, page_id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        match row {
            Some((body, version)) => Ok(VersionedPage {
                page: from_json(&body)?,
                version: uint(version)?,
            }),
            None => Err(StoreError::NotFound(format!("工序页 {page_id}"))),
        }
    }

    pub(crate) fn bodies<T: DeserializeOwned>(&self, sql: &str, id: &str) -> Result<Vec<T>> {
        let mut stmt = self.db.prepare(sql)?;
        let rows = stmt.query_map([id], |r| r.get::<_, String>(0))?;
        let mut out = Vec::new();
        for body in rows {
            out.push(from_json(&body?)?);
        }
        Ok(out)
    }

    pub(crate) fn library_file(&self, rel: &str) -> Result<PathBuf> {
        Ok(self.root.join("library").join(safe_rel(rel)?))
    }

    pub fn project_dir(&self, id: &str) -> Result<PathBuf> {
        check_id(id)?;
        Ok(self.root.join("projects").join(id))
    }

    /// 项目目录下的文件，如配图 `media/A05-0.png`。
    pub fn project_file(&self, id: &str, rel: &str) -> Result<PathBuf> {
        Ok(self.project_dir(id)?.join(safe_rel(rel)?))
    }

    /// 应用的普通文件链接也不能绕过工作簿归档校验。
    pub fn project_download_bytes(&self, id: &str, rel: &str) -> Result<Vec<u8>> {
        let rel = safe_rel(rel)?;
        let folder = rel
            .iter()
            .next()
            .and_then(|s| s.to_str())
            .unwrap_or_default()
            .trim_end_matches(['.', ' ']);
        if folder.eq_ignore_ascii_case("agent-notes") {
            return self.note_bytes(id, rel);
        }
        if folder.eq_ignore_ascii_case("revisions") {
            let revision = self
                .revisions(id)?
                .into_iter()
                .find(|revision| Path::new(&revision.file.path) == rel)
                .ok_or_else(|| StoreError::NotFound("此工作簿的归档修订".into()))?;
            return self.checked_revision_data(id, &revision);
        }
        let path = self.project_dir(id)?.join(rel);
        fs::read(&path).map_err(|source| match source.kind() {
            std::io::ErrorKind::NotFound => StoreError::NotFound(format!("文件 {}", rel.display())),
            _ => io_at(&path)(source),
        })
    }

    pub fn revisions(&self, id: &str) -> Result<Vec<Revision>> {
        self.bodies(
            "SELECT body FROM revisions WHERE project_id = ?1 ORDER BY number",
            id,
        )
    }

    pub fn revision(&self, id: &str, number: u32) -> Result<Revision> {
        let body: Option<String> = self
            .db
            .query_row(
                "SELECT body FROM revisions WHERE project_id = ?1 AND number = ?2",
                params![id, number],
                |r| r.get(0),
            )
            .optional()?;
        match body {
            Some(b) => from_json(&b),
            None => Err(StoreError::NotFound(format!("修订 {number}"))),
        }
    }

    pub fn latest_revision(&self, id: &str) -> Result<Option<Revision>> {
        let body: Option<String> = self
            .db
            .query_row(
                "SELECT body FROM revisions WHERE project_id = ?1 ORDER BY number DESC LIMIT 1",
                [id],
                |r| r.get(0),
            )
            .optional()?;
        body.map(|b| from_json(&b)).transpose()
    }

    /// 修订文件的字节；读出后重算摘要，与记录不符即报错。
    pub fn revision_bytes(&self, id: &str, number: u32) -> Result<(Revision, Vec<u8>)> {
        let rev = self.revision(id, number)?;
        let bytes = self.checked_revision_data(id, &rev)?;
        Ok((rev, bytes))
    }

    pub(crate) fn checked_revision_data(&self, id: &str, rev: &Revision) -> Result<Vec<u8>> {
        let path = self
            .project_file(id, &rev.file.path)
            .map_err(|_| StoreError::RevisionMismatch(rev.number))?;
        let bytes = fs::read(path).map_err(|source| StoreError::RevisionUnavailable {
            number: rev.number,
            source,
        })?;
        if sha256_hex(&bytes) != rev.file.sha256 {
            return Err(StoreError::RevisionMismatch(rev.number));
        }
        Ok(bytes)
    }

    /// 按摘要存一个修订文件，同一内容只存一份，已存的文件不再改写。
    pub(crate) fn store_file(&self, id: &str, bytes: &[u8]) -> Result<StoredFile> {
        let sha = sha256_hex(bytes);
        let rel = format!("revisions/{sha}.xlsx");
        let path = self.project_file(id, &rel)?;
        let size =
            u32::try_from(bytes.len()).map_err(|_| StoreError::Invalid("文件超过 4 GB".into()))?;
        if path.exists() {
            let existing = fs::read(&path).map_err(io_at(&path))?;
            if existing != bytes {
                return Err(StoreError::Integrity(format!("{rel} 已存在但内容不同")));
            }
        } else {
            let dir = self.project_file(id, "revisions")?;
            fs::create_dir_all(&dir).map_err(io_at(&dir))?;
            let tmp = dir.join(format!(".{sha}.tmp"));
            fs::write(&tmp, bytes).map_err(io_at(&tmp))?;
            fs::rename(&tmp, &path).map_err(io_at(&path))?;
        }
        Ok(StoredFile {
            path: rel,
            sha256: sha,
            size,
        })
    }

    /// 修订、差异、复审、确认和署名的全部记录。
    pub fn review(&self, id: &str) -> Result<ReviewHistory> {
        self.project(id)?;
        let subject = self
            .pages(id)?
            .first()
            .map(|p| p.document.number.trim().to_owned())
            .unwrap_or_default();
        let diffs: Vec<FileDiff> = self.bodies(
            "SELECT body FROM diffs WHERE project_id = ?1 ORDER BY to_rev",
            id,
        )?;
        let audits: Vec<AuditResult> = self.bodies(
            "SELECT body FROM audits WHERE project_id = ?1 ORDER BY revision",
            id,
        )?;
        let confirmations: Vec<Confirmation> = self.bodies(
            "SELECT body FROM confirmations WHERE project_id = ?1 ORDER BY rowid",
            id,
        )?;
        let signatures: Vec<Signature> = self.bodies(
            "SELECT body FROM signatures WHERE project_id = ?1 ORDER BY revision, rowid",
            id,
        )?;
        Ok(ReviewHistory {
            subject,
            revisions: self.revisions(id)?,
            diffs,
            audits,
            confirmations,
            signatures,
        })
    }

    /// 复审记录加上每个修订能否署名。
    pub fn review_state(&self, id: &str) -> Result<ReviewState> {
        let mut state = self.review_with_gates(id)?;
        state.workbook_freshness = Some(self.workbook_freshness(id, &state.history.revisions)?);
        Ok(state)
    }

    pub(crate) fn review_with_gates(&self, id: &str) -> Result<ReviewState> {
        let mut history = self.review(id)?;
        self.refresh_draft_gate(id, &mut history)?;
        let mut gates = gates(&history);
        self.hold_for_comments(id, &mut gates)?;
        Ok(ReviewState {
            history,
            gates,
            workbook_freshness: None,
        })
    }
}

pub(crate) fn save_library(db: &Connection, library: &CompanyLibrary) -> Result<()> {
    db.execute(
        "INSERT INTO library (id, body, updated_at) VALUES (1, ?1, ?2)
         ON CONFLICT(id) DO UPDATE SET body = excluded.body, updated_at = excluded.updated_at",
        params![to_json(library)?, now()?],
    )?;
    Ok(())
}

pub(crate) fn save_project(db: &Connection, project: &Project) -> Result<()> {
    db.execute(
        "INSERT INTO projects (id, body, updated_at, folder) VALUES (?1, ?2, ?3, ?4)
         ON CONFLICT(id) DO UPDATE SET body = excluded.body, updated_at = excluded.updated_at,
             folder = excluded.folder",
        params![
            project.id,
            to_json(project)?,
            now()?,
            project.folder.as_deref().map(folder_key)
        ],
    )?;
    Ok(())
}

/// 比较项目文件夹用的键：Windows 的路径不分大小写。
pub(crate) fn folder_key(folder: &str) -> String {
    if cfg!(windows) {
        folder.to_lowercase()
    } else {
        folder.to_owned()
    }
}

/// 整体换掉项目的工序页。留下的页版本加一，新列表里没有的页删掉。
pub(crate) fn save_pages(db: &Connection, id: &str, pages: &[Page]) -> Result<()> {
    let existing: Vec<String> = {
        let mut stmt = db.prepare("SELECT page_id FROM pages WHERE project_id = ?1")?;
        let rows = stmt.query_map([id], |r| r.get(0))?;
        rows.collect::<rusqlite::Result<_>>()?
    };
    for old in &existing {
        if !pages.iter().any(|p| &p.id == old) {
            db.execute(
                "DELETE FROM pages WHERE project_id = ?1 AND page_id = ?2",
                [id, old.as_str()],
            )?;
        }
    }
    let at = now()?;
    let writer = to_json(&Actor::Studio)?;
    for (ord, page) in pages.iter().enumerate() {
        check_page(page)?;
        let ord = i64::try_from(ord).map_err(|_| StoreError::Invalid("工序页过多".into()))?;
        db.execute(
            "INSERT INTO pages (project_id, page_id, ord, body, updated_at, writer)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)
             ON CONFLICT(project_id, page_id) DO UPDATE SET
                 ord = excluded.ord, body = excluded.body, updated_at = excluded.updated_at,
                 version = pages.version + 1, writer = excluded.writer, writer_turn = NULL",
            params![id, page.id, ord, to_json(page)?, at, writer],
        )?;
    }
    Ok(())
}

/// 配图路径会拼到项目目录下读取，入库前确认它不会跳出项目目录。
fn check_page(page: &Page) -> Result<()> {
    for panel in &page.panels {
        safe_rel(&panel.image)?;
    }
    Ok(())
}

/// 改写一张已有的工序页，返回新版本。带了 `base` 而页面已不是这个版本时拒绝。
pub(crate) fn save_page(
    db: &Connection,
    id: &str,
    page: &Page,
    writer: &Actor,
    turn: Option<&str>,
    base: Option<u64>,
) -> Result<u64> {
    check_page(page)?;
    let base = base.map(sql_int).transpose()?;
    let version: Option<i64> = db
        .query_row(
            "UPDATE pages SET body = ?3, updated_at = ?4, version = version + 1,
                 writer = ?5, writer_turn = ?6
             WHERE project_id = ?1 AND page_id = ?2 AND (?7 IS NULL OR version = ?7)
             RETURNING version",
            params![
                id,
                page.id,
                to_json(page)?,
                now()?,
                to_json(writer)?,
                turn,
                base
            ],
            |r| r.get(0),
        )
        .optional()?;
    match version {
        Some(v) => uint(v),
        None => Err(page_conflict(db, id, &page.id)?),
    }
}

/// 页面写不进去时的原因：页不存在，或已被别人改过。
pub(crate) fn page_conflict(db: &Connection, id: &str, page_id: &str) -> Result<StoreError> {
    let row: Option<(i64, Option<String>, Option<String>)> = db
        .query_row(
            "SELECT version, writer, writer_turn FROM pages WHERE project_id = ?1 AND page_id = ?2",
            [id, page_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()?;
    let Some((version, writer, turn)) = row else {
        return Ok(StoreError::NotFound(format!("工序页 {page_id}")));
    };
    let by = match writer {
        Some(w) => from_json(&w)?,
        None => Actor::Studio,
    };
    let turn_seq = match turn {
        Some(t) => db
            .query_row("SELECT seq FROM turns WHERE id = ?1", [t], |r| r.get(0))
            .optional()?,
        None => None,
    };
    Ok(StoreError::PageConflict(PageConflict {
        page_id: page_id.to_string(),
        version: uint(version)?,
        by,
        turn_seq,
    }))
}

/// SQLite 只存有符号整数。
pub(crate) fn sql_int(v: u64) -> Result<i64> {
    i64::try_from(v).map_err(|_| StoreError::Invalid(format!("数值 {v} 超出范围")))
}

pub(crate) fn uint(v: i64) -> Result<u64> {
    u64::try_from(v).map_err(|_| StoreError::Invalid(format!("数值 {v} 不能为负")))
}
