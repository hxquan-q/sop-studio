//! Agent 提出的生产物料清单行与 STEP 实例关联，独立于导入匹配、分料和工序选件。

use std::collections::{HashMap, HashSet};

use rusqlite::params;
use sop_ingest::apply_reviews;
use sop_model::{Actor, MaterialProposal, MaterialProposalDraft};

use crate::bom_review::overruled;
use crate::folder::digest;
use crate::store::{now, to_json};
use crate::{IngestRecord, Result, Store, StoreError, sha256_hex};

impl Store {
    /// 执行者由工具席位提供。同一行重提时整体替换，释放不再认领的实例。
    pub fn propose_material(
        &mut self,
        id: &str,
        cid: &str,
        actor: &Actor,
        proposal: MaterialProposalDraft,
    ) -> Result<MaterialProposal> {
        let tx = self.db.unchecked_transaction()?;
        if self.conversation(cid)?.project_id.as_deref() != Some(id) {
            return Err(StoreError::Conflict("对话不属于该材料关联项目".into()));
        }
        if !matches!(actor, Actor::Agent { .. }) {
            return Err(StoreError::Invalid(
                "物料关联草稿只能由主 Agent 提交".into(),
            ));
        }
        let reason = proposal.reason.trim();
        if reason.is_empty() {
            return Err(StoreError::Invalid("缺少材料关联的判断理由".into()));
        }

        let (mut record, step_sha256) = self.material_sources(id)?;
        if step_sha256 != proposal.step_sha256 {
            return Err(StoreError::Conflict(
                "调查所用 STEP 不是当前归档原件".into(),
            ));
        }
        let current = self.stored_material_proposals(id)?;
        if proposal.occurrences.is_empty() && !current.iter().any(|p| p.bom_row == proposal.bom_row)
        {
            return Err(StoreError::Invalid("该行没有可撤回的物料关联草稿".into()));
        }
        let draft = MaterialProposal {
            id: tx.query_row("SELECT lower(hex(randomblob(16)))", [], |row| row.get(0))?,
            project_id: id.to_owned(),
            bom_row: proposal.bom_row,
            bom_evidence_sha256: bom_evidence(&record, proposal.bom_row)?,
            step_sha256,
            occurrences: proposal.occurrences,
            reason: reason.to_owned(),
            actor: actor.clone(),
            conversation_id: cid.to_owned(),
            at: now()?,
        };
        let reviews = self.current_bom_reviews(id)?;
        if !draft.occurrences.is_empty()
            && reviews
                .iter()
                .any(|review| overruled(review, draft.bom_row, &draft.occurrences))
        {
            return Err(StoreError::Conflict(
                "工程师已经裁定过该行或这些实例，不能再用草稿改动；请把依据告诉工程师".into(),
            ));
        }
        apply_reviews(&mut record.matches, &reviews);
        let others = current.iter().filter(|p| p.bom_row != draft.bom_row);
        check_claims(&record, others.chain([&draft]))?;
        tx.execute(
            "INSERT INTO material_proposals (project_id, bom_row, body) VALUES (?1, ?2, ?3)
             ON CONFLICT(project_id, bom_row) DO UPDATE SET body = excluded.body",
            params![draft.project_id, draft.bom_row, to_json(&draft)?],
        )?;
        tx.commit()?;
        Ok(draft)
    }

    /// 按主表行号返回当前草稿；原件、解析行或未匹配实例有变时不沿用旧证据。
    pub fn material_proposals(&self, project_id: &str) -> Result<Vec<MaterialProposal>> {
        let drafts = self.stored_material_proposals(project_id)?;
        if drafts.is_empty() {
            return Ok(drafts);
        }
        let (mut record, step_sha256) =
            self.material_sources(project_id)
                .map_err(|error| match error {
                    StoreError::NotFound(_) | StoreError::Io { .. } => {
                        StoreError::Conflict("物料关联原件不可读，请恢复归档后重新核对".into())
                    }
                    other => other,
                })?;
        for draft in &drafts {
            if draft.project_id != project_id
                || draft.step_sha256 != step_sha256
                || draft.bom_evidence_sha256 != bom_evidence(&record, draft.bom_row)?
            {
                return Err(StoreError::Conflict(format!(
                    "生产物料清单第 {} 行的关联草稿与当前归档不符",
                    draft.bom_row
                )));
            }
        }
        apply_reviews(&mut record.matches, &self.current_bom_reviews(project_id)?);
        check_claims(&record, drafts.iter())?;
        Ok(drafts)
    }

    pub(crate) fn stored_material_proposals(
        &self,
        project_id: &str,
    ) -> Result<Vec<MaterialProposal>> {
        // 空路径只保留撤回者和理由，不再占用实例或参与选件。
        let mut drafts: Vec<MaterialProposal> = self.bodies(
            "SELECT body FROM material_proposals WHERE project_id = ?1 ORDER BY bom_row",
            project_id,
        )?;
        drafts.retain(|p| !p.occurrences.is_empty());
        Ok(drafts)
    }

    /// 返回导入记录所指向的归档 BOM 及登记摘要，允许在存储锁外核对内容。
    pub fn bom_source_file(
        &self,
        id: &str,
        record: &IngestRecord,
    ) -> Result<Option<(std::path::PathBuf, String)>> {
        let Some(bom) = &record.bom_source else {
            return Ok(None);
        };
        let rel = format!("sources/{}", bom.path);
        if !record
            .sources
            .iter()
            .any(|s| s.path == rel && s.sha256 == bom.sha256)
        {
            return Err(StoreError::Conflict("BOM 原件与归档摘要不一致".into()));
        }
        Ok(Some((self.project_file(id, &rel)?, bom.sha256.clone())))
    }

    /// 核对归档 STEP 和有 `bom_source` 记录的 BOM，返回导入记录和 STEP 摘要。
    pub fn material_sources(&self, id: &str) -> Result<(IngestRecord, String)> {
        let record = self.ingest_record(id)?;
        if let Some((path, expected)) = self.bom_source_file(id, &record)?
            && digest(&path)? != expected
        {
            return Err(StoreError::Conflict("BOM 原件与归档摘要不一致".into()));
        }
        let (path, step) = self.step_source(id)?;
        if digest(&path)? != step.sha256 {
            return Err(StoreError::Conflict("STEP 原件与归档摘要不一致".into()));
        }
        Ok((record, step.sha256))
    }
}

pub(crate) fn bom_evidence(record: &IngestRecord, row: u32) -> Result<String> {
    let line = record
        .bom_line(None, row)
        .ok_or_else(|| StoreError::NotFound(format!("生产物料清单第 {row} 行")))?;
    Ok(sha256_hex(&serde_json::to_vec(&(
        line,
        record.bom_source.as_ref().map(|source| &source.sha256),
    ))?))
}

pub(crate) fn paths_overlap(a: &str, b: &str) -> bool {
    a == b
        || a.strip_prefix(b).is_some_and(|rest| rest.starts_with('/'))
        || b.strip_prefix(a).is_some_and(|rest| rest.starts_with('/'))
}

/// `record` 已带上工程师的裁定：否认后空出来的实例可以改提给别的行。
pub(crate) fn check_claims<'a>(
    record: &IngestRecord,
    drafts: impl Iterator<Item = &'a MaterialProposal>,
) -> Result<()> {
    let available: HashSet<_> = record
        .matches
        .unmatched_occurrences
        .iter()
        .filter(|o| o.effective_body_count() > 0)
        .map(|o| &o.occurrence_id)
        .collect();
    // 只有同一行的名称弱证据时仍须交工程师指认。跨行争用、版次待核和强证据均不在此放行。
    let mut named = HashMap::new();
    for line in &record.matches.lines {
        for c in &line.candidates {
            if matches!(c.basis, sop_ingest::MatchBasis::Similar { .. }) {
                continue;
            }
            let owner = (c.effective_body_count() > 0
                && matches!(c.basis, sop_ingest::MatchBasis::Name { .. }))
            .then_some(line.row);
            named
                .entry(&c.occurrence_id)
                .and_modify(|row| {
                    if *row != owner {
                        *row = None;
                    }
                })
                .or_insert(owner);
        }
    }
    let mut claimed: Vec<(&str, u32)> = Vec::new();
    for draft in drafts {
        if record
            .matches
            .lines
            .iter()
            .filter(|line| line.row == draft.bom_row)
            .flat_map(|line| &line.candidates)
            .any(|c| {
                c.effective_body_count() > 0
                    && matches!(
                        c.basis,
                        sop_ingest::MatchBasis::Drawing {
                            needs_confirmation: false,
                            ..
                        } | sop_ingest::MatchBasis::ControlledAlias { .. }
                    )
            })
        {
            return Err(StoreError::Invalid(
                "已有完整图号或受控别名的实体候选，不能用草稿替代".into(),
            ));
        }
        for path in &draft.occurrences {
            if !available.contains(path) && named.get(path) != Some(&Some(draft.bom_row)) {
                return Err(StoreError::Invalid(format!(
                    "「{path}」须是有实体（或含子件实体）的未匹配 STEP 实例或仅本行命中的名称候选"
                )));
            }
            if let Some(&(existing, row)) = claimed
                .iter()
                .find(|&&(existing, _)| paths_overlap(existing, path))
            {
                if row == draft.bom_row {
                    return Err(StoreError::Invalid(format!(
                        "STEP 实例「{path}」与同行的「{existing}」重复或存在父子包含"
                    )));
                }
                return Err(StoreError::Conflict(format!(
                    "STEP 实例「{path}」与生产物料清单第 {row} 行草稿的「{existing}」冲突"
                )));
            }
            claimed.push((path.as_str(), draft.bom_row));
        }
    }
    Ok(())
}

#[cfg(test)]
pub(crate) mod tests {
    use std::fs;
    use std::path::Path;

    use serde_json::json;
    use sop_model::{ChatMode, ModelRef};

    use super::*;

    pub(crate) type TestResult<T> = std::result::Result<T, Box<dyn std::error::Error>>;

    pub(crate) fn setup(root: &Path) -> TestResult<(Store, String, Actor, MaterialProposalDraft)> {
        let mut store = Store::open(root.join("studio"))?;
        let project = store.open_folder(&root.join("input").to_string_lossy())?;
        let id = &project.id;
        let model = ModelRef {
            provider_id: "test".into(),
            model: "test".into(),
        };
        let chat =
            store.create_conversation("关联", Some(id), ChatMode::Dispatch, model.clone())?;
        let dir = store.project_dir(id)?;
        fs::create_dir_all(dir.join("sources"))?;
        fs::write(dir.join("sources/input.step"), b"step")?;
        fs::write(dir.join("sources/input.xlsx"), b"bom")?;
        let line = |row: u32| {
            json!({
                "row": row, "sequence": row.to_string(), "partNo": row.to_string(),
                "name": "垫片", "quantity": {"kind": "count", "value": 4},
                "unit": "件", "keyMaterial": false,
                "source": {"kind": "bom", "reference": format!("第 {row} 行")}
            })
        };
        let archive = json!({
            "geometry": {"kind": "step", "index": 0},
            "sources": [
                {"path": "sources/input.step", "sha256": sha256_hex(b"step"), "size": 4},
                {"path": "sources/input.xlsx", "sha256": sha256_hex(b"bom"), "size": 3}
            ],
            "bomSource": {"path": "input.xlsx", "sha256": sha256_hex(b"bom"), "declarations": {}},
            "bom": [line(4), line(5)], "allocations": [], "findings": [],
            "matches": {"lines": [], "unmatchedOccurrences": [
                {"occurrenceId": "1/2", "path": [], "componentName": "甲", "bodies": ["a"]},
                {"occurrenceId": "1/3", "path": [], "componentName": "乙", "bodies": ["b"]},
                {"occurrenceId": "1", "path": [], "componentName": "装配", "bodies": []}
            ]}
        });
        fs::write(dir.join("ingest.json"), serde_json::to_vec(&archive)?)?;
        let draft = MaterialProposalDraft {
            step_sha256: sha256_hex(b"step"),
            bom_row: 4,
            occurrences: vec!["1/2".into(), "1/3".into()],
            reason: "装配层级和形状一致".into(),
        };
        Ok((store, chat.id, Actor::Agent { model }, draft))
    }

    #[test]
    fn correction_releases_only_removed_paths_and_keeps_ingest_unchanged() -> TestResult<()> {
        let root = tempfile::tempdir()?;
        let (mut store, cid, actor, mut draft) = setup(root.path())?;
        let id = store
            .conversation(&cid)?
            .project_id
            .ok_or("测试对话未绑定项目")?;
        let original = store.ingest_record(&id)?;
        let first = store.propose_material(&id, &cid, &actor, draft.clone())?;
        assert_eq!(first.actor, actor);
        assert_eq!(first.conversation_id, cid);
        assert!(!first.at.is_empty());
        assert_eq!(first.step_sha256, sha256_hex(b"step"));
        assert_eq!(
            first.bom_evidence_sha256,
            sha256_hex(&serde_json::to_vec(&(
                &original.bom[0],
                sha256_hex(b"bom")
            ))?)
        );
        let mut other = draft.clone();
        other.bom_row = 5;
        other.occurrences = vec!["1/3".into()];
        assert!(matches!(
            store.propose_material(&id, &cid, &actor, other.clone()),
            Err(StoreError::Conflict(_))
        ));
        assert_eq!(store.material_proposals(&id)?, vec![first]);
        draft.occurrences.truncate(1);
        let corrected = store.propose_material(&id, &cid, &actor, draft.clone())?;
        let second = store.propose_material(&id, &cid, &actor, other.clone())?;
        assert_eq!(store.material_proposals(&id)?, vec![corrected, second]);
        draft.occurrences.clear();
        draft.reason = "撤回错误认领".into();
        store.propose_material(&id, &cid, &actor, draft)?;
        other.occurrences.push("1/2".into());
        let moved = store.propose_material(&id, &cid, &actor, other)?;
        assert_eq!(store.material_proposals(&id)?, vec![moved]);
        assert_eq!(store.ingest_record(&id)?, original);
        Ok(())
    }

    #[test]
    fn only_an_exclusive_name_candidate_with_a_body_can_be_proposed() -> TestResult<()> {
        let root = tempfile::tempdir()?;
        let (mut store, cid, actor, mut draft) = setup(root.path())?;
        let id = store.conversation(&cid)?.project_id.ok_or("未绑定")?;
        let path = store.project_file(&id, "ingest.json")?;
        let mut archive: serde_json::Value = serde_json::from_slice(&fs::read(&path)?)?;
        let candidate = |id: &str, bodies: usize| {
            json!({"occurrenceId":id,"bodyCount":bodies,"path":["垫片"],
                "basis":{"kind":"name","name":"垫片"},"rank":4})
        };
        archive["matches"]["lines"] = json!([
            {"row":4,"candidates":[candidate("2",1),candidate("3",1),candidate("4",0)]},
            {"row":5,"candidates":[candidate("3",1), {"occurrenceId":"2","bodyCount":1,"path":["垫片"],
                "basis":{"kind":"similar","name":true,"size":false},"rank":6}]}
        ]);
        fs::write(path, serde_json::to_vec(&archive)?)?;
        for (row, occurrence) in [(5, "2"), (4, "3"), (5, "3"), (4, "4")] {
            draft.bom_row = row;
            draft.occurrences = vec![occurrence.into()];
            assert!(
                store
                    .propose_material(&id, &cid, &actor, draft.clone())
                    .is_err()
            );
        }
        draft.bom_row = 4;
        draft.occurrences = vec!["2".into()];
        let proposal = store.propose_material(&id, &cid, &actor, draft)?;
        assert_eq!(store.material_proposals(&id)?, [proposal]);
        assert!(store.ingest_record(&id)?.allocations.is_empty());
        Ok(())
    }

    #[test]
    fn rejects_untrusted_provenance_and_invalid_claims() -> TestResult<()> {
        let root = tempfile::tempdir()?;
        let (mut store, cid, actor, draft) = setup(root.path())?;
        let id = store
            .conversation(&cid)?
            .project_id
            .ok_or("测试对话未绑定项目")?;
        for field in [
            "actor",
            "conversationId",
            "bomEvidenceSha256",
            "projectId",
            "id",
        ] {
            let mut forged = serde_json::to_value(&draft)?;
            forged[field] = json!("forged");
            assert!(serde_json::from_value::<MaterialProposalDraft>(forged).is_err());
        }
        let engineer = Actor::Engineer { name: None };
        assert!(
            store
                .propose_material(&id, &cid, &engineer, draft.clone())
                .is_err()
        );
        let wrong = store
            .open_folder(&root.path().join("other").to_string_lossy())?
            .id;
        assert!(matches!(
            store.propose_material(&wrong, &cid, &actor, draft.clone()),
            Err(StoreError::Conflict(_))
        ));
        for paths in [vec![], vec!["2"], vec!["1"], vec!["1/2", "1/2"]] {
            let mut bad = draft.clone();
            bad.occurrences = paths.into_iter().map(String::from).collect();
            assert!(store.propose_material(&id, &cid, &actor, bad).is_err());
        }
        let mut bad = draft.clone();
        bad.reason = "  ".into();
        assert!(store.propose_material(&id, &cid, &actor, bad).is_err());
        let mut bad = draft.clone();
        bad.bom_row = 9;
        assert!(store.propose_material(&id, &cid, &actor, bad).is_err());
        assert!(store.material_proposals(&id)?.is_empty());
        Ok(())
    }

    #[test]
    fn rejects_changed_sources_on_read_and_write() -> TestResult<()> {
        let root = tempfile::tempdir()?;
        let (mut store, cid, actor, draft) = setup(root.path())?;
        let id = store
            .conversation(&cid)?
            .project_id
            .ok_or("测试对话未绑定项目")?;
        store.propose_material(&id, &cid, &actor, draft.clone())?;
        for file in ["sources/input.step", "sources/input.xlsx"] {
            let path = store.project_file(&id, file)?;
            let bytes = fs::read(&path)?;
            fs::write(&path, b"changed")?;
            assert!(matches!(
                store.material_proposals(&id),
                Err(StoreError::Conflict(_))
            ));
            assert!(matches!(
                store.propose_material(&id, &cid, &actor, draft.clone()),
                Err(StoreError::Conflict(_))
            ));
            fs::write(&path, bytes)?;
        }
        let path = store.project_file(&id, "ingest.json")?;
        let mut archive: serde_json::Value = serde_json::from_slice(&fs::read(&path)?)?;
        archive["bom"][0]["name"] = json!("另一种物料");
        fs::write(path, serde_json::to_vec(&archive)?)?;
        assert!(matches!(
            store.material_proposals(&id),
            Err(StoreError::Conflict(_))
        ));
        Ok(())
    }

    #[test]
    fn subassembly_with_subtree_bodies_can_be_proposed_and_blocks_descendant_conflict()
    -> TestResult<()> {
        let root = tempfile::tempdir()?;
        let (mut store, cid, actor, mut draft) = setup(root.path())?;
        let id = store
            .conversation(&cid)?
            .project_id
            .ok_or("测试对话未绑定项目")?;
        let path = store.project_file(&id, "ingest.json")?;
        let mut archive: serde_json::Value = serde_json::from_slice(&fs::read(&path)?)?;
        archive["matches"]["unmatchedOccurrences"] = json!([
            {"occurrenceId": "1", "path": [], "componentName": "子装配", "bodies": [], "subtreeBodyCount": 2},
            {"occurrenceId": "1/2", "path": [], "componentName": "子件甲", "bodies": ["a"], "subtreeBodyCount": 1},
            {"occurrenceId": "9", "path": [], "componentName": "空容器", "bodies": [], "subtreeBodyCount": 0}
        ]);
        fs::write(path, serde_json::to_vec(&archive)?)?;

        draft.occurrences = vec!["9".into()];
        assert!(
            store
                .propose_material(&id, &cid, &actor, draft.clone())
                .is_err()
        );

        draft.occurrences = vec!["1".into(), "1/2".into()];
        assert!(
            store
                .propose_material(&id, &cid, &actor, draft.clone())
                .is_err()
        );

        draft.occurrences = vec!["1".into()];
        store.propose_material(&id, &cid, &actor, draft.clone())?;

        let mut child = draft.clone();
        child.bom_row = 5;
        child.occurrences = vec!["1/2".into()];
        assert!(matches!(
            store.propose_material(&id, &cid, &actor, child),
            Err(StoreError::Conflict(_))
        ));
        Ok(())
    }
}
