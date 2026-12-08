//! 工序出图：后台用 SolidCraft 出图并挂到工序页。
//! 全局只开一个模型会话，出图串行；整机首次打开很慢，只有换模型时才重开。

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};

use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use serde::{Deserialize, Serialize};
use sop_ingest::{SolidCraftStep, file_sha256};
use sop_model::{
    FieldRef, Finding, JobState, Page, RENDER_RESTART_UNCONFIRMED, Rect, RenderStyle, Side,
    ViewDirection, ViewPurpose, ViewSource,
};
use sop_render::{FocusTarget, RenderError, Renderer, ViewRequest};
use sop_store::{RenderDraft, RenderedPanel, Store, StoreError};
use sop_writer::template::{CALLOUT_PREFIX, PANEL_PREFIX};
use ts_rs::TS;

use crate::error::ApiError;
use crate::imports::job_number;
use crate::render_targets;
use crate::routes::{ApiResult, AppState, with_store};
use crate::runtime::JobWatch;

/// 一次出图委托：工程师选定的焦点实例、图的用途，以及放在版式的哪个图位。
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, optional_fields)]
pub struct ViewOrder {
    pub purpose: ViewPurpose,
    /// 不填时保持原有的用途配色。
    pub style: Option<RenderStyle>,
    /// 不填时自动优化正交机位。
    pub direction: Option<ViewDirection>,
    /// 突出显示并加标注的实例，用新建项目时的实例路径。
    #[serde(default)]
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
    Running { stage: String },
    Failed {
        reason: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[ts(optional)]
        code: Option<RenderFailureCode>,
    },
    /// 图已挂到工序页；`findings` 是需要工程师核对的问题，如焦点被遮挡。
    Done { findings: Vec<Finding> },
}

/// 可展示的失败类别；引擎 stderr、临时目录与存储错误详情不进入对话。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum RenderFailureCode {
    Cancelled,
    Superseded,
    SourceUnavailable,
    SourceChanged,
    PageChanged,
    SlotConflict,
    EngineUnavailable,
    EngineTimeout,
    EngineRejected,
    StorageUnavailable,
    JobUnavailable,
}

impl RenderFailureCode {
    fn reason(self) -> &'static str {
        match self {
            Self::Cancelled => "已手动取消，未发布工序图",
            Self::Superseded => "等待中的作业已被同一图位的新请求替代",
            Self::SourceUnavailable => "读不到归档 STEP，请在资料页检查原件并重新导入",
            Self::SourceChanged => "归档 STEP 已变更，请重新导入并核对工序选件",
            Self::PageChanged => "出图期间工序页已变更，请重新核对图位与选件后再出图",
            Self::SlotConflict => "版式图位已变更或配图仍待确认，请在工序页核对图位",
            Self::EngineUnavailable => "SolidCraft 会话不可用，请在本机检查引擎后重试",
            Self::EngineTimeout => "SolidCraft 未能及时完成，请缩小出图范围后重试",
            Self::EngineRejected => "SolidCraft 未能生成该工序图，请检查 STEP、选件与视角",
            Self::StorageUnavailable => "未能读取或保存项目出图资料，请检查本机存储后重试",
            Self::JobUnavailable => "作业已结束或不在本次运行中，请查看工序页的实际配图",
        }
    }

    fn state(self) -> RenderJobState {
        RenderJobState::Failed {
            reason: self.reason().into(),
            code: Some(self),
        }
    }
}

pub(crate) fn safe_job_failure(message: &str) -> &str {
    use RenderFailureCode as Code;
    let known = [
        Code::SourceUnavailable,
        Code::SourceChanged,
        Code::PageChanged,
        Code::SlotConflict,
        Code::EngineUnavailable,
        Code::EngineTimeout,
        Code::EngineRejected,
        Code::StorageUnavailable,
        Code::JobUnavailable,
    ];
    known
        .into_iter()
        .map(Code::reason)
        .chain([RENDER_RESTART_UNCONFIRMED])
        .find(|reason| *reason == message)
        .unwrap_or("后台出图未完成，请检查工序状态后重试")
}

impl From<RenderError> for RenderFailureCode {
    fn from(error: RenderError) -> Self {
        match error {
            RenderError::Timeout { .. } => Self::EngineTimeout,
            RenderError::Spawn(_)
            | RenderError::Exited { .. }
            | RenderError::Restore(_)
            | RenderError::Broken => Self::EngineUnavailable,
            RenderError::Command { .. } | RenderError::Protocol(_) | RenderError::Invalid(_) => {
                Self::EngineRejected
            }
            RenderError::Io(_) => Self::StorageUnavailable,
        }
    }
}

/// 能否出图。带项目查询时还要求该项目有可用的 STEP 原件。
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct RenderStatus {
    pub available: bool,
}

/// 本次运行中提交过的作业，按作业号查。
pub(crate) type Jobs = Arc<Mutex<HashMap<String, Queued>>>;
pub(crate) struct Queued {
    pub job: RenderJob,
    targets: Vec<(usize, Rect)>,
    page_version: u64,
    turn_id: Option<String>,
}
/// 常驻的模型会话；同一时刻只有一张图在出。
pub(crate) type SessionSlot = Arc<Mutex<Option<Session>>>;

/// 打开着的模型。字段按声明顺序析构：先结束 SolidCraft，再删 STEP 临时副本。
pub(crate) struct Session {
    renderer: Renderer,
    sha256: String,
    _step: SolidCraftStep,
}

/// 排队后交给后台的出图任务。
struct Work {
    exe: PathBuf,
    step: PathBuf,
    sha256: String,
    work_dir: PathBuf,
    project_id: String,
    page_id: String,
    requests: Vec<(usize, ViewRequest)>,
    draft: Option<RenderDraft>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ProjectQuery {
    project_id: Option<String>,
}

/// `GET /api/render[?projectId=]`。
pub(crate) async fn status(
    State(state): State<AppState>,
    Query(query): Query<ProjectQuery>,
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
        .map(|entry| &mut entry.job)
        .ok_or_else(|| ApiError::not_found(format!("出图作业 {id}")))?;
    if !matches!(job.state, RenderJobState::Running { .. }) {
        return Err(ApiError::new(
            StatusCode::CONFLICT,
            "该出图作业已结束，不能取消",
        ));
    }
    job.state = RenderFailureCode::Cancelled.state();
    Ok(Json(job.clone()))
}

/// `POST /api/projects/{id}/pages/{page}/views`：排队出图，完成后挂到该页。
pub(crate) async fn order(
    State(state): State<AppState>,
    Path((project_id, page_id)): Path<(String, String)>,
    Json(order): Json<ViewOrder>,
) -> ApiResult<(StatusCode, Json<RenderJob>)> {
    let job = queue(&state, project_id, page_id, order, None, None).await?;
    Ok((StatusCode::ACCEPTED, Json(job)))
}

/// 检查委托并排队出图，立即返回作业；出完后挂到该页。界面和 Agent 共用。
/// `watch` 在作业结束时收到最终状态，排队失败时随之丢弃。
const WAITING: &str = "等待前一张图完成";

pub(crate) async fn queue(
    state: &AppState,
    project_id: String,
    page_id: String,
    order: ViewOrder,
    draft: Option<RenderDraft>,
    watch: Option<JobWatch>,
) -> ApiResult<RenderJob> {
    let exe = state
        .solidcraft
        .clone()
        .ok_or_else(|| ApiError::bad_request("本机没有配置 SolidCraft，无法出图"))?;
    let sides = match order.side {
        Side::Both => vec![
            (Side::Front, order.slot),
            (
                Side::Back,
                order
                    .slot
                    .checked_add(1)
                    .ok_or_else(|| ApiError::bad_request("背面图位超出范围"))?,
            ),
        ],
        side => vec![(side, order.slot)],
    };
    let slots: Vec<usize> = sides.iter().map(|&(_, slot)| slot).collect();
    let (id, page, requested_slots) = (project_id.clone(), page_id.clone(), slots.clone());
    let expected = draft
        .as_ref()
        .map(|d| (d.base_version, d.step_sha256.clone()));
    let (step, sha256, rects, cache, page_version) = with_store(state, move |store| {
        let current = store.versioned_page(&id, &page)?;
        let (step, file) = store.step_source(&id).map_err(|e| match e {
            StoreError::NotFound(_) => StoreError::Invalid("本项目没有可用的三维模型".into()),
            _ => StoreError::Invalid(RenderFailureCode::SourceUnavailable.reason().into()),
        })?;
        if expected
            .as_ref()
            .is_some_and(|(version, sha)| *version != current.version || *sha != file.sha256)
        {
            return Err(StoreError::Conflict(
                "工序页或 STEP 已变更，请重读 render_targets".into(),
            ));
        }
        let rects = slot_rects(
            store,
            &id,
            &current.page,
            &requested_slots,
            expected.is_some(),
        )?;
        Ok((
            step,
            file.sha256,
            rects,
            store.solidcraft_cache(),
            current.version,
        ))
    })
    .await?;

    let requests: Vec<(usize, ViewRequest)> = sides
        .into_iter()
        .zip(rects)
        .map(|((side, slot), rect)| {
            (
                slot,
                ViewRequest {
                    view_id: format!("{PANEL_PREFIX}{page_id}_{slot}"),
                    callout_prefix: format!("{CALLOUT_PREFIX}{page_id}_{slot}_"),
                    purpose: order.purpose,
                    style: order.style,
                    direction: order.direction,
                    focus: order.focus.clone(),
                    context: order.context.clone().unwrap_or_default(),
                    hidden: order.hidden.clone().unwrap_or_default(),
                    side,
                    intent: order.intent.clone(),
                    rect,
                },
            )
        })
        .collect();
    for (_, request) in &requests {
        let r = request.rect;
        if r.x.checked_add(r.cx).is_none()
            || r.y.checked_add(r.cy).is_none()
            || (!request.focus.is_empty() && r.cy < 7 * 36_000)
        {
            return Err(ApiError::bad_request("图位尺寸不足以安全排布标注"));
        }
        request
            .check()
            .map_err(|e| ApiError::bad_request(e.to_string()))?;
    }

    // 历史对话可重放上次启动的作业号，不能把它复用给新作业并错误取消。
    let unique = crate::mcp::random_hex(12)
        .map_err(|_| ApiError::internal("现在不能建立出图作业，请稍后重试"))?;
    let owner = draft.as_ref().map(|draft| draft.turn_id.clone());
    let is_draft = owner.is_some();
    let targets = requests.iter().map(|(i, r)| (*i, r.rect)).collect();
    let jobs = Arc::clone(&state.renders);
    let (pid, page) = (project_id.clone(), page_id.clone());
    let job = with_store(state, move |store| {
        if let Some(id) = &owner
            && store.turn_stop_requested(id)?
        {
            return Err(StoreError::Conflict("工程师已停止这一轮，不再安排出图".into()));
        }
        if store.versioned_page(&pid, &page)?.version != page_version {
            return Err(StoreError::Conflict(RenderFailureCode::PageChanged.reason().into()));
        }
        let mut jobs = jobs.lock().unwrap_or_else(PoisonError::into_inner);
        let overlaps = |entry: &Queued| {
            entry.job.project_id == pid
                && entry.job.page_id == page
                && entry.targets.iter().any(|(slot, _)| slots.contains(slot))
        };
        // 人工可以替换尚在排队的同图位委托，但不能覆盖正在出图的一次发布。
        if jobs.values().any(|entry| overlaps(entry)
            && matches!(&entry.job.state, RenderJobState::Running { stage } if is_draft || stage != WAITING))
        {
            return Err(StoreError::Conflict("该图位已有出图作业，请等它完成或取消后重试".into()));
        }
        if !is_draft {
            for existing in jobs.values_mut().filter(|entry| overlaps(entry)) {
                if matches!(&existing.job.state, RenderJobState::Running { stage } if stage == WAITING)
                {
                    existing.job.state = RenderFailureCode::Superseded.state();
                }
            }
        }
        let job = RenderJob {
            id: format!("render-{unique}-{}", jobs.len() + 1),
            project_id: pid,
            page_id: page,
            state: RenderJobState::Running {
                stage: WAITING.into(),
            },
        };
        jobs.insert(
            job.id.clone(),
            Queued {
                job: job.clone(),
                targets,
                page_version,
                turn_id: owner,
            },
        );
        Ok(job)
    }).await?;
    let work = Work {
        exe,
        step,
        sha256,
        work_dir: cache.join("render"),
        project_id,
        page_id,
        requests,
        draft,
    };
    let (store, session, jobs, job_id, page) = (
        Arc::clone(&state.store),
        Arc::clone(&state.render_session),
        Arc::clone(&state.renders),
        job.id.clone(),
        job.page_id.clone(),
    );
    let total = if order.side == Side::Both { 2 } else { 1 };
    if let Some(watch) = &watch {
        watch.progress(&job_id, 0, total, JobState::Running);
    }
    tokio::task::spawn_blocking(move || {
        let control = JobControl {
            jobs: &jobs,
            id: &job_id,
        };
        let outcome = run(work, &store, &session, &control).map_err(|code| {
            let mut jobs = jobs.lock().unwrap_or_else(PoisonError::into_inner);
            match control.running(&mut jobs) {
                Ok(entry) => {
                    entry.job.state = code.state();
                    code
                }
                Err(terminal) => terminal,
            }
        });
        let note = match &outcome {
            Ok(findings) if findings.is_empty() => format!("- 出图 {job_id}（页 {page}）已完成。"),
            Ok(findings) => format!(
                "- 出图 {job_id}（页 {page}）已完成，有 {} 条需核对的问题，用 render_status 查看。",
                findings.len()
            ),
            Err(code) => {
                let caption = match code {
                    RenderFailureCode::Cancelled => "已取消",
                    RenderFailureCode::Superseded => "已替代",
                    _ => "失败",
                };
                format!("- 出图 {job_id}（页 {page}）{caption}：{}", code.reason())
            }
        };
        if let Some(watch) = watch {
            let (done, state) = match outcome {
                Ok(_) => (total, JobState::Completed),
                Err(RenderFailureCode::Cancelled | RenderFailureCode::Superseded) => {
                    (0, JobState::Cancelled)
                }
                Err(code) => (
                    0,
                    JobState::Failed {
                        message: code.reason().into(),
                    },
                ),
            };
            watch.progress(&job_id, done, total, state);
            watch.finish(note);
        }
    });
    Ok(job)
}

fn slot_rects(
    store: &Store,
    project_id: &str,
    page: &sop_model::Page,
    slots: &[usize],
    draft: bool,
) -> sop_store::Result<Vec<sop_model::Rect>> {
    let layout_slots = render_targets::slots(store, page)?;
    let pending = if draft {
        Vec::new()
    } else {
        store.page_drafts(project_id, &page.id)?
    };
    let rects = slots
        .iter()
        .map(|&index| {
            let slot = layout_slots.get(index).ok_or_else(|| {
                StoreError::Invalid(format!(
                    "版式只有 {} 个图位，无法在图位 {index} 出图",
                    layout_slots.len()
                ))
            })?;
            let target = format!("{PANEL_PREFIX}{}_{index}", page.id);
            if pending.iter().any(|write| {
                matches!(&write.target, FieldRef::Panel { id } if id == &target ||
                    page.panels.iter().any(|panel| panel.id == *id && render_targets::overlaps(panel.rect, slot.rect)))
            }) {
                return Err(StoreError::Conflict(format!(
                    "图位 {index} 有待确认的 Agent 配图，请先确认或撤回"
                )));
            }
            if draft
                && slot
                    .panel
                    .is_some_and(|p| p.id != target)
            {
                return Err(StoreError::Conflict(format!(
                    "图位 {index} 已有其他配图，请工程师处理"
                )));
            }
            Ok(slot.rect)
        })
        .collect::<sop_store::Result<Vec<_>>>()?;
    if rects.iter().enumerate().any(|(i, a)| {
        rects[i + 1..]
            .iter()
            .any(|b| render_targets::overlaps(*a, *b))
    }) {
        return Err(StoreError::Conflict("出图委托的版式图位互相重叠".into()));
    }
    Ok(rects)
}

struct JobControl<'a> {
    jobs: &'a Jobs,
    id: &'a str,
}

impl JobControl<'_> {
    fn running<'a>(
        &self,
        jobs: &'a mut HashMap<String, Queued>,
    ) -> Result<&'a mut Queued, RenderFailureCode> {
        let entry = jobs
            .get_mut(self.id)
            .ok_or(RenderFailureCode::JobUnavailable)?;
        match &entry.job.state {
            RenderJobState::Running { .. } => Ok(entry),
            RenderJobState::Failed { code, .. } => {
                Err(code.unwrap_or(RenderFailureCode::JobUnavailable))
            }
            RenderJobState::Done { .. } => Err(RenderFailureCode::JobUnavailable),
        }
    }

    fn stage(&self, stage: &str) -> Result<(), RenderFailureCode> {
        let mut jobs = self.jobs.lock().unwrap_or_else(PoisonError::into_inner);
        self.running(&mut jobs)?.job.state = RenderJobState::Running {
            stage: stage.into(),
        };
        Ok(())
    }
}

/// 等前一张图出完，必要时打开模型；完成所有视图后才发布。同一委托不会只更新一面。
fn run(
    mut work: Work,
    store: &Mutex<Store>,
    session: &Mutex<Option<Session>>,
    control: &JobControl<'_>,
) -> Result<Vec<Finding>, RenderFailureCode> {
    let mut slot = session.lock().unwrap_or_else(PoisonError::into_inner);
    control.stage("检查出图资料")?;
    {
        let store = store
            .lock()
            .map_err(|_| RenderFailureCode::StorageUnavailable)?;
        let mut jobs = control.jobs.lock().unwrap_or_else(PoisonError::into_inner);
        let version = control.running(&mut jobs)?.page_version;
        check_work(&store, &work, version)?;
    }
    let open = match slot.take() {
        Some(open) if open.sha256 == work.sha256 && !open.renderer.is_broken() => open,
        previous => {
            drop(previous);
            stage_source(&work, control)?
        }
    };
    let open = slot.insert(open);

    let mut findings = Vec::new();
    let mut panels = Vec::new();
    for (_, request) in &work.requests {
        control.stage(if request.side == Side::Back {
            "生成背面图"
        } else {
            "生成视图"
        })?;
        let mut rendered = open.renderer.render(request)?;
        if let (Some(draft), ViewSource::Cad { recipe }) = (&work.draft, &mut rendered.view.source)
        {
            recipe.verified.extend(draft.sources.iter().cloned());
        }
        panels.push(RenderedPanel {
            view: rendered.view,
            rect: request.rect,
            callouts: rendered.callouts,
            png: rendered.png,
        });
        findings.extend(rendered.findings.into_iter().map(|mut finding| {
            finding.page_id.get_or_insert_with(|| work.page_id.clone());
            finding
        }));
    }

    let mut store = store
        .lock()
        .map_err(|_| RenderFailureCode::StorageUnavailable)?;
    let mut jobs = control.jobs.lock().unwrap_or_else(PoisonError::into_inner);
    let before = control.running(&mut jobs)?.page_version;
    let page = check_work(&store, &work, before)?;
    if let Some(draft) = &mut work.draft {
        draft.base_version = before;
    }
    let (_, after) = store
        .attach_checked_views(
            &work.project_id,
            &work.page_id,
            panels,
            work.draft.as_ref(),
            Some(before),
        )
        .map_err(|error| match error {
            StoreError::PageConflict(_) | StoreError::NotFound(_) => RenderFailureCode::PageChanged,
            StoreError::Conflict(_) | StoreError::Invalid(_) => RenderFailureCode::SlotConflict,
            _ => RenderFailureCode::StorageUnavailable,
        })?;
    control.running(&mut jobs)?.job.state = RenderJobState::Done {
        findings: findings.clone(),
    };
    if before != after {
        advance_neighbour_slots(&mut jobs, &work, &page, before, after);
    }
    Ok(findings)
}

/// 只能接续本次事务前的版本；页面其它改动不在这条接续链里。
fn advance_neighbour_slots(
    jobs: &mut HashMap<String, Queued>,
    work: &Work,
    page: &Page,
    before: u64,
    after: u64,
) {
    for entry in jobs.values_mut().filter(|entry| {
        entry.job.project_id == work.project_id
            && entry.job.page_id == work.page_id
            && entry.page_version == before
            && matches!(&entry.job.state, RenderJobState::Running { stage } if stage == WAITING)
    }) {
        let overlaps = entry.targets.iter().any(|(slot, rect)| {
            work.requests.iter().any(|(used, request)| {
                used == slot
                    || render_targets::overlaps(request.rect, *rect)
                    || page.panels.iter().any(|panel| {
                        panel.id == request.view_id && render_targets::overlaps(panel.rect, *rect)
                    })
            })
        });
        if !overlaps {
            entry.page_version = after;
        }
    }
}

fn check_work(
    store: &Store,
    work: &Work,
    expected_version: u64,
) -> Result<Page, RenderFailureCode> {
    match store.step_source(&work.project_id) {
        Ok((_, file)) if file.sha256 == work.sha256 => {}
        Ok(_) => return Err(RenderFailureCode::SourceChanged),
        Err(_) => return Err(RenderFailureCode::SourceUnavailable),
    }
    let current = store
        .versioned_page(&work.project_id, &work.page_id)
        .map_err(|error| match error {
            StoreError::NotFound(_) | StoreError::PageConflict(_) => RenderFailureCode::PageChanged,
            _ => RenderFailureCode::StorageUnavailable,
        })?;
    if current.version != expected_version {
        return Err(RenderFailureCode::PageChanged);
    }
    let slots: Vec<usize> = work.requests.iter().map(|(i, _)| *i).collect();
    let current_rects = slot_rects(
        store,
        &work.project_id,
        &current.page,
        &slots,
        work.draft.is_some(),
    )
    .map_err(|err| match err {
        StoreError::Conflict(_) | StoreError::Invalid(_) | StoreError::Integrity(_) => {
            RenderFailureCode::SlotConflict
        }
        _ => RenderFailureCode::StorageUnavailable,
    })?;
    if !current_rects
        .iter()
        .copied()
        .eq(work.requests.iter().map(|(_, request)| request.rect))
    {
        return Err(RenderFailureCode::SlotConflict);
    }
    Ok(current.page)
}

fn stage_source(work: &Work, control: &JobControl<'_>) -> Result<Session, RenderFailureCode> {
    control.stage("打开三维模型（首次可能需要 20–40 分钟）")?;
    let step =
        SolidCraftStep::prepare(&work.step).map_err(|_| RenderFailureCode::SourceUnavailable)?;
    if file_sha256(step.as_path()).map_err(|_| RenderFailureCode::SourceUnavailable)? != work.sha256
    {
        return Err(RenderFailureCode::SourceChanged);
    }
    let renderer = Renderer::open(&work.exe, step.as_path(), &work.work_dir)?;
    Ok(Session {
        renderer,
        sha256: work.sha256.clone(),
        _step: step,
    })
}

/// 只取消这一轮的未发布作业；按 store → jobs 的统一锁顺序调用。
pub(crate) fn cancel_for_turn(jobs: &Jobs, turn_id: &str) {
    let mut jobs = jobs.lock().unwrap_or_else(PoisonError::into_inner);
    for entry in jobs.values_mut() {
        if entry.turn_id.as_deref() == Some(turn_id)
            && matches!(entry.job.state, RenderJobState::Running { .. })
        {
            entry.job.state = RenderFailureCode::Cancelled.state();
        }
    }
}

pub(crate) fn pending(jobs: &Jobs, project_id: &str) -> bool {
    jobs.lock()
        .unwrap_or_else(PoisonError::into_inner)
        .values()
        .any(|entry| {
            entry.job.project_id == project_id
                && matches!(entry.job.state, RenderJobState::Running { .. })
        })
}

/// `GET /api/renders[?projectId=]`：本次运行中提交过的出图作业，新的在前。
pub(crate) async fn jobs(
    State(state): State<AppState>,
    Query(query): Query<ProjectQuery>,
) -> Json<Vec<RenderJob>> {
    let jobs = state.renders.lock().unwrap_or_else(PoisonError::into_inner);
    let mut list: Vec<RenderJob> = jobs
        .values()
        .filter(|entry| {
            query
                .project_id
                .as_deref()
                .is_none_or(|id| entry.job.project_id == id)
        })
        .map(|entry| entry.job.clone())
        .collect();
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
        .map(|entry| entry.job.clone())
        .map(Json)
        .ok_or_else(|| ApiError::not_found(format!("没有作业 {id}")))
}

#[cfg(test)]
mod tests {
    use axum::body::{Body, to_bytes};
    use axum::http::{Request, header};
    use tower::ServiceExt;

    use super::*;

    #[tokio::test]
    async fn list_jobs_filters_by_project_without_changing_default_order()
    -> Result<(), Box<dyn std::error::Error>> {
        let dir = tempfile::tempdir()?;
        let state = AppState::new(Store::open(dir.path())?, None, None)?;
        {
            let mut jobs = state.renders.lock().unwrap_or_else(PoisonError::into_inner);
            for (n, id) in [(1, "project-a"), (2, "project-b"), (3, "project-a")] {
                let job = RenderJob {
                    id: format!("render-{n}"),
                    project_id: id.into(),
                    page_id: "OP".into(),
                    state: RenderJobState::Running {
                        stage: WAITING.into(),
                    },
                };
                jobs.insert(
                    job.id.clone(),
                    Queued {
                        job,
                        targets: Vec::new(),
                        page_version: 1,
                        turn_id: None,
                    },
                );
            }
        }

        let app = state.router();
        for (path, expected) in [
            (
                "/api/renders",
                ["render-3", "render-2", "render-1"].as_slice(),
            ),
            (
                "/api/renders?projectId=project-a",
                ["render-3", "render-1"].as_slice(),
            ),
            ("/api/renders?projectId=other", [].as_slice()),
        ] {
            let response = app
                .clone()
                .oneshot(
                    Request::get(path)
                        .header(header::HOST, "localhost")
                        .body(Body::empty())?,
                )
                .await?;
            assert_eq!(response.status(), StatusCode::OK);
            let jobs: Vec<RenderJob> =
                serde_json::from_slice(&to_bytes(response.into_body(), 16 * 1024).await?)?;
            let ids: Vec<&str> = jobs.iter().map(|job| job.id.as_str()).collect();
            assert_eq!(ids.as_slice(), expected, "{path}");
        }
        Ok(())
    }
}
