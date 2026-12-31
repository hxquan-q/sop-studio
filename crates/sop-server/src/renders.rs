//! 工序出图：后台用 SolidCraft 出图并挂到工序页。
//! 全局只开一个模型会话，出图串行；整机首次打开很慢，只有换模型时才重开。

use std::collections::HashMap;
use std::path::{Path as FsPath, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use serde::{Deserialize, Serialize};
use sop_ingest::{SolidCraftStep, file_sha256};
use sop_model::{
    Actor, Explode, Finding, JobState, RENDER_RESTART_UNCONFIRMED, Rect, RenderStyle, SectionPlane,
    Side, Source, SourceKind, ViewDirection, ViewPurpose,
};
use sop_render::{FocusTarget, RenderError, Renderer, ViewRequest, canonical_occurrence_path};
use sop_store::{RenderDraft, RenderedPanel, Store, StoreError};
use sop_writer::grid::Grid;
use sop_writer::template::{CALLOUT_PREFIX, PANEL_PREFIX};
use ts_rs::TS;

use crate::error::ApiError;
use crate::imports::job_number;
use crate::mcp::cad_choice::{self, RenderCheck, RenderSelectionProof, Scene};
use crate::routes::{ApiResult, AppState, with_store};
use crate::viewer;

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
    pub focus: Vec<FocusTarget>,
    /// 帮助定位、和焦点一起显示的实例路径。
    pub context: Option<Vec<String>>,
    /// 出图时隐藏的实例路径。
    pub hidden: Option<Vec<String>>,
    /// 同工序的第几张图纸；从 1 起，省略时使用主表。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub figure_page: Option<u32>,
    /// 当前图纸的版式图位序号，从 0 起。双面出图时背面放在同页的下一个图位。
    pub slot: usize,
    /// 把图位分成几格，这张图只占其中一格；不填时占满整个图位。新图替换它覆盖到的旧图。
    /// 不能与双面出图同用。
    pub cell: Option<PanelCell>,
    /// 这张图要让操作员看清什么，记入视图配方。
    pub intent: String,
    pub side: Side,
    /// 爆炸图：把焦点件沿装配方向移开后出图，出图后复原。
    pub explode: Option<Explode>,
    /// 剖视图：剖开后出图，出图后清除剖切。
    pub section: Option<SectionPlane>,
    /// 观察方向：世界坐标（毫米，Z 轴朝上）中从相机指向目标的非零向量，按单位向量使用，
    /// 如工作台三维预览的当前视角。给了就沿它看，取景距离和缩放仍自动决定，roll 为 0；
    /// `side` 只能为正面，不能和剖视图同时给。实际相机记在视图配方里，按配方可重出。
    pub view_direction: Option<[f64; 3]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub framing: Option<sop_model::Framing>,
}

/// 图位里的一格：两格左右并排；三格、四格按两列排，三格时第三格占满下一行。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct PanelCell {
    /// 第几格，从 0 起，先左后右、先上后下。
    pub index: u32,
    /// 这个图位一共分几格，2 到 4。
    pub count: u32,
}

/// 相邻两格之间留的空隙，1 毫米。
const CELL_GAP: i32 = 36_000;

impl PanelCell {
    fn check(self) -> Result<(), String> {
        if !(2..=4).contains(&self.count) || self.index >= self.count {
            return Err(format!(
                "图位分格须为 2 到 4 格，格号从 0 起且小于格数，收到第 {} 格共 {} 格",
                self.index, self.count
            ));
        }
        Ok(())
    }

    /// 这一格在图位里占的矩形。
    fn area(self, slot: Rect) -> Rect {
        let rows = self.count.div_ceil(2) as i32;
        let (row, column) = ((self.index / 2) as i32, (self.index % 2) as i32);
        let width = (slot.cx - CELL_GAP) / 2;
        let height = (slot.cy - CELL_GAP * (rows - 1)) / rows;
        let alone = self.count == 3 && self.index == 2;
        Rect {
            x: if alone {
                slot.x
            } else {
                slot.x + column * (width + CELL_GAP)
            },
            y: slot.y + row * (height + CELL_GAP),
            cx: if alone { slot.cx } else { width },
            cy: height,
        }
    }
}

/// 一次出图作业。
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct RenderJob {
    pub id: String,
    pub project_id: String,
    /// 图要挂到哪一页；按图单出的预览图不挂页，没有这一项。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub page_id: Option<String>,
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
    TurnStopped,
    Superseded,
    SourceUnavailable,
    SourceChanged,
    SourceMismatch,
    PageChanged,
    SelectionChanged,
    SlotConflict,
    EngineUnavailable,
    EngineTimeout,
    EngineRejected,
    StorageUnavailable,
}

impl RenderFailureCode {
    pub(crate) fn reason(self) -> &'static str {
        match self {
            Self::Cancelled => "已手动取消，未发布工序图",
            Self::TurnStopped => "这一轮已停止，未发布工序图",
            Self::Superseded => "等待中的作业已被同一图位的新请求替代",
            Self::SourceUnavailable => "读不到归档 STEP，请在资料页检查原件并重新导入",
            Self::SourceChanged => "归档 STEP 已变更，请重新导入并核对工序选件",
            Self::SourceMismatch => "归档 STEP 原件的摘要与导入记录不一致，请恢复原件后重试",
            Self::PageChanged => "出图期间工序页已不在项目中，请重新核对工序后再出图",
            Self::SelectionChanged => "工序选件依据已变更，未发布工序图；请核对当前实例后重新出图",
            Self::SlotConflict => "图位与工序页现有的图或编号冲突，请在工序页核对图位",
            Self::EngineUnavailable => "SolidCraft 会话不可用，请在本机检查引擎后重试",
            Self::EngineTimeout => "SolidCraft 未能及时完成，请缩小出图范围后重试",
            Self::EngineRejected => "SolidCraft 未能生成该工序图，请检查 STEP、选件与视角",
            Self::StorageUnavailable => "未能读取或保存项目出图资料，请检查本机存储后重试",
        }
    }

    pub(crate) fn caption(self) -> &'static str {
        match self {
            Self::Cancelled => "已取消",
            Self::TurnStopped => "已停止",
            Self::Superseded => "已替代",
            _ => "失败",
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
        Code::SourceMismatch,
        Code::PageChanged,
        Code::SelectionChanged,
        Code::SlotConflict,
        Code::EngineUnavailable,
        Code::EngineTimeout,
        Code::EngineRejected,
        Code::StorageUnavailable,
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
            RenderError::Command { .. }
            | RenderError::Protocol(_)
            | RenderError::Screenshot(_)
            | RenderError::Invalid(_)
            | RenderError::Image(_) => Self::EngineRejected,
            RenderError::Io(_) => Self::StorageUnavailable,
        }
    }
}

/// 打开模型失败：归档 STEP 读不到、复制不了或摘要不符，作业已取消，或启动 SolidCraft 失败。
/// 三维预览原样显示，出图只报类别。
pub(crate) enum OpenError {
    Refused(RenderFailureCode),
    Engine(RenderError),
}

impl std::fmt::Display for OpenError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Refused(code) => f.write_str(code.reason()),
            Self::Engine(e) => e.fmt(f),
        }
    }
}

impl From<OpenError> for RenderFailureCode {
    fn from(error: OpenError) -> Self {
        match error {
            OpenError::Refused(code) => code,
            OpenError::Engine(e) => e.into(),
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

/// 作业完成时实际挂到页上的图位；图归档路径按摘要命名，后续覆盖图位也不影响这里记录的旧图。
#[derive(Debug, Clone)]
pub(crate) struct PanelRef {
    pub(crate) id: String,
    pub(crate) image: String,
}

/// 一件出图作业和它占的图位（分格时带格号，见 [`place`]）；Agent 安排的还记着所在的轮次，这一轮停止时随之取消。
pub(crate) struct Queued {
    pub(crate) job: RenderJob,
    places: Vec<String>,
    panels: Vec<PanelRef>,
    /// 按图单出的预览图，供 `render_status` 分页取回。
    pub(crate) figures: Option<Arc<Figures>>,
    turn_id: Option<String>,
}

/// 一份图单的结果。
#[derive(Default)]
pub(crate) struct Figures {
    pub(crate) views: Vec<serde_json::Value>,
    /// 没画出来的图和原因。
    pub(crate) failed: Vec<serde_json::Value>,
}

/// 后台线程手里的一件作业。
#[derive(Clone)]
pub(crate) struct JobHandle {
    jobs: Jobs,
    pub(crate) id: String,
}

impl JobHandle {
    /// 登记一件排队中的作业。历史对话可重放上次启动的作业号，不能把它复用给新作业并错误取消。
    pub(crate) fn register(
        jobs: &Jobs,
        project_id: &str,
        page_id: Option<&str>,
        places: Vec<String>,
        turn_id: Option<String>,
    ) -> ApiResult<(Self, RenderJob)> {
        let unique = crate::mcp::random_hex(12)
            .map_err(|_| ApiError::internal("现在不能建立出图作业，请稍后重试"))?;
        let mut entries = jobs.lock().unwrap_or_else(PoisonError::into_inner);
        // 同一页同一位置（图位及格号）若已有排队中的旧作业，直接标为被替代，避免串行队列重复空跑。
        for existing in entries.values_mut() {
            if existing.job.project_id == project_id
                && existing.job.page_id.as_deref() == page_id
                && existing.places.iter().any(|place| places.contains(place))
                && matches!(&existing.job.state, RenderJobState::Running { stage } if stage == WAITING)
            {
                existing.job.state = RenderFailureCode::Superseded.state();
            }
        }
        let job = RenderJob {
            id: match page_id {
                Some(_) => format!("render-{unique}-{}", entries.len() + 1),
                None => format!("render-plan-{unique}-{}", entries.len() + 1),
            },
            project_id: project_id.to_owned(),
            page_id: page_id.map(str::to_owned),
            state: RenderJobState::Running {
                stage: WAITING.into(),
            },
        };
        entries.insert(
            job.id.clone(),
            Queued {
                job: job.clone(),
                places,
                panels: Vec::new(),
                figures: None,
                turn_id,
            },
        );
        Ok((
            Self {
                jobs: Arc::clone(jobs),
                id: job.id.clone(),
            },
            job,
        ))
    }

    /// 作业已被取消或替代时的原因。
    pub(crate) fn cancelled(&self) -> Option<RenderFailureCode> {
        let jobs = self.jobs.lock().unwrap_or_else(PoisonError::into_inner);
        match jobs.get(&self.id).map(|entry| &entry.job.state) {
            Some(RenderJobState::Failed { code, .. }) => {
                Some(code.unwrap_or(RenderFailureCode::Cancelled))
            }
            _ => None,
        }
    }

    /// 已取消的作业不再改回进行中或完成。
    fn update(&self, next: RenderJobState, record: impl FnOnce(&mut Queued)) {
        let mut jobs = self.jobs.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(entry) = jobs.get_mut(&self.id)
            && matches!(entry.job.state, RenderJobState::Running { .. })
        {
            entry.job.state = next;
            record(entry);
        }
    }

    pub(crate) fn stage(&self, stage: &str) {
        let stage = stage.to_owned();
        self.update(RenderJobState::Running { stage }, |_| {});
    }

    /// 图单作业结束：`failure` 为空表示至少出了一张。
    pub(crate) fn finish_figures(&self, figures: Figures, failure: Option<RenderFailureCode>) {
        let state = failure.map_or(
            RenderJobState::Done {
                findings: Vec::new(),
            },
            RenderFailureCode::state,
        );
        self.update(state, |entry| entry.figures = Some(Arc::new(figures)));
    }
}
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
    pub(crate) step: SolidCraftStep,
    /// 同一 STEP 会话只保留最近一页精查，供收到后台通知后取回。
    pub(crate) fit: Option<FitPage>,
    pub(crate) completeness: Option<FitPage>,
    /// 整机图只缓存几何，翻页时按当前工序权限重新核对。
    pub(crate) assembly_graph: Option<FitPage>,
    pub(crate) insertion_path: Option<serde_json::Value>,
    /// 整机退出阻挡的几何事实，按装配图的几何检查复用。
    pub(crate) assembly_sequence: Option<crate::mcp::SequenceScan>,
}

pub(crate) struct FitPage {
    pub(crate) project: String,
    pub(crate) evidence: String,
    pub(crate) meta: serde_json::Value,
}

/// 会话的工作目录：截图和导出先写在这里，SolidCraft 只被允许写这里。
pub(crate) fn work_dir(store: &Store) -> PathBuf {
    store.solidcraft_cache().join("render")
}

/// 模型相同且会话未中断就沿用，否则先关掉旧模型再打开，整机模型占用内存很大。
/// 沿用和重开前都核对归档 STEP 原件的摘要。
pub(crate) fn acquire<'a>(
    slot: &'a mut Option<Session>,
    exe: &FsPath,
    step: &FsPath,
    sha256: &str,
    work_dir: &FsPath,
    stage: &dyn Fn(&str),
    cancelled_reason: &dyn Fn() -> Option<RenderFailureCode>,
) -> Result<&'a mut Session, OpenError> {
    stage("核对归档 STEP 原件");
    let reusable = slot
        .as_ref()
        .is_some_and(|open| open.sha256 == sha256 && !open.renderer.is_broken());
    if reusable {
        verify_step(step, sha256)?;
        return slot.as_mut().ok_or(OpenError::Engine(RenderError::Broken));
    }
    let step = SolidCraftStep::snapshot(step)
        .map_err(|_| OpenError::Refused(RenderFailureCode::SourceUnavailable))?;
    verify_step(step.as_path(), sha256)?;
    if let Some(code) = cancelled_reason() {
        return Err(OpenError::Refused(code));
    }
    drop(slot.take());
    stage("打开三维模型（首次可能需要 20–40 分钟）");
    let renderer = Renderer::open_cancellable(exe, step.as_path(), work_dir, &|| {
        cancelled_reason().is_some()
    })
    .map_err(|error| cancelled_reason().map_or(OpenError::Engine(error), OpenError::Refused))?;
    Ok(slot.insert(Session {
        renderer,
        sha256: sha256.to_owned(),
        step,
        fit: None,
        completeness: None,
        assembly_graph: None,
        insertion_path: None,
        assembly_sequence: None,
    }))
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
    draft: Option<RenderDraft>,
    agent_selection: Option<AgentSelection>,
}

struct AgentSelection {
    cid: String,
    operation_id: String,
    proof: RenderSelectionProof,
}

pub(crate) struct AgentView {
    pub cid: String,
    pub turn_id: String,
    pub operation_id: String,
    pub actor: Actor,
}

/// 对话里工序出图作业的标题。
const PAGE_JOB: &str = "工序出图";

/// 排队等前一张图出完时的阶段。
const WAITING: &str = "等待前一张图完成";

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
    let Some(exe) = &state.solidcraft else {
        return Ok(Json(RenderStatus { available: false }));
    };
    if let Some(id) = query.project_id
        && !with_store(&state, move |store| match store.step_source(&id) {
            Ok(_) => Ok(true),
            Err(StoreError::NotFound(_)) => Ok(false),
            Err(e) => Err(e),
        })
        .await?
    {
        return Ok(Json(RenderStatus { available: false }));
    }
    let probe = crate::pinned_solidcraft(exe).map_err(|e| ApiError::internal(e.to_string()))?;
    let available = tokio::task::spawn_blocking(move || probe.version().is_ok())
        .await
        .map_err(|e| ApiError::internal(format!("引擎检查中断：{e}")))?;
    Ok(Json(RenderStatus { available }))
}

/// `DELETE /api/renders/{id}`：取消尚未挂图的作业。
pub(crate) async fn cancel(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> ApiResult<Json<RenderJob>> {
    let jobs = Arc::clone(&state.renders);
    // 与挂图、停止对话用同一把存储锁，不能在图片已经保存后仍答复取消成功。
    with_store(&state, move |_| {
        let mut jobs = jobs.lock().unwrap_or_else(PoisonError::into_inner);
        let job = jobs
            .get_mut(&id)
            .map(|entry| &mut entry.job)
            .ok_or_else(|| StoreError::NotFound(format!("出图作业 {id}")))?;
        if !matches!(job.state, RenderJobState::Running { .. }) {
            return Err(StoreError::Conflict("该出图作业已结束，不能取消".into()));
        }
        job.state = RenderFailureCode::Cancelled.state();
        Ok(job.clone())
    })
    .await
    .map(Json)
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

/// 图位 ID 在每张图纸内独立；主表保留原有的 `0`、`0_1of2`。
pub(crate) fn place(slot: usize, figure_page: u32, cell: Option<PanelCell>) -> String {
    let position = if figure_page == 1 {
        slot.to_string()
    } else {
        format!("{slot}p{figure_page}")
    };
    match cell {
        Some(cell) => format!("{position}_{}of{}", cell.index, cell.count),
        None => position,
    }
}

/// 检查委托并排队出图。Agent 的出图须核对当前工序选件，挂图时记成草稿，完成后通知本轮。
pub(crate) async fn queue(
    state: &AppState,
    project_id: String,
    page_id: String,
    mut order: ViewOrder,
    agent: Option<AgentView>,
) -> ApiResult<RenderJob> {
    if order
        .focus
        .iter()
        .filter_map(|target| target.label.as_deref())
        .any(|label| label.contains('\u{fffd}'))
    {
        return Err(ApiError::bad_request(
            "焦点标注含有乱码替换字符（U+FFFD），请核对零件名称后重试",
        ));
    }
    let exe = state
        .solidcraft
        .clone()
        .ok_or_else(|| ApiError::bad_request("本机没有配置 SolidCraft，无法出图"))?;
    if let Some(cell) = order.cell {
        cell.check().map_err(ApiError::bad_request)?;
        if order.side == Side::Both {
            return Err(ApiError::bad_request(
                "图位分格不能与双面出图同用，请分两格各出一面",
            ));
        }
    }
    let figure_page = order.figure_page.unwrap_or(1);
    if figure_page == 0 {
        return Err(ApiError::bad_request("图纸页号从 1 起"));
    }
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
    let places: Vec<String> = sides
        .iter()
        .map(|&(_, slot)| place(slot, figure_page, order.cell))
        .collect();
    let wanted: Vec<usize> = sides.iter().map(|&(_, slot)| slot).collect();
    let (id, page) = (project_id.clone(), page_id.clone());
    let selection = if let Some(agent) = &agent {
        let parse = |path: &str| {
            canonical_occurrence_path(path).map_err(|e| ApiError::bad_request(e.to_string()))
        };
        for target in &mut order.focus {
            target.occurrence = parse(&target.occurrence)?;
        }
        for path in order.context.iter_mut().chain(&mut order.hidden).flatten() {
            *path = parse(path)?;
        }
        Some((
            agent.cid.clone(),
            agent.turn_id.clone(),
            agent.operation_id.clone(),
            order.clone(),
        ))
    } else {
        None
    };
    let checked = with_store(state, move |store| {
        let page = store.page(&id, &page)?;
        let (step, file) = store.step_source(&id).map_err(|e| match e {
            StoreError::NotFound(_) => StoreError::Invalid("本项目没有可用的三维模型".into()),
            _ => StoreError::Invalid(RenderFailureCode::SourceUnavailable.reason().into()),
        })?;
        let agent_selection = if let Some((cid, turn_id, operation_id, order)) = selection {
            if page.operation_id != operation_id {
                return Err(StoreError::Conflict(
                    "目标工序已变更，请重新核对并出图".into(),
                ));
            }
            if store.turn_stop_requested(&turn_id)? || store.turn(&turn_id)?.outcome.is_some() {
                return Err(StoreError::Conflict("这一轮已经结束，不再执行".into()));
            }
            let proof = match cad_choice::check_render(
                store,
                &cid,
                &id,
                &page,
                &file.sha256,
                Scene {
                    purpose: order.purpose,
                    focus: &order.focus,
                    context: order.context.as_deref().unwrap_or_default(),
                    hidden: order.hidden.as_deref().unwrap_or_default(),
                },
            )? {
                RenderCheck::Ready(proof) => proof,
                RenderCheck::NeedsConfirmation(scope) => {
                    let question =
                        cad_choice::render_question_candidate(store, &cid, &turn_id, &scope);
                    return Ok(Err((scope.material_seq, question)));
                }
            };
            Some(AgentSelection {
                cid,
                operation_id,
                proof,
            })
        } else {
            None
        };
        let library = store.library()?;
        let layout = library
            .layouts
            .iter()
            .find(|layout| layout.id == page.layout_id)
            .ok_or_else(|| StoreError::Integrity(format!("公司库里没有版式 {}", page.layout_id)))?;
        let grid = Grid::new(&layout.map.grid)?;
        let rects = wanted
            .iter()
            .map(|&slot| {
                let range = layout.map.panel_slots.get(slot).ok_or_else(|| {
                    StoreError::Invalid(format!(
                        "版式「{}」只有 {} 个图位",
                        layout.name,
                        layout.map.panel_slots.len()
                    ))
                })?;
                let area = grid.area(range)?;
                Ok(order.cell.map_or(area, |cell| cell.area(area)))
            })
            .collect::<sop_store::Result<Vec<_>>>()?;
        Ok(Ok((step, file, rects, work_dir(store), agent_selection)))
    })
    .await?;
    let (step, file, rects, work_dir, agent_selection) =
        checked.map_err(|(material_seq, question)| {
            ApiError::cad_selection_required(material_seq, question)
        })?;
    let draft = agent.as_ref().map(|agent| {
        let mut sources = vec![Source {
            kind: SourceKind::Cad,
            reference: file.path.clone(),
            note: Some(format!("SHA-256 {}", file.sha256)),
        }];
        if let Some(selection) = &agent_selection {
            sources.extend(selection.proof.sources());
        }
        sources.extend(order.focus.iter().map(|target| Source {
            kind: SourceKind::Cad,
            reference: target.occurrence.clone(),
            note: target.label.clone(),
        }));
        RenderDraft {
            turn_id: agent.turn_id.clone(),
            actor: agent.actor.clone(),
            rationale: order.intent.clone(),
            sources,
        }
    });
    let sha256 = file.sha256;

    let step_tag = sha256
        .get(..32)
        .filter(|tag| tag.bytes().all(|b| b.is_ascii_hexdigit()))
        .ok_or_else(|| ApiError::bad_request("归档 STEP 摘要不完整，请重新导入"))?;
    let requests: Vec<ViewRequest> = sides
        .into_iter()
        .zip(rects)
        .map(|((side, slot), rect)| ViewRequest {
            view_id: format!(
                "{PANEL_PREFIX}{page_id}_{}",
                place(slot, figure_page, order.cell)
            ),
            callout_prefix: format!(
                "{CALLOUT_PREFIX}{page_id}_{}_{step_tag}_",
                place(slot, figure_page, order.cell)
            ),
            purpose: order.purpose,
            style: order.style,
            direction: order.direction,
            focus: order.focus.clone(),
            context: order.context.clone().unwrap_or_default(),
            hidden: order.hidden.clone().unwrap_or_default(),
            side,
            intent: order.intent.clone(),
            rect,
            explode: order.explode,
            section: order.section,
            view_direction: order.view_direction,
            framing: order.framing,
        })
        .collect();
    for request in &requests {
        request
            .check()
            .map_err(|e| ApiError::bad_request(e.to_string()))?;
    }

    // 选件或委托被拒时，没有后台作业，也不让对话开始等它。
    let watch = match (&state.chat, &agent) {
        (Some(chat), Some(agent)) => Some(chat.job_watch(state, &agent.cid, &agent.turn_id)?),
        _ => None,
    };

    // 登记作业和启动后台任务之间不等待：请求中途断开也不会留下永远在等的作业。
    let (handle, job) = JobHandle::register(
        &state.renders,
        &project_id,
        Some(&page_id),
        places,
        draft.as_ref().map(|d| d.turn_id.clone()),
    )?;
    let page = page_id.clone();
    let work = Work {
        exe,
        step,
        sha256,
        work_dir,
        project_id,
        page_id,
        requests,
        draft,
        agent_selection,
    };
    let (store, session, job_id) = (
        Arc::clone(&state.store),
        Arc::clone(&state.render_session),
        job.id.clone(),
    );
    let total = if order.side == Side::Both { 2 } else { 1 };
    if let Some(watch) = &watch {
        watch.progress(&job_id, PAGE_JOB, 0, total, JobState::Running);
    }
    tokio::task::spawn_blocking(move || {
        let cancelled_reason = || handle.cancelled();
        if let Some(code) = cancelled_reason() {
            if let Some(watch) = watch {
                let (done, progress) = final_progress(Some(code), total);
                watch.progress(&job_id, PAGE_JOB, done, total, progress);
                watch.finish(format!(
                    "- 出图 {job_id}（页 {page}）{}：{}",
                    code.caption(),
                    code.reason()
                ));
            }
            return;
        }
        let set = |next: RenderJobState, panels: Option<Vec<PanelRef>>| {
            handle.update(next, |entry| {
                if let Some(panels) = panels {
                    entry.panels = panels;
                }
            });
        };
        let outcome = run(work, &store, &session.session, &cancelled_reason, &set);
        let note = match &outcome {
            Ok(0) => format!("- 出图 {job_id}（页 {page}）已完成。"),
            Ok(count) => format!(
                "- 出图 {job_id}（页 {page}）已完成，有 {count} 条需核对的问题，用 render_status 查看。"
            ),
            Err(code) => format!(
                "- 出图 {job_id}（页 {page}）{}：{}",
                code.caption(),
                code.reason()
            ),
        };
        let (done, progress) = final_progress(outcome.as_ref().err().copied(), total);
        if let Err(code) = outcome {
            set(code.state(), None);
        }
        if let Some(watch) = watch {
            watch.progress(&job_id, PAGE_JOB, done, total, progress);
            watch.finish(note);
        }
    });
    Ok(job)
}

/// 作业结束时交给对话的进度；`failure` 为空表示已完成。
pub(crate) fn final_progress(failure: Option<RenderFailureCode>, total: u32) -> (u32, JobState) {
    match failure {
        None => (total, JobState::Completed),
        Some(
            RenderFailureCode::Cancelled
            | RenderFailureCode::TurnStopped
            | RenderFailureCode::Superseded,
        ) => (0, JobState::Cancelled),
        Some(code) => (
            0,
            JobState::Failed {
                message: code.reason().into(),
            },
        ),
    }
}

/// 必要时打开模型，把各面全部出完再挂图。出图期间不占用存储。
fn run(
    work: Work,
    store: &Mutex<Store>,
    session: &Mutex<Option<Session>>,
    cancelled_reason: &dyn Fn() -> Option<RenderFailureCode>,
    set: &dyn Fn(RenderJobState, Option<Vec<PanelRef>>),
) -> Result<usize, RenderFailureCode> {
    let stage = |stage: &str| {
        set(
            RenderJobState::Running {
                stage: stage.into(),
            },
            None,
        );
    };
    let mut slot = session.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(code) = cancelled_reason() {
        return Err(code);
    }
    let open = acquire(
        &mut slot,
        &work.exe,
        &work.step,
        &work.sha256,
        &work.work_dir,
        &stage,
        cancelled_reason,
    )?;

    let paired_sides = work.requests.len() == 2;
    let mut panels = Vec::with_capacity(work.requests.len());
    let mut findings = Vec::new();
    for request in &work.requests {
        if let Some(reason) = cancelled_reason() {
            return Err(reason);
        }
        stage(if request.side == Side::Back {
            "生成背面图"
        } else {
            "生成视图"
        });
        let rendered = if paired_sides {
            open.renderer.render_on_requested_side(request)
        } else {
            open.renderer.render(request)
        }?;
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
    // 取消与发布互斥（见 `cancel`、`cancel_for_turn`）；双面中的任何一面未完成都不覆盖旧图。
    if let Some(code) = cancelled_reason() {
        return Err(code);
    }
    let step_at_publish = match store.step_source(&work.project_id) {
        Ok((path, file)) if file.sha256 == work.sha256 => path,
        Ok(_) => return Err(RenderFailureCode::SourceChanged),
        Err(_) => return Err(RenderFailureCode::SourceUnavailable),
    };
    if let Some(selection) = &work.agent_selection {
        let page = store
            .page(&work.project_id, &work.page_id)
            .map_err(|error| match error {
                StoreError::NotFound(_) => RenderFailureCode::PageChanged,
                _ => RenderFailureCode::StorageUnavailable,
            })?;
        if page.operation_id != selection.operation_id {
            return Err(RenderFailureCode::PageChanged);
        }
        let request = work
            .requests
            .first()
            .ok_or(RenderFailureCode::SelectionChanged)?;
        let refused = |error| match error {
            StoreError::Invalid(_) | StoreError::Conflict(_) | StoreError::NotFound(_) => {
                RenderFailureCode::SelectionChanged
            }
            _ => RenderFailureCode::StorageUnavailable,
        };
        let RenderCheck::Ready(actual) = cad_choice::check_render(
            &store,
            &selection.cid,
            &work.project_id,
            &page,
            &work.sha256,
            Scene {
                purpose: request.purpose,
                focus: &request.focus,
                context: &request.context,
                hidden: &request.hidden,
            },
        )
        .map_err(refused)?
        else {
            return Err(RenderFailureCode::SelectionChanged);
        };
        if selection.proof != actual {
            return Err(RenderFailureCode::SelectionChanged);
        }
        // 有人工选件时 check_render 已复核原件；全量图或已登记分料在这里补核。
        if actual.needs_publish_digest() {
            verify_step(&step_at_publish, &work.sha256)?;
        }
        findings.extend(
            cad_choice::waiting_context(
                &store,
                &work.project_id,
                &work.page_id,
                &request.view_id,
                &request.context,
                &request.hidden,
            )
            .map_err(refused)?,
        );
    }
    let mut attached_panels = Vec::with_capacity(panels.len());
    for panel in panels {
        let view_id = panel.view.id.clone();
        let stored = match &work.draft {
            Some(draft) => store.attach_view_draft(&work.project_id, &work.page_id, panel, draft),
            None => store.attach_view(&work.project_id, &work.page_id, panel),
        };
        let page = match stored {
            Ok(page) => page,
            Err(error) => {
                let code = match error {
                    StoreError::NotFound(_) => RenderFailureCode::PageChanged,
                    StoreError::Conflict(_) | StoreError::Invalid(_) => {
                        RenderFailureCode::SlotConflict
                    }
                    _ => RenderFailureCode::StorageUnavailable,
                };
                set(code.state(), None);
                return Err(code);
            }
        };
        let Some(attached) = page.panels.iter().find(|entry| entry.id == view_id) else {
            let code = RenderFailureCode::StorageUnavailable;
            set(code.state(), None);
            return Err(code);
        };
        attached_panels.push(PanelRef {
            id: attached.id.clone(),
            image: attached.image.clone(),
        });
    }
    let count = findings.len();
    set(RenderJobState::Done { findings }, Some(attached_panels));
    Ok(count)
}

fn verify_step(path: &FsPath, expected: &str) -> Result<(), OpenError> {
    let actual =
        file_sha256(path).map_err(|_| OpenError::Refused(RenderFailureCode::SourceUnavailable))?;
    if actual != expected {
        return Err(OpenError::Refused(RenderFailureCode::SourceMismatch));
    }
    Ok(())
}

/// 取消一轮里还没挂到页上的出图。调用方先拿存储锁，和挂图互斥。
pub(crate) fn cancel_for_turn(jobs: &Jobs, turn_id: &str) {
    let mut jobs = jobs.lock().unwrap_or_else(PoisonError::into_inner);
    for entry in jobs.values_mut() {
        if entry.turn_id.as_deref() == Some(turn_id)
            && matches!(entry.job.state, RenderJobState::Running { .. })
        {
            entry.job.state = RenderFailureCode::TurnStopped.state();
        }
    }
}

/// 生成前确认项目没有要挂页而没出完的图，否则修订会漏掉它们。在存储锁内调用：挂图也要这把锁。
pub(crate) fn check_idle(jobs: &Jobs, project_id: &str) -> sop_store::Result<()> {
    let busy = jobs
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .values()
        .any(|entry| {
            entry.job.project_id == project_id
                && entry.job.page_id.is_some()
                && matches!(entry.job.state, RenderJobState::Running { .. })
        });
    if busy {
        return Err(StoreError::Conflict(
            "还有出图没完成，等它出完或取消后再生成".into(),
        ));
    }
    Ok(())
}

/// `GET /api/renders[?projectId=]`：本次运行中提交过的工序页出图作业，新的在前。
pub(crate) async fn jobs(
    State(state): State<AppState>,
    Query(query): Query<ProjectQuery>,
) -> Json<Vec<RenderJob>> {
    let jobs = state.renders.lock().unwrap_or_else(PoisonError::into_inner);
    let mut list: Vec<RenderJob> = jobs
        .values()
        .filter(|entry| entry.job.page_id.is_some())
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

/// 读作业和它完成时挂上的图位或图单结果，给 `render_status` 返回这次作业实际写入的图片。
pub(crate) fn queued(
    jobs: &Jobs,
    id: &str,
) -> Option<(RenderJob, Vec<PanelRef>, Option<Arc<Figures>>)> {
    let jobs = jobs.lock().unwrap_or_else(PoisonError::into_inner);
    let entry = jobs.get(id)?;
    Some((
        entry.job.clone(),
        entry.panels.clone(),
        entry.figures.clone(),
    ))
}

/// `GET /api/renders/{id}`。
pub(crate) async fn job(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> ApiResult<Json<RenderJob>> {
    let jobs = state.renders.lock().unwrap_or_else(PoisonError::into_inner);
    jobs.get(&id)
        .map(|entry| Json(entry.job.clone()))
        .ok_or_else(|| ApiError::not_found(format!("没有作业 {id}")))
}

#[cfg(test)]
mod tests {
    use axum::body::{Body, to_bytes};
    use axum::http::{Request, header};
    use tower::ServiceExt;

    use super::*;

    #[test]
    fn panel_cells_tile_the_slot() {
        let slot = Rect {
            x: 100,
            y: 200,
            cx: 1_000_000 + CELL_GAP,
            cy: 600_000 + CELL_GAP,
        };
        let cell = |index, count| PanelCell { index, count }.area(slot);
        let half = 500_000;
        let right = 100 + half + CELL_GAP;
        assert_eq!(
            cell(1, 2),
            Rect {
                x: right,
                y: 200,
                cx: half,
                cy: slot.cy
            }
        );
        assert_eq!(
            cell(1, 3),
            Rect {
                x: right,
                y: 200,
                cx: half,
                cy: 300_000
            }
        );
        let below = 200 + 300_000 + CELL_GAP;
        assert_eq!(
            cell(2, 3),
            Rect {
                x: 100,
                y: below,
                cx: slot.cx,
                cy: 300_000
            }
        );
        assert_eq!(
            cell(3, 4),
            Rect {
                x: right,
                y: below,
                cx: half,
                cy: 300_000
            }
        );
        assert!(PanelCell { index: 2, count: 2 }.check().is_err());
        assert!(PanelCell { index: 0, count: 5 }.check().is_err());
        let cell = Some(PanelCell { index: 1, count: 3 });
        assert_eq!(place(0, 1, cell), "0_1of3");
        assert_eq!(place(0, 2, cell), "0p2_1of3");
        assert_eq!(place(0, 2, None), "0p2");
    }

    fn jobs(entries: &[(&str, &str, Option<&str>, RenderJobState)]) -> Jobs {
        let jobs = Jobs::default();
        {
            let mut map = jobs.lock().unwrap_or_else(PoisonError::into_inner);
            for (id, project, turn, state) in entries {
                map.insert(
                    (*id).into(),
                    Queued {
                        job: RenderJob {
                            id: (*id).into(),
                            project_id: (*project).into(),
                            page_id: Some("OP2".into()),
                            state: state.clone(),
                        },
                        places: vec!["0".into()],
                        panels: Vec::new(),
                        figures: None,
                        turn_id: turn.map(str::to_owned),
                    },
                );
            }
        }
        jobs
    }

    fn state_of(jobs: &Jobs, id: &str) -> Option<RenderJobState> {
        let map = jobs.lock().unwrap_or_else(PoisonError::into_inner);
        map.get(id).map(|entry| entry.job.state.clone())
    }

    fn waiting() -> RenderJobState {
        RenderJobState::Running {
            stage: WAITING.into(),
        }
    }

    #[test]
    fn public_jobs_keep_exact_archive_recovery_guidance_only() {
        let trusted = RenderFailureCode::SourceMismatch.reason();
        assert_eq!(safe_job_failure(trusted), trusted);
        assert_eq!(
            safe_job_failure(&format!("{trusted}: /fixture/engine-detail")),
            "后台出图未完成，请检查工序状态后重试",
        );
    }

    #[test]
    fn stopping_a_turn_cancels_only_its_unfinished_renders() {
        let done = RenderJobState::Done {
            findings: Vec::new(),
        };
        let jobs = jobs(&[
            ("render-1", "p1", Some("t1"), waiting()),
            ("render-2", "p1", Some("t1"), done.clone()),
            ("render-3", "p1", Some("t2"), waiting()),
            ("render-4", "p1", None, waiting()),
        ]);
        cancel_for_turn(&jobs, "t1");
        assert!(matches!(
            state_of(&jobs, "render-1"),
            Some(RenderJobState::Failed { .. })
        ));
        assert_eq!(state_of(&jobs, "render-2"), Some(done));
        assert_eq!(state_of(&jobs, "render-3"), Some(waiting()));
        assert_eq!(state_of(&jobs, "render-4"), Some(waiting()));
    }

    #[test]
    fn generation_waits_for_the_projects_unfinished_renders() {
        let jobs = jobs(&[
            ("render-1", "p1", None, waiting()),
            ("render-2", "p2", None, RenderFailureCode::Cancelled.state()),
        ]);
        assert!(matches!(
            check_idle(&jobs, "p1"),
            Err(StoreError::Conflict(_))
        ));
        assert!(check_idle(&jobs, "p2").is_ok());
        assert!(check_idle(&jobs, "p3").is_ok());
    }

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
                    page_id: Some("OP".into()),
                    state: RenderJobState::Running {
                        stage: WAITING.into(),
                    },
                };
                jobs.insert(
                    job.id.clone(),
                    Queued {
                        job,
                        places: vec!["0".into()],
                        panels: Vec::new(),
                        figures: None,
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
