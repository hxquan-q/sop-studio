//! 只读取确定工序身份的路线列，不把原件中的作业答案当成导入数据。

use std::{collections::HashSet, path::Path};

use calamine::Reader;
use serde::{Deserialize, Serialize};
use sop_model::{
    FieldRef, Finding, Operation, OperationKind, Severity, Source, SourceKind, WorkState,
};
use ts_rs::TS;

use crate::{
    IngestError,
    table::{Row, cell, column, is_workbook, sheet_rows, workbook, workbook_error},
};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct RouteDraft {
    pub operations: Vec<Operation>,
    pub findings: Vec<Finding>,
}

struct Columns {
    code: usize,
    name: usize,
    key: Option<usize>,
    kind: Option<usize>,
    no_new: Option<usize>,
}

impl Columns {
    fn read(row: &[String]) -> Option<Self> {
        Some(Self {
            code: column(row, &["工序号", "工序编号"])?,
            name: column(row, &["工序名称"])?,
            key: column(row, &["关键工序", "关键工位"]),
            kind: column(row, &["工序类别", "工序类型"]),
            no_new: column(row, &["无新增投料", "不新增投料"]),
        })
    }
}

fn boolean(raw: &str, label: &str, row: u32) -> Result<bool, IngestError> {
    match raw {
        "" | "否" | "0" | "false" => Ok(false),
        "是" | "1" | "true" | "★" => Ok(true),
        _ => Err(IngestError::Invalid(format!(
            "工艺路线第{row}行的「{label}」应填是或否，实际为「{raw}」"
        ))),
    }
}

fn operation_kind(raw: &str) -> Option<OperationKind> {
    Some(match raw {
        "预制" => OperationKind::Prefabrication,
        "装配" => OperationKind::Assembly,
        "检验" => OperationKind::Inspection,
        "调试" | "测试" | "调试与测试" => OperationKind::Testing,
        "包装" => OperationKind::Packing,
        "维修" | "返工" | "维修与返工" => OperationKind::Repair,
        "其他" => OperationKind::Other,
        _ => return None,
    })
}

fn parse_rows(rows: &[Row], label: &str) -> Result<Option<RouteDraft>, IngestError> {
    let Some((header, cols)) = rows
        .iter()
        .enumerate()
        .find_map(|(index, (_, row))| Some((index, Columns::read(row)?)))
    else {
        return Ok(None);
    };

    let mut operations = Vec::new();
    let mut findings = Vec::new();
    let mut seen = HashSet::new();
    for (number, row) in &rows[header + 1..] {
        let code = cell(row, Some(cols.code));
        let name = cell(row, Some(cols.name));
        if code.is_empty() && name.is_empty() {
            continue;
        }
        if code.is_empty() || name.is_empty() {
            return Err(IngestError::Invalid(format!(
                "工艺路线第{number}行缺少工序号或工序名称"
            )));
        }
        if !seen.insert(code) {
            return Err(IngestError::Invalid(format!(
                "工艺路线第{number}行的工序号「{code}」重复"
            )));
        }

        let key_station = boolean(cell(row, cols.key), "关键工序", *number)?;
        let no_new_material = boolean(cell(row, cols.no_new), "无新增投料", *number)?;
        let raw_kind = cell(row, cols.kind);
        let kind = operation_kind(raw_kind);
        let mut open = Vec::new();
        let finding = |suffix, message| Finding {
            id: format!("operation:{code}:{suffix}"),
            severity: Severity::Review,
            page_id: None,
            target: FieldRef::Operation {
                operation_id: code.to_owned(),
            },
            message,
            expected: None,
            actual: None,
            sources: vec![Source {
                kind: SourceKind::Routing,
                reference: format!("{label}第{number}行"),
                note: None,
            }],
        };
        if kind.is_none() {
            let message = if raw_kind.is_empty() {
                format!("工序 {code} 未提供类别，请确认工序类别")
            } else {
                format!("工序 {code} 的类别「{raw_kind}」未识别，请确认工序类别")
            };
            open.push(finding("kind", message));
        }
        if !no_new_material {
            open.push(finding(
                "materials",
                format!("工序 {code} 尚未分料，请确认用料或标记无新增投料"),
            ));
        }
        findings.extend(open.iter().cloned());
        operations.push(Operation {
            id: code.to_owned(),
            code: code.to_owned(),
            name: name.to_owned(),
            kind: kind.unwrap_or(OperationKind::Other),
            key_station,
            no_new_material,
            state: if open.is_empty() {
                WorkState::Draft
            } else {
                WorkState::NeedsConfirmation { findings: open }
            },
        });
    }
    if operations.is_empty() {
        return Err(IngestError::Invalid("工艺路线有表头但没有工序".into()));
    }
    Ok(Some(RouteDraft {
        operations,
        findings,
    }))
}

fn csv_reader() -> csv::ReaderBuilder {
    let mut builder = csv::ReaderBuilder::new();
    builder.has_headers(false).flexible(true);
    builder
}

/// `path` 用在出错说明里。
fn read_csv<R: std::io::Read>(
    mut reader: csv::Reader<R>,
    path: &str,
) -> Result<Option<RouteDraft>, IngestError> {
    let fault = |source| IngestError::Csv {
        path: path.to_owned(),
        source,
    };
    let mut rows = Vec::new();
    let mut record = csv::StringRecord::new();
    while reader.read_record(&mut record).map_err(fault)? {
        let number = record
            .position()
            .and_then(|p| u32::try_from(p.line()).ok())
            .ok_or_else(|| IngestError::Invalid("工艺路线 CSV 行号超出范围".into()))?;
        rows.push((number, record.iter().map(str::to_owned).collect()));
    }
    parse_rows(&rows, "")
}

/// 读取 xls、xlsx 或 UTF-8 CSV，按列名查找路线表。格式按文件头判断，不看扩展名。
pub fn read_route(path: &Path) -> Result<RouteDraft, IngestError> {
    read_route_file(path, true)
}

/// 文件夹自动识别成品 SOP 时，它的「目录」表不能直接充当独立路线。
pub fn recognize_route(path: &Path) -> bool {
    read_route_file(path, false).is_ok()
}

fn read_route_file(path: &Path, include_directory: bool) -> Result<RouteDraft, IngestError> {
    let draft = if !is_workbook(path)? {
        let label = path.display().to_string();
        let reader = csv_reader()
            .from_path(path)
            .map_err(|source| IngestError::Csv {
                path: label.clone(),
                source,
            })?;
        read_csv(reader, &label)?
    } else {
        let mut book = workbook(path)?;
        let mut draft = None;
        for sheet in book.sheet_names() {
            if !include_directory && crate::reference_directory::directory_sheet(&sheet) {
                continue;
            }
            let range = book
                .worksheet_range(&sheet)
                .map_err(|source| workbook_error(path, source))?;
            if let Some(parsed) = parse_rows(&sheet_rows(&range), &format!("{sheet}！"))? {
                if draft.is_some() {
                    return Err(IngestError::Invalid(
                        "工作簿内有多张工艺路线表，请只保留一张".into(),
                    ));
                }
                draft = Some(parsed);
            }
        }
        draft
    };
    found(draft)
}

/// 把一段内容（如文件开头）当 UTF-8 CSV 查找路线表，用来按内容认出路线文件。
pub fn read_route_csv(bytes: &[u8]) -> Result<RouteDraft, IngestError> {
    found(read_csv(csv_reader().from_reader(bytes), "（内容）")?)
}

fn found(draft: Option<RouteDraft>) -> Result<RouteDraft, IngestError> {
    draft.ok_or_else(|| IngestError::Invalid("找不到工艺路线表头：工序号、工序名称".into()))
}
