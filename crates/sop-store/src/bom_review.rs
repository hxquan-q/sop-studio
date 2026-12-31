//! 工程师对生产 BOM 逐行裁定的存取，以及带上裁定的导入记录和复核表。

use std::collections::HashSet;

use rusqlite::params;
use sop_ingest::{
    apply_reviews, confirmed_elsewhere, judge_bom, refresh_matches, unassigned_components,
};
use sop_model::{
    Actor, BomLineReview, BomReview, BomReviewDecision, BomReviewReport, BomReviewRequest,
    BomReviewVerdict,
};

use crate::material_proposal::{bom_evidence, check_claims, paths_overlap};
use crate::store::{now, to_json};
use crate::{IngestRecord, Result, Store, StoreError};

/// 没有候选的行，资料页上没有可确认的实例，要先由 Agent 提给它。
pub const NO_CANDIDATES: &str = "没有候选实例，先由 Studio 对话里的 Agent 用 propose_material 把实例提给这一行，再请工程师在「项目设置 → 资料」复核";

impl Store {
    /// 导入记录加上工程师的裁定：确认的实例成为该行依据，否认的不再是候选。归档文件不变。
    pub fn reviewed_ingest(&self, id: &str) -> Result<IngestRecord> {
        let mut record = self.ingest_record(id)?;
        refresh_matches(&record.bom, &mut record.matches);
        apply_reviews(&mut record.matches, &self.current_bom_reviews(id)?);
        Ok(record)
    }

    /// 逐行的判定、候选和裁定。
    pub fn bom_review_report(&self, id: &str) -> Result<BomReviewReport> {
        let mut record = self.ingest_record(id)?;
        let step_sha256 = self.step_source(id)?.1.sha256;
        let reviews = self.current_bom_reviews(id)?;
        self.build_bom_report(id, &mut record, step_sha256, reviews)
    }

    /// 整批导入共用已核实的归档，避免为每次判定重复读取大文件。
    pub(crate) fn verified_bom_report(
        &self,
        id: &str,
        record: &mut IngestRecord,
        step: &str,
    ) -> Result<BomReviewReport> {
        let reviews = self.reviews_for(id, record, step)?;
        self.build_bom_report(id, record, step.to_owned(), reviews)
    }

    fn build_bom_report(
        &self,
        id: &str,
        record: &mut IngestRecord,
        step_sha256: String,
        reviews: Vec<BomReview>,
    ) -> Result<BomReviewReport> {
        refresh_matches(&record.bom, &mut record.matches);
        apply_reviews(&mut record.matches, &reviews);
        let stored = self.stored_bom_reviews(id)?;
        let proposals = match self.material_proposals(id) {
            Ok(proposals) => proposals,
            // 草稿的依据已失效，不再是候选。
            Err(StoreError::Conflict(_)) => Vec::new(),
            Err(e) => return Err(e),
        };
        let rows = judge_bom(&record.bom, &record.matches, &proposals, &reviews)
            .into_iter()
            .zip(&record.bom)
            .map(|(judged, line)| {
                let of_row = |review: &&BomReview| review.bom_row == line.row;
                let current = reviews.iter().find(of_row);
                Ok(BomLineReview {
                    bom_row: line.row,
                    part_no: line.part_no.clone(),
                    name: line.name.clone(),
                    drawing_no: line.drawing_no.clone(),
                    specification: line.specification.clone(),
                    qty_product: line.qty_product.clone(),
                    bom_evidence_sha256: bom_evidence(record, line.row)?,
                    state: judged.state,
                    candidates: judged.candidates,
                    count: judged.count,
                    differences: judged.differences,
                    decisions: current.map_or_else(Vec::new, |review| review.decisions.clone()),
                    expired: current.is_none() && stored.iter().any(|review| of_row(&review)),
                })
            })
            .collect::<Result<_>>()?;
        Ok(BomReviewReport {
            step_sha256,
            rows,
            unassigned: unassigned_components(&record.matches, &proposals),
        })
    }

    /// 记下工程师对一行的裁定并返回新的复核表。Agent 没有对应工具，其他身份一律拒绝。
    pub fn review_bom_line(
        &mut self,
        id: &str,
        row: u32,
        actor: &Actor,
        request: &BomReviewRequest,
    ) -> Result<BomReviewReport> {
        let Actor::Engineer { name: Some(name) } = actor else {
            return Err(StoreError::Invalid("BOM 复核只能由工程师裁定".into()));
        };
        let name = name.trim();
        if name.is_empty() {
            return Err(StoreError::Invalid("请填写复核人姓名".into()));
        }
        let tx = self.db.unchecked_transaction()?;
        let (record, step_sha256) = self.material_sources(id)?;
        let bom_evidence_sha256 = bom_evidence(&record, row)?;
        if request.step_sha256 != step_sha256 || request.bom_evidence_sha256 != bom_evidence_sha256
        {
            return Err(StoreError::Conflict(
                "STEP 原件或 BOM 行已改变，请重新核对后再裁定".into(),
            ));
        }
        let mut decisions = self
            .current_bom_reviews(id)?
            .into_iter()
            .find(|review| review.bom_row == row)
            .map_or_else(Vec::new, |review| review.decisions);
        if request.verdict == BomReviewVerdict::Withdrawn {
            if !request.occurrences.is_empty() {
                return Err(StoreError::Invalid("撤回裁定时不指定实例".into()));
            }
            if !self
                .stored_bom_reviews(id)?
                .iter()
                .any(|review| review.bom_row == row)
            {
                return Err(StoreError::Conflict(format!(
                    "生产物料清单第 {row} 行没有可撤回的裁定"
                )));
            }
            decisions.clear();
        } else {
            let report = self.bom_review_report(id)?;
            let candidates: HashSet<&String> = report
                .rows
                .iter()
                .filter(|line| line.bom_row == row)
                .flat_map(|line| &line.candidates)
                .flat_map(|group| &group.occurrences)
                .collect();
            if request.occurrences.is_empty() {
                return Err(StoreError::Invalid("请指定要裁定的候选实例".into()));
            }
            if let Some(path) = request
                .occurrences
                .iter()
                .find(|path| !candidates.contains(path))
            {
                return Err(StoreError::Conflict(format!(
                    "实例 {path} 不是生产物料清单第 {row} 行当前的候选，请重新核对"
                )));
            }
            if request.verdict == BomReviewVerdict::Confirmed {
                self.check_confirmed(id, row, &request.occurrences)?;
                decisions.retain(|decision| decision.verdict != BomReviewVerdict::Confirmed);
            }
            for decision in &mut decisions {
                decision
                    .occurrences
                    .retain(|path| !request.occurrences.contains(path));
            }
            decisions.retain(|decision| !decision.occurrences.is_empty());
        }
        decisions.push(BomReviewDecision {
            verdict: request.verdict,
            occurrences: request.occurrences.clone(),
            by: name.to_owned(),
            at: now()?,
        });
        let review = BomReview {
            bom_row: row,
            bom_evidence_sha256,
            step_sha256,
            decisions,
        };
        self.write_bom_reviews(id, &record, &[review])?;
        tx.commit()?;
        self.bom_review_report(id)
    }

    /// 由调用方在裁定事务内调用。单行复核和批量导入使用同一套草稿失效规则。
    pub(crate) fn write_bom_reviews(
        &self,
        id: &str,
        record: &IngestRecord,
        reviews: &[BomReview],
    ) -> Result<()> {
        let Some(first) = reviews.first() else {
            return Ok(());
        };
        let mut write = self.db.prepare(
            "INSERT INTO bom_reviews (project_id, bom_row, body) VALUES (?1, ?2, ?3)
             ON CONFLICT(project_id, bom_row) DO UPDATE SET body = excluded.body",
        )?;
        for review in reviews {
            write.execute(params![id, review.bom_row, to_json(review)?])?;
        }
        let drafts = self.stored_material_proposals(id)?;
        if drafts.is_empty() {
            return Ok(());
        }
        let mut decided = record.clone();
        apply_reviews(
            &mut decided.matches,
            &self.reviews_for(id, record, &first.step_sha256)?,
        );
        for draft in drafts {
            if reviews
                .iter()
                .any(|review| overruled(review, draft.bom_row, &draft.occurrences))
                || check_claims(&decided, std::iter::once(&draft)).is_err()
            {
                self.db.execute(
                    "DELETE FROM material_proposals WHERE project_id = ?1 AND bom_row = ?2",
                    params![id, draft.bom_row],
                )?;
            }
        }
        Ok(())
    }

    /// 一件实例只能确认给一个零件，同图号的上下级也只算一处；同一零件的不同加工状态行可以共用。
    fn check_confirmed(&self, id: &str, row: u32, occurrences: &[String]) -> Result<()> {
        for (index, path) in occurrences.iter().enumerate() {
            if let Some(other) = occurrences[..index]
                .iter()
                .find(|other| paths_overlap(other, path))
            {
                return Err(StoreError::Invalid(format!(
                    "实例 {path} 与 {other} 重复或存在父子包含，不能同时确认"
                )));
            }
        }
        let record = self.reviewed_ingest(id)?;
        for path in occurrences {
            if let Some((other, taken)) =
                confirmed_elsewhere(&record.bom, &record.matches, row, path)
            {
                return Err(StoreError::Conflict(format!(
                    "实例 {taken} 已确认给生产物料清单第 {other} 行，请先撤回那一行的裁定"
                )));
            }
        }
        Ok(())
    }

    /// 证据没变、仍然有效的裁定。原件读不到或与归档不符时无从核实，全部不生效。
    pub(crate) fn current_bom_reviews(&self, id: &str) -> Result<Vec<BomReview>> {
        let mut reviews = self.stored_bom_reviews(id)?;
        if reviews.is_empty() {
            return Ok(reviews);
        }
        let (record, step_sha256) = match self.material_sources(id) {
            Ok(sources) => sources,
            Err(StoreError::Conflict(_) | StoreError::NotFound(_) | StoreError::Io { .. }) => {
                return Ok(Vec::new());
            }
            Err(e) => return Err(e),
        };
        retain_current(&mut reviews, &record, &step_sha256);
        Ok(reviews)
    }

    fn reviews_for(&self, id: &str, record: &IngestRecord, step: &str) -> Result<Vec<BomReview>> {
        let mut reviews = self.stored_bom_reviews(id)?;
        retain_current(&mut reviews, record, step);
        Ok(reviews)
    }

    /// 已撤回的只留裁定人和时间，不算有裁定。
    fn stored_bom_reviews(&self, id: &str) -> Result<Vec<BomReview>> {
        let mut reviews: Vec<BomReview> = self.bodies(
            "SELECT body FROM bom_reviews WHERE project_id = ?1 ORDER BY bom_row",
            id,
        )?;
        reviews.retain(|review| {
            review
                .decisions
                .iter()
                .any(|decision| decision.verdict != BomReviewVerdict::Withdrawn)
        });
        Ok(reviews)
    }
}

fn retain_current(reviews: &mut Vec<BomReview>, record: &IngestRecord, step: &str) {
    reviews.retain(|review| {
        review.step_sha256 == step
            && bom_evidence(record, review.bom_row)
                .is_ok_and(|current| current == review.bom_evidence_sha256)
    });
}

/// 裁定已否定这份 Agent 草稿：同一行已确认或否认了其中的实例，或实例已确认给别的行。
pub(crate) fn overruled(review: &BomReview, bom_row: u32, occurrences: &[String]) -> bool {
    let overlaps = |verdict| {
        review
            .occurrences(verdict)
            .any(|path| occurrences.iter().any(|own| paths_overlap(own, path)))
    };
    if review.bom_row == bom_row {
        review
            .occurrences(BomReviewVerdict::Confirmed)
            .next()
            .is_some()
            || overlaps(BomReviewVerdict::Rejected)
    } else {
        overlaps(BomReviewVerdict::Confirmed)
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use std::fs;

    use serde_json::{Value, json};
    use sop_model::{BomLineReview, BomMatchState, MaterialProposalDraft};

    use super::*;
    use crate::material_proposal::tests::{TestResult, setup};

    fn engineer() -> Actor {
        Actor::Engineer {
            name: Some("王工".into()),
        }
    }

    fn line(report: &BomReviewReport, row: u32) -> TestResult<BomLineReview> {
        Ok(report
            .rows
            .iter()
            .find(|line| line.bom_row == row)
            .ok_or("没有这一行")?
            .clone())
    }

    pub(crate) fn request(
        report: &BomReviewReport,
        row: u32,
        verdict: BomReviewVerdict,
        occurrences: &[&str],
    ) -> TestResult<BomReviewRequest> {
        Ok(BomReviewRequest {
            verdict,
            occurrences: occurrences.iter().map(|id| (*id).to_owned()).collect(),
            step_sha256: report.step_sha256.clone(),
            bom_evidence_sha256: line(report, row)?.bom_evidence_sha256,
            by: "王工".into(),
        })
    }

    /// 第 4 行有两件仅名称相同的候选。
    pub(crate) fn project() -> TestResult<(tempfile::TempDir, Store, String, String, Actor)> {
        let root = tempfile::tempdir()?;
        let (store, cid, agent, _) = setup(root.path())?;
        let id = store.conversation(&cid)?.project_id.ok_or("未绑定项目")?;
        edit(&store, &id, |archive| {
            archive["bom"][1]["name"] = json!("压板");
            let named = |id: &str| {
                json!({"occurrenceId": id, "bodyCount": 1, "path": ["垫片"], "component": "垫片",
                    "basis": {"kind": "name", "name": "垫片"}, "rank": 4})
            };
            archive["matches"]["lines"] = json!([
                {"row": 4, "candidates": [named("2"), named("3")]},
                {"row": 5, "candidates": []}
            ]);
            archive["findings"] = json!([]);
        })?;
        Ok((root, store, id, cid, agent))
    }

    pub(crate) fn edit(store: &Store, id: &str, change: impl FnOnce(&mut Value)) -> TestResult<()> {
        let path = store.project_file(id, "ingest.json")?;
        let mut archive = serde_json::from_slice(&fs::read(&path)?)?;
        change(&mut archive);
        fs::write(path, serde_json::to_vec(&archive)?)?;
        Ok(())
    }

    #[test]
    fn confirming_rejecting_and_withdrawing_change_the_row_but_not_the_archive() -> TestResult<()> {
        let (_root, mut store, id, ..) = project()?;
        let archived = store.ingest_record(&id)?;
        let report = store.bom_review_report(&id)?;
        assert_eq!(line(&report, 4)?.state, BomMatchState::NeedsReview);
        assert_eq!(line(&report, 5)?.state, BomMatchState::NotFound);

        let rejected = request(&report, 4, BomReviewVerdict::Rejected, &["3"])?;
        let report = store.review_bom_line(&id, 4, &engineer(), &rejected)?;
        let row = line(&report, 4)?;
        assert_eq!(row.state, BomMatchState::NeedsReview);
        assert_eq!(row.candidates[0].occurrences, ["2"]);

        let confirmed = request(&report, 4, BomReviewVerdict::Confirmed, &["2"])?;
        let report = store.review_bom_line(&id, 4, &engineer(), &confirmed)?;
        let row = line(&report, 4)?;
        assert_eq!(row.state, BomMatchState::Confirmed);
        assert_eq!(row.decisions.len(), 2);
        assert_eq!(row.decisions[1].by, "王工");
        assert!(!row.decisions[1].at.is_empty());
        assert!(
            store.reviewed_ingest(&id)?.matches.lines[0]
                .candidates
                .iter()
                .all(|c| c.basis.is_sure() && c.occurrence_id == "2")
        );
        assert!(store.settled_findings(&id)?.contains("bom:4:name-only"));

        let withdrawn = request(&report, 4, BomReviewVerdict::Withdrawn, &[])?;
        let report = store.review_bom_line(&id, 4, &engineer(), &withdrawn)?;
        let row = line(&report, 4)?;
        assert_eq!(row.state, BomMatchState::NeedsReview);
        assert_eq!(row.count, 2);
        assert!(row.decisions.is_empty() && !row.expired);
        assert!(
            store
                .review_bom_line(&id, 4, &engineer(), &withdrawn)
                .is_err()
        );
        assert_eq!(store.ingest_record(&id)?, archived);
        Ok(())
    }

    #[test]
    fn a_rejected_instance_can_be_proposed_for_another_row() -> TestResult<()> {
        let (_root, mut store, id, cid, agent) = project()?;
        let report = store.bom_review_report(&id)?;
        let draft = MaterialProposalDraft {
            step_sha256: report.step_sha256.clone(),
            bom_row: 5,
            occurrences: vec!["3".into()],
            reason: "形状一致".into(),
        };
        assert!(
            store
                .propose_material(&id, &cid, &agent, draft.clone())
                .is_err()
        );
        let rejected = request(&report, 4, BomReviewVerdict::Rejected, &["3"])?;
        let report = store.review_bom_line(&id, 4, &engineer(), &rejected)?;
        assert!(
            report
                .unassigned
                .iter()
                .any(|part| part.component == "垫片")
        );
        store.propose_material(&id, &cid, &agent, draft)?;
        let report = store.bom_review_report(&id)?;
        assert_eq!(line(&report, 5)?.candidates[0].occurrences, ["3"]);

        // 撤回否认后实例又归原行，占着它的草稿随之删除。
        let withdrawn = request(&report, 4, BomReviewVerdict::Withdrawn, &[])?;
        let report = store.review_bom_line(&id, 4, &engineer(), &withdrawn)?;
        assert_eq!(line(&report, 4)?.count, 2);
        assert_eq!(line(&report, 5)?.state, BomMatchState::NotFound);
        assert!(store.material_proposals(&id)?.is_empty());
        Ok(())
    }

    #[test]
    fn a_partial_confirmation_leaves_the_count_open() -> TestResult<()> {
        let (_root, mut store, id, ..) = project()?;
        edit(&store, &id, |archive| {
            archive["bom"][0]["qtyProduct"] = json!({"kind": "count", "value": 2});
        })?;
        let report = store.bom_review_report(&id)?;
        let part = request(&report, 4, BomReviewVerdict::Confirmed, &["2"])?;
        let report = store.review_bom_line(&id, 4, &engineer(), &part)?;
        let row = line(&report, 4)?;
        assert_eq!(row.state, BomMatchState::Confirmed);
        assert_eq!(row.differences.len(), 1);
        let settled = store.settled_findings(&id)?;
        assert!(settled.contains("bom:4:name-only") && !settled.contains("bom:4:count"));

        let withdrawn = request(&report, 4, BomReviewVerdict::Withdrawn, &[])?;
        let report = store.review_bom_line(&id, 4, &engineer(), &withdrawn)?;
        let all = request(&report, 4, BomReviewVerdict::Confirmed, &["2", "3"])?;
        let report = store.review_bom_line(&id, 4, &engineer(), &all)?;
        assert!(line(&report, 4)?.differences.is_empty());
        assert!(store.settled_findings(&id)?.contains("bom:4:count"));
        Ok(())
    }

    #[test]
    fn an_instance_is_confirmed_for_one_part_only() -> TestResult<()> {
        let (_root, mut store, id, ..) = project()?;
        edit(&store, &id, |archive| {
            archive["bom"][1]["name"] = json!("垫片");
            let same = archive["matches"]["lines"][0]["candidates"].clone();
            archive["matches"]["lines"][1]["candidates"] = same;
        })?;
        let report = store.bom_review_report(&id)?;
        let first = request(&report, 4, BomReviewVerdict::Confirmed, &["2"])?;
        let report = store.review_bom_line(&id, 4, &engineer(), &first)?;
        let taken = request(&report, 5, BomReviewVerdict::Confirmed, &["2", "3"])?;
        assert!(matches!(
            store.review_bom_line(&id, 5, &engineer(), &taken),
            Err(StoreError::Conflict(reason)) if reason.contains("第 4 行")
        ));
        let rest = request(&report, 5, BomReviewVerdict::Confirmed, &["3"])?;
        let report = store.review_bom_line(&id, 5, &engineer(), &rest)?;
        assert_eq!(line(&report, 4)?.state, BomMatchState::Confirmed);
        assert_eq!(line(&report, 5)?.state, BomMatchState::Confirmed);
        Ok(())
    }

    #[test]
    fn the_lower_level_can_be_confirmed_but_not_together_with_the_upper_one() -> TestResult<()> {
        let (_root, mut store, id, ..) = project()?;
        edit(&store, &id, |archive| {
            let drawn = |id: &str| {
                json!({"occurrenceId": id, "bodyCount": 1, "path": ["DR-1"], "component": "DR-1",
                    "basis": {"kind": "drawing", "drawingNo": "DR-1", "needsConfirmation": false}, "rank": 1})
            };
            let same = json!([drawn("1"), drawn("1/1"), drawn("1/2")]);
            for (index, qty) in [(0, 2), (1, 1)] {
                archive["bom"][index]["drawingNo"] = json!("DR-1");
                archive["bom"][index]["qtyProduct"] = json!({"kind": "count", "value": qty});
                archive["matches"]["lines"][index]["candidates"] = same.clone();
            }
        })?;
        let report = store.bom_review_report(&id)?;
        assert_eq!(line(&report, 4)?.candidates.len(), 2);
        let mixed = request(&report, 4, BomReviewVerdict::Confirmed, &["1", "1/1"])?;
        assert!(matches!(
            store.review_bom_line(&id, 4, &engineer(), &mixed),
            Err(StoreError::Invalid(reason)) if reason.contains("父子包含")
        ));
        let lower = request(&report, 4, BomReviewVerdict::Confirmed, &["1/1", "1/2"])?;
        let report = store.review_bom_line(&id, 4, &engineer(), &lower)?;
        assert_eq!(line(&report, 4)?.state, BomMatchState::Confirmed);
        assert_eq!(line(&report, 5)?.state, BomMatchState::NeedsReview);
        let upper = request(&report, 5, BomReviewVerdict::Confirmed, &["1"])?;
        assert!(matches!(
            store.review_bom_line(&id, 5, &engineer(), &upper),
            Err(StoreError::Conflict(reason)) if reason.contains("第 4 行")
        ));

        // 先确认上级时，下级同样不能再确认给别的行。
        let withdrawn = request(&report, 4, BomReviewVerdict::Withdrawn, &[])?;
        store.review_bom_line(&id, 4, &engineer(), &withdrawn)?;
        store.review_bom_line(&id, 5, &engineer(), &upper)?;
        assert!(matches!(
            store.review_bom_line(&id, 4, &engineer(), &lower),
            Err(StoreError::Conflict(reason)) if reason.contains("第 5 行")
        ));
        Ok(())
    }

    #[test]
    fn a_changed_original_or_bom_row_voids_the_confirmation() -> TestResult<()> {
        let (_root, mut store, id, ..) = project()?;
        let report = store.bom_review_report(&id)?;
        let confirmed = request(&report, 4, BomReviewVerdict::Confirmed, &["2", "3"])?;
        store.review_bom_line(&id, 4, &engineer(), &confirmed)?;

        let step = store.project_file(&id, "sources/input.step")?;
        let bytes = fs::read(&step)?;
        fs::write(&step, b"changed")?;
        let row = line(&store.bom_review_report(&id)?, 4)?;
        assert_eq!(row.state, BomMatchState::NeedsReview);
        assert!(row.expired && row.decisions.is_empty());
        assert!(matches!(
            store.review_bom_line(&id, 4, &engineer(), &confirmed),
            Err(StoreError::Conflict(_))
        ));
        fs::write(&step, bytes)?;
        assert_eq!(
            line(&store.bom_review_report(&id)?, 4)?.state,
            BomMatchState::Confirmed
        );

        edit(&store, &id, |archive| {
            archive["bom"][0]["specification"] = json!("Ø9");
        })?;
        let row = line(&store.bom_review_report(&id)?, 4)?;
        assert_eq!(row.state, BomMatchState::NeedsReview);
        assert!(row.expired);
        assert!(matches!(
            store.review_bom_line(&id, 4, &engineer(), &confirmed),
            Err(StoreError::Conflict(_))
        ));
        Ok(())
    }

    #[test]
    fn only_a_named_engineer_can_decide_and_only_on_current_candidates() -> TestResult<()> {
        let (_root, mut store, id, _, agent) = project()?;
        let report = store.bom_review_report(&id)?;
        let confirmed = request(&report, 4, BomReviewVerdict::Confirmed, &["2"])?;
        let sub = Actor::SubAgent {
            agent_id: "a".into(),
        };
        let blank = Actor::Engineer {
            name: Some(" ".into()),
        };
        let unnamed = Actor::Engineer { name: None };
        for actor in [agent, sub, Actor::Studio, blank, unnamed] {
            assert!(matches!(
                store.review_bom_line(&id, 4, &actor, &confirmed),
                Err(StoreError::Invalid(_))
            ));
        }
        for occurrences in [vec![], vec!["1/2"]] {
            let bad = request(&report, 4, BomReviewVerdict::Confirmed, &occurrences)?;
            assert!(store.review_bom_line(&id, 4, &engineer(), &bad).is_err());
        }
        assert_eq!(
            line(&store.bom_review_report(&id)?, 4)?.state,
            BomMatchState::NeedsReview
        );
        Ok(())
    }

    #[test]
    fn an_agent_draft_cannot_outlive_or_bypass_the_decision() -> TestResult<()> {
        let (_root, mut store, id, cid, agent) = project()?;
        let report = store.bom_review_report(&id)?;
        let draft = MaterialProposalDraft {
            step_sha256: report.step_sha256.clone(),
            bom_row: 5,
            occurrences: vec!["1/2".into()],
            reason: "形状一致".into(),
        };
        store.propose_material(&id, &cid, &agent, draft.clone())?;
        let report = store.bom_review_report(&id)?;
        assert_eq!(line(&report, 5)?.state, BomMatchState::NeedsReview);

        let rejected = request(&report, 5, BomReviewVerdict::Rejected, &["1/2"])?;
        let report = store.review_bom_line(&id, 5, &engineer(), &rejected)?;
        assert_eq!(line(&report, 5)?.state, BomMatchState::NotFound);
        assert!(store.material_proposals(&id)?.is_empty());
        assert!(matches!(
            store.propose_material(&id, &cid, &agent, draft),
            Err(StoreError::Conflict(_))
        ));
        Ok(())
    }
}
