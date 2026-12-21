//! 按版式和配方算出受管单元格应有的文字。
//!
//! 这里独立复刻生成规则，不调用生成器：字段格写文字，整数数量写成数字单元格
//! （读回为整数文字），表格按组、按行落格，`bottom_up` 的表从末行往上填。

use sop_model::{
    Layout, MaterialLine, MaterialRole, Page, Quantity, SheetField, TableColumn, TableMap,
    TextFormats,
};

use crate::cellref::{CellRef, col_index};
use crate::error::{AuditError, Result};

/// 表格里一行可写的位置：本组登记的列。
#[derive(Debug, Clone)]
pub struct Slot {
    pub cells: Vec<(TableColumn, CellRef)>,
}

impl Slot {
    pub fn cell(&self, attr: TableColumn) -> Option<CellRef> {
        self.cells.iter().find(|(a, _)| *a == attr).map(|(_, c)| *c)
    }
}

/// 表格的全部行位，顺序与配方 `seq - 1` 一致。
pub fn slots(table: &TableMap) -> Result<Vec<Slot>> {
    let mut out = Vec::new();
    for group in &table.groups {
        let mut cols = Vec::with_capacity(group.len());
        for c in group {
            cols.push((c.attr, col_index(&c.column)?));
        }
        for offset in 0..table.rows {
            let row = if table.bottom_up {
                table.first_row + table.rows - 1 - offset
            } else {
                table.first_row + offset
            };
            if row == 0 {
                return Err(AuditError::CellRef(format!("表格行号 {row}")));
            }
            out.push(Slot {
                cells: cols
                    .iter()
                    .map(|(attr, col)| (*attr, CellRef { row, col: *col }))
                    .collect(),
            });
        }
    }
    Ok(out)
}

/// 依次把 `{k}` 换成值。
pub fn fill(format: &str, pairs: &[(&str, &str)]) -> String {
    let mut out = format.to_owned();
    for (k, v) in pairs {
        out = out.replace(&format!("{{{k}}}"), v);
    }
    out
}

/// 数量在单元格里读回的文字。
pub fn quantity(q: &Quantity, f: &TextFormats) -> String {
    match q {
        Quantity::Count { value } => value.to_string(),
        Quantity::Measured { value, unit } => format!("{value}{unit}"),
        Quantity::AsNeeded => f.as_needed.clone(),
    }
}

/// 物料行料号栏应写的文字；复述上道工序的预制件写成格式化的工序号。
pub fn part_no(m: &MaterialLine, f: &TextFormats) -> String {
    match &m.role {
        MaterialRole::Restated { from_operation } => {
            fill(&f.restated_part_no, &[("fromOperation", from_operation)])
        }
        _ => m.part_no.clone(),
    }
}

/// 列表类文字段：每条按 `item` 编号，换行连接。
fn items(list: &[String], f: &TextFormats) -> String {
    list.iter()
        .enumerate()
        .map(|(i, t)| fill(&f.item, &[("n", &(i + 1).to_string()), ("text", t)]))
        .collect::<Vec<_>>()
        .join("\n")
}

/// 参数格式里 `{value}` 之前与之后的部分，填入名称和单位。
pub struct ParameterText {
    pub prefix: String,
    pub value: String,
    pub tail: String,
}

pub fn parameter(p: &sop_model::Parameter, f: &TextFormats) -> ParameterText {
    let unit = p.unit.as_deref().unwrap_or_default();
    let (head, rest) = f
        .parameter
        .split_once("{value}")
        .unwrap_or((&f.parameter, ""));
    let pairs = [("name", p.name.as_str()), ("unit", unit)];
    ParameterText {
        prefix: fill(head, &pairs),
        value: p.value.clone(),
        tail: fill(rest, &pairs),
    }
}

/// 逻辑配方的字段文字，也用于保存配方时记录改动；物理页作业步骤由分页投影提供。
pub fn field_text(page: &Page, f: &TextFormats, field: SheetField) -> String {
    match field {
        SheetField::Product => page.header.product.clone(),
        SheetField::OperationName => page.header.operation_name.clone(),
        SheetField::OperationCode => page.header.operation_code.clone(),
        SheetField::Standard => page
            .standard
            .as_deref()
            .map(|s| fill(&f.standard, &[("standard", s)]))
            .unwrap_or_default(),
        SheetField::Steps => items(&page.steps, f),
        SheetField::MutualCheck => items(&page.mutual_check, f),
        SheetField::SelfCheck => items(&page.self_check, f),
        SheetField::Notes => items(&page.notes, f),
        SheetField::TechnicalRequirements => items(&page.technical_requirements, f),
        SheetField::Parameters => page
            .parameters
            .iter()
            .map(|p| {
                let t = parameter(p, f);
                format!("{}{}{}", t.prefix, t.value, t.tail)
            })
            .collect::<Vec<_>>()
            .join("\n"),
        SheetField::DocumentNumber => page.document.number.clone(),
        SheetField::Drafter => page.signoff.drafter.clone().unwrap_or_default(),
        SheetField::Reviewer => page.signoff.reviewer.clone().unwrap_or_default(),
        SheetField::Rechecker => page.signoff.rechecker.clone().unwrap_or_default(),
        SheetField::Approver => page.signoff.approver.clone().unwrap_or_default(),
        SheetField::TemplateNo => fill(
            &f.template_no,
            &[("templateNo", page.document.template_no.as_str())],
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

/// 版式里登记的字段格。
pub fn field_cell(layout: &Layout, field: SheetField) -> Result<Option<CellRef>> {
    layout
        .map
        .fields
        .iter()
        .find(|c| c.field == field)
        .map(|c| CellRef::parse(&c.cell))
        .transpose()
}

/// 一张工序页上由配方管理的全部单元格。
pub fn managed_cells(layout: &Layout) -> Result<Vec<CellRef>> {
    let mut out = Vec::new();
    for f in &layout.map.fields {
        out.push(CellRef::parse(&f.cell)?);
    }
    for table in [
        &layout.map.materials,
        &layout.map.tools,
        &layout.map.history,
    ] {
        for slot in slots(table)? {
            out.extend(slot.cells.iter().map(|(_, c)| *c));
        }
    }
    out.sort();
    out.dedup();
    Ok(out)
}
