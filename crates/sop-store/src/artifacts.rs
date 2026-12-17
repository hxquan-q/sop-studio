//! 对话产物按摘要存放，只有已发布的本项目事件能够授权下载。
use std::fs;
use std::io::{Read, Write};
use std::path::PathBuf;

use rusqlite::{OptionalExtension, params};
use sop_model::StudioArtifact;
use tempfile::NamedTempFile;

use crate::error::{Result, StoreError, io_at};
use crate::store::{Store, check_id, from_json, sha256_hex};

fn invalid() -> StoreError {
    StoreError::Integrity("对话产物与记录不符".into())
}

impl Store {
    fn artifact_path(&self, id: &str, digest: &str, create: bool) -> Result<PathBuf> {
        check_id(id)?;
        if digest.len() != 64 || !digest.bytes().all(|ch| ch.is_ascii_hexdigit()) {
            return Err(invalid());
        }
        let base = self.root().join("artifacts");
        let project = base.join(id);
        for dir in [&base, &project] {
            if create
                && let Err(e) = fs::create_dir(dir)
                && e.kind() != std::io::ErrorKind::AlreadyExists
            {
                return Err(io_at(dir)(e));
            }
            if !dir.symlink_metadata().is_ok_and(|m| m.is_dir()) {
                return Err(invalid());
            }
        }
        Ok(project.join(digest))
    }

    /// 先写不可变快照。工具与产物事件在同一事务里发布，失败的快照无下载入口。
    pub fn stage_artifact(&self, artifact: &StudioArtifact, bytes: &[u8]) -> Result<()> {
        if bytes.is_empty()
            || bytes.len() as u64 != artifact.size
            || sha256_hex(bytes) != artifact.sha256
        {
            return Err(invalid());
        }
        let path = self.artifact_path(&artifact.project_id, &artifact.sha256, true)?;
        let mut temp =
            NamedTempFile::new_in(path.parent().ok_or_else(invalid)?).map_err(io_at(&path))?;
        temp.write_all(bytes).map_err(io_at(&path))?;
        temp.as_file().sync_all().map_err(io_at(&path))?;
        match temp.persist_noclobber(&path) {
            Ok(_) => Ok(()),
            Err(e) if e.error.kind() == std::io::ErrorKind::AlreadyExists => {
                self.read_artifact(artifact).map(|_| ())
            }
            Err(e) => Err(io_at(&path)(e.error)),
        }
    }

    fn read_artifact(&self, artifact: &StudioArtifact) -> Result<Vec<u8>> {
        let path = self.artifact_path(&artifact.project_id, &artifact.sha256, false)?;
        let meta = path.symlink_metadata().map_err(io_at(&path))?;
        if !meta.is_file() || meta.len() != artifact.size {
            return Err(invalid());
        }
        let mut bytes = Vec::new();
        fs::File::open(&path)
            .map_err(io_at(&path))?
            .take(artifact.size.saturating_add(1))
            .read_to_end(&mut bytes)
            .map_err(io_at(&path))?;
        if sha256_hex(&bytes) != artifact.sha256 {
            return Err(invalid());
        }
        Ok(bytes)
    }

    pub fn artifacts(&self, id: &str) -> Result<Vec<StudioArtifact>> {
        self.project(id)?;
        let mut query = self.db.prepare(
            "SELECT json_extract(body, '$.body.artifact') FROM events
             WHERE json_extract(body, '$.body.kind') = 'artifact'
               AND json_extract(body, '$.body.artifact.projectId') = ?1
             ORDER BY rowid DESC LIMIT 100",
        )?;
        let rows = query.query_map([id], |r| r.get::<_, String>(0))?;
        rows.map(|row| from_json(&row?)).collect()
    }

    pub fn artifact_bytes(&self, id: &str, sha: &str) -> Result<(StudioArtifact, Vec<u8>)> {
        let raw: String = self
            .db
            .query_row(
                "SELECT json_extract(body, '$.body.artifact') FROM events
             WHERE json_extract(body, '$.body.kind') = 'artifact'
               AND json_extract(body, '$.body.artifact.projectId') = ?1
               AND json_extract(body, '$.body.artifact.sha256') = ?2
             ORDER BY rowid DESC LIMIT 1",
                params![id, sha],
                |row| row.get(0),
            )
            .optional()?
            .ok_or_else(|| StoreError::NotFound("对话产物".into()))?;
        let artifact: StudioArtifact = from_json(&raw)?;
        let bytes = self.read_artifact(&artifact)?;
        Ok((artifact, bytes))
    }
}
