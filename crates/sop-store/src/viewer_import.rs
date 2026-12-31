//! 独立查看器导入。只认项目中已归档的原件、安装路径和工程师身份。

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use rusqlite::{OptionalExtension, Transaction, TransactionBehavior, params};
use serde_json::json;
use sop_ingest::{judge_bom, refresh_matches, same_part};
use sop_model::{
    Actor, BomLineReview, BomMatchState, BomReview, BomReviewDecision, BomReviewReport,
    BomReviewVerdict, VIEWER_IMPORT_MAX_BYTES, ViewerBlock, ViewerBlockBook, ViewerBlockView,
    ViewerBlocksView, ViewerReviewDecision, ViewerReviewFile, ViewerReviewImportReport,
    ViewerReviewVerdict,
};

use crate::material_proposal::paths_overlap;
use crate::store::{from_json, now, to_json};
use crate::{IngestRecord, Result, Store, StoreError, sha256_hex};

const MAX_ITEMS: usize = 4096;
const MAX_PATHS: usize = 65_536;
const MAX_SAFE_INTEGER: u64 = (1 << 53) - 1;

fn engineer(actor: &Actor) -> Result<&str> {
    let Actor::Engineer { name: Some(name) } = actor else {
        return Err(StoreError::Invalid("仅允许署名工程师导入查看器记录".into()));
    };
    let name = name.trim();
    if name.is_empty() || name.len() > 256 || name.chars().any(char::is_control) {
        return Err(StoreError::Invalid("请填写有效的工程师署名".into()));
    }
    Ok(name)
}

fn check_file(version: u32, len: usize, items: usize) -> Result<()> {
    if version != 1 {
        return Err(StoreError::Invalid(format!(
            "不支持查看器文件版本 {version}"
        )));
    }
    if len > VIEWER_IMPORT_MAX_BYTES || items > MAX_ITEMS {
        return Err(StoreError::Invalid(format!(
            "查看器文件超过 16 MiB 或 {MAX_ITEMS} 条记录"
        )));
    }
    Ok(())
}

fn known_paths(record: &IngestRecord) -> HashSet<&str> {
    record
        .matches
        .lines
        .iter()
        .flat_map(|line| &line.candidates)
        .filter(|c| c.effective_body_count() > 0)
        .map(|c| c.occurrence_id.as_str())
        .chain(
            record
                .matches
                .unmatched_occurrences
                .iter()
                .filter(|o| o.effective_body_count() > 0)
                .map(|o| o.occurrence_id.as_str()),
        )
        .collect()
}

fn validate_paths<'a>(
    label: &str,
    paths: &'a [String],
    known: &HashSet<&str>,
    total: &mut usize,
) -> Result<HashSet<&'a str>> {
    *total += paths.len();
    if paths.is_empty() || *total > MAX_PATHS {
        return Err(StoreError::Invalid(format!(
            "{label}缺少安装位置或全表超过 {MAX_PATHS} 个位置"
        )));
    }
    let mut seen = HashSet::new();
    for path in paths {
        if path.is_empty()
            || path.len() > 1024
            || path
                .split('/')
                .any(|s| s.starts_with('0') || s.parse::<u64>().is_err() || s.starts_with('+'))
        {
            return Err(StoreError::Invalid(format!("{label}的安装路径格式无效")));
        }
        if !known.contains(path.as_str()) {
            return Err(StoreError::Conflict(format!(
                "{label}的安装位置 {path} 不在归档 STEP 中或没有实体"
            )));
        }
        if !seen.insert(path.as_str()) {
            return Err(StoreError::Invalid(format!(
                "{label}重复指定安装位置 {path}"
            )));
        }
    }
    Ok(seen)
}

/// 与查看器 row_digest 一致，先构造 JSON 值，再按相同的对象键顺序编码数量。
fn row_digest(row: &BomLineReview) -> Result<String> {
    let values = json!([
        row.part_no,
        row.drawing_no,
        row.name,
        row.specification,
        row.qty_product
    ]);
    Ok(sha256_hex(&serde_json::to_vec(&values)?))
}

fn check_row(decision: &ViewerReviewDecision, row: &BomLineReview) -> Result<()> {
    let n = row.bom_row;
    if n == 0 || decision.part_no.trim().is_empty() || decision.part_no != row.part_no {
        return Err(StoreError::Conflict(format!("第 {n} 行料号与归档不符")));
    }
    if decision.updated_at_ms > MAX_SAFE_INTEGER {
        return Err(StoreError::Invalid(format!("第 {n} 行核对时间超出范围")));
    }
    if let Some(hash) = &decision.row_sha256
        && *hash != row_digest(row)?
    {
        return Err(StoreError::Conflict(format!("第 {n} 行内容摘要与归档不符")));
    }
    if row.expired {
        return Err(StoreError::Conflict(format!(
            "第 {n} 行已有失效人工裁定，请先复核或撤回"
        )));
    }
    Ok(())
}

/// 用裁定生效前后的候选判断是否真是同一零件。两个不同的零件可以分别是组件和其子件。
fn check_ownership(
    record: &IngestRecord,
    previous: &BomReviewReport,
    changes: &[BomReview],
) -> Result<()> {
    if changes.is_empty() {
        return Ok(());
    }
    let mut owners: BTreeMap<&str, Vec<u32>> = BTreeMap::new();
    for row in previous.rows.iter().filter(|r| r.state.is_settled()) {
        for path in row.occurrences() {
            owners.entry(path).or_default().push(row.bom_row);
        }
    }
    let changed: HashSet<_> = changes.iter().map(|r| r.bom_row).collect();
    for review in changes {
        for path in review.occurrences(BomReviewVerdict::Confirmed) {
            owners.entry(path).or_default().push(review.bom_row);
        }
    }
    let candidates: HashSet<_> = record
        .matches
        .lines
        .iter()
        .flat_map(|line| {
            line.candidates
                .iter()
                .map(|c| (line.row, c.occurrence_id.as_str()))
        })
        .collect();
    let conflict = |a, b, path: &str| {
        StoreError::Conflict(format!("第 {a} 行与第 {b} 行争用同一安装位置 {path}"))
    };
    for (&path, rows) in &owners {
        // 共享同一候选的加工状态必须始终属于同一零件。只改共同上级也会使依据失效。
        let first = rows[0];
        for &row in rows {
            if row != first && !same_part(&record.bom, &record.matches, row, first, path) {
                return Err(conflict(row, first, path));
            }
            for (index, _) in path.match_indices('/') {
                let parent = &path[..index];
                let Some(above) = owners.get(parent) else {
                    continue;
                };
                for &other in above {
                    if !changed.contains(&row) && !changed.contains(&other) {
                        continue;
                    }
                    if row == other {
                        return Err(StoreError::Invalid(format!(
                            "第 {row} 行不能同时认定父子安装位置 {parent} 和 {path}"
                        )));
                    }
                    // 与 confirmed_elsewhere 一致，仅当另一层也是本行候选时才是同一件的两种选法。
                    for (a, b, shared) in [(row, other, parent), (other, row, path)] {
                        if candidates.contains(&(a, shared))
                            && !same_part(&record.bom, &record.matches, a, b, shared)
                        {
                            return Err(conflict(a, b, shared));
                        }
                    }
                }
            }
        }
    }
    Ok(())
}

struct Batch {
    changes: Vec<BomReview>,
    claimed: usize,
    matched: usize,
    skipped: usize,
}

fn prepare_reviews(
    file: &ViewerReviewFile,
    record: &IngestRecord,
    report: &BomReviewReport,
    by: &str,
    at: &str,
) -> Result<Batch> {
    let known = known_paths(record);
    let mut seen = HashSet::new();
    let rows: HashMap<_, _> = report.rows.iter().map(|row| (row.bom_row, row)).collect();
    // confirmed 文件不携带路径，只能来自查看器看得到的自动候选，不能据此认可 Studio 的 Agent 草稿。
    let baseline = judge_bom(&record.bom, &record.matches, &[], &[]);
    let automatic: HashMap<_, _> = record
        .bom
        .iter()
        .zip(baseline)
        .map(|(line, judgement)| (line.row, judgement))
        .collect();
    let mut total = 0;
    let mut batch = Batch {
        changes: vec![],
        claimed: 0,
        matched: 0,
        skipped: 0,
    };
    for decision in &file.decisions {
        let n = decision.bom_row;
        let label = format!("生产 BOM 第 {n} 行");
        if !seen.insert(n) {
            return Err(StoreError::Invalid(format!("{label}的裁定重复")));
        }
        let row = rows
            .get(&n)
            .ok_or_else(|| StoreError::Conflict(format!("归档中没有{label}")))?;
        check_row(decision, row)?;
        let current: HashSet<_> = row.occurrences().collect();
        let paths = match &decision.verdict {
            ViewerReviewVerdict::Confirmed {} => {
                let candidates: Vec<_> = automatic[&n]
                    .candidates
                    .iter()
                    .flat_map(|group| group.occurrences.iter().cloned())
                    .collect();
                if candidates.is_empty() || current.is_empty() {
                    return Err(StoreError::Conflict(format!("{label}没有可确认的自动候选")));
                }
                if !current.eq(&candidates.iter().map(String::as_str).collect()) {
                    return Err(StoreError::Conflict(format!(
                        "{label}当前候选与查看器自动候选不同，请逐件认领"
                    )));
                }
                candidates
            }
            ViewerReviewVerdict::Claimed { occurrences, note } => {
                if note
                    .as_ref()
                    .is_some_and(|s| s.len() > 4096 || s.contains('\0'))
                {
                    return Err(StoreError::Invalid(format!(
                        "{label}的认领备注无效或超过 4096 字节"
                    )));
                }
                occurrences.clone()
            }
        };
        let selected = validate_paths(&label, &paths, &known, &mut total)?;
        if row
            .decisions
            .iter()
            .filter(|d| d.verdict == BomReviewVerdict::Rejected)
            .flat_map(|d| &d.occurrences)
            .any(|p| paths.iter().any(|s| paths_overlap(s, p)))
        {
            return Err(StoreError::Conflict(format!(
                "{label}包含工程师已否认的安装位置"
            )));
        }
        if row.state.is_settled() {
            if selected != current {
                return Err(StoreError::Conflict(format!(
                    "{label}与已认定的安装位置冲突"
                )));
            }
            if row.state == BomMatchState::Matched {
                batch.matched += 1;
            } else {
                batch.skipped += 1;
            }
            continue;
        }
        if row
            .decisions
            .iter()
            .any(|d| d.verdict == BomReviewVerdict::Confirmed)
        {
            return Err(StoreError::Conflict(format!(
                "{label}已有未能完整复现的人工确认"
            )));
        }
        let mut decisions = row.decisions.clone();
        decisions.push(BomReviewDecision {
            verdict: BomReviewVerdict::Confirmed,
            occurrences: paths,
            by: by.to_owned(),
            at: at.to_owned(),
        });
        batch.changes.push(BomReview {
            bom_row: n,
            bom_evidence_sha256: row.bom_evidence_sha256.clone(),
            step_sha256: file.step_sha256.clone(),
            decisions,
        });
        if matches!(decision.verdict, ViewerReviewVerdict::Claimed { .. }) {
            batch.claimed += 1;
        }
    }
    Ok(batch)
}

impl Store {
    /// 工程师一次确认一份查看器核对表，任何一行或导入日志写入失败都回滚。
    pub fn import_viewer_reviews(
        &mut self,
        id: &str,
        actor: &Actor,
        file: &ViewerReviewFile,
    ) -> Result<ViewerReviewImportReport> {
        let by = engineer(actor)?;
        let tx = Transaction::new_unchecked(&self.db, TransactionBehavior::Immediate)?;
        check_file(file.version, to_json(file)?.len(), file.decisions.len())?;
        let (mut record, step) = self.material_sources(id)?;
        let bom = record
            .bom_source
            .as_ref()
            .ok_or_else(|| StoreError::Conflict("项目没有受控生产 BOM 原件".into()))?;
        if file.step_sha256 != step || file.bom_sha256 != bom.sha256 {
            return Err(StoreError::Conflict(
                "查看器 STEP 或生产 BOM 摘要与项目原件不符".into(),
            ));
        }
        let at = now()?;
        let mut before = record.clone();
        let current = self.verified_bom_report(id, &mut before, &step)?;
        refresh_matches(&record.bom, &mut record.matches);
        let batch = prepare_reviews(file, &record, &current, by, &at)?;
        check_ownership(&before, &current, &batch.changes)?;
        self.write_bom_reviews(id, &record, &batch.changes)?;
        let report = if batch.changes.is_empty() {
            current
        } else {
            let revised = self.verified_bom_report(id, &mut record, &step)?;
            check_ownership(&record, &current, &batch.changes)?;
            revised
        };
        for change in &batch.changes {
            let n = change.bom_row;
            let expected: HashSet<_> = change.occurrences(BomReviewVerdict::Confirmed).collect();
            if !report.rows.iter().any(|r| {
                r.bom_row == n
                    && r.state == BomMatchState::Confirmed
                    && r.occurrences().collect::<HashSet<_>>() == expected
            }) {
                return Err(StoreError::Conflict(format!(
                    "第 {n} 行认定结果无法完整复现，请重新核对安装位置"
                )));
            }
        }
        let audit = json!({"file":file, "applied":batch.changes, "matched":batch.matched, "skipped":batch.skipped});
        tx.execute(
            "INSERT INTO viewer_imports (project_id, kind, imported_by, imported_at, body)
             VALUES (?1, 'review', ?2, ?3, ?4)",
            params![id, by, at, to_json(&audit)?],
        )?;
        tx.commit()?;
        Ok(ViewerReviewImportReport {
            by: by.to_owned(),
            imported_at: at,
            confirmed: batch.changes.len() - batch.claimed,
            claimed: batch.claimed,
            matched: batch.matched,
            skipped: batch.skipped,
            report,
        })
    }

    /// 导入按 STEP 归档的模块。保留旧版次，最近一次成功提交决定当前显示顺序。
    pub fn import_viewer_blocks(
        &mut self,
        id: &str,
        actor: &Actor,
        book: &ViewerBlockBook,
    ) -> Result<ViewerBlocksView> {
        let by = engineer(actor)?;
        let tx = Transaction::new_unchecked(&self.db, TransactionBehavior::Immediate)?;
        let body = to_json(book)?;
        check_file(book.version, body.len(), book.blocks.len())?;
        let at = now()?;
        let view = self
            .index_blocks(id, book.clone(), by.to_owned(), at.clone())?
            .full();
        tx.execute(
            "INSERT INTO viewer_imports (project_id, kind, imported_by, imported_at, body)
             VALUES (?1, 'blocks', ?2, ?3, ?4)",
            params![id, by, at, body],
        )?;
        tx.commit()?;
        Ok(view)
    }

    /// 只读当前项目的模块顺序，按本次读取时有效的裁定关联 BOM 行。
    pub fn viewer_blocks(&self, id: &str) -> Result<ViewerBlocksView> {
        Ok(self.block_index(id)?.full())
    }

    /// 仅在当前会话确定了项目后，交出该项目的只读查询。
    pub fn viewer_block_reader(&self, id: &str) -> ViewerBlockReader {
        ViewerBlockReader {
            root: self.root.clone(),
            project: id.to_owned(),
        }
    }

    fn block_index(&self, id: &str) -> Result<BlockIndex> {
        let tx = self.db.unchecked_transaction()?;
        self.project(id)?;
        let saved: Option<(String, String, String)> = tx
            .query_row(
                "SELECT body, imported_by, imported_at FROM viewer_imports
             WHERE project_id = ?1 AND kind = 'blocks' ORDER BY id DESC LIMIT 1",
                [id],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .optional()?;
        let view = if let Some((body, by, at)) = saved {
            let book: ViewerBlockBook = from_json(&body)?;
            check_file(book.version, body.len(), book.blocks.len())?;
            self.index_blocks(id, book, by, at)?
        } else {
            BlockIndex::default()
        };
        tx.commit()?;
        Ok(view)
    }

    fn index_blocks(
        &self,
        id: &str,
        book: ViewerBlockBook,
        by: String,
        at: String,
    ) -> Result<BlockIndex> {
        if book.blocks.is_empty() || book.next > MAX_SAFE_INTEGER {
            return Err(StoreError::Invalid(
                "模块不能为空，且 next 须是有效的后续编号".into(),
            ));
        }
        let (mut record, step) = self.material_sources(id)?;
        if book.step_sha256 != step {
            return Err(StoreError::Conflict(
                "查看器模块与归档 STEP 原件摘要不符".into(),
            ));
        }
        // 在认定前按最大可能关联数限制展开规模，后续复核不能让已保存的模块突然不可读。
        if book.blocks.len().saturating_mul(record.bom.len()) > MAX_ITEMS * MAX_ITEMS {
            return Err(StoreError::Invalid(
                "模块与生产 BOM 组合过大，请拆分模块清单".into(),
            ));
        }
        let known = known_paths(&record);
        let mut ids = HashSet::new();
        let mut total = 0;
        for (i, block) in book.blocks.iter().enumerate() {
            let label = format!("第 {} 个模块", i + 1);
            if block.id.trim().is_empty()
                || block.id.len() > 128
                || block.id.chars().any(char::is_control)
                || !ids.insert(block.id.as_str())
            {
                return Err(StoreError::Invalid(format!("{label}的编号无效或重复")));
            }
            if block.name.trim().is_empty()
                || block.name.len() > 1024
                || block.name.chars().any(char::is_control)
            {
                return Err(StoreError::Invalid(format!("{label}的名称无效")));
            }
            validate_paths(&label, &block.paths, &known, &mut total)?;
        }
        let report = self.verified_bom_report(id, &mut record, &step)?;
        let mut settled = BTreeMap::<String, Vec<u32>>::new();
        for row in report.rows.iter().filter(|r| r.state.is_settled()) {
            for path in row.occurrences() {
                settled
                    .entry(path.to_owned())
                    .or_default()
                    .push(row.bom_row);
            }
        }
        Ok(BlockIndex {
            step: Some(step),
            by: Some(by),
            at: Some(at),
            blocks: book.blocks,
            settled,
        })
    }
}

/// 绑定到一个项目的只读模块查询，可交给阻塞线程，不占用服务端的写连接。
pub struct ViewerBlockReader {
    root: std::path::PathBuf,
    project: String,
}

impl ViewerBlockReader {
    /// 返回 STEP 摘要、模块数、续读摘要和按需展开的行。顺序或裁定变化后不得接着旧页读取。
    pub fn read(
        self,
        offset: usize,
    ) -> Result<(
        Option<String>,
        usize,
        String,
        impl Iterator<Item = ViewerBlockView>,
    )> {
        let db = rusqlite::Connection::open_with_flags(
            self.root.join("studio.sqlite"),
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
        )?;
        let reader = Store {
            root: self.root,
            db,
        };
        let mut index = reader.block_index(&self.project)?;
        let snapshot = sha256_hex(&serde_json::to_vec(&(
            &self.project,
            &index.step,
            &index.blocks,
            &index.settled,
        ))?);
        Ok((
            index.step.take(),
            index.blocks.len(),
            snapshot,
            index.ordered(offset),
        ))
    }
}

#[derive(Default)]
struct BlockIndex {
    step: Option<String>,
    by: Option<String>,
    at: Option<String>,
    blocks: Vec<ViewerBlock>,
    settled: BTreeMap<String, Vec<u32>>,
}

impl BlockIndex {
    fn ordered(self, offset: usize) -> impl Iterator<Item = ViewerBlockView> {
        self.blocks.into_iter().skip(offset).map(move |block| {
            let mut rows = BTreeSet::new();
            for path in &block.paths {
                if let Some(exact) = self.settled.get(path) {
                    rows.extend(exact);
                }
                // 指定子装配时带上其内部零件。层级分隔符避免把 1/20 归给 1/2。
                let prefix = format!("{path}/");
                for (_, children) in self
                    .settled
                    .range(prefix.clone()..)
                    .take_while(|(p, _)| p.starts_with(&prefix))
                {
                    rows.extend(children);
                }
            }
            ViewerBlockView {
                block,
                bom_rows: rows.into_iter().collect(),
            }
        })
    }

    fn full(mut self) -> ViewerBlocksView {
        ViewerBlocksView {
            imported: self.step.is_some(),
            step_sha256: self.step.take(),
            by: self.by.take(),
            imported_at: self.at.take(),
            blocks: self.ordered(0).collect(),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use serde_json::Value;
    use sop_model::MaterialProposalDraft;

    use super::*;
    use crate::bom_review::tests::{edit, project, request};
    use crate::material_proposal::tests::TestResult;

    fn signer(name: &str) -> Actor {
        Actor::Engineer {
            name: Some(name.into()),
        }
    }

    fn review() -> ViewerReviewFile {
        ViewerReviewFile {
            version: 1,
            step_sha256: sha256_hex(b"step"),
            bom_sha256: sha256_hex(b"bom"),
            decisions: vec![
                ViewerReviewDecision {
                    bom_row: 4,
                    part_no: "4".into(),
                    updated_at_ms: 12,
                    row_sha256: Some(sha256_hex(r#"["4",null,"垫片",null,null]"#.as_bytes())),
                    verdict: ViewerReviewVerdict::Confirmed {},
                },
                ViewerReviewDecision {
                    bom_row: 5,
                    part_no: "5".into(),
                    updated_at_ms: 15,
                    row_sha256: None,
                    verdict: ViewerReviewVerdict::Claimed {
                        occurrences: vec!["1/2".into()],
                        note: Some("左侧".into()),
                    },
                },
            ],
        }
    }

    fn book() -> ViewerBlockBook {
        ViewerBlockBook {
            version: 1,
            step_sha256: sha256_hex(b"step"),
            next: 2,
            blocks: vec![
                ViewerBlock {
                    id: "b1".into(),
                    name: "先装".into(),
                    paths: vec!["1/2".into()],
                },
                ViewerBlock {
                    id: "b0".into(),
                    name: "后装".into(),
                    paths: vec!["3".into(), "2".into()],
                },
            ],
        }
    }

    #[test]
    fn confirmed_and_claimed_are_audited_idempotent_and_survive_reopen() -> TestResult<()> {
        let (_root, mut store, id, ..) = project()?;
        let original = store.ingest_record(&id)?;
        let file = review();
        let result = store.import_viewer_reviews(&id, &signer("甲"), &file)?;
        assert_eq!(
            (
                result.confirmed,
                result.claimed,
                result.matched,
                result.skipped
            ),
            (1, 1, 0, 0)
        );
        assert_eq!(result.report, store.bom_review_report(&id)?);
        assert!(
            result
                .report
                .rows
                .iter()
                .all(|r| r.state == BomMatchState::Confirmed)
        );
        assert_eq!(result.report.rows[0].decisions[0].occurrences, ["2", "3"]);
        assert_eq!(result.report.rows[1].decisions[0].occurrences, ["1/2"]);
        let audit: String = store.db.query_row("SELECT body FROM viewer_imports WHERE project_id=?1 AND kind='review' AND imported_by='甲'", [&id], |row| row.get(0))?;
        let value: Value = from_json(&audit)?;
        assert_eq!(value["file"]["decisions"][1]["note"], "左侧");
        assert_eq!(value["file"]["decisions"][1]["updated_at_ms"], 15);
        assert_eq!(
            value["applied"][0]["decisions"][0]["occurrences"],
            json!(["2", "3"])
        );
        let root = store.root().to_owned();
        drop(store);
        let mut store = Store::open(root)?;
        let again = store.import_viewer_reviews(&id, &signer("乙"), &file)?;
        assert_eq!((again.confirmed, again.claimed, again.skipped), (0, 0, 2));
        assert_eq!(again.report, result.report);
        assert_eq!(store.ingest_record(&id)?, original);
        Ok(())
    }

    #[test]
    fn late_failure_rolls_back_reviews_draft_cleanup_and_audit() -> TestResult<()> {
        let (_root, mut store, id, cid, agent) = project()?;
        let draft = MaterialProposalDraft {
            step_sha256: sha256_hex(b"step"),
            bom_row: 5,
            occurrences: vec!["1/2".into()],
            reason: "装配位置".into(),
        };
        store.propose_material(&id, &cid, &agent, draft)?;
        let before = store.bom_review_report(&id)?;
        let mut no_paths = review();
        no_paths.decisions[1].verdict = ViewerReviewVerdict::Confirmed {};
        assert!(
            store
                .import_viewer_reviews(&id, &signer("甲"), &no_paths)
                .is_err()
        );
        store.db.execute_batch("CREATE TEMP TRIGGER undo BEFORE INSERT ON viewer_imports BEGIN SELECT RAISE(ABORT,'audit failure'); END;")?;
        assert!(matches!(
            store.import_viewer_reviews(&id, &signer("甲"), &review()),
            Err(StoreError::Sqlite(_))
        ));
        assert_eq!(store.bom_review_report(&id)?, before);
        assert_eq!(store.material_proposals(&id)?.len(), 1);
        let n: i64 = store
            .db
            .query_row("SELECT COUNT(*) FROM viewer_imports", [], |r| r.get(0))?;
        assert_eq!(n, 0);
        store.db.execute_batch("DROP TRIGGER undo")?;
        store.import_viewer_reviews(&id, &signer("甲"), &review())?;
        assert!(store.material_proposals(&id)?.is_empty());
        Ok(())
    }

    #[test]
    fn invalid_second_row_and_exclusive_conflicts_cannot_change_the_first() -> TestResult<()> {
        let (_root, mut store, id, ..) = project()?;
        let before = store.bom_review_report(&id)?;
        let engineer = signer("甲");
        for paths in [
            vec![],
            vec!["1/2", "1/2"],
            vec!["1/999"],
            vec!["1/02"],
            vec!["1"],
            vec!["3"],
        ] {
            let mut file = review();
            file.decisions[1].verdict = ViewerReviewVerdict::Claimed {
                occurrences: paths.into_iter().map(str::to_owned).collect(),
                note: None,
            };
            let err = store
                .import_viewer_reviews(&id, &engineer, &file)
                .err()
                .ok_or("误接受无效安装位置")?;
            assert!(err.to_string().contains("第 5 行"), "{err}");
            assert_eq!(store.bom_review_report(&id)?, before);
        }
        for (key, bad) in [
            ("part_no", json!("错行")),
            ("row_sha256", json!("a".repeat(64))),
            ("bom_row", json!(4)),
            ("bom_row", json!(99)),
        ] {
            let mut value = serde_json::to_value(review())?;
            value["decisions"][1][key] = bad;
            assert!(
                store
                    .import_viewer_reviews(&id, &engineer, &serde_json::from_value(value)?)
                    .is_err()
            );
            assert_eq!(store.bom_review_report(&id)?, before);
        }
        Ok(())
    }

    #[test]
    fn a_settled_assembly_does_not_exclude_a_different_component_inside_it() -> TestResult<()> {
        let (_root, mut store, id, ..) = project()?;
        edit(&store, &id, |data| {
            data["matches"]["lines"][0]["candidates"] = json!([{
                "occurrenceId":"1","bodyCount":0,"subtreeBodyCount":2,"path":["组件"],"component":"组件",
                "basis":{"kind":"controlledAlias","alias":{"from":"组件","to":"4","source":{"kind":"bom","reference":"第 4 行"}}},
                "rank":2
            }]);
        })?;
        let report = store.import_viewer_reviews(&id, &signer("甲"), &review())?;
        assert_eq!((report.matched, report.claimed), (1, 1));
        assert_eq!(report.report.rows[0].state, BomMatchState::Matched);
        assert_eq!(report.report.rows[1].decisions[0].occurrences, ["1/2"]);
        Ok(())
    }

    #[test]
    fn rejected_parent_is_not_evidence_for_two_children_to_share_a_placement() -> TestResult<()> {
        let (_root, mut store, id, ..) = project()?;
        edit(&store, &id, |data| {
            let mut sibling = data["bom"][1].clone();
            sibling["row"] = json!(6);
            sibling["sequence"] = json!("4.2");
            sibling["parentSequence"] = json!("4");
            sibling["partNo"] = json!("6");
            data["bom"][1]["sequence"] = json!("4.1");
            data["bom"][1]["parentSequence"] = json!("4");
            data["bom"] = json!([data["bom"][0], data["bom"][1], sibling]);
        })?;
        let actor = signer("甲");
        let reject = request(
            &store.bom_review_report(&id)?,
            4,
            BomReviewVerdict::Rejected,
            &["2"],
        )?;
        let before = store.review_bom_line(&id, 4, &actor, &reject)?;
        let mut file = review();
        file.decisions = (5..=6)
            .map(|n| ViewerReviewDecision {
                bom_row: n,
                part_no: n.to_string(),
                updated_at_ms: 5,
                row_sha256: None,
                verdict: ViewerReviewVerdict::Claimed {
                    occurrences: vec!["2".into()],
                    note: None,
                },
            })
            .collect();
        let failure = store
            .import_viewer_reviews(&id, &actor, &file)
            .err()
            .ok_or("错误共用了已否认的安装位")?;
        assert!(
            failure.to_string().contains("第 5 行") && failure.to_string().contains("第 6 行"),
            "{failure}"
        );
        assert_eq!(store.bom_review_report(&id)?, before);
        let withdraw = request(&before, 4, BomReviewVerdict::Withdrawn, &[])?;
        store.review_bom_line(&id, 4, &actor, &withdraw)?;
        assert_eq!(store.import_viewer_reviews(&id, &actor, &file)?.claimed, 2);
        let shared = store.bom_review_report(&id)?;
        let mut parent = review();
        parent.decisions.truncate(1);
        parent.decisions[0].verdict = ViewerReviewVerdict::Claimed {
            occurrences: vec!["3".into()],
            note: None,
        };
        let failure = store
            .import_viewer_reviews(&id, &actor, &parent)
            .err()
            .ok_or("共同上级失去安装位置后仍允许重复占用")?;
        assert!(
            failure.to_string().contains("第 5 行") && failure.to_string().contains("第 6 行"),
            "{failure}"
        );
        assert_eq!(store.bom_review_report(&id)?, shared);
        Ok(())
    }

    #[test]
    fn skip_matched_without_overwriting_a_manual_ruling() -> TestResult<()> {
        let (_root, mut store, id, ..) = project()?;
        edit(&store, &id, |a| {
            for i in 0..2 {
                a["matches"]["lines"][0]["candidates"][i]["basis"] = json!({
                    "kind":"controlledAlias","alias":{"from":"垫片","to":"4","source":{"kind":"bom","reference":"第 4 行"}}
                });
            }
        })?;
        let mut file = review();
        let imported = store.import_viewer_reviews(&id, &signer("甲"), &file)?;
        assert_eq!(
            (imported.matched, imported.claimed, imported.confirmed),
            (1, 1, 0)
        );
        assert!(imported.report.rows[0].decisions.is_empty());
        file.decisions[1].verdict = ViewerReviewVerdict::Claimed {
            occurrences: vec!["1/3".into()],
            note: None,
        };
        assert!(matches!(
            store.import_viewer_reviews(&id, &signer("乙"), &file),
            Err(StoreError::Conflict(_))
        ));
        assert_eq!(store.bom_review_report(&id)?, imported.report);
        Ok(())
    }

    #[test]
    fn partial_confirmation_and_explicit_rejection_require_manual_resolution() -> TestResult<()> {
        let (_root, mut store, id, ..) = project()?;
        let actor = signer("甲");
        for verdict in [BomReviewVerdict::Confirmed, BomReviewVerdict::Rejected] {
            let req = request(&store.bom_review_report(&id)?, 4, verdict, &["2"])?;
            let before = store.review_bom_line(&id, 4, &actor, &req)?;
            assert!(
                store
                    .import_viewer_reviews(&id, &signer("乙"), &review())
                    .is_err()
            );
            let mut file = review();
            file.decisions[0].verdict = ViewerReviewVerdict::Claimed {
                occurrences: vec!["2".into(), "3".into()],
                note: None,
            };
            assert!(
                store
                    .import_viewer_reviews(&id, &signer("乙"), &file)
                    .is_err()
            );
            assert_eq!(store.bom_review_report(&id)?, before);
            let req = request(&before, 4, BomReviewVerdict::Withdrawn, &[])?;
            store.review_bom_line(&id, 4, &actor, &req)?;
        }
        Ok(())
    }

    #[test]
    fn only_engineers_and_current_controlled_files_are_accepted() -> TestResult<()> {
        let (_root, mut store, id, _, agent) = project()?;
        for actor in [
            agent,
            Actor::SubAgent {
                agent_id: "test".into(),
            },
            Actor::Studio,
            Actor::Engineer { name: None },
            signer(" "),
        ] {
            assert!(matches!(
                store.import_viewer_reviews(&id, &actor, &review()),
                Err(StoreError::Invalid(_))
            ));
            assert!(matches!(
                store.import_viewer_blocks(&id, &actor, &book()),
                Err(StoreError::Invalid(_))
            ));
        }
        let actor = signer("甲");
        for (key, bad) in [
            ("version", json!(2)),
            ("step_sha256", json!("a".repeat(64))),
            ("bom_sha256", json!("b".repeat(64))),
        ] {
            let mut value = serde_json::to_value(review())?;
            value[key] = bad;
            assert!(
                store
                    .import_viewer_reviews(&id, &actor, &serde_json::from_value(value)?)
                    .is_err()
            );
        }
        for path in ["sources/input.step", "sources/input.xlsx"] {
            let file = store.project_file(&id, path)?;
            let data = fs::read(&file)?;
            fs::write(&file, b"changed")?;
            assert!(store.import_viewer_reviews(&id, &actor, &review()).is_err());
            fs::write(file, data)?;
        }
        edit(&store, &id, |a| a["bomSource"] = Value::Null)?;
        assert!(store.import_viewer_reviews(&id, &actor, &review()).is_err());
        assert!(store.current_bom_reviews(&id)?.is_empty());
        Ok(())
    }

    #[test]
    fn blocks_are_ordered_persistent_and_follow_current_bom_rulings() -> TestResult<()> {
        let (_root, mut store, id, ..) = project()?;
        let actor = signer("甲");
        assert!(!store.viewer_blocks(&id)?.imported);
        let initial = store.import_viewer_blocks(&id, &actor, &book())?;
        assert!(initial.blocks.iter().all(|block| block.bom_rows.is_empty()));
        for (field, bad) in [
            ("version", json!(0)),
            ("stepSha256", json!("b".repeat(64))),
            ("blocks", json!([])),
        ] {
            let mut v = serde_json::to_value(book())?;
            v[field] = bad;
            assert!(
                store
                    .import_viewer_blocks(&id, &actor, &serde_json::from_value(v)?)
                    .is_err()
            );
        }
        for (field, bad) in [
            ("id", json!("b1")),
            ("name", json!(" ")),
            ("paths", json!([])),
            ("paths", json!(["3", "3"])),
            ("paths", json!(["1/99"])),
        ] {
            let mut v = serde_json::to_value(book())?;
            v["blocks"][1][field] = bad;
            assert!(
                store
                    .import_viewer_blocks(&id, &actor, &serde_json::from_value(v)?)
                    .is_err()
            );
        }
        assert_eq!(store.viewer_blocks(&id)?, initial);
        let result = store.import_viewer_reviews(&id, &actor, &review())?;
        let root = store.root().to_owned();
        drop(store);
        let mut store = Store::open(root)?;
        let view = store.viewer_blocks(&id)?;
        assert_eq!(view.blocks[0].block.id, "b1");
        assert_eq!(view.blocks[0].bom_rows, [5]);
        assert_eq!(view.blocks[1].block.paths, ["3", "2"]);
        assert_eq!(view.blocks[1].bom_rows, [4]);
        let withdraw = request(&result.report, 5, BomReviewVerdict::Withdrawn, &[])?;
        store.review_bom_line(&id, 5, &actor, &withdraw)?;
        assert!(store.viewer_blocks(&id)?.blocks[0].bom_rows.is_empty());
        let mut reordered = book();
        reordered.blocks.reverse();
        store.import_viewer_blocks(&id, &signer("乙"), &reordered)?;
        assert_eq!(store.viewer_blocks(&id)?.blocks[0].block.id, "b0");
        fs::write(store.project_file(&id, "sources/input.step")?, b"changed")?;
        assert!(store.viewer_blocks(&id).is_err());
        Ok(())
    }

    #[test]
    fn opening_version_seven_preserves_decisions_and_adds_module_storage() -> TestResult<()> {
        let (_root, mut store, id, ..) = project()?;
        let actor = signer("甲");
        let req = request(
            &store.bom_review_report(&id)?,
            4,
            BomReviewVerdict::Confirmed,
            &["2"],
        )?;
        let before = store.review_bom_line(&id, 4, &actor, &req)?;
        store.db.execute_batch(
            "DROP TABLE viewer_imports; UPDATE meta SET value='7' WHERE key='schema';",
        )?;
        let root = store.root().to_owned();
        drop(store);
        let mut store = Store::open(root)?;
        let version: String =
            store
                .db
                .query_row("SELECT value FROM meta WHERE key='schema'", [], |row| {
                    row.get(0)
                })?;
        assert_eq!(version, "8");
        assert_eq!(store.bom_review_report(&id)?, before);
        assert!(store.import_viewer_blocks(&id, &actor, &book())?.imported);
        Ok(())
    }
}
