//! 从一个导出目录导入公司库、项目、工序页、模板、配图和已有修订。
//!
//! 目录结构与前端夹具相同：`library.json`（可无）、`project.json`、`pages/*.json`、
//! `review.json`（可无）、`templates/`、`media/`、`revisions/`。先核对全部内容，
//! 有冲突就什么都不写；同一目录重复导入不会产生新记录。

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use rusqlite::params;
use serde::Serialize;
use serde::de::DeserializeOwned;
use sop_model::{
    AuditResult, CompanyLibrary, Confirmation, FileDiff, Page, Project, ReviewHistory, Revision,
    Signature, WorkState,
};
use ts_rs::TS;

use crate::error::{Result, StoreError, io_at};
use crate::layout_draft::{TEMPLATE_SHEET, template_rel};
use crate::review::{role_key, role_label};
use crate::store::{
    Store, check_id, safe_rel, save_library, save_pages, save_project, sha256_hex, to_json,
};

/// 项目本身的导入结果。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum ProjectImport {
    Created,
    Unchanged,
    Replaced,
}

/// 一次导入实际写入了什么，以及没能导入的确认和署名。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ImportReport {
    pub project_id: String,
    pub library_added: usize,
    pub project: ProjectImport,
    pub files_copied: usize,
    pub revisions_added: usize,
    pub revisions_kept: usize,
    pub confirmations: usize,
    pub signatures: usize,
    pub dropped: Vec<String>,
}

struct NewRevision {
    revision: Revision,
    bytes: Vec<u8>,
    audit: AuditResult,
    diff: Option<FileDiff>,
}

fn read_json<T: DeserializeOwned>(path: &Path) -> Result<T> {
    let text = fs::read_to_string(path).map_err(io_at(path))?;
    serde_json::from_str(&text)
        .map_err(|e| StoreError::Invalid(format!("{} 格式有误：{e}", path.display())))
}

pub(crate) fn empty_library() -> CompanyLibrary {
    CompanyLibrary {
        layouts: Vec::new(),
        standards: Vec::new(),
        tools: Vec::new(),
        step_phrases: Vec::new(),
        standard_parts: Vec::new(),
        consumables: Vec::new(),
    }
}

fn empty_history() -> ReviewHistory {
    ReviewHistory {
        subject: String::new(),
        revisions: Vec::new(),
        diffs: Vec::new(),
        audits: Vec::new(),
        confirmations: Vec::new(),
        signatures: Vec::new(),
    }
}

/// 按主键合并一类条目：新主键追加，同主键同内容跳过，同主键不同内容报冲突。
fn merge<T: Clone + PartialEq>(
    have: &mut Vec<T>,
    add: &[T],
    key: impl Fn(&T) -> String,
    what: &str,
) -> Result<usize> {
    let mut added = 0;
    for item in add {
        let k = key(item);
        match have.iter().find(|h| key(h) == k) {
            Some(h) if h == item => {}
            Some(_) => {
                return Err(StoreError::Conflict(format!(
                    "公司库里已有{what}「{k}」，内容与导入的不同"
                )));
            }
            None => {
                have.push(item.clone());
                added += 1;
            }
        }
    }
    Ok(added)
}

fn merge_library(have: &mut CompanyLibrary, add: &CompanyLibrary) -> Result<usize> {
    Ok(
        merge(&mut have.layouts, &add.layouts, |l| l.id.clone(), "版式")?
            + merge(
                &mut have.standards,
                &add.standards,
                |s| s.id.clone(),
                "规范",
            )?
            + merge(&mut have.tools, &add.tools, |t| t.id.clone(), "工具")?
            + merge(
                &mut have.step_phrases,
                &add.step_phrases,
                |s| s.id.clone(),
                "标准步骤句",
            )?
            + merge(
                &mut have.standard_parts,
                &add.standard_parts,
                |p| p.part_no.clone(),
                "标准件",
            )?
            + merge(
                &mut have.consumables,
                &add.consumables,
                |c| c.part_no.clone().unwrap_or_else(|| c.name.clone()),
                "耗材",
            )?,
    )
}

/// 工序状态随复审和署名变化，比较配方时不计。
fn without_states(project: &Project) -> Project {
    let mut p = project.clone();
    for op in &mut p.route {
        op.state = WorkState::Draft;
    }
    p
}

/// 目录下的全部文件（含子目录），返回排好序的相对路径；目录不存在时为空。
fn list_files(dir: &Path) -> Result<Vec<PathBuf>> {
    let mut out = Vec::new();
    if !dir.is_dir() {
        return Ok(out);
    }
    let mut stack = vec![PathBuf::new()];
    while let Some(rel) = stack.pop() {
        let here = dir.join(&rel);
        for entry in fs::read_dir(&here).map_err(io_at(&here))? {
            let entry = entry.map_err(io_at(&here))?;
            let kind = entry.file_type().map_err(io_at(&here))?;
            let path = rel.join(entry.file_name());
            if kind.is_dir() {
                stack.push(path);
            } else if kind.is_file() {
                out.push(path);
            }
        }
    }
    out.sort();
    Ok(out)
}

/// 列出要复制的文件：目标已有且内容相同就跳过，内容不同报冲突。
fn plan_copies(from: &Path, to: &Path, plan: &mut Vec<(PathBuf, PathBuf)>) -> Result<()> {
    for rel in list_files(from)? {
        let src = from.join(&rel);
        let dst = to.join(&rel);
        if dst.exists() {
            let incoming = fs::read(&src).map_err(io_at(&src))?;
            let present = fs::read(&dst).map_err(io_at(&dst))?;
            if incoming != present {
                return Err(StoreError::Conflict(format!(
                    "{} 已存在但内容与导入的不同",
                    dst.display()
                )));
            }
        } else {
            plan.push((src, dst));
        }
    }
    Ok(())
}

/// 读出 `pages/*.json`，按项目整书目录的表序排列。
fn read_pages(dir: &Path, project: &Project) -> Result<Vec<Page>> {
    let pages_dir = dir.join("pages");
    let mut keyed = Vec::new();
    for rel in list_files(&pages_dir)? {
        if rel.extension().is_none_or(|e| e != "json") {
            continue;
        }
        let page: Page = read_json(&pages_dir.join(&rel))?;
        if !project.route.iter().any(|o| o.id == page.operation_id) {
            return Err(StoreError::Invalid(format!(
                "工序页 {} 属于工序 {}，项目路线里没有这道工序",
                page.id, page.operation_id
            )));
        }
        let pos = project
            .book
            .iter()
            .position(|b| b.sheet_name == page.sheet_name)
            .ok_or_else(|| {
                StoreError::Invalid(format!(
                    "工序页 {} 的表名「{}」不在项目的整书目录里",
                    page.id, page.sheet_name
                ))
            })?;
        keyed.push((pos, page));
    }
    keyed.sort_by_key(|(pos, _)| *pos);
    Ok(keyed.into_iter().map(|(_, p)| p).collect())
}

fn found_or_planned(path: &Path, copies: &[(PathBuf, PathBuf)]) -> bool {
    path.exists() || copies.iter().any(|(_, dst)| dst == path)
}

impl Store {
    /// 只初始化或扩充公司库，不导入项目。受控母版不由安装包分发。
    pub fn import_library(
        &mut self,
        incoming: CompanyLibrary,
        templates: BTreeMap<String, Vec<u8>>,
    ) -> Result<CompanyLibrary> {
        let mut library = match self.library() {
            Ok(library) => library,
            Err(StoreError::NotFound(_)) => empty_library(),
            Err(e) => return Err(e),
        };
        merge_library(&mut library, &incoming)?;
        if library.layouts.is_empty() {
            return Err(StoreError::Invalid("公司库中没有版式".into()));
        }
        let mut copies = Vec::new();
        let mut checked = BTreeSet::new();
        for layout in &incoming.layouts {
            let name = layout.template_file.as_str();
            let valid_name = name
                .strip_prefix("templates/")
                .and_then(|relative| relative.strip_suffix(".xlsx"))
                .is_some_and(|without_extension| {
                    !without_extension.is_empty() && !without_extension.contains('\\')
                });
            if !valid_name {
                return Err(StoreError::Invalid(format!(
                    "母版「{name}」须放在 templates/ 中，且为 .xlsx 文件"
                )));
            }
            let path = self.library_file(name)?;
            if !checked.insert(name) {
                continue;
            }
            match (templates.get(name), path.exists()) {
                (Some(bytes), true) => {
                    if fs::read(&path).map_err(io_at(&path))? != *bytes {
                        return Err(StoreError::Conflict(format!(
                            "已有母版「{name}」的内容与导入文件不同"
                        )));
                    }
                }
                (Some(bytes), false) => {
                    sop_writer::Template::open(bytes)
                        .map_err(|e| StoreError::Invalid(format!("母版「{name}」无法打开：{e}")))?;
                    copies.push((path, bytes));
                }
                (None, false) => {
                    return Err(StoreError::Invalid(format!(
                        "缺少版式「{}」的母版「{name}」",
                        layout.name
                    )));
                }
                (None, true) => {}
            }
        }
        // 先验完所有文件。记录提交失败时只清理本次新写的母版。
        let mut written = Vec::new();
        let saved: Result<()> = (|| {
            let tx = self
                .db
                .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
            for (path, bytes) in copies {
                if let Some(parent) = path.parent() {
                    fs::create_dir_all(parent).map_err(io_at(parent))?;
                }
                let mut file = fs::File::create_new(&path).map_err(io_at(&path))?;
                written.push(path.clone());
                std::io::Write::write_all(&mut file, bytes).map_err(io_at(&path))?;
            }
            save_library(&tx, &library)?;
            tx.commit()?;
            Ok(())
        })();
        if saved.is_err() {
            for path in written {
                let _ = fs::remove_file(path);
            }
        }
        saved?;
        Ok(library)
    }

    /// 检查工作表中的候选形状与版式登记勾选框的匹配情况。
    pub fn inspect_layout_template_shapes(
        &self,
        layout_id: &str,
        sheet_name: &str,
        workbook_bytes: &[u8],
    ) -> Result<sop_writer::TemplateShapeReport> {
        let library = self.library()?;
        let layout = library
            .layouts
            .iter()
            .find(|l| l.id == layout_id)
            .ok_or_else(|| StoreError::NotFound(format!("版式 {layout_id}")))?;
        let book = sop_writer::SourceBook::open(workbook_bytes)
            .map_err(|e| StoreError::Invalid(format!("工作簿无法打开：{e}")))?;
        sop_writer::inspect_template_shapes(&book, sheet_name, layout)
            .map_err(|e| StoreError::Invalid(format!("检查模板形状失败：{e}")))
    }

    /// 从受控成品 SOP 工作簿的指定工作表抽取母版，存成新的母版文件并改到公司库对应版式上；
    /// 旧母版文件不动。压到放图区域、又不是勾选框的图片和形状一并去掉。
    /// 只供工程师在界面调用，不向 Agent 暴露。
    pub fn extract_layout_template(
        &mut self,
        layout_id: &str,
        sheet_name: &str,
        workbook_bytes: &[u8],
        mapping: &[(u32, String)],
    ) -> Result<CompanyLibrary> {
        let mut library = self.library()?;
        let layout = library
            .layouts
            .iter_mut()
            .find(|l| l.id == layout_id)
            .ok_or_else(|| StoreError::NotFound(format!("版式 {layout_id}")))?;
        let book = sop_writer::SourceBook::open(workbook_bytes)
            .map_err(|e| StoreError::Invalid(format!("工作簿无法打开：{e}")))?;
        let width = layout.map.grid.max_digit_width_px;
        let preview = sop_writer::sheet_preview(
            &book,
            sheet_name,
            (width > 0).then_some(width),
            Some(layout.map.print_area.as_str()),
        )
        .map_err(|e| StoreError::Invalid(format!("读取工作表失败：{e}")))?;
        let keep: Vec<u32> = preview
            .shapes
            .iter()
            .filter(|s| {
                mapping.iter().any(|(id, _)| *id == s.id)
                    || layout.map.checkboxes.iter().any(|c| c.shape == s.name)
            })
            .map(|s| s.id)
            .collect();
        let removed = sop_writer::panel_shapes(layout, &keep, &preview);
        let template =
            sop_writer::extract_template_removing(&book, sheet_name, layout, mapping, &removed)
                .map_err(|e| StoreError::Invalid(format!("抽取母版失败：{e}")))?;
        let bytes = template
            .to_package(TEMPLATE_SHEET, layout)
            .and_then(|pkg| pkg.to_bytes())
            .map_err(|e| StoreError::Invalid(format!("母版打包失败：{e}")))?;
        sop_writer::Template::open(&bytes)
            .map_err(|e| StoreError::Invalid(format!("母版校验失败：{e}")))?;
        layout.template_file = template_rel(&layout.id, &bytes);
        let path = self.library_file(&layout.template_file)?;
        let created = self.put_library_file(&layout.template_file, &bytes)?;
        if let Err(e) = save_library(&self.db, &library) {
            if created {
                let _ = fs::remove_file(&path);
            }
            return Err(e);
        }
        Ok(library)
    }

    /// 导入一个项目目录。项目已存在且内容不同时，`replace` 为真才替换配方；
    /// 已有修订只核对不改写，新修订按当前配方重新复审并与上一修订比差异。
    /// 确认和署名只在摘要与所指修订一致时导入，其余记入 `dropped`。
    pub fn import(&mut self, dir: &Path, replace: bool) -> Result<ImportReport> {
        let project: Project = read_json(&dir.join("project.json"))?;
        check_id(&project.id)?;
        let id = project.id.clone();
        let pages = read_pages(dir, &project)?;

        let mut library = match self.library() {
            Ok(l) => l,
            Err(StoreError::NotFound(_)) => empty_library(),
            Err(e) => return Err(e),
        };
        let library_path = dir.join("library.json");
        let library_added = if library_path.exists() {
            merge_library(&mut library, &read_json(&library_path)?)?
        } else {
            0
        };

        let existing = match self.project(&id) {
            Ok(p) => Some(p),
            Err(StoreError::NotFound(_)) => None,
            Err(e) => return Err(e),
        };
        let outcome = match &existing {
            None => ProjectImport::Created,
            Some(p)
                if without_states(p) == without_states(&project) && self.pages(&id)? == pages =>
            {
                ProjectImport::Unchanged
            }
            Some(_) if replace => ProjectImport::Replaced,
            Some(_) => {
                return Err(StoreError::Conflict(format!(
                    "项目 {id} 已存在且配方与导入的不同；确认以导入内容替换时请选择替换"
                )));
            }
        };

        let mut copies = Vec::new();
        plan_copies(
            &dir.join("templates"),
            &self.root.join("library").join("templates"),
            &mut copies,
        )?;
        plan_copies(
            &dir.join("media"),
            &self.project_file(&id, "media")?,
            &mut copies,
        )?;
        for page in &pages {
            let layout = library
                .layouts
                .iter()
                .find(|l| l.id == page.layout_id)
                .ok_or_else(|| {
                    StoreError::Invalid(format!(
                        "工序页 {} 用的版式 {} 不在公司库里",
                        page.id, page.layout_id
                    ))
                })?;
            let template = self.library_file(&layout.template_file)?;
            if !found_or_planned(&template, &copies) {
                return Err(StoreError::Invalid(format!(
                    "版式 {} 的模板 {} 不在导入目录的 templates/ 里",
                    layout.id, layout.template_file
                )));
            }
            for panel in &page.panels {
                let image = self.project_file(&id, &panel.image)?;
                if !found_or_planned(&image, &copies) {
                    return Err(StoreError::Invalid(format!(
                        "工序页 {} 的配图 {} 不在导入目录里",
                        page.id, panel.image
                    )));
                }
            }
        }

        let review_path = dir.join("review.json");
        let review: ReviewHistory = if review_path.exists() {
            read_json(&review_path)?
        } else {
            empty_history()
        };
        let stored = if existing.is_some() {
            self.revisions(&id)?
        } else {
            Vec::new()
        };
        let mut added: Vec<NewRevision> = Vec::new();
        let mut kept = 0;
        for (i, rev) in review.revisions.iter().enumerate() {
            let number =
                u32::try_from(i + 1).map_err(|_| StoreError::Invalid("修订过多".into()))?;
            if rev.number != number {
                return Err(StoreError::Invalid(format!(
                    "review.json 的修订须从 1 起连续编号，第 {number} 个是 {}",
                    rev.number
                )));
            }
            if rev.parent.is_some_and(|p| p >= number) {
                return Err(StoreError::Invalid(format!(
                    "修订 {number} 的上一修订须早于它本身"
                )));
            }
            if let Some(have) = stored.iter().find(|s| s.number == number) {
                if have.file.sha256 != rev.file.sha256 {
                    return Err(StoreError::Conflict(format!(
                        "修订 {number} 已存在但文件不同"
                    )));
                }
                kept += 1;
                continue;
            }
            let path = dir.join(safe_rel(&rev.file.path)?);
            let bytes = fs::read(&path).map_err(io_at(&path))?;
            if sha256_hex(&bytes) != rev.file.sha256
                || u32::try_from(bytes.len()).ok() != Some(rev.file.size)
            {
                return Err(StoreError::Integrity(format!(
                    "{} 的摘要或大小与 review.json 不符",
                    rev.file.path
                )));
            }
            let audit = sop_audit::audit(&library, &pages, number, &bytes)?;
            let diff = if number == 1 {
                None
            } else {
                let loaded;
                let before: &[u8] = match added.last() {
                    Some(prev) if prev.revision.number == number - 1 => &prev.bytes,
                    _ => {
                        loaded = self.revision_bytes(&id, number - 1)?.1;
                        &loaded
                    }
                };
                Some(sop_audit::diff(
                    &library,
                    &pages,
                    (number - 1, before),
                    (number, &bytes),
                )?)
            };
            added.push(NewRevision {
                revision: rev.clone(),
                bytes,
                audit,
                diff,
            });
        }

        let mut history = if existing.is_some() {
            self.review(&id)?
        } else {
            empty_history()
        };
        let known: Vec<(u32, String)> = stored
            .iter()
            .map(|r| (r.number, r.file.sha256.clone()))
            .chain(
                added
                    .iter()
                    .map(|a| (a.revision.number, a.revision.file.sha256.clone())),
            )
            .collect();
        let check = |revision: u32, sha256: &str| -> std::result::Result<(), &'static str> {
            match known.iter().find(|(n, _)| *n == revision) {
                Some((_, sha)) if sha == sha256 => Ok(()),
                Some(_) => Err("摘要与该修订文件不符"),
                None => Err("没有这个修订"),
            }
        };
        let mut dropped = Vec::new();
        let mut confirmations: Vec<Confirmation> = Vec::new();
        for c in &review.confirmations {
            match check(c.revision, &c.sha256) {
                Ok(()) if history.confirmations.contains(c) || confirmations.contains(c) => {}
                Ok(()) => confirmations.push(c.clone()),
                Err(why) => dropped.push(format!(
                    "{} 对修订 {} 的确认未导入：{why}",
                    c.name, c.revision
                )),
            }
        }
        let mut signatures: Vec<Signature> = Vec::new();
        for s in &review.signatures {
            let same_role = history
                .signatures
                .iter()
                .chain(signatures.iter())
                .find(|h| h.revision == s.revision && h.role == s.role);
            match (check(s.revision, &s.sha256), same_role) {
                (Ok(()), Some(h)) if h == s => {}
                (Ok(()), Some(_)) => dropped.push(format!(
                    "{} 在修订 {} 的{}署名未导入：该角色已有署名",
                    s.name,
                    s.revision,
                    role_label(s.role)
                )),
                (Ok(()), None) => signatures.push(s.clone()),
                (Err(why), _) => dropped.push(format!(
                    "{} 在修订 {} 的{}署名未导入：{why}",
                    s.name,
                    s.revision,
                    role_label(s.role)
                )),
            }
        }

        for (src, dst) in &copies {
            if let Some(parent) = dst.parent() {
                fs::create_dir_all(parent).map_err(io_at(parent))?;
            }
            fs::copy(src, dst).map_err(io_at(dst))?;
        }
        for rev in &mut added {
            rev.revision.file = self.store_file(&id, &rev.bytes)?;
        }

        history
            .revisions
            .extend(added.iter().map(|a| a.revision.clone()));
        history.audits.extend(added.iter().map(|a| a.audit.clone()));
        history
            .diffs
            .extend(added.iter().filter_map(|a| a.diff.clone()));
        history.confirmations.extend(confirmations.iter().cloned());
        history.signatures.extend(signatures.iter().cloned());
        // 工序状态沿用导入目录里记下的（或库里已有的），导入不重推状态。
        let saved = match (outcome, existing) {
            (ProjectImport::Unchanged, Some(p)) => p,
            _ => project,
        };

        let tx = self.db.transaction()?;
        if library_added > 0 {
            save_library(&tx, &library)?;
        }
        save_project(&tx, &saved)?;
        if outcome != ProjectImport::Unchanged {
            save_pages(&tx, &id, &pages)?;
        }
        if outcome == ProjectImport::Replaced {
            // 原件和导入记录仍归档，但不能给新配方提供 BOM 或草稿依据。
            tx.execute(
                "UPDATE projects SET ingest_superseded = 1 WHERE id = ?1",
                [&id],
            )?;
        }
        for a in &added {
            let n = a.revision.number;
            tx.execute(
                "INSERT INTO revisions (project_id, number, sha256, body) VALUES (?1, ?2, ?3, ?4)",
                params![id, n, a.revision.file.sha256, to_json(&a.revision)?],
            )?;
            tx.execute(
                "INSERT INTO audits (project_id, revision, body) VALUES (?1, ?2, ?3)",
                params![id, n, to_json(&a.audit)?],
            )?;
            if let Some(d) = &a.diff {
                tx.execute(
                    "INSERT INTO diffs (project_id, to_rev, body) VALUES (?1, ?2, ?3)",
                    params![id, n, to_json(d)?],
                )?;
            }
        }
        for c in &confirmations {
            tx.execute(
                "INSERT INTO confirmations (project_id, revision, body) VALUES (?1, ?2, ?3)",
                params![id, c.revision, to_json(c)?],
            )?;
        }
        for s in &signatures {
            tx.execute(
                "INSERT INTO signatures (project_id, revision, role, body) VALUES (?1, ?2, ?3, ?4)",
                params![id, s.revision, role_key(s.role), to_json(s)?],
            )?;
        }
        tx.commit()?;

        Ok(ImportReport {
            project_id: id,
            library_added,
            project: outcome,
            files_copied: copies.len(),
            revisions_added: added.len(),
            revisions_kept: kept,
            confirmations: confirmations.len(),
            signatures: signatures.len(),
            dropped,
        })
    }
}
