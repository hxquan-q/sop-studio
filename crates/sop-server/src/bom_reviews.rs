//! 生产 BOM 逐行复核：工程师看判定、确认或否认候选、撤回。只供界面调用，没有对应的 Agent 工具。

use axum::Json;
use axum::extract::{Path, State};
use sop_model::{Actor, BomReviewReport, BomReviewRequest};

use crate::routes::{ApiResult, AppState, with_store};

/// `GET /api/projects/{id}/bom-reviews`。没有导入 BOM 或 STEP 时返回 404。
pub(crate) async fn list(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> ApiResult<Json<BomReviewReport>> {
    with_store(&state, move |s| s.bom_review_report(&id))
        .await
        .map(Json)
}

/// `POST /api/projects/{id}/bom-reviews/{row}`：记下裁定，返回新的复核表。
pub(crate) async fn decide(
    State(state): State<AppState>,
    Path((id, row)): Path<(String, u32)>,
    Json(body): Json<BomReviewRequest>,
) -> ApiResult<Json<BomReviewReport>> {
    let by = Actor::Engineer {
        name: Some(body.by.clone()),
    };
    with_store(&state, move |s| s.review_bom_line(&id, row, &by, &body))
        .await
        .map(Json)
}
