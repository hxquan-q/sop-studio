//! 逐页与 Agent 对话。提问后在后台跑，界面轮询这一轮的结果；进行中的一轮可以取消。
//! 问答期间不占用存储，工程师可以继续编审。Agent 的单字段建议登记为待处理，
//! 配方草案只留在问答记录里，由工程师在编审面板核对后以本人名义保存。

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};

use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use serde::Deserialize;
use sop_agent::{AgentError, AgentTurnRequest, Answer, Reply};
use sop_store::{AgentTurn, Store, TurnStatus};
use tokio::sync::oneshot;

use crate::error::ApiError;
use crate::routes::{ApiResult, AppState, with_store};

/// 进行中的问答，按（项目，轮次）找到取消信号。
pub(crate) type Cancels = Arc<Mutex<HashMap<(String, String), oneshot::Sender<()>>>>;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct TurnsQuery {
    page_id: Option<String>,
}

/// `POST /api/projects/{id}/agent/turns`：登记问题并在后台提问。
pub(crate) async fn ask(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<AgentTurnRequest>,
) -> ApiResult<(StatusCode, Json<AgentTurn>)> {
    let config = state
        .agent
        .clone()
        .ok_or_else(|| ApiError::new(StatusCode::SERVICE_UNAVAILABLE, "Agent 未配置"))?;
    let store = Arc::clone(&state.store);
    let project_id = id.clone();
    let (turn, ctx) = tokio::task::spawn_blocking(move || {
        let guard = store
            .lock()
            .map_err(|_| ApiError::internal("存储在上一次请求中出错，请重启应用"))?;
        let ctx = sop_agent::context(&guard, &project_id, &body.page_id)?;
        let turn = guard.add_agent_turn(&project_id, &body.page_id, &body.question)?;
        Ok::<_, ApiError>((turn, ctx))
    })
    .await
    .map_err(|e| ApiError::internal(format!("请求处理中断：{e}")))??;

    let (cancel_tx, cancel_rx) = oneshot::channel();
    let key = (id.clone(), turn.id.clone());
    state
        .agent_cancels
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .insert(key.clone(), cancel_tx);
    let background = state.clone();
    let pending = turn.clone();
    tokio::spawn(async move {
        let answer = sop_agent::ask(&config, &ctx, &pending.question, cancel_rx).await;
        let recorded = with_store(&background, move |s| settle(s, &id, pending, answer)).await;
        background
            .agent_cancels
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&key);
        if let Err(e) = recorded {
            eprintln!("问答 {} 的结果未能记录：{}", key.1, e.message);
        }
    });
    Ok((StatusCode::ACCEPTED, Json(turn)))
}

/// 把 Agent 的答复记到这一轮上。单字段建议登记为待处理；配方草案按保存规则核对，
/// 问题随草案一起显示。
fn settle(
    store: &mut Store,
    id: &str,
    mut turn: AgentTurn,
    answer: Result<Answer, AgentError>,
) -> sop_store::Result<AgentTurn> {
    turn.status = match answer {
        Ok(answer) => {
            turn.reply = answer.text;
            turn.allowed = answer.allowed;
            turn.denied = answer.denied;
            match answer.reply {
                Ok(Reply::Proposal(draft)) => match store.add_proposal(id, draft) {
                    Ok(proposal) => TurnStatus::Proposal {
                        proposal_id: proposal.id,
                    },
                    Err(e) => TurnStatus::Failed {
                        message: format!("建议未能登记：{e}"),
                    },
                },
                Ok(Reply::Recipe(draft)) => {
                    let problem = store
                        .check_recipe(id, &turn.page_id, draft.clone())
                        .err()
                        .map(|e| e.to_string());
                    TurnStatus::RecipeDraft { draft, problem }
                }
                Ok(Reply::Declined(reason)) => TurnStatus::Declined { reason },
                Err(message) => TurnStatus::Failed { message },
            }
        }
        Err(AgentError::Cancelled) => TurnStatus::Cancelled,
        Err(e) => TurnStatus::Failed {
            message: e.to_string(),
        },
    };
    store.finish_agent_turn(id, turn)
}

/// `GET /api/projects/{id}/agent/turns[?pageId=]`：按提问先后列出问答。
pub(crate) async fn turns(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(query): Query<TurnsQuery>,
) -> ApiResult<Json<Vec<AgentTurn>>> {
    with_store(&state, move |s| {
        s.agent_turns(&id, query.page_id.as_deref())
    })
    .await
    .map(Json)
}

/// `GET /api/projects/{id}/agent/turns/{tid}`。
pub(crate) async fn turn(
    State(state): State<AppState>,
    Path((id, tid)): Path<(String, String)>,
) -> ApiResult<Json<AgentTurn>> {
    with_store(&state, move |s| s.agent_turn(&id, &tid))
        .await
        .map(Json)
}

/// `POST /api/projects/{id}/agent/turns/{tid}/cancel`：停止进行中的一轮。
/// Rebon 进程结束后这一轮记为已取消。
pub(crate) async fn cancel(
    State(state): State<AppState>,
    Path((id, tid)): Path<(String, String)>,
) -> ApiResult<(StatusCode, Json<AgentTurn>)> {
    let (project_id, turn_id) = (id.clone(), tid.clone());
    let turn = with_store(&state, move |s| s.agent_turn(&project_id, &turn_id)).await?;
    let sender = state
        .agent_cancels
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .remove(&(id, tid));
    match sender.map(|tx| tx.send(())) {
        Some(Ok(())) => Ok((StatusCode::ACCEPTED, Json(turn))),
        _ => Err(ApiError::new(
            StatusCode::CONFLICT,
            format!("第 {} 轮问答已结束", turn.id),
        )),
    }
}
