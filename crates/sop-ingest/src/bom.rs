//! 读取 BOM 工作簿：生产物料清单的主体列，以及调试物料单、PCBA 等其他物料表，保留层级、
//! 数量语义、原始行号和表头上方的料号、描述、版本标注。

use std::{
    collections::{HashMap, HashSet},
    io::{Cursor, Read, Seek},
    path::Path,
};

use calamine::{Data, Range, Reader, SheetType, SheetVisible, Sheets, open_workbook_auto_from_rs};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use sop_model::{Quantity, Source, SourceKind};
use ts_rs::TS;

use crate::{
    IngestError,
    obf::obf_str,
    table::{Row, cell, column, sheet_rows, workbook, workbook_error},
};

fn main_sheet() -> &'static str {
    obf_str!(0x11, "生产物料清单")
}

fn part_labels() -> [&'static str; 5] {
    [
        obf_str!(0x12, "SAP新物料编码"),
        obf_str!(0x13, "SAP物料编码"),
        obf_str!(0x14, "物料编码"),
        obf_str!(0x15, "物料编号"),
        obf_str!(0x16, "料号"),
    ]
}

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
    /// 备注列原文，如「借用」「生产自备」「尾箱使用」。
    pub remark: Option<String>,
    pub source: Source,
}

/// 物料表表头上方的一条标注，如「料号：…」「版    本:」及其右侧的值。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct BomField {
    /// 冒号前的标签，去掉空白；没有标签的独立文字为空。
    pub label: Option<String>,
    pub value: String,
    /// 值所在的单元格，如 `J3`。
    pub cell: String,
}

/// 生产物料清单之外的一张物料表，如调试物料单或 PCBA 子件清单。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct BomSheet {
    /// 工作表名。
    pub name: String,
    pub fields: Vec<BomField>,
    /// 生产物料清单里与本表表头料号相同的行，即本表展开的那一件（PCBA、调试辅料等）。
    pub parent_row: Option<u32>,
    /// 行来源写作「表名第 N 行」。数量按本表原文，未乘生产物料清单里对应行的用量。
    pub lines: Vec<BomLine>,
    /// 物料行读不通时的原因；此时 `lines` 为空，不影响生产物料清单的导入。
    pub error: Option<String>,
}

/// 一份 BOM 工作簿读出的全部物料表。
#[derive(Debug, Clone, PartialEq)]
pub struct BomBook {
    /// 生产物料清单的物料行，行来源写作「第 N 行」。
    pub lines: Vec<BomLine>,
    /// 生产物料清单表头上方的标注。
    pub fields: Vec<BomField>,
    /// 其余带物料表头的可见工作表，按工作簿顺序；不并入生产物料清单，也不参与实例匹配。
    /// 复审对账时表内顶层的行挂在 `parent_row` 那一行之下。
    pub sheets: Vec<BomSheet>,
}

struct Columns {
    sequence: usize,
    part: usize,
    description: usize,
    specification: Option<usize>,
    qty: usize,
    unit: usize,
    drawing: Option<usize>,
    position: Option<usize>,
    key: Option<usize>,
    remark: Option<usize>,
}

impl Columns {
    fn read(row: &[String]) -> Option<Self> {
        let part_keys = part_labels();
        Some(Self {
            sequence: column(row, &[obf_str!(0x21, "序号"), obf_str!(0x22, "层级序号")])?,
            part: column(row, &part_keys)?,
            description: column(
                row,
                &[
                    obf_str!(0x23, "物料描述(名称+规格)"),
                    obf_str!(0x24, "物料描述"),
                    obf_str!(0x25, "名称规格"),
                    obf_str!(0x26, "物料名称"),
                ],
            )?,
            specification: column(
                row,
                &[
                    obf_str!(0x27, "规格"),
                    obf_str!(0x28, "规格型号"),
                    obf_str!(0x29, "物料规格"),
                ],
            ),
            qty: column(row, &[obf_str!(0x2A, "数量")])?,
            unit: column(row, &[obf_str!(0x2B, "单位")])?,
            drawing: column(row, &[obf_str!(0x2C, "图号"), obf_str!(0x2D, "图纸编号")]),
            position: column(row, &[obf_str!(0x2E, "位号")]),
            key: column(row, &[obf_str!(0x2F, "关键物料")]),
            remark: column(row, &[obf_str!(0x30, "备注")]),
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

/// 只归并一件对应一个实体的单位；「套」「支」可能是一组零件或一管胶，保持原样。
const PIECE_UNITS: [&str; 9] = ["PC", "PCS", "EA", "件", "个", "只", "颗", "台", "块"];

fn canonical_unit(unit: &str) -> String {
    if PIECE_UNITS
        .iter()
        .any(|piece| unit.eq_ignore_ascii_case(piece))
    {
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

fn amount(sheet: &str, raw: &str, unit: &str, row: u32) -> Result<Option<Quantity>, IngestError> {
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
            "{sheet}第{row}行的数量或单位无效：「{raw} {unit}」"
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

// M10x20、2.5X100 一类规格也含字母和四位数字，不能因此升级为图号证据。
fn dimension_token(token: &str) -> bool {
    let token = token.strip_prefix(['M', 'm']).unwrap_or(token);
    token.contains(['x', 'X'])
        && token.split(['x', 'X']).all(|part| {
            let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
            part.split_once('.')
                .map_or_else(|| digits(part), |(a, b)| digits(a) && digits(b))
        })
}

fn is_drawing_token(token: &str, segment: &str) -> bool {
    token
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_'))
        && !dimension_token(token)
        && token.bytes().filter(u8::is_ascii_digit).count() >= 4
        && token.bytes().any(|b| b.is_ascii_alphabetic())
        && (token.contains(['.', '-', '_'])
            || !segment
                .split_whitespace()
                .skip(1)
                .any(|word| word.bytes().any(|b| b.is_ascii_digit())))
}

/// 描述中的图号一般紧跟第一个反斜线；尺寸、表面处理和材质不能填作图号。
fn drawing_segment(description: &str) -> Option<String> {
    description.split('\\').skip(1).find_map(|segment| {
        let token = segment.split_whitespace().next()?;
        is_drawing_token(token, segment).then(|| token.to_owned())
    })
}

/// 规格文字开头的图号，后面可以紧跟括号附注；中间提到的毛坯或借用图号不算本行图号。
pub(crate) fn leading_drawing(specification: &str) -> Option<&str> {
    let segment = specification.split('\\').next()?.trim_start();
    let end = segment
        .find(|c: char| !(c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_')))
        .unwrap_or(segment.len());
    let token = &segment[..end];
    is_drawing_token(token, segment).then_some(token)
}

fn linked_totals(sheet: &str, lines: &mut [BomLine]) -> Result<(), IngestError> {
    let mut index = HashMap::new();
    let keys: Vec<_> = lines
        .iter()
        .map(|line| sequence_key(&line.sequence))
        .collect();
    for (i, key) in keys.iter().enumerate() {
        if let Some(previous) = index.insert(key.as_str(), i) {
            return Err(IngestError::Invalid(format!(
                "{sheet}第{}、{}行的层级序号重复：{}",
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
                "{sheet}第{}行的层级序号「{}」找不到父序号「{parent_key}」",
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
                "{sheet}第{}行的整机用量超出可表示范围",
                line.row
            )));
        }
    }
    Ok(())
}

/// 表头上方各行的标注：标签和值可同格或分格。暂留空声明，以免把未填写的料号当无标签旧表。
fn header_fields(rows: &[Row], first_col: u32) -> Vec<BomField> {
    let mut fields = Vec::new();
    for (number, row) in rows {
        let mut pending: Option<BomField> = None;
        for (index, raw) in row.iter().enumerate() {
            let text = raw.trim();
            if text.is_empty() {
                continue;
            }
            let at = format!("{}{number}", col_letters(first_col + index as u32));
            let normalize =
                |label: &str| -> String { label.chars().filter(|c| !c.is_whitespace()).collect() };
            let labelled = text
                .split_once(['：', ':'])
                .map(|(label, value)| (normalize(label), value.trim()))
                .or_else(|| {
                    let label = normalize(text);
                    part_labels()
                        .contains(&label.as_str())
                        .then_some((label, ""))
                });
            if let Some((label, value)) = labelled {
                fields.extend(pending.take());
                let field = BomField {
                    label: Some(label),
                    value: value.to_owned(),
                    cell: at,
                };
                if value.is_empty() {
                    pending = Some(field);
                } else {
                    fields.push(field);
                }
            } else if let Some(mut field) = pending.take() {
                field.value = text.to_owned();
                field.cell = at;
                fields.push(field);
            } else {
                fields.push(BomField {
                    label: None,
                    value: text.to_owned(),
                    cell: at,
                });
            }
        }
        fields.extend(pending);
    }
    fields
}

/// 明示料号优先；只有无此字段的旧表可用未标注的唯一匹配。无法唯一绑定时，副表仍导入并独立对账。
fn secondary_parent(fields: &[BomField], main: &[BomLine]) -> Option<u32> {
    let mut explicit = fields
        .iter()
        .filter(|field| {
            field
                .label
                .as_deref()
                .is_some_and(|label| part_labels().contains(&label))
        })
        .peekable();
    let parts = if explicit.peek().is_some() {
        let mut values = explicit
            .filter(|field| !field.value.is_empty())
            .map(|field| part_no(&field.value));
        let part = values.next()?;
        if values.any(|other| other != part) {
            return None;
        }
        HashSet::from([part])
    } else {
        fields
            .iter()
            .filter(|field| field.label.is_none())
            .map(|field| part_no(&field.value))
            .collect()
    };
    let mut matches = main.iter().filter(|line| parts.contains(&line.part_no));
    let one = matches.next()?;
    matches.next().is_none().then_some(one.row)
}

/// 序号转列字母：0 → A，29 → AD。
fn col_letters(index: u32) -> String {
    let mut n = index + 1;
    let mut out = Vec::new();
    while n > 0 {
        let rem = (n - 1) % 26;
        out.push(char::from(b'A' + rem as u8));
        n = (n - 1) / 26;
    }
    out.iter().rev().collect()
}

/// 一张工作表里的物料表：表头上方的标注和物料行。没有物料表头时为 `None`。
/// `prefix` 写在行来源前，生产物料清单为空。
fn parse_sheet(
    sheet: &str,
    prefix: &str,
    range: &Range<Data>,
    main: Option<&[BomLine]>,
) -> Result<Option<BomSheet>, IngestError> {
    let rows = sheet_rows(range);
    let Some((header, cols)) = rows
        .iter()
        .enumerate()
        .find_map(|(index, (_, row))| Some((index, Columns::read(row)?)))
    else {
        return Ok(None);
    };
    let first_col = range.start().map_or(0, |(_, col)| col);
    let mut fields = header_fields(&rows[..header], first_col);
    let parent_row = main.and_then(|main| secondary_parent(&fields, main));
    fields.retain(|field| !field.value.is_empty());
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
                "{sheet}第{end}行的备注之后还有物料（第{number}行），请核对原件"
            )));
        }
        if sequence.is_empty() || part.is_empty() || description.is_empty() {
            return Err(IngestError::Invalid(format!(
                "{sheet}第{number}行缺少主体物料的序号、料号或描述"
            )));
        }
        let unit = canonical_unit(cell(row, Some(cols.unit)));
        let quantity = amount(sheet, cell(row, Some(cols.qty)), &unit, *number)?;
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
            specification: specification.or_else(|| nonempty(cell(row, cols.specification))),
            quantity,
            unit,
            position: nonempty(cell(row, cols.position)),
            key_material: matches!(cell(row, cols.key), "★" | "是"),
            qty_product: None,
            remark: nonempty(cell(row, cols.remark)),
            source: Source {
                kind: SourceKind::Bom,
                reference: format!("{prefix}第{number}行"),
                note: None,
            },
        });
    }
    linked_totals(sheet, &mut lines)?;
    Ok(Some(BomSheet {
        name: sheet.to_owned(),
        fields,
        parent_row,
        lines,
        error: None,
    }))
}

/// 读生产物料清单，再读其余带物料表头的可见工作表（调试物料单、PCBA 等）。
/// 封面、修订页没有物料表头，不读；其他物料表读不通只记在该表上。
pub fn read_bom(path: &Path) -> Result<BomBook, IngestError> {
    read_book(path, workbook(path)?)
}

/// 查看器从同一份内存快照解析物料行和计算原件摘要，避免两次打开读到不同版本。
pub fn read_bom_snapshot(path: &Path) -> Result<(BomBook, String), IngestError> {
    const LIMIT: u64 = 64 << 20;
    let mut bytes = Vec::new();
    std::fs::File::open(path)
        .and_then(|file| file.take(LIMIT + 1).read_to_end(&mut bytes))
        .map_err(|source| IngestError::Io {
            path: path.display().to_string(),
            source,
        })?;
    if bytes.len() as u64 > LIMIT {
        return Err(IngestError::Invalid(format!("{}超过 64 MB", main_sheet())));
    }
    let book = open_workbook_auto_from_rs(Cursor::new(bytes.as_slice()))
        .map_err(|source| workbook_error(path, source))?;
    let digest = Sha256::digest(&bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    Ok((read_book(path, book)?, digest))
}

fn read_book<RS: Read + Seek>(path: &Path, mut book: Sheets<RS>) -> Result<BomBook, IngestError> {
    let sheet = main_sheet();
    let main = book
        .worksheet_range(sheet)
        .map_err(|source| workbook_error(path, source))?;
    let BomSheet { fields, lines, .. } = parse_sheet(sheet, "", &main, None)?.ok_or_else(|| {
        IngestError::Invalid(format!("{sheet}找不到序号、料号、物料描述、数量和单位表头"))
    })?;
    if lines.is_empty() {
        return Err(IngestError::Invalid(format!("{sheet}没有主体物料")));
    }
    let names: Vec<String> = book
        .sheets_metadata()
        .iter()
        .filter(|sheet| {
            sheet.name != main_sheet()
                && sheet.typ == SheetType::WorkSheet
                && sheet.visible == SheetVisible::Visible
        })
        .map(|sheet| sheet.name.clone())
        .collect();
    let mut sheets = Vec::new();
    for name in names {
        let parsed = book
            .worksheet_range(&name)
            .map_err(|source| workbook_error(path, source))
            .and_then(|range| parse_sheet(&name, &name, &range, Some(&lines)));
        let sheet = match parsed {
            Ok(None) => continue,
            Ok(Some(sheet)) if sheet.lines.is_empty() => continue,
            Ok(Some(sheet)) => sheet,
            Err(error) => BomSheet {
                name,
                fields: Vec::new(),
                parent_row: None,
                lines: Vec::new(),
                error: Some(error.to_string()),
            },
        };
        sheets.push(sheet);
    }
    Ok(BomBook {
        lines,
        fields,
        sheets,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn piece_units_are_counted_and_the_rest_stay_measured() {
        for unit in ["PC", "pcs", "ea", "件", "个", "只", "颗", "台", "块"] {
            let quantity = from_numeric(4.0, &canonical_unit(unit));
            assert_eq!(quantity, Quantity::Count { value: 4 }, "{unit}");
        }
        for unit in ["支", "套", "卷", "瓶", "m"] {
            let quantity = from_numeric(4.0, &canonical_unit(unit));
            let measured = Quantity::Measured {
                value: 4.0,
                unit: unit.to_owned(),
            };
            assert_eq!(quantity, measured, "{unit}");
        }
    }
}
