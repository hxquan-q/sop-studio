//! 由导入草稿新建项目：归档原件，保存导入记录，为每道工序建一张空白草稿页。
//!
//! 导入记录原样保存 BOM、实例匹配和发现项。图号带版次的候选和几何体个数只作参考，
//! 不写进页面物料；缺省的数量保持为空，等工程师分料。

use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

use rusqlite::OptionalExtension;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use sop_ingest::{BomLine, MatchReport, OperationAllocation, ProductDraft};
use sop_model::{
    BookSheet, DocumentInfo, Finding, Layout, Operation, Page, PageHeader, Project, SheetKind,
    Signoff, StoredFile,
};
use ts_rs::TS;

use crate::error::{Result, StoreError, io_at};
use crate::layout_draft::{TEMPLATE_SHEET, template_rel};
use crate::store::{Store, from_json, hex, safe_rel, save_library, to_json};

const RECORD: &str = "ingest.json";

/// 一份要归档的原件：存到项目 `sources/` 下的文件名，以及它现在所在的位置。
#[derive(Debug, Clone, Copy)]
pub struct SourceFile<'a> {
    pub name: &'a str,
    pub path: &'a Path,
}

/// 新建项目时的导入结果，供工程师逐项确认。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct IngestRecord {
    /// 归档的原件，路径相对项目目录。
    pub sources: Vec<StoredFile>,
    pub bom: Vec<BomLine>,
    pub matches: MatchReport,
    /// 已确认的工序分料；导入时为空。
    pub allocations: Vec<OperationAllocation>,
    pub findings: Vec<Finding>,
}

/// 出图用的原件角色只留在本地归档，不改变导入记录的 API。
#[derive(Serialize, Deserialize)]
struct ArchivedIngest {
    #[serde(flatten)]
    record: IngestRecord,
    #[serde(default)]
    geometry: Option<ArchivedGeometry>,
}

#[derive(Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
enum ArchivedGeometry {
    Step { index: usize },
    NoStep,
}

impl Store {
    /// 新建项目。项目编号已存在时报冲突，不覆盖已有项目。用上内置版式时先把它写进公司库。
    /// `step_index` 是 `sources` 中经过 STEP 导入的原件位置；仅有实例清单时为 `None`。
    pub fn create_project(
        &mut self,
        draft: ProductDraft,
        sources: &[SourceFile<'_>],
        step_index: Option<usize>,
        layout_id: Option<&str>,
    ) -> Result<Project> {
        let geometry = match step_index {
            Some(index) if index < sources.len() => ArchivedGeometry::Step { index },
            Some(_) => return Err(StoreError::Invalid("STEP 原件不在归档列表中".into())),
            None => ArchivedGeometry::NoStep,
        };
        let ProductDraft {
            mut project,
            bom,
            matches,
            allocations,
            findings,
        } = draft;
        let names: Vec<&str> = sources.iter().map(|s| s.name).collect();
        let (layout, builtin) = self.new_project_layout(&project.id, &names, layout_id)?;
        if let Some(template) = builtin {
            self.add_builtin_layout(&layout, &template)?;
        }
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

        // 项目目录是本次新建的；任何一步失败都整个删掉，可以原样重试。
        let written = (|| {
            let archived = sources
                .iter()
                .map(|s| archive(&dir, s))
                .collect::<Result<Vec<_>>>()?;
            let record = IngestRecord {
                sources: archived,
                bom,
                matches,
                allocations,
                findings,
            };
            let path = dir.join(RECORD);
            fs::create_dir_all(&dir).map_err(io_at(&dir))?;
            let archived = ArchivedIngest {
                record,
                geometry: Some(geometry),
            };
            fs::write(&path, to_json(&archived)?).map_err(io_at(&path))?;
            self.put_project(&project, &pages)
        })();
        if let Err(e) = written {
            // 删除失败不影响报告原错误；残留目录会让重试报"已存在"，由使用者清理。
            let _ = fs::remove_dir_all(&dir);
            return Err(e);
        }
        Ok(project)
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

    /// [`Store::check_new_project`] 的检查和版式；用内置版式时附上还没写进公司库的母版字节。
    fn new_project_layout(
        &self,
        id: &str,
        source_names: &[&str],
        layout_id: Option<&str>,
    ) -> Result<(Layout, Option<Vec<u8>>)> {
        let dir = self.project_dir(id)?;
        match self.project(id) {
            Err(StoreError::NotFound(_)) if !dir.exists() => {}
            Err(StoreError::NotFound(_)) | Ok(_) => {
                return Err(StoreError::Conflict(format!("项目 {id} 已存在")));
            }
            Err(e) => return Err(e),
        }
        for (i, name) in source_names.iter().enumerate() {
            source_name(name)?;
            if source_names[..i]
                .iter()
                .any(|prior| prior.eq_ignore_ascii_case(name))
            {
                return Err(StoreError::Invalid(format!("原件文件名「{name}」重复")));
            }
        }
        let mut layouts = self.library_or_empty()?.layouts;
        match layout_id {
            Some(wanted) => layouts
                .into_iter()
                .find(|l| l.id == wanted)
                .map(|layout| (layout, None))
                .ok_or_else(|| StoreError::Invalid(format!("公司库里没有版式「{wanted}」"))),
            None if layouts.len() > 1 => Err(StoreError::Invalid(
                "公司库有多个版式，请选择新项目用哪一个".into(),
            )),
            None => match layouts.pop() {
                Some(layout) => Ok((layout, None)),
                None => {
                    let (mut layout, template) = sop_writer::builtin_layout(TEMPLATE_SHEET)?;
                    layout.template_file = template_rel(&layout.id, &template);
                    Ok((layout, Some(template)))
                }
            },
        }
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

    fn archived_ingest(&self, id: &str) -> Result<ArchivedIngest> {
        let superseded: Option<bool> = self
            .db
            .query_row(
                "SELECT ingest_superseded FROM projects WHERE id = ?1",
                [id],
                |row| row.get(0),
            )
            .optional()?;
        match superseded {
            None => return Err(StoreError::NotFound(format!("项目 {id}"))),
            Some(true) => return Err(StoreError::NotFound(format!("项目 {id} 的当前导入记录"))),
            Some(false) => {}
        }
        let path = self.project_file(id, RECORD)?;
        match fs::read_to_string(&path) {
            Ok(text) => from_json(&text),
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                Err(StoreError::NotFound(format!("项目 {id} 的导入记录")))
            }
            Err(e) => Err(io_at(&path)(e)),
        }
    }

    /// 当前导入的 STEP 原件及归档时记录的摘要。已替换的导入和实例清单不是出图来源。
    pub fn step_source(&self, id: &str) -> Result<(PathBuf, StoredFile)> {
        let missing = || StoreError::NotFound(format!("项目 {id} 的 STEP 原件"));
        let ArchivedIngest { record, geometry } = self.archived_ingest(id)?;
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
    let text = header.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&header);
    Ok(text.trim_ascii_start().starts_with(b"ISO-10303-21;"))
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

/// 边复制边算摘要，写完再改名，中途失败不留半个文件。
fn archive(dir: &Path, source: &SourceFile<'_>) -> Result<StoredFile> {
    let sources = dir.join("sources");
    fs::create_dir_all(&sources).map_err(io_at(&sources))?;
    let target = sources.join(source.name);
    let tmp = sources.join(format!(".{}.tmp", source.name));
    let mut input = File::open(source.path).map_err(io_at(source.path))?;
    let mut output = File::create(&tmp).map_err(io_at(&tmp))?;
    let mut hasher = Sha256::new();
    let mut size: u64 = 0;
    let mut buf = vec![0u8; 1 << 20];
    loop {
        let n = input.read(&mut buf).map_err(io_at(source.path))?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
        output.write_all(&buf[..n]).map_err(io_at(&tmp))?;
        size += n as u64;
    }
    output.sync_all().map_err(io_at(&tmp))?;
    drop(output);
    let size = u32::try_from(size)
        .map_err(|_| StoreError::Invalid(format!("原件 {} 超过 4 GB", source.name)))?;
    fs::rename(&tmp, &target).map_err(io_at(&target))?;
    Ok(StoredFile {
        path: format!("sources/{}", source.name),
        sha256: hex(&hasher.finalize()),
        size,
    })
}

fn blank_page(project: &Project, op: &Operation, layout: &Layout) -> Page {
    let product = [project.name.trim(), project.model.trim()]
        .into_iter()
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    Page {
        id: op.id.clone(),
        operation_id: op.id.clone(),
        sheet_name: op.code.clone(),
        layout_id: layout.id.clone(),
        header: PageHeader {
            product,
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
