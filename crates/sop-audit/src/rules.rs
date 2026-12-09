//! 对最终 XLSX 逐页复审：把文件里的实际内容与配方期望逐项比对。

use sha2::{Digest, Sha256};
use sop_model::{
    AuditResult, CompanyLibrary, DocumentField, FieldRef, Finding, HeaderField, HeaderFlag, Layout,
    MaterialAttr, Page, Project, Severity, SheetField, SignRole, Source, SourceKind, TableColumn,
    TextSection, Verdict,
};

use crate::bom::{Allocation, BomRow};
use crate::cellref::CellRef;
use crate::draft;
use crate::error::{AuditError, Result};
use crate::expect::{self, field_cell, field_text};
use crate::read::{self, Row};
use crate::workbook::{Bounds, Grid, ShapeKind, Sheet, Workbook};

/// 标注尖端允许超出面板的距离，1 px。
const TIP_TOLERANCE: f64 = 9525.0;
/// 工作表应用重写绘图锚点时，允许 1 px 的舍入误差。
const PANEL_SLOT_TOLERANCE: i64 = 9525;

/// 复审一个修订文件。
pub fn audit(
    library: &CompanyLibrary,
    pages: &[Page],
    revision: u32,
    bytes: &[u8],
) -> Result<AuditResult> {
    let book = Workbook::open(bytes)?;
    audit_book(library, pages, &[], revision, &book, None, Vec::new())
}

/// 复审由真实资料导入的项目；草稿标识和配方缺项任何一项存在都不能签署。
/// `bom` 是导入时保存的受控 BOM，用于跨工序用量对账。
pub fn audit_ingested(
    library: &CompanyLibrary,
    project: &Project,
    pages: &[Page],
    imported: &[Finding],
    bom: &[BomRow<'_>],
    revision: u32,
    bytes: &[u8],
) -> Result<AuditResult> {
    let findings = draft::recipe_draft_findings(project, pages, imported);
    let book = Workbook::open(bytes)?;
    audit_book(
        library,
        pages,
        bom,
        revision,
        &book,
        Some(ProjectAudit {
            project,
            ingested: true,
        }),
        findings,
    )
}

/// 已核对至少命中一张当前项目工序页的返稿。不是审核或签署结论。
pub struct ReturnWorkbook(Workbook);

impl ReturnWorkbook {
    pub fn open(pages: &[Page], bytes: &[u8]) -> Result<Self> {
        if bytes.is_empty() {
            return Err(AuditError::ExcelReturnEmpty);
        }
        if pages.is_empty() {
            return Err(AuditError::ExcelReturnNoProjectPages);
        }
        let book = Workbook::open(bytes)?;
        if !pages.iter().any(|page| book.has_sheet(&page.sheet_name)) {
            return Err(AuditError::ExcelReturnNoMatchingSheets);
        }
        Ok(Self(book))
    }

    pub fn audit(
        &self,
        library: &CompanyLibrary,
        project: &Project,
        pages: &[Page],
        imported: Option<&[Finding]>,
        bom: &[BomRow<'_>],
        revision: u32,
    ) -> Result<AuditResult> {
        let findings = imported
            .map(|items| draft::recipe_draft_findings(project, pages, items))
            .unwrap_or_default();
        audit_book(
            library,
            pages,
            bom,
            revision,
            &self.0,
            Some(ProjectAudit {
                project,
                ingested: imported.is_some(),
            }),
            findings,
        )
    }
}

struct ProjectAudit<'a> {
    project: &'a Project,
    ingested: bool,
}

fn audit_book(
    library: &CompanyLibrary,
    pages: &[Page],
    bom: &[BomRow<'_>],
    revision: u32,
    book: &Workbook,
    scope: Option<ProjectAudit<'_>>,
    mut findings: Vec<Finding>,
) -> Result<AuditResult> {
    let ingested = scope.as_ref().is_some_and(|scope| scope.ingested);
    let mut draft = !findings.is_empty();
    let mut allocation = Allocation::new(bom);
    for page in pages {
        let layout = layout(library, &page.layout_id)?;
        if !book.has_sheet(&page.sheet_name) {
            findings.push(Finding {
                id: format!("{}:sheet:missing", page.id),
                severity: Severity::Blocking,
                page_id: Some(page.id.clone()),
                target: FieldRef::Header {
                    field: HeaderField::OperationCode,
                },
                message: format!("缺少工序页 {}", page.sheet_name),
                expected: Some(page.sheet_name.clone()),
                actual: None,
                sources: Vec::new(),
            });
            continue;
        }
        let sheet = book.sheet(&page.sheet_name)?;
        if sheet.hidden
            && scope.as_ref().is_some_and(|scope| {
                scope
                    .project
                    .book
                    .iter()
                    .any(|expected| expected.sheet_name == page.sheet_name && !expected.hidden)
            })
        {
            findings.push(Finding {
                id: format!("{}:sheet:hidden", page.id),
                severity: Severity::Blocking,
                page_id: Some(page.id.clone()),
                target: FieldRef::Header {
                    field: HeaderField::OperationCode,
                },
                message: format!("工序页 {} 已隐藏，请恢复可见后重新交稿", page.sheet_name),
                expected: Some("可见".into()),
                actual: Some("已隐藏".into()),
                sources: vec![Source {
                    kind: SourceKind::ControlledSop,
                    reference: page.sheet_name.clone(),
                    note: None,
                }],
            });
        }
        allocation.add(
            &page.sheet_name,
            &read::rows(&sheet, &layout.map.materials)?,
        );
        let sheet_drafts = draft::sheet_findings(layout, page, &sheet, ingested)?;
        draft |= !sheet_drafts.is_empty();
        findings.extend(sheet_drafts);
        findings.extend(check_page(layout, page, &sheet, Some(book), ingested)?);
    }
    findings.extend(allocation.findings());
    Ok(AuditResult {
        revision,
        verdict: if draft {
            Verdict::Draft
        } else {
            verdict(&findings)
        },
        findings,
    })
}

/// 按发现的轻重给出结论。
pub fn verdict(findings: &[Finding]) -> Verdict {
    if findings.iter().any(|f| f.severity == Severity::Blocking) {
        Verdict::Blocked
    } else if findings.is_empty() {
        Verdict::Pass
    } else {
        Verdict::NeedsReview
    }
}

pub(crate) fn layout<'a>(library: &'a CompanyLibrary, id: &str) -> Result<&'a Layout> {
    library
        .layouts
        .iter()
        .find(|l| l.id == id)
        .ok_or_else(|| AuditError::MissingLayout(id.to_owned()))
}

/// 复审一张工序页。只给工作表时，不能核对工作簿包内的图片字节。
pub fn audit_page(layout: &Layout, page: &Page, sheet: &Sheet) -> Result<Vec<Finding>> {
    let mut findings = draft::sheet_findings(layout, page, sheet, false)?;
    findings.extend(check_page(layout, page, sheet, None, false)?);
    Ok(findings)
}

fn check_page(
    layout: &Layout,
    page: &Page,
    sheet: &Sheet,
    book: Option<&Workbook>,
    ingested: bool,
) -> Result<Vec<Finding>> {
    let mut check = Check {
        layout,
        page,
        sheet,
        findings: Vec::new(),
    };
    check.header()?;
    check.materials()?;
    check.text(ingested)?;
    check.parameters()?;
    check.tools()?;
    check.checkboxes(ingested);
    check.panels(book);
    check.callouts();
    check.document()?;
    check.signoff()?;
    check.history()?;
    Ok(check.findings)
}

struct Check<'a> {
    layout: &'a Layout,
    page: &'a Page,
    sheet: &'a Sheet,
    findings: Vec<Finding>,
}

struct Issue<'a> {
    key: String,
    severity: Severity,
    target: FieldRef,
    message: &'a str,
    expected: String,
    actual: String,
    cell: Option<CellRef>,
    sources: &'a [Source],
}

impl Check<'_> {
    fn push(&mut self, issue: Issue<'_>) {
        let sheet = &self.page.sheet_name;
        let mut sources = Vec::new();
        if let Some(at) = issue.cell {
            sources.push(Source {
                kind: SourceKind::ControlledSop,
                reference: format!("{sheet}!{at}"),
                note: None,
            });
        }
        let own = format!("{sheet}!");
        for s in issue.sources {
            if !s.reference.starts_with(&own) && !sources.contains(s) {
                sources.push(s.clone());
            }
        }
        let some = |t: String| if t.is_empty() { None } else { Some(t) };
        self.findings.push(Finding {
            id: format!("{}:{}", self.page.id, issue.key),
            severity: issue.severity,
            page_id: Some(self.page.id.clone()),
            target: issue.target,
            message: issue.message.to_owned(),
            expected: some(issue.expected),
            actual: some(issue.actual),
            sources,
        });
    }

    fn formats(&self) -> &sop_model::TextFormats {
        &self.layout.map.formats
    }

    /// 字段格的期望与实际；版式没登记该字段时为 `None`。
    fn field(&self, field: SheetField) -> Result<Option<(CellRef, String, String)>> {
        Ok(field_cell(self.layout, field)?.map(|at| {
            (
                at,
                field_text(self.page, self.formats(), field),
                read::field(self.sheet, at, field).to_owned(),
            )
        }))
    }

    fn header(&mut self) -> Result<()> {
        for (field, header, key) in [
            (SheetField::Product, HeaderField::Product, "product"),
            (
                SheetField::OperationCode,
                HeaderField::OperationCode,
                "operationCode",
            ),
            (
                SheetField::OperationName,
                HeaderField::OperationName,
                "operationName",
            ),
        ] {
            if let Some((at, want, got)) = self.field(field)?
                && want.trim() != got.trim()
            {
                self.push(Issue {
                    key: format!("header:{key}"),
                    severity: Severity::Blocking,
                    target: FieldRef::Header { field: header },
                    message: "表头与配方不符",
                    expected: want,
                    actual: got,
                    cell: Some(at),
                    sources: &[],
                });
            }
        }
        Ok(())
    }

    fn materials(&mut self) -> Result<()> {
        let rows = read::rows(self.sheet, &self.layout.map.materials)?;
        let matched = read::match_materials(self.page, self.formats(), &rows);
        for (m, hit) in self.page.materials.iter().zip(&matched.lines) {
            let part = |attr| FieldRef::Material {
                part_no: m.part_no.clone(),
                attr,
            };
            let Some(row) = hit.and_then(|i| rows.get(i)) else {
                self.push(Issue {
                    key: format!("material:{}:partNo", m.part_no),
                    severity: Severity::Blocking,
                    target: part(MaterialAttr::PartNo),
                    message: "缺少物料行",
                    expected: expect::part_no(m, self.formats()),
                    actual: String::new(),
                    cell: None,
                    sources: &m.sources,
                });
                continue;
            };
            if !self.sheet.hidden
                && let Some(cell) = row.cell(TableColumn::PartNo)
                && self.sheet.row_hidden(cell.row)
            {
                self.push(Issue {
                    key: format!("material:{}:hidden:{cell}", m.part_no),
                    severity: Severity::Blocking,
                    target: part(MaterialAttr::PartNo),
                    message: "本工序的物料行已隐藏",
                    expected: "可见".to_owned(),
                    actual: "已隐藏".to_owned(),
                    cell: Some(cell),
                    sources: &m.sources,
                });
            }
            let want = expect::quantity(&m.qty_page, self.formats());
            let got = row.text(TableColumn::Qty).trim().to_owned();
            if want != got {
                let whole = m
                    .qty_product
                    .as_ref()
                    .map(|q| expect::quantity(q, self.formats()));
                let message = if whole.as_deref() == Some(got.as_str()) {
                    "本工序用量填成了整机用量"
                } else {
                    "物料用量与配方不符"
                };
                self.push(Issue {
                    key: format!("material:{}:qtyPage", m.part_no),
                    severity: Severity::Blocking,
                    target: part(MaterialAttr::QtyPage),
                    message,
                    expected: want,
                    actual: got,
                    cell: row.cell(TableColumn::Qty),
                    sources: &m.sources,
                });
            }
            let want = m.name.trim();
            let got = row.text(TableColumn::Name).trim();
            if row.cell(TableColumn::Name).is_some() && want != got {
                self.push(Issue {
                    key: format!("material:{}:name", m.part_no),
                    severity: Severity::Review,
                    target: part(MaterialAttr::Name),
                    message: "物料名称与配方不同",
                    expected: want.to_owned(),
                    actual: got.to_owned(),
                    cell: row.cell(TableColumn::Name),
                    sources: &m.sources,
                });
            }
        }
        for m in &self.page.materials {
            if let (
                sop_model::Quantity::Count { value: page },
                Some(sop_model::Quantity::Count { value: whole }),
            ) = (&m.qty_page, &m.qty_product)
                && page > whole
            {
                self.push(Issue {
                    key: format!("material:{}:qtyProduct", m.part_no),
                    severity: Severity::Blocking,
                    target: FieldRef::Material {
                        part_no: m.part_no.clone(),
                        attr: MaterialAttr::QtyProduct,
                    },
                    message: "本工序用量超过整机用量",
                    expected: whole.to_string(),
                    actual: page.to_string(),
                    cell: None,
                    sources: &m.sources,
                });
            }
        }
        for &i in &matched.extras {
            let Some(row) = rows.get(i) else { continue };
            let text = extra_label(row);
            self.push(Issue {
                key: format!("material:{text}:partNo"),
                severity: Severity::Blocking,
                target: FieldRef::Material {
                    part_no: text.clone(),
                    attr: MaterialAttr::PartNo,
                },
                message: "多出配方中没有的物料",
                expected: String::new(),
                actual: text,
                cell: row.cell(TableColumn::PartNo),
                sources: &[],
            });
        }
        Ok(())
    }

    fn text(&mut self, ingested: bool) -> Result<()> {
        for (field, section, key) in TEXT_SECTIONS {
            let Some((at, want, got)) = self.field(field)? else {
                continue;
            };
            if ingested
                && section == TextSection::Steps
                && !want.trim().is_empty()
                && !got.trim().is_empty()
                && !self.sheet.hidden
            {
                let visibility = if self.sheet.cell_rows_hidden(at) {
                    Some((
                        "text:steps-hidden",
                        "作业步骤区的行已全部隐藏，请恢复可见后重新交稿",
                        "可见",
                        "已隐藏",
                    ))
                } else if self.sheet.print_area_excludes(at) {
                    Some((
                        "text:steps-print-area",
                        "打印范围未包含任何作业步骤，请清除或调整打印范围后重新交稿",
                        "打印范围含作业步骤",
                        "打印范围不含作业步骤",
                    ))
                } else {
                    None
                };
                if let Some((id, message, expected, actual)) = visibility {
                    self.push(Issue {
                        key: id.into(),
                        severity: Severity::Blocking,
                        target: FieldRef::Text {
                            section,
                            index: None,
                        },
                        message,
                        expected: expected.into(),
                        actual: actual.into(),
                        cell: Some(at),
                        sources: &[],
                    });
                }
            }
            if want.trim() != got.trim() {
                self.push(Issue {
                    key: format!("text:{key}"),
                    severity: Severity::Review,
                    target: FieldRef::Text {
                        section,
                        index: None,
                    },
                    message: "文字与配方不同",
                    expected: want,
                    actual: got,
                    cell: Some(at),
                    sources: &[],
                });
            }
        }
        Ok(())
    }

    fn parameters(&mut self) -> Result<()> {
        let Some(at) = field_cell(self.layout, SheetField::Parameters)? else {
            return Ok(());
        };
        let text = read::cell(self.sheet, at);
        let found = read::parameters(self.page, self.formats(), text);
        for (p, got) in self.page.parameters.iter().zip(found.values) {
            let t = expect::parameter(p, self.formats());
            let want = format!("{}{}", t.value, t.tail).trim().to_owned();
            let got = got.unwrap_or_default();
            let message = if got.is_empty() {
                "工艺参数被删除"
            } else if got != want {
                "工艺参数被改"
            } else {
                continue;
            };
            self.push(Issue {
                key: format!("parameter:{}", p.name),
                severity: Severity::Blocking,
                target: FieldRef::Parameter {
                    name: p.name.clone(),
                },
                message,
                expected: want,
                actual: got,
                cell: Some(at),
                sources: &p.sources,
            });
        }
        if !found.outside.is_empty() {
            self.push(Issue {
                key: "parameter:*".to_owned(),
                severity: Severity::Review,
                target: FieldRef::Parameter {
                    name: String::new(),
                },
                message: "参数栏有配方之外的内容",
                expected: String::new(),
                actual: found.outside,
                cell: Some(at),
                sources: &[],
            });
        }
        Ok(())
    }

    fn tools(&mut self) -> Result<()> {
        let rows = read::rows(self.sheet, &self.layout.map.tools)?;
        let last = self.page.tools.iter().map(|t| t.seq).max().unwrap_or(0);
        let count = u32::try_from(rows.len()).unwrap_or(u32::MAX).max(last);
        for seq in 1..=count {
            let want = self
                .page
                .tools
                .iter()
                .find(|t| t.seq == seq)
                .map(|t| tool_text(&t.name, &expect::quantity(&t.qty, self.formats())))
                .unwrap_or_default();
            let row = usize::try_from(seq - 1).ok().and_then(|i| rows.get(i));
            let got = row
                .map(|r| tool_text(r.text(TableColumn::Name), r.text(TableColumn::Qty)))
                .unwrap_or_default();
            if want != got {
                self.push(Issue {
                    key: format!("tool:{seq}"),
                    severity: Severity::Blocking,
                    target: FieldRef::Tool { seq },
                    message: "工具与配方不符",
                    expected: want,
                    actual: got,
                    cell: row.and_then(|r| r.cell(TableColumn::Name)),
                    sources: &[],
                });
            }
        }
        Ok(())
    }

    fn checkboxes(&mut self, ingested: bool) {
        for cb in &self.layout.map.checkboxes {
            let decided = !ingested || self.page.protection_decided(cb.flag);
            let want = read::checked_text(decided && flag(self.page, cb.flag) == cb.value);
            let got = read::checkbox(self.sheet, cb).unwrap_or_default();
            if want != got {
                self.push(Issue {
                    key: format!("checkbox:{}", cb.shape),
                    severity: Severity::Blocking,
                    target: FieldRef::Header {
                        field: header_flag(cb.flag),
                    },
                    message: "勾选状态与配方不符",
                    expected: want,
                    actual: got,
                    cell: None,
                    sources: &[],
                });
            }
        }
    }

    fn panels(&mut self, book: Option<&Workbook>) {
        let grid = Grid::new(&self.layout.map.grid);
        let slots = self
            .layout
            .map
            .panel_slots
            .iter()
            .filter_map(|name| grid.area(name).map(|(cell, area)| (name, cell, area)))
            .collect::<Vec<_>>();
        for panel in &self.page.panels {
            let Some((picture, media)) =
                read::shape(self.sheet, &panel.id).and_then(|shape| match &shape.kind {
                    ShapeKind::Pic { media: Some(media) } => Some((shape, media)),
                    _ => None,
                })
            else {
                self.push(Issue {
                    key: format!("panel:{}", panel.id),
                    severity: Severity::Blocking,
                    target: FieldRef::Panel {
                        id: panel.id.clone(),
                    },
                    message: "缺少视图图片",
                    expected: panel.image.clone(),
                    actual: String::new(),
                    cell: None,
                    sources: &[],
                });
                continue;
            };
            let planned = Bounds {
                x: i64::from(panel.rect.x),
                y: i64::from(panel.rect.y),
                cx: i64::from(panel.rect.cx),
                cy: i64::from(panel.rect.cy),
            };
            let registered = slots
                .iter()
                .filter(|(_, _, area)| contains_panel(area, &planned, 0))
                .min_by_key(|(_, _, area)| area.cx.saturating_mul(area.cy));
            if let (Some(expected), Some(bytes)) = (
                panel.archived_image_digest(),
                book.and_then(|book| book.part(media)),
            ) {
                let actual: String = Sha256::digest(bytes)
                    .iter()
                    .take(expected.len() / 2)
                    .map(|byte| format!("{byte:02x}"))
                    .collect();
                // Excel 另存也可能重编码原图，字节变化需要人核对，而不是一律阻断。
                if actual != expected {
                    self.push(Issue {
                        key: format!("panel:{}:image", panel.id),
                        severity: Severity::Review,
                        target: FieldRef::Panel {
                            id: panel.id.clone(),
                        },
                        message: "内嵌图片与已保存出图不同，请人工核对",
                        expected: expected.to_owned(),
                        actual,
                        cell: registered.map(|(_, cell, _)| *cell),
                        sources: &[],
                    });
                }
            }
            // 只有配方落在已登记图位内时，才能确定该图片应占哪个图位。
            let Some((expected, _, area)) = registered else {
                continue;
            };
            let actual = picture.bounds(&grid);
            if contains_panel(area, &actual, PANEL_SLOT_TOLERANCE) {
                continue;
            }
            let found = slots
                .iter()
                .filter(|(_, _, area)| contains_panel(area, &actual, PANEL_SLOT_TOLERANCE))
                .min_by_key(|(_, _, area)| area.cx.saturating_mul(area.cy));
            self.push(Issue {
                key: format!("panel:{}:slot", panel.id),
                severity: Severity::Blocking,
                target: FieldRef::Panel {
                    id: panel.id.clone(),
                },
                message: "视图图片不在本工序图位内",
                expected: expected.to_string(),
                actual: found.map_or_else(
                    || "不在任何已登记图位内".into(),
                    |(name, _, _)| name.to_string(),
                ),
                cell: found.map(|(_, cell, _)| *cell),
                sources: &[],
            });
        }
    }

    fn callouts(&mut self) {
        let grid = Grid::new(&self.layout.map.grid);
        let mut lines: Vec<Leader> = Vec::new();
        for c in &self.page.callouts {
            let target = || FieldRef::Callout { id: c.id.clone() };
            let Some(got) = read::callout(self.sheet, &grid, &c.id) else {
                self.push(Issue {
                    key: format!("callout:{}", c.id),
                    severity: Severity::Blocking,
                    target: target(),
                    message: "缺少标注",
                    expected: c.text.clone(),
                    actual: String::new(),
                    cell: None,
                    sources: &[],
                });
                continue;
            };
            if got.text.trim() != c.text.trim() {
                self.push(Issue {
                    key: format!("callout:{}:text", c.id),
                    severity: Severity::Review,
                    target: target(),
                    message: "标注文字与配方不同",
                    expected: c.text.clone(),
                    actual: got.text.clone(),
                    cell: None,
                    sources: &[],
                });
            }
            let panel = read::shape(self.sheet, &c.panel_id)
                .map(|s| s.bounds(&grid))
                .or_else(|| {
                    self.page
                        .panels
                        .iter()
                        .find(|p| p.id == c.panel_id)
                        .map(|p| Bounds {
                            x: i64::from(p.rect.x),
                            y: i64::from(p.rect.y),
                            cx: i64::from(p.rect.cx),
                            cy: i64::from(p.rect.cy),
                        })
                });
            if let Some(panel) = panel
                && !inside(&panel, got.tip)
            {
                self.push(Issue {
                    key: format!("callout:{}:tip", c.id),
                    severity: Severity::Blocking,
                    target: target(),
                    message: "标注引线指向面板之外",
                    expected: c.panel_id.clone(),
                    actual: format!("({:.0}, {:.0})", got.tip.0, got.tip.1),
                    cell: None,
                    sources: &[],
                });
            }
            lines.push(Leader {
                id: &c.id,
                panel: &c.panel_id,
                from: center(&got.bounds),
                tip: got.tip,
            });
        }
        for (i, a) in lines.iter().enumerate() {
            for b in lines.iter().skip(i + 1) {
                if a.panel == b.panel && crosses(a.from, a.tip, b.from, b.tip) {
                    let key = format!("callout:{}+{}", a.id, b.id);
                    let target = FieldRef::Callout {
                        id: a.id.to_owned(),
                    };
                    let actual = format!("{} 与 {} 的引线交叉", a.id, b.id);
                    self.findings.push(Finding {
                        id: format!("{}:{key}", self.page.id),
                        severity: Severity::Blocking,
                        page_id: Some(self.page.id.clone()),
                        target,
                        message: "标注引线交叉".to_owned(),
                        expected: None,
                        actual: Some(actual),
                        sources: Vec::new(),
                    });
                }
            }
        }
    }

    fn document(&mut self) -> Result<()> {
        for (field, doc, key) in [
            (SheetField::DocumentNumber, DocumentField::Number, "number"),
            (
                SheetField::TemplateNo,
                DocumentField::TemplateNo,
                "templateNo",
            ),
            (SheetField::PageOf, DocumentField::PageOf, "pageOf"),
        ] {
            if let Some((at, want, got)) = self.field(field)?
                && want.trim() != got.trim()
            {
                self.push(Issue {
                    key: format!("document:{key}"),
                    severity: Severity::Blocking,
                    target: FieldRef::Document { field: doc },
                    message: "文件信息与配方不符",
                    expected: want,
                    actual: got,
                    cell: Some(at),
                    sources: &[],
                });
            }
        }
        Ok(())
    }

    fn signoff(&mut self) -> Result<()> {
        for (field, role, key) in SIGNOFF {
            if let Some((at, want, got)) = self.field(field)?
                && want.trim() != got.trim()
            {
                self.push(Issue {
                    key: format!("signoff:{key}"),
                    severity: Severity::Review,
                    target: FieldRef::Signoff { role },
                    message: "署名与配方不同",
                    expected: want,
                    actual: got,
                    cell: Some(at),
                    sources: &[],
                });
            }
        }
        Ok(())
    }

    fn history(&mut self) -> Result<()> {
        let rows = read::rows(self.sheet, &self.layout.map.history)?;
        for (i, row) in rows.iter().enumerate() {
            let want = self
                .page
                .history
                .get(i)
                .map(|h| history_text(&h.version, &h.description, &h.date))
                .unwrap_or_default();
            let got = history_row(row);
            if want != got {
                let index = u32::try_from(i).unwrap_or(u32::MAX);
                self.push(Issue {
                    key: format!("history:{index}"),
                    severity: Severity::Review,
                    target: FieldRef::History { index },
                    message: "修订记录与配方不同",
                    expected: want,
                    actual: got,
                    cell: row.cell(TableColumn::Version),
                    sources: &[],
                });
            }
        }
        Ok(())
    }
}

pub(crate) const TEXT_SECTIONS: [(SheetField, TextSection, &str); 6] = [
    (SheetField::Standard, TextSection::Standard, "standard"),
    (SheetField::Steps, TextSection::Steps, "steps"),
    (
        SheetField::MutualCheck,
        TextSection::MutualCheck,
        "mutualCheck",
    ),
    (SheetField::SelfCheck, TextSection::SelfCheck, "selfCheck"),
    (SheetField::Notes, TextSection::Notes, "notes"),
    (
        SheetField::TechnicalRequirements,
        TextSection::TechnicalRequirements,
        "technicalRequirements",
    ),
];

pub(crate) const SIGNOFF: [(SheetField, SignRole, &str); 4] = [
    (SheetField::Drafter, SignRole::Drafter, "drafter"),
    (SheetField::Reviewer, SignRole::Reviewer, "reviewer"),
    (SheetField::Rechecker, SignRole::Rechecker, "rechecker"),
    (SheetField::Approver, SignRole::Approver, "approver"),
];

pub(crate) fn flag(page: &Page, flag: HeaderFlag) -> bool {
    match flag {
        HeaderFlag::Hsf => page.header.hsf,
        HeaderFlag::Esd => page.header.esd,
        HeaderFlag::KeyStation => page.header.key_station,
    }
}

pub(crate) fn header_flag(flag: HeaderFlag) -> HeaderField {
    match flag {
        HeaderFlag::Hsf => HeaderField::Hsf,
        HeaderFlag::Esd => HeaderField::Esd,
        HeaderFlag::KeyStation => HeaderField::KeyStation,
    }
}

/// 工具栏一行在差异里的文字：`名称 × 数量`，两栏都空时为空串。
pub fn tool_text(name: &str, qty: &str) -> String {
    let (name, qty) = (name.trim(), qty.trim());
    if name.is_empty() && qty.is_empty() {
        String::new()
    } else {
        format!("{name} × {qty}")
    }
}

/// 修订记录一行在差异里的文字：`版本 | 说明 | 日期`，三栏都空时为空串。
pub fn history_text(version: &str, description: &str, date: &str) -> String {
    let parts = [version.trim(), description.trim(), date.trim()];
    if parts.iter().all(|p| p.is_empty()) {
        String::new()
    } else {
        parts.join(" | ")
    }
}

pub(crate) fn history_row(row: &Row) -> String {
    history_text(
        row.text(TableColumn::Version),
        row.text(TableColumn::Description),
        row.text(TableColumn::Date),
    )
}

/// 多出的物料行用料号栏文字称呼，料号栏空时用名称栏。
pub(crate) fn extra_label(row: &Row) -> String {
    let part = row.text(TableColumn::PartNo).trim();
    if part.is_empty() {
        row.text(TableColumn::Name).trim().to_owned()
    } else {
        part.to_owned()
    }
}

fn contains_panel(slot: &Bounds, panel: &Bounds, margin: i64) -> bool {
    panel.cx > 0
        && panel.cy > 0
        && panel.x >= slot.x - margin
        && panel.y >= slot.y - margin
        && panel.x.saturating_add(panel.cx) <= slot.x + slot.cx + margin
        && panel.y.saturating_add(panel.cy) <= slot.y + slot.cy + margin
}

fn inside(b: &Bounds, (x, y): (f64, f64)) -> bool {
    let (x0, y0) = (b.x as f64 - TIP_TOLERANCE, b.y as f64 - TIP_TOLERANCE);
    let (x1, y1) = (
        (b.x + b.cx) as f64 + TIP_TOLERANCE,
        (b.y + b.cy) as f64 + TIP_TOLERANCE,
    );
    (x0..=x1).contains(&x) && (y0..=y1).contains(&y)
}

/// 一条标注引线：从标注框中心到箭头尖。
struct Leader<'a> {
    id: &'a str,
    panel: &'a str,
    from: (f64, f64),
    tip: (f64, f64),
}

fn center(b: &Bounds) -> (f64, f64) {
    (
        b.x as f64 + b.cx as f64 / 2.0,
        b.y as f64 + b.cy as f64 / 2.0,
    )
}

/// 两条线段是否在内部相交（共端点、共线重叠不算）。
fn crosses(a: (f64, f64), b: (f64, f64), c: (f64, f64), d: (f64, f64)) -> bool {
    let cross = |o: (f64, f64), p: (f64, f64), q: (f64, f64)| {
        (p.0 - o.0) * (q.1 - o.1) - (p.1 - o.1) * (q.0 - o.0)
    };
    let d1 = cross(c, d, a);
    let d2 = cross(c, d, b);
    let d3 = cross(a, b, c);
    let d4 = cross(a, b, d);
    d1 * d2 < 0.0 && d3 * d4 < 0.0
}
