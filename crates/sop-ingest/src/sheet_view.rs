//! 按工作表和行号读工作簿或 CSV 的原文，给 Agent 引用原件单元格。

use std::path::Path;

use calamine::Reader;

use crate::IngestError;
use crate::table::{is_workbook, sheet_rows, workbook, workbook_error};

/// CSV 没有工作表，用这个名字当唯一的一张表。
pub const CSV_SHEET: &str = "（内容）";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SheetSize {
    pub name: String,
    pub rows: usize,
}

/// 一行里的非空单元格：列字母和显示文字。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SheetRow {
    pub row: u32,
    pub cells: Vec<(String, String)>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SheetPage {
    pub sheets: Vec<SheetSize>,
    /// 读了哪张表；没给表名时为空，只列表名。
    pub sheet: Option<String>,
    /// 这张表从 `offset` 起的非空行。
    pub rows: Vec<SheetRow>,
    /// 这张表的非空行数。
    pub total: usize,
    /// 下一段第一行的行号；这一段已到表尾时为空。
    pub next_row: Option<u32>,
}

/// 工作簿按文件头认，CSV 按扩展名认；其余文件不当表格读。
pub fn is_table(path: &Path) -> Result<bool, IngestError> {
    Ok(is_workbook(path)?
        || path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("csv")))
}

/// 读 `path` 的工作表清单；给了 `sheet` 时再读这张表第 `offset` 个非空行起的 `limit` 行。
/// `path` 须是 [`is_table`] 认可的文件。
pub fn read_sheet(
    path: &Path,
    sheet: Option<&str>,
    offset: usize,
    limit: usize,
) -> Result<SheetPage, IngestError> {
    let mut tables: Vec<(String, Vec<SheetRow>)> = if is_workbook(path)? {
        let mut book = workbook(path)?;
        book.sheet_names()
            .into_iter()
            .map(|name| {
                let range = book
                    .worksheet_range(&name)
                    .map_err(|source| workbook_error(path, source))?;
                let first = range.start().map_or(0, |(_, col)| col as usize);
                Ok((name, non_empty(sheet_rows(&range), first)))
            })
            .collect::<Result<_, IngestError>>()?
    } else {
        vec![(CSV_SHEET.to_owned(), non_empty(csv_rows(path)?, 0))]
    };
    let sheets = tables
        .iter()
        .map(|(name, rows)| SheetSize {
            name: name.clone(),
            rows: rows.len(),
        })
        .collect();
    let Some(wanted) = sheet else {
        return Ok(SheetPage {
            sheets,
            sheet: None,
            rows: Vec::new(),
            total: 0,
            next_row: None,
        });
    };
    let names: Vec<&str> = tables.iter().map(|(name, _)| name.as_str()).collect();
    let index = pick_sheet(&names, wanted)
        .ok_or_else(|| IngestError::Invalid(format!("没有工作表「{wanted}」")))?;
    let (name, rows) = tables.swap_remove(index);
    Ok(SheetPage {
        sheets,
        total: rows.len(),
        next_row: rows.get(offset.saturating_add(limit)).map(|r| r.row),
        rows: rows.into_iter().skip(offset).take(limit).collect(),
        sheet: Some(name),
    })
}

/// 先按原名找；表名首尾常带空格，照抄时容易丢，去掉首尾空格后只对上一张表时也算。
fn pick_sheet(names: &[&str], wanted: &str) -> Option<usize> {
    names.iter().position(|name| *name == wanted).or_else(|| {
        let mut loose = (0..names.len()).filter(|&i| names[i].trim() == wanted.trim());
        match (loose.next(), loose.next()) {
            (Some(only), None) => Some(only),
            _ => None,
        }
    })
}

fn non_empty(rows: Vec<(u32, Vec<String>)>, first_column: usize) -> Vec<SheetRow> {
    rows.into_iter()
        .filter_map(|(row, values)| {
            let cells: Vec<(String, String)> = values
                .into_iter()
                .enumerate()
                .map(|(i, text)| (column_name(first_column + i), text.trim().to_owned()))
                .filter(|(_, text)| !text.is_empty())
                .collect();
            (!cells.is_empty()).then_some(SheetRow { row, cells })
        })
        .collect()
}

/// UTF-8 读不通时按 GB18030 解码，本地导出的中文 CSV 常是这种编码。
fn csv_rows(path: &Path) -> Result<Vec<(u32, Vec<String>)>, IngestError> {
    let shown = path.display().to_string();
    let bytes = std::fs::read(path).map_err(|source| IngestError::Io {
        path: shown.clone(),
        source,
    })?;
    let text = match std::str::from_utf8(&bytes) {
        Ok(text) => text.trim_start_matches('\u{feff}').to_owned(),
        Err(_) => encoding_rs::GB18030.decode(&bytes).0.into_owned(),
    };
    let mut reader = csv::ReaderBuilder::new()
        .has_headers(false)
        .flexible(true)
        .from_reader(text.as_bytes());
    // csv 给的记录位置落在被跳过的空行之前，行号也不数空行：越过空行后按前面的换行数算物理行。
    let bytes = text.as_bytes();
    let (mut seen, mut line) = (0usize, 1usize);
    let mut rows = Vec::new();
    for record in reader.records() {
        let record = record.map_err(|source| IngestError::Csv {
            path: shown.clone(),
            source,
        })?;
        let mut start = record
            .position()
            .and_then(|p| usize::try_from(p.byte()).ok())
            .ok_or_else(|| IngestError::Invalid(format!("{shown} 读不出行号")))?;
        while bytes.get(start).is_some_and(|b| matches!(b, b'\r' | b'\n')) {
            start += 1;
        }
        line += bytes[seen..start].iter().filter(|&&b| b == b'\n').count();
        seen = start;
        let row = u32::try_from(line)
            .map_err(|_| IngestError::Invalid(format!("{shown} 行数超出范围")))?;
        rows.push((row, record.iter().map(str::to_owned).collect()));
    }
    Ok(rows)
}

fn column_name(mut index: usize) -> String {
    let mut name = Vec::new();
    loop {
        name.push(char::from(b'A' + (index % 26) as u8));
        if index < 26 {
            break;
        }
        index = index / 26 - 1;
    }
    name.iter().rev().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn csv_rows_keep_physical_line_numbers() -> Result<(), Box<dyn std::error::Error>> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("t.csv");
        std::fs::write(&path, "a,b\n\n\"x\ny\",c\r\n\r\nd,e\n")?;
        let rows: Vec<u32> = csv_rows(&path)?.into_iter().map(|(row, _)| row).collect();
        assert_eq!(rows, [1, 3, 6]);
        Ok(())
    }

    #[test]
    fn sheet_names_match_exactly_first_then_by_a_unique_trimmed_name() {
        assert_eq!(pick_sheet(&["页 ", "页"], "页"), Some(1));
        assert_eq!(pick_sheet(&["页 ", "页"], "页 "), Some(0));
        assert_eq!(pick_sheet(&["表", "页 "], "页"), Some(1));
        assert_eq!(pick_sheet(&[" 页", "页 "], "页"), None);
        assert_eq!(pick_sheet(&["页 "], "表"), None);
    }

    #[test]
    fn column_names_follow_excel() {
        let names: Vec<String> = [0, 25, 26, 27, 701, 702].map(column_name).into();
        assert_eq!(names, ["A", "Z", "AA", "AB", "ZZ", "AAA"]);
    }
}
