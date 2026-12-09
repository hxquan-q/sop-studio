//! 从成品 SOP 新建版式，以及用成品 SOP 给已有版式换母版。只供工程师在界面调用，不向 Agent 暴露。

use axum::Json;
use axum::extract::{Multipart, Path, Query, State};
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use serde::Deserialize;
use sop_model::{
    CompanyLibrary, EditReferenceRole, LayoutCheck, LayoutDraft, LayoutDraftUpdate,
    ReferenceRoleCatalog, ReferenceRoleDecision, RegisterReferenceRole, SheetPreview,
    TemplateReplace, TemplateShapes, WorkbookRecognition,
};

use crate::api::ByRequest;
use crate::assets::XLSX;
use crate::error::ApiError;
use crate::imports::bad_form;
use crate::routes::{ApiResult, AppState, with_store};

/// 表单里唯一的 `file` 字段：文件名和字节。
async fn workbook(mut multipart: Multipart) -> ApiResult<(String, Vec<u8>)> {
    let mut found = None;
    while let Some(field) = multipart.next_field().await.map_err(bad_form)? {
        if field.name() != Some("file") {
            return Err(ApiError::bad_request("只接收一个工作簿文件"));
        }
        if found.is_some() {
            return Err(ApiError::bad_request("一次只能上传一个工作簿"));
        }
        let name = field.file_name().unwrap_or_default().to_owned();
        let bytes = field.bytes().await.map_err(bad_form)?.to_vec();
        found = Some((name, bytes));
    }
    found.ok_or_else(|| ApiError::bad_request("缺少工作簿文件"))
}

/// `POST /api/library/recognize`：逐张工作表判断像不像作业指导书、合哪个已有版式。
pub(crate) async fn recognize(
    State(state): State<AppState>,
    multipart: Multipart,
) -> ApiResult<Json<WorkbookRecognition>> {
    let (_, bytes) = workbook(multipart).await?;
    with_store(&state, move |s| s.recognize_workbook(&bytes))
        .await
        .map(Json)
}

/// `POST /api/library/drafts`：由上传的成品 SOP 建版式草稿。
pub(crate) async fn create(
    State(state): State<AppState>,
    multipart: Multipart,
) -> ApiResult<(StatusCode, Json<LayoutDraft>)> {
    let (name, bytes) = workbook(multipart).await?;
    let draft = with_store(&state, move |s| s.create_layout_draft(&name, &bytes)).await?;
    Ok((StatusCode::CREATED, Json(draft)))
}

/// `GET /api/library/drafts/{id}`。
pub(crate) async fn draft(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> ApiResult<Json<LayoutDraft>> {
    with_store(&state, move |s| s.layout_draft(&id))
        .await
        .map(Json)
}

/// `PUT /api/library/drafts/{id}`：保存工程师的指认。
pub(crate) async fn save(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(update): Json<LayoutDraftUpdate>,
) -> ApiResult<Json<LayoutDraft>> {
    with_store(&state, move |s| s.update_layout_draft(&id, update))
        .await
        .map(Json)
}

/// `GET /api/library/drafts/{id}/preview`：草稿所选工作表的网格、文字和形状。
pub(crate) async fn preview(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> ApiResult<Json<SheetPreview>> {
    with_store(&state, move |s| s.layout_draft_preview(&id))
        .await
        .map(Json)
}

/// 下载只读参考原件，保持包括目录、两种流程和图片在内的工作簿字节不变。
pub(crate) async fn reference_workbook(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> ApiResult<Response> {
    let bytes = with_store(&state, move |s| s.reference_workbook(&id)).await?;
    Ok((
        [
            (header::CONTENT_TYPE, XLSX),
            (
                header::CONTENT_DISPOSITION,
                "attachment; filename=\"reference.xlsx\"",
            ),
            (header::CACHE_CONTROL, "no-store"),
        ],
        bytes,
    )
        .into_response())
}

#[derive(Deserialize)]
pub(crate) struct ReferenceSheetQuery {
    sheet: String,
}

/// 预览原件中的一个表，不改变草稿正在编审的表。
pub(crate) async fn reference_sheet(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(query): Query<ReferenceSheetQuery>,
) -> ApiResult<Json<SheetPreview>> {
    with_store(&state, move |s| s.reference_sheet(&id, &query.sheet))
        .await
        .map(Json)
}

/// 精确列出本草稿参考原件的工作表用途，不写入工序或签审。
pub(crate) async fn reference_roles(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> ApiResult<Json<ReferenceRoleCatalog>> {
    with_store(&state, move |s| s.reference_role_catalog(&id))
        .await
        .map(Json)
}

pub(crate) async fn register_reference_role(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(input): Json<RegisterReferenceRole>,
) -> ApiResult<(StatusCode, Json<ReferenceRoleDecision>)> {
    let decision = with_store(&state, move |s| s.register_reference_role(&id, input)).await?;
    Ok((StatusCode::CREATED, Json(decision)))
}

pub(crate) async fn edit_reference_role(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(input): Json<EditReferenceRole>,
) -> ApiResult<Json<ReferenceRoleDecision>> {
    with_store(&state, move |s| s.edit_reference_role(&id, input))
        .await
        .map(Json)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ReferenceRoleHistoryQuery {
    sheet_index: u32,
}

pub(crate) async fn reference_role_history(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(query): Query<ReferenceRoleHistoryQuery>,
) -> ApiResult<Json<Vec<ReferenceRoleDecision>>> {
    with_store(&state, move |s| {
        s.reference_role_history(&id, query.sheet_index)
    })
    .await
    .map(Json)
}

/// `POST /api/library/drafts/{id}/check`：检查能否写入公司库，通过时附空白母版预览。
pub(crate) async fn check(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> ApiResult<Json<LayoutCheck>> {
    with_store(&state, move |s| s.check_layout_draft(&id))
        .await
        .map(Json)
}

/// `POST /api/library/drafts/{id}/commit`：写入公司库，记下写入的工程师。
pub(crate) async fn commit(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<ByRequest>,
) -> ApiResult<Json<CompanyLibrary>> {
    with_store(&state, move |s| s.commit_layout_draft(&id, &body.by))
        .await
        .map(Json)
}

#[derive(Deserialize)]
pub(crate) struct LayoutQuery {
    #[serde(rename = "layoutId")]
    layout_id: String,
}

/// `GET /api/library/drafts/{id}/template-shapes?layoutId=`：换母版前核对已有版式的勾选框。
pub(crate) async fn template_shapes(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(query): Query<LayoutQuery>,
) -> ApiResult<Json<TemplateShapes>> {
    with_store(&state, move |s| {
        s.draft_template_shapes(&id, &query.layout_id)
    })
    .await
    .map(Json)
}

/// `POST /api/library/drafts/{id}/replace-template`：用草稿原件给已有版式换母版。
pub(crate) async fn replace_template(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(replace): Json<TemplateReplace>,
) -> ApiResult<Json<CompanyLibrary>> {
    with_store(&state, move |s| {
        s.replace_template_from_draft(&id, &replace)
    })
    .await
    .map(Json)
}
