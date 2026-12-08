//! 文件夹项目：打开文件夹、读文件夹状态、往文件夹里放文件、指认文件用处、显式重试导入、
//! 改项目信息。读文件夹状态时，没导入的项目资料齐了、又没有进行中的导入，就排上导入；
//! 同一组原件导入失败后不再自动重试。

use std::sync::{Arc, PoisonError};

use axum::Json;
use axum::extract::{Multipart, Path, State};
use axum::http::StatusCode;
use sop_ingest::ProjectMeta;
use sop_model::{
    Actor, FolderImport, FolderState, OmitReference, OpenFolder, Project, ProjectPatch,
    ReferenceReview, RoleAssignment,
};
use sop_store::{FolderScan, ImportPlan, Incoming, ScanOutcome, place_files, scan_folder};

use crate::chat_api::attachment_name;
use crate::error::ApiError;
use crate::imports::{
    self, ImportInputs, ImportState, SourceSelection, Upload, bad_form, job_number,
};
use crate::mcp;
use crate::routes::{ApiResult, AppState, with_store};
use crate::runtime::JobWatch;

/// 读文件夹状态时，资料齐了、还没导入的项目要不要排上导入。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Trigger {
    /// 只报现状。
    Never,
    /// 这组原件上次没有失败时排上。
    Auto,
    /// 工程师显式要求：不看上次失败，已导入或资料不齐时报冲突。
    Explicit,
}

/// `POST /api/folders/open`：打开文件夹项目，没有就新建。
pub(crate) async fn open(
    State(state): State<AppState>,
    Json(body): Json<OpenFolder>,
) -> ApiResult<Json<Project>> {
    with_store(&state, move |s| s.open_folder(&body.path))
        .await
        .map(Json)
}

/// `GET /api/projects/{id}/folder`。
pub(crate) async fn folder(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> ApiResult<Json<FolderState>> {
    folder_state(&state, &id, Trigger::Auto).await.map(Json)
}

/// `POST /api/projects/{id}/folder/import`：不看上次失败，再导入一次。
pub(crate) async fn import(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> ApiResult<Json<FolderState>> {
    folder_state(&state, &id, Trigger::Explicit).await.map(Json)
}

/// `GET /api/projects/{id}/folder/reference-review`：只向本机工程师送出来源声明。
pub(crate) async fn reference_review(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> ApiResult<Json<ReferenceReview>> {
    imports::reference_review(&state, &id)
        .map(Json)
        .ok_or_else(|| ApiError::not_found("没有待核对的参考工作簿"))
}

/// `POST /api/projects/{id}/folder/reference-review`：排除明确核对过的参考文件，另起导入。
pub(crate) async fn omit_reference(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(approval): Json<OmitReference>,
) -> ApiResult<Json<FolderState>> {
    let review = imports::reference_review(&state, &id)
        .filter(|review| {
            review.job_id == approval.job_id
                && review.review_id == approval.review_id
                && review.assessment.bom.sha256 == approval.bom_sha256
                && review.assessment.reference.sha256 == approval.reference_sha256
        })
        .ok_or_else(reference_changed)?;
    folder_state_with_review(&state, &id, Trigger::Explicit, Some(review))
        .await
        .map(Json)
}

fn reference_changed() -> ApiError {
    ApiError::new(StatusCode::CONFLICT, imports::STALE_REFERENCE_REVIEW)
}

/// `PUT /api/projects/{id}/folder/roles`。
pub(crate) async fn roles(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<RoleAssignment>,
) -> ApiResult<Json<FolderState>> {
    if body.role.is_some() {
        require_listed(&state, &id, &body.path).await?;
    }
    let pid = id.clone();
    with_store(&state, move |s| {
        s.assign_file_role(&pid, &Actor::Engineer { name: None }, &body.path, body.role)
    })
    .await?;
    folder_state(&state, &id, Trigger::Auto).await.map(Json)
}

/// 指认前核对路径是扫描列出的写法；列目录不占用存储。
pub(crate) async fn require_listed(state: &AppState, id: &str, path: &str) -> ApiResult<()> {
    let pid = id.to_owned();
    let folder = with_store(state, move |s| s.project_folder(&pid)).await?;
    let path = path.to_owned();
    tokio::task::spawn_blocking(move || sop_store::require_listed(&folder, &path))
        .await
        .map_err(|e| ApiError::internal(format!("请求处理中断：{e}")))?
        .map_err(ApiError::from)
}

/// `PATCH /api/projects/{id}`。
pub(crate) async fn update(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(patch): Json<ProjectPatch>,
) -> ApiResult<Json<Project>> {
    with_store(&state, move |s| {
        s.update_project_meta(&id, None, &Actor::Engineer { name: None }, patch)
    })
    .await
    .map(Json)
}

/// `POST /api/projects/{id}/folder/files`：表单里一个或多个 `file`，可选 `dir`（相对项目文件夹的
/// 子文件夹）。先收到项目文件夹里的暂存目录，都没有冲突才放到位。
pub(crate) async fn upload(
    State(state): State<AppState>,
    Path(id): Path<String>,
    mut multipart: Multipart,
) -> ApiResult<Json<FolderState>> {
    let pid = id.clone();
    let folder = with_store(&state, move |s| s.project_folder(&pid)).await?;
    if !folder.is_dir() {
        return Err(ApiError::not_found(format!(
            "项目文件夹 {} 不在原位置",
            folder.display()
        )));
    }
    let staging = tempfile::Builder::new()
        .prefix(".upload-")
        .tempdir_in(&folder)
        .map_err(|e| ApiError::internal(format!("建暂存目录失败：{e}")))?;
    let mut dir = String::new();
    let mut received = Vec::new();
    while let Some(mut field) = multipart.next_field().await.map_err(bad_form)? {
        let name = field.name().unwrap_or_default().to_owned();
        match name.as_str() {
            "dir" => dir = field.text().await.map_err(bad_form)?,
            "file" => {
                let file_name = field
                    .file_name()
                    .and_then(attachment_name)
                    .ok_or_else(|| ApiError::bad_request("文件没有可用的文件名"))?;
                let path = staging.path().join(received.len().to_string());
                imports::write_field(&mut field, &path, "文件").await?;
                received.push((file_name, path));
            }
            other => {
                return Err(ApiError::bad_request(format!(
                    "不认识的表单字段「{other}」"
                )));
            }
        }
    }
    if received.is_empty() {
        return Err(ApiError::bad_request("没有收到文件"));
    }
    let dir = dir.trim().trim_matches('/').to_owned();
    let incoming: Vec<Incoming> = received
        .into_iter()
        .map(|(name, path)| Incoming {
            rel: if dir.is_empty() {
                name
            } else {
                format!("{dir}/{name}")
            },
            path,
        })
        .collect();
    tokio::task::spawn_blocking(move || {
        let placed = place_files(&folder, &incoming, true);
        drop(staging);
        placed
    })
    .await
    .map_err(|e| ApiError::internal(format!("请求处理中断：{e}")))??;
    folder_state(&state, &id, Trigger::Auto).await.map(Json)
}

/// 项目文件夹的现状，按 `trigger` 排上导入。
pub(crate) async fn folder_state(
    state: &AppState,
    id: &str,
    trigger: Trigger,
) -> ApiResult<FolderState> {
    folder_state_with_review(state, id, trigger, None).await
}

async fn folder_state_with_review(
    state: &AppState,
    id: &str,
    trigger: Trigger,
    review: Option<ReferenceReview>,
) -> ApiResult<FolderState> {
    let explicit = trigger == Trigger::Explicit;
    // 导入可能恰好在取快照和排作业之间完成，这时重读一次。
    for _ in 0..2 {
        let pid = id.to_owned();
        let snapshot = with_store(state, move |s| s.folder_snapshot(&pid)).await?;
        let project = snapshot.project.clone();
        let selection = SourceSelection::from_snapshot(&snapshot);
        let cache = Arc::clone(&state.folders);
        let FolderScan {
            files,
            truncated,
            missing,
            outcome,
        } = tokio::task::spawn_blocking(move || scan_folder(&snapshot, &cache))
            .await
            .map_err(|e| ApiError::internal(format!("请求处理中断：{e}")))??;
        let import = match outcome {
            ScanOutcome::Settled(FolderImport::Imported { .. }) if explicit => {
                return Err(ApiError::new(
                    StatusCode::CONFLICT,
                    format!("项目 {id} 已导入过资料"),
                ));
            }
            ScanOutcome::Settled(waiting @ FolderImport::Waiting { .. }) => {
                match running(state, id) {
                    Some(running) => running,
                    None if explicit => {
                        let reason = if truncated {
                            "项目文件夹没有列全，不能导入"
                        } else {
                            "资料还不齐，不能导入"
                        };
                        return Err(ApiError::new(StatusCode::CONFLICT, reason));
                    }
                    None => waiting,
                }
            }
            ScanOutcome::Settled(settled) => settled,
            ScanOutcome::Ready(plan) => {
                match auto_import(state, &project, selection, plan, trigger, review.clone()).await?
                {
                    Some(import) => import,
                    None => continue,
                }
            }
        };
        return Ok(FolderState {
            project_id: project.id,
            folder: project.folder.unwrap_or_default(),
            missing,
            files,
            truncated,
            output_dir: sop_store::OUTPUT_DIR.into(),
            import,
        });
    }
    Err(ApiError::internal("导入状态一直在变，请稍后再读"))
}

/// 这个项目进行中的导入。
fn running(state: &AppState, id: &str) -> Option<FolderImport> {
    let jobs = state.imports.lock().unwrap_or_else(PoisonError::into_inner);
    let entry = jobs
        .values()
        .find(|e| e.job.project_id == id && matches!(e.job.state, ImportState::Running { .. }))?;
    let view = entry.view();
    job_import(&view.id, &view.state)
}

/// 资料齐了：有进行中的导入就报它；这组原件上次失败且不是显式要求时报失败；`trigger` 允许时
/// 排上导入，结束时通知归到这个项目、正在进行一轮且能写的对话，不允许时报三项都空的等待。
/// 返回 `None` 表示导入刚完成，要重读。
async fn auto_import(
    state: &AppState,
    project: &Project,
    selection: SourceSelection,
    plan: ImportPlan,
    trigger: Trigger,
    review: Option<ReferenceReview>,
) -> ApiResult<Option<FolderImport>> {
    let explicit = trigger == Trigger::Explicit;
    {
        let jobs = state.imports.lock().unwrap_or_else(PoisonError::into_inner);
        let latest = jobs
            .values()
            .filter(|e| e.job.project_id == project.id)
            .max_by_key(|e| job_number(&e.job.id));
        if let Some(entry) = latest {
            let same = !explicit && entry.stamp == plan.stamp && entry.selection == selection;
            match &entry.job.state {
                ImportState::Running { .. } | ImportState::Done => {
                    if review.is_some() {
                        return Err(reference_changed());
                    }
                    let view = entry.view();
                    return Ok(job_import(&view.id, &view.state));
                }
                ImportState::Failed { .. } | ImportState::Cancelled if same => {
                    return Ok(job_import(&entry.job.id, &entry.job.state));
                }
                ImportState::Failed { .. } | ImportState::Cancelled => {}
            }
        }
    }
    if trigger == Trigger::Never {
        return Ok(Some(FolderImport::Waiting {
            missing: Vec::new(),
            duplicated: Vec::new(),
            ambiguous: Vec::new(),
        }));
    }
    let watches = watch_bound(state, &project.id).await?;
    let ImportPlan {
        route,
        bom,
        geometry,
        step,
        sop,
        stamp,
    } = plan;
    let geometry = Upload {
        name: geometry.rel,
        path: geometry.path,
    };
    let (step, assembly) = if step {
        (Some(geometry), None)
    } else {
        (None, Some(geometry))
    };
    let confirmed = review.is_some();
    let new = ImportInputs {
        meta: ProjectMeta {
            id: project.id.clone(),
            name: project.name.clone(),
            model: project.model.clone(),
            revision: project.revision.clone(),
        },
        route: Upload {
            name: route.rel,
            path: route.path,
        },
        bom: Upload {
            name: bom.rel,
            path: bom.path,
        },
        step,
        assembly,
        sop: sop.map(|file| Upload {
            name: file.rel,
            path: file.path,
        }),
        stamp,
        selection,
        omit_reference: review,
        retry_invalid_step_cache: explicit,
    };
    let pid = project.id.clone();
    let started = imports::start(state, new, move |_, outcome| {
        let note = match outcome {
            Ok(()) => format!("- 项目 {pid} 文件夹里的资料已导入，可用 project 查看。"),
            Err(reason) => format!("- 项目 {pid} 文件夹里的资料导入失败：{reason}"),
        };
        for watch in watches {
            watch.finish(note.clone());
        }
    })
    .await;
    match started {
        Ok(job) => Ok(job_import(&job.id, &job.state)),
        Err(e) if confirmed => Err(e),
        // 检查时可能已导入，或工程师刚改了绑定、用途：重读。
        Err(e) if e.status == StatusCode::CONFLICT => Ok(None),
        Err(e) => Ok(Some(FolderImport::Failed {
            reason: e.message,
            diagnostic: None,
        })),
    }
}

fn job_import(job_id: &str, state: &ImportState) -> Option<FolderImport> {
    match state {
        ImportState::Running { stage, progress } => Some(FolderImport::Running {
            job_id: job_id.to_owned(),
            stage: stage.clone(),
            progress: *progress,
        }),
        ImportState::Failed { reason, diagnostic } => Some(FolderImport::Failed {
            reason: reason.clone(),
            diagnostic: diagnostic.clone(),
        }),
        ImportState::Cancelled => Some(FolderImport::Failed {
            reason: "已手动取消".into(),
            diagnostic: None,
        }),
        ImportState::Done => None,
    }
}

/// 归到这个项目、正在进行一轮且能写的对话：这一轮等导入结束，结束后告诉主 Agent。问答模式和
/// 计划还没确认的轮次不等，免得只读的一轮被十几分钟的导入挂住。
async fn watch_bound(state: &AppState, pid: &str) -> ApiResult<Vec<JobWatch>> {
    let Some(chat) = state.chat.clone() else {
        return Ok(Vec::new());
    };
    let id = pid.to_owned();
    let turns = with_store(state, move |s| {
        let mut turns = Vec::new();
        for conversation in s.conversations()? {
            if conversation.project_id.as_deref() != Some(id.as_str()) {
                continue;
            }
            if let Some(turn) = s.turns(&conversation.id)?.pop()
                && turn.outcome.is_none()
                && mcp::main_may_write(s, &conversation.id)
            {
                turns.push((conversation.id, turn.id));
            }
        }
        Ok(turns)
    })
    .await?;
    turns
        .iter()
        .map(|(cid, turn_id)| chat.job_watch(state, cid, turn_id))
        .collect()
}
