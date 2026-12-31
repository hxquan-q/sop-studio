//! 工作台三维预览：把当前 STEP 的显示网格导出成 GLB 给界面看，按视线拾取装配实例。
//! 和出图共用一个 SolidCraft 会话，作业串行。整机模型打开要十几到几十分钟，所以打开和导出走后台作业。
//! 实例身份只认 SolidCraft `view.pick` 在精确 B-Rep 上的结果，不从显示网格反推。

use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError, TryLockError};

use axum::Json;
use axum::extract::{Path, State};
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use serde::{Deserialize, Serialize};
use sop_model::{CadCandidateBounds, CadCandidatePreview, CadPreviewCandidate};
use sop_render::{PickHit, RenderError, Renderer};
use sop_store::StoreError;
use ts_rs::TS;

use crate::error::ApiError;
use crate::imports::job_number;
use crate::renders::{self, Session};
use crate::routes::{ApiResult, AppState, with_store};

/// 一个项目的三维预览现状。
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ViewerStatus {
    /// 当前 STEP 原件的 SHA-256。拾取时原样带回，模型换过就拒绝。
    pub step: String,
    /// 当前 STEP 和 SolidCraft 版本对应的 GLB，路径相对项目目录；还没导出时为空。
    pub model: Option<String>,
    pub session: ViewerSession,
    /// 本项目最近一次三维预览作业。
    pub job: Option<ViewerJob>,
}

/// 共用的 SolidCraft 会话此刻能否为这个模型拾取。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum ViewerSession {
    /// 开着这个模型且空闲，可以拾取。
    Ready,
    /// 正在出图或打开模型，结束后再查。
    Busy,
    /// 没开着这个模型或已中断，拾取前要先打开。
    Closed,
}

/// 一次三维预览作业：必要时打开模型，GLB 还没导出就导出。
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ViewerJob {
    pub id: String,
    pub project_id: String,
    pub state: ViewerJobState,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
#[ts(export)]
pub enum ViewerJobState {
    /// `stage` 是正在做的一步，可直接显示。
    Running {
        stage: String,
    },
    Failed {
        reason: String,
    },
    /// 模型已在会话中打开，GLB 已导出。
    Done,
}

/// 一条视线，用 SolidCraft 模型坐标：毫米，Z 轴朝上。
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct PickRequest {
    /// 界面正在显示的模型对应的 STEP SHA-256，取自 [`ViewerStatus::step`]。
    pub step: String,
    pub origin: [f64; 3],
    pub direction: [f64; 3],
}

/// 查一个装配实例在模型里的范围。
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[ts(export)]
pub struct BoundsRequest {
    /// 界面正在显示的模型对应的 STEP SHA-256。
    pub step: String,
    /// 实例路径，如 `2/6`。
    pub occurrence: String,
}

/// 本次运行中提交过的三维预览作业，按作业号查。
pub(crate) type Jobs = Mutex<HashMap<String, ViewerJob>>;

fn model_relative(version: &str, sha256: &str) -> String {
    format!("viewer/{version}/{sha256}.glb")
}

/// 项目当前 STEP 对应的会话参数和 GLB 位置。
struct Model {
    exe: PathBuf,
    step: PathBuf,
    sha256: String,
    work_dir: PathBuf,
    /// GLB 所在目录和完整路径。
    dir: PathBuf,
    glb: PathBuf,
    /// 相对项目目录的 GLB 路径，界面经项目文件接口读取。
    rel: String,
    exists: bool,
}

/// 查看与试拍允许只有 STEP 的项目；正式出图仍由 Store::step_source 验证归档。
pub(crate) fn inspection_step(state: &AppState, id: &str) -> ApiResult<(PathBuf, String)> {
    inspection_source(state, id).map(|s| (s.path, s.sha256))
}

pub(crate) struct InspectionSource {
    pub(crate) path: PathBuf,
    pub(crate) sha256: String,
    /// 独立文件已在定位时重算；归档给出的是登记摘要，还须对照文件内容。
    archived: bool,
}

impl InspectionSource {
    pub(crate) fn matches(&self, expected: &str) -> bool {
        self.sha256 == expected
            && (!self.archived
                || sop_ingest::file_sha256(&self.path).ok().as_deref() == Some(expected))
    }
}

pub(crate) fn inspection_source(state: &AppState, id: &str) -> ApiResult<InspectionSource> {
    let folder = {
        let store = state
            .store
            .lock()
            .map_err(|_| ApiError::internal("项目存储不可用"))?;
        match store.step_source(id) {
            Ok((path, file)) => {
                return Ok(InspectionSource {
                    path,
                    sha256: file.sha256,
                    archived: true,
                });
            }
            Err(StoreError::NotFound(_)) if !store.investigation_ready(id)? => {
                store.folder_snapshot(id)?
            }
            Err(error) => return Err(error.into()),
        }
    };
    let (path, sha256) = sop_store::standalone_step(&folder, &state.folders)?;
    Ok(InspectionSource {
        path,
        sha256,
        archived: false,
    })
}

async fn model_source(state: &AppState, id: String) -> ApiResult<(PathBuf, String)> {
    let app = state.clone();
    tokio::task::spawn_blocking(move || inspection_step(&app, &id))
        .await
        .map_err(|_| ApiError::internal("读取 STEP 原件中断"))?
}

/// GLB 按 SolidCraft 版本和 STEP 摘要存放，写成后不再修改。
async fn locate(state: &AppState, project_id: &str) -> ApiResult<Model> {
    let exe = state
        .solidcraft
        .clone()
        .ok_or_else(|| ApiError::bad_request("本机没有配置 SolidCraft，无法打开三维模型"))?;
    let probe = crate::pinned_solidcraft(&exe).map_err(|e| ApiError::internal(e.to_string()))?;
    let version = tokio::task::spawn_blocking(move || probe.version())
        .await
        .map_err(|e| ApiError::internal(format!("请求处理中断：{e}")))?
        .map_err(|e| ApiError::new(StatusCode::BAD_GATEWAY, e.to_string()))?;
    let id = project_id.to_owned();
    let (step, sha256) = model_source(state, id.clone()).await?;
    with_store(state, move |store| {
        let dir_rel = format!("viewer/{version}");
        let rel = model_relative(&version, &sha256);
        let dir = store.project_file(&id, &dir_rel)?;
        let glb = store.project_file(&id, &rel)?;
        Ok(Model {
            exe,
            step,
            sha256,
            work_dir: renders::work_dir(store),
            exists: glb.is_file(),
            dir,
            glb,
            rel,
        })
    })
    .await
}

fn readiness(slot: &Option<Session>, sha256: &str) -> ViewerSession {
    let holds = slot
        .as_ref()
        .is_some_and(|open| open.sha256 == sha256 && !open.renderer.is_broken());
    if holds {
        ViewerSession::Ready
    } else {
        ViewerSession::Closed
    }
}

/// `GET /api/projects/{id}/viewer`。
pub(crate) async fn status(
    State(state): State<AppState>,
    Path(project_id): Path<String>,
) -> ApiResult<Json<ViewerStatus>> {
    let model = locate(&state, &project_id).await?;
    let session = match state.render_session.session.try_lock() {
        Ok(slot) => readiness(&slot, &model.sha256),
        Err(TryLockError::Poisoned(poisoned)) => readiness(&poisoned.into_inner(), &model.sha256),
        Err(TryLockError::WouldBlock) => ViewerSession::Busy,
    };
    let job = {
        let jobs = state
            .render_session
            .viewer
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        jobs.values()
            .filter(|job| job.project_id == project_id)
            .max_by_key(|job| job_number(&job.id))
            .cloned()
    };
    Ok(Json(ViewerStatus {
        step: model.sha256,
        model: model.exists.then_some(model.rel),
        session,
        job,
    }))
}

/// `POST /api/projects/{id}/viewer`：排队打开模型并导出 GLB，立即返回作业。
/// 本项目已有排队中的作业时返回那一个。
pub(crate) async fn prepare(
    State(state): State<AppState>,
    Path(project_id): Path<String>,
) -> ApiResult<(StatusCode, Json<ViewerJob>)> {
    let model = locate(&state, &project_id).await?;
    let shared = Arc::clone(&state.render_session);
    let job = {
        let mut jobs = shared.viewer.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(running) = jobs.values().find(|job| {
            job.project_id == project_id && matches!(job.state, ViewerJobState::Running { .. })
        }) {
            return Ok((StatusCode::ACCEPTED, Json(running.clone())));
        }
        let job = ViewerJob {
            id: format!("viewer-{}", jobs.len() + 1),
            project_id,
            state: ViewerJobState::Running {
                stage: "等待 SolidCraft 空闲".into(),
            },
        };
        jobs.insert(job.id.clone(), job.clone());
        job
    };
    let id = job.id.clone();
    tokio::task::spawn_blocking(move || {
        let set = |next: ViewerJobState| {
            let mut jobs = shared.viewer.lock().unwrap_or_else(PoisonError::into_inner);
            if let Some(job) = jobs.get_mut(&id) {
                job.state = next;
            }
        };
        let outcome = run(&shared.session, &model, &|stage| {
            set(ViewerJobState::Running {
                stage: stage.into(),
            });
        });
        set(match outcome {
            Ok(()) => ViewerJobState::Done,
            Err(reason) => ViewerJobState::Failed { reason },
        });
    });
    Ok((StatusCode::ACCEPTED, Json(job)))
}

/// 等会话空闲，必要时打开模型；GLB 还没导出就导出。
fn run(
    session: &Mutex<Option<Session>>,
    model: &Model,
    stage: &dyn Fn(&str),
) -> Result<(), String> {
    let mut slot = session.lock().unwrap_or_else(PoisonError::into_inner);
    let open = renders::acquire(
        &mut slot,
        &model.exe,
        &model.step,
        &model.sha256,
        &model.work_dir,
        stage,
        &|| None,
    )
    .map_err(|e| e.to_string())?;
    if model.glb.is_file() {
        return Ok(());
    }
    stage("导出三维模型");
    fs::create_dir_all(&model.dir).map_err(|e| format!("{}：{e}", model.dir.display()))?;
    open.renderer
        .export_glb(&model.glb)
        .map_err(|e| e.to_string())
}

/// `GET /api/viewer-jobs/{id}`。
pub(crate) async fn job(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> ApiResult<Json<ViewerJob>> {
    let jobs = state
        .render_session
        .viewer
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    jobs.get(&id)
        .cloned()
        .map(Json)
        .ok_or_else(|| ApiError::not_found(format!("没有作业 {id}")))
}

/// `POST /api/projects/{id}/viewer/pick`：沿视线拾取最近的装配实例，未命中返回 `null`。
/// 会话正忙或没开着这个模型时返回 409，不在请求里打开模型。
pub(crate) async fn pick(
    State(state): State<AppState>,
    Path(project_id): Path<String>,
    Json(request): Json<PickRequest>,
) -> ApiResult<Json<Option<PickHit>>> {
    read_open_model(&state, project_id, request.step, move |renderer| {
        renderer.pick_ray(request.origin, request.direction)
    })
    .await
}

/// `POST /api/projects/{id}/viewer/bounds`：一个装配实例的世界坐标范围。拒绝条件同 [`pick`]。
pub(crate) async fn bounds(
    State(state): State<AppState>,
    Path(project_id): Path<String>,
    Json(request): Json<BoundsRequest>,
) -> ApiResult<Json<CadCandidateBounds>> {
    read_open_model(&state, project_id, request.step, move |renderer| {
        renderer.occurrence_bounds(&request.occurrence)
    })
    .await
}

async fn read_open_model<T: Send + 'static>(
    state: &AppState,
    project_id: String,
    step: String,
    read: impl FnOnce(&mut Renderer) -> Result<T, RenderError> + Send + 'static,
) -> ApiResult<Json<T>> {
    let (_, current) = model_source(state, project_id).await?;
    if current != step {
        return Err(ApiError::new(
            StatusCode::CONFLICT,
            "模型已被替换，请重新载入三维模型",
        ));
    }
    let shared = Arc::clone(&state.render_session);
    tokio::task::spawn_blocking(move || {
        let mut slot = match shared.session.try_lock() {
            Ok(slot) => slot,
            Err(TryLockError::Poisoned(poisoned)) => poisoned.into_inner(),
            Err(TryLockError::WouldBlock) => {
                return Err(ApiError::new(
                    StatusCode::CONFLICT,
                    "SolidCraft 正忙，请稍后再试",
                ));
            }
        };
        let open = slot
            .as_mut()
            .filter(|open| open.sha256 == step && !open.renderer.is_broken())
            .ok_or_else(|| {
                ApiError::new(StatusCode::CONFLICT, "三维模型还没有在 SolidCraft 中打开")
            })?;
        read(&mut open.renderer).map(Json).map_err(|e| match e {
            RenderError::Invalid(message) => ApiError::bad_request(message),
            other => ApiError::new(StatusCode::BAD_GATEWAY, other.to_string()),
        })
    })
    .await
    .map_err(|e| ApiError::internal(format!("请求处理中断：{e}")))?
}

fn preview_error(status: StatusCode, code: &'static str, message: &str) -> ApiError {
    ApiError::new(status, message).with_code(code)
}

fn preview_stale() -> ApiError {
    preview_error(
        StatusCode::CONFLICT,
        "cadPreviewStale",
        "选件问题已回答、已替代或依据有变，请核对当前提问",
    )
}

fn preview_needs_viewer() -> ApiError {
    preview_error(
        StatusCode::CONFLICT,
        "cadPreviewNeedsViewer",
        "请在查看器中打开当前 STEP 模型再核对候选",
    )
}

fn preview_unavailable() -> ApiError {
    preview_error(
        StatusCode::BAD_GATEWAY,
        "cadPreviewUnavailable",
        "暂时无法核实候选实例的三维位置",
    )
}

fn preview_scope_error(error: ApiError) -> ApiError {
    match error.status {
        StatusCode::NOT_FOUND => preview_error(
            StatusCode::NOT_FOUND,
            "cadPreviewNotFound",
            "此对话没有这条 Studio 选件问题",
        ),
        StatusCode::CONFLICT => preview_stale(),
        _ => ApiError::internal("无法核对当前的选件依据"),
    }
}

/// 只读取当前问题与已打开模型的几何信息。不会打开 STEP、导出模型或登记选件。
pub(crate) async fn cad_preview(
    State(state): State<AppState>,
    Path((cid, qid)): Path<(String, String)>,
) -> Response {
    let mut response = read_cad_preview(&state, cid, qid).await.into_response();
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}

async fn read_cad_preview(
    state: &AppState,
    cid: String,
    qid: String,
) -> ApiResult<Json<CadCandidatePreview>> {
    let (c, q) = (cid.clone(), qid.clone());
    let scope = with_store(state, move |s| {
        crate::mcp::cad_choice::pending_question(s, &c, &q)
    })
    .await
    .map_err(preview_scope_error)?;
    let read = scope.clone();
    let shared = Arc::clone(&state.render_session);
    let (model, candidates) = tokio::task::spawn_blocking(move || {
        let mut slot = match shared.session.try_lock() {
            Ok(slot) => slot,
            Err(TryLockError::Poisoned(_)) => return Err(preview_unavailable()),
            Err(TryLockError::WouldBlock) => {
                return Err(preview_error(
                    StatusCode::CONFLICT,
                    "cadPreviewBusy",
                    "SolidCraft 正忙，请稍后核对候选",
                ));
            }
        };
        let open = slot
            .as_mut()
            .filter(|open| open.sha256 == read.step_sha256 && !open.renderer.is_broken())
            .ok_or_else(preview_needs_viewer)?;
        let model = model_relative(open.renderer.version(), &read.step_sha256);
        let candidates = read
            .occurrences
            .into_iter()
            .map(|occurrence| {
                let bounds = open
                    .renderer
                    .occurrence_bounds(&occurrence)
                    .map_err(|_| preview_unavailable())?;
                Ok(CadPreviewCandidate { occurrence, bounds })
            })
            .collect::<ApiResult<Vec<_>>>()?;
        Ok((model, candidates))
    })
    .await
    .map_err(|_| preview_unavailable())??;

    // 不一边占用存储一边等待引擎；返回前重核问题/来源，不能把旧几何贴到新问题。
    let (current, cached) = with_store(state, move |s| {
        let current = crate::mcp::cad_choice::pending_question(s, &cid, &qid)?;
        let cached = s.project_file(&current.project_id, &model)?.is_file();
        Ok((current, cached.then_some((qid, model))))
    })
    .await
    .map_err(preview_scope_error)?;
    if current != scope {
        return Err(preview_stale());
    }
    let (question_id, model) = cached.ok_or_else(preview_needs_viewer)?;
    Ok(Json(CadCandidatePreview {
        question_id,
        project_id: current.project_id,
        page_id: current.page_id,
        operation_id: current.operation_id,
        material_seq: current.material_seq,
        step: current.step_sha256,
        model,
        candidates,
    }))
}

#[cfg(all(test, windows))]
#[path = "../../sop-writer/tests/support/mod.rs"]
#[allow(dead_code, reason = "共用辅助里这里只用到版式")]
mod test_support;

/// 用假的 SolidCraft 走一遍：版本查询走 `--version`，会话是只认这几个调用的 PowerShell 脚本。
#[cfg(all(test, windows))]
mod tests {
    use std::error::Error;
    use std::time::Duration;

    use axum::body::{Body, to_bytes};
    use axum::http::{Request, header};
    use serde_json::{Value, json};
    use sop_ingest::ProductDraft;
    use sop_model::CompanyLibrary;
    use sop_store::{SourceFile, Store};
    use tower::ServiceExt;

    use super::{test_support as support, *};

    type TestResult = Result<(), Box<dyn Error>>;

    /// 按工具名回固定结果；`export` 把一个以 glTF 开头的文件写到请求的路径。
    const FAKE_SESSION: &str = r#"
while ($true) {
  $line = [Console]::In.ReadLine()
  if ($null -eq $line) { break }
  $m = $line | ConvertFrom-Json
  if ($null -eq $m.id) { continue }
  $body = '{}'
  if ($m.method -eq 'tools/call') {
    switch ($m.params.name) {
      'version' { $body = '{"structuredContent":{"result":{"version":"__VERSION__"},"notes":["test"]}}' }
      'export' {
        [IO.File]::WriteAllBytes($m.params.arguments.path, [Text.Encoding]::ASCII.GetBytes('glTF-fake'))
        $body = '{"structuredContent":{"ok":true}}'
      }
      'call_command' { $body = '{"structuredContent":{"hits":[[{"point":[1,2,3],"normal":[0,0,1],"depth":5,"occurrence":[2,6],"occurrence_name":"PART-1:1","body":"solid"}]]}}' }
      default { $body = '{"structuredContent":{"ok":true}}' }
    }
  }
  [Console]::Out.WriteLine('{"jsonrpc":"2.0","id":' + $m.id + ',"result":' + $body + '}')
  [Console]::Out.Flush()
}
"#;

    fn fake_solidcraft(dir: &std::path::Path) -> Result<PathBuf, Box<dyn Error>> {
        let script = dir.join("fake_session.ps1");
        let version = sop_render::solidcraft_pin()?.version;
        fs::write(&script, FAKE_SESSION.replace("__VERSION__", version))?;
        let cmd = dir.join("fake_solidcraft.cmd");
        fs::write(
            &cmd,
            format!(
                "@echo off\r\nif \"%~1\"==\"--version\" (\r\n  echo solidcraft-cli {version}\r\n  exit /b 0\r\n)\r\npowershell -NoProfile -ExecutionPolicy Bypass -File \"{}\"\r\n",
                script.display()
            ),
        )?;
        Ok(cmd)
    }

    /// 带一个 STEP 原件的项目。
    fn store(dir: &std::path::Path) -> Result<Store, Box<dyn Error>> {
        let mut store = Store::open(dir.join("data"))?;
        let mut library: CompanyLibrary = serde_json::from_value(json!({
            "layouts": [], "standards": [], "tools": [], "stepPhrases": [],
            "standardParts": [], "consumables": []
        }))?;
        library.layouts.push(support::layout()?);
        store.put_library(&library)?;
        let step = dir.join("model.step");
        fs::write(&step, b"ISO-10303-21;")?;
        let draft = ProductDraft {
            project: serde_json::from_value(json!({
                "id": "demo", "name": "示例产品", "model": "M-1", "revision": "V1.00",
                "route": [{"id": "OP2", "code": "OP2", "name": "装配支架", "kind": "assembly",
                           "keyStation": false, "noNewMaterial": false, "state": {"kind": "draft"}}],
                "book": [], "views": [], "datums": [], "substitutions": []
            }))?,
            bom: Vec::new(),
            bom_fields: Vec::new(),
            bom_sheets: Vec::new(),
            matches: serde_json::from_value(json!({"lines": [], "unmatchedOccurrences": []}))?,
            allocations: Vec::new(),
            findings: Vec::new(),
        };
        store.create_project(
            draft,
            &[SourceFile {
                name: "model.step",
                path: &step,
            }],
            Some(0),
            None,
        )?;
        Ok(store)
    }

    async fn call(
        app: &axum::Router,
        method: &str,
        uri: &str,
        body: Option<Value>,
    ) -> Result<(StatusCode, Vec<u8>), Box<dyn Error>> {
        let builder = Request::builder()
            .method(method)
            .uri(uri)
            .header(header::HOST, "127.0.0.1:5180");
        let request = match body {
            Some(body) => builder
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(serde_json::to_vec(&body)?))?,
            None => builder.body(Body::empty())?,
        };
        let response = app.clone().oneshot(request).await?;
        let status = response.status();
        Ok((
            status,
            to_bytes(response.into_body(), usize::MAX).await?.to_vec(),
        ))
    }

    async fn json(
        app: &axum::Router,
        method: &str,
        uri: &str,
        body: Option<Value>,
    ) -> Result<(StatusCode, Value), Box<dyn Error>> {
        let (status, bytes) = call(app, method, uri, body).await?;
        Ok((status, serde_json::from_slice(&bytes)?))
    }

    #[tokio::test]
    async fn export_then_pick_on_shared_session() -> TestResult {
        let dir = tempfile::TempDir::new()?;
        let exe = fake_solidcraft(dir.path())?;
        let state = AppState::new(store(dir.path())?, None, Some(exe))?;
        let app = state.router();

        let (status, before) = json(&app, "GET", "/api/projects/demo/viewer", None).await?;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(before["model"], Value::Null);
        assert_eq!(before["session"], "closed");
        let step = before["step"].as_str().ok_or("没有 STEP 摘要")?.to_owned();
        let ray = json!({ "step": step, "origin": [0, 0, 100], "direction": [0, 0, -1] });

        let (status, _) = call(
            &app,
            "POST",
            "/api/projects/demo/viewer/pick",
            Some(ray.clone()),
        )
        .await?;
        assert_eq!(status, StatusCode::CONFLICT, "会话没开时不在请求里打开模型");

        // 另一个线程占着会话，相当于正在出图。
        let shared = Arc::clone(&state.render_session);
        let (locked, wait_locked) = std::sync::mpsc::channel();
        let (release, wait_release) = std::sync::mpsc::channel::<()>();
        let holder = std::thread::spawn(move || {
            let _slot = shared.session.lock();
            let _ = locked.send(());
            let _ = wait_release.recv();
        });
        wait_locked.recv()?;
        let (_, busy) = json(&app, "GET", "/api/projects/demo/viewer", None).await?;
        assert_eq!(busy["session"], "busy");
        let (status, _) = call(
            &app,
            "POST",
            "/api/projects/demo/viewer/pick",
            Some(ray.clone()),
        )
        .await?;
        assert_eq!(status, StatusCode::CONFLICT, "会话正忙时不排队等");
        release.send(())?;
        holder.join().map_err(|_| "占用会话的线程出错")?;

        let (status, job) = json(&app, "POST", "/api/projects/demo/viewer", None).await?;
        assert_eq!(status, StatusCode::ACCEPTED);
        assert_eq!(job["state"]["kind"], "running");
        let id = job["id"].as_str().ok_or("没有作业号")?.to_owned();
        let mut job_state = Value::Null;
        for _ in 0..300 {
            job_state = json(&app, "GET", &format!("/api/viewer-jobs/{id}"), None)
                .await?
                .1["state"]
                .clone();
            if job_state["kind"] != "running" {
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        assert_eq!(job_state, json!({ "kind": "done" }));

        let (_, after) = json(&app, "GET", "/api/projects/demo/viewer", None).await?;
        let model = after["model"].as_str().ok_or("导出后应有 GLB")?;
        assert_eq!(
            model,
            format!(
                "viewer/{}/{step}.glb",
                sop_render::solidcraft_pin()?.version
            )
        );
        assert_eq!(after["session"], "ready");
        assert_eq!(after["job"]["id"], id.as_str());
        let (status, glb) = call(
            &app,
            "GET",
            &format!("/api/projects/demo/files/{model}"),
            None,
        )
        .await?;
        assert_eq!(status, StatusCode::OK);
        assert!(glb.starts_with(b"glTF"));

        let (status, hit) = json(&app, "POST", "/api/projects/demo/viewer/pick", Some(ray)).await?;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(hit["occurrence"], "2/6");
        assert_eq!(hit["name"], "PART-1:1");
        assert_eq!(hit["point"], json!([1.0, 2.0, 3.0]));

        let stale =
            json!({ "step": "0".repeat(64), "origin": [0, 0, 100], "direction": [0, 0, -1] });
        let (status, _) = call(&app, "POST", "/api/projects/demo/viewer/pick", Some(stale)).await?;
        assert_eq!(
            status,
            StatusCode::CONFLICT,
            "界面显示的模型已不是当前 STEP"
        );
        Ok(())
    }
}
