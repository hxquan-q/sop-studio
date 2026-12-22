//! 两个修订文件之间的差异：能对应到配方字段的列为字段改动，其余列为文件专有改动。

use std::collections::{BTreeMap, BTreeSet};

use sop_model::{
    CompanyLibrary, FieldRef, FileChange, FileDiff, Layout, MaterialAttr, Page, PhysicalSheet,
    PhysicalSheetKind, SheetField, Source, SourceKind, TableColumn,
};

use crate::cellref::{CellRef, col_letters};
use crate::error::Result;
use crate::expect::{self, field_cell, managed_cells};
use crate::read;
use crate::rules::{
    SIGNOFF, TEXT_SECTIONS, extra_label, header_flag, history_row, layout, project_sheets,
    tool_text,
};
use crate::workbook::{ColumnWidth, Shape, ShapeKind, Sheet, Workbook};

/// 从文件里读出的一个受管字段。
struct Fact {
    field: FieldRef,
    value: String,
    cell: Option<CellRef>,
}

/// 比较两个修订文件。
pub fn diff(
    library: &CompanyLibrary,
    pages: &[Page],
    (from_no, from_bytes): (u32, &[u8]),
    (to_no, to_bytes): (u32, &[u8]),
) -> Result<FileDiff> {
    let from = Workbook::open(from_bytes)?;
    let to = Workbook::open(to_bytes)?;
    let sheets = project_sheets(library, pages)?;
    let mut changes = Vec::new();
    for sheet in &sheets {
        let page = &*sheet.page;
        let name = &page.sheet_name;
        let present = (from.has_sheet(name), to.has_sheet(name));
        if present == (false, false)
            || (sheet.kind == PhysicalSheetKind::Primary && present != (true, true))
        {
            continue;
        }
        let layout = layout(library, &page.layout_id)?;
        let read = |book: &Workbook, exists| {
            if exists {
                facts(layout, page, &book.sheet(name)?)
            } else {
                Ok(Vec::new())
            }
        };
        changes.extend(field_changes(
            sheet,
            read(&from, present.0)?,
            read(&to, present.1)?,
        ));
    }
    changes.extend(file_changes(library, &sheets, &from, &to)?);
    Ok(FileDiff {
        from: from_no,
        to: to_no,
        changes,
    })
}

fn field_changes(sheet: &PhysicalSheet<'_>, from: Vec<Fact>, to: Vec<Fact>) -> Vec<FileChange> {
    let page = &*sheet.page;
    let mut order: Vec<FieldRef> = to.iter().map(|f| f.field.clone()).collect();
    for f in &from {
        if !order.contains(&f.field) {
            order.push(f.field.clone());
        }
    }
    let find = |facts: &[Fact], field: &FieldRef| -> Option<(String, Option<CellRef>)> {
        facts
            .iter()
            .find(|f| &f.field == field)
            .map(|f| (f.value.clone(), f.cell))
    };
    let mut out = Vec::new();
    for field in order {
        let (before, after) = (find(&from, &field), find(&to, &field));
        // 物料行只在一边时，由料号的改动说明，数量和名称不再重复列出。
        let presence = matches!(
            field,
            FieldRef::Material {
                attr: MaterialAttr::PartNo,
                ..
            }
        );
        if (before.is_none() || after.is_none()) && !presence {
            continue;
        }
        let (before_value, before_cell) = before.unwrap_or_default();
        let (after_value, after_cell) = after.unwrap_or_default();
        if before_value == after_value {
            continue;
        }
        out.push(FileChange::Field {
            page_id: page.id.clone(),
            field,
            before: before_value,
            after: after_value,
            source: after_cell
                .or(before_cell)
                .map(|at| format!("{}!{at}", page.sheet_name))
                .or_else(|| {
                    (sheet.kind != PhysicalSheetKind::Primary).then(|| page.sheet_name.clone())
                })
                .map(|reference| Source {
                    kind: SourceKind::ControlledSop,
                    reference,
                    note: None,
                }),
            covered: true,
        });
    }
    out
}

/// 按复审的顺序读出一张工序页的受管字段。
fn facts(layout: &Layout, page: &Page, sheet: &Sheet) -> Result<Vec<Fact>> {
    let f = &layout.map.formats;
    let mut out = Vec::new();
    let field = |out: &mut Vec<Fact>, sheet_field, target| -> Result<()> {
        if let Some(at) = field_cell(layout, sheet_field)? {
            out.push(Fact {
                field: target,
                value: read::field(sheet, at, sheet_field).trim().to_owned(),
                cell: Some(at),
            });
        }
        Ok(())
    };
    for (sheet_field, header) in [
        (SheetField::Product, sop_model::HeaderField::Product),
        (
            SheetField::OperationCode,
            sop_model::HeaderField::OperationCode,
        ),
        (
            SheetField::OperationName,
            sop_model::HeaderField::OperationName,
        ),
    ] {
        field(&mut out, sheet_field, FieldRef::Header { field: header })?;
    }

    let rows = read::rows(sheet, &layout.map.materials)?;
    let matched = read::match_materials(page, f, &rows);
    for (m, hit) in page.materials.iter().zip(&matched.lines) {
        let part = |attr| FieldRef::Material {
            part_no: m.part_no.clone(),
            attr,
        };
        let Some(row) = hit.and_then(|i| rows.get(i)) else {
            continue;
        };
        out.push(Fact {
            field: part(MaterialAttr::PartNo),
            value: row.text(TableColumn::PartNo).trim().to_owned(),
            cell: row.cell(TableColumn::PartNo),
        });
        out.push(Fact {
            field: part(MaterialAttr::QtyPage),
            value: row.text(TableColumn::Qty).trim().to_owned(),
            cell: row.cell(TableColumn::Qty),
        });
        if row.cell(TableColumn::Name).is_some() {
            out.push(Fact {
                field: part(MaterialAttr::Name),
                value: row.text(TableColumn::Name).trim().to_owned(),
                cell: row.cell(TableColumn::Name),
            });
        }
    }
    for &i in &matched.extras {
        let Some(row) = rows.get(i) else { continue };
        let label = extra_label(row);
        out.push(Fact {
            field: FieldRef::Material {
                part_no: label.clone(),
                attr: MaterialAttr::PartNo,
            },
            value: label,
            cell: row.cell(TableColumn::PartNo),
        });
    }

    for (sheet_field, section, _) in TEXT_SECTIONS {
        field(
            &mut out,
            sheet_field,
            FieldRef::Text {
                section,
                index: None,
            },
        )?;
    }

    if let Some(at) = field_cell(layout, SheetField::Parameters)? {
        let found = read::parameters(page, f, read::cell(sheet, at));
        for (p, got) in page.parameters.iter().zip(found.values) {
            let tail = expect::parameter(p, f).tail;
            let got = got.unwrap_or_default();
            let value = got.strip_suffix(tail.as_str()).unwrap_or(&got).trim();
            out.push(Fact {
                field: FieldRef::Parameter {
                    name: p.name.clone(),
                },
                value: value.to_owned(),
                cell: Some(at),
            });
        }
        out.push(Fact {
            field: FieldRef::Parameter {
                name: String::new(),
            },
            value: found.outside,
            cell: Some(at),
        });
    }

    let tools = read::rows(sheet, &layout.map.tools)?;
    for (i, row) in tools.iter().enumerate() {
        let seq = u32::try_from(i + 1).unwrap_or(u32::MAX);
        out.push(Fact {
            field: FieldRef::Tool { seq },
            value: tool_text(row.text(TableColumn::Name), row.text(TableColumn::Qty)),
            cell: row.cell(TableColumn::Name),
        });
    }

    for cb in layout.map.checkboxes.iter().filter(|cb| cb.value) {
        out.push(Fact {
            field: FieldRef::Header {
                field: header_flag(cb.flag),
            },
            value: read::checkbox(sheet, cb).unwrap_or_default(),
            cell: None,
        });
    }

    let grid = crate::workbook::Grid::new(&layout.map.grid);
    for c in &page.callouts {
        out.push(Fact {
            field: FieldRef::Callout { id: c.id.clone() },
            value: read::callout(sheet, &grid, &c.id)
                .map(|r| r.text)
                .unwrap_or_default(),
            cell: None,
        });
    }

    for (sheet_field, doc) in [
        (SheetField::DocumentNumber, sop_model::DocumentField::Number),
        (SheetField::TemplateNo, sop_model::DocumentField::TemplateNo),
        (SheetField::PageOf, sop_model::DocumentField::PageOf),
    ] {
        field(&mut out, sheet_field, FieldRef::Document { field: doc })?;
    }
    for (sheet_field, role, _) in SIGNOFF {
        field(&mut out, sheet_field, FieldRef::Signoff { role })?;
    }

    let history = read::rows(sheet, &layout.map.history)?;
    for (i, row) in history.iter().enumerate() {
        out.push(Fact {
            field: FieldRef::History {
                index: u32::try_from(i).unwrap_or(u32::MAX),
            },
            value: history_row(row),
            cell: row.cell(TableColumn::Version),
        });
    }
    Ok(out)
}

/// 字段之外的改动：工作表、未受管单元格、行高列宽、合并区、形状和图片。
fn file_changes(
    library: &CompanyLibrary,
    sheets: &[PhysicalSheet<'_>],
    from: &Workbook,
    to: &Workbook,
) -> Result<Vec<FileChange>> {
    let mut out = Vec::new();
    let from_names = from.sheet_names();
    let to_names = to.sheet_names();
    let sheet_of = |name: &str| sheets.iter().find(|s| s.page.sheet_name == name);
    let note = |out: &mut Vec<FileChange>, name: &str, description: String| {
        out.push(FileChange::FileOnly {
            page_id: sheet_of(name).map(|s| s.page.id.clone()),
            description,
        });
    };
    for name in &from_names {
        if !to_names.contains(name) {
            note(&mut out, name, format!("删除工作表 {name}"));
        }
    }
    for name in &to_names {
        if !from_names.contains(name) {
            note(&mut out, name, format!("新增工作表 {name}"));
        }
    }
    // 插入或删除工作表另有记录；只对照保留下来的表，分清挪动与下标平移。
    let before = from_names.iter().filter(|name| to_names.contains(name));
    let after = to_names.iter().filter(|name| from_names.contains(name));
    if let Some((i, (was, now))) = before.zip(after).enumerate().find(|(_, (a, b))| a != b) {
        out.push(FileChange::FileOnly {
            page_id: [*now, *was]
                .into_iter()
                .filter_map(sheet_of)
                .find(|s| s.kind != PhysicalSheetKind::Primary)
                .map(|s| s.page.id.clone()),
            description: format!(
                "调整工作表装订顺序：保留表第 {} 位由「{was}」变为「{now}」",
                i + 1
            ),
        });
    }
    for name in to_names.iter().filter(|n| from_names.contains(n)) {
        let a = from.sheet(name)?;
        let b = to.sheet(name)?;
        let projected = sheet_of(name);
        let page = projected.map(|s| &*s.page);
        // 逻辑页和自动续页在界面共用一个页面 ID，续页说明仍须带物理表名。
        let at = |text: String| match projected {
            Some(s) if s.kind == PhysicalSheetKind::Primary => text,
            _ => format!("{name}：{text}"),
        };
        let shape_note = |text| FileChange::FileOnly {
            page_id: page.map(|p| p.id.clone()),
            description: at(text),
        };
        // Sheet 的图形只记录媒体部件名；Excel 可以保留部件名却重新写入图片。
        if a == b {
            shape_changes(&mut out, &a, &b, (from, to), &shape_note);
            continue;
        }
        if a.hidden != b.hidden {
            let text = if b.hidden {
                "已隐藏"
            } else {
                "已取消隐藏"
            };
            note(&mut out, name, format!("工作表 {name} {text}"));
        }

        let managed: BTreeSet<CellRef> = match page {
            Some(p) => {
                let layout = layout(library, &p.layout_id)?;
                if let Some(at_cell) = field_cell(layout, SheetField::Steps)?
                    && a.cells.contains_key(&at_cell)
                    && b.cells.contains_key(&at_cell)
                    && a.step_style_changed(&b, at_cell)
                {
                    note(
                        &mut out,
                        name,
                        at(format!("步骤格 {at_cell} 的字号、折行或排版有变化")),
                    );
                }
                managed_cells(layout)?.into_iter().collect()
            }
            None => BTreeSet::new(),
        };
        let keys: BTreeSet<&CellRef> = a.cells.keys().chain(b.cells.keys()).collect();
        for key in keys.into_iter().filter(|k| !managed.contains(k)) {
            let before = a.cells.get(key).map(String::as_str).unwrap_or_default();
            let after = b.cells.get(key).map(String::as_str).unwrap_or_default();
            if before != after {
                note(
                    &mut out,
                    name,
                    at(format!("单元格 {key} 由「{before}」改为「{after}」")),
                );
            }
        }

        let rows: BTreeSet<&u32> = a.row_heights.keys().chain(b.row_heights.keys()).collect();
        for row in rows {
            let (x, y) = (a.row_heights.get(row), b.row_heights.get(row));
            if x != y {
                let show = |h: Option<&f64>| h.map_or("默认".to_owned(), f64::to_string);
                note(
                    &mut out,
                    name,
                    at(format!("第 {row} 行行高由 {} 改为 {}", show(x), show(y))),
                );
            }
        }
        if a.columns != b.columns {
            let show = |cols: &[ColumnWidth]| {
                if cols.is_empty() {
                    return "默认".to_owned();
                }
                cols.iter()
                    .map(|c| {
                        // `<col>` 的列号从 1 起。
                        let letters = |n: u32| col_letters(n.saturating_sub(1));
                        let span = if c.min == c.max {
                            letters(c.min)
                        } else {
                            format!("{}–{}", letters(c.min), letters(c.max))
                        };
                        format!(
                            "{span} {}",
                            c.width.map_or("默认".to_owned(), |w| w.to_string())
                        )
                    })
                    .collect::<Vec<_>>()
                    .join("、")
            };
            note(
                &mut out,
                name,
                at(format!(
                    "列宽由 {} 改为 {}",
                    show(&a.columns),
                    show(&b.columns)
                )),
            );
        }
        for m in a.merges.iter().filter(|m| !b.merges.contains(m)) {
            note(&mut out, name, at(format!("取消合并区 {m}")));
        }
        for m in b.merges.iter().filter(|m| !a.merges.contains(m)) {
            note(&mut out, name, at(format!("新增合并区 {m}")));
        }
        shape_changes(&mut out, &a, &b, (from, to), &shape_note);
    }
    Ok(out)
}

fn shape_changes(
    out: &mut Vec<FileChange>,
    a: &Sheet,
    b: &Sheet,
    (from, to): (&Workbook, &Workbook),
    note: &dyn Fn(String) -> FileChange,
) {
    let (x, y) = (shape_index(a), shape_index(b));
    let mut moved = Vec::new();
    for name in x.keys().filter(|n| !y.contains_key(*n)) {
        out.push(note(format!("删除形状 {name}")));
    }
    for name in y.keys().filter(|n| !x.contains_key(*n)) {
        out.push(note(format!("新增形状 {name}")));
    }
    for (name, old) in &x {
        let Some(new) = y.get(name) else { continue };
        if old.anchor != new.anchor {
            moved.push(*name);
        }
        match (&old.kind, &new.kind) {
            (ShapeKind::Pic { media: m1 }, ShapeKind::Pic { media: m2 }) => {
                let before = m1.as_deref().and_then(|path| from.part(path));
                let after = m2.as_deref().and_then(|path| to.part(path));
                if before != after {
                    out.push(note(format!("图片 {name} 的内嵌数据有变化")));
                }
            }
            (ShapeKind::Sp { text: t1, .. }, ShapeKind::Sp { text: t2, .. }) => {
                if t1 != t2 && !name.starts_with("Callout_") {
                    out.push(note(format!("形状 {name} 文字由「{t1}」改为「{t2}」")));
                }
            }
            (k1, k2) if std::mem::discriminant(k1) != std::mem::discriminant(k2) => {
                out.push(note(format!("形状 {name} 类型有变化")));
            }
            _ => {}
        }
    }
    // 列宽一变，整页形状都会跟着挪；合成一条，免得淹没别的改动。
    match moved.as_slice() {
        [] => {}
        few if few.len() <= 3 => {
            out.push(note(format!("形状 {} 位置或大小有变化", few.join("、"))))
        }
        many => out.push(note(format!(
            "{} 个形状位置或大小有变化，如 {}",
            many.len(),
            many[..3].join("、")
        ))),
    }
}

/// 按名称索引形状，同名只取第一个。
fn shape_index(sheet: &Sheet) -> BTreeMap<&str, &Shape> {
    let mut map = BTreeMap::new();
    for shape in &sheet.shapes {
        map.entry(shape.name.as_str()).or_insert(shape);
    }
    map
}
