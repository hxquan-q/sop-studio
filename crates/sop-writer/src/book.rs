//! 用版式模板把若干页写成一本工作簿。

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use sop_model::{
    DRAFT_LABEL, HeaderFlag, Layout, MaterialRole, Page, Quantity, SheetField, TableColumn,
    TableMap, TextFormats,
};

use crate::cellref::{self, CellRef};
use crate::error::{Result, WriteError};
use crate::grid::Grid;
use crate::package::Package;
use crate::template::{self, CALLOUT_PREFIX, OutDrawing, OutSheet, PANEL_PREFIX, Template};

/// 工作簿里的一页及其是否隐藏。
#[derive(Debug, Clone, Copy)]
pub struct BookSheetInput<'a> {
    pub page: &'a Page,
    pub hidden: bool,
}

/// 读取页面引用的图片（路径相对项目目录）。
pub trait MediaSource {
    fn load(&self, path: &str) -> Result<Vec<u8>>;
}

/// 从项目目录读图片。
#[derive(Debug, Clone)]
pub struct DirMedia(pub PathBuf);

impl MediaSource for DirMedia {
    fn load(&self, path: &str) -> Result<Vec<u8>> {
        std::fs::read(self.0.join(path)).map_err(|source| WriteError::Media {
            path: path.to_owned(),
            source,
        })
    }
}

#[derive(Debug, Clone, PartialEq)]
enum Value {
    Text(String),
    Number(f64),
}

const MAX_CELL_UTF16: usize = 32_767;
const MAX_CELL_LINE_BREAKS: usize = 253;

fn check_cell_text(page: &Page, cell: CellRef, text: &str) -> Result<()> {
    let error = |limit, kind| WriteError::CellTextLimit {
        page: page.id.clone(),
        cell: cell.to_string(),
        limit,
        kind,
    };
    if text.encode_utf16().take(MAX_CELL_UTF16 + 1).count() > MAX_CELL_UTF16 {
        return Err(error(MAX_CELL_UTF16, "字符"));
    }
    let mut cr = false;
    let breaks = text
        .bytes()
        .filter(|&byte| {
            let newline = byte == b'\r' || (byte == b'\n' && !cr);
            cr = byte == b'\r';
            newline
        })
        .take(MAX_CELL_LINE_BREAKS + 1)
        .count();
    if breaks > MAX_CELL_LINE_BREAKS {
        return Err(error(MAX_CELL_LINE_BREAKS, "次换行"));
    }
    Ok(())
}

/// 不写文件，只核对一页能不能写进版式：表格行数、序号和单元格字数。按草稿页算，工序名称格
/// 带上草稿标识。
pub fn check_page(page: &Page, layout: &Layout) -> Result<()> {
    let values = page_values(page, layout, true)?;
    for cell in template::managed_cells(&layout.map)? {
        if let Some(Value::Text(t)) = values.get(&cell) {
            check_cell_text(page, cell, t)?;
        }
    }
    Ok(())
}

/// 用模板写出一本工作簿：每页一张表，表名取 `page.sheet_name`。
pub fn write_book(
    template: &Template,
    layout: &Layout,
    sheets: &[BookSheetInput<'_>],
    media: &dyn MediaSource,
) -> Result<Package> {
    write_book_with_drafts(template, layout, sheets, media, &BTreeSet::new())
}

/// 草稿页在印刷区内的工序名称格显示标识；未裁定的防护选项均不勾选。
pub fn write_book_with_drafts(
    template: &Template,
    layout: &Layout,
    sheets: &[BookSheetInput<'_>],
    media: &dyn MediaSource,
    drafts: &BTreeSet<&str>,
) -> Result<Package> {
    let grid = Grid::new(&layout.map.grid)?;
    let managed = template::managed_cells(&layout.map)?;
    let (template_images, mut files) = template.media();
    let mut panel_files: BTreeMap<String, String> = BTreeMap::new();
    let mut out = Vec::with_capacity(sheets.len());

    for input in sheets {
        let page = input.page;
        if page.layout_id != layout.id {
            return Err(WriteError::InvalidPage(format!(
                "页 {} 使用版式 {}，不是 {}",
                page.id, page.layout_id, layout.id
            )));
        }
        let draft = drafts.contains(page.id.as_str());
        let values = page_values(page, layout, draft)?;
        let mut sheet = template.sheet.clone();
        for &cell in &managed {
            let style = template.sheet.style(cell);
            match values.get(&cell) {
                Some(Value::Text(t)) if !t.is_empty() => {
                    check_cell_text(page, cell, t)?;
                    sheet.set_text(cell, style, t);
                }
                Some(Value::Number(n)) => sheet.set_number(cell, style, *n),
                _ => sheet.clear(cell, style),
            }
        }

        let drawing = match &template.drawing {
            Some(td) => {
                let mut d = td.drawing.clone();
                d.remove_where(|a| {
                    a.name.starts_with(PANEL_PREFIX) || a.name.starts_with(CALLOUT_PREFIX)
                })?;
                for cb in &layout.map.checkboxes {
                    let on = (!draft || page.protection_decided(cb.flag))
                        && flag(page, cb.flag) == cb.value;
                    d.set_fill(
                        &cb.shape,
                        if on {
                            &cb.checked_fill
                        } else {
                            &cb.unchecked_fill
                        },
                    )?;
                }
                let mut images = template_images.clone();
                let first_rid = images
                    .iter()
                    .filter_map(|(rid, _)| rid.strip_prefix("rId")?.parse::<u32>().ok())
                    .max()
                    .unwrap_or(0)
                    + 1;
                let mut next_id = d.max_id()? + 1;
                let mut panel_ids = BTreeSet::new();
                for (k, panel) in (0u32..).zip(&page.panels) {
                    if !panel_ids.insert(panel.id.as_str()) {
                        return Err(WriteError::InvalidPage(format!(
                            "页 {} 的工序图 {} 重复",
                            page.id, panel.id
                        )));
                    }
                    let file = match panel_files.get(&panel.image) {
                        Some(f) => f.clone(),
                        None => {
                            let ext = template::image_ext(&panel.image).ok_or_else(|| {
                                WriteError::InvalidPage(format!(
                                    "工序图 {} 不是支持的图片格式",
                                    panel.image
                                ))
                            })?;
                            let f = format!("panel{}.{ext}", panel_files.len() + 1);
                            files.push((f.clone(), media.load(&panel.image)?));
                            panel_files.insert(panel.image.clone(), f.clone());
                            f
                        }
                    };
                    let rid = format!("rId{}", first_rid + k);
                    d.append(&d.pic_anchor(grid.span(&panel.rect), next_id, panel, &rid))?;
                    next_id += 1;
                    images.push((rid, file));
                }
                for callout in &page.callouts {
                    if !panel_ids.contains(callout.panel_id.as_str()) {
                        return Err(WriteError::InvalidPage(format!(
                            "标注 {} 指向不存在的工序图 {}",
                            callout.id, callout.panel_id
                        )));
                    }
                    let anchor = d.callout_anchor(
                        grid.span(&callout.rect),
                        next_id,
                        callout,
                        &layout.map.callout_style,
                    );
                    d.append(&anchor)?;
                    next_id += 1;
                }
                Some(OutDrawing {
                    sheet_rid: td.sheet_rid.clone(),
                    xml: d.into_xml(),
                    images,
                })
            }
            None if !page.panels.is_empty() || !page.callouts.is_empty() => {
                return Err(WriteError::InvalidPage(format!(
                    "页 {} 有工序图或标注，但模板没有绘图",
                    page.id
                )));
            }
            None => None,
        };

        out.push(OutSheet {
            name: page.sheet_name.clone(),
            hidden: input.hidden && !draft,
            xml: sheet.to_xml(),
            drawing,
        });
    }

    template::assemble(
        &out,
        &files,
        &template.styles,
        template.theme.as_deref(),
        &layout.map.print_area,
    )
}

fn flag(page: &Page, f: HeaderFlag) -> bool {
    match f {
        HeaderFlag::Hsf => page.header.hsf,
        HeaderFlag::Esd => page.header.esd,
        HeaderFlag::KeyStation => page.header.key_station,
    }
}

/// 一页里每个受管格应写的值。
fn page_values(page: &Page, layout: &Layout, draft: bool) -> Result<BTreeMap<CellRef, Value>> {
    let f = &layout.map.formats;
    let mut values = BTreeMap::new();
    for cf in &layout.map.fields {
        let mut text = field_text(page, f, cf.field);
        if draft && cf.field == SheetField::OperationName {
            text.insert_str(0, DRAFT_LABEL);
        }
        values.insert(CellRef::parse(&cf.cell)?, Value::Text(text));
    }

    let mut materials = Vec::with_capacity(page.materials.len());
    for m in &page.materials {
        let part_no = match &m.role {
            MaterialRole::Restated { from_operation } => {
                fill(&f.restated_part_no, &[("fromOperation", from_operation)])
            }
            _ => m.part_no.clone(),
        };
        let row = vec![
            (TableColumn::PartNo, Value::Text(part_no)),
            (TableColumn::Name, Value::Text(m.name.clone())),
            (TableColumn::Qty, quantity(&m.qty_page, f)),
        ];
        materials.push((m.seq, row));
    }
    fill_table(
        &mut values,
        &layout.map.materials,
        "物料",
        &page.id,
        materials,
        Some((TableColumn::Qty, "数量")),
    )?;

    let tools = page
        .tools
        .iter()
        .map(|t| {
            (
                t.seq,
                vec![
                    (TableColumn::Name, Value::Text(t.name.clone())),
                    (TableColumn::Qty, quantity(&t.qty, f)),
                ],
            )
        })
        .collect();
    fill_table(
        &mut values,
        &layout.map.tools,
        "工具",
        &page.id,
        tools,
        None,
    )?;

    let history = page
        .history
        .iter()
        .enumerate()
        .map(|(i, h)| {
            (
                i as u32 + 1,
                vec![
                    (TableColumn::Version, Value::Text(h.version.clone())),
                    (TableColumn::Description, Value::Text(h.description.clone())),
                    (TableColumn::Date, Value::Text(h.date.clone())),
                ],
            )
        })
        .collect();
    fill_table(
        &mut values,
        &layout.map.history,
        "修订记录",
        &page.id,
        history,
        None,
    )?;
    Ok(values)
}

fn field_text(page: &Page, f: &TextFormats, field: SheetField) -> String {
    let items = |list: &[String]| {
        list.iter()
            .enumerate()
            .map(|(i, t)| fill(&f.item, &[("n", &(i + 1).to_string()), ("text", t)]))
            .collect::<Vec<_>>()
            .join("\n")
    };
    let sign = |s: &Option<String>| s.clone().unwrap_or_default();
    match field {
        SheetField::Product => page.header.product.clone(),
        SheetField::OperationName => page.header.operation_name.clone(),
        SheetField::OperationCode => page.header.operation_code.clone(),
        SheetField::Standard => page
            .standard
            .as_ref()
            .map(|s| fill(&f.standard, &[("standard", s)]))
            .unwrap_or_default(),
        SheetField::Steps => items(&page.steps),
        SheetField::MutualCheck => items(&page.mutual_check),
        SheetField::SelfCheck => items(&page.self_check),
        SheetField::Notes => items(&page.notes),
        SheetField::TechnicalRequirements => items(&page.technical_requirements),
        SheetField::Parameters => page
            .parameters
            .iter()
            .map(|p| {
                fill(
                    &f.parameter,
                    &[
                        ("name", &p.name),
                        ("value", &p.value),
                        ("unit", p.unit.as_deref().unwrap_or("")),
                    ],
                )
            })
            .collect::<Vec<_>>()
            .join("\n"),
        SheetField::DocumentNumber => page.document.number.clone(),
        SheetField::Drafter => sign(&page.signoff.drafter),
        SheetField::Reviewer => sign(&page.signoff.reviewer),
        SheetField::Rechecker => sign(&page.signoff.rechecker),
        SheetField::Approver => sign(&page.signoff.approver),
        SheetField::TemplateNo => fill(
            &f.template_no,
            &[("templateNo", &page.document.template_no)],
        ),
        SheetField::PageOf => fill(
            &f.page_of,
            &[
                ("page", &page.document.page.to_string()),
                ("pages", &page.document.pages.to_string()),
            ],
        ),
    }
}

fn quantity(q: &Quantity, f: &TextFormats) -> Value {
    match q {
        Quantity::Count { value } => Value::Number(f64::from(*value)),
        Quantity::Measured { value, unit } => Value::Text(format!("{value}{unit}")),
        Quantity::AsNeeded => Value::Text(f.as_needed.clone()),
    }
}

/// 按序号把表格行放进单元格：序号 1 是第一组第一个位置，`bottom_up` 时从组底向上排。
fn fill_table(
    values: &mut BTreeMap<CellRef, Value>,
    map: &TableMap,
    table: &'static str,
    page_id: &str,
    rows: Vec<(u32, Vec<(TableColumn, Value)>)>,
    required_column: Option<(TableColumn, &str)>,
) -> Result<()> {
    let capacity = map.rows * map.groups.len() as u32;
    let mut seen = BTreeSet::new();
    for (seq, cols) in rows {
        if seq == 0 || !seen.insert(seq) {
            return Err(WriteError::InvalidPage(format!(
                "页 {page_id} 的{table}序号 {seq} 为 0 或重复"
            )));
        }
        let slot = seq - 1;
        let overflow = || WriteError::TableOverflow {
            page: page_id.to_owned(),
            table,
            seq,
            capacity,
        };
        if map.rows == 0 || slot >= capacity {
            return Err(overflow());
        }
        let group_index = (slot / map.rows) as usize;
        let group = map.groups.get(group_index).ok_or_else(overflow)?;
        if let Some((required, label)) = required_column
            && !group.iter().any(|column| column.attr == required)
        {
            return Err(WriteError::InvalidPage(format!(
                "页 {page_id} 的{table}序号 {seq} 落在第 {} 组，但模板未指认「{label}」列",
                group_index + 1
            )));
        }
        let offset = slot % map.rows;
        let row = if map.bottom_up {
            map.first_row + map.rows - 1 - offset
        } else {
            map.first_row + offset
        };
        for (attr, value) in cols {
            if let Some(c) = group.iter().find(|c| c.attr == attr) {
                let at = CellRef {
                    row,
                    col: cellref::col_index(&c.column)?,
                };
                values.insert(at, value);
            }
        }
    }
    Ok(())
}

/// 把 `{key}` 换成对应的值。
fn fill(format: &str, pairs: &[(&str, &str)]) -> String {
    let mut s = format.to_owned();
    for (k, v) in pairs {
        s = s.replace(&format!("{{{k}}}"), v);
    }
    s
}
