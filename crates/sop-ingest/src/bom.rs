//! 读取生产物料清单的主体列，保留层级、数量语义和原始行号。

use std::{collections::HashMap, path::Path};

use calamine::Reader;
use serde::{Deserialize, Serialize};
use sop_model::{Quantity, Source, SourceKind};
use ts_rs::TS;

use crate::{
    IngestError,
    table::{Row, cell, column, sheet_rows, workbook, workbook_error},
};

const SHEET: &str = "生产物料清单";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct BomLine {
    /// Excel 原件的 1 起始行号。
    pub row: u32,
    pub sequence: String,
    pub parent_sequence: Option<String>,
    pub part_no: String,
    pub drawing_no: Option<String>,
    pub name: String,
    pub specification: Option<String>,
    /// 未填定额（如 `\\`）为 null，与明确写了「适量」不同。
    pub quantity: Option<Quantity>,
    pub unit: String,
    pub position: Option<String>,
    pub key_material: bool,
    pub qty_product: Option<Quantity>,
    pub source: Source,
}

struct Columns {
    sequence: usize,
    part: usize,
    description: usize,
    qty: usize,
    unit: usize,
    drawing: Option<usize>,
    position: Option<usize>,
    key: Option<usize>,
}

impl Columns {
    fn read(row: &[String]) -> Option<Self> {
        Some(Self {
            sequence: column(row, &["序号", "层级序号"])?,
            part: column(
                row,
                &[
                    "SAP新物料编码",
                    "SAP物料编码",
                    "物料编码",
                    "物料编号",
                    "料号",
                ],
            )?,
            description: column(
                row,
                &["物料描述(名称+规格)", "物料描述", "名称规格", "物料名称"],
            )?,
            qty: column(row, &["数量"])?,
            unit: column(row, &["单位"])?,
            drawing: column(row, &["图号", "图纸编号"]),
            position: column(row, &["位号"]),
            key: column(row, &["关键物料"]),
        })
    }
}

pub(crate) fn part_no(raw: &str) -> String {
    let raw = raw.trim();
    raw.strip_suffix(".0")
        .filter(|prefix| !prefix.is_empty() && prefix.bytes().all(|b| b.is_ascii_digit()))
        .unwrap_or(raw)
        .to_uppercase()
}

fn sequence_key(raw: &str) -> String {
    let raw = part_no(raw);
    let (first, rest) = raw.split_once('.').unwrap_or((&raw, ""));
    let digits = first.bytes().take_while(u8::is_ascii_digit).count();
    if digits > 0
        && digits < first.len()
        && first[digits..].bytes().all(|b| b.is_ascii_alphabetic())
    {
        let mut key = format!("{}.{}", &first[..digits], &first[digits..]);
        if !rest.is_empty() {
            key.push('.');
            key.push_str(rest);
        }
        key
    } else {
        raw
    }
}

fn nonempty(raw: &str) -> Option<String> {
    (!raw.is_empty()).then(|| raw.to_owned())
}

fn canonical_unit(unit: &str) -> String {
    if unit.eq_ignore_ascii_case("PC") || unit == "件" {
        "PC".to_owned()
    } else if unit.eq_ignore_ascii_case("m") {
        "m".to_owned()
    } else {
        unit.to_owned()
    }
}

fn from_numeric(value: f64, unit: &str) -> Quantity {
    if unit == "PC" && value.fract() == 0.0 && value <= f64::from(u32::MAX) {
        Quantity::Count {
            value: value as u32,
        }
    } else {
        Quantity::Measured {
            value,
            unit: unit.to_owned(),
        }
    }
}

fn amount(raw: &str, unit: &str, row: u32) -> Result<Option<Quantity>, IngestError> {
    match raw {
        "" | "\\" => return Ok(None),
        "适量" => return Ok(Some(Quantity::AsNeeded)),
        _ => {}
    }
    let parse = |raw: &str| raw.trim().parse::<f64>().ok();
    let number = raw.split_once('/').map_or_else(
        || parse(raw),
        |(num, denom)| Some(parse(num)? / parse(denom)?),
    );
    match number {
        Some(number) if number.is_finite() && number >= 0.0 && !unit.is_empty() => {
            Ok(Some(from_numeric(number, unit)))
        }
        _ => Err(IngestError::Invalid(format!(
            "{SHEET}第{row}行的数量或单位无效：「{raw} {unit}」"
        ))),
    }
}

fn numeric(qty: &Quantity) -> Option<f64> {
    match qty {
        Quantity::Count { value } => Some(f64::from(*value)),
        Quantity::Measured { value, .. } => Some(*value),
        Quantity::AsNeeded => None,
    }
}

/// 描述中的图号一般紧跟第一个反斜线；尺寸、表面处理和材质不能填作图号。
fn drawing_segment(description: &str) -> Option<String> {
    description.split('\\').skip(1).find_map(|segment| {
        let mut words = segment.split_whitespace();
        let token = words.next()?;
        if !token
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_'))
            || token.bytes().filter(u8::is_ascii_digit).count() < 4
            || !token.bytes().any(|b| b.is_ascii_alphabetic())
            || (!token.contains(['.', '-', '_'])
                && words.any(|word| word.bytes().any(|b| b.is_ascii_digit())))
        {
            return None;
        }
        Some(token.to_owned())
    })
}

fn linked_totals(lines: &mut [BomLine]) -> Result<(), IngestError> {
    let mut index = HashMap::new();
    let keys: Vec<_> = lines
        .iter()
        .map(|line| sequence_key(&line.sequence))
        .collect();
    for (i, key) in keys.iter().enumerate() {
        if let Some(previous) = index.insert(key.as_str(), i) {
            return Err(IngestError::Invalid(format!(
                "{SHEET}第{}、{}行的层级序号重复：{}",
                lines[previous].row, lines[i].row, lines[i].sequence
            )));
        }
    }
    let mut order: Vec<_> = (0..lines.len()).collect();
    order.sort_by_key(|&i| keys[i].matches('.').count());
    for i in order {
        let Some((parent_key, _)) = keys[i].rsplit_once('.') else {
            lines[i].qty_product = lines[i].quantity.clone();
            continue;
        };
        let Some(&parent) = index.get(parent_key) else {
            return Err(IngestError::Invalid(format!(
                "{SHEET}第{}行的层级序号「{}」找不到父序号「{parent_key}」",
                lines[i].row, lines[i].sequence
            )));
        };
        lines[i].parent_sequence = Some(lines[parent].sequence.clone());
        let Some(parent_factor) = lines[parent].qty_product.as_ref().and_then(numeric) else {
            continue;
        };
        let line = &mut lines[i];
        line.qty_product = match &line.quantity {
            Some(Quantity::AsNeeded) => Some(Quantity::AsNeeded),
            Some(qty) => numeric(qty).map(|qty| from_numeric(qty * parent_factor, &line.unit)),
            None => None,
        };
        if line
            .qty_product
            .as_ref()
            .and_then(numeric)
            .is_some_and(|qty| !qty.is_finite())
        {
            return Err(IngestError::Invalid(format!(
                "{SHEET}第{}行的整机用量超出可表示范围",
                line.row
            )));
        }
    }
    Ok(())
}

fn parse_bom(rows: &[Row]) -> Result<Vec<BomLine>, IngestError> {
    let (header, cols) = rows
        .iter()
        .enumerate()
        .find_map(|(index, (_, row))| Some((index, Columns::read(row)?)))
        .ok_or_else(|| {
            IngestError::Invalid(format!("{SHEET}找不到序号、料号、物料描述、数量和单位表头"))
        })?;
    let mut lines = Vec::new();
    // 表尾备注写在序号列、料号描述数量单位都空，第一条这样的行是表尾，之后不能再有物料。
    let mut table_end = None;
    for (number, row) in &rows[header + 1..] {
        let sequence = cell(row, Some(cols.sequence));
        let part = cell(row, Some(cols.part));
        if sequence.is_empty() && part.is_empty() {
            continue;
        }
        let description = cell(row, Some(cols.description));
        let qty_text = cell(row, Some(cols.qty));
        let unit_text = cell(row, Some(cols.unit));
        if !sequence.is_ascii()
            && [part, description, qty_text, unit_text]
                .iter()
                .all(|v| v.is_empty())
        {
            table_end.get_or_insert(*number);
            continue;
        }
        if let Some(end) = table_end {
            return Err(IngestError::Invalid(format!(
                "{SHEET}第{end}行的备注之后还有物料（第{number}行），请核对原件"
            )));
        }
        if sequence.is_empty() || part.is_empty() || description.is_empty() {
            return Err(IngestError::Invalid(format!(
                "{SHEET}第{number}行缺少主体物料的序号、料号或描述"
            )));
        }
        let unit = canonical_unit(cell(row, Some(cols.unit)));
        let quantity = amount(cell(row, Some(cols.qty)), &unit, *number)?;
        let (name, specification) = description
            .split_once('\\')
            .map_or((description, None), |(name, spec)| {
                (name.trim(), nonempty(spec.trim()))
            });
        lines.push(BomLine {
            row: *number,
            sequence: part_no(sequence),
            parent_sequence: None,
            part_no: part_no(part),
            drawing_no: nonempty(cell(row, cols.drawing)).or_else(|| drawing_segment(description)),
            name: name.to_owned(),
            specification,
            quantity,
            unit,
            position: nonempty(cell(row, cols.position)),
            key_material: matches!(cell(row, cols.key), "★" | "是"),
            qty_product: None,
            source: Source {
                kind: SourceKind::Bom,
                reference: format!("第{number}行"),
                note: None,
            },
        });
    }
    if lines.is_empty() {
        return Err(IngestError::Invalid(format!("{SHEET}没有主体物料")));
    }
    linked_totals(&mut lines)?;
    Ok(lines)
}

/// 只打开生产物料清单工作表；不读取修订页、PCBA 或调试表。
pub fn read_bom(path: &Path) -> Result<Vec<BomLine>, IngestError> {
    let range = workbook(path)?
        .worksheet_range(SHEET)
        .map_err(|source| workbook_error(path, source))?;
    parse_bom(&sheet_rows(&range))
}
