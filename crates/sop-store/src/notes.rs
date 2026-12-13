//! 每个项目一份可续写的工作草稿。正文存为不可改写的 UTF-8 快照，不属于原件或工作簿修订。

use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};
use sop_model::Actor;
use tempfile::NamedTempFile;

use crate::error::{Result, StoreError, io_at};
use crate::review::required;
use crate::store::{Store, from_json, now, sha256_hex, to_json};

const LIMIT: usize = 32 * 1024;

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectNote {
    pub version: u32,
    pub sha256: String,
    pub turn_id: String,
    pub actor: Actor,
    pub rationale: String,
    pub at: String,
}

impl ProjectNote {
    pub fn path(&self) -> String {
        format!("agent-notes/{}.txt", self.sha256)
    }
}

fn invalid() -> StoreError {
    StoreError::Integrity("工作笔记的文件或目录已被改动".into())
}

impl Store {
    fn note_dir(&self, id: &str, create: bool) -> Result<PathBuf> {
        let project = self.project_dir(id)?;
        let dir = project.join("agent-notes");
        for path in [self.root().join("projects"), project, dir.clone()] {
            if create
                && let Err(e) = fs::create_dir(&path)
                && e.kind() != std::io::ErrorKind::AlreadyExists
            {
                return Err(io_at(Path::new("agent-notes"))(e));
            }
            if !path.symlink_metadata().is_ok_and(|m| m.is_dir()) {
                return Err(invalid());
            }
        }
        Ok(dir)
    }

    pub(crate) fn note_bytes(&self, id: &str, rel: &Path) -> Result<Vec<u8>> {
        let sha = rel
            .file_stem()
            .and_then(|s| s.to_str())
            .ok_or_else(invalid)?;
        if sha.len() != 64
            || !sha.bytes().all(|b| b.is_ascii_hexdigit())
            || rel != Path::new(&format!("agent-notes/{sha}.txt"))
        {
            return Err(StoreError::NotFound("工作笔记".into()));
        }
        let recorded: bool = self.db.query_row(
            "SELECT EXISTS(SELECT 1 FROM project_notes WHERE project_id = ?1 AND sha256 = ?2)",
            params![id, sha],
            |row| row.get(0),
        )?;
        if !recorded {
            return Err(StoreError::NotFound("工作笔记".into()));
        }
        let path = self.note_dir(id, false)?.join(format!("{sha}.txt"));
        if !path.symlink_metadata().is_ok_and(|m| m.is_file()) {
            return Err(invalid());
        }
        let mut data = Vec::new();
        fs::File::open(path)
            .map_err(io_at(rel))?
            .take(LIMIT as u64 + 1)
            .read_to_end(&mut data)
            .map_err(io_at(rel))?;
        if data.len() > LIMIT || sha256_hex(&data) != sha {
            return Err(invalid());
        }
        Ok(data)
    }

    pub fn project_note(&self, id: &str) -> Result<Option<(ProjectNote, String)>> {
        let row: Option<String> = self
            .db
            .query_row(
                "SELECT body FROM project_notes WHERE project_id = ?1 ORDER BY version DESC LIMIT 1",
                [id],
                |row| row.get(0),
            )
            .optional()?;
        let Some(body) = row else { return Ok(None) };
        let note: ProjectNote = from_json(&body)?;
        let bytes = self.note_bytes(id, Path::new(&note.path()))?;
        Ok(Some((
            note,
            String::from_utf8(bytes).map_err(|_| invalid())?,
        )))
    }

    pub fn write_project_note(
        &mut self,
        id: &str,
        turn_id: &str,
        base_version: u32,
        text: &str,
        rationale: &str,
    ) -> Result<ProjectNote> {
        if text.trim().is_empty() || text.len() > LIMIT || text.contains('\0') {
            return Err(StoreError::Invalid(
                "工作笔记须为非空 UTF-8 文本，最多 32 KiB".into(),
            ));
        }
        let rationale = required(rationale, "笔记依据")?;
        if rationale.len() > 1024 {
            return Err(StoreError::Invalid("笔记依据最多 1 KiB".into()));
        }
        self.atomic(|s| {
            let turn = s.turn(turn_id)?;
            if turn.outcome.is_some()
                || s.turn_stop_requested(turn_id)?
                || s.conversation(&turn.conversation_id)?.project_id.as_deref() != Some(id)
            {
                return Err(StoreError::Conflict(
                    "工作笔记所属的项目或轮次已变化".into(),
                ));
            }
            let current = s.project_note(id)?;
            if current.as_ref().map_or(0, |(n, _)| n.version) != base_version {
                return Err(StoreError::Conflict(
                    "笔记已更新，请先 read_note 再改".into(),
                ));
            }
            if let Some((note, old)) = current
                && old == text
                && note.rationale == rationale
            {
                return Ok(note);
            }
            let note = ProjectNote {
                version: base_version.checked_add(1).ok_or_else(invalid)?,
                sha256: sha256_hex(text.as_bytes()),
                turn_id: turn_id.into(),
                actor: Actor::Agent { model: turn.model },
                rationale,
                at: now()?,
            };
            s.db.execute(
                "INSERT INTO project_notes(project_id,version,sha256,body) VALUES (?1,?2,?3,?4)",
                params![id, note.version, note.sha256, to_json(&note)?],
            )?;
            let dir = s.note_dir(id, true)?;
            let rel = note.path();
            let io = |e| io_at(Path::new(&rel))(e);
            let mut tmp = NamedTempFile::new_in(&dir).map_err(io)?;
            tmp.write_all(text.as_bytes()).map_err(io)?;
            tmp.as_file().sync_all().map_err(io)?;
            let path = dir.join(format!("{}.txt", note.sha256));
            if let Err(e) = tmp.persist_noclobber(path) {
                if e.error.kind() != std::io::ErrorKind::AlreadyExists {
                    return Err(io(e.error));
                }
                // 只复用逐字节相同的快照；也能接续上次未提交的落盘。
                if s.note_bytes(id, Path::new(&rel))? != text.as_bytes() {
                    return Err(invalid());
                }
            }
            // 提交 SQLite 版本前先落盘快照文件名和可能新建的各级目录项。
            #[cfg(unix)]
            for folder in dir.ancestors() {
                fs::File::open(folder.join("."))
                    .and_then(|directory| directory.sync_all())
                    .map_err(io)?;
                if folder == s.root() {
                    break;
                }
            }
            Ok(note)
        })
    }
}
