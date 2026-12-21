//! 从成品 SOP 新建版式：草稿的建立、保存、检查和写入公司库，以及用草稿原件给已有版式换母版。
//!
//! 原件按内容存成 `library/sources/{sha256}.xlsx`，母版存成 `library/templates/{版式}-{摘要}.xlsx`，
//! 都只写一次。

use std::fs;
use std::io::{self, Write};

use rusqlite::{OptionalExtension, TransactionBehavior, params};
use sop_model::{
    CompanyLibrary, DraftCommit, Layout, LayoutCheck, LayoutDraft, LayoutDraftUpdate, LayoutIssue,
    ShapeChoice, SheetPreview, StoredFile, TemplateReplace, TemplateShapes, WorkbookRecognition,
};
use sop_writer::{SourceBook, Template, WriteError};
use tempfile::NamedTempFile;

use crate::error::{Result, StoreError, io_at};
use crate::import::empty_library;
use crate::store::{Store, from_json, now, save_library, sha256_hex, to_json};

/// 母版文件里那张表的名字。
pub(crate) const TEMPLATE_SHEET: &str = "模板";

fn open_book(bytes: &[u8]) -> Result<SourceBook> {
    SourceBook::open(bytes).map_err(|e| StoreError::Invalid(format!("工作簿无法打开：{e}")))
}

fn invalid(what: &str) -> impl FnOnce(WriteError) -> StoreError + '_ {
    move |e| StoreError::Invalid(format!("{what}：{e}"))
}

/// 母版文件名：版式编号里文件名能用的字符，加内容摘要前 12 位。
pub(crate) fn template_rel(layout_id: &str, bytes: &[u8]) -> String {
    let kept: String = layout_id
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
        .collect();
    let stem = match kept.trim_start_matches('.') {
        "" => "layout",
        stem => stem,
    };
    let sha = sha256_hex(bytes);
    format!("templates/{stem}-{}.xlsx", sha.get(..12).unwrap_or(&sha))
}

fn prefill(book: &SourceBook, sheet: &str, library: &CompanyLibrary) -> Result<Layout> {
    let preview =
        sop_writer::sheet_preview(book, sheet, None, None).map_err(invalid("读取工作表失败"))?;
    let base = library.layouts.first();
    let formats = base.map_or_else(sop_writer::default_formats, |l| l.map.formats.clone());
    let callout = base.map_or_else(sop_writer::default_callout_style, |l| {
        l.map.callout_style.clone()
    });
    sop_writer::prefill_layout(book, &preview, formats, callout).map_err(invalid("预填版式失败"))
}

/// 按草稿版式的数字宽度和打印区域读预览。
fn draft_preview(book: &SourceBook, sheet: &str, layout: &Layout) -> Result<SheetPreview> {
    let width = layout.map.grid.max_digit_width_px;
    sop_writer::sheet_preview(
        book,
        sheet,
        (width > 0).then_some(width),
        Some(layout.map.print_area.as_str()),
    )
    .map_err(invalid("读取工作表失败"))
}

fn matches_of(book: &SourceBook, sheet: &str, library: &CompanyLibrary) -> Result<Vec<String>> {
    Ok(sop_writer::recognize(book, &library.layouts)
        .map_err(invalid("识别工作簿失败"))?
        .into_iter()
        .find(|r| r.name == sheet)
        .map(|r| r.matches)
        .unwrap_or_default())
}

/// 登记好勾选框的版式和母版字节。
type Extracted = (Layout, Vec<u8>);

/// 检查草稿；没有问题时一并抽出母版。
fn check(
    book: &SourceBook,
    draft: &LayoutDraft,
    library: &CompanyLibrary,
) -> Result<(LayoutCheck, Option<Extracted>)> {
    if !book.allows_operation_template(&draft.sheet) {
        return Ok((
            LayoutCheck {
                issues: vec![LayoutIssue {
                    at: None,
                    message: "该参考工作表不能作为工序母版".into(),
                }],
                removed: Vec::new(),
                template: None,
            },
            None,
        ));
    }
    let preview = draft_preview(book, &draft.sheet, &draft.layout)?;
    let taken: Vec<String> = library.layouts.iter().map(|l| l.id.clone()).collect();
    let mut layout = draft.layout.clone();
    layout.id = layout.id.trim().to_owned();
    let issues = sop_writer::check_layout(&layout, &draft.checkboxes, &preview, &taken);
    let keep: Vec<u32> = draft.checkboxes.iter().map(|c| c.shape_id).collect();
    let removed = sop_writer::panel_shapes(&layout, &keep, &preview);
    if !issues.is_empty() {
        let result = LayoutCheck {
            issues,
            removed,
            template: None,
        };
        return Ok((result, None));
    }
    let (mut layout, mapping) = sop_writer::register_checkboxes(&layout, &draft.checkboxes);
    let extracted =
        sop_writer::extract_template_removing(book, &draft.sheet, &layout, &mapping, &removed)
            .and_then(|t| {
                layout.map.steps_capacity = t.step_capacity(&layout)?;
                t.to_package(TEMPLATE_SHEET, &layout)
            })
            .and_then(|p| p.to_bytes());
    let bytes = match extracted {
        Ok(bytes) => bytes,
        Err(e) => {
            let result = LayoutCheck {
                issues: vec![LayoutIssue {
                    at: None,
                    message: format!("抽取母版失败：{e}"),
                }],
                removed,
                template: None,
            };
            return Ok((result, None));
        }
    };
    Template::open(&bytes).map_err(invalid("母版校验失败"))?;
    let template = draft_preview(&open_book(&bytes)?, TEMPLATE_SHEET, &layout)?;
    let result = LayoutCheck {
        issues: Vec::new(),
        removed,
        template: Some(template),
    };
    Ok((result, Some((layout, bytes))))
}

impl Store {
    /// 公司库；还没有时给空库。
    pub fn library_or_empty(&self) -> Result<CompanyLibrary> {
        match self.library() {
            Ok(library) => Ok(library),
            Err(StoreError::NotFound(_)) => Ok(empty_library()),
            Err(e) => Err(e),
        }
    }

    /// 把文件写进公司库目录，只写一次：先写临时文件再改名，已有同名文件时内容必须相同。
    /// 返回是否新写了文件。
    pub(crate) fn put_library_file(&self, rel: &str, bytes: &[u8]) -> Result<bool> {
        let path = self.library_file(rel)?;
        let dir = path.parent().unwrap_or(self.root());
        fs::create_dir_all(dir).map_err(io_at(dir))?;
        let mut tmp = NamedTempFile::new_in(dir).map_err(io_at(dir))?;
        tmp.write_all(bytes).map_err(io_at(tmp.path()))?;
        tmp.as_file().sync_all().map_err(io_at(tmp.path()))?;
        match tmp.persist_noclobber(&path) {
            Ok(_) => Ok(true),
            Err(e) if e.error.kind() == io::ErrorKind::AlreadyExists => {
                if fs::read(&path).map_err(io_at(&path))? == bytes {
                    Ok(false)
                } else {
                    Err(StoreError::Integrity(format!(
                        "公司库文件 {rel} 已存在但内容不同"
                    )))
                }
            }
            Err(e) => Err(io_at(&path)(e.error)),
        }
    }

    /// 草稿原件的字节；读出后重算摘要，与记录不符即报错。
    pub(crate) fn draft_source(&self, draft: &LayoutDraft) -> Result<Vec<u8>> {
        let path = self.library_file(&draft.source.path)?;
        let bytes = fs::read(&path).map_err(io_at(&path))?;
        if sha256_hex(&bytes) != draft.source.sha256 {
            return Err(StoreError::Integrity(format!(
                "原件 {} 已被改动",
                draft.source.path
            )));
        }
        Ok(bytes)
    }

    /// 逐张工作表识别拖入的工作簿。
    pub fn recognize_workbook(&self, bytes: &[u8]) -> Result<WorkbookRecognition> {
        let book = open_book(bytes)?;
        let library = self.library_or_empty()?;
        let sheets =
            sop_writer::recognize(&book, &library.layouts).map_err(invalid("识别工作簿失败"))?;
        Ok(WorkbookRecognition { sheets })
    }

    /// 由一份成品 SOP 新建版式草稿：存下原件，取第一张像作业指导书的可见工作表预填。
    pub fn create_layout_draft(&mut self, file_name: &str, bytes: &[u8]) -> Result<LayoutDraft> {
        let book = open_book(bytes)?;
        let library = self.library_or_empty()?;
        let recognized =
            sop_writer::recognize(&book, &library.layouts).map_err(invalid("识别工作簿失败"))?;
        let visible: Vec<&str> = book
            .sheets()
            .iter()
            .filter(|s| !s.hidden)
            .map(|s| s.name.as_str())
            .collect();
        let sheet = recognized
            .iter()
            .find(|r| book.operation_template_candidate(r))
            .map(|r| r.name.clone())
            .or_else(|| visible.first().map(|s| (*s).to_owned()))
            .or_else(|| book.sheets().first().map(|s| s.name.clone()))
            .ok_or_else(|| StoreError::Invalid("工作簿里没有工作表".into()))?;
        let layout = prefill(&book, &sheet, &library)?;
        let matches = recognized
            .iter()
            .find(|r| r.name == sheet)
            .map(|r| r.matches.clone())
            .unwrap_or_default();

        let sha = sha256_hex(bytes);
        let rel = format!("sources/{sha}.xlsx");
        let size =
            u32::try_from(bytes.len()).map_err(|_| StoreError::Invalid("文件超过 4 GB".into()))?;
        self.put_library_file(&rel, bytes)?;
        let count: i64 = self
            .db
            .query_row("SELECT COUNT(*) FROM layout_drafts", [], |r| r.get(0))?;
        let at = now()?;
        let draft = LayoutDraft {
            id: format!("draft-{}", count + 1),
            file_name: file_name.to_owned(),
            source: StoredFile {
                path: rel,
                sha256: sha,
                size,
            },
            sheets: book.sheets().iter().map(|s| s.name.clone()).collect(),
            sheet,
            layout,
            checkboxes: Vec::new(),
            matches,
            created_at: at.clone(),
            updated_at: at,
            committed: None,
        };
        self.db.execute(
            "INSERT INTO layout_drafts (id, body, updated_at) VALUES (?1, ?2, ?3)",
            params![draft.id, to_json(&draft)?, draft.updated_at],
        )?;
        Ok(draft)
    }

    pub fn layout_draft(&self, id: &str) -> Result<LayoutDraft> {
        let body: Option<String> = self
            .db
            .query_row("SELECT body FROM layout_drafts WHERE id = ?1", [id], |r| {
                r.get(0)
            })
            .optional()?;
        match body {
            Some(b) => from_json(&b),
            None => Err(StoreError::NotFound(format!("版式草稿 {id}"))),
        }
    }

    /// 保存草稿。换了工作表时按新表重新预填并清掉勾选框；否则照收，网格按原件和数字宽度重算。
    pub fn update_layout_draft(
        &mut self,
        id: &str,
        update: LayoutDraftUpdate,
    ) -> Result<LayoutDraft> {
        let mut draft = self.layout_draft(id)?;
        if draft.committed.is_some() {
            return Err(StoreError::Conflict("草稿已写入公司库，不能再改".into()));
        }
        if !draft.sheets.contains(&update.sheet) {
            return Err(StoreError::Invalid(format!(
                "原件里没有工作表「{}」",
                update.sheet
            )));
        }
        let book = open_book(&self.draft_source(&draft)?)?;
        if update.sheet == draft.sheet {
            let mut layout = update.layout;
            layout.map.grid = draft_preview(&book, &draft.sheet, &layout)?.grid;
            draft.layout = layout;
            draft.checkboxes = update.checkboxes;
        } else {
            let library = self.library_or_empty()?;
            draft.layout = prefill(&book, &update.sheet, &library)?;
            draft.checkboxes = Vec::new();
            draft.matches = matches_of(&book, &update.sheet, &library)?;
            draft.sheet = update.sheet;
        }
        draft.updated_at = now()?;
        self.db.execute(
            "UPDATE layout_drafts SET body = ?2, updated_at = ?3 WHERE id = ?1",
            params![draft.id, to_json(&draft)?, draft.updated_at],
        )?;
        Ok(draft)
    }

    /// 草稿当前工作表的预览。
    pub fn layout_draft_preview(&self, id: &str) -> Result<SheetPreview> {
        let draft = self.layout_draft(id)?;
        let book = open_book(&self.draft_source(&draft)?)?;
        draft_preview(&book, &draft.sheet, &draft.layout)
    }

    /// 只读留存原件；不转换为模板或生成的 SOP。
    pub fn reference_workbook(&self, id: &str) -> Result<Vec<u8>> {
        self.draft_source(&self.layout_draft(id)?)
    }

    /// 浏览参考原件的一个工作表，不改版式草稿、工作表选择或审阅状态。
    pub fn reference_sheet(&self, id: &str, sheet: &str) -> Result<SheetPreview> {
        let book = open_book(&self.reference_workbook(id)?)?;
        if !book.sheets().iter().any(|entry| entry.name == sheet) {
            return Err(StoreError::NotFound("参考工作表".into()));
        }
        sop_writer::sheet_preview(&book, sheet, None, None).map_err(invalid("读取参考工作表失败"))
    }

    /// 检查草稿能不能写入公司库；没有问题时附上抽出的空白母版。
    pub fn check_layout_draft(&self, id: &str) -> Result<LayoutCheck> {
        let draft = self.layout_draft(id)?;
        let book = self.reviewed_reference_book(&draft)?;
        let library = self.library_or_empty()?;
        Ok(check(&book, &draft, &library)?.0)
    }

    /// 把草稿写入公司库：重新检查，抽出母版存成新文件，追加版式并记下写入的工程师。
    pub fn commit_layout_draft(&mut self, id: &str, by: &str) -> Result<CompanyLibrary> {
        let by = by.trim();
        if by.is_empty() {
            return Err(StoreError::Invalid("写入公司库要署名".into()));
        }
        let mut draft = self.layout_draft(id)?;
        if draft.committed.is_some() {
            return Err(StoreError::Conflict("草稿已写入公司库".into()));
        }
        let book = self.reviewed_reference_book(&draft)?;
        let mut library = self.library_or_empty()?;
        let layout_id = draft.layout.id.trim();
        if library.layouts.iter().any(|l| l.id == layout_id) {
            return Err(StoreError::Conflict(format!(
                "公司库里已有版式「{layout_id}」"
            )));
        }
        let (result, ready) = check(&book, &draft, &library)?;
        let Some((mut layout, bytes)) = ready else {
            let issues: Vec<String> = result
                .issues
                .iter()
                .map(|i| match &i.at {
                    Some(at) => format!("{at}：{}", i.message),
                    None => i.message.clone(),
                })
                .collect();
            return Err(StoreError::Invalid(format!(
                "版式还不能写入：{}",
                issues.join("；")
            )));
        };
        layout.template_file = template_rel(&layout.id, &bytes);
        let path = self.library_file(&layout.template_file)?;
        let created = self.put_library_file(&layout.template_file, &bytes)?;
        let at = now()?;
        draft.committed = Some(DraftCommit {
            layout_id: layout.id.clone(),
            by: by.to_owned(),
            at: at.clone(),
        });
        draft.updated_at = at;
        library.layouts.push(layout);
        let saved: Result<()> = (|| {
            let tx = self
                .db
                .transaction_with_behavior(TransactionBehavior::Immediate)?;
            save_library(&tx, &library)?;
            tx.execute(
                "UPDATE layout_drafts SET body = ?2, updated_at = ?3 WHERE id = ?1",
                params![draft.id, to_json(&draft)?, draft.updated_at],
            )?;
            tx.commit()?;
            Ok(())
        })();
        if let Err(e) = saved {
            if created {
                let _ = fs::remove_file(&path);
            }
            return Err(e);
        }
        Ok(library)
    }

    /// 用草稿原件给已有版式换母版前，核对版式登记的勾选框。
    pub fn draft_template_shapes(&self, id: &str, layout_id: &str) -> Result<TemplateShapes> {
        let draft = self.layout_draft(id)?;
        let bytes = self.draft_source(&draft)?;
        let report = self.inspect_layout_template_shapes(layout_id, &draft.sheet, &bytes)?;
        Ok(TemplateShapes {
            required: report.required,
            missing: report.missing,
            candidates: report
                .candidates
                .into_iter()
                .map(|c| ShapeChoice {
                    id: c.id,
                    name: c.name,
                    cell: c.cell,
                    solid_fill: c.solid_fill,
                })
                .collect(),
        })
    }

    /// 用草稿原件给已有版式换母版。
    pub fn replace_template_from_draft(
        &mut self,
        id: &str,
        replace: &TemplateReplace,
    ) -> Result<CompanyLibrary> {
        let draft = self.layout_draft(id)?;
        let book = self.reviewed_reference_book(&draft)?;
        let mapping: Vec<(u32, String)> = replace
            .mapping
            .iter()
            .map(|m| (m.id, m.target.clone()))
            .collect();
        self.extract_layout_template_from_book(&replace.layout_id, &draft.sheet, &book, &mapping)
    }
}
