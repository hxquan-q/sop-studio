//! 修订的登记、生成、Excel 回收、确认和署名，以及每个修订能否署名的判定。

use std::collections::{BTreeMap, BTreeSet};
use std::fs;

use rusqlite::{OptionalExtension, params};
use sop_ingest::{BomLine, MatchBasis};
use sop_model::{
    Confirmation, FieldRef, FileChange, Finding, FlowStep, Layout, MaterialLine, MaterialRole,
    Operation, Page, Project, ReviewHistory, Revision, RevisionFreshness, RevisionGate,
    RevisionOrigin, Severity, SheetField, SheetKind, SignGate, SignRole, Signature, SourceKind,
    Verdict, WorkState, WorkbookFreshness,
};
use sop_writer::book::{MediaSource, write_book_with_drafts};
use sop_writer::{BookSheetInput, Template, WriteError};

use crate::chat::{draft_findings, unnamed_materials};
use crate::create::IngestRecord;
use crate::error::{Result, StoreError, io_at};
use crate::folder::write_output;
use crate::store::{Store, now, save_project, sha256_hex, to_json};

/// 本工序直接装入的物料已登记实例，或它的 BOM 行有图号完全一致或受控别名的 STEP 实例。
fn has_sure_instance(ingest: &IngestRecord, m: &MaterialLine) -> bool {
    if !matches!(m.role, MaterialRole::Direct) {
        return false;
    }
    if !m.occurrences.is_empty() {
        return true;
    }
    let mut lines = ingest
        .bom
        .iter()
        .filter(|l| l.part_no == m.part_no && m.sources.contains(&l.source));
    let (Some(line), None) = (lines.next(), lines.next()) else {
        return false;
    };
    ingest
        .matches
        .lines
        .iter()
        .filter(|entry| entry.row == line.row)
        .flat_map(|entry| &entry.candidates)
        .any(|c| {
            matches!(
                c.basis,
                MatchBasis::Drawing {
                    needs_confirmation: false,
                    ..
                } | MatchBasis::ControlledAlias { .. }
            )
        })
}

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

/// 对账用的一行 BOM 及其在整份 BOM 里的层级。
struct BomKey<'a> {
    sheet: Option<&'a str>,
    line: &'a BomLine,
    sequence: String,
    parent: Option<String>,
}

/// 导入记录里的受控 BOM 各行：其他物料表的层级序号前加表名，免得和生产物料清单相撞；
/// 表内顶层的行挂在这张表展开的那一行之下，那一行整件装入时表内各行不再单独分料。
fn bom_keys(ingest: &IngestRecord) -> Vec<BomKey<'_>> {
    let mut keys: Vec<BomKey<'_>> = ingest
        .bom
        .iter()
        .map(|line| BomKey {
            sheet: None,
            line,
            sequence: line.sequence.clone(),
            parent: line.parent_sequence.clone(),
        })
        .collect();
    for sheet in &ingest.bom_sheets {
        let expanded = sheet
            .parent_row
            .and_then(|row| ingest.bom.iter().find(|l| l.row == row))
            .map(|l| l.sequence.clone());
        keys.extend(sheet.lines.iter().map(|line| BomKey {
            sheet: Some(&sheet.name),
            line,
            sequence: format!("{}/{}", sheet.name, line.sequence),
            parent: match &line.parent_sequence {
                Some(p) => Some(format!("{}/{p}", sheet.name)),
                None => expanded.clone(),
            },
        }));
    }
    keys
}

/// 交复审做跨工序用量对账。
fn audit_bom<'a>(keys: &'a [BomKey<'a>]) -> Vec<sop_audit::BomRow<'a>> {
    keys.iter()
        .map(|k| sop_audit::BomRow {
            sheet: k.sheet,
            row: k.line.row,
            sequence: &k.sequence,
            parent_sequence: k.parent.as_deref(),
            part_no: &k.line.part_no,
            qty_product: k.line.qty_product.as_ref(),
            source: &k.line.source,
        })
        .collect()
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

/// 写入器或快照规则有兼容性变更时递增，旧快照不作推断。
const WORKBOOK_INPUT_VERSION: &str = "1";

/// 将已存在的真实工序页按项目装订顺序写入；参考目录及流程不自动变成可渲染页。
fn order_workbook_pages(project: &Project, mut pages: Vec<Page>) -> Result<Vec<Page>> {
    let mut index = BTreeMap::new();
    for (position, sheet) in project.book.iter().enumerate() {
        if index
            .insert(sheet.sheet_name.as_str(), (position, sheet))
            .is_some()
        {
            return Err(StoreError::Invalid("项目装订顺序有重复工作表".into()));
        }
    }
    let by_id: BTreeMap<&str, &Page> = pages.iter().map(|page| (page.id.as_str(), page)).collect();
    for page in &pages {
        if let Some((_, sheet)) = index.get(page.sheet_name.as_str()) {
            let matching_kind = match sheet.kind {
                SheetKind::Operation => page.continuation.is_none(),
                SheetKind::Continuation => {
                    page.continuation.is_some()
                        && sheet.operation_id.as_deref() == Some(page.operation_id.as_str())
                }
                _ => false,
            };
            if !matching_kind
                || sheet
                    .operation_id
                    .as_ref()
                    .is_some_and(|id| id != &page.operation_id)
            {
                return Err(StoreError::Invalid(format!(
                    "工作表 {} 的工序或续页归属与装订记录不符",
                    page.sheet_name
                )));
            }
        }
        let Some(link) = &page.continuation else {
            continue;
        };
        let parent = by_id
            .get(link.parent_page.as_str())
            .filter(|main| main.continuation.is_none() && main.operation_id == page.operation_id);
        let acknowledged = matches!(
            link.basis.kind,
            SourceKind::Engineer | SourceKind::ControlledSop
        ) && !link.basis.reference.trim().is_empty()
            && project
                .route
                .iter()
                .filter(|op| op.id == page.operation_id)
                .count()
                == 1;
        let ordered = parent.is_some_and(|main| {
            match (
                index.get(main.sheet_name.as_str()),
                index.get(page.sheet_name.as_str()),
            ) {
                (Some((parent_pos, _)), Some((child_pos, _))) => parent_pos < child_pos,
                _ => true,
            }
        });
        if !acknowledged || !ordered {
            return Err(StoreError::Invalid(format!(
                "续页 {} 缺少已核对的同工序主页或装订顺序不正确",
                page.sheet_name
            )));
        }
        if link.image_only
            && (!page.materials.is_empty()
                || !page.parameters.is_empty()
                || !page.tools.is_empty()
                || page.standard.is_some()
                || !page.steps.is_empty()
                || !page.notes.is_empty()
                || !page.mutual_check.is_empty()
                || !page.self_check.is_empty()
                || !page.technical_requirements.is_empty())
        {
            return Err(StoreError::Invalid(format!(
                "续页 {} 已标记只放图，请把工艺文字和物料留在主页",
                page.sheet_name
            )));
        }
    }
    // 未登记装订顺序的旧表保留原来的相对次序。
    pages.sort_by_key(|page| {
        index
            .get(page.sheet_name.as_str())
            .map_or(usize::MAX, |(i, _)| *i)
    });
    Ok(pages)
}

struct WorkbookInput {
    template: Vec<u8>,
    layout: Layout,
    pages: Vec<Page>,
    hidden: BTreeSet<String>,
    drafts: BTreeSet<String>,
    media: WorkbookMedia,
}

struct WorkbookMedia(BTreeMap<String, WorkbookImage>);

struct WorkbookImage {
    bytes: Vec<u8>,
    digest: String,
}

impl MediaSource for WorkbookMedia {
    fn load(&self, path: &str) -> sop_writer::Result<Vec<u8>> {
        self.0
            .get(path)
            .map(|image| image.bytes.clone())
            .ok_or_else(|| WriteError::InvalidPage("工序图不在输入快照中".into()))
    }
}

impl WorkbookInput {
    fn digest(&self) -> Result<String> {
        let media: BTreeMap<_, _> = self
            .media
            .0
            .iter()
            .map(|(name, image)| (name, &image.digest))
            .collect();
        let json = to_json(&(
            sha256_hex(&self.template),
            &self.layout.map,
            &self.pages,
            &self.hidden,
            &self.drafts,
            media,
        ))?;
        Ok(sha256_hex(json.as_bytes()))
    }

    fn bytes(&self) -> Result<Vec<u8>> {
        let template = Template::open(&self.template)?;
        let sheets: Vec<_> = self
            .pages
            .iter()
            .map(|page| BookSheetInput {
                page,
                hidden: self.hidden.contains(&page.sheet_name),
            })
            .collect();
        let drafts = self.drafts.iter().map(String::as_str).collect();
        Ok(
            write_book_with_drafts(&template, &self.layout, &sheets, &self.media, &drafts)?
                .to_bytes()?,
        )
    }
}

fn save_workbook_input(
    db: &rusqlite::Connection,
    id: &str,
    revision: u32,
    digest: &str,
) -> Result<()> {
    db.execute(
        "INSERT INTO workbook_inputs (project_id, revision, schema_version, digest) VALUES (?1, ?2, ?3, ?4)
         ON CONFLICT (project_id, revision) DO UPDATE SET schema_version = excluded.schema_version, digest = excluded.digest",
        params![id, revision, WORKBOOK_INPUT_VERSION, digest],
    )?;
    Ok(())
}

enum RevisionCurrency {
    Current(Revision),
    Stale,
    UnwritableDraft(WriteError),
}

impl Store {
    pub(crate) fn workbook_freshness(
        &self,
        id: &str,
        revisions: &[Revision],
    ) -> Result<Vec<RevisionFreshness>> {
        let mut stmt = self.db.prepare(
            "SELECT revision, digest FROM workbook_inputs WHERE project_id = ?1 AND schema_version = ?2"
        )?;
        let known: BTreeMap<u32, String> = stmt
            .query_map(params![id, WORKBOOK_INPUT_VERSION], |row| {
                Ok((row.get(0)?, row.get(1)?))
            })?
            .collect::<rusqlite::Result<_>>()?;
        let current = (!known.is_empty())
            .then(|| self.book_input(id).and_then(|input| input.digest()).ok())
            .flatten();
        Ok(revisions
            .iter()
            .map(|rev| RevisionFreshness {
                revision: rev.number,
                state: match (known.get(&rev.number), current.as_ref()) {
                    (Some(saved), Some(now)) if saved == now => WorkbookFreshness::Current,
                    (Some(_), Some(_)) => WorkbookFreshness::Stale,
                    _ => WorkbookFreshness::Unknown,
                },
            })
            .collect())
    }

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
            audit
                .findings
                .extend(unnamed_materials(&self.db, id, &self.pages(id)?)?);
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
            let keys = bom_keys(&ingest);
            let fresh = sop_audit::audit_ingested(
                &self.library()?,
                &project,
                &pages,
                &ingest.findings,
                &audit_bom(&keys),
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
        input_digest: Option<&str>,
    ) -> Result<Revision> {
        let mut project = self.project(id)?;
        let returned = if matches!(origin, RevisionOrigin::ExcelReturn { .. }) {
            let pages = self.pages(id)?;
            let workbook = sop_audit::ReturnWorkbook::open(&pages, bytes).map_err(|error| {
                use sop_audit::AuditError;
                use sop_ingest::CompoundExcelFormat;
                if error.excel_return_code().is_some() {
                    return error;
                }
                match sop_ingest::classify_compound_excel(bytes) {
                    Some(CompoundExcelFormat::LegacyXls) => AuditError::ExcelReturnLegacyXls,
                    Some(CompoundExcelFormat::PasswordProtected) => {
                        AuditError::ExcelReturnPasswordProtected
                    }
                    None => AuditError::ExcelReturnUnreadable,
                }
            })?;
            Some((pages, workbook))
        } else {
            None
        };
        let latest = self.latest_revision(id)?;
        let sha = sha256_hex(bytes);
        if let Some(l) = latest.as_ref().filter(|l| l.file.sha256 == sha) {
            if let Some(digest) =
                input_digest.filter(|_| !matches!(l.origin, RevisionOrigin::ExcelReturn { .. }))
            {
                // 内容相同仍要核对真实归档字节，不能给外部改写的文件补凭证。
                self.revision_bytes(id, l.number)?;
                save_workbook_input(&self.db, id, l.number, digest)?;
            }
            return Ok(l.clone());
        }
        let library = self.library()?;
        let (pages, return_book) = match returned {
            Some((pages, book)) => (pages, Some(book)),
            None => (self.pages(id)?, None),
        };
        let number = latest.as_ref().map_or(1, |l| l.number + 1);
        let ingested = self.review_ingest(id)?;
        let imported = ingested.as_ref().map(|record| record.findings.as_slice());
        let keys = ingested.as_ref().map(bom_keys).unwrap_or_default();
        let bom = audit_bom(&keys);
        let mut audit = match (return_book, imported) {
            (Some(book), imported) => {
                book.audit(&library, &project, &pages, imported, &bom, number)?
            }
            (None, Some(findings)) => sop_audit::audit_ingested(
                &library, &project, &pages, findings, &bom, number, bytes,
            )?,
            (None, None) => sop_audit::audit(&library, &pages, number, bytes)?,
        };
        if imported.is_none() {
            audit.findings.extend(route_findings(&project, &pages));
            if audit.verdict != Verdict::Draft {
                audit.verdict = sop_audit::verdict(&audit.findings);
            }
        }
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
        if let Some(digest) = input_digest {
            save_workbook_input(&tx, id, number, digest)?;
        }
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

    /// 只从通过归档摘要验证的修订和它自己的 XLSX 读取凭证。
    pub fn revision_receipt(&self, id: &str, number: u32) -> Result<sop_model::RevisionReceipt> {
        use sop_model::{ReceiptPicture, ReceiptSourceBinding, ReceiptWorkbook, RevisionReceipt};

        self.project(id)?;
        let (revision, bytes) = self.revision_bytes(id, number)?;
        let workbook = sop_audit::Workbook::open_for_receipt(&bytes)
            .and_then(|book| {
                let sheet_names = book.sheet_names().into_iter().map(str::to_owned).collect();
                let mut image_hashes = BTreeMap::new();
                let embedded_pictures = book
                    .receipt_pictures()?
                    .into_iter()
                    .map(|picture| ReceiptPicture {
                        sheet_name: picture.sheet.into(),
                        drawing_name: picture.name,
                        sha256: image_hashes
                            .entry(picture.media_part)
                            .or_insert_with(|| sha256_hex(picture.bytes))
                            .clone(),
                        from_cell: picture.from_cell,
                        to_cell: picture.to_cell,
                    })
                    .collect();
                Ok(ReceiptWorkbook::Observed {
                    sheet_names,
                    embedded_pictures,
                })
            })
            .unwrap_or(ReceiptWorkbook::NotInspected);
        Ok(RevisionReceipt {
            schema_version: 1,
            project_id: id.into(),
            revision: revision.number,
            xlsx_sha256: revision.file.sha256,
            size: u32::try_from(bytes.len()).map_err(|_| StoreError::RevisionMismatch(number))?,
            created_at: revision.created_at,
            workbook,
            source_binding: ReceiptSourceBinding::NotRecorded,
        })
    }

    /// 按当前配方从受控模板写出整本工作簿，登记为新修订。文件夹项目另复制一份到项目文件夹，
    /// 复制不成不算生成失败，原因记在返回修订的 `output_skipped`。
    pub fn generate(&mut self, id: &str) -> Result<Revision> {
        let input = self.book_input(id)?;
        let digest = input.digest()?;
        let bytes = input.bytes()?;
        let origin = if self.latest_revision(id)?.is_some() {
            RevisionOrigin::Regenerated
        } else {
            RevisionOrigin::Generated
        };
        let project = self.project(id)?;
        let mut rev = self.add_revision(id, origin, &bytes, Some(&digest))?;
        rev.output_skipped = write_output(&project, &rev, &bytes);
        Ok(rev)
    }

    /// 最新修订的归档确实可用，且与按当前配方写出的工作簿字节相同时返回它。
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
        self.checked_revision_data(id, &latest)?;
        match self.book_input(id).and_then(|input| input.bytes()) {
            Ok(bytes) if sha256_hex(&bytes) == latest.file.sha256 => {
                Ok(RevisionCurrency::Current(latest))
            }
            Ok(_) => Ok(RevisionCurrency::Stale),
            // 可编辑但尚不能出表的草稿不影响已登记修订的读取。
            Err(StoreError::Write(err @ WriteError::CellTextLimit { .. })) => {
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
            .review_with_gates(id)?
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
            problems.extend(self.unillustrated_pages(id, &pages, &ingest, operation_ids)?);
        }
        Ok(trim_problems(problems))
    }

    /// 起草核验：页上有在 STEP 里能确定找到实例的物料，图位却都空着，这道工序还没起草完。
    fn unillustrated_pages(
        &self,
        id: &str,
        pages: &[Page],
        ingest: &IngestRecord,
        operation_ids: &[String],
    ) -> Result<Vec<String>> {
        match self.step_source(id) {
            Ok(_) => {}
            Err(StoreError::NotFound(_)) => return Ok(Vec::new()),
            Err(e) => return Err(e),
        }
        let library = self.library()?;
        let mut out = Vec::new();
        for page in pages
            .iter()
            .filter(|p| operation_ids.contains(&p.operation_id))
        {
            let has_slot = library
                .layouts
                .iter()
                .any(|l| l.id == page.layout_id && !l.map.panel_slots.is_empty());
            if !has_slot || page.panels.iter().any(|p| !p.image.trim().is_empty()) {
                continue;
            }
            if let Some(m) = page.materials.iter().find(|m| has_sure_instance(ingest, m)) {
                out.push(format!(
                    "工序页 {} 的图位都空着，物料「{}」在 STEP 里有确定实例：按 cad-illustration 出图，出图作业完成后再交",
                    page.id, m.name
                ));
            }
        }
        Ok(out)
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

    /// XLSX 写入器使用的输入一起读取，图片摘要和实际写入始终来自同一份字节。
    fn book_input(&self, id: &str) -> Result<WorkbookInput> {
        let project = self.project(id)?;
        let pages = order_workbook_pages(&project, self.pages(id)?)?;
        self.input_for_pages(&project, pages)
    }

    /// 画布从与导出相同的写入结果读取单元格与合并区，不登记修订。
    pub fn page_worksheet(&self, id: &str, page_id: &str) -> Result<sop_model::SheetPreview> {
        let project = self.project(id)?;
        let page = self.page(id, page_id)?;
        let sheet = page.sheet_name.clone();
        let mut input = self.input_for_pages(&project, vec![page])?;
        input.hidden.clear();
        let book = sop_writer::SourceBook::open(&input.bytes()?)?;
        Ok(sop_writer::sheet_preview(
            &book,
            &sheet,
            Some(input.layout.map.grid.max_digit_width_px),
            Some(&input.layout.map.print_area),
        )?)
    }

    fn input_for_pages(&self, project: &Project, pages: Vec<Page>) -> Result<WorkbookInput> {
        let id = &project.id;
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
        let template = fs::read(&path)
            .map_err(|_| StoreError::Integrity("归档 SOP 模板读不到，请检查本机版式".into()))?;
        let hidden = pages
            .iter()
            .filter(|page| {
                project
                    .book
                    .iter()
                    .any(|book| book.hidden && book.sheet_name == page.sheet_name)
            })
            .map(|page| page.sheet_name.clone())
            .collect();
        let mut media = BTreeMap::new();
        for page in &pages {
            for panel in &page.panels {
                if media.contains_key(&panel.image) {
                    continue;
                }
                let image_error = |reason| {
                    StoreError::Integrity(format!(
                        "工序页 {} 的图位 {} 配图{reason}，请恢复原图或在工序页重新出图",
                        page.id, panel.id
                    ))
                };
                let path = self
                    .project_file(id, &panel.image)
                    .map_err(|_| image_error("引用无效"))?;
                let bytes = fs::read(path).map_err(|_| image_error("读不到"))?;
                let digest = sha256_hex(&bytes);
                if panel
                    .archived_image_digest()
                    .is_some_and(|prefix| !digest.starts_with(prefix))
                {
                    return Err(image_error("与归档摘要不符"));
                }
                media.insert(panel.image.clone(), WorkbookImage { bytes, digest });
            }
        }
        let ingest = self.review_ingest(id)?;
        let draft_findings = ingest.as_ref().map_or_else(Vec::new, |ingest| {
            sop_audit::recipe_draft_findings(project, &pages, &ingest.findings)
        });
        let agent_drafts = crate::chat::draft_findings(&self.db, id)?;
        let mut drafts: BTreeSet<String> = draft_findings
            .iter()
            .chain(&agent_drafts)
            .filter_map(|f| f.page_id.clone())
            .collect();
        // 以前登记的版式可能没有步骤格。仍可导出，但整本不能当作可下发的工艺。
        if ingest.is_some()
            && !layout
                .map
                .fields
                .iter()
                .any(|field| field.field == SheetField::Steps)
        {
            drafts.extend(pages.iter().map(|page| page.id.clone()));
        }
        Ok(WorkbookInput {
            template,
            layout: layout.clone(),
            pages,
            hidden,
            drafts,
            media: WorkbookMedia(media),
        })
    }

    /// 收回在 Excel 里改过的文件，原样存为新修订。
    pub fn upload(&mut self, id: &str, file_name: &str, bytes: &[u8]) -> Result<Revision> {
        let file_name = required(file_name, "文件名")?;
        self.add_revision(id, RevisionOrigin::ExcelReturn { file_name }, bytes, None)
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
        self.review_with_gates(id)?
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
