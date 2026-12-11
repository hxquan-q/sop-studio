//! Agent 读项目文件夹里的表格原文、指认文件用处。

use super::*;
use sop_model::FileRole;

/// 每次最多给出的非空行数。
const ROWS: usize = 80;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ReadSheet {
    path: String,
    sheet: Option<String>,
    #[serde(default)]
    offset: usize,
}

pub(super) async fn read_sheet(state: &AppState, ctx: &Ctx, args: Value) -> ApiResult<Output> {
    let ReadSheet {
        path,
        sheet,
        offset,
    } = parse(args)?;
    let pid = ctx.project()?.to_owned();
    let root = with_store(state, move |s| s.project_folder(&pid)).await?;
    let shown = path.clone();
    let (digest, page) =
        tokio::task::spawn_blocking(move || snapshot(&root, &path, sheet.as_deref(), offset))
            .await
            .map_err(|e| ApiError::internal(e.to_string()))??;
    let rows: Vec<Value> = page
        .rows
        .iter()
        .map(|r| json!({"row": r.row, "cells": r.cells}))
        .collect();
    let next = (offset + rows.len() < page.total).then_some(offset + rows.len());
    let sheets: Vec<Value> = page
        .sheets
        .iter()
        .map(|s| json!({"name": s.name, "rows": s.rows}))
        .collect();
    Ok(Output::json(json!({
        "path": shown, "sha256": digest, "sheets": sheets, "sheet": page.sheet,
        "offset": offset, "total": page.total, "next": next, "rows": rows,
    })))
}

/// 先复制一份再读，摘要和内容出自同一份字节；保留扩展名，读表按扩展名选格式。
fn snapshot(
    root: &FsPath,
    path: &str,
    sheet: Option<&str>,
    offset: usize,
) -> sop_store::Result<(String, sop_ingest::SheetPage)> {
    sop_store::require_listed(root, path)?;
    let io = |source| StoreError::Io {
        path: path.into(),
        source,
    };
    let table = sop_ingest::is_table(&root.join(path))
        .map_err(|e| StoreError::Invalid(format!("「{path}」：{e}")))?;
    if !table {
        return Err(StoreError::Invalid(format!(
            "「{path}」不是工作簿或 CSV，read_sheet 只读表格"
        )));
    }
    let suffix = FsPath::new(path)
        .extension()
        .map(|e| format!(".{}", e.to_string_lossy()))
        .unwrap_or_default();
    let copy = tempfile::Builder::new()
        .suffix(&suffix)
        .tempfile()
        .map_err(io)?;
    std::fs::copy(root.join(path), copy.path()).map_err(io)?;
    let invalid = |e: sop_ingest::IngestError| {
        StoreError::Invalid(format!(
            "「{path}」：{}",
            e.to_string()
                .replace(&copy.path().display().to_string(), path)
        ))
    };
    let digest = sop_ingest::file_sha256(copy.path()).map_err(invalid)?;
    let page = sop_ingest::read_sheet(copy.path(), sheet, offset, ROWS).map_err(invalid)?;
    Ok((digest, page))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SetRole {
    path: String,
    role: Option<FileRole>,
}

pub(super) async fn set_file_role(state: &AppState, ctx: &Ctx, args: Value) -> ApiResult<Output> {
    let SetRole { path, role } = parse(args)?;
    ctx.may_write()?;
    let pid = ctx.project()?.to_owned();
    let change = folders::prepare_role(state, pid.clone(), path, role).await?;
    let open = ctx.clone();
    with_store(state, move |s| {
        open.still_open(s)?;
        change.apply(s, &open.actor)
    })
    .await?;
    let folder = folders::folder_state(state, &pid, Trigger::Auto).await?;
    Ok(Output::json(folder_json(&folder, 0)?))
}
