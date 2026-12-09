//! 统一表格的物理行号和列名查询。

use std::fs::File;
use std::io::Read;
use std::path::Path;

use calamine::{Data, Range, Sheets, open_workbook_auto};

use crate::IngestError;

pub(crate) type Row = (u32, Vec<String>);

/// 按文件头判断是不是工作簿：xlsx 等是 ZIP 包，xls 是 OLE 复合文档。
pub fn is_workbook(path: &Path) -> Result<bool, IngestError> {
    let io = |source| IngestError::Io {
        path: path.display().to_string(),
        source,
    };
    let mut head = Vec::with_capacity(8);
    File::open(path)
        .map_err(io)?
        .take(8)
        .read_to_end(&mut head)
        .map_err(io)?;
    Ok(head.starts_with(b"PK\x03\x04") || head.starts_with(b"\xd0\xcf\x11\xe0\xa1\xb1\x1a\xe1"))
}

pub(crate) fn workbook(
    path: &Path,
) -> Result<Sheets<std::io::BufReader<std::fs::File>>, IngestError> {
    open_workbook_auto(path).map_err(|source| workbook_error(path, source))
}

pub(crate) fn workbook_error(path: &Path, source: calamine::Error) -> IngestError {
    IngestError::Workbook {
        path: path.display().to_string(),
        source,
    }
}

pub(crate) fn sheet_rows(range: &Range<Data>) -> Vec<Row> {
    let start = range.start().map_or(0, |(row, _)| row);
    (start + 1..)
        .zip(range.rows().map(|row| {
            row.iter()
                .map(|cell| match cell {
                    Data::Empty => String::new(),
                    _ => cell.to_string(),
                })
                .collect()
        }))
        .collect()
}

pub(crate) fn cell(row: &[String], column: Option<usize>) -> &str {
    column
        .and_then(|index| row.get(index))
        .map_or("", |text| text.trim().trim_start_matches('\u{feff}').trim())
}

pub(crate) fn column(row: &[String], names: &[&str]) -> Option<usize> {
    row.iter().position(|value| {
        let key: String = value
            .trim_start_matches('\u{feff}')
            .chars()
            .filter(|c| !c.is_whitespace())
            .map(|c| match c {
                '（' => '(',
                '）' => ')',
                '＋' => '+',
                _ => c,
            })
            .collect();
        names.contains(&key.as_str())
    })
}
