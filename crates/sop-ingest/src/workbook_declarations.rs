//! 识读显式来源声明；不从标题、型号、料号、文件名或 CAD 推断工艺。

use std::path::Path;

use calamine::{Data, Reader, SheetType, SheetVisible};
use sop_model::{WorkbookDeclaration, WorkbookDeclarations};

use crate::{IngestError, table::workbook, table::workbook_error};

const SHEETS: &[&str] = &["封面", "来源信息"];
const HEADER_ROWS: u32 = 32;

/// 只读可见的「封面」或「来源信息」的 A/B 列：A 为「修订」「修订号」或「工艺变体」，B
/// 为显式文本。重复的标签、占位值与公式不产生可比较的值。
pub fn read_workbook_declarations(path: &Path) -> Result<WorkbookDeclarations, IngestError> {
    let mut book = workbook(path)?;
    let titles: Vec<String> = book
        .sheets_metadata()
        .iter()
        .filter(|sheet| {
            SHEETS.contains(&sheet.name.as_str())
                && sheet.typ == SheetType::WorkSheet
                && sheet.visible == SheetVisible::Visible
        })
        .map(|sheet| sheet.name.clone())
        .collect();
    let mut revision = Vec::new();
    let mut variant = Vec::new();
    for sheet in titles {
        let cells = book
            .worksheet_range(&sheet)
            .map_err(|source| workbook_error(path, source))?;
        let formulas = book
            .worksheet_formula(&sheet)
            .map_err(|source| workbook_error(path, source))?;
        for row in 0..HEADER_ROWS {
            let Some(Data::String(label)) = cells.get_value((row, 0)) else {
                continue;
            };
            let target = match label.trim() {
                "修订" | "修订号" => &mut revision,
                "工艺变体" => &mut variant,
                _ => continue,
            };
            let generated = [0, 1].into_iter().any(|col| {
                formulas
                    .get_value((row, col))
                    .is_some_and(|formula| !formula.is_empty())
            });
            let value = if generated {
                None
            } else {
                cells.get_value((row, 1)).and_then(literal)
            };
            target.push(value.map(|value| WorkbookDeclaration {
                value: value.into(),
                sheet: sheet.clone(),
                cell: format!("B{}", row + 1),
            }));
        }
    }
    let unique = |mut candidates: Vec<Option<WorkbookDeclaration>>| {
        (candidates.len() == 1)
            .then(|| candidates.pop().flatten())
            .flatten()
    };
    Ok(WorkbookDeclarations {
        revision: unique(revision),
        process_variant: unique(variant),
    })
}

fn literal(cell: &Data) -> Option<&str> {
    let Data::String(value) = cell else {
        return None;
    };
    let value = value.trim();
    (!matches!(value, "" | "-" | "—" | "未知" | "未指定" | "不适用")
        && !value.eq_ignore_ascii_case("n/a")
        && value.chars().count() <= 80
        && !value.chars().any(char::is_control))
    .then_some(value)
}
