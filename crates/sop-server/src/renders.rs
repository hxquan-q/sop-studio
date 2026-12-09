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
use sop_model::{Finding, Side, ViewPurpose};
use sop_render::{FocusTarget, Renderer, ViewRequest};
use sop_store::{RenderDraft, RenderedPanel, Store, StoreError};
use sop_writer::grid::Grid;
use sop_writer::template::{CALLOUT_PREFIX, PANEL_PREFIX};
use ts_rs::TS;

use crate::error::ApiError;
use crate::imports::job_number;
use crate::routes::{ApiResult, AppState, with_store};
use crate::runtime::JobWatch;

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
pub(crate) type Jobs = Arc<Mutex<HashMap<String, Queued>>>;

/// 一件出图作业和它占的图位；Agent 安排的还记着所在的轮次，这一轮停止时随之取消。
pub(crate) struct Queued {
    pub(crate) job: RenderJob,
    slots: Vec<usize>,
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
    requests: Vec<ViewRequest>,
    draft: Option<RenderDraft>,
}

/// 排队等前一张图出完时的阶段。
const WAITING: &str = "等待前一张图完成";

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
        job.state = RenderJobState::Failed {
            reason: "已手动取消".into(),
        };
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
    let job = queue(&state, project_id, page_id, order, None, None).await?;
    Ok((StatusCode::ACCEPTED, Json(job)))
}

/// 检查委托并排队出图，立即返回作业；出完后挂到该页。界面和 Agent 共用：`draft` 是 Agent
/// 的出图，挂图时记成该页的草稿。`watch` 在作业结束时收到最终状态，排队失败时随之丢弃。
pub(crate) async fn queue(
    state: &AppState,
    project_id: String,
    page_id: String,
    order: ViewOrder,
    watch: Option<JobWatch>,
    draft: Option<RenderDraft>,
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
    let (id, page, wanted) = (project_id.clone(), page_id.clone(), slots.clone());
    let (step, sha256, rects, cache) = with_store(state, move |store| {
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
                Ok(grid.area(range)?)
            })
            .collect::<sop_store::Result<Vec<_>>>()?;
        Ok((step, file.sha256, rects, store.solidcraft_cache()))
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
        })
        .collect();
    for request in &requests {
        request
            .check()
            .map_err(|e| ApiError::bad_request(e.to_string()))?;
    }

    // 登记作业和启动后台任务之间不等待：请求中途断开也不会留下永远在等的作业。
    let job = {
        let mut jobs = state.renders.lock().unwrap_or_else(PoisonError::into_inner);
        // 同一页同一图位若已有排队中的旧作业，直接标为被替代，避免串行队列重复空跑。
        for existing in jobs.values_mut() {
            if existing.job.project_id == project_id
                && existing.job.page_id == page_id
                && existing.slots.iter().any(|slot| slots.contains(slot))
                && matches!(&existing.job.state, RenderJobState::Running { stage } if stage == WAITING)
            {
                existing.job.state = RenderJobState::Failed {
                    reason: "已被同一图位的新出图请求替代".into(),
                };
            }
        }
        let job = RenderJob {
            id: format!("render-{}", jobs.len() + 1),
            project_id: project_id.clone(),
            page_id: page_id.clone(),
            state: RenderJobState::Running {
                stage: WAITING.into(),
            },
        };
        jobs.insert(
            job.id.clone(),
            Queued {
                job: job.clone(),
                slots,
                turn_id: draft.as_ref().map(|d| d.turn_id.clone()),
            },
        );
        job
    };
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
    tokio::task::spawn_blocking(move || {
        let cancelled_reason = || {
            let jobs = jobs.lock().unwrap_or_else(PoisonError::into_inner);
            match jobs.get(&job_id).map(|entry| &entry.job.state) {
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
        // 已取消的作业不再改回进行中或完成。
        let set = |next: RenderJobState| {
            let mut jobs = jobs.lock().unwrap_or_else(PoisonError::into_inner);
            if let Some(entry) = jobs.get_mut(&job_id)
                && matches!(entry.job.state, RenderJobState::Running { .. })
            {
                entry.job.state = next;
            }
        };
        let outcome = run(work, &store, &session, &cancelled_reason, &set);
        let note = match &outcome {
            Ok(0) => format!("- 出图 {job_id}（页 {page}）已完成。"),
            Ok(count) => format!(
                "- 出图 {job_id}（页 {page}）已完成，有 {count} 条需核对的问题，用 render_status 查看。"
            ),
            Err(reason) => format!("- 出图 {job_id}（页 {page}）失败：{reason}"),
        };
        if let Err(reason) = outcome {
            set(RenderJobState::Failed { reason });
        }
        if let Some(watch) = watch {
            watch.finish(note);
        }
    });
    Ok(job)
}

/// 必要时打开模型，把各面全部出完再挂图。出图期间不占用存储。
fn run(
    work: Work,
    store: &Mutex<Store>,
    session: &Mutex<Option<Session>>,
    cancelled_reason: &dyn Fn() -> Option<String>,
    set: &dyn Fn(RenderJobState),
) -> Result<usize, String> {
    let stage = |stage: &str| {
        set(RenderJobState::Running {
            stage: stage.into(),
        });
    };
    let mut slot = session.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(reason) = cancelled_reason() {
        return Err(reason);
    }
    stage("核对归档 STEP 原件");
    let reusable = slot
        .as_ref()
        .is_some_and(|open| open.sha256 == work.sha256 && !open.renderer.is_broken());
    let open = if reusable {
        verify_step(&work.step, &work.sha256)?;
        slot.as_mut().ok_or("出图会话不可用，请重试")?
    } else {
        let step = SolidCraftStep::snapshot(&work.step)
            .map_err(|_| "无法复制归档 STEP 原件，请核对原件和本地磁盘空间后重试")?;
        verify_step(step.as_path(), &work.sha256)?;
        if let Some(reason) = cancelled_reason() {
            return Err(reason);
        }
        // 先关掉旧模型再打开新的，整机模型占用内存很大。
        drop(slot.take());
        stage("打开三维模型（首次可能需要 20–40 分钟）");
        let renderer =
            Renderer::open(&work.exe, step.as_path(), &work.work_dir).map_err(|e| e.to_string())?;
        slot.insert(Session {
            renderer,
            sha256: work.sha256.clone(),
            _step: step,
        })
    };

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
        }
        .map_err(|e| e.to_string())?;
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
        .map_err(|_| "存储在上一次请求中出错，请重启应用".to_owned())?;
    // 取消与发布互斥；双面中的任何一面未完成都不覆盖旧图。
    if let Some(reason) = cancelled_reason() {
        return Err(reason);
    }
    match store.step_source(&work.project_id) {
        Ok((_, file)) if file.sha256 == work.sha256 => {}
        Ok(_) | Err(StoreError::NotFound(_)) => {
            return Err("模型已被替换，请重新出图".into());
        }
        Err(e) => return Err(e.to_string()),
    }
    for panel in panels {
        let stored = match &work.draft {
            Some(draft) => store.attach_view_draft(&work.project_id, &work.page_id, panel, draft),
            None => store.attach_view(&work.project_id, &work.page_id, panel),
        };
        if let Err(error) = stored {
            let reason = error.to_string();
            set(RenderJobState::Failed {
                reason: reason.clone(),
            });
            return Err(reason);
        }
    }
    let count = findings.len();
    set(RenderJobState::Done { findings });
    Ok(count)
}

fn verify_step(path: &FsPath, expected: &str) -> Result<(), &'static str> {
    let actual =
        file_sha256(path).map_err(|_| "无法读取归档 STEP 原件，请核对文件是否可读后重试")?;
    if actual != expected {
        return Err("归档 STEP 原件的摘要与导入记录不一致，请恢复原件后重试");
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
            entry.job.state = RenderJobState::Failed {
                reason: "这一轮已停止".into(),
            };
        }
    }
}

/// 生成前确认项目没有没出完的图，否则修订会漏掉它们。在存储锁内调用：挂图也要这把锁。
pub(crate) fn check_idle(jobs: &Jobs, project_id: &str) -> sop_store::Result<()> {
    let busy = jobs
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .values()
        .any(|entry| {
            entry.job.project_id == project_id
                && matches!(entry.job.state, RenderJobState::Running { .. })
        });
    if busy {
        return Err(StoreError::Conflict(
            "还有出图没完成，等它出完或取消后再生成".into(),
        ));
    }
    Ok(())
}

/// `GET /api/renders`：本次运行中提交过的出图作业，新的在前。
pub(crate) async fn jobs(State(state): State<AppState>) -> Json<Vec<RenderJob>> {
    let jobs = state.renders.lock().unwrap_or_else(PoisonError::into_inner);
    let mut list: Vec<RenderJob> = jobs.values().map(|entry| entry.job.clone()).collect();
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
        .map(|entry| Json(entry.job.clone()))
        .ok_or_else(|| ApiError::not_found(format!("没有作业 {id}")))
}

#[cfg(test)]
mod tests {
    use super::*;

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
                            page_id: "OP2".into(),
                            state: state.clone(),
                        },
                        slots: vec![0],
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
            (
                "render-2",
                "p2",
                None,
                RenderJobState::Failed {
                    reason: "已手动取消".into(),
                },
            ),
        ]);
        assert!(matches!(
            check_idle(&jobs, "p1"),
            Err(StoreError::Conflict(_))
        ));
        assert!(check_idle(&jobs, "p2").is_ok());
        assert!(check_idle(&jobs, "p3").is_ok());
    }
}
