//! 从读出的工作表里取配方关心的实际内容。复审和差异计算共用这一套读法。

use sop_model::{CheckboxMap, DRAFT_LABEL, Page, SheetField, TableColumn, TableMap, TextFormats};

use crate::cellref::CellRef;
use crate::error::Result;
use crate::expect::{self, slots};
use crate::workbook::{Bounds, Grid, Shape, ShapeKind, Sheet};

/// 没写 `adj1` 时标注尖端的默认横向比例（十万分比）。
const DEFAULT_ADJ1: i64 = -20_833;
/// 没写 `adj2` 时标注尖端的默认纵向比例。
const DEFAULT_ADJ2: i64 = 62_500;

/// 单元格文字，空格返回空串。
pub fn cell(sheet: &Sheet, at: CellRef) -> &str {
    sheet.cells.get(&at).map(String::as_str).unwrap_or_default()
}

/// 草稿前缀是文件状态，不属于工序名称。
pub(crate) fn field(sheet: &Sheet, at: CellRef, field: SheetField) -> &str {
    let text = cell(sheet, at);
    if field == SheetField::OperationName {
        text.trim_start().strip_prefix(DRAFT_LABEL).unwrap_or(text)
    } else {
        text
    }
}

/// 表格的一行实际内容。
#[derive(Debug, Clone)]
pub struct Row {
    pub cells: Vec<(TableColumn, CellRef, String)>,
}

impl Row {
    pub fn text(&self, attr: TableColumn) -> &str {
        self.cells
            .iter()
            .find(|(a, _, _)| *a == attr)
            .map(|(_, _, t)| t.as_str())
            .unwrap_or_default()
    }

    pub fn cell(&self, attr: TableColumn) -> Option<CellRef> {
        self.cells
            .iter()
            .find(|(a, _, _)| *a == attr)
            .map(|(_, c, _)| *c)
    }

    pub fn is_empty(&self) -> bool {
        self.cells.iter().all(|(_, _, t)| t.trim().is_empty())
    }
}

/// 按行位顺序读出表格。
pub fn rows(sheet: &Sheet, table: &TableMap) -> Result<Vec<Row>> {
    Ok(slots(table)?
        .into_iter()
        .map(|slot| Row {
            cells: slot
                .cells
                .into_iter()
                .map(|(attr, at)| (attr, at, cell(sheet, at).to_owned()))
                .collect(),
        })
        .collect())
}

/// 配方物料行与实际行的对应。
pub struct MaterialMatch {
    /// 与 `page.materials` 同序；`None` 表示文件里找不到这一行。
    pub lines: Vec<Option<usize>>,
    /// 配方里没有的非空实际行。
    pub extras: Vec<usize>,
}

/// 按料号栏文字逐行对应：按 `seq` 顺序，每条配方取第一条未用、料号相同的实际行。
pub fn match_materials(page: &Page, f: &TextFormats, rows: &[Row]) -> MaterialMatch {
    let mut used = vec![false; rows.len()];
    let mut lines = vec![None; page.materials.len()];
    let mut order: Vec<usize> = (0..page.materials.len()).collect();
    order.sort_by_key(|&i| page.materials[i].seq);
    for i in order {
        let want = expect::part_no(&page.materials[i], f);
        let hit = rows
            .iter()
            .enumerate()
            .position(|(k, r)| !used[k] && r.text(TableColumn::PartNo).trim() == want.trim());
        if let Some(k) = hit {
            used[k] = true;
        }
        lines[i] = hit;
    }
    let extras = rows
        .iter()
        .enumerate()
        .filter(|(k, r)| !used[*k] && !r.is_empty())
        .map(|(k, _)| k)
        .collect();
    MaterialMatch { lines, extras }
}

/// 参数栏的读取结果。
pub struct ParameterRead {
    /// 与 `page.parameters` 同序；找不到名称时为 `None`，否则为名称后的整段（含单位）。
    pub values: Vec<Option<String>>,
    /// 第一个已知参数之前的文字。
    pub outside: String,
}

/// 按“名称+分隔”切开参数栏，每段延伸到下一个已知参数或文末。
pub fn parameters(page: &Page, f: &TextFormats, text: &str) -> ParameterRead {
    let mut found: Vec<(usize, usize, usize)> = Vec::new();
    for (i, p) in page.parameters.iter().enumerate() {
        let prefix = expect::parameter(p, f).prefix;
        if prefix.is_empty() {
            continue;
        }
        if let Some(start) = text.find(&prefix) {
            found.push((start, start + prefix.len(), i));
        }
    }
    found.sort();
    let mut values = vec![None; page.parameters.len()];
    for (k, (_, value_start, i)) in found.iter().enumerate() {
        let end = found
            .get(k + 1)
            .map(|(s, _, _)| *s)
            .unwrap_or(text.len())
            .max(*value_start);
        let span = text.get(*value_start..end).unwrap_or_default().trim();
        if let Some(slot) = values.get_mut(*i) {
            *slot = Some(span.to_owned());
        }
    }
    let first = found.first().map(|(s, _, _)| *s).unwrap_or(text.len());
    ParameterRead {
        values,
        outside: text.get(..first).unwrap_or_default().trim().to_owned(),
    }
}

/// 按名称找第一个形状。
pub fn shape<'a>(sheet: &'a Sheet, name: &str) -> Option<&'a Shape> {
    sheet.shapes.iter().find(|s| s.name == name)
}

/// 勾选框的状态文字；找不到形状时为 `None`，颜色不认识时写出填充色。
pub fn checkbox(sheet: &Sheet, cb: &CheckboxMap) -> Option<String> {
    let s = shape(sheet, &cb.shape)?;
    let fill = match &s.kind {
        ShapeKind::Sp { fill, .. } => fill.clone().unwrap_or_default(),
        _ => String::new(),
    };
    Some(if fill.eq_ignore_ascii_case(&cb.checked_fill) {
        "勾选".to_owned()
    } else if fill.eq_ignore_ascii_case(&cb.unchecked_fill) {
        "未勾选".to_owned()
    } else {
        format!("填充 {fill}")
    })
}

/// 勾选状态的文字。
pub fn checked_text(checked: bool) -> String {
    if checked { "勾选" } else { "未勾选" }.to_owned()
}

/// 标注框的尖端位置。
pub fn tip(bounds: &Bounds, adj1: Option<i64>, adj2: Option<i64>) -> (f64, f64) {
    let at = |o: i64, size: i64, adj: i64| o as f64 + size as f64 * (0.5 + adj as f64 / 100_000.0);
    (
        at(bounds.x, bounds.cx, adj1.unwrap_or(DEFAULT_ADJ1)),
        at(bounds.y, bounds.cy, adj2.unwrap_or(DEFAULT_ADJ2)),
    )
}

/// 一个标注实际的文字、外框和尖端。
pub struct CalloutRead {
    pub text: String,
    pub bounds: Bounds,
    pub tip: (f64, f64),
}

pub fn callout(sheet: &Sheet, grid: &Grid, id: &str) -> Option<CalloutRead> {
    let s = shape(sheet, id).filter(|shape| !shape.hidden)?;
    let ShapeKind::Sp {
        adj1, adj2, text, ..
    } = &s.kind
    else {
        return None;
    };
    let bounds = s.bounds(grid);
    Some(CalloutRead {
        text: text.clone(),
        bounds,
        tip: tip(&bounds, *adj1, *adj2),
    })
}
