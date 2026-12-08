//! 工序出图：后台用 SolidCraft 出图并挂到工序页。
//! 全局只开一个模型会话，出图串行；整机首次打开很慢，只有换模型时才重开。

use std::collections::HashMap;
use std::path::{Path as FsPath, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use serde::{Deserialize, Serialize};
use sop_ingest::SolidCraftStep;
use sop_model::{Explode, Finding, SectionPlane, Side, ViewPurpose};
use sop_render::{FocusTarget, Renderer, ViewRequest};
use sop_store::{RenderedPanel, Store, StoreError};
use sop_writer::grid::Grid;
use sop_writer::template::{CALLOUT_PREFIX, PANEL_PREFIX};
use ts_rs::TS;

use crate::error::ApiError;
use crate::imports::job_number;
use crate::routes::{ApiResult, AppState, with_store};
use crate::runtime::JobWatch;
use crate::viewer;

/// 一次出图委托：工程师选定的焦点实例、图的用途，以及放在版式的哪个图位。
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, optional_fields)]
pub struct ViewOrder {
    pub purpose: ViewPurpose,
    /// 突出显示并加标注的实例，用新建项目时的实例路径。
    pub focus: Vec<FocusTarget>,
    /// 帮助定位、和焦点一起显示的实例路径。
    pub context: Option<Vec<String>>,
    /// 出图时隐藏的实例路径。
    pub hidden: Option<Vec<String>>,
    /// 版式图位序号，从 0 起。双面出图时背面放在下一个图位。
    pub slot: usize,
    /// 这张图要让操作员看清什么，记入视图配方。
    pub intent: String,
    pub side: Side,
    /// 爆炸图：把焦点件沿装配方向移开后出图，出图后复原。
    pub explode: Option<Explode>,
    /// 剖视图：剖开后出图，出图后清除剖切。
    pub section: Option<SectionPlane>,
    /// 观察方向：世界坐标（毫米，Z 轴朝上）中从相机指向目标的非零向量，按单位向量使用，如工作台三维预览的当前视角。
    /// 给了就沿它看，取景距离和缩放仍自动决定，roll 为 0；`side` 只能为正面，不能和剖视图同时给。
    /// 实际相机记在视图配方里，按配方可重出。
    pub view_direction: Option<[f64; 3]>,
}

/// 一次出图作业。
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct RenderJob {
    pub id: String,
    pub project_id: String,
    pub page_id: String,
    pub state: RenderJobState,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
#[ts(export)]
pub enum RenderJobState {
    /// `stage` 是正在做的一步，可直接显示。
    Running {
        stage: String,
    },
    Failed {
        reason: String,
    },
    /// 图已挂到工序页；`findings` 是需要工程师核对的问题，如焦点被遮挡。
    Done {
        findings: Vec<Finding>,
    },
}

/// 能否出图。带项目查询时还要求该项目有可用的 STEP 原件。
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct RenderStatus {
    pub available: bool,
}

/// 本次运行中提交过的作业，按作业号查。
pub(crate) type Jobs = Arc<Mutex<HashMap<String, RenderJob>>>;
/// 常驻的模型会话，以及排在它上面的作业。
pub(crate) type SessionSlot = Arc<Shared>;

#[derive(Default)]
pub(crate) struct Shared {
    /// 同一时刻只有一个作业在用会话。
    pub(crate) session: Mutex<Option<Session>>,
    /// 三维预览作业和出图共用这个会话，作业表跟着会话放。
    pub(crate) viewer: viewer::Jobs,
}

/// 打开着的模型。字段按声明顺序析构：先结束 SolidCraft，再删 STEP 临时副本。
pub(crate) struct Session {
    pub(crate) renderer: Renderer,
    pub(crate) sha256: String,
    _step: SolidCraftStep,
}

/// 会话的工作目录：截图和导出先写在这里，SolidCraft 只被允许写这里。
pub(crate) fn work_dir(store: &Store) -> PathBuf {
    store.solidcraft_cache().join("render")
}

/// 模型相同且会话未中断就沿用，否则先关掉旧模型再打开，整机模型占用内存很大。
pub(crate) fn acquire<'a>(
    slot: &'a mut Option<Session>,
    exe: &FsPath,
    step: &FsPath,
    sha256: &str,
    work_dir: &FsPath,
    stage: &dyn Fn(&str),
) -> Result<&'a mut Session, String> {
    let open = match slot.take() {
        Some(open) if open.sha256 == sha256 && !open.renderer.is_broken() => open,
        previous => {
            drop(previous);
            stage("打开三维模型（首次可能需要 20–40 分钟）");
            let step = SolidCraftStep::prepare(step).map_err(|e| e.to_string())?;
            let renderer =
                Renderer::open(exe, step.as_path(), work_dir).map_err(|e| e.to_string())?;
            Session {
                renderer,
                sha256: sha256.to_owned(),
                _step: step,
            }
        }
    };
    Ok(slot.insert(open))
}

/// 排队后交给后台的出图任务。
struct Work {
    exe: PathBuf,
    step: PathBuf,
    sha256: String,
    work_dir: PathBuf,
    project_id: String,
    page_id: String,
    requests: Vec<ViewRequest>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct StatusQuery {
    project_id: Option<String>,
}

/// `GET /api/render[?projectId=]`。
pub(crate) async fn status(
    State(state): State<AppState>,
    Query(query): Query<StatusQuery>,
) -> ApiResult<Json<RenderStatus>> {
    let available = match (state.solidcraft.is_some(), query.project_id) {
        (false, _) => false,
        (true, None) => true,
        (true, Some(id)) => {
            with_store(&state, move |store| match store.step_source(&id) {
                Ok(_) => Ok(true),
                Err(StoreError::NotFound(_)) => Ok(false),
                Err(e) => Err(e),
            })
            .await?
        }
    };
    Ok(Json(RenderStatus { available }))
}

/// `DELETE /api/renders/{id}`：取消排队中的出图作业。
pub(crate) async fn cancel(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> ApiResult<Json<RenderJob>> {
    let mut jobs = state.renders.lock().unwrap_or_else(PoisonError::into_inner);
    let job = jobs
        .get_mut(&id)
        .ok_or_else(|| ApiError::not_found(format!("出图作业 {id}")))?;
    if !matches!(job.state, RenderJobState::Running { .. }) {
        return Err(ApiError::new(
            StatusCode::CONFLICT,
            "该出图作业已结束，不能取消",
        ));
    }
    job.state = RenderJobState::Failed {
        reason: "已手动取消".into(),
    };
    Ok(Json(job.clone()))
}

/// `POST /api/projects/{id}/pages/{page}/views`：排队出图，完成后挂到该页。
pub(crate) async fn order(
    State(state): State<AppState>,
    Path((project_id, page_id)): Path<(String, String)>,
    Json(order): Json<ViewOrder>,
) -> ApiResult<(StatusCode, Json<RenderJob>)> {
    let job = queue(&state, project_id, page_id, order, None).await?;
    Ok((StatusCode::ACCEPTED, Json(job)))
}

/// 检查委托并排队出图，立即返回作业；出完后挂到该页。界面和 Agent 共用。
/// `watch` 在作业结束时收到最终状态，排队失败时随之丢弃。
pub(crate) async fn queue(
    state: &AppState,
    project_id: String,
    page_id: String,
    order: ViewOrder,
    watch: Option<JobWatch>,
) -> ApiResult<RenderJob> {
    let exe = state
        .solidcraft
        .clone()
        .ok_or_else(|| ApiError::bad_request("本机没有配置 SolidCraft，无法出图"))?;
    let sides = match order.side {
        Side::Both => vec![(Side::Front, order.slot), (Side::Back, order.slot + 1)],
        side => vec![(side, order.slot)],
    };
    let slots: Vec<usize> = sides.iter().map(|&(_, slot)| slot).collect();
    let (id, page) = (project_id.clone(), page_id.clone());
    let (step, sha256, rects, work_dir) = with_store(state, move |store| {
        let layout_id = store.page(&id, &page)?.layout_id;
        let (step, file) = store.step_source(&id).map_err(|e| match e {
            StoreError::NotFound(_) => StoreError::Invalid("本项目没有可用的三维模型".into()),
            other => other,
        })?;
        let library = store.library()?;
        let layout = library
            .layouts
            .iter()
            .find(|layout| layout.id == layout_id)
            .ok_or_else(|| StoreError::Integrity(format!("公司库里没有版式 {layout_id}")))?;
        let grid = Grid::new(&layout.map.grid)?;
        let rects = slots
            .iter()
            .map(|&slot| {
                let range = layout.map.panel_slots.get(slot).ok_or_else(|| {
                    StoreError::Invalid(format!(
                        "版式「{}」只有 {} 个图位",
                        layout.name,
                        layout.map.panel_slots.len()
                    ))
                })?;
                Ok(grid.area(range)?)
            })
            .collect::<sop_store::Result<Vec<_>>>()?;
        Ok((step, file.sha256, rects, work_dir(store)))
    })
    .await?;

    let requests: Vec<ViewRequest> = sides
        .into_iter()
        .zip(rects)
        .map(|((side, slot), rect)| ViewRequest {
            view_id: format!("{PANEL_PREFIX}{page_id}_{slot}"),
            callout_prefix: format!("{CALLOUT_PREFIX}{page_id}_{slot}_"),
            purpose: order.purpose,
            focus: order.focus.clone(),
            context: order.context.clone().unwrap_or_default(),
            hidden: order.hidden.clone().unwrap_or_default(),
            side,
            intent: order.intent.clone(),
            rect,
            explode: order.explode,
            section: order.section,
            view_direction: order.view_direction,
        })
        .collect();
    for request in &requests {
        request
            .check()
            .map_err(|e| ApiError::bad_request(e.to_string()))?;
    }

    let view_ids: Vec<String> = requests.iter().map(|r| r.view_id.clone()).collect();
    let job = {
        let mut jobs = state.renders.lock().unwrap_or_else(PoisonError::into_inner);
        // 同一页同一图位若已有排队中的旧作业，直接标为被替代，避免串行队列重复空跑。
        for existing in jobs.values_mut() {
            if existing.project_id == project_id
                && existing.page_id == page_id
                && matches!(&existing.state, RenderJobState::Running { stage } if stage == "等待前一张图完成")
            {
                existing.state = RenderJobState::Failed {
                    reason: "已被同一页的新出图请求替代".into(),
                };
            }
        }
        let job = RenderJob {
            id: format!("render-{}", jobs.len() + 1),
            project_id: project_id.clone(),
            page_id: page_id.clone(),
            state: RenderJobState::Running {
                stage: "等待前一张图完成".into(),
            },
        };
        jobs.insert(job.id.clone(), job.clone());
        job
    };
    let _ = view_ids;
    let work = Work {
        exe,
        step,
        sha256,
        work_dir,
        project_id,
        page_id,
        requests,
    };
    let (store, session, jobs, job_id, page) = (
        Arc::clone(&state.store),
        Arc::clone(&state.render_session),
        Arc::clone(&state.renders),
        job.id.clone(),
        job.page_id.clone(),
    );
    tokio::task::spawn_blocking(move || {
        let cancelled_reason = || {
            let jobs = jobs.lock().unwrap_or_else(PoisonError::into_inner);
            match jobs.get(&job_id).map(|j| &j.state) {
                Some(RenderJobState::Failed { reason }) => Some(reason.clone()),
                _ => None,
            }
        };
        if let Some(reason) = cancelled_reason() {
            if let Some(watch) = watch {
                watch.finish(format!("- 出图 {job_id}（页 {page}）已结束：{reason}"));
            }
            return;
        }
        let set = |next: RenderJobState| {
            let mut jobs = jobs.lock().unwrap_or_else(PoisonError::into_inner);
            if let Some(job) = jobs.get_mut(&job_id) {
                job.state = next;
            }
        };
        let outcome = run(
            work,
            &store,
            &session.session,
            &cancelled_reason,
            &|stage| {
                set(RenderJobState::Running {
                    stage: stage.into(),
                });
            },
        );
        let note = match &outcome {
            Ok(findings) if findings.is_empty() => format!("- 出图 {job_id}（页 {page}）已完成。"),
            Ok(findings) => format!(
                "- 出图 {job_id}（页 {page}）已完成，有 {} 条需核对的问题，用 render_status 查看。",
                findings.len()
            ),
            Err(reason) => format!("- 出图 {job_id}（页 {page}）失败：{reason}"),
        };
        set(match outcome {
            Ok(findings) => RenderJobState::Done { findings },
            Err(reason) => RenderJobState::Failed { reason },
        });
        if let Some(watch) = watch {
            watch.finish(note);
        }
    });
    Ok(job)
}

/// 等前一张图出完，必要时打开模型，逐面出图并挂到页上。出图期间不占用存储。
fn run(
    work: Work,
    store: &Mutex<Store>,
    session: &Mutex<Option<Session>>,
    cancelled_reason: &dyn Fn() -> Option<String>,
    stage: &dyn Fn(&str),
) -> Result<Vec<Finding>, String> {
    let mut slot = session.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(reason) = cancelled_reason() {
        return Err(reason);
    }
    let open = acquire(
        &mut slot,
        &work.exe,
        &work.step,
        &work.sha256,
        &work.work_dir,
        stage,
    )?;

    let mut findings = Vec::new();
    for request in &work.requests {
        stage(if request.side == Side::Back {
            "生成背面图"
        } else {
            "生成视图"
        });
        let rendered = open.renderer.render(request).map_err(|e| e.to_string())?;
        let mut store = store
            .lock()
            .map_err(|_| "存储在上一次请求中出错，请重启应用".to_owned())?;
        match store.step_source(&work.project_id) {
            Ok((_, file)) if file.sha256 == work.sha256 => {}
            Ok(_) | Err(StoreError::NotFound(_)) => {
                return Err("模型已被替换，请重新出图".into());
            }
            Err(e) => return Err(e.to_string()),
        }
        store
            .attach_view(
                &work.project_id,
                &work.page_id,
                RenderedPanel {
                    view: rendered.view,
                    rect: request.rect,
                    callouts: rendered.callouts,
                    png: rendered.png,
                },
            )
            .map_err(|e| e.to_string())?;
        findings.extend(rendered.findings.into_iter().map(|mut finding| {
            finding.page_id.get_or_insert_with(|| work.page_id.clone());
            finding
        }));
    }
    Ok(findings)
}

/// `GET /api/renders`：本次运行中提交过的出图作业，新的在前。
pub(crate) async fn jobs(State(state): State<AppState>) -> Json<Vec<RenderJob>> {
    let jobs = state.renders.lock().unwrap_or_else(PoisonError::into_inner);
    let mut list: Vec<RenderJob> = jobs.values().cloned().collect();
    list.sort_by_key(|job| std::cmp::Reverse(job_number(&job.id)));
    Json(list)
}

/// `GET /api/renders/{id}`。
pub(crate) async fn job(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> ApiResult<Json<RenderJob>> {
    let jobs = state.renders.lock().unwrap_or_else(PoisonError::into_inner);
    jobs.get(&id)
        .cloned()
        .map(Json)
        .ok_or_else(|| ApiError::not_found(format!("没有作业 {id}")))
}
