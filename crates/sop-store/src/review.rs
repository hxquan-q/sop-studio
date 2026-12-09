//! 修订的登记、生成、Excel 回收、确认和署名，以及每个修订能否署名的判定。

use std::collections::BTreeSet;
use std::fs;

use rusqlite::{OptionalExtension, params};
use sop_model::{
    Confirmation, FieldRef, FileChange, Finding, FlowStep, Operation, Page, Project, ReviewHistory,
    Revision, RevisionGate, RevisionOrigin, Severity, SignGate, SignRole, Signature, Verdict,
    WorkState,
};
use sop_writer::book::write_book_with_drafts;
use sop_writer::{BookSheetInput, Template, WriteError};

use crate::chat::draft_findings;
use crate::create::IngestRecord;
use crate::error::{Result, StoreError, io_at};
use crate::export_media::ExportMedia;
use crate::folder::write_output;
use crate::store::{Store, now, save_project, sha256_hex, to_json};

/// 每个修订能否署名，顺序与修订一致。
///
/// 复审拦下的不能署名；复审需人工看、或差异里有复审覆盖不到的改动时，
/// 须有人针对这份文件的摘要确认过才能署名。
pub fn gates(history: &ReviewHistory) -> Vec<RevisionGate> {
    history
        .revisions
        .iter()
        .map(|rev| {
            let unchecked: Vec<FileChange> = history
                .diffs
                .iter()
                .filter(|d| d.to == rev.number)
                .flat_map(|d| d.changes.iter())
                .filter(|c| match c {
                    FileChange::FileOnly { .. } => true,
                    FileChange::Field { covered, .. } => !covered,
                })
                .cloned()
                .collect();
            let confirmed = history
                .confirmations
                .iter()
                .any(|c| c.revision == rev.number && c.sha256 == rev.file.sha256);
            let gate = match history.audits.iter().find(|a| a.revision == rev.number) {
                None => SignGate::Unaudited,
                Some(a) if a.verdict == Verdict::Draft => SignGate::Draft,
                Some(a) if a.verdict == Verdict::Blocked => SignGate::Blocked,
                Some(a) if a.verdict == Verdict::NeedsReview || !unchecked.is_empty() => {
                    if confirmed {
                        SignGate::Ready
                    } else {
                        SignGate::NeedsConfirmation
                    }
                }
                Some(_) => SignGate::Ready,
            };
            RevisionGate {
                revision: rev.number,
                gate,
                unchecked,
            }
        })
        .collect()
}

fn gate_message(gate: SignGate) -> &'static str {
    match gate {
        SignGate::Ready => "可以署名",
        SignGate::NeedsConfirmation => "有待确认的改动，须先确认",
        SignGate::Draft => "工作簿仍为草稿：请补齐工序配方并提交完整文件，或先确认 Agent 草稿",
        SignGate::Blocked => "复审未通过",
        SignGate::Unaudited => "尚未复审",
        SignGate::OpenComments => "还有未解决的评论",
    }
}

pub(crate) fn role_key(role: SignRole) -> &'static str {
    match role {
        SignRole::Drafter => "drafter",
        SignRole::Reviewer => "reviewer",
        SignRole::Rechecker => "rechecker",
        SignRole::Approver => "approver",
    }
}

pub(crate) fn role_label(role: SignRole) -> &'static str {
    match role {
        SignRole::Drafter => "拟制",
        SignRole::Reviewer => "初审",
        SignRole::Rechecker => "复审",
        SignRole::Approver => "批准",
    }
}

/// 放行前须由人裁定的工序事项，随复审一起记入新修订。
///
/// 需投料的工序在页面上一行物料都没有时，要么补上分料，要么由确认人裁定为例外；
/// 导入时留下的其他工序待确认项一直带着，直到有人确认。
fn route_findings(project: &Project, pages: &[Page]) -> Vec<Finding> {
    let mut out = Vec::new();
    for op in &project.route {
        let own: Vec<&Page> = pages.iter().filter(|p| p.operation_id == op.id).collect();
        let Some(first) = own.first() else {
            continue;
        };
        out.extend(open_route_findings(op).into_iter().map(|f| Finding {
            page_id: Some(first.id.clone()),
            ..f
        }));
        if !op.no_new_material && own.iter().all(|p| p.materials.is_empty()) {
            out.push(Finding {
                id: materials_id(op),
                severity: Severity::Review,
                page_id: Some(first.id.clone()),
                target: FieldRef::Operation {
                    operation_id: op.id.clone(),
                },
                message: format!(
                    "工序 {} 需投料但页面上没有物料，请补上分料，或确认为无新增投料的例外",
                    op.code
                ),
                expected: None,
                actual: None,
                sources: Vec::new(),
            });
        }
    }
    out
}

fn materials_id(op: &Operation) -> String {
    format!("operation:{}:materials", op.code)
}

/// 工序上还没确认的导入待确认项（如工序类别）。缺料项每个修订按页面重算，不在此列。
fn open_route_findings(op: &Operation) -> Vec<Finding> {
    match &op.state {
        WorkState::NeedsConfirmation { findings } | WorkState::Conflict { findings } => findings
            .iter()
            .filter(|f| matches!(f.target, FieldRef::Operation { .. }))
            .filter(|f| f.id != materials_id(op))
            .cloned()
            .collect(),
        _ => Vec::new(),
    }
}

/// 编辑工作页不改变已生成的修订，也不继承那份文件的签审状态。
pub(crate) fn mark_operation_edited(project: &mut Project, operation_id: &str) {
    if let Some(op) = project
        .route
        .iter_mut()
        .find(|entry| entry.id == operation_id)
    {
        let open = open_route_findings(op);
        op.state = if open.is_empty() {
            WorkState::Draft
        } else {
            WorkState::NeedsConfirmation { findings: open }
        };
    }
}

/// 按新修订的复审结果更新有页面的工序状态。
fn update_states(project: &mut Project, pages: &[Page], findings: &[Finding]) {
    for op in &mut project.route {
        let ids: Vec<&str> = pages
            .iter()
            .filter(|p| p.operation_id == op.id)
            .map(|p| p.id.as_str())
            .collect();
        if ids.is_empty() {
            continue;
        }
        let own: Vec<Finding> = findings
            .iter()
            .filter(|f| f.page_id.as_deref().is_some_and(|p| ids.contains(&p)))
            .cloned()
            .collect();
        op.state = if own.iter().any(|f| f.severity == Severity::Blocking) {
            WorkState::Conflict { findings: own }
        } else if own.is_empty() {
            WorkState::ReadyForReview
        } else {
            WorkState::NeedsConfirmation { findings: own }
        };
    }
}

fn has_pages(pages: &[Page], operation_id: &str) -> bool {
    pages.iter().any(|p| p.operation_id == operation_id)
}

/// 核验不过时最多列出的原因条数。
const MAX_STEP_PROBLEMS: usize = 10;

/// 发现所属的工序：整道工序的发现直接给出，其余按所在页。
pub fn finding_operation<'a>(f: &'a Finding, pages: &'a [Page]) -> Option<&'a str> {
    if let FieldRef::Operation { operation_id } = &f.target {
        return Some(operation_id);
    }
    let page_id = f.page_id.as_deref()?;
    pages
        .iter()
        .find(|p| p.id == page_id)
        .map(|p| p.operation_id.as_str())
}

fn describe(f: &Finding) -> String {
    match &f.page_id {
        Some(page) => format!("{page} {}（{}）", f.message, f.id),
        None => format!("{}（{}）", f.message, f.id),
    }
}

fn is_agent_draft(f: &Finding) -> bool {
    f.id.starts_with("agent-draft:")
}

fn trim_problems(mut problems: Vec<String>) -> Vec<String> {
    if problems.len() > MAX_STEP_PROBLEMS {
        let rest = problems.len() - MAX_STEP_PROBLEMS;
        problems.truncate(MAX_STEP_PROBLEMS);
        problems.push(format!("另有 {rest} 项"));
    }
    problems
}

fn no_ingest() -> Vec<String> {
    vec!["项目还没有导入记录".to_owned()]
}

pub(crate) fn required(value: &str, what: &str) -> Result<String> {
    let v = value.trim();
    if v.is_empty() {
        Err(StoreError::Invalid(format!("请填写{what}")))
    } else {
        Ok(v.to_owned())
    }
}

enum RevisionCurrency {
    Current(Revision),
    Stale,
    UnwritableDraft(WriteError),
}

impl Store {
    fn review_ingest(&self, id: &str) -> Result<Option<IngestRecord>> {
        match self.ingest_record(id) {
            Ok(record) => Ok(Some(record)),
            Err(StoreError::NotFound(_)) => Ok(None),
            Err(e) => Err(e),
        }
    }

    /// 只更新可操作的最新修订视图；历史审计和既有签字记录原样保留。
    pub(crate) fn refresh_draft_gate(&self, id: &str, history: &mut ReviewHistory) -> Result<()> {
        let Some(latest) = history.revisions.last() else {
            return Ok(());
        };
        let Some(audit) = history
            .audits
            .iter_mut()
            .find(|a| a.revision == latest.number)
        else {
            return Ok(());
        };
        let agent_drafts = draft_findings(&self.db, id)?;
        if !agent_drafts.is_empty() {
            audit.verdict = Verdict::Draft;
            audit.findings.extend(agent_drafts);
            return Ok(());
        }
        if audit.verdict == Verdict::Draft {
            return Ok(());
        }
        let Some(ingest) = self.review_ingest(id)? else {
            return Ok(());
        };
        let pages = self.pages(id)?;
        let project = self.project(id)?;
        let drafts = sop_audit::recipe_draft_findings(&project, &pages, &ingest.findings);
        if !drafts.is_empty() {
            audit.verdict = Verdict::Draft;
            audit.findings.retain(|f| {
                !drafts
                    .iter()
                    .any(|d| d.id == f.id && d.page_id == f.page_id)
            });
            audit.findings.extend(drafts);
        } else {
            // 配方补齐也不能沿用旧文件的放行判定，例如原文件按默认“无”出表，
            // 而工程师后来裁定为“有”。
            let path = self.project_file(id, &latest.file.path)?;
            let bytes = fs::read(&path).map_err(io_at(&path))?;
            let fresh = sop_audit::audit_ingested(
                &self.library()?,
                &project,
                &pages,
                &ingest.findings,
                latest.number,
                &bytes,
            )?;
            if fresh.verdict != Verdict::Pass {
                *audit = fresh;
            }
        }
        Ok(())
    }

    /// 登记一个新修订：先对文件复审、与上一修订比差异，都成功后才存文件和记录。
    /// 与最新修订字节相同时不新建，直接返回最新修订。
    pub(crate) fn add_revision(
        &mut self,
        id: &str,
        origin: RevisionOrigin,
        bytes: &[u8],
    ) -> Result<Revision> {
        let mut project = self.project(id)?;
        let latest = self.latest_revision(id)?;
        let sha = sha256_hex(bytes);
        if let Some(l) = latest.as_ref().filter(|l| l.file.sha256 == sha) {
            return Ok(l.clone());
        }
        let library = self.library()?;
        let pages = self.pages(id)?;
        let number = latest.as_ref().map_or(1, |l| l.number + 1);
        let audit = if let Some(ingest) = self.review_ingest(id)? {
            sop_audit::audit_ingested(&library, &project, &pages, &ingest.findings, number, bytes)?
        } else {
            let mut audit = sop_audit::audit(&library, &pages, number, bytes)?;
            audit.findings.extend(route_findings(&project, &pages));
            if audit.verdict != Verdict::Draft {
                audit.verdict = sop_audit::verdict(&audit.findings);
            }
            audit
        };
        let diff = match &latest {
            Some(parent) => {
                let (_, before) = self.revision_bytes(id, parent.number)?;
                Some(sop_audit::diff(
                    &library,
                    &pages,
                    (parent.number, &before),
                    (number, bytes),
                )?)
            }
            None => None,
        };
        let file = self.store_file(id, bytes)?;
        let rev = Revision {
            number,
            origin,
            file,
            created_at: now()?,
            parent: latest.map(|l| l.number),
            output_skipped: None,
        };
        update_states(&mut project, &pages, &audit.findings);

        let tx = self.db.transaction()?;
        tx.execute(
            "INSERT INTO revisions (project_id, number, sha256, body) VALUES (?1, ?2, ?3, ?4)",
            params![id, number, rev.file.sha256, to_json(&rev)?],
        )?;
        tx.execute(
            "INSERT INTO audits (project_id, revision, body) VALUES (?1, ?2, ?3)",
            params![id, number, to_json(&audit)?],
        )?;
        if let Some(d) = &diff {
            tx.execute(
                "INSERT INTO diffs (project_id, to_rev, body) VALUES (?1, ?2, ?3)",
                params![id, number, to_json(d)?],
            )?;
        }
        save_project(&tx, &project)?;
        tx.commit()?;
        Ok(rev)
    }

    /// 按当前配方从受控模板写出整本工作簿，登记为新修订。文件夹项目另复制一份到项目文件夹，
    /// 复制不成不算生成失败，原因记在返回修订的 `output_skipped`。
    pub fn generate(&mut self, id: &str) -> Result<Revision> {
        let bytes = self.book_bytes(id)?;
        let origin = if self.latest_revision(id)?.is_some() {
            RevisionOrigin::Regenerated
        } else {
            RevisionOrigin::Generated
        };
        let project = self.project(id)?;
        let mut rev = self.add_revision(id, origin, &bytes)?;
        rev.output_skipped = write_output(&project, &rev, &bytes);
        Ok(rev)
    }

    /// 最新修订与按当前配方写出的工作簿字节相同时返回它。
    pub fn current_revision(&self, id: &str) -> Result<Option<Revision>> {
        match self.revision_currency(id)? {
            RevisionCurrency::Current(rev) => Ok(Some(rev)),
            RevisionCurrency::Stale | RevisionCurrency::UnwritableDraft(_) => Ok(None),
        }
    }

    fn revision_currency(&self, id: &str) -> Result<RevisionCurrency> {
        let Some(latest) = self.latest_revision(id)? else {
            return Ok(RevisionCurrency::Stale);
        };
        match self.book_bytes(id) {
            Ok(bytes) if sha256_hex(&bytes) == latest.file.sha256 => {
                Ok(RevisionCurrency::Current(latest))
            }
            Ok(_) => Ok(RevisionCurrency::Stale),
            // 可编辑但尚不能出表的草稿不影响已登记修订的读取。
            Err(StoreError::Write(err @ WriteError::CellTextTooLong { .. })) => {
                Ok(RevisionCurrency::UnwritableDraft(err))
            }
            Err(err) => Err(err),
        }
    }

    /// 按主流程的一步从项目数据核验，返回没做到的地方，空表示通过。起草和复审要对照
    /// 当前页面的修订，修订落后于页面时返回 `None`，等下次生成修订后再核验。
    pub(crate) fn step_problems(
        &self,
        id: &str,
        step: FlowStep,
        operation_ids: &[String],
    ) -> Result<Option<Vec<String>>> {
        let problems = match step {
            FlowStep::Import => match self.review_ingest(id)? {
                Some(_) => Vec::new(),
                None => no_ingest(),
            },
            FlowStep::BomMatch => match self.review_ingest(id)? {
                Some(ingest) => {
                    let settled = self.settled_findings(id)?;
                    ingest
                        .findings
                        .iter()
                        .filter(|f| f.id.starts_with("bom:") && !settled.contains(&f.id))
                        .map(describe)
                        .collect()
                }
                None => no_ingest(),
            },
            FlowStep::Generate => match self.revision_currency(id)? {
                RevisionCurrency::Current(_) => Vec::new(),
                RevisionCurrency::Stale => {
                    vec!["最新修订与当前页面不一致，或还没有修订".to_owned()]
                }
                RevisionCurrency::UnwritableDraft(err) => vec![err.to_string()],
            },
            FlowStep::Draft | FlowStep::Review => match self.current_revision(id)? {
                Some(rev) => {
                    return self
                        .revision_problems(id, step, operation_ids, &rev)
                        .map(Some);
                }
                None => return Ok(None),
            },
        };
        Ok(Some(trim_problems(problems)))
    }

    /// 起草和复审两步按修订 `rev` 的复审结论核验；`rev` 须是当前页面的修订。
    pub(crate) fn revision_problems(
        &self,
        id: &str,
        step: FlowStep,
        operation_ids: &[String],
        rev: &Revision,
    ) -> Result<Vec<String>> {
        let pages = self.pages(id)?;
        let in_scope = |f: &&Finding| {
            step != FlowStep::Draft
                || finding_operation(f, &pages)
                    .is_some_and(|op| operation_ids.iter().any(|o| o == op))
        };
        let mut problems: Vec<String> = self
            .review_state(id)?
            .history
            .audits
            .iter()
            .filter(|a| a.revision == rev.number)
            .flat_map(|a| a.findings.iter())
            .filter(|f| f.severity == Severity::Blocking && !is_agent_draft(f))
            .filter(in_scope)
            .map(describe)
            .collect();
        if step == FlowStep::Draft
            && let Some(ingest) = self.review_ingest(id)?
        {
            let project = self.project(id)?;
            problems.extend(
                sop_audit::recipe_draft_findings(&project, &pages, &ingest.findings)
                    .iter()
                    .filter(in_scope)
                    .filter(|f| !self.covered_by_agent_draft(id, f))
                    .map(describe),
            );
        }
        Ok(trim_problems(problems))
    }

    /// 起草核验时，HSF/ESD 与工序类别只要 Agent 已写入草稿即不再打回任务（签署门禁仍由工程师确认把关）。
    fn covered_by_agent_draft(&self, id: &str, finding: &Finding) -> bool {
        let Some(page_id) = finding.page_id.as_deref() else {
            return false;
        };
        let is_draftable = matches!(
            finding.target,
            sop_model::FieldRef::Header {
                field: sop_model::HeaderField::Hsf | sop_model::HeaderField::Esd
            }
        ) || (matches!(finding.target, sop_model::FieldRef::Operation { .. })
            && finding.id.ends_with(":kind"));
        if !is_draftable {
            return false;
        }
        self.page_drafts(id, page_id)
            .map(|drafts| drafts.iter().any(|w| w.target == finding.target))
            .unwrap_or(false)
    }

    /// 按当前配方从受控模板写出的整本工作簿。
    fn book_bytes(&self, id: &str) -> Result<Vec<u8>> {
        let project = self.project(id)?;
        let pages = self.pages(id)?;
        let Some(first) = pages.first() else {
            return Err(StoreError::Invalid("项目还没有工序页，无法生成".into()));
        };
        if let Some(other) = pages.iter().find(|p| p.layout_id != first.layout_id) {
            return Err(StoreError::Invalid(format!(
                "工序页 {} 用版式 {}，与 {} 的 {} 不同，暂不能写进同一本工作簿",
                other.id, other.layout_id, first.id, first.layout_id
            )));
        }
        let library = self.library()?;
        let layout = library
            .layouts
            .iter()
            .find(|l| l.id == first.layout_id)
            .ok_or_else(|| StoreError::NotFound(format!("版式 {}", first.layout_id)))?;
        let path = self.library_file(&layout.template_file)?;
        let template = Template::open(&fs::read(&path).map_err(io_at(&path))?)?;
        let sheets: Vec<BookSheetInput<'_>> = pages
            .iter()
            .map(|page| BookSheetInput {
                page,
                hidden: project
                    .book
                    .iter()
                    .any(|b| b.sheet_name == page.sheet_name && b.hidden),
            })
            .collect();
        let draft_findings = self.review_ingest(id)?.map_or_else(Vec::new, |ingest| {
            sop_audit::recipe_draft_findings(&project, &pages, &ingest.findings)
        });
        let agent_drafts = crate::chat::draft_findings(&self.db, id)?;
        let drafts: BTreeSet<&str> = draft_findings
            .iter()
            .chain(&agent_drafts)
            .filter_map(|f| f.page_id.as_deref())
            .collect();
        Ok(write_book_with_drafts(
            &template,
            layout,
            &sheets,
            &ExportMedia::new(self.project_dir(id)?, &project, &pages),
            &drafts,
        )?
        .to_bytes()?)
    }

    /// 收回在 Excel 里改过的文件，原样存为新修订。
    pub fn upload(&mut self, id: &str, file_name: &str, bytes: &[u8]) -> Result<Revision> {
        let file_name = required(file_name, "文件名")?;
        self.add_revision(id, RevisionOrigin::ExcelReturn { file_name }, bytes)
    }

    /// 只能对最新修订操作，且调用方看到的摘要须与记录和磁盘文件一致。
    fn current(&self, id: &str, number: u32, sha256: &str) -> Result<Revision> {
        let latest = self
            .latest_revision(id)?
            .ok_or_else(|| StoreError::NotFound("修订".into()))?;
        if latest.number != number {
            return Err(StoreError::Conflict(format!(
                "只能对最新的修订 {} 操作，修订 {number} 已不是最新",
                latest.number
            )));
        }
        if latest.file.sha256 != sha256 {
            return Err(StoreError::Conflict(
                "文件摘要与修订记录不一致，请刷新后再操作".into(),
            ));
        }
        self.revision_bytes(id, number)?;
        Ok(latest)
    }

    pub fn gate(&self, id: &str, number: u32) -> Result<RevisionGate> {
        self.review_state(id)?
            .gates
            .into_iter()
            .find(|g| g.revision == number)
            .ok_or_else(|| StoreError::NotFound(format!("修订 {number}")))
    }

    /// 确认一个修订里复审覆盖不到或需人工看的改动。
    pub fn confirm(
        &mut self,
        id: &str,
        number: u32,
        sha256: &str,
        name: &str,
        note: Option<&str>,
    ) -> Result<Confirmation> {
        let name = required(name, "确认人姓名")?;
        let rev = self.current(id, number, sha256)?;
        let gate = self.gate(id, number)?.gate;
        if gate != SignGate::NeedsConfirmation {
            return Err(StoreError::Conflict(format!(
                "修订 {number} 不需要确认：{}",
                gate_message(gate)
            )));
        }
        let confirmation = Confirmation {
            revision: number,
            sha256: rev.file.sha256,
            name,
            confirmed_at: now()?,
            note: note
                .map(str::trim)
                .filter(|n| !n.is_empty())
                .map(str::to_owned),
        };
        let mut project = self.project(id)?;
        let pages = self.pages(id)?;
        for op in &mut project.route {
            if matches!(op.state, WorkState::NeedsConfirmation { .. }) && has_pages(&pages, &op.id)
            {
                op.state = WorkState::ReadyForReview;
            }
        }
        let tx = self.db.transaction()?;
        tx.execute(
            "INSERT INTO confirmations (project_id, revision, body) VALUES (?1, ?2, ?3)",
            params![id, number, to_json(&confirmation)?],
        )?;
        save_project(&tx, &project)?;
        tx.commit()?;
        Ok(confirmation)
    }

    /// 在最新修订上署名。署名绑定文件摘要，是署名记录而非身份认证。
    pub fn sign(
        &mut self,
        id: &str,
        number: u32,
        sha256: &str,
        name: &str,
        role: SignRole,
    ) -> Result<Signature> {
        let name = required(name, "署名人姓名")?;
        let rev = self.current(id, number, sha256)?;
        let gate = self.gate(id, number)?.gate;
        if gate == SignGate::OpenComments {
            self.no_open_comments(id)?;
        }
        if gate != SignGate::Ready {
            return Err(StoreError::Conflict(format!(
                "修订 {number} 不能署名：{}",
                gate_message(gate)
            )));
        }
        let taken: Option<i64> = self
            .db
            .query_row(
                "SELECT 1 FROM signatures WHERE project_id = ?1 AND revision = ?2 AND role = ?3",
                params![id, number, role_key(role)],
                |r| r.get(0),
            )
            .optional()?;
        if taken.is_some() {
            return Err(StoreError::Conflict(format!(
                "修订 {number} 已有{}署名",
                role_label(role)
            )));
        }
        let signature = Signature {
            revision: number,
            sha256: rev.file.sha256,
            name,
            role,
            signed_at: now()?,
        };
        let mut project = self.project(id)?;
        if role == SignRole::Approver {
            let pages = self.pages(id)?;
            for op in &mut project.route {
                // 署名属于已生成的文件；后来编辑的工作页仍是草稿。
                if !matches!(op.state, WorkState::Draft) && has_pages(&pages, &op.id) {
                    op.state = WorkState::Signed { revision: number };
                }
            }
        }
        let tx = self.db.transaction()?;
        tx.execute(
            "INSERT INTO signatures (project_id, revision, role, body) VALUES (?1, ?2, ?3, ?4)",
            params![id, number, role_key(role), to_json(&signature)?],
        )?;
        save_project(&tx, &project)?;
        tx.commit()?;
        Ok(signature)
    }
}
