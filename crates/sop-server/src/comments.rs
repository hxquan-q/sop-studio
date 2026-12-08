//! 工序页评论：工程师钉评论、回复、标为已解决或重新打开。只供界面调用；
//! Agent 经 MCP 只能查和回复。

use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use serde::Deserialize;
use sop_model::{Actor, Comment, CommentReply, CommentState, NewComment};

use crate::api::ByRequest;
use crate::error::ApiError;
use crate::routes::{ApiResult, AppState, with_store};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct CommentQuery {
    page_id: Option<String>,
    state: Option<CommentState>,
}

/// `GET /api/projects/{id}/comments?pageId=&state=`。
pub(crate) async fn list(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(query): Query<CommentQuery>,
) -> ApiResult<Json<Vec<Comment>>> {
    with_store(&state, move |s| {
        s.comments(&id, query.page_id.as_deref(), query.state)
    })
    .await
    .map(Json)
}

/// `POST /api/projects/{id}/comments`。
pub(crate) async fn add(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<NewComment>,
) -> ApiResult<(StatusCode, Json<Comment>)> {
    let comment = with_store(&state, move |s| s.add_comment(&id, body)).await?;
    Ok((StatusCode::CREATED, Json(comment)))
}

/// `POST /api/projects/{id}/comments/{cid}/replies`。
pub(crate) async fn reply(
    State(state): State<AppState>,
    Path((id, cid)): Path<(String, String)>,
    Json(body): Json<CommentReply>,
) -> ApiResult<Json<Comment>> {
    let name = body.by.trim().to_owned();
    if name.is_empty() {
        return Err(ApiError::bad_request("请填写回复人姓名"));
    }
    let by = Actor::Engineer { name: Some(name) };
    with_store(&state, move |s| {
        s.reply_comment(&id, &cid, &by, None, &body.text, Vec::new())
    })
    .await
    .map(Json)
}

/// `POST /api/projects/{id}/comments/{cid}/resolve`。
pub(crate) async fn resolve(
    State(state): State<AppState>,
    Path((id, cid)): Path<(String, String)>,
    Json(body): Json<ByRequest>,
) -> ApiResult<Json<Comment>> {
    with_store(&state, move |s| s.resolve_comment(&id, &cid, &body.by))
        .await
        .map(Json)
}

/// `POST /api/projects/{id}/comments/{cid}/reopen`。
pub(crate) async fn reopen(
    State(state): State<AppState>,
    Path((id, cid)): Path<(String, String)>,
    Json(body): Json<ByRequest>,
) -> ApiResult<Json<Comment>> {
    with_store(&state, move |s| s.reopen_comment(&id, &cid, &body.by))
        .await
        .map(Json)
}
