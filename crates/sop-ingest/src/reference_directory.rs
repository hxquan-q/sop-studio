use std::{collections::HashMap, path::Path};

use calamine::Reader;
use serde::Serialize;

use crate::{
    IngestError,
    table::{cell, column, sheet_rows, workbook, workbook_error},
};

pub const REFERENCE_ROUTE_DRAFT: &str = "参考目录路线草稿.csv";

#[derive(Debug, Serialize)]
pub struct DirectoryOperation {
    pub code: String,
    pub name: String,
    pub row: u32,
    pub block: usize,
}

pub struct ReferenceDirectory {
    pub sheet: String,
    pub operations: Vec<DirectoryOperation>,
}

pub(crate) fn directory_sheet(name: &str) -> bool {
    name.chars()
        .filter(|c| !c.is_whitespace())
        .collect::<String>()
        .ends_with("目录")
}

pub fn reference_directory(path: &Path) -> Result<ReferenceDirectory, IngestError> {
    let mut book = workbook(path)?;
    let sheets: Vec<_> = book
        .sheet_names()
        .into_iter()
        .filter(|s| directory_sheet(s))
        .collect();
    let [sheet] = sheets.as_slice() else {
        return Err(IngestError::Invalid(
            "需要一张名称为「目录」或以「目录」结尾的工作表，请核对参考文件".into(),
        ));
    };
    let range = book
        .worksheet_range(sheet)
        .map_err(|e| workbook_error(path, e))?;
    let rows = sheet_rows(&range);
    let (header, (_, labels)) = rows
        .iter()
        .enumerate()
        .find(|(_, (_, r))| {
            column(r, &["工序号", "工序编号"]).is_some() && column(r, &["工序名称"]).is_some()
        })
        .ok_or_else(|| IngestError::Invalid("目录缺少工序号、工序名称表头".into()))?;
    let mut pairs = Vec::new();
    let mut pending = None;
    for (i, label) in labels.iter().enumerate() {
        match label.split_whitespace().collect::<String>().as_str() {
            "工序号" | "工序编号" if pending.is_none() => pending = Some(i),
            "工序名称" if pending.is_some() => {
                pairs.extend(pending.take().map(|code| (code, i)))
            }
            "工序号" | "工序编号" | "工序名称" => {
                return Err(IngestError::Invalid(
                    "目录表头没有按工序号、工序名称成对排列".into(),
                ));
            }
            _ => {}
        }
    }
    if pending.is_some() {
        return Err(IngestError::Invalid("目录末列缺少对应工序名称".into()));
    }
    let mut operations = Vec::new();
    let mut seen = HashMap::new();
    for (block, (c, n)) in pairs.into_iter().enumerate() {
        // 目录下方常接备注和版本记录。工序号列写着备注、名称列为空的行是表尾，之后只许有非工序行。
        let mut table_end = None;
        for (row, values) in &rows[header + 1..] {
            let code = cell(values, Some(c));
            let name = cell(values, Some(n));
            if (code.is_empty() && name.is_empty())
                || name.contains("续页")
                || code.contains("续页")
            {
                continue;
            }
            if !code.is_ascii() && name.is_empty() {
                table_end.get_or_insert(*row);
                continue;
            }
            let valid = !code.is_empty()
                && !name.is_empty()
                && !code.starts_with('.')
                && code
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'));
            match table_end {
                Some(end) if valid => {
                    return Err(IngestError::Invalid(format!(
                        "目录第{end}行的备注之后还有工序（第{row}行第{}组），请核对原件",
                        block + 1
                    )));
                }
                Some(_) => continue,
                None if !valid => {
                    return Err(IngestError::Invalid(format!(
                        "目录第{row}行第{}组的工序号或名称无效，请核对原件",
                        block + 1
                    )));
                }
                None => {}
            }
            if let Some(prior) = seen.insert(code, name) {
                if prior == name {
                    continue;
                }
                return Err(IngestError::Invalid(format!(
                    "目录第{row}行工序号「{code}」对应多个名称"
                )));
            }
            operations.push(DirectoryOperation {
                code: code.into(),
                name: name.into(),
                row: *row,
                block: block + 1,
            });
        }
    }
    if operations.is_empty() {
        return Err(IngestError::Invalid("目录没有可用工序".into()));
    }
    Ok(ReferenceDirectory {
        sheet: sheet.clone(),
        operations,
    })
}

impl ReferenceDirectory {
    pub fn draft_csv(&self, source: &str, digest: &str) -> Result<Vec<u8>, IngestError> {
        let fault = |e: csv::Error| IngestError::Invalid(e.to_string());
        let mut writer = csv::Writer::from_writer(Vec::new());
        writer
            .write_record([
                "工序号",
                "工序名称",
                "参考原件",
                "SHA256",
                "目录表",
                "行",
                "列组",
            ])
            .map_err(fault)?;
        for op in &self.operations {
            writer
                .write_record([
                    &op.code,
                    &op.name,
                    source,
                    digest,
                    &self.sheet,
                    &op.row.to_string(),
                    &op.block.to_string(),
                ])
                .map_err(fault)?;
        }
        writer
            .into_inner()
            .map_err(|e| IngestError::Invalid(e.to_string()))
    }
}
