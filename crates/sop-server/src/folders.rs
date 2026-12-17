//! 文件夹项目：打开文件夹、读文件夹状态、往文件夹里放文件、指认文件用处、显式重试导入、
//! 改项目信息。读文件夹状态时，没导入的项目资料齐了、又没有进行中的导入，就排上导入；
//! 同一组原件导入失败后不再自动重试。

use std::path::Path as FsPath;
use std::sync::{Arc, PoisonError};

use axum::Json;
use axum::body::Body;
use axum::extract::{Multipart, Path, State};
use axum::http::HeaderValue;
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use sop_ingest::ProjectMeta;
use sop_model::{
    Actor, FileRole, FolderImport, FolderState, OmitReference, OpenFolder, Project, ProjectPatch,
    ReferenceReview, RoleAssignment,
};
use sop_store::{
    FolderScan, ImportPlan, Incoming, ScanOutcome, Store, StoreError, place_files, scan_folder,
};

use crate::chat_api::attachment_name;
use crate::error::ApiError;
use crate::imports::{self, ImportInputs, ImportState, SourceSelection, Upload, bad_form};
use crate::mcp;
use crate::routes::{ApiResult, AppState, SOURCE_LIMIT, percent_encode, with_store};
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
    folder_state_in(&state, &id, Trigger::Explicit, None, Some(review))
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
    let change = prepare_role(&state, id.clone(), body.path, body.role).await?;
    with_store(&state, move |store| {
        change.apply(store, &Actor::Engineer { name: None })
    })
    .await?;
    folder_state(&state, &id, Trigger::Auto).await.map(Json)
}

pub(crate) struct PreparedFileRole {
    project_id: String,
    folder: std::path::PathBuf,
    path: String,
    role: Option<(FileRole, String)>,
}

impl PreparedFileRole {
    pub(crate) fn apply(
        self,
        store: &mut sop_store::Store,
        actor: &Actor,
    ) -> sop_store::Result<()> {
        store.assign_checked_file_role(&self.project_id, actor, &self.folder, &self.path, self.role)
    }
}

/// 指认前在存储锁外核对路径及文件摘要。撤销不要求文件还在。
pub(crate) async fn prepare_role(
    state: &AppState,
    project_id: String,
    path: String,
    role: Option<FileRole>,
) -> ApiResult<PreparedFileRole> {
    let pid = project_id.clone();
    let folder = with_store(state, move |store| store.project_folder(&pid)).await?;
    let role = match role {
        Some(role) => {
            let (root, rel) = (folder.clone(), path.clone());
            let digest =
                tokio::task::spawn_blocking(move || sop_store::listed_file_sha256(&root, &rel))
                    .await
                    .map_err(|e| ApiError::internal(format!("请求处理中断：{e}")))??;
            Some((role, digest))
        }
        None => None,
    };
    Ok(PreparedFileRole {
        project_id,
        folder,
        path,
        role,
    })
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
    let pid = id.clone();
    let expected = folder.clone();
    // 请求体已经收完。目标校验和放置用同一把存储锁，期间另一窗口不能重绑。
    with_store(&state, move |store| {
        let _staging = staging;
        place_staged_files(store, &pid, &folder, &incoming)
    })
    .await?;
    folder_state_after_files(&state, &id, &expected)
        .await
        .map(Json)
}

/// 项目文件夹原件下载的大小上限，与上传到项目文件夹的上限一致。
const ORIGINAL_LIMIT: u64 = SOURCE_LIMIT as u64;

/// `GET /api/projects/{id}/folder/originals/{*path}`：以附件下载项目文件夹里本次扫描列出的原件。
/// 只读当前绑定的文件夹，不读项目归档；固定二进制流，不让浏览器把原件当成网页或其他内容打开。
pub(crate) async fn download_original(
    State(state): State<AppState>,
    Path((id, path)): Path<(String, String)>,
) -> ApiResult<Response> {
    let pid = id.clone();
    let folder = with_store(&state, move |s| s.project_folder(&pid)).await?;
    let rel = path.clone();
    let (file, len) =
        tokio::task::spawn_blocking(move || open_original(&folder, &rel, ORIGINAL_LIMIT))
            .await
            .map_err(|e| ApiError::internal(format!("请求处理中断：{e}")))??;
    let name = FsPath::new(&path)
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("original");
    let fallback: String = name
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
        .collect();
    let fallback = if fallback.is_empty() || fallback.starts_with('.') {
        "original".to_owned()
    } else {
        fallback
    };
    let disposition = HeaderValue::from_str(&format!(
        "attachment; filename=\"{fallback}\"; filename*=UTF-8''{}",
        percent_encode(name)
    ))
    .map_err(|_| ApiError::internal("无法设置下载名称"))?;
    let content_length = HeaderValue::from_str(&len.to_string())
        .map_err(|_| ApiError::internal("无法设置下载长度"))?;
    Ok((
        [
            (
                header::CONTENT_TYPE,
                HeaderValue::from_static("application/octet-stream"),
            ),
            (header::CONTENT_DISPOSITION, disposition),
            (
                header::X_CONTENT_TYPE_OPTIONS,
                HeaderValue::from_static("nosniff"),
            ),
            (header::CACHE_CONTROL, HeaderValue::from_static("no-store")),
            (header::CONTENT_LENGTH, content_length),
        ],
        original_body(file),
    )
        .into_response())
}

fn valid_original_path(rel: &str) -> bool {
    !rel.is_empty()
        && !rel.contains('\\')
        && FsPath::new(rel)
            .components()
            .all(|c| matches!(c, std::path::Component::Normal(_)))
}

/// 核对路径写法、扫描列出、仍在项目文件夹内并且不超过上限后打开文件。
fn open_original(root: &FsPath, rel: &str, limit: u64) -> sop_store::Result<(std::fs::File, u64)> {
    let io = |source| StoreError::Io {
        path: rel.to_owned(),
        source,
    };
    if !valid_original_path(rel) {
        return Err(StoreError::Invalid("原件路径不合法".into()));
    }
    if !root.symlink_metadata().map_err(io)?.is_dir() {
        return Err(StoreError::Invalid("请先选择项目文件夹原目录".into()));
    }
    sop_store::require_listed(root, rel)?;
    let base = root.canonicalize().map_err(io)?;
    let target = root.join(rel).canonicalize().map_err(io)?;
    if !target.starts_with(&base) {
        return Err(StoreError::Invalid("只能下载项目文件夹内的原件".into()));
    }
    let file = std::fs::File::open(&target).map_err(io)?;
    let len = file.metadata().map_err(io)?.len();
    if len > limit {
        return Err(StoreError::Invalid(format!(
            "原件超过下载上限（{} MiB）",
            limit / (1024 * 1024)
        )));
    }
    Ok((file, len))
}

fn original_body(file: std::fs::File) -> Body {
    use futures_util::stream;
    use tokio::io::AsyncReadExt;

    const CHUNK: u64 = 64 * 1024;
    let file = tokio::fs::File::from_std(file);
    let stream = stream::unfold(Some((file, 0u64)), |state| async move {
        let (mut file, sent) = state?;
        let want = ((ORIGINAL_LIMIT + 1 - sent).min(CHUNK)) as usize;
        let mut buf = vec![0u8; want];
        match file.read(&mut buf).await {
            Ok(0) => None,
            Ok(n) if sent + n as u64 > ORIGINAL_LIMIT => Some((
                Err::<axum::body::Bytes, std::io::Error>(std::io::Error::new(
                    std::io::ErrorKind::InvalidData,
                    "原件超过下载上限",
                )),
                None,
            )),
            Ok(n) => {
                buf.truncate(n);
                Some((
                    Ok::<_, std::io::Error>(axum::body::Bytes::from(buf)),
                    Some((file, sent + n as u64)),
                ))
            }
            Err(e) => Some((Err(e), None)),
        }
    });
    Body::from_stream(stream)
}

/// 持存储锁核对目标并放置已暂存的文件。上传和会话附件共用，期间不能从另一个窗口重绑项目。
pub(crate) fn place_staged_files(
    store: &Store,
    id: &str,
    folder: &FsPath,
    incoming: &[Incoming],
) -> sop_store::Result<()> {
    if store.project_folder(id)? != folder {
        return Err(StoreError::Conflict(
            "项目文件夹已更换，请核对当前目录后重试".into(),
        ));
    }
    place_files(folder, incoming, true)
}

/// 只在放置附件的同一个目录报告结果并尝试导入。
pub(crate) async fn folder_state_after_files(
    state: &AppState,
    id: &str,
    folder: &FsPath,
) -> ApiResult<FolderState> {
    folder_state_in(state, id, Trigger::Auto, Some(folder), None).await
}

/// 项目文件夹的现状，按 `trigger` 排上导入。
pub(crate) async fn folder_state(
    state: &AppState,
    id: &str,
    trigger: Trigger,
) -> ApiResult<FolderState> {
    folder_state_in(state, id, trigger, None, None).await
}

async fn folder_state_in(
    state: &AppState,
    id: &str,
    trigger: Trigger,
    placed_in: Option<&FsPath>,
    review: Option<ReferenceReview>,
) -> ApiResult<FolderState> {
    let explicit = trigger == Trigger::Explicit;
    // 导入可能恰好在取快照和排作业之间完成，这时重读一次。
    for _ in 0..2 {
        let pid = id.to_owned();
        let snapshot = with_store(state, move |s| s.folder_snapshot(&pid)).await?;
        if placed_in.is_some_and(|folder| folder != snapshot.folder.as_path()) {
            return Err(ApiError::new(
                StatusCode::CONFLICT,
                "文件已保存在原目录，之后项目文件夹已更换；请先核对两处文件夹",
            ));
        }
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
    if let Some(job) = imports::current_job(state, &project.id, &plan.stamp, &selection, explicit) {
        if review.is_some() {
            return Err(reference_changed());
        }
        return Ok(job_import(&job.id, &job.state));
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
        route: imports::ImportRoute::File(Upload {
            name: route.rel,
            path: route.path,
        }),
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
    let started = imports::start(state, new, explicit, move |_, outcome| {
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

#[cfg(test)]
mod role_binding_tests {
    use super::*;
    use axum::body::Body;
    use axum::http::{Request, header};
    use std::{error::Error, fs};
    use tower::ServiceExt;

    fn api<T>(result: ApiResult<T>) -> Result<T, String> {
        result.map_err(|error| format!("{}: {}", error.status, error.message))
    }

    #[tokio::test]
    async fn role_write_cannot_reuse_a_listing_after_rebinding() -> Result<(), Box<dyn Error>> {
        let dir = tempfile::TempDir::new()?;
        let old = dir.path().join("第一版资料");
        let new = dir.path().join("第二版资料");
        let name = "资料.txt";
        fs::create_dir_all(&new)?;
        let mut store = sop_store::Store::open(dir.path().join("data"))?;
        let project = store.open_folder(old.to_str().ok_or("测试路径不是 UTF-8")?)?;
        fs::write(old.join(name), b"old source")?;
        fs::write(new.join(name), b"a different source with the same name")?;
        let state = AppState::new(store, None, None)?;
        let router = state.clone().router();

        // 真实扫描后的工作，在另一个窗口完成实际重绑请求后才拿到提交锁。
        let old_change = api(prepare_role(
            &state,
            project.id.clone(),
            name.into(),
            Some(FileRole::Route),
        )
        .await)?;
        let old_revoke = api(prepare_role(&state, project.id.clone(), name.into(), None).await)?;
        let patch = Request::patch(format!("/api/projects/{}", project.id))
            .header(header::HOST, "localhost:5180")
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(serde_json::to_vec(
                &serde_json::json!({"folder": new}),
            )?))?;
        let rebound = router.clone().oneshot(patch).await?;
        assert_eq!(rebound.status(), StatusCode::OK);
        let result = with_store(&state, move |store| {
            old_change.apply(store, &Actor::Engineer { name: None })
        })
        .await;
        let id = project.id.clone();
        let roles = api(with_store(&state, move |store| {
            Ok(store.folder_snapshot(&id)?.assigned)
        })
        .await)?;
        assert!(roles.is_empty(), "不能把旧目录的用途写进新目录：{roles:?}");
        assert_eq!(
            result.err().map(|error| error.status),
            Some(StatusCode::CONFLICT)
        );

        let assign = Request::put(format!("/api/projects/{}/folder/roles", project.id))
            .header(header::HOST, "localhost:5180")
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(serde_json::to_vec(
                &serde_json::json!({"path":name,"role":"bom"}),
            )?))?;
        let allowed = router.clone().oneshot(assign).await?;
        assert_eq!(allowed.status(), StatusCode::OK);
        let result = with_store(&state, move |store| {
            old_revoke.apply(store, &Actor::Engineer { name: None })
        })
        .await;
        assert_eq!(
            result.err().map(|error| error.status),
            Some(StatusCode::CONFLICT)
        );
        let id = project.id.clone();
        let roles = api(with_store(&state, move |store| {
            Ok(store.folder_snapshot(&id)?.assigned)
        })
        .await)?;
        assert_eq!(roles, vec![(name.into(), FileRole::Bom)]);

        // 撤销角色仍然允许处理已从磁盘移走的旧文件。
        fs::remove_file(new.join(name))?;
        let revoke = Request::put(format!("/api/projects/{}/folder/roles", project.id))
            .header(header::HOST, "localhost:5180")
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(serde_json::to_vec(
                &serde_json::json!({"path":name,"role":null}),
            )?))?;
        assert_eq!(router.oneshot(revoke).await?.status(), StatusCode::OK);
        let id = project.id;
        let roles = api(with_store(&state, move |store| {
            Ok(store.folder_snapshot(&id)?.assigned)
        })
        .await)?;
        assert!(roles.is_empty());
        Ok(())
    }
}

#[cfg(test)]
mod original_download_tests {
    use super::*;
    use axum::Router;
    use axum::body::{Body, to_bytes};
    use axum::http::{HeaderMap, Request, header};
    use std::{error::Error, fs};
    use tower::ServiceExt;

    async fn get(
        router: &Router,
        uri: &str,
    ) -> Result<(StatusCode, HeaderMap, Vec<u8>), Box<dyn Error>> {
        let response = router
            .clone()
            .oneshot(
                Request::get(uri)
                    .header(header::HOST, "localhost:5180")
                    .body(Body::empty())?,
            )
            .await?;
        let status = response.status();
        let headers = response.headers().clone();
        let body = to_bytes(response.into_body(), usize::MAX).await?.to_vec();
        Ok((status, headers, body))
    }

    fn setup() -> Result<(tempfile::TempDir, Router, String), Box<dyn Error>> {
        let dir = tempfile::TempDir::new()?;
        let folder = dir.path().join("项目");
        fs::create_dir_all(folder.join("docs"))?;
        fs::write(folder.join("docs/note.txt"), b"listed source")?;
        fs::write(folder.join("page.html"), b"<script>alert(1)</script>")?;
        fs::write(folder.join(".hidden"), b"hidden")?;
        fs::write(dir.path().join("outside.txt"), b"outside")?;
        let mut store = sop_store::Store::open(dir.path().join("data"))?;
        let project = store.open_folder(folder.to_str().ok_or("测试路径不是 UTF-8")?)?;
        let state = AppState::new(store, None, None)?;
        Ok((dir, state.router(), project.id))
    }

    #[tokio::test]
    async fn original_download_serves_listed_files_only_as_attachments()
    -> Result<(), Box<dyn Error>> {
        let (_dir, router, id) = setup()?;
        let base = format!("/api/projects/{id}/folder/originals/");

        let (status, headers, body) = get(&router, &format!("{base}docs/note.txt")).await?;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body, b"listed source");
        assert_eq!(headers[header::CONTENT_TYPE], "application/octet-stream");
        assert_eq!(headers[header::X_CONTENT_TYPE_OPTIONS], "nosniff");
        assert_eq!(headers[header::CACHE_CONTROL], "no-store");
        assert_eq!(headers[header::CONTENT_LENGTH], "13");
        let disposition = headers[header::CONTENT_DISPOSITION].to_str()?;
        assert!(disposition.starts_with("attachment;"), "{disposition}");
        assert!(
            disposition.contains("filename*=UTF-8''note.txt"),
            "{disposition}"
        );

        // 网页内容也按二进制附件下载，不在浏览器里 inline 打开。
        let (status, headers, body) = get(&router, &format!("{base}page.html")).await?;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body, b"<script>alert(1)</script>");
        assert_eq!(headers[header::CONTENT_TYPE], "application/octet-stream");
        let disposition = headers[header::CONTENT_DISPOSITION].to_str()?;
        assert!(disposition.starts_with("attachment;"), "{disposition}");

        for missing in [".hidden", "missing.txt", "docs"] {
            let (status, _, _) = get(&router, &format!("{base}{missing}")).await?;
            assert_eq!(status, StatusCode::NOT_FOUND, "{missing}");
        }
        for illegal in [
            "%2E%2E%2Foutside.txt",
            "docs%2F..%2Fpage.html",
            "docs%5Cnote.txt",
        ] {
            let (status, _, _) = get(&router, &format!("{base}{illegal}")).await?;
            assert_eq!(status, StatusCode::BAD_REQUEST, "{illegal}");
        }
        let (status, _, _) = get(&router, &format!("{base}docs/note.txt")).await?;
        assert_eq!(status, StatusCode::OK);
        let unknown = get(
            &router,
            "/api/projects/no-such-project/folder/originals/docs/note.txt",
        )
        .await?;
        assert_eq!(unknown.0, StatusCode::NOT_FOUND);
        Ok(())
    }

    #[test]
    fn open_original_rejects_files_over_limit() -> Result<(), Box<dyn Error>> {
        let dir = tempfile::TempDir::new()?;
        fs::write(dir.path().join("big.bin"), b"12345")?;
        let error = open_original(dir.path(), "big.bin", 4)
            .err()
            .ok_or("应拒绝超过上限的原件")?;
        assert!(matches!(error, StoreError::Invalid(_)), "{error:?}");
        let (file, len) = open_original(dir.path(), "big.bin", 5)?;
        assert_eq!(len, 5);
        drop(file);
        Ok(())
    }
}
