//! 导入产品资料：归档原件，保存导入记录，为每道工序建一张空白草稿页。新建项目（命令行和
//! 新建表单）与导入进已有的文件夹项目共用这一套写入。
//!
//! 导入记录原样保存 BOM、实例匹配和发现项。图号带版次的候选和几何体个数只作参考，
//! 不写进页面物料；缺省的数量保持为空，等工程师分料。

use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

use rusqlite::OptionalExtension;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use sop_ingest::{
    BomField, BomLine, BomSheet, MatchReport, OperationAllocation, ProductDraft, same_part_no,
};
use sop_model::{
    BookSheet, DocumentInfo, Finding, ImportWorkbookEvidence, Layout, MaterialLine, MaterialRole,
    Operation, Page, PageHeader, Project, ReferenceAssessment, ReferenceImportDecision, SheetKind,
    Signoff, StoredFile,
};
use tempfile::NamedTempFile;
use ts_rs::TS;

use crate::error::{Result, StoreError, io_at};
use crate::folder::digest;
use crate::layout_draft::{TEMPLATE_SHEET, template_rel};
use crate::store::{Store, from_json, hex, safe_rel, save_library, to_json};

const RECORD: &str = "ingest.json";
const INVESTIGATION: &str = "investigation.json";

/// 一份要归档的原件：存到项目 `sources/` 下的相对路径（以 `/` 分隔），以及它现在所在的位置。
/// 导入文件夹项目时，相对路径就是原件在项目文件夹里的位置。
#[derive(Debug, Clone, Copy)]
pub struct SourceFile<'a> {
    pub name: &'a str,
    pub path: &'a Path,
}

/// 与已暂存的原件绑定的工作簿核对证据。
#[derive(Default)]
pub struct WorkbookImportEvidence {
    pub bom_source: Option<ImportWorkbookEvidence>,
    pub reference_assessment: Option<ReferenceAssessment>,
}

/// 新建项目时的导入结果，供工程师逐项确认。
/// `bom_source` 记文件夹导入实际使用的 BOM 原件和明确声明，不是项目或输出修订。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, optional_fields)]
pub struct IngestRecord {
    /// 归档的原件，路径相对项目目录。
    pub sources: Vec<StoredFile>,
    /// 生产物料清单的物料行。
    pub bom: Vec<BomLine>,
    /// 生产物料清单表头上方的料号、描述、版本等标注。
    #[serde(default)]
    pub bom_fields: Vec<BomField>,
    /// BOM 工作簿里其余的物料表，如调试物料单、PCBA；旧导入记录里没有。
    #[serde(default)]
    pub bom_sheets: Vec<BomSheet>,
    pub matches: MatchReport,
    /// 已确认的工序分料；导入时为空。
    pub allocations: Vec<OperationAllocation>,
    pub findings: Vec<Finding>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bom_source: Option<ImportWorkbookEvidence>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reference_assessment: Option<ReferenceAssessment>,
}

impl IngestRecord {
    /// 按工作表和原件行号找 BOM 行；不给工作表即生产物料清单。
    pub fn bom_line(&self, sheet: Option<&str>, row: u32) -> Option<&BomLine> {
        let lines = match sheet {
            None => &self.bom,
            Some(name) => &self.bom_sheets.iter().find(|s| s.name == name)?.lines,
        };
        lines.iter().find(|line| line.row == row)
    }

    /// 料号属于别的 BOM 行、而不是物料来的那一行时，返回那一行。附表的行也算。
    pub(crate) fn foreign_part_no(
        &self,
        material: &MaterialLine,
        part_no: &str,
    ) -> Option<&BomLine> {
        let lines = || {
            self.bom
                .iter()
                .chain(self.bom_sheets.iter().flat_map(|sheet| &sheet.lines))
        };
        let own = material
            .sources
            .first()
            .and_then(|source| lines().find(|line| line.source == *source));
        if own.is_some_and(|line| same_part_no(&line.part_no, part_no)) {
            return None;
        }
        lines().find(|line| same_part_no(&line.part_no, part_no))
    }

    /// 直接用料来自哪一行生产物料清单。只认分料时写在首项的 BOM 来源：料号和名称可以改，
    /// 后续的分料依据可由 Agent 填写，都不构成关联。
    pub fn material_line(&self, material: &MaterialLine) -> Option<&BomLine> {
        if !matches!(material.role, MaterialRole::Direct) {
            return None;
        }
        let source = material.sources.first()?;
        self.bom.iter().find(|line| line.source == *source)
    }
}

/// 出图用的原件角色和原件在项目文件夹里的位置只留在本地归档，不改变导入记录的 API。
#[derive(Serialize, Deserialize)]
struct ArchivedIngest {
    #[serde(flatten)]
    record: IngestRecord,
    #[serde(default)]
    geometry: Option<ArchivedGeometry>,
    /// 从项目文件夹导入时各原件在文件夹里的相对路径，与 `record.sources` 一一对应。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    folder: Option<Vec<String>>,
}

#[derive(Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
enum ArchivedGeometry {
    Step { index: usize },
    NoStep,
}

/// 导入结果里除项目之外的部分。
struct Ingested {
    bom: Vec<BomLine>,
    bom_fields: Vec<BomField>,
    bom_sheets: Vec<BomSheet>,
    matches: MatchReport,
    allocations: Vec<OperationAllocation>,
    findings: Vec<Finding>,
}

/// 新页面用的版式；用内置版式且公司库里还没有时附上要写进去的母版字节。
type ChosenLayout = (Layout, Option<Vec<u8>>);

impl Store {
    /// 新建项目并导入。项目编号已存在时报冲突，不覆盖已有项目。用上内置版式时先把它写进公司库。
    /// `step_index` 是 `sources` 中经过 STEP 导入的原件位置；仅有实例清单时为 `None`。
    pub fn create_project(
        &mut self,
        draft: ProductDraft,
        sources: &[SourceFile<'_>],
        step_index: Option<usize>,
        layout_id: Option<&str>,
    ) -> Result<Project> {
        let names: Vec<&str> = sources.iter().map(|s| s.name).collect();
        let layout = self.new_project_layout(&draft.project.id, &names, layout_id)?;
        let (project, ingested) = split(draft);
        self.write_ingest(
            project,
            ingested,
            sources,
            step_index,
            layout,
            WorkbookImportEvidence::default(),
        )
    }

    /// 把导入结果写进还没导入过的已有项目（文件夹项目）。项目的编号、名称、型号、版本和文件夹
    /// 保留，只取导入结果里的路线、视图、坐标基准和料号替代。没指定版式时按
    /// [`Store::check_new_project`] 选，只是公司库有好几个版式时用内置版式。
    pub fn import_into(
        &mut self,
        id: &str,
        draft: ProductDraft,
        sources: &[SourceFile<'_>],
        step_index: Option<usize>,
        layout_id: Option<&str>,
    ) -> Result<Project> {
        self.import_into_with_workbook_evidence(
            id,
            draft,
            sources,
            step_index,
            layout_id,
            WorkbookImportEvidence::default(),
        )
    }

    pub fn import_into_with_workbook_evidence(
        &mut self,
        id: &str,
        draft: ProductDraft,
        sources: &[SourceFile<'_>],
        step_index: Option<usize>,
        layout_id: Option<&str>,
        evidence: WorkbookImportEvidence,
    ) -> Result<Project> {
        let names: Vec<&str> = sources.iter().map(|s| s.name).collect();
        let mut project = self.import_target(id, &names)?;
        let layout = if evidence
            .reference_assessment
            .as_ref()
            .is_some_and(|assessment| {
                assessment.decision == ReferenceImportDecision::OmittedByEngineer
            }) {
            // 只排除参考文件而仍取库里唯一版式，可能又正好采用被排除的参考版式。
            self.builtin_project_layout(self.library_or_empty()?.layouts)?
        } else {
            self.resolve_layout(layout_id, true)?
        };
        let (imported, ingested) = split(draft);
        project.route = imported.route;
        project.views = imported.views;
        project.datums = imported.datums;
        project.substitutions = imported.substitutions;
        self.write_ingest(project, ingested, sources, step_index, layout, evidence)
    }

    /// 当前只有调查归档，仍可补路线正式导入。
    pub fn investigation_ready(&self, id: &str) -> Result<bool> {
        Ok(!self.ingest_superseded(id)?
            && self.has_investigation(id)?
            && self.project(id)?.route.is_empty())
    }

    fn has_investigation(&self, id: &str) -> Result<bool> {
        let path = self.project_file(id, INVESTIGATION)?;
        path.try_exists().map_err(io_at(&path))
    }

    /// 空文件夹项目只归档 BOM、STEP 和匹配结果，不写项目、页面或公司库。
    pub fn save_investigation(
        &mut self,
        id: &str,
        draft: ProductDraft,
        sources: &[SourceFile<'_>],
        bom_source: ImportWorkbookEvidence,
    ) -> Result<Project> {
        let names: Vec<&str> = sources.iter().map(|s| s.name).collect();
        let project = self.import_target(id, &names)?;
        if self.has_investigation(id)? {
            return Err(StoreError::Conflict(format!("项目 {id} 已归档调查资料")));
        }
        if project.folder.is_none()
            || !project.book.is_empty()
            || !self.pages(id)?.is_empty()
            || self.latest_revision(id)?.is_some()
        {
            return Err(StoreError::Conflict(
                "只能在空文件夹项目中归档调查资料".into(),
            ));
        }
        if !draft.project.route.is_empty()
            || sources.len() != 2
            || sources[0].name != bom_source.path
        {
            return Err(StoreError::Invalid("调查只接受 BOM 和 STEP 原件".into()));
        }
        let (_, ingested) = split(draft);
        let archived = ArchivedIngest::new(
            &project,
            ingested,
            sources,
            ArchivedGeometry::Step { index: 1 },
            WorkbookImportEvidence {
                bom_source: Some(bom_source),
                reference_assessment: None,
            },
        );
        archived.write(&self.project_dir(id)?, INVESTIGATION, sources, &[], || {
            Ok(())
        })?;
        Ok(project)
    }

    /// 导入进已有项目前的检查：项目在、还没导入过，原件路径合法且不重复。只读，不落盘。
    pub fn check_import(&self, id: &str, source_names: &[&str]) -> Result<()> {
        self.import_target(id, source_names).map(drop)
    }

    fn import_target(&self, id: &str, source_names: &[&str]) -> Result<Project> {
        let project = self.project(id)?;
        if self.imported(&project)? || self.ingest_superseded(id)? {
            return Err(StoreError::Conflict(format!("项目 {id} 已导入过资料")));
        }
        check_names(source_names)?;
        Ok(project)
    }

    /// 文件夹正式导入以项目事务中的路线为提交点；历史记录没有文件夹来源。
    pub(crate) fn imported(&self, project: &Project) -> Result<bool> {
        if !project.route.is_empty() {
            return Ok(true);
        }
        if self.has_investigation(&project.id)? {
            return Ok(false);
        }
        match self.archived_ingest(&project.id) {
            Ok(_) => Ok(true),
            Err(StoreError::NotFound(_)) => Ok(false),
            Err(e) => Err(e),
        }
    }

    /// 归档原件、写导入记录、为每道工序建空白页，整体写入项目。项目目录是本次新建的时，
    /// 任何一步失败都整个删掉；否则删掉本次写的文件。删除失败不影响报告原错误。
    fn write_ingest(
        &mut self,
        mut project: Project,
        ingested: Ingested,
        sources: &[SourceFile<'_>],
        step_index: Option<usize>,
        (layout, builtin): ChosenLayout,
        evidence: WorkbookImportEvidence,
    ) -> Result<Project> {
        let geometry = match step_index {
            Some(index) if index < sources.len() => ArchivedGeometry::Step { index },
            Some(_) => return Err(StoreError::Invalid("STEP 原件不在归档列表中".into())),
            None => ArchivedGeometry::NoStep,
        };
        let reused = if self.has_investigation(&project.id)? {
            if project.route.is_empty() {
                return Err(StoreError::Invalid("正式导入缺少工艺路线".into()));
            }
            self.investigation_sources(&project.id, sources, step_index, &evidence)?
        } else {
            Vec::new()
        };
        let dir = self.project_dir(&project.id)?;
        let pages: Vec<Page> = project
            .route
            .iter()
            .map(|op| blank_page(&project, op, &layout))
            .collect();
        project.book = pages
            .iter()
            .map(|p| BookSheet {
                sheet_name: p.sheet_name.clone(),
                kind: SheetKind::Operation,
                operation_id: Some(p.operation_id.clone()),
                hidden: false,
            })
            .collect();
        let archived = ArchivedIngest::new(&project, ingested, sources, geometry, evidence);
        archived.write(&dir, RECORD, sources, &reused, || {
            if let Some(template) = builtin {
                self.add_builtin_layout(&layout, &template)?;
            }
            self.put_project(&project, &pages)
        })?;
        Ok(project)
    }

    /// 调查时固定先 BOM 后 STEP；补路线时按角色核对，不能用同名参考文件顶替。
    fn investigation_sources(
        &self,
        id: &str,
        sources: &[SourceFile<'_>],
        step_index: Option<usize>,
        evidence: &WorkbookImportEvidence,
    ) -> Result<Vec<StoredFile>> {
        let prior = self.archived_ingest(id)?;
        let mismatch = || StoreError::Conflict("正式导入必须沿用调查时的 BOM 和 STEP 原件".into());
        let [bom, step] = prior.record.sources.as_slice() else {
            return Err(StoreError::Integrity("调查原件记录不完整".into()));
        };
        let workbook = evidence.bom_source.as_ref().ok_or_else(mismatch)?;
        let bom_input = sources
            .iter()
            .find(|s| s.name == workbook.path)
            .ok_or_else(mismatch)?;
        let step_input = step_index
            .and_then(|i| sources.get(i))
            .ok_or_else(mismatch)?;
        if !matches!(prior.geometry, Some(ArchivedGeometry::Step { index: 1 }))
            || !prior.record.bom_source.is_some_and(|original| {
                original.path == workbook.path && original.sha256 == workbook.sha256
            })
        {
            return Err(mismatch());
        }
        for (input, stored) in [(bom_input, bom), (step_input, step)] {
            if stored.path != format!("sources/{}", input.name)
                || digest(input.path)? != stored.sha256
            {
                return Err(mismatch());
            }
            if digest(&self.project_file(id, &stored.path)?)? != stored.sha256 {
                return Err(StoreError::Integrity(format!(
                    "调查原件「{}」的归档摘要不一致",
                    input.name
                )));
            }
        }
        Ok(prior.record.sources)
    }

    /// 新建前的检查：编号未被占用、原件文件名合法且不重复、版式定得下来。只读，不落盘。
    /// 读装配要十几分钟，界面在开始前先调用一次，避免白等。返回新页面要用的版式：
    /// 指定了就用公司库里指定的；没指定时公司库只能有一个版式，一个都没有（或还没有公司库）
    /// 就用内置的通用版式。
    pub fn check_new_project(
        &self,
        id: &str,
        source_names: &[&str],
        layout_id: Option<&str>,
    ) -> Result<Layout> {
        Ok(self.new_project_layout(id, source_names, layout_id)?.0)
    }

    /// [`Store::check_new_project`] 的检查和版式。
    fn new_project_layout(
        &self,
        id: &str,
        source_names: &[&str],
        layout_id: Option<&str>,
    ) -> Result<ChosenLayout> {
        let dir = self.project_dir(id)?;
        match self.project(id) {
            Err(StoreError::NotFound(_)) if !dir.exists() => {}
            Err(StoreError::NotFound(_)) | Ok(_) => {
                return Err(StoreError::Conflict(format!("项目 {id} 已存在")));
            }
            Err(e) => return Err(e),
        }
        check_names(source_names)?;
        self.resolve_layout(layout_id, false)
    }

    /// 新页面用的版式。指定了就用公司库里指定的；没指定时公司库只有一个版式就用它，一个都没有
    /// 就用内置版式。有好几个时，文件夹项目用内置版式（公司库里已有就用那份），其余要指定。
    fn resolve_layout(&self, layout_id: Option<&str>, folder: bool) -> Result<ChosenLayout> {
        let mut layouts = self.library_or_empty()?.layouts;
        if let Some(wanted) = layout_id {
            return layouts
                .into_iter()
                .find(|l| l.id == wanted)
                .map(|layout| (layout, None))
                .ok_or_else(|| StoreError::Invalid(format!("公司库里没有版式「{wanted}」")));
        }
        if layouts.len() == 1
            && let Some(only) = layouts.pop()
        {
            return Ok((only, None));
        }
        if layouts.len() > 1 && !folder {
            return Err(StoreError::Invalid(
                "公司库有多个版式，请选择新项目用哪一个".into(),
            ));
        }
        self.builtin_project_layout(layouts)
    }

    fn builtin_project_layout(&self, layouts: Vec<Layout>) -> Result<ChosenLayout> {
        let (mut layout, template) = sop_writer::builtin_layout(TEMPLATE_SHEET)?;
        if let Some(present) = layouts.into_iter().find(|l| l.id == layout.id) {
            return Ok((present, None));
        }
        layout.template_file = template_rel(&layout.id, &template);
        Ok((layout, Some(template)))
    }

    /// 把内置版式和它的母版写进公司库；还没有公司库时新建。
    fn add_builtin_layout(&mut self, layout: &Layout, template: &[u8]) -> Result<()> {
        let mut library = self.library_or_empty()?;
        library.layouts.push(layout.clone());
        let path = self.library_file(&layout.template_file)?;
        let created = self.put_library_file(&layout.template_file, template)?;
        if let Err(e) = save_library(&self.db, &library) {
            if created {
                let _ = fs::remove_file(&path);
            }
            return Err(e);
        }
        Ok(())
    }

    /// 新建项目时保存的导入记录。
    pub fn ingest_record(&self, id: &str) -> Result<IngestRecord> {
        Ok(self.archived_ingest(id)?.record)
    }

    /// 当前导入里从项目文件夹来的原件：在文件夹里的相对路径和归档记录。没有导入记录或
    /// 不是从文件夹导入的时为空。
    pub(crate) fn folder_sources(&self, id: &str) -> Result<Vec<(String, StoredFile)>> {
        match self.archived_ingest(id) {
            Ok(ArchivedIngest {
                record,
                folder: Some(paths),
                ..
            }) => Ok(paths.into_iter().zip(record.sources).collect()),
            Ok(_) | Err(StoreError::NotFound(_)) => Ok(Vec::new()),
            Err(e) => Err(e),
        }
    }

    fn ingest_superseded(&self, id: &str) -> Result<bool> {
        self.db
            .query_row(
                "SELECT ingest_superseded FROM projects WHERE id = ?1",
                [id],
                |row| row.get(0),
            )
            .optional()?
            .ok_or_else(|| StoreError::NotFound(format!("项目 {id}")))
    }

    fn archived_ingest(&self, id: &str) -> Result<ArchivedIngest> {
        if self.ingest_superseded(id)? {
            return Err(StoreError::NotFound(format!("项目 {id} 的当前导入记录")));
        }
        let name = if self.has_investigation(id)? && self.project(id)?.route.is_empty() {
            INVESTIGATION
        } else {
            RECORD
        };
        let path = self.project_file(id, name)?;
        match fs::read_to_string(&path) {
            Ok(text) => {
                let archive: ArchivedIngest = from_json(&text)?;
                // 归档先于 SQLite 事务完成，中断后仍按未导入处理，不能提前开放正式资料。
                if name == RECORD && archive.folder.is_some() && self.project(id)?.route.is_empty()
                {
                    return Err(StoreError::NotFound(format!("项目 {id} 的正式导入未完成")));
                }
                Ok(archive)
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                Err(StoreError::NotFound(format!("项目 {id} 的导入记录")))
            }
            Err(e) => Err(io_at(&path)(e)),
        }
    }

    /// 当前导入的 STEP 原件及归档时记录的摘要。已替换的导入和实例清单不是出图来源。
    pub fn step_source(&self, id: &str) -> Result<(PathBuf, StoredFile)> {
        let missing = || StoreError::NotFound(format!("项目 {id} 的 STEP 原件"));
        let ArchivedIngest {
            record, geometry, ..
        } = self.archived_ingest(id)?;
        match geometry {
            Some(ArchivedGeometry::Step { index }) => {
                let source = record.sources.into_iter().nth(index).ok_or_else(|| {
                    StoreError::Integrity(format!("项目 {id} 的 STEP 归档位置无效"))
                })?;
                let path = self.project_file(id, &source.path)?;
                match fs::metadata(&path) {
                    Ok(meta) if meta.is_file() => Ok((path, source)),
                    Ok(_) => Err(missing()),
                    Err(e) if e.kind() == io::ErrorKind::NotFound => Err(missing()),
                    Err(e) => Err(io_at(&path)(e)),
                }
            }
            Some(ArchivedGeometry::NoStep) => Err(missing()),
            // 旧归档没有角色字段：用 Part 21 的文件头识别，不依赖上传文件名。
            None => {
                for source in record.sources.into_iter().rev() {
                    let path = self.project_file(id, &source.path)?;
                    if has_step_header(&path)? {
                        return Ok((path, source));
                    }
                }
                Err(missing())
            }
        }
    }
}

impl ArchivedIngest {
    fn new(
        project: &Project,
        ingested: Ingested,
        sources: &[SourceFile<'_>],
        geometry: ArchivedGeometry,
        evidence: WorkbookImportEvidence,
    ) -> Self {
        Self {
            record: IngestRecord {
                sources: Vec::with_capacity(sources.len()),
                bom: ingested.bom,
                bom_fields: ingested.bom_fields,
                bom_sheets: ingested.bom_sheets,
                matches: ingested.matches,
                allocations: ingested.allocations,
                findings: ingested.findings,
                bom_source: evidence.bom_source,
                reference_assessment: evidence.reference_assessment,
            },
            geometry: Some(geometry),
            folder: project
                .folder
                .is_some()
                .then(|| sources.iter().map(|s| s.name.to_owned()).collect()),
        }
    }

    /// 续接调查时只写新增原件，回滚也只删除本次创建的文件。
    fn write(
        mut self,
        dir: &Path,
        name: &str,
        sources: &[SourceFile<'_>],
        reused: &[StoredFile],
        finish: impl FnOnce() -> Result<()>,
    ) -> Result<()> {
        let fresh = !dir.exists();
        let mut written = Vec::new();
        let result = (|| {
            for source in sources {
                if let Some(stored) = reused
                    .iter()
                    .find(|s| s.path.strip_prefix("sources/") == Some(source.name))
                {
                    self.record.sources.push(stored.clone());
                } else {
                    let (stored, path) = archive(dir, source, self.folder.is_some())?;
                    written.extend(path);
                    self.record.sources.push(stored);
                }
            }
            if let Some(bom) = &self.record.bom_source
                && !sources
                    .iter()
                    .zip(&self.record.sources)
                    .any(|(input, stored)| input.name == bom.path && stored.sha256 == bom.sha256)
            {
                return Err(StoreError::Integrity(
                    "BOM 来源核对与归档原件的摘要不一致".into(),
                ));
            }
            let path = dir.join(name);
            fs::create_dir_all(dir).map_err(io_at(dir))?;
            let bytes = to_json(&self)?;
            // 文件夹导入可能在写完记录后、提交项目事务前中断。仅复用完全相同的记录。
            if name == RECORD && self.folder.is_some() && path.try_exists().map_err(io_at(&path))? {
                if !fs::symlink_metadata(&path).map_err(io_at(&path))?.is_file()
                    || fs::read(&path).map_err(io_at(&path))? != bytes.as_bytes()
                {
                    return Err(StoreError::Conflict(
                        "上次导入未完成，请恢复当时的原件后重试".into(),
                    ));
                }
            } else {
                let mut tmp = NamedTempFile::new_in(dir).map_err(io_at(dir))?;
                tmp.write_all(bytes.as_bytes()).map_err(io_at(&path))?;
                tmp.persist_noclobber(&path)
                    .map_err(|e| io_at(&path)(e.error))?;
                written.push(path);
            }
            finish()
        })();
        if result.is_err() {
            if fresh {
                let _ = fs::remove_dir_all(dir);
            } else {
                for path in written {
                    let _ = fs::remove_file(path);
                }
            }
        }
        result
    }
}

fn split(draft: ProductDraft) -> (Project, Ingested) {
    let ProductDraft {
        project,
        bom,
        bom_fields,
        bom_sheets,
        matches,
        allocations,
        findings,
    } = draft;
    (
        project,
        Ingested {
            bom,
            bom_fields,
            bom_sheets,
            matches,
            allocations,
            findings,
        },
    )
}

fn has_step_header(path: &Path) -> Result<bool> {
    let file = match File::open(path) {
        Ok(file) => file,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(false),
        Err(e) => return Err(io_at(path)(e)),
    };
    let mut header = Vec::new();
    file.take(256)
        .read_to_end(&mut header)
        .map_err(io_at(path))?;
    Ok(is_step(&header))
}

/// 文件开头是不是 STEP（ISO 10303-21）的文件头。
pub(crate) fn is_step(head: &[u8]) -> bool {
    let text = head.strip_prefix(b"\xef\xbb\xbf").unwrap_or(head);
    text.trim_ascii_start().starts_with(b"ISO-10303-21;")
}

/// 原件路径各段都要合法，且（不分大小写）不重复。
fn check_names(names: &[&str]) -> Result<()> {
    for (i, name) in names.iter().enumerate() {
        source_path(name)?;
        if names[..i]
            .iter()
            .any(|prior| prior.eq_ignore_ascii_case(name))
        {
            return Err(StoreError::Invalid(format!("原件文件名「{name}」重复")));
        }
    }
    Ok(())
}

/// 以 `/` 分隔的相对路径，每一段都是合法的文件名。
pub(crate) fn source_path(rel: &str) -> Result<&Path> {
    for part in rel.split('/') {
        source_name(part)?;
    }
    safe_rel(rel)
}

/// 原件文件名只能是一个普通文件名。
fn source_name(name: &str) -> Result<()> {
    // 原件需在 Windows 和 Unix 上保留同一个归档名。
    let stem = name
        .split('.')
        .next()
        .unwrap_or_default()
        .to_ascii_uppercase();
    let reserved = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || ["COM", "LPT"].iter().any(|prefix| {
            stem.strip_prefix(prefix).is_some_and(|number| {
                matches!(
                    number,
                    "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
                )
            })
        });
    let ok = !reserved
        && !name.starts_with('.')
        && !name.ends_with(['.', ' '])
        && !name.chars().any(|c| {
            c.is_control() || matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*')
        })
        && safe_rel(name)?.components().count() == 1;
    if ok {
        Ok(())
    } else {
        Err(StoreError::Invalid(format!("原件文件名「{name}」不合法")))
    }
}

/// 返回归档记录和本次创建的路径。重试时复用的文件不参与回滚。
fn archive(
    dir: &Path,
    source: &SourceFile<'_>,
    recover: bool,
) -> Result<(StoredFile, Option<PathBuf>)> {
    let target = dir.join("sources").join(source_path(source.name)?);
    let parent = target.parent().unwrap_or(dir);
    fs::create_dir_all(parent).map_err(io_at(parent))?;
    let mut input = File::open(source.path).map_err(io_at(source.path))?;
    let mut output = NamedTempFile::new_in(parent).map_err(io_at(parent))?;
    let mut hasher = Sha256::new();
    let mut size: u64 = 0;
    let mut buf = vec![0u8; 1 << 20];
    loop {
        let n = input.read(&mut buf).map_err(io_at(source.path))?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
        output.write_all(&buf[..n]).map_err(io_at(&target))?;
        size += n as u64;
    }
    output.as_file().sync_all().map_err(io_at(&target))?;
    let size = u32::try_from(size)
        .map_err(|_| StoreError::Invalid(format!("原件 {} 超过 4 GB", source.name)))?;
    let sha256 = hex(&hasher.finalize());
    let created = match output.persist_noclobber(&target) {
        Ok(_) => Some(target),
        Err(e) if recover && e.error.kind() == io::ErrorKind::AlreadyExists => {
            if !fs::symlink_metadata(&target)
                .map_err(io_at(&target))?
                .is_file()
                || digest(&target)? != sha256
            {
                return Err(StoreError::Conflict(format!(
                    "已有不同的归档原件：{}",
                    source.name
                )));
            }
            None
        }
        Err(e) => return Err(io_at(&target)(e.error)),
    };
    Ok((
        StoredFile {
            path: format!("sources/{}", source.name),
            sha256,
            size,
        },
        created,
    ))
}

/// 工序页页眉的产品栏：名称和型号，以空格相连。
pub(crate) fn product_label(project: &Project) -> String {
    [project.name.trim(), project.model.trim()]
        .into_iter()
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

fn blank_page(project: &Project, op: &Operation, layout: &Layout) -> Page {
    Page {
        id: op.id.clone(),
        operation_id: op.id.clone(),
        sheet_name: op.code.clone(),
        layout_id: layout.id.clone(),
        header: PageHeader {
            product: product_label(project),
            operation_code: op.code.clone(),
            operation_name: op.name.clone(),
            hsf: false,
            esd: false,
            key_station: op.key_station,
        },
        materials: Vec::new(),
        standard: None,
        steps: Vec::new(),
        mutual_check: Vec::new(),
        self_check: Vec::new(),
        notes: Vec::new(),
        technical_requirements: Vec::new(),
        parameters: Vec::new(),
        tools: Vec::new(),
        panels: Vec::new(),
        callouts: Vec::new(),
        overview: None,
        continuation: None,
        overrides: Vec::new(),
        document: DocumentInfo {
            number: String::new(),
            template_no: layout.template_no.clone(),
            page: 1,
            pages: 1,
        },
        signoff: Signoff::default(),
        history: Vec::new(),
    }
}
